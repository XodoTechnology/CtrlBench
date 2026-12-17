//! Deadzone / idle noise floor analysis.
//!
//! With the sticks at rest, the observed excursion defines the noise floor.
//! The recommended deadzone is a safety margin above that floor so normal
//! jitter does not register as input.

use super::common::*;
use super::Verdict;
use crate::model::{A_LSX, A_LSY, A_RSX, A_RSY, PadFrame};
use serde::Serialize;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct AxisNoise {
    pub axis_name: &'static str,
    /// 99.5th percentile of |value| at rest.
    pub noise_floor: f32,
    /// max |value| observed (includes spikes).
    pub peak: f32,
    /// Recommended deadzone = noise_floor * margin, clamped.
    pub recommended: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeadzoneReport {
    pub axes: Vec<AxisNoise>,
    pub verdict: Verdict,
    pub sample_count: usize,
    pub duration_secs: f64,
}

pub const DZ_AXES: [(usize, &'static str); 4] = [
    (A_LSX, "LS X"),
    (A_LSY, "LS Y"),
    (A_RSX, "RS X"),
    (A_RSY, "RS Y"),
];

/// Margin applied on top of the measured noise floor.
const MARGIN: f32 = 1.5;
/// Never recommend below this (normalized units).
const MIN_DZ: f32 = 0.002;
/// Above this noise floor the stick is likely drifting -> warn/fail.
const WARN_FLOOR: f32 = 0.01;
const FAIL_FLOOR: f32 = 0.03;

pub fn analyze_deadzone(
    history: &VecDeque<PadFrame>,
    t0: u64,
    t1: u64,
) -> DeadzoneReport {
    let frames: Vec<&PadFrame> = frames_in(history, t0, t1).collect();
    let mut axes = Vec::new();
    let mut worst_floor = 0.0f32;

    for &(ax, name) in &DZ_AXES {
        // Non-finite values are dropped; total_cmp never panics on the
        // remaining edge cases (should not occur after ingest sanitizing).
        let mut abs_vals: Vec<f32> = frames
            .iter()
            .map(|f| f.axes[ax].abs())
            .filter(|v| v.is_finite())
            .collect();
        abs_vals.sort_by(|a, b| a.total_cmp(b));
        let floor = percentile(&abs_vals, 99.5);
        let peak = abs_vals.last().copied().unwrap_or(0.0);
        let recommended = (floor * MARGIN).max(MIN_DZ).min(0.5);
        worst_floor = worst_floor.max(floor);
        axes.push(AxisNoise {
            axis_name: name,
            noise_floor: floor,
            peak,
            recommended,
        });
    }

    let verdict = if frames.len() < 100 {
        Verdict::Incomplete
    } else if worst_floor > FAIL_FLOOR {
        Verdict::Fail
    } else if worst_floor > WARN_FLOOR {
        Verdict::Warn
    } else {
        Verdict::Pass
    };

    DeadzoneReport {
        axes,
        verdict,
        sample_count: frames.len(),
        duration_secs: duration_secs(t0, t1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(t: u64, v: f32) -> PadFrame {
        let mut f = PadFrame {
            t_micros: t,
            axes: [0.0; crate::model::AXIS_COUNT],
            buttons: [false; crate::model::BUTTON_COUNT],
        };
        f.axes[A_LSX] = v;
        f
    }

    #[test]
    fn noise_floor_and_recommendation() {
        let mut h = VecDeque::new();
        // tiny noise +/-0.2%
        for i in 0..2000u64 {
            let v = ((i % 5) as f32 - 2.0) * 0.001;
            h.push_back(frame(i * 4000, v));
        }
        let r = analyze_deadzone(&h, 0, u64::MAX);
        assert_eq!(r.verdict, Verdict::Pass);
        let lsx = &r.axes[0];
        assert!(lsx.noise_floor < 0.005);
        assert!(lsx.recommended >= MIN_DZ);
    }

    #[test]
    fn big_drift_flagged() {
        let mut h = VecDeque::new();
        for i in 0..2000u64 {
            h.push_back(frame(i * 4000, 0.05)); // resting at 5%
        }
        let r = analyze_deadzone(&h, 0, u64::MAX);
        assert_eq!(r.verdict, Verdict::Fail);
        assert!(r.axes[0].recommended > 0.05);
    }
}
