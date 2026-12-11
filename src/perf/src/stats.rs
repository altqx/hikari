use serde::Serialize;

/// Nearest-rank percentile of sorted samples, `p` in (0, 100].
pub fn nearest_rank(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = (p / 100.0 * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Distribution {
    pub samples: usize,
    pub p50: f64,
    pub p95: f64,
    pub max: f64,
}

pub fn distribution_of(mut samples: Vec<f64>) -> Distribution {
    samples.sort_by(f64::total_cmp);
    Distribution {
        samples: samples.len(),
        p50: nearest_rank(&samples, 50.0),
        p95: nearest_rank(&samples, 95.0),
        max: samples.last().copied().unwrap_or(0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // parity: PerfHarness.NearestRankPercentiles
    // parity: PerfTrace.DistributionUsesNearestRank
    #[test]
    fn distribution_uses_nearest_rank() {
        let d = distribution_of((1..=20).rev().map(f64::from).collect());
        assert_eq!(d.samples, 20);
        assert_eq!(d.p50, 10.0);
        assert_eq!(d.p95, 19.0);
        assert_eq!(d.max, 20.0);
    }
}
