//! Confidence in a per-battle PR/MC result, independent of the rating itself.
//!
//! Benchmark and replay-quality subscores remain separately inspectable.
//! Unknown benchmark metadata is neutral (and explicitly marked unknown), not
//! treated as zero. A mode mismatch means the benchmark is inapplicable.

/// Increment when the confidence methodology or weights change.
pub const CONFIDENCE_MODEL_VERSION: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfidenceLabel { Low, Moderate, High }

impl ConfidenceLabel {
    pub const fn name(self) -> &'static str {
        match self { Self::Low => "Low", Self::Moderate => "Moderate", Self::High => "High" }
    }
}

/// Objective evidence available for the benchmark and the replay being rated.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfidenceInputs {
    pub sample_count: Option<u64>,
    pub benchmark_age_days: Option<f64>,
    pub game_version_matches: Option<bool>,
    pub region_matches: Option<bool>,
    pub mode_matches: bool,
    pub benchmark_metric_coverage: f64,
    pub replay_complete: bool,
    pub match_metric_coverage: f64,
    pub benchmark_source: Option<String>,
    pub benchmark_mode: Option<String>,
    pub benchmark_region: Option<String>,
    pub benchmark_game_version: Option<String>,
    pub benchmark_season: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConfidenceFactor {
    pub name: &'static str,
    pub score: f64,
    pub weight: f64,
    pub known: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConfidenceAssessment {
    /// A reproducible index from 0 to 10, not a probability.
    pub score: f64,
    pub label: ConfidenceLabel,
    pub benchmark_score: f64,
    pub match_quality_score: f64,
    /// Raw sample count is kept alongside its score; absence means unknown.
    pub sample_count: Option<u64>,
    pub benchmark_age_days: Option<f64>,
    pub factors: Vec<ConfidenceFactor>,
    pub benchmark_source: Option<String>,
    pub benchmark_mode: Option<String>,
    pub benchmark_region: Option<String>,
    pub benchmark_game_version: Option<String>,
    pub benchmark_season: Option<String>,
}

impl ConfidenceAssessment {
    pub fn calculate(input: ConfidenceInputs) -> Option<Self> {
        if !input.mode_matches { return None; }
        let coverage = |value: f64| value.clamp(0.0, 1.0) * 10.0;
        let sample_score = input.sample_count.map(sample_count_score);
        let benchmark_age_days = input.benchmark_age_days.filter(|age| age.is_finite() && *age >= 0.0);
        let age_score = benchmark_age_days.map(recency_score);
        let version_score = input.game_version_matches.map(|v| if v { 10.0 } else { 2.0 });
        let region_score = input.region_matches.map(|v| if v { 10.0 } else { 2.0 });

        // Unknown fields are neutral, not zero. Their known flag allows the
        // tooltip to explain what the source does not publish.
        let benchmark_factors = [
            ("Sample count", sample_score.unwrap_or(5.0), 0.60, sample_score.is_some()),
            ("Recency", age_score.unwrap_or(5.0), 0.10, age_score.is_some()),
            ("Game version", version_score.unwrap_or(5.0), 0.10, version_score.is_some()),
            ("Region", region_score.unwrap_or(5.0), 0.10, region_score.is_some()),
            ("Mode match", 10.0, 0.05, true),
            ("Benchmark metric coverage", coverage(input.benchmark_metric_coverage), 0.05, true),
        ];
        let benchmark_score = weighted_geometric_mean(&benchmark_factors);
        let replay_score = if input.replay_complete { 10.0 } else { 3.0 };
        let match_factors = [
            ("Replay completeness", replay_score, 0.60, true),
            ("Match metric coverage", coverage(input.match_metric_coverage), 0.40, true),
        ];
        let match_quality_score = weighted_average(&match_factors);

        // Harmonic mean prevents a strong benchmark masking an incomplete
        // replay, or vice versa.
        let combined_score = (if benchmark_score + match_quality_score > 0.0 {
            2.0 * benchmark_score * match_quality_score / (benchmark_score + match_quality_score)
        } else { 0.0 }).clamp(0.0, 10.0);
        // A large sample from the wrong region is still the wrong benchmark.
        // Keep the mismatch visible in the factor breakdown and cap the overall
        // confidence at Low rather than letting sample volume hide it.
        let mut score = combined_score;
        if input.region_matches == Some(false) { score = score.min(3.9); }
        if input.game_version_matches == Some(false) { score = score.min(6.9); }
        // Unknown sample volume cannot support a High confidence claim.
        if sample_score.is_none() { score = score.min(6.9); }

        let label = if score >= 7.0 { ConfidenceLabel::High }
            else if score >= 4.0 { ConfidenceLabel::Moderate }
            else { ConfidenceLabel::Low };

        let factors = benchmark_factors.into_iter().chain(match_factors)
            .map(|(name, score, weight, known)| ConfidenceFactor { name, score, weight, known })
            .collect();
        Some(Self {
            score, label, benchmark_score, match_quality_score,
            sample_count: input.sample_count,
            benchmark_age_days,
            factors,
            benchmark_source: input.benchmark_source,
            benchmark_mode: input.benchmark_mode,
            benchmark_region: input.benchmark_region,
            benchmark_game_version: input.benchmark_game_version,
            benchmark_season: input.benchmark_season,
        })
    }
}

/// A continuous, saturating sample-size curve; no arbitrary minimum cutoff.
fn sample_count_score(count: u64) -> f64 {
    10.0 * count as f64 / (count as f64 + 50.0)
}

/// Recent benchmarks retain more weight; old ones decay gradually.
fn recency_score(age_days: f64) -> f64 {
    if !age_days.is_finite() || age_days < 0.0 { return 5.0; }
    10.0 * (-(age_days / 180.0)).exp()
}

fn weighted_geometric_mean(factors: &[(&str, f64, f64, bool)]) -> f64 {
    if factors.iter().any(|(_, score, _, _)| *score <= 0.0) {
        return 0.0;
    }
    factors.iter().map(|(_, score, weight, _)| score.ln() * *weight).sum::<f64>().exp()
}

fn weighted_average(factors: &[(&str, f64, f64, bool)]) -> f64 {
    let weight: f64 = factors.iter().map(|(_, _, weight, _)| *weight).sum();
    factors.iter().map(|(_, score, weight, _)| *score * *weight).sum::<f64>() / weight
}

#[cfg(test)]
mod tests {
    use super::{ConfidenceAssessment, ConfidenceInputs, ConfidenceLabel, sample_count_score};

    fn baseline() -> ConfidenceInputs {
        ConfidenceInputs {
            sample_count: Some(100), benchmark_age_days: Some(14.0),
            game_version_matches: Some(true), region_matches: Some(true),
            mode_matches: true, benchmark_metric_coverage: 1.0,
            replay_complete: true, match_metric_coverage: 1.0,
            benchmark_source: Some("fixture".to_owned()),
            benchmark_mode: Some("random".to_owned()),
            benchmark_region: Some("na".to_owned()),
            benchmark_game_version: None,
            benchmark_season: None,
        }
    }

    #[test]
    fn recent_well_sampled_complete_evidence_is_high_confidence() {
        let result = ConfidenceAssessment::calculate(baseline()).unwrap();
        assert_eq!(result.label, ConfidenceLabel::High);
        assert!(result.score > 7.0);
    }

    #[test]
    fn five_samples_remain_low_even_with_other_benchmark_factors_looking_good() {
        let mut input = baseline();
        input.sample_count = Some(5);
        let result = ConfidenceAssessment::calculate(input).unwrap();
        assert_eq!(result.label, ConfidenceLabel::Low);
    }

    #[test]
    fn sample_size_degrades_continuously() {
        assert!(sample_count_score(5) < sample_count_score(6));
        assert!(sample_count_score(20) > sample_count_score(5));
        assert!(sample_count_score(500) < 10.0);
    }

    #[test]
    fn unknown_metadata_is_neutral_and_marked_unknown() {
        let mut input = baseline();
        input.sample_count = None;
        input.benchmark_age_days = Some(f64::NAN);
        input.region_matches = None;
        let result = ConfidenceAssessment::calculate(input).unwrap();
        assert!(result.factors.iter().any(|f| f.name == "Sample count" && !f.known));
        assert!(result.factors.iter().any(|f| f.name == "Region" && !f.known));
        assert!(result.factors.iter().any(|f| f.name == "Recency" && !f.known));
        assert_eq!(result.benchmark_age_days, None);
    }

    #[test]
    fn unknown_sample_count_cannot_be_high_confidence() {
        let mut input = baseline();
        input.sample_count = None;
        let result = ConfidenceAssessment::calculate(input).unwrap();
        assert_eq!(result.label, ConfidenceLabel::Moderate);
        assert!(result.score <= 6.9);
    }

    #[test]
    fn all_unknown_benchmark_evidence_stays_below_high() {
        let mut input = baseline();
        input.sample_count = None;
        input.benchmark_age_days = None;
        input.game_version_matches = None;
        input.region_matches = None;
        let result = ConfidenceAssessment::calculate(input).unwrap();
        assert_eq!(result.label, ConfidenceLabel::Moderate);
        assert!(result.score <= 6.9);
    }

    #[test]
    fn a_known_large_sample_can_still_reach_high_confidence() {
        let mut input = baseline();
        input.sample_count = Some(100_000);
        let result = ConfidenceAssessment::calculate(input).unwrap();
        assert_eq!(result.label, ConfidenceLabel::High);
        assert!(result.score > 7.0);
    }

    #[test]
    fn a_large_sample_from_the_wrong_region_cannot_be_high_confidence() {
        let mut input = baseline();
        input.sample_count = Some(100_000);
        input.region_matches = Some(false);
        let result = ConfidenceAssessment::calculate(input).unwrap();
        assert_eq!(result.label, ConfidenceLabel::Low);
        assert!(result.score <= 3.9);
    }

    #[test]
    fn a_known_game_version_mismatch_cannot_be_high_confidence() {
        let mut input = baseline();
        input.sample_count = Some(100_000);
        input.game_version_matches = Some(false);
        let result = ConfidenceAssessment::calculate(input).unwrap();
        assert_eq!(result.label, ConfidenceLabel::Moderate);
        assert!(result.score <= 6.9);
    }

    #[test]
    fn wrong_mode_is_inapplicable() {
        let mut input = baseline();
        input.mode_matches = false;
        assert!(ConfidenceAssessment::calculate(input).is_none());
    }

    #[test]
    fn incomplete_replay_reduces_confidence() {
        let complete = ConfidenceAssessment::calculate(baseline()).unwrap();
        let mut input = baseline();
        input.replay_complete = false;
        let incomplete = ConfidenceAssessment::calculate(input).unwrap();
        assert!(incomplete.score < complete.score);
    }
}
