//! Pure personal-rating (PR) computation, UI-free and IO-free. The toolkit
//! keeps the disk/network fetch helpers and the color mapping; this module
//! owns only the data model and the `calculate_pr` formula.

use std::collections::HashMap;

use serde::Deserialize;
use serde::Serialize;
use wows_replays::types::GameParamId;
use wows_core::rating_scope::{RatedBattle, RatingScope};

/// Re-exported from `wows-core`, which owns the band boundaries so a
/// consumer that only classifies a recorded PR does not need this crate.
pub use wows_core::game_types::PersonalRatingCategory;

/// Expected values for a single ship
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShipExpectedValues {
    pub average_damage_dealt: f64,
    pub average_frags: f64,
    pub win_rate: f64,
}

/// Root structure for the expected values JSON
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpectedValuesData {
    pub time: u64,
    pub data: HashMap<String, ShipExpectedValuesEntry>,
}

/// Entry in the expected values data - can be either actual values or an empty array
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ShipExpectedValuesEntry {
    Values(ShipExpectedValues),
    Empty(Vec<()>),
}

impl ShipExpectedValuesEntry {
    pub fn as_values(&self) -> Option<&ShipExpectedValues> {
        match self {
            ShipExpectedValuesEntry::Values(v) => Some(v),
            ShipExpectedValuesEntry::Empty(_) => None,
        }
    }
}

/// Result of a PR calculation
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PersonalRatingResult {
    pub pr: f64,
    pub category: PersonalRatingCategory,
    /// How the rating was reached. `None` for a rating read back from
    /// storage, which keeps only the number.
    pub breakdown: Option<PersonalRatingBreakdown>,
}

impl PersonalRatingResult {
    pub fn new(pr: f64) -> Self {
        Self { pr, category: PersonalRatingCategory::from_pr(pr), breakdown: None }
    }
}

/// The three terms of the PR formula, each an actual total against the
/// wows-numbers expectation for the same ships and battles.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct PersonalRatingBreakdown {
    pub damage: PersonalRatingTerm,
    pub frags: PersonalRatingTerm,
    pub wins: PersonalRatingTerm,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct PersonalRatingTerm {
    pub actual: f64,
    pub expected: f64,
    /// Points this term added to the rating.
    pub points: f64,
    /// Points the term adds when `actual` equals `expected`.
    pub points_at_expected: f64,
}

/// Rates one battle: the damage and frags a player recorded in it, and
/// whether their team won.
///
/// The single-battle shape is what the replay inspector, the replay index and
/// the live roster all rate against, so it lives here rather than being
/// assembled at each call site where the three could drift.
pub fn rate_single_battle(
    table: &PersonalRatingData,
    ship_id: GameParamId,
    damage: u64,
    frags: i64,
    is_win: bool,
) -> Option<PersonalRatingResult> {
    table.calculate_pr(&[ShipBattleStats { ship_id, battles: 1, damage, wins: u32::from(is_win), frags }])
}

/// Statistics for a single ship used in PR calculation
#[derive(Debug, Clone)]
pub struct ShipBattleStats {
    pub ship_id: GameParamId,
    pub battles: u32,
    pub damage: u64,
    pub wins: u32,
    pub frags: i64,
}

/// Manager for PR expected values data
#[derive(Debug, Default, Clone)]
pub struct PersonalRatingData {
    data: Option<ExpectedValuesData>,
    metadata: Option<ExpectedValuesMetadata>,
}

/// Optional provenance emitted beside locally generated expected-value tables.
/// Public WoWS Numbers tables do not publish sample counts, so those remain unknown.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExpectedValuesMetadata {
    pub generated_at: Option<u64>,
    pub source: Option<String>,
    pub region: Option<String>,
    pub mode: Option<String>,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub seasons: Vec<String>,
    #[serde(default)]
    pub ship_samples: HashMap<String, u64>,
}

