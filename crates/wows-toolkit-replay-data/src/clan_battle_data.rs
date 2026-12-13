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
    pub ship_id: u32,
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
        "{}:{}:{:?}",
        region.as_deref().unwrap_or("unknown"),
        timestamp,
        arena_id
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

/// A replay verdict is relative to the recording player's team. Enemy players
/// receive the inverse outcome; allies and the recording player receive it as-is.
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
    let outcome = outcome_for_player(replay_result, player.relation.is_enemy())?;

    Some(ShipBattleContribution {
        ship_id: player.ship_id.raw(),
        damage,
        frags,
        outcome,
    })
}

fn outcome_for_player(result: &BattleResult, is_enemy: bool) -> Option<ContributionOutcome> {
    match (result, is_enemy) {
        (BattleResult::Win(_), false) | (BattleResult::Loss(_), true) => Some(ContributionOutcome::Win),
        (BattleResult::Loss(_), false) | (BattleResult::Win(_), true) => Some(ContributionOutcome::Loss),
        (BattleResult::Draw, _) => Some(ContributionOutcome::Draw),
    }
}

#[cfg(test)]
mod tests {
    use super::{ContributionOutcome, outcome_for_player};
    use wows_replays::analyzer::battle_controller::BattleResult;

    #[test]
    fn replaying_team_outcome_is_inverted_for_enemy_players() {
        let win = BattleResult::Win(Default::default());
        let loss = BattleResult::Loss(Default::default());

        assert_eq!(outcome_for_player(&win, false), Some(ContributionOutcome::Win));
        assert_eq!(outcome_for_player(&win, true), Some(ContributionOutcome::Loss));
        assert_eq!(outcome_for_player(&loss, false), Some(ContributionOutcome::Loss));
        assert_eq!(outcome_for_player(&loss, true), Some(ContributionOutcome::Win));
        assert_eq!(outcome_for_player(&BattleResult::Draw, true), Some(ContributionOutcome::Draw));
    }
}
