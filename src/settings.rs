//! Persistent user settings and result history, stored under the XDG
//! config/data dirs so they survive restarts.

use crate::tests::drift::DriftThresholds;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// User-tunable knobs, mirrored from CtrlBenchApp fields.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    pub drift_seconds: u64,
    pub drift_warn_std: f32,
    pub drift_fail_std: f32,
    pub drift_fail_mean: f32,
    pub dz_seconds: u64,
    pub imu_seconds: u64,
    pub btn_auto_finish: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            drift_seconds: 15,
            drift_warn_std: DriftThresholds::default().warn_std,
            drift_fail_std: DriftThresholds::default().fail_std,
            drift_fail_mean: DriftThresholds::default().fail_mean,
            dz_seconds: 10,
            imu_seconds: 10,
            btn_auto_finish: true,
        }
    }
}

impl AppSettings {
    pub fn thresholds(&self) -> DriftThresholds {
        DriftThresholds {
            warn_std: self.drift_warn_std,
            fail_std: self.drift_fail_std,
            fail_mean: self.drift_fail_mean,
        }
    }
}

fn config_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("ctrlbench");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config").join("ctrlbench");
    }
    PathBuf::from(".")
}

pub fn data_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("ctrlbench");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local").join("share").join("ctrlbench");
    }
    PathBuf::from(".")
}

fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

pub fn history_path() -> PathBuf {
    data_dir().join("history.jsonl")
}

pub fn load() -> AppSettings {
    let path = settings_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
        Err(_) => AppSettings::default(),
    }
}

pub fn save(s: &AppSettings) -> std::io::Result<()> {
    let dir = config_dir();
    std::fs::create_dir_all(&dir)?;
    std::fs::write(settings_path(), serde_json::to_string_pretty(s)?)
}

/// Append one result to the JSONL history file.
pub fn append_history(result: &crate::tests::TestResult) -> std::io::Result<()> {
    let dir = data_dir();
    std::fs::create_dir_all(&dir)?;
    let line = serde_json::to_string(result)?;
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(history_path())?;
    writeln!(f, "{line}")
}

/// Load the persisted history (newest last), capped at `max` entries.
pub fn load_history(max: usize) -> Vec<crate::tests::TestResult> {
    let Ok(text) = std::fs::read_to_string(history_path()) else {
        return Vec::new();
    };
    let mut out: Vec<crate::tests::TestResult> = text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    if out.len() > max {
        out.drain(0..out.len() - max);
    }
    out
}
