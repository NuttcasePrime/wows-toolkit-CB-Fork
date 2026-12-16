//! Privacy-preserving, replay-derived Clan Battles contribution records.
//!
//! This module deliberately emits no player names, account IDs, clan tags or
//! replay contents. A record represents one ship's result in one battle. The
//! caller persists the batch transactionally under its battle key so another
//! player's recording of the same battle cannot inflate the sample count.

use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use wows_core::rating_scope::{RatedBattle, RatingScope};
use wows_replay_insights::personal_rating::{ExpectedValuesData, ShipExpectedValues, ShipExpectedValuesEntry};
use wows_replays::analyzer::battle_controller::BattleResult;
use wows_replays::types::ArenaId;
use sqlx::Row;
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

/// Normalizes replay realm identifiers. The game uses "com" for NA.
fn normalized_region(realm: Option<&str>) -> Option<String> {
    let realm = realm?.trim();
    if realm.is_empty() { return None; }
    Some(if realm.eq_ignore_ascii_case("com") { "na".to_owned() } else { realm.to_ascii_lowercase() })
}

/// Whether a replay positively identifies the North American server.
pub fn is_na_realm(realm: Option<&str>) -> bool {
    normalized_region(realm).as_deref() == Some("na")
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
    let region = normalized_region(self_player.realm.as_deref());
    if region.as_deref() != Some("na") { return None; }
    let timestamp = report.metadata.timestamp.to_string();
    let battle_key = format!(
        "{}:{}:{}",
        region.as_deref().unwrap_or("unknown"),
        timestamp,
        arena_id.raw()
    );

    let result = report.metadata.resolved_battle_result()?;
    let players = report
        .players
        .iter()
        .filter_map(|player| contribution_for_player(player, &result))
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
        game_version: report.metadata.version.to_path(),
        season: None,
        players,
    })
}


/// Persists a complete batch once. A second recording of the same arena is
/// ignored, so importing both teams' perspectives never doubles its weight.
pub async fn persist_batch(pool: &SqlitePool, batch: &ClanBattleContributionBatch) -> Result<bool, sqlx::Error> {
    // Defense in depth: only the NA collector may populate this dataset.
    if batch.region.as_deref() != Some("na") { return Ok(false); }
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


/// Stores local-only player history for every human in a Clan Battle replay.
///
/// This is deliberately separate from the anonymized contribution batch above:
/// account IDs never enter the public expected-values dataset. Duplicate
/// perspectives share the battle/account key; a later perspective may fill an
/// MC value that the first perspective could not calculate.
pub async fn persist_local_player_history(
    pool: &SqlitePool,
    arena_id: ArenaId,
    report: &NormalizedBattleReport,
    expected_values_timestamp: Option<u64>,
) -> Result<u64, sqlx::Error> {
    if report.metadata.rating_scope() != RatingScope::Rated(RatedBattle::Clan) {
        return Ok(0);
    }

    let Some(self_player) = report.players.iter().find(|player| player.is_self) else {
        return Ok(0);
    };
    let Some(region) = normalized_region(self_player.realm.as_deref()).filter(|region| region == "na") else {
        return Ok(0);
    };
    let timestamp = report.metadata.timestamp.to_string();
    let battle_key = format!(
        "{}:{}:{}",
        region,
        timestamp,
        arena_id.raw()
    );
    let game_version = report.metadata.version.to_path();
    let mut tx = pool.begin().await?;
    let mut stored = 0_u64;

    for player in report.players.iter().filter(|player| !player.is_bot && !player.is_test_ship) {
        let account_id = player.db_id.raw() as i64;
        // Account zero is reserved for bots. Do not retain an unusable identity.
        if account_id == 0 {
            continue;
        }
        let damage = player.server_results.as_ref().and_then(|results| results.damage);
        let mc = player.match_contribution.as_ref().map(|result| result.mc).filter(|value| value.is_finite());
        let mc_version = player.match_contribution.as_ref().map(|result| format!("{:?}", result.version));
        sqlx::query(
            "INSERT INTO local_clan_battle_player_history
             (battle_key, account_id, ship_id, region, played_at, game_version,
              game_mode, damage, match_contribution, match_contribution_version, expected_values_timestamp)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'clan_battles', ?7, ?8, ?9, ?10)
             ON CONFLICT(battle_key, account_id) DO UPDATE SET
                damage = COALESCE(local_clan_battle_player_history.damage, excluded.damage),
                match_contribution = COALESCE(local_clan_battle_player_history.match_contribution, excluded.match_contribution),
                match_contribution_version = COALESCE(local_clan_battle_player_history.match_contribution_version, excluded.match_contribution_version),
                expected_values_timestamp = COALESCE(local_clan_battle_player_history.expected_values_timestamp, excluded.expected_values_timestamp)",
        )
        .bind(&battle_key)
        .bind(account_id)
        .bind(player.ship_id.raw() as i64)
        .bind(&region)
        .bind(&timestamp)
        .bind(&game_version)
        .bind(damage.map(|value| value as i64))
        .bind(mc)
        .bind(mc_version)
        .bind(expected_values_timestamp.filter(|_| mc.is_some()).map(|value| value as i64))
        .execute(&mut *tx)
        .await?;
        stored += 1;
    }

    tx.commit().await?;
    Ok(stored)
}