/// Expected-value tables kept strictly separate by rated battle type.
/// Missing tables remain missing: a mode never borrows another mode's values.
#[derive(Debug, Default, Clone)]
pub struct PersonalRatingTables {
    pub random: Option<PersonalRatingData>,
    pub ranked: Option<PersonalRatingData>,
    pub clan: Option<PersonalRatingData>,
}

impl PersonalRatingTables {
    pub fn for_scope(&self, scope: RatingScope) -> Option<&PersonalRatingData> {
        match scope {
            RatingScope::Rated(RatedBattle::Random) => self.random.as_ref(),
            RatingScope::Rated(RatedBattle::Ranked) => self.ranked.as_ref(),
            RatingScope::Rated(RatedBattle::Clan) => self.clan.as_ref(),
            RatingScope::Unrated => None,
        }
    }

    pub fn has_any_loaded(&self) -> bool {
        [&self.random, &self.ranked, &self.clan].into_iter().flatten().any(PersonalRatingData::is_loaded)
    }

    pub fn random(&self) -> Option<&PersonalRatingData> {
        self.random.as_ref()
    }
}

impl PersonalRatingData {
    pub fn new() -> Self {
        Self { data: None, metadata: None }
    }

    /// Load expected values from parsed data
    pub fn load(&mut self, data: ExpectedValuesData) {
        self.data = Some(data);
        self.metadata = None;
    }

    /// Loads optional source metadata from a sidecar JSON document.
    pub fn load_metadata_from_bytes(&mut self, bytes: &[u8]) -> Result<(), serde_json::Error> {
        self.metadata = Some(serde_json::from_slice(bytes)?);
        Ok(())
    }

    /// The number of battle samples behind one ship's expected values, when known.
    pub fn sample_count(&self, ship_id: GameParamId) -> Option<u64> {
        self.metadata.as_ref()?.ship_samples.get(&ship_id.raw().to_string()).copied()
    }

    pub fn benchmark_region(&self) -> Option<&str> {
        self.metadata.as_ref()?.region.as_deref()
    }

    pub fn benchmark_mode(&self) -> Option<&str> {
        self.metadata.as_ref()?.mode.as_deref()
    }

    pub fn benchmark_source(&self) -> Option<&str> {
        self.metadata.as_ref()?.source.as_deref()
    }

    pub fn benchmark_game_versions(&self) -> &[String] {
        self.metadata.as_ref().map_or(&[], |metadata| metadata.game_versions.as_slice())
    }

    pub fn benchmark_seasons(&self) -> &[String] {
        self.metadata.as_ref().map_or(&[], |metadata| metadata.seasons.as_slice())
    }

    pub fn benchmark_game_version(&self) -> Option<String> {
        let versions = self.benchmark_game_versions();
        match versions {
            [version] => Some(version.clone()),
            [] => None,
            _ => Some(format!("Multiple versions ({})", versions.len())),
        }
    }

    pub fn benchmark_season(&self) -> Option<String> {
        let seasons = self.benchmark_seasons();
        match seasons {
            [season] => Some(season.clone()),
            [] => None,
            _ => Some(format!("Multiple seasons ({})", seasons.len())),
        }
    }

    /// Load expected values from the given data
    pub fn load_from_bytes(&mut self, bytes: &[u8]) -> Result<(), serde_json::Error> {
        let data: ExpectedValuesData = serde_json::from_slice(bytes)?;
        self.load(data);
        Ok(())
    }

    /// Check if data is loaded
    pub fn is_loaded(&self) -> bool {
        self.data.is_some()
    }

    /// Unix timestamp carried by the expected-values snapshot, when published.
    pub fn expected_values_timestamp(&self) -> Option<u64> {
        self.metadata.as_ref().and_then(|metadata| metadata.generated_at)
            .or_else(|| self.data.as_ref().map(|data| data.time))
    }

