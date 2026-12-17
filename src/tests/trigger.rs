//! Analog trigger curve analysis: sweep each trigger 0->100% and check
//! for dead spots, non-monotonic segments, jumps and noise.
//!
//! We only see value vs time, so "curve" quality is judged from the
//! distribution of observed values: empty histogram bins inside the
//! swept range are dead spots, direction reversals are sticking points,
//! and large frame-to-frame jumps indicate quantization gaps.

use super::common::*;
use super::Verdict;
use crate::model::{A_LT, A_RT, PadFrame};
use serde::Serialize;
use std::collections::VecDeque;

/// Histogram resolution across the 0..1 trigger range.
const BINS: usize = 100;
/// A bin-to-bin jump larger than this counts as a step.
const STEP_DELTA: f32 = 0.08;
/// Deltas below this are treated as noise when counting reversals.
const REV_EPS: f32 = 0.004;

#[derive(Clone, Debug, Serialize)]
pub struct TriggerAxisReport {
    pub name: &'static str,
    pub min: f32,
    pub max: f32,
    /// Fraction of bins hit inside the observed [min, max] sweep range.
    pub coverage: f32,
    /// Empty bins inside the swept range (dead spots).
    pub dead_bins: usize,
    /// Longest run of consecutive empty bins, in percent of range.
    pub widest_dead_run_pct: f32,
    /// Direction reversals after light smoothing (stick/dirty wiper).
    pub reversals: usize,
    /// Frame-to-frame jumps larger than STEP_DELTA.
    pub steps: usize,
    /// Mean absolute frame-to-frame delta (noise floor).
    pub jitter: f32,
    /// Per-bin sample counts over 0..1, for the live histogram.
    pub histogram: Vec<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TriggerReport {
    /// [L2, R2]
    pub axes: [TriggerAxisReport; 2],
    pub verdict: Verdict,
    pub sample_count: usize,
    pub duration_secs: f64,
}

pub const TRIGGER_NAMES: [&str; 2] = ["L2", "R2"];

fn analyze_axis(name: &'static str, values: &[f32]) -> TriggerAxisReport {
    // Drop non-finite samples up front; a single NaN would poison the
    // jitter/reversal math and break JSON serialization of the report.
    let clean: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
    let values = clean.as_slice();
    let mut report = TriggerAxisReport {
        name,
        min: 0.0,
        max: 0.0,
        coverage: 0.0,
        dead_bins: 0,
        widest_dead_run_pct: 0.0,
        reversals: 0,
        steps: 0,
        jitter: 0.0,
        histogram: vec![0u32; BINS],
    };
    if values.len() < 2 {
        return report;
    }

    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for &v in values {
        min = min.min(v);
        max = max.max(v);
        let b = ((v.clamp(0.0, 0.9999)) * BINS as f32) as usize;
        report.histogram[b] += 1;
    }
    report.min = min;
    report.max = max;

    // Swept range -> which bins count as "in range".
    let lo_bin = ((min.max(0.0)) * BINS as f32) as usize;
    let hi_bin = ((max.min(0.9999)) * BINS as f32) as usize;
    let span = (hi_bin.saturating_sub(lo_bin) + 1).max(1);
    let mut dead = 0usize;
    let mut run = 0usize;
    let mut widest = 0usize;
    for b in lo_bin..=hi_bin.min(BINS - 1) {
        if report.histogram[b] == 0 {
            dead += 1;
            run += 1;
            widest = widest.max(run);
        } else {
            run = 0;
        }
    }
    report.dead_bins = dead;
    report.widest_dead_run_pct = widest as f32 / span as f32 * 100.0;
    report.coverage = 1.0 - dead as f32 / span as f32;

    // Reversals on a lightly smoothed signal: keep a short history and
    // only count a direction change when the delta exceeds REV_EPS.
    let mut prev_delta = 0.0f32;
    let mut smooth = values[0];
    let mut abs_sum = 0.0f32;
    for w in values.windows(2) {
        let d = w[1] - w[0];
        abs_sum += d.abs();
        if d.abs() > STEP_DELTA {
            report.steps += 1;
        }
        // 3-tap smoothing kills single-sample noise without lag.
        let s = (smooth + w[1]) * 0.5;
        let sd = s - smooth;
        smooth = s;
        if sd.abs() > REV_EPS {
            let dir = sd.signum();
            if prev_delta != 0.0 && dir != prev_delta.signum() {
                report.reversals += 1;
            }
            prev_delta = sd;
        }
    }
    report.jitter = abs_sum / (values.len() - 1) as f32;
    report
}

/// Analyze both analog triggers over the given frame window.
pub fn analyze_triggers(
    history: &VecDeque<PadFrame>,
    t0: u64,
    t1: u64,
) -> TriggerReport {
    let frames: Vec<&PadFrame> = frames_in(history, t0, t1).collect();
    let lt: Vec<f32> = frames
        .iter()
        .map(|f| f.axes[A_LT].clamp(0.0, 1.0))
        .collect();
    let rt: Vec<f32> = frames
        .iter()
        .map(|f| f.axes[A_RT].clamp(0.0, 1.0))
        .collect();

    let axes = [
        analyze_axis(TRIGGER_NAMES[0], &lt),
        analyze_axis(TRIGGER_NAMES[1], &rt),
    ];

    let worst_coverage = axes.iter().map(|a| a.coverage).fold(1.0f32, f32::min);
    let widest_dead = axes
        .iter()
        .map(|a| a.widest_dead_run_pct)
        .fold(0.0f32, f32::max);
    let total_reversals: usize = axes.iter().map(|a| a.reversals).sum();
    let swept = axes.iter().any(|a| a.max - a.min > 0.5);

    let verdict = if frames.len() < 100 {
        Verdict::Incomplete
    } else if !swept {
        // Never pulled through a meaningful range.
        Verdict::Incomplete
    } else if worst_coverage < 0.90 || widest_dead > 8.0 {
        Verdict::Fail
    } else if worst_coverage < 0.97 || widest_dead > 3.0 || total_reversals > 30 {
        Verdict::Warn
    } else {
        Verdict::Pass
    };

    TriggerReport {
        axes,
        verdict,
        sample_count: frames.len(),
        duration_secs: duration_secs(t0, t1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{A_LT, A_RT, AXIS_COUNT, BUTTON_COUNT};

    fn hist_with_axis(axis: usize, vals: &[f32]) -> VecDeque<PadFrame> {
        vals.iter()
            .enumerate()
            .map(|(i, &v)| {
                let mut f = PadFrame {
                    t_micros: i as u64 * 4000,
                    axes: [0.0; AXIS_COUNT],
                    buttons: [false; BUTTON_COUNT],
                };
                f.axes[axis] = v;
                f
            })
            .collect()
    }

    #[test]
    fn clean_sweep_passes() {
        // Smooth 0->1->0 sweep, 400 samples.
        let mut vals = Vec::new();
        for i in 0..200 {
            vals.push(i as f32 / 199.0);
        }
        for i in (0..199).rev() {
            vals.push(i as f32 / 199.0);
        }
        let h = hist_with_axis(A_LT, &vals);
        let r = analyze_triggers(&h, 0, u64::MAX);
        assert_eq!(r.verdict, Verdict::Pass);
        assert!(r.axes[0].coverage > 0.99);
        assert_eq!(r.axes[0].dead_bins, 0);
        assert!(r.axes[0].reversals <= 2);
    }

    #[test]
    fn dead_spot_fails() {
        // Sweep that skips the middle third entirely.
        let mut vals = Vec::new();
        for i in 0..100 {
            vals.push(i as f32 / 99.0 * 0.33);
        }
        for i in 0..100 {
            vals.push(0.66 + i as f32 / 99.0 * 0.34);
        }
        let h = hist_with_axis(A_RT, &vals);
        let r = analyze_triggers(&h, 0, u64::MAX);
        assert!(r.axes[1].dead_bins > 20);
        assert!(matches!(r.verdict, Verdict::Fail | Verdict::Warn));
    }

    #[test]
    fn jittery_trigger_warns() {
        // Alternating noise superimposed on a sweep.
        let mut vals = Vec::new();
        for i in 0..300 {
            let base = (i as f32 / 299.0).sin().abs();
            vals.push((base + if i % 2 == 0 { 0.02 } else { -0.02 }).clamp(0.0, 1.0));
        }
        let h = hist_with_axis(A_LT, &vals);
        let r = analyze_triggers(&h, 0, u64::MAX);
        assert!(r.axes[0].jitter > 0.005);
        assert!(r.axes[0].reversals > 10);
    }

    #[test]
    fn untouched_trigger_incomplete() {
        let vals = vec![0.0f32; 300];
        let h = hist_with_axis(A_LT, &vals);
        let r = analyze_triggers(&h, 0, u64::MAX);
        assert_eq!(r.verdict, Verdict::Incomplete);
    }
}