/// Compact historical context for one player in one ship, drawn only from
/// this installation's locally indexed Clan Battle replays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocalPlayerShipHistory {
    pub total_matches: u64,
    pub recent_matches: u64,
    pub average_damage: Option<f64>,
    pub average_match_contribution: Option<f64>,
    /// Percent change in the latest five matches versus the preceding five.
    pub recent_damage_change_pct: Option<f64>,
    pub recent_mc_change_pct: Option<f64>,
}

/// Reads the local-only history for one account/ship/region combination.
/// No player names or clan metadata are involved.
pub async fn local_player_ship_history(
    pool: &SqlitePool,
    account_id: u64,
    ship_id: u64,
    region: Option<&str>,
    before_timestamp: &str,
    mc_version: Option<&str>,
    expected_values_timestamp: Option<u64>,
) -> Result<LocalPlayerShipHistory, sqlx::Error> {
    let summary = sqlx::query(
        "SELECT COUNT(*) AS matches, AVG(CAST(damage AS REAL)) AS average_damage,
                AVG(CASE WHEN match_contribution_version = ?4 AND expected_values_timestamp = ?5
                         THEN match_contribution END) AS average_mc
         FROM local_clan_battle_player_history
         WHERE account_id = ?1 AND ship_id = ?2 AND region IS ?3
           AND game_mode = 'clan_battles' AND played_at < ?6",
    )
    .bind(account_id as i64)
    .bind(ship_id as i64)
    .bind(region)
    .bind(mc_version)
    .bind(expected_values_timestamp.map(|value| value as i64))
    .bind(before_timestamp)
    .fetch_one(pool)
    .await?;
    let total_matches: i64 = summary.try_get("matches")?;
    let average_damage: Option<f64> = summary.try_get("average_damage")?;
    let average_match_contribution: Option<f64> = summary.try_get("average_mc")?;

    let recent = sqlx::query(
        "SELECT damage,
                CASE WHEN match_contribution_version = ?4 AND expected_values_timestamp = ?5
                     THEN match_contribution END AS match_contribution
         FROM local_clan_battle_player_history
         WHERE account_id = ?1 AND ship_id = ?2 AND region IS ?3
           AND game_mode = 'clan_battles' AND played_at < ?6
         ORDER BY played_at DESC, battle_key DESC LIMIT 10",
    )
    .bind(account_id as i64)
    .bind(ship_id as i64)
    .bind(region)
    .bind(mc_version)
    .bind(expected_values_timestamp.map(|value| value as i64))
    .bind(before_timestamp)
    .fetch_all(pool)
    .await?;

    let values: Vec<(Option<f64>, Option<f64>)> = recent
        .iter()
        .map(|row| {
            Ok((
                row.try_get::<Option<i64>, _>("damage")?.map(|value| value as f64),
                row.try_get::<Option<f64>, _>("match_contribution")?,
            ))
        })
        .collect::<Result<_, sqlx::Error>>()?;
    let recent_damage_change_pct = recent_change(&values, |value| value.0);
    let recent_mc_change_pct = recent_change(&values, |value| value.1);

    Ok(LocalPlayerShipHistory {
        total_matches: total_matches.max(0) as u64,
        recent_matches: values.len().min(5) as u64,
        average_damage,
        average_match_contribution,
        recent_damage_change_pct,
        recent_mc_change_pct,
    })
}

/// Compares the latest five available values with the preceding five.
/// Missing metric values are skipped independently; fewer than five in either
/// window means there is not enough context to claim a trend.
fn recent_change(
    values: &[(Option<f64>, Option<f64>)],
    metric: impl Fn(&(Option<f64>, Option<f64>)) -> Option<f64>,
) -> Option<f64> {
    let recent: Vec<f64> = values.iter().take(5).filter_map(&metric).collect();
    let previous: Vec<f64> = values.iter().skip(5).take(5).filter_map(&metric).collect();
    if recent.len() < 5 || previous.len() < 5 {
        return None;
    }
    let recent_average = recent.iter().sum::<f64>() / recent.len() as f64;
    let previous_average = previous.iter().sum::<f64>() / previous.len() as f64;
    (previous_average > 0.0).then_some((recent_average - previous_average) / previous_average * 100.0)
}

