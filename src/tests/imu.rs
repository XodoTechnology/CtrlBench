//! IMU stillness analysis over the raw accel/gyro samples collected by
//! the HID layer. The pad should sit still during the test; we measure
//! per-axis mean and spread, plus the gravity magnitude sanity check.

use super::common::*;
use super::Verdict;
use crate::model::ImuSample;
use serde::Serialize;
use std::collections::VecDeque;

/// Samples needed before a verdict is meaningful.
const MIN_SAMPLES: usize = 50;
/// Accel spread (g, stddev) thresholds: still / warn / fail.
const ACCEL_WARN: f32 = 0.02;
const ACCEL_FAIL: f32 = 0.05;
/// Gyro spread (dps, stddev) thresholds.
const GYRO_WARN: f32 = 0.8;
const GYRO_FAIL: f32 = 2.0;
/// |mean|a| - 1g| sanity bounds on the accel scale.
const GRAVITY_WARN: f32 = 0.08;
const GRAVITY_FAIL: f32 = 0.20;

#[derive(Clone, Debug, Serialize)]
pub struct ImuAxisStats {
    pub mean: f32,
    pub stddev: f32,
    pub min: f32,
    pub max: f32,
}

impl Default for ImuAxisStats {
    fn default() -> Self {
        Self {
            mean: 0.0,
            stddev: 0.0,
            min: 0.0,
            max: 0.0,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ImuReport {
    /// Per-axis accel stats in g (x, y, z).
    pub accel: [ImuAxisStats; 3],
    /// Per-axis gyro stats in dps (x, y, z).
    pub gyro: [ImuAxisStats; 3],
    /// Mean magnitude of the accel vector; should be ~1g at rest.
    pub gravity_g: f32,
    /// |gravity_g - 1.0| scale error indicator.
    pub gravity_error: f32,
    /// Worst per-axis stddev across accel and gyro, for the summary line.
    pub worst_accel_stddev: f32,
    pub worst_gyro_stddev: f32,
    pub verdict: Verdict,
    pub sample_count: usize,
    pub duration_secs: f64,
}

impl Default for ImuReport {
    fn default() -> Self {
        Self {
            accel: Default::default(),
            gyro: Default::default(),
            gravity_g: 0.0,
            gravity_error: 0.0,
            worst_accel_stddev: 0.0,
            worst_gyro_stddev: 0.0,
            verdict: Verdict::Incomplete,
            sample_count: 0,
            duration_secs: 0.0,
        }
    }
}

fn axis_stats(values: &[f32]) -> ImuAxisStats {
    let mut s = ImuAxisStats::default();
    if values.is_empty() {
        return s;
    }
    let n = values.len() as f32;
    let mean = values.iter().sum::<f32>() / n;
    let var = values
        .iter()
        .map(|v| {
            let d = v - mean;
            d * d
        })
        .sum::<f32>()
        / n;
    s.mean = mean;
    s.stddev = var.sqrt();
    s.min = values.iter().cloned().fold(f32::INFINITY, f32::min);
    s.max = values.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
    s
}

/// Analyze IMU samples in [t0, t1] micros. Returns an empty-ish report
/// with Incomplete verdict when the pad has no IMU or too little data.
pub fn analyze_imu(
    imu: &VecDeque<ImuSample>,
    t0: u64,
    t1: u64,
) -> ImuReport {
    let samples: Vec<&ImuSample> = imu
        .iter()
        .filter(|s| s.t_micros >= t0 && s.t_micros <= t1)
        .collect();
    let mut report = ImuReport {
        sample_count: samples.len(),
        duration_secs: duration_secs(t0, t1),
        ..Default::default()
    };
    if samples.len() < MIN_SAMPLES {
        return report;
    }

    let mut accel_cols: [Vec<f32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut gyro_cols: [Vec<f32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut mag_sum = 0.0f32;
    for s in &samples {
        for i in 0..3 {
            accel_cols[i].push(s.accel[i]);
            gyro_cols[i].push(s.gyro[i]);
        }
        let m = (s.accel[0].powi(2) + s.accel[1].powi(2) + s.accel[2].powi(2)).sqrt();
        mag_sum += m;
    }
    report.gravity_g = mag_sum / samples.len() as f32;
    report.gravity_error = (report.gravity_g - 1.0).abs();

    for i in 0..3 {
        report.accel[i] = axis_stats(&accel_cols[i]);
        report.gyro[i] = axis_stats(&gyro_cols[i]);
    }
    report.worst_accel_stddev = report
        .accel
        .iter()
        .map(|a| a.stddev)
        .fold(0.0f32, f32::max);
    report.worst_gyro_stddev = report
        .gyro
        .iter()
        .map(|g| g.stddev)
        .fold(0.0f32, f32::max);

    report.verdict = if report.worst_accel_stddev > ACCEL_FAIL
        || report.worst_gyro_stddev > GYRO_FAIL
        || report.gravity_error > GRAVITY_FAIL
    {
        Verdict::Fail
    } else if report.worst_accel_stddev > ACCEL_WARN
        || report.worst_gyro_stddev > GYRO_WARN
        || report.gravity_error > GRAVITY_WARN
    {
        Verdict::Warn
    } else {
        Verdict::Pass
    };
    report
}

/// Live snapshot of recent IMU data for graphing (no verdict needed).
pub fn imu_window<'a>(
    imu: &'a VecDeque<ImuSample>,
    t1: u64,
    span_micros: u64,
) -> Vec<&'a ImuSample> {
    let t0 = t1.saturating_sub(span_micros);
    imu.iter().filter(|s| s.t_micros >= t0).collect()
}

/// Max per-axis accel stddev (g) over an arbitrary [t0, t1] window.
/// Used by the rumble verifier to compare noise floor before vs during
/// a motor pulse; gyro is not included because a stationary pad's gyro
/// noise is dominated by bias drift rather than vibration.
pub fn window_accel_stddev(imu: &VecDeque<ImuSample>, t0: u64, t1: u64) -> f32 {
    let mut cols: [Vec<f32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for s in imu.iter().filter(|s| s.t_micros >= t0 && s.t_micros <= t1) {
        for i in 0..3 {
            cols[i].push(s.accel[i]);
        }
    }
    cols.iter()
        .map(|c| axis_stats(c).stddev)
        .fold(0.0f32, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet_samples(n: usize, jitter: f32) -> VecDeque<ImuSample> {
        (0..n)
            .map(|i| ImuSample {
                t_micros: i as u64 * 2000,
                accel: [0.01 * jitter * (i % 3) as f32, 0.0, 1.0],
                gyro: [0.1 * jitter, -0.05 * jitter, 0.02 * jitter],
            })
            .collect()
    }

    #[test]
    fn quiet_pad_passes() {
        let imu = quiet_samples(500, 1.0);
        let r = analyze_imu(&imu, 0, u64::MAX);
        assert_eq!(r.verdict, Verdict::Pass);
        assert!((r.gravity_g - 1.0).abs() < 0.01);
        assert_eq!(r.sample_count, 500);
    }

    #[test]
    fn noisy_gyro_fails() {
        let mut imu = quiet_samples(500, 1.0);
        for (i, s) in imu.iter_mut().enumerate() {
            s.gyro[0] = if i % 2 == 0 { 5.0 } else { -5.0 };
        }
        let r = analyze_imu(&imu, 0, u64::MAX);
        assert_eq!(r.verdict, Verdict::Fail);
    }

    #[test]
    fn bad_gravity_warns() {
        let mut imu = quiet_samples(500, 1.0);
        for s in imu.iter_mut() {
            s.accel[2] = 0.5; // half gravity: broken accel scale
        }
        let r = analyze_imu(&imu, 0, u64::MAX);
        assert_eq!(r.verdict, Verdict::Fail);
    }

    #[test]
    fn too_few_samples_incomplete() {
        let imu = quiet_samples(10, 1.0);
        let r = analyze_imu(&imu, 0, u64::MAX);
        assert_eq!(r.verdict, Verdict::Incomplete);
    }
}
