//! Stick drift analysis: statistics of each stick axis at rest.

use super::common::*;
use super::Verdict;
use crate::model::{A_LT, A_LSX, A_LSY, A_RSX, A_RSY, A_RT, PadFrame};
use serde::Serialize;
use std::collections::VecDeque;

/// Verdict thresholds, all in normalized axis units (1.0 = full deflection).
#[derive(Clone, Copy, Debug)]
pub struct DriftThresholds {
    /// stddev above this -> warn.
    pub warn_std: f32,
    /// stddev above this -> fail.
    pub fail_std: f32,
    /// |mean offset| above this -> fail.
    pub fail_mean: f32,
}

impl Default for DriftThresholds {
    fn default() -> Self {
        DriftThresholds {
            warn_std: 0.004, // 0.4%
            fail_std: 0.012, // 1.2%
            fail_mean: 0.02, // 2% offset
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct AxisStats {
    pub mean: f32,
    pub stddev: f32,
    pub min: f32,
    pub max: f32,
    pub peak_to_peak: f32,
    /// Worst-case |value - mean| observed.
    pub max_dev: f32,
    /// Fraction of samples outside +/- 1% of center.
    pub pct_outside_1pct: f32,
    /// Drift score: max(|mean|, 3*stddev). Drives the verdict.
    pub score: f32,
}

impl AxisStats {
    fn compute(values: &[f32]) -> Self {
        if values.is_empty() {
            return AxisStats {
                mean: 0.0,
                stddev: 0.0,
                min: 0.0,
                max: 0.0,
                peak_to_peak: 0.0,
                max_dev: 0.0,
                pct_outside_1pct: 0.0,
                score: 0.0,
            };
        }
        let m = mean(values);
        let sd = stddev(values, m);
        let min = values.iter().fold(f32::INFINITY, |a, &b| a.min(b));
        let max = values.iter().fold(f32::NEG_INFINITY, |a, &b| a.max(b));
        let max_dev = values.iter().fold(0.0f32, |a, &b| a.max((b - m).abs()));
        let outside = values.iter().filter(|&&v| v.abs() > 0.01).count();
        AxisStats {
            mean: m,
            stddev: sd,
            min,
            max,
            peak_to_peak: max - min,
            max_dev,
            pct_outside_1pct: outside as f32 / values.len() as f32 * 100.0,
            score: m.abs().max(sd * 3.0),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct DriftReport {
    /// [LS X, LS Y, RS X, RS Y, L2, R2]
    pub axes: [AxisStats; 6],
    pub verdict: Verdict,
    pub sample_count: usize,
    pub duration_secs: f64,
}

pub const DRIFT_AXES: [usize; 6] = [A_LSX, A_LSY, A_RSX, A_RSY, A_LT, A_RT];
pub const DRIFT_AXIS_NAMES: [&str; 6] = ["LS X", "LS Y", "RS X", "RS Y", "L2", "R2"];

/// Analyze stick drift over the given frame window.
pub fn analyze_drift(
    history: &VecDeque<PadFrame>,
    t0: u64,
    t1: u64,
    thresholds: DriftThresholds,
) -> DriftReport {
    let frames: Vec<&PadFrame> = frames_in(history, t0, t1).collect();
    let mut axes = [AxisStats::compute(&[]); 6];
    for (i, &ax) in DRIFT_AXES.iter().enumerate() {
        axes[i] = AxisStats::compute(&axis_values(frames.iter().copied(), ax));
    }

    let worst = axes.iter().map(|a| a.score).fold(0.0f32, f32::max);
    let worst_mean = axes.iter().map(|a| a.mean.abs()).fold(0.0f32, f32::max);

    let verdict = if frames.len() < 100 {
        Verdict::Incomplete
    } else if worst_mean > thresholds.fail_mean || worst > thresholds.fail_std * 3.0 {
        Verdict::Fail
    } else if worst > thresholds.warn_std * 3.0 {
        Verdict::Warn
    } else {
        Verdict::Pass
    };

    DriftReport {
        axes,
        verdict,
        sample_count: frames.len(),
        duration_secs: duration_secs(t0, t1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(t: u64, vals: [f32; 4]) -> PadFrame {
        let mut f = PadFrame {
            t_micros: t,
            axes: [0.0; crate::model::AXIS_COUNT],
            buttons: [false; crate::model::BUTTON_COUNT],
        };
        f.axes[A_LSX] = vals[0];
        f.axes[A_LSY] = vals[1];
        f.axes[A_RSX] = vals[2];
        f.axes[A_RSY] = vals[3];
        f
    }

    #[test]
    fn clean_stick_passes() {
        let mut h = VecDeque::new();
        for i in 0..1000u64 {
            h.push_back(frame(i * 4000, [0.001, -0.001, 0.0005, 0.0]));
        }
        let r = analyze_drift(&h, 0, u64::MAX, DriftThresholds::default());
        assert_eq!(r.verdict, Verdict::Pass);
    }

    #[test]
    fn drifting_stick_fails() {
        let mut h = VecDeque::new();
        for i in 0..1000u64 {
            // LS X sits at +3% offset with noise
            h.push_back(frame(i * 4000, [0.03, 0.0, 0.0, 0.0]));
        }
        let r = analyze_drift(&h, 0, u64::MAX, DriftThresholds::default());
        assert_eq!(r.verdict, Verdict::Fail);
        assert!(r.axes[0].mean > 0.025);
    }

    #[test]
    fn noisy_stick_warns() {
        let mut h = VecDeque::new();
        for i in 0..2000u64 {
            let v = ((i % 7) as f32 - 3.0) * 0.004; // +/-1.2% noise
            h.push_back(frame(i * 4000, [v, 0.0, 0.0, 0.0]));
        }
        let r = analyze_drift(&h, 0, u64::MAX, DriftThresholds::default());
        assert!(matches!(r.verdict, Verdict::Warn | Verdict::Fail));
    }

    #[test]
    fn too_few_samples_incomplete() {
        let mut h = VecDeque::new();
        h.push_back(frame(0, [0.0; 4]));
        let r = analyze_drift(&h, 0, u64::MAX, DriftThresholds::default());
        assert_eq!(r.verdict, Verdict::Incomplete);
    }
}