/// Builds the runtime Clan Battles expected-values table from local replay samples.
///
/// The table uses the exact same fields and win-rate units as the Wargaming
/// generator. A low sample threshold is allowed deliberately: sample quality
/// is reported separately and never changes PR/MC calculations.
pub async fn generate_expected_values(
    pool: &SqlitePool,
    region: &str,
    min_battles_per_ship: u32,
    output_path: &Path,
) -> Result<usize, Box<dyn std::error::Error + Send + Sync>> {
    let aggregates = sqlx::query(
        "SELECT ship_id, COUNT(*) AS battles,
                AVG(CAST(damage AS REAL)) AS average_damage,
                AVG(CAST(frags AS REAL)) AS average_frags,
                SUM(CASE WHEN outcome = 'win' THEN 1 ELSE 0 END) AS wins
         FROM clan_battle_sample_ship AS sample
         INNER JOIN clan_battle_sample_battle AS battle USING (battle_key)
         WHERE battle.region = ?1
         GROUP BY ship_id
         HAVING COUNT(*) >= ?2
         ORDER BY ship_id",
    )
    .bind(region)
    .bind(min_battles_per_ship as i64)
    .fetch_all(pool)
    .await?;

    let mut data = HashMap::new();
    let mut ship_samples = HashMap::new();
    let mut ship_battles = 0_i64;
    for aggregate in &aggregates {
        let ship_id: i64 = aggregate.try_get("ship_id")?;
        let battles: i64 = aggregate.try_get("battles")?;
        let average_damage: f64 = aggregate.try_get("average_damage")?;
        let average_frags: f64 = aggregate.try_get("average_frags")?;
        let wins: i64 = aggregate.try_get("wins")?;
        ship_battles += battles;
        data.insert(
            ship_id.to_string(),
            ShipExpectedValuesEntry::Values(ShipExpectedValues {
                average_damage_dealt: average_damage,
                average_frags,
                win_rate: wins as f64 / battles as f64 * 100.0,
            }),
        );
        ship_samples.insert(ship_id.to_string(), battles);
    }

    let sample_battles: i64 = sqlx::query("SELECT COUNT(*) AS battles FROM clan_battle_sample_battle WHERE region = ?1")
        .bind(region)
        .fetch_one(pool)
        .await?
        .try_get("battles")?;
    let game_versions: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT game_version FROM clan_battle_sample_battle WHERE region = ?1 ORDER BY game_version",
    ).bind(region).fetch_all(pool).await?;
    let seasons: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT season FROM clan_battle_sample_battle
         WHERE region = ?1 AND season IS NOT NULL ORDER BY season",
    ).bind(region).fetch_all(pool).await?;

    let generated_at = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let table = ExpectedValuesData { time: generated_at, data };
    let metadata = serde_json::json!({
        "generated_at": generated_at,
        "source": "local_replays",
        "region": region,
        "mode": "clan_battles",
        "minimum_battles_per_ship": min_battles_per_ship,
        "ships_with_values": aggregates.len(),
        "sample_battles": sample_battles,
        "ship_battles": ship_battles,
        "ship_samples": ship_samples,
        "game_versions": game_versions,
        "seasons": seasons,
        "confidence_note": "Local replay sample; confidence is independent of rating values."
    });

    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(output_path, serde_json::to_vec_pretty(&table)?)?;
    let metadata_path = output_path.with_file_name(format!("expected_values_{region}_metadata.json"));
    std::fs::write(metadata_path, serde_json::to_vec_pretty(&metadata)?)?;

    Ok(aggregates.len())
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
    use super::{
        ClanBattleContributionBatch, ContributionOutcome, ShipBattleContribution, generate_expected_values,
        outcome_for_player, persist_batch, local_player_ship_history,
    };
    use wows_replay_insights::personal_rating::ExpectedValuesData;
    use wows_replays::analyzer::battle_controller::BattleResult;

    #[test]
    fn only_a_known_na_realm_is_eligible_for_clan_battle_tracking() {
        use super::is_na_realm;
        assert!(is_na_realm(Some("com")));
        assert!(is_na_realm(Some("COM")));
        assert!(is_na_realm(Some("na")));
        assert!(is_na_realm(Some(" NA ")));
        assert!(!is_na_realm(Some("eu")));
        assert!(!is_na_realm(Some("asia")));
        assert!(!is_na_realm(None));
        assert!(!is_na_realm(Some("  ")));
    }

    #[test]
    fn collector_rejects_foreign_and_unknown_clan_battle_replays() {
        use super::collect_clan_battle;
        use wows_replays::types::ArenaId;

        let mut report = crate::test_support::fixture_normalized_battle_report();
        report.metadata.game_type = "ClanBattle".to_owned();
        report.metadata.match_group = "clan".to_owned();
        report.players.iter_mut().find(|player| player.is_self).unwrap().realm = Some("eu".to_owned());
        assert!(collect_clan_battle(ArenaId::new(1), &report).is_none());

        report.players.iter_mut().find(|player| player.is_self).unwrap().realm = None;
        assert!(collect_clan_battle(ArenaId::new(1), &report).is_none());
    }

    #[test]
    fn each_players_result_is_resolved_from_the_winning_team() {
        let win = BattleResult::Win(0);
        let loss = BattleResult::Loss(1);

        assert_eq!(outcome_for_player(&win, 0), ContributionOutcome::Win);
        assert_eq!(outcome_for_player(&win, 1), ContributionOutcome::Loss);
        assert_eq!(outcome_for_player(&loss, 1), ContributionOutcome::Win);
        assert_eq!(outcome_for_player(&loss, 0), ContributionOutcome::Loss);
        assert_eq!(outcome_for_player(&BattleResult::Draw, 1), ContributionOutcome::Draw);
    }

    #[test]
    fn duplicate_perspectives_do_not_double_count_and_generate_runtime_table() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            // Exercise the production database-opening path so this test
            // verifies that the embedded migration creates the sample tables.
            let directory = tempfile::tempdir().unwrap();
            let database = directory.path().join("clan-battle-test.sqlite");
            let pool = wows_toolkit_config::open_db_at(&database).await.unwrap();
            let batch = ClanBattleContributionBatch {
                battle_key: "na:2026-12-13T00:00:00Z:12345".to_owned(),
                region: Some("na".to_owned()),
                played_at: "2026-12-13T00:00:00Z".to_owned(),
                map: "53_Shoreside".to_owned(),
                game_mode: "cvc_domination".to_owned(),
                game_version: "test".to_owned(),
                season: None,
                players: vec![ShipBattleContribution {
                    ship_id: 1,
                    damage: 12_000,
                    frags: 2,
                    outcome: ContributionOutcome::Win,
                }],
            };

            let mut foreign_region = batch.clone();
            foreign_region.region = Some("eu".to_owned());
            assert!(!persist_batch(&pool, &foreign_region).await.unwrap());
            let mut unknown_region = batch.clone();
            unknown_region.region = None;
            assert!(!persist_batch(&pool, &unknown_region).await.unwrap());

            assert!(persist_batch(&pool, &batch).await.unwrap());
            let mut other_perspective = batch.clone();
            other_perspective.players[0].damage = 99_999;
            assert!(!persist_batch(&pool, &other_perspective).await.unwrap());

            let output = directory.path().join("expected_values_na_clan_battles.json");
            assert_eq!(generate_expected_values(&pool, "na", 1, &output).await.unwrap(), 1);

            let bytes = std::fs::read(output).unwrap();
            let table: ExpectedValuesData = serde_json::from_slice(&bytes).unwrap();
            let expected = table.data.get("1").unwrap().as_values().unwrap();
            assert_eq!(expected.average_damage_dealt, 12_000.0);
            assert_eq!(expected.average_frags, 2.0);
            assert_eq!(expected.win_rate, 100.0);
        });
    }
    #[test]
    fn local_player_history_summarizes_prior_matches_and_snapshot_matched_mc() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let pool = wows_toolkit_config::open_db_at(&directory.path().join("history.sqlite")).await.unwrap();
            for index in 0..10_i64 {
                let damage = if index < 5 { 100_i64 } else { 200_i64 };
                let mc = if index < 5 { 1_000.0_f64 } else { 1_200.0_f64 };
                let played_at = format!("2026-12-01T00:{index:02}:00Z");
                sqlx::query(
                    "INSERT INTO local_clan_battle_player_history
                     (battle_key, account_id, ship_id, region, played_at, game_version,
                      game_mode, damage, match_contribution, match_contribution_version, expected_values_timestamp)
                     VALUES (?1, 42, 7, 'na', ?2, 'test', 'clan_battles', ?3, ?4, 'v1', 123)",
                )
                .bind(format!("battle-{index}"))
                .bind(played_at)
                .bind(damage)
                .bind(mc)
                .execute(&pool)
                .await
                .unwrap();
            }
            // The current match must not appear in its own historical tooltip.
            sqlx::query(
                "INSERT INTO local_clan_battle_player_history
                 (battle_key, account_id, ship_id, region, played_at, game_version,
                  game_mode, damage, match_contribution, match_contribution_version, expected_values_timestamp)
                 VALUES ('current', 42, 7, 'na', '2026-12-02T00:00:00Z', 'test',
                         'clan_battles', 999, 9999, 'v1', 123)",
            )
            .execute(&pool)
            .await
            .unwrap();

            let history = local_player_ship_history(
                &pool, 42, 7, Some("na"), "2026-12-02T00:00:00Z", Some("v1"), Some(123),
            )
            .await
            .unwrap();
            assert_eq!(history.total_matches, 10);
            assert_eq!(history.recent_matches, 5);
            assert_eq!(history.average_damage, Some(150.0));
            assert_eq!(history.average_match_contribution, Some(1_100.0));
            assert_eq!(history.recent_damage_change_pct, Some(100.0));
            assert_eq!(history.recent_mc_change_pct, Some(20.0));

            let different_snapshot = local_player_ship_history(
                &pool, 42, 7, Some("na"), "2026-12-02T00:00:00Z", Some("v1"), Some(456),
            )
            .await
            .unwrap();
            assert_eq!(different_snapshot.average_damage, Some(150.0));
            assert_eq!(different_snapshot.average_match_contribution, None);
            assert_eq!(different_snapshot.recent_mc_change_pct, None);
        });
    }


    #[test]
    fn migration_normalizes_legacy_versions_and_removes_non_na_tracking_rows() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let pool = wows_toolkit_config::open_db_at(&directory.path().join("migration.sqlite")).await.unwrap();
            let legacy_version = "Version { major: 15, minor: 4, patch: 0, build: Some(11965230) }";
            for (battle_key, region) in [
                ("na-legacy", Some("na")),
                ("na-uppercase", Some(" NA ")),
                ("com-legacy", Some("com")),
                ("eu-legacy", Some("eu")),
                ("unknown-legacy", None),
            ] {
                sqlx::query("INSERT INTO clan_battle_sample_battle (battle_key, region, played_at, map, game_mode, game_version) VALUES (?1, ?2, '2026-12-01T00:00:00Z', 'map', 'cvc_domination', ?3)")
                    .bind(battle_key).bind(region).bind(legacy_version).execute(&pool).await.unwrap();
                sqlx::query("INSERT INTO local_clan_battle_player_history (battle_key, account_id, ship_id, region, played_at, game_version) VALUES (?1, ?2, 7, ?3, '2026-12-01T00:00:00Z', ?4)")
                    .bind(battle_key).bind(match battle_key {
                    "na-legacy" => 42_i64,
                    "na-uppercase" => 45_i64,
                    "com-legacy" => 46_i64,
                    "eu-legacy" => 43_i64,
                    _ => 44_i64,
                })
                    .bind(region).bind(legacy_version).execute(&pool).await.unwrap();
                sqlx::query("INSERT INTO clan_battle_sample_ship (battle_key, slot, ship_id, damage, frags, outcome) VALUES (?1, 0, 7, 1000, 1, 'win')")
                    .bind(battle_key).execute(&pool).await.unwrap();
            }
            sqlx::raw_sql(include_str!("../../wows-toolkit-config/migrations/032_na_clan_battle_data_and_versions.sql"))
                .execute(&pool).await.unwrap();
            let sample_version: String = sqlx::query_scalar("SELECT game_version FROM clan_battle_sample_battle WHERE battle_key = 'na-legacy'").fetch_one(&pool).await.unwrap();
            let history_version: String = sqlx::query_scalar("SELECT game_version FROM local_clan_battle_player_history WHERE battle_key = 'na-legacy'").fetch_one(&pool).await.unwrap();
            assert_eq!(sample_version, "15.4.0");
            assert_eq!(history_version, "15.4.0");
            let canonical_versions: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM clan_battle_sample_battle WHERE game_version = '15.4.0'",
            ).fetch_one(&pool).await.unwrap();
            assert_eq!(canonical_versions, 3);
            let sample_battles: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clan_battle_sample_battle").fetch_one(&pool).await.unwrap();
            let sample_ships: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clan_battle_sample_ship").fetch_one(&pool).await.unwrap();
            let player_history: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM local_clan_battle_player_history").fetch_one(&pool).await.unwrap();
            assert_eq!(sample_battles, 3);
            assert_eq!(sample_ships, 3);
            assert_eq!(player_history, 3);
        });
    }
}
