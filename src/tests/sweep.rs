//! Stick sweep analysis: coverage, range utilization and smoothness when
//! the user moves a stick through its full range.

use super::common::*;
use super::Verdict;
use crate::model::{A_LSX, A_LSY, A_RSX, A_RSY, PadFrame};
use serde::Serialize;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Stick {
    Left,
    Right,
}

impl Stick {
    pub fn label(&self) -> &'static str {
        match self {
            Stick::Left => "Left stick",
            Stick::Right => "Right stick",
        }
    }
    fn axes(self) -> (usize, usize) {
        match self {
            Stick::Left => (A_LSX, A_LSY),
            Stick::Right => (A_RSX, A_RSY),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct SweepReport {
    pub stick: Stick,
    /// Min/max/mean radius observed (0 = center, 1 = edge).
    pub radius_min: f32,
    pub radius_max: f32,
    pub radius_mean: f32,
    /// Fraction of 36 angular sectors (10 deg each) that received samples.
    pub angular_coverage: f32,
    /// Largest contiguous run of empty sectors, in degrees.
    pub largest_gap_deg: f32,
    /// Mean absolute frame-to-frame movement (smoothness indicator).
    pub roughness: f32,
    /// Radius histogram uniformity: stddev of per-ring sample counts.
    pub ring_uniformity: f32,
    /// Which of the 36 angular sectors received at least one sample.
    /// Doubles as the live coverage mask for the polar scope. Not
    /// serialized: it is derivable UI state (serde has no [T; 36] impl).
    #[serde(skip)]
    pub sector_map: [bool; SECTORS],
    pub verdict: Verdict,
    pub sample_count: usize,
    pub duration_secs: f64,
}

pub const SECTORS: usize = 36;
const RINGS: usize = 8;

pub fn analyze_sweep(
    history: &VecDeque<PadFrame>,
    t0: u64,
    t1: u64,
    stick: Stick,
) -> SweepReport {
    let (ax, ay) = stick.axes();
    let frames: Vec<&PadFrame> = frames_in(history, t0, t1).collect();

    let mut radii: Vec<f32> = Vec::with_capacity(frames.len());
    let mut sectors = [0usize; SECTORS];
    let mut rings = [0usize; RINGS];
    let mut prev: Option<(f32, f32)> = None;
    let mut rough_sum = 0.0f32;
    let mut rough_n = 0usize;

    for f in &frames {
        let x = f.axes[ax];
        let y = f.axes[ay];
        let r = (x * x + y * y).sqrt();
        radii.push(r);

        // angle in [0, 2pi)
        let theta = y.atan2(x);
        let theta = if theta < 0.0 { theta + std::f32::consts::TAU } else { theta };
        let sector = ((theta / std::f32::consts::TAU) * SECTORS as f32) as usize;
        sectors[sector.min(SECTORS - 1)] += 1;

        let ring = ((r * RINGS as f32) as usize).min(RINGS - 1);
        rings[ring] += 1;

        if let Some((px, py)) = prev {
            rough_sum += ((x - px).powi(2) + (y - py).powi(2)).sqrt();
            rough_n += 1;
        }
        prev = Some((x, y));
    }

    let r_min = radii.iter().fold(f32::INFINITY, |a, &b| a.min(b));
    let r_max = radii.iter().fold(0.0f32, |a, &b| a.max(b));
    let r_mean = mean(&radii);

    // Largest contiguous empty-sector run (circular).
    let mut largest_gap = 0usize;
    let mut cur = 0usize;
    for i in 0..SECTORS * 2 {
        if sectors[i % SECTORS] == 0 {
            cur += 1;
            largest_gap = largest_gap.max(cur.min(SECTORS));
        } else {
            cur = 0;
        }
    }
    let covered = sectors.iter().filter(|&&c| c > 0).count();
    let angular_coverage = covered as f32 / SECTORS as f32;

    // Ring uniformity: coefficient of variation of counts.
    let ring_mean = rings.iter().sum::<usize>() as f32 / RINGS as f32;
    let ring_var = rings
        .iter()
        .map(|&c| {
            let d = c as f32 - ring_mean;
            d * d
        })
        .sum::<f32>()
        / RINGS as f32;
    let ring_uniformity = if ring_mean > 0.0 {
        ring_var.sqrt() / ring_mean
    } else {
        0.0
    };

    let roughness = if rough_n > 0 {
        rough_sum / rough_n as f32
    } else {
        0.0
    };

    let verdict = if frames.len() < 200 {
        Verdict::Incomplete
    } else if angular_coverage >= 0.85 && r_max >= 0.80 {
        Verdict::Pass
    } else if angular_coverage >= 0.6 && r_max >= 0.6 {
        Verdict::Warn
    } else {
        Verdict::Fail
    };

    let sector_map: [bool; SECTORS] = sectors.map(|c| c > 0);

    SweepReport {
        stick,
        radius_min: if radii.is_empty() { 0.0 } else { r_min },
        radius_max: r_max,
        radius_mean: r_mean,
        angular_coverage,
        largest_gap_deg: largest_gap as f32 * 10.0,
        roughness,
        ring_uniformity,
        sector_map,
        verdict,
        sample_count: frames.len(),
        duration_secs: duration_secs(t0, t1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(t: u64, angle: f32, radius: f32) -> PadFrame {
        let mut f = PadFrame {
            t_micros: t,
            axes: [0.0; crate::model::AXIS_COUNT],
            buttons: [false; crate::model::BUTTON_COUNT],
        };
        f.axes[A_LSX] = angle.cos() * radius;
        f.axes[A_LSY] = angle.sin() * radius;
        f
    }

    #[test]
    fn full_circle_passes() {
        let mut h = VecDeque::new();
        // 3 revolutions at radius 0.9, 250 Hz
        for i in 0..3000u64 {
            let angle = (i as f32 / 3000.0) * std::f32::consts::TAU * 3.0;
            h.push_back(frame(i * 4000, angle, 0.9));
        }
        let r = analyze_sweep(&h, 0, u64::MAX, Stick::Left);
        assert_eq!(r.verdict, Verdict::Pass);
        assert!(r.angular_coverage > 0.95);
        assert!(r.radius_max > 0.85);
    }

    #[test]
    fn partial_sweep_warns_or_fails() {
        let mut h = VecDeque::new();
        // only right half of circle
        for i in 0..1500u64 {
            let angle = -std::f32::consts::FRAC_PI_2 + (i as f32 / 1500.0) * std::f32::consts::PI;
            h.push_back(frame(i * 4000, angle, 0.8));
        }
        let r = analyze_sweep(&h, 0, u64::MAX, Stick::Left);
        assert!(matches!(r.verdict, Verdict::Warn | Verdict::Fail));
        assert!(r.angular_coverage < 0.7);
    }
}