    /// How many ships the table carries expected values for. Zero for a
    /// loaded-but-empty payload, which rates nothing: is_loaded alone does
    /// not say whether there is anything to rate against.
    /// How many ships the table carries expected values for. Zero for a
    /// loaded-but-empty payload, which rates nothing: `is_loaded` alone does
    /// not say whether there is anything to rate against.
    pub fn ship_count(&self) -> usize {
        self.data.as_ref().map_or(0, |data| data.data.values().filter(|entry| entry.as_values().is_some()).count())
    }

    /// Get expected values for a ship by its ID
    pub fn get_ship_expected(&self, ship_id: GameParamId) -> Option<&ShipExpectedValues> {
        self.data.as_ref()?.data.get(&ship_id.raw().to_string())?.as_values()
    }

    /// Calculate PR for a collection of ship battle stats
    ///
    /// This follows the formula from wows-numbers.com:
    /// 1. Calculate sums of actual and expected values for each ship
    /// 2. Calculate ratios: rDmg, rFrags, rWins
    /// 3. Normalize: nDmg, nFrags, nWins
    /// 4. PR = 700*nDmg + 300*nFrags + 150*nWins
    pub fn calculate_pr(&self, stats: &[ShipBattleStats]) -> Option<PersonalRatingResult> {
        if stats.is_empty() {
            return None;
        }

        let mut total_actual_damage: f64 = 0.0;
        let mut total_actual_frags: f64 = 0.0;
        let mut total_actual_wins: f64 = 0.0;

        let mut total_expected_damage: f64 = 0.0;
        let mut total_expected_frags: f64 = 0.0;
        let mut total_expected_wins: f64 = 0.0;

        let mut valid_battles = 0u32;

        for ship_stats in stats {
            let Some(expected) = self.get_ship_expected(ship_stats.ship_id) else {
                // Skip ships without expected values
                continue;
            };

            let battles = ship_stats.battles as f64;
            valid_battles += ship_stats.battles;

            // Actual values
            total_actual_damage += ship_stats.damage as f64;
            total_actual_frags += ship_stats.frags as f64;
            total_actual_wins += ship_stats.wins as f64;

            // Expected values (multiply expected per-battle values by number of battles)
            total_expected_damage += expected.average_damage_dealt * battles;
            total_expected_frags += expected.average_frags * battles;
            total_expected_wins += (expected.win_rate / 100.0) * battles;
        }

        if valid_battles == 0 || total_expected_damage == 0.0 {
            return None;
        }

        // Step 2: Calculate ratios
        let r_dmg = total_actual_damage / total_expected_damage;
        let r_frags = total_actual_frags / total_expected_frags;
        let r_wins = total_actual_wins / total_expected_wins;

        // Step 3: Normalize
        let n_dmg = f64::max(0.0, (r_dmg - 0.4) / (1.0 - 0.4));
        let n_frags = f64::max(0.0, (r_frags - 0.1) / (1.0 - 0.1));
        let n_wins = f64::max(0.0, (r_wins - 0.7) / (1.0 - 0.7));

        // Step 4: Calculate PR
        let damage_points = 700.0 * n_dmg;
        let frag_points = 300.0 * n_frags;
        let win_points = 150.0 * n_wins;
        let pr = damage_points + frag_points + win_points;

        let breakdown = PersonalRatingBreakdown {
            damage: PersonalRatingTerm {
                actual: total_actual_damage,
                expected: total_expected_damage,
                points: damage_points,
                points_at_expected: 700.0,
            },
            frags: PersonalRatingTerm {
                actual: total_actual_frags,
                expected: total_expected_frags,
                points: frag_points,
                points_at_expected: 300.0,
            },
            wins: PersonalRatingTerm {
                actual: total_actual_wins,
                expected: total_expected_wins,
                points: win_points,
                points_at_expected: 150.0,
            },
        };

        Some(PersonalRatingResult { breakdown: Some(breakdown), ..PersonalRatingResult::new(pr) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal, self-contained expected-values fixture: one ship with clean
    /// round-number stats so the PR-at-expected-values case lands on 1150
    /// exactly.
    fn fixture_data() -> ExpectedValuesData {
        let mut data = HashMap::new();
        data.insert(
            "3374266064".to_string(),
            ShipExpectedValuesEntry::Values(ShipExpectedValues {
                average_damage_dealt: 50000.0,
                average_frags: 1.0,
                win_rate: 50.0,
            }),
        );
        data.insert("3330258928".to_string(), ShipExpectedValuesEntry::Empty(Vec::new()));
        ExpectedValuesData { time: 0, data }
    }

    fn loaded_pr_data() -> PersonalRatingData {
        let mut pr = PersonalRatingData::new();
        pr.load(fixture_data());
        pr
    }

    #[test]
    fn expected_values_metadata_exposes_sample_count_and_provenance() {
        let mut table = PersonalRatingData::new();
        table.load_from_bytes(br#"{"time":100,"data":{"42":{"average_damage_dealt":1.0,"average_frags":1.0,"win_rate":50.0}}}"#)
            .unwrap();
        table.load_metadata_from_bytes(br#"{"generated_at":200,"source":"local_replays","region":"na","mode":"clan_battles","game_versions":["v1"],"seasons":[],"ship_samples":{"42":7}}"#)
            .unwrap();
        assert_eq!(table.sample_count(42u64.into()), Some(7));
        assert_eq!(table.benchmark_region(), Some("na"));
        assert_eq!(table.benchmark_mode(), Some("clan_battles"));
        assert_eq!(table.benchmark_game_version(), Some("v1".to_owned()));
        assert_eq!(table.benchmark_season(), None);
        assert_eq!(table.expected_values_timestamp(), Some(200));
    }

    #[test]
    fn expected_values_are_selected_only_from_the_matching_mode() {
        use wows_core::rating_scope::{RatedBattle, RatingScope};
        let random = loaded_pr_data();
        let mut ranked = PersonalRatingData::new();
        let mut clan = PersonalRatingData::new();
        ranked.load(fixture_data());
        clan.load(fixture_data());
        let tables = PersonalRatingTables { random: Some(random), ranked: Some(ranked), clan: Some(clan) };
        assert!(tables.for_scope(RatingScope::Rated(RatedBattle::Random)).is_some());
        assert!(tables.for_scope(RatingScope::Rated(RatedBattle::Ranked)).is_some());
        assert!(tables.for_scope(RatingScope::Rated(RatedBattle::Clan)).is_some());
        assert!(tables.for_scope(RatingScope::Unrated).is_none());
    }

    #[test]
    fn a_missing_mode_table_never_falls_back_to_random() {
        use wows_core::rating_scope::{RatedBattle, RatingScope};
        let tables = PersonalRatingTables { random: Some(loaded_pr_data()), ranked: None, clan: None };
        assert!(tables.for_scope(RatingScope::Rated(RatedBattle::Random)).is_some());
        assert!(tables.for_scope(RatingScope::Rated(RatedBattle::Ranked)).is_none());
        assert!(tables.for_scope(RatingScope::Rated(RatedBattle::Clan)).is_none());
    }

    #[test]
    fn fixture_contains_ship() {
        let pr = loaded_pr_data();
        let ev = pr.get_ship_expected(GameParamId::from(3374266064u64));
        assert!(ev.is_some());
        let ev = ev.unwrap();
        assert_eq!(ev.average_damage_dealt, 50000.0);
        assert_eq!(ev.average_frags, 1.0);
        assert_eq!(ev.win_rate, 50.0);
    }

    #[test]
    fn empty_array_entries_return_none() {
        let pr = loaded_pr_data();
        let ev = pr.get_ship_expected(GameParamId::from(3330258928u64));
        assert!(ev.is_none(), "empty-array entries should return None");
    }

    #[test]
    fn missing_ship_returns_none() {
        let pr = loaded_pr_data();
        let ev = pr.get_ship_expected(GameParamId::from(9999999999u64));
        assert!(ev.is_none());
    }

    #[test]
    fn calculate_pr_empty_stats_returns_none() {
        let pr = loaded_pr_data();
        assert!(pr.calculate_pr(&[]).is_none());
    }

    #[test]
    fn calculate_pr_all_missing_ships_returns_none() {
        let pr = loaded_pr_data();
        let stats = [ShipBattleStats {
            ship_id: GameParamId::from(9999999999u64),
            battles: 10,
            damage: 500000,
            wins: 5,
            frags: 10,
        }];
        assert!(pr.calculate_pr(&stats).is_none());
    }

    #[test]
    fn calculate_pr_known_ship_lands_on_average() {
        let pr = loaded_pr_data();

        // Play exactly at expected values -> PR = 700 + 300 + 150 = 1150.
        let stats = [ShipBattleStats {
            ship_id: GameParamId::from(3374266064u64),
            battles: 100,
            damage: 5_000_000,
            wins: 50,
            frags: 100,
        }];
        let result = pr.calculate_pr(&stats).expect("should calculate PR");
        assert!((result.pr - 1150.0).abs() < 1e-6, "PR at expected values should be 1150, got {}", result.pr);
        assert_eq!(result.category, PersonalRatingCategory::Average);
    }

    /// The terms a hover lists must add back up to the rating it explains,
    /// and each must carry the totals it was computed from.
    #[test]
    fn the_breakdown_terms_sum_to_the_rating() {
        let pr = loaded_pr_data();
        let stats = [ShipBattleStats {
            ship_id: GameParamId::from(3374266064u64),
            battles: 2,
            damage: 160_000,
            wins: 1,
            frags: 1,
        }];

        let result = pr.calculate_pr(&stats).expect("should calculate PR");
        let breakdown = result.breakdown.expect("a computed rating keeps its terms");

        let sum = breakdown.damage.points + breakdown.frags.points + breakdown.wins.points;
        assert!((sum - result.pr).abs() < 1e-9, "terms sum to {sum}, rating is {}", result.pr);
        assert_eq!(breakdown.damage.actual, 160_000.0);
        assert_eq!(breakdown.damage.expected, 100_000.0);
        assert_eq!(breakdown.frags.expected, 2.0);
        assert!((breakdown.frags.points - 300.0 * (0.5 - 0.1) / 0.9).abs() < 1e-9);
        assert_eq!(breakdown.damage.points_at_expected, 700.0);
    }

    #[test]
    fn calculate_pr_zero_damage_gives_bad() {
        let pr = loaded_pr_data();

        let stats =
            [ShipBattleStats { ship_id: GameParamId::from(3374266064u64), battles: 100, damage: 0, wins: 0, frags: 0 }];
        let result = pr.calculate_pr(&stats).expect("should calculate PR");
        assert_eq!(result.pr, 0.0, "zero stats should give PR=0");
        assert_eq!(result.category, PersonalRatingCategory::Bad);
    }

    #[test]
    fn personal_rating_result_new() {
        let result = PersonalRatingResult::new(1500.0);
        assert_eq!(result.pr, 1500.0);
        assert_eq!(result.category, PersonalRatingCategory::Good);
    }

    #[test]
    fn unloaded_pr_data_returns_none() {
        let pr = PersonalRatingData::new();
        assert!(!pr.is_loaded());
        assert!(pr.get_ship_expected(GameParamId::from(3374266064u64)).is_none());
        let stats = [ShipBattleStats {
            ship_id: GameParamId::from(3374266064u64),
            battles: 10,
            damage: 100000,
            wins: 5,
            frags: 5,
        }];
        assert!(pr.calculate_pr(&stats).is_none());
    }
}
