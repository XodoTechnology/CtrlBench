//! Test analysis modules. All analyzers are pure functions over frame
//! slices so they can be unit-tested without hardware.

pub mod buttons;
pub mod common;
pub mod deadzone;
pub mod drift;
pub mod imu;
pub mod sweep;
pub mod trigger;

use serde::{Deserialize, Serialize};

/// Which kind of test produced a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestKind {
    Drift,
    Deadzone,
    Sweep,
    Buttons,
    Imu,
    Triggers,
}

impl TestKind {
    pub fn label(&self) -> &'static str {
        match self {
            TestKind::Drift => "Stick Drift",
            TestKind::Deadzone => "Deadzone / Noise Floor",
            TestKind::Sweep => "Stick Sweep",
            TestKind::Buttons => "Buttons & Triggers",
            TestKind::Imu => "Motion Sensors (IMU)",
            TestKind::Triggers => "Trigger Curve",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    Pass,
    Warn,
    Fail,
    Incomplete,
}

/// A completed (or aborted) test run, kept for the report page.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TestResult {
    pub kind: TestKind,
    pub pad_name: String,
    pub pad_uuid: String,
    pub started_at: String,
    pub duration_secs: f64,
    pub samples: usize,
    pub verdict: Verdict,
    /// One-line human summary.
    pub summary: String,
    /// Kind-specific structured stats.
    pub details: serde_json::Value,
}

impl TestResult {
    pub fn new(
        kind: TestKind,
        pad_name: &str,
        pad_uuid: &str,
        started_at: String,
        duration_secs: f64,
        samples: usize,
        verdict: Verdict,
        summary: String,
        details: serde_json::Value,
    ) -> Self {
        TestResult {
            kind,
            pad_name: pad_name.to_string(),
            pad_uuid: pad_uuid.to_string(),
            started_at,
            duration_secs,
            samples,
            verdict,
            summary,
            details,
        }
    }
}
