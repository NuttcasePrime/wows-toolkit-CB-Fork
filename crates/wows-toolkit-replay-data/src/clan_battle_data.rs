//! Privacy-preserving, replay-derived Clan Battles contribution records.
//!
//! This module deliberately emits no player names, account IDs, clan tags or
//! replay contents. A record represents one ship's result in one battle. The
//! caller persists the batch transactionally under its battle key so another
//! player's recording of the same battle cannot inflate the sample count.

use serde::{Deserialize, Serialize};
use wows_core::rating_scope::{RatedBattle, RatingScope};
use wows_replays::analyzer::battle_controller::BattleResult;
use wows_replays::types::ArenaId;
use sqlx::SqlitePool;

use wows_replay_insights::battle_report::{NormalizedBattleReport, NormalizedPlayer};

/// Outcome of one player's battle, independent of which team recorded the replay.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContributionOutcome {
    Win,
    Loss,
    Draw,
}

/// Anonymized per-player, per-ship result. No account or clan identity is retained.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ShipBattleContribution {
    pub ship_id: u64,
    pub damage: u64,
    pub frags: u32,
    pub outcome: ContributionOutcome,
}

/// All eligible ship results observed in one Clan Battle replay.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ClanBattleContributionBatch {
    /// Stable across different player perspectives of the same arena.
    /// Region and timestamp are included to scope arena IDs.
    pub battle_key: String,
    pub region: Option<String>,
    pub played_at: String,
    pub map: String,
    pub game_mode: String,
    pub game_version: String,
    /// Season is intentionally optional: the replay header does not reliably
    /// expose a canonical CB season identifier.
    pub season: Option<String>,
    pub players: Vec<ShipBattleContribution>,
}

/// Extracts complete, human-player ship results from a Clan Battle report.
///
/// The battle key uses shared arena metadata rather than a replay-file hash:
/// alternate recordings of one match have different bytes but share the arena.
pub fn collect_clan_battle(
    arena_id: ArenaId,
    report: &NormalizedBattleReport,
) -> Option<ClanBattleContributionBatch> {
    if report.metadata.rating_scope() != RatingScope::Rated(RatedBattle::Clan) {
        return None;
    }

    let self_player = report.players.iter().find(|player| player.is_self)?;
    let region = self_player.realm.as_deref().filter(|value| !value.trim().is_empty()).map(str::to_ascii_lowercase);
    let timestamp = report.metadata.timestamp.to_string();
    let battle_key = format!(
        "{}:{}:{}",
        region.as_deref().unwrap_or("unknown"),
        timestamp,
        arena_id.raw()
    );

    let result = report.metadata.resolved_battle_result().as_ref()?;
    let players = report
        .players
        .iter()
        .filter_map(|player| contribution_for_player(player, result))
        .collect::<Vec<_>>();

    if players.is_empty() {
        return None;
    }

    Some(ClanBattleContributionBatch {
        battle_key,
        region,
        played_at: timestamp,
        map: report.metadata.map.clone(),
        game_mode: report.metadata.game_mode.clone(),
        game_version: format!("{:?}", report.metadata.version),
        season: None,
        players,
    })
}


/// Persists a complete batch once. A second recording of the same arena is
/// ignored, so importing both teams' perspectives never doubles its weight.
pub async fn persist_batch(pool: &SqlitePool, batch: &ClanBattleContributionBatch) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO clan_battle_sample_battle
         (battle_key, region, played_at, map, game_mode, game_version, season, source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'local_replay')",
    )
    .bind(&batch.battle_key)
    .bind(&batch.region)
    .bind(&batch.played_at)
    .bind(&batch.map)
    .bind(&batch.game_mode)
    .bind(&batch.game_version)
    .bind(&batch.season)
    .execute(&mut *tx)
    .await?;

    if inserted.rows_affected() == 0 {
        tx.rollback().await?;
        return Ok(false);
    }

    for (slot, player) in batch.players.iter().enumerate() {
        let outcome = match player.outcome {
            ContributionOutcome::Win => "win",
            ContributionOutcome::Loss => "loss",
            ContributionOutcome::Draw => "draw",
        };
        sqlx::query(
            "INSERT INTO clan_battle_sample_ship (battle_key, slot, ship_id, damage, frags, outcome)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(&batch.battle_key)
        .bind(slot as i64)
        .bind(player.ship_id as i64)
        .bind(player.damage as i64)
        .bind(player.frags as i64)
        .bind(outcome)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(true)
}

/// Resolves each player's outcome against the winning team recorded in the replay.
fn contribution_for_player(
    player: &NormalizedPlayer,
    replay_result: &BattleResult,
) -> Option<ShipBattleContribution> {
    if player.is_bot || player.is_test_ship {
        return None;
    }

    let results = player.server_results.as_ref()?;
    let damage = results.damage?;
    let frags = u32::try_from(results.kills?).ok()?;
    let outcome = outcome_for_player(replay_result, player.team_id as i8);

    Some(ShipBattleContribution {
        ship_id: player.ship_id.raw(),
        damage,
        frags,
        outcome,
    })
}

fn outcome_for_player(result: &BattleResult, team_id: i8) -> ContributionOutcome {
    match result {
        BattleResult::Win(winning_team) | BattleResult::Loss(winning_team) => {
            if team_id == *winning_team { ContributionOutcome::Win } else { ContributionOutcome::Loss }
        }
        BattleResult::Draw => ContributionOutcome::Draw,
    }
}

#[cfg(test)]
mod tests {
    use super::{ContributionOutcome, outcome_for_player};
    use wows_replays::analyzer::battle_controller::BattleResult;

    #[test]
    fn each_players_result_is_resolved_from_the_winning_team() {
        let win = BattleResult::Win(0);
        let loss = BattleResult::Loss(1);

        assert_eq!(outcome_for_player(&win, 0), Some(ContributionOutcome::Win));
        assert_eq!(outcome_for_player(&win, 1), Some(ContributionOutcome::Loss));
        assert_eq!(outcome_for_player(&loss, 1), Some(ContributionOutcome::Win));
        assert_eq!(outcome_for_player(&loss, 0), Some(ContributionOutcome::Loss));
        assert_eq!(outcome_for_player(&BattleResult::Draw, 1), Some(ContributionOutcome::Draw));
    }
}
