//! Application state and eframe glue.

use crate::hid::HidManager;
use crate::model::*;
use crate::monitor::Monitor;
use crate::settings::{self, AppSettings};
use crate::tests::buttons;
use crate::tests::deadzone;
use crate::tests::drift::{self, DriftThresholds};
use crate::tests::imu;
use crate::tests::sweep::{self, Stick};
use crate::tests::trigger;
use crate::tests::{TestKind, TestResult};
use eframe::egui;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Dashboard,
    Drift,
    Deadzone,
    Sweep,
    Buttons,
    Imu,
    Triggers,
    Rumble,
    Compare,
    DeviceInfo,
    Raw,
    Results,
}

impl Page {
    pub const ALL: [Page; 12] = [
        Page::Dashboard,
        Page::Drift,
        Page::Deadzone,
        Page::Sweep,
        Page::Buttons,
        Page::Imu,
        Page::Triggers,
        Page::Rumble,
        Page::Compare,
        Page::DeviceInfo,
        Page::Raw,
        Page::Results,
    ];
    pub fn label(&self) -> &'static str {
        match self {
            Page::Dashboard => "Dashboard",
            Page::Drift => "Stick Drift",
            Page::Deadzone => "Deadzone",
            Page::Sweep => "Stick Sweep",
            Page::Buttons => "Buttons",
            Page::Imu => "Motion / IMU",
            Page::Triggers => "Trigger Curve",
            Page::Rumble => "Rumble",
            Page::Compare => "Compare",
            Page::DeviceInfo => "Device Info",
            Page::Raw => "Raw Data",
            Page::Results => "Results",
        }
    }
}

/// A running test.
pub struct ActiveTest {
    pub kind: TestKind,
    pub uuid: String,
    /// First frame timestamp (monitor micros) included in the test.
    pub t0: u64,
    /// Auto-stop timestamp in monitor micros, if any.
    pub deadline: Option<u64>,
    /// For sweep: which stick is being exercised.
    pub stick: Option<Stick>,
    /// Wall-clock start time for the report.
    pub started_wall: String,
}

/// A finished test plus the raw frames for CSV export.
pub struct CompletedTest {
    pub result: TestResult,
    pub frames: Vec<PadFrame>,
}

/// Immutable snapshot of a pad for the UI. Shared via Arc so cloning a
/// PadView is a pointer bump, not a String copy storm.
pub struct PadViewInner {
    pub uuid: String,
    pub info: PadInfo,
    pub latest: Option<PadFrame>,
    pub battery: BatteryReading,
    pub hid: Option<HidStatus>,
    pub caps: Option<PadCaps>,
}

impl PadViewInner {
    pub fn left_stick(&self) -> (f32, f32) {
        self.latest.map(|f| f.left_stick()).unwrap_or((0.0, 0.0))
    }
    pub fn right_stick(&self) -> (f32, f32) {
        self.latest.map(|f| f.right_stick()).unwrap_or((0.0, 0.0))
    }
}

#[derive(Clone)]
pub struct PadView {
    inner: Arc<PadViewInner>,
}

impl std::ops::Deref for PadView {
    type Target = PadViewInner;
    fn deref(&self) -> &PadViewInner {
        &self.inner
    }
}

/// Cached live-analysis results, refreshed at a throttled rate while a
/// test runs instead of every UI frame.
#[derive(Default)]
pub struct LiveCache {
    pub drift: Option<drift::DriftReport>,
    pub deadzone: Option<deadzone::DeadzoneReport>,
    pub sweep: Option<sweep::SweepReport>,
    pub buttons: Option<ButtonsLive>,
    pub imu: Option<imu::ImuReport>,
    pub triggers: Option<trigger::TriggerReport>,
}

/// Progress snapshot for the buttons test.
#[derive(Clone)]
pub struct ButtonsLive {
    pub tested: usize,
    pub total: usize,
    pub untested: Vec<String>,
    pub lt: f32,
    pub rt: f32,
}

/// IMU-verified rumble check: pulse the motors, then compare accel noise
/// floor before vs during the pulse. Only pads with an IMU stream can
/// use this (PlayStation and Nintendo families).
#[derive(Clone)]
pub struct RumbleVerify {
    pub uuid: String,
    /// Monitor-clock micros when the pulse was requested.
    pub t0: u64,
    /// Pulse length in micros.
    pub len_micros: u64,
    /// Max per-axis accel stddev (g) in the 1.5 s before the pulse.
    pub baseline: f32,
    /// Same metric measured inside the pulse window, once known.
    pub during: Option<f32>,
    /// Final verdict once the measurement window has passed.
    pub detected: Option<bool>,
}

pub struct CtrlBenchApp {
    pub shared: Arc<Mutex<Shared>>,
    #[allow(dead_code)]
    monitor: Monitor,
    pub hid: HidManager,

    pub page: Page,
    /// uuid of selected pad; None = first pad.
    pub selected_uuid: Option<String>,

    pub active: Option<ActiveTest>,
    pub completed: Vec<CompletedTest>,

    // Drift page settings
    pub drift_seconds: u64,
    pub drift_thresholds: DriftThresholds,
    // Sweep page state
    pub sweep_stick: Stick,
    // Deadzone page
    pub dz_seconds: u64,
    // Buttons page
    pub btn_auto_finish: bool,
    // IMU page
    pub imu_seconds: u64,
    // Rumble page
    pub rumble_left: u8,
    pub rumble_right: u8,
    /// Pulse length in ms for the rumble test buttons.
    pub rumble_ms: u32,
    // Compare page: picked results from history
    pub compare_a: Option<TestResult>,
    pub compare_b: Option<TestResult>,
    /// In-flight or finished IMU rumble verification, if any.
    pub rumble_verify: Option<RumbleVerify>,

    /// All finished tests, persisted to history.jsonl (newest last).
    pub history: Vec<TestResult>,
    /// Last settings snapshot written to disk; tick() saves on change.
    settings_saved: AppSettings,

    pub status_msg: String,
    /// Set by UI code that cannot call stop_test() directly (borrow rules).
    pub request_stop_after_frame: bool,

    /// UI frame counter, drives throttled refreshes.
    ui_frame: u64,
    /// Throttled live analysis for the running test.
    pub live: LiveCache,
    /// Cached pad views; refreshed on pad-set changes or ~4 Hz so battery
    /// readings stay fresh without cloning Strings every frame.
    views_cache: Vec<PadView>,
    views_gen: u64,
    views_frame: u64,
}

impl CtrlBenchApp {
    pub fn new(
        #[allow(dead_code)]
    monitor: Monitor,
        hid: HidManager,
        shared: Arc<Mutex<Shared>>,
        _cc: &eframe::CreationContext<'_>,
    ) -> Self {
        let saved = settings::load();
        CtrlBenchApp {
            shared,
            monitor,
            hid,
            page: Page::Dashboard,
            selected_uuid: None,
            active: None,
            completed: Vec::new(),
            drift_seconds: saved.drift_seconds,
            drift_thresholds: saved.thresholds(),
            sweep_stick: Stick::Left,
            dz_seconds: saved.dz_seconds,
            btn_auto_finish: saved.btn_auto_finish,
            imu_seconds: saved.imu_seconds,
            rumble_left: 60,
            rumble_right: 60,
            rumble_ms: 800,
            compare_a: None,
            compare_b: None,
            rumble_verify: None,
            history: settings::load_history(500),
            settings_saved: saved,
            status_msg: String::new(),
            request_stop_after_frame: false,
            ui_frame: 0,
            live: LiveCache::default(),
            views_cache: Vec::new(),
            views_gen: u64::MAX,
            views_frame: 0,
        }
    }

    fn build_pad_view(p: &PadShared) -> PadView {
        PadView {
            inner: Arc::new(PadViewInner {
                uuid: p.info.uuid.clone(),
                info: p.info.clone(),
                latest: p.latest,
                battery: p.battery(),
                hid: p.hid.clone(),
                caps: p.caps,
            }),
        }
    }

    /// All pads as UI views (fresh snapshot; used by exporters).
    pub fn pad_views(&self) -> Vec<PadView> {
        let s = self.shared.lock().unwrap();
        s.pads.iter().map(Self::build_pad_view).collect()
    }

    /// Refresh the cached views when the pad set changed or the cache is
    /// stale (~4 Hz, keeps battery readings fresh).
    fn refresh_views(&mut self) {
        let generation = self
            .shared
            .lock()
            .map(|s| s.pads_generation)
            .unwrap_or(0);
        if generation != self.views_gen
            || self.ui_frame.saturating_sub(self.views_frame) >= 15
        {
            self.views_cache = self.pad_views();
            self.views_gen = generation;
            self.views_frame = self.ui_frame;
        }
    }

    /// Cached pad views for per-frame UI use. PadView is Arc-backed so
    /// cloning the Vec is just a few pointer bumps.
    pub fn pad_views_ui(&mut self) -> Vec<PadView> {
        self.refresh_views();
        self.views_cache.clone()
    }

    /// Currently selected pad view (falls back to first pad).
    pub fn current_pad_view(&mut self) -> Option<PadView> {
        self.refresh_views();
        let views = &self.views_cache;
        if views.is_empty() {
            return None;
        }
        if let Some(sel) = &self.selected_uuid {
            if let Some(v) = views.iter().find(|v| v.uuid == *sel) {
                return Some(v.clone());
            }
        }
        views.first().cloned()
    }

    /// Current pad uuid (for starting tests).
    pub fn current_uuid(&mut self) -> Option<String> {
        self.current_pad_view().map(|v| v.uuid.clone())
    }

    /// Trail of stick positions over the last `micros` microseconds.
    /// History is time-ordered so the window is found by binary search.
    pub fn stick_trail(&self, uuid: &str, left: bool, micros: u64) -> Vec<(f32, f32)> {
        let s = self.shared.lock().unwrap();
        let Some(idx) = s.pad_index(uuid) else {
            return Vec::new();
        };
        let pad = &s.pads[idx];
        let Some(latest) = pad.latest else {
            return Vec::new();
        };
        let t1 = latest.t_micros;
        let t0 = t1.saturating_sub(micros);
        crate::tests::common::frames_in(&pad.history, t0, t1)
            .map(|f| {
                if left {
                    f.left_stick()
                } else {
                    f.right_stick()
                }
            })
            .collect()
    }

    /// Latest stick position plus a short trail, for the sweep scope.
    /// `stick` selects left or right.
    pub fn stick_live(
        &self,
        uuid: &str,
        stick: Stick,
        trail_micros: u64,
    ) -> Option<((f32, f32), Vec<(f32, f32)>)> {
        self.with_pad_history(uuid, |_, hist| {
            let Some(last) = hist.back() else {
                return ((0.0, 0.0), Vec::new());
            };
            let t1 = last.t_micros;
            let t0 = t1.saturating_sub(trail_micros);
            let pick = |f: &PadFrame| match stick {
                Stick::Left => f.left_stick(),
                Stick::Right => f.right_stick(),
            };
            let trail = crate::tests::common::frames_in(hist, t0, t1)
                .map(&pick)
                .collect();
            (pick(last), trail)
        })
    }

    /// Latest frame time for a pad, used as "now" in monitor micros.
    pub fn latest_t(&self, uuid: &str) -> Option<u64> {
        let s = self.shared.lock().unwrap();
        let idx = s.pad_index(uuid)?;
        s.pads[idx].latest.map(|f| f.t_micros)
    }

    /// Access pad state under lock for live analysis. `f` gets (&PadShared, &VecDeque).
    pub fn with_pad_history<R>(
        &self,
        uuid: &str,
        f: impl FnOnce(&PadShared, &std::collections::VecDeque<PadFrame>) -> R,
    ) -> Option<R> {
        let s = self.shared.lock().unwrap();
        let idx = s.pad_index(uuid)?;
        Some(f(&s.pads[idx], &s.pads[idx].history))
    }

    /// Access the whole pad record (IMU buffer, touch trail, HID status).
    pub fn with_pad<R>(&self, uuid: &str, f: impl FnOnce(&PadShared) -> R) -> Option<R> {
        let s = self.shared.lock().unwrap();
        let idx = s.pad_index(uuid)?;
        Some(f(&s.pads[idx]))
    }

    /// Recent IMU samples for graphing, newest `span_micros` window.
    pub fn imu_window(&self, uuid: &str, span_micros: u64) -> Vec<ImuSample> {
        self.with_pad(uuid, |pad| {
            let t1 = pad.latest.map(|f| f.t_micros).unwrap_or(0);
            imu::imu_window(&pad.imu, t1, span_micros)
                .into_iter()
                .copied()
                .collect()
        })
        .unwrap_or_default()
    }

    /// Touchpad state plus a bounded trail for the viewer widget.
    /// Returns (latest touch state, trail oldest->newest, "now" in
    /// monitor micros for age-based fading).
    pub fn touch_snapshot(
        &self,
        uuid: &str,
    ) -> (Option<TouchState>, Vec<TouchFrame>, u64) {
        self.with_pad(uuid, |pad| {
            let touch = pad.hid.as_ref().and_then(|h| h.touch);
            let now = pad.latest.map(|f| f.t_micros).unwrap_or(0);
            let trail: Vec<TouchFrame> = pad
                .touch_trail
                .iter()
                .rev()
                .take(400)
                .rev()
                .copied()
                .collect();
            (touch, trail, now)
        })
        .unwrap_or((None, Vec::new(), 0))
    }

    /// Fire a pad's rumble motors through the HID thread.
    pub fn send_rumble(&self, uuid: &str, left: u8, right: u8, ms: u32) {
        let bytes = self
            .with_pad(uuid, |pad| pad.info.uuid_bytes)
            .unwrap_or([0; 16]);
        self.hid.rumble(&bytes, left, right, ms);
    }

    /// Pulse the motors and verify the vibration shows up in the IMU
    /// stream. Requires a pad with live IMU samples and a quiet baseline.
    pub fn start_rumble_verify(&mut self) {
        let Some(uuid) = self.current_uuid() else {
            self.status_msg = "No controller connected".into();
            return;
        };
        let Some((baseline, samples)) = self.with_pad(&uuid, |pad| {
            let t1 = pad.latest.map(|f| f.t_micros).unwrap_or(0);
            let t0 = t1.saturating_sub(1_500_000);
            (
                imu::window_accel_stddev(&pad.imu, t0, t1),
                pad.imu.len(),
            )
        }) else {
            self.status_msg = "Pad disappeared".into();
            return;
        };
        if samples < 30 {
            self.status_msg =
                "No IMU data on this pad; verify needs PlayStation or Nintendo".into();
            return;
        }
        if baseline > 0.05 {
            self.status_msg = format!(
                "Pad is moving (noise {:.3} g); set it still and retry",
                baseline
            );
            return;
        }
        let ms = self.rumble_ms.max(600);
        let Some(t0) = self.latest_t(&uuid) else {
            self.status_msg = "Waiting for first frame".into();
            return;
        };
        self.send_rumble(&uuid, self.rumble_left, self.rumble_right, ms);
        self.rumble_verify = Some(RumbleVerify {
            uuid,
            t0,
            len_micros: ms as u64 * 1000,
            baseline,
            during: None,
            detected: None,
        });
        self.status_msg =
            "Rumble verify: pulsing motors, measuring IMU noise...".into();
    }

    /// Advance a pending rumble verification once the pulse plus settle
    /// time has elapsed, then score the during-pulse noise floor.
    fn tick_rumble_verify(&mut self) {
        let finished = match &self.rumble_verify {
            Some(v) if v.during.is_none() => {
                let end = v.t0 + v.len_micros + 150_000;
                if self.latest_t(&v.uuid).map(|t| t >= end).unwrap_or(false) {
                    Some((v.uuid.clone(), v.t0, v.len_micros, v.baseline))
                } else {
                    None
                }
            }
            _ => None,
        };
        let Some((uuid, t0, len, baseline)) = finished else {
            return;
        };
        // Skip the first 300 ms (motor spin-up) and last 50 ms (the
        // auto-stop may already be landing).
        let w0 = t0 + 300_000;
        let w1 = t0 + len.saturating_sub(50_000);
        let during = self
            .with_pad(&uuid, |pad| imu::window_accel_stddev(&pad.imu, w0, w1))
            .unwrap_or(0.0);
        let detected = during > (baseline * 4.0).max(0.02);
        self.rumble_verify = Some(RumbleVerify {
            uuid,
            t0,
            len_micros: len,
            baseline,
            during: Some(during),
            detected: Some(detected),
        });
    }

    /// Current settings snapshot for change detection.
    fn current_settings(&self) -> AppSettings {
        AppSettings {
            drift_seconds: self.drift_seconds,
            drift_warn_std: self.drift_thresholds.warn_std,
            drift_fail_std: self.drift_thresholds.fail_std,
            drift_fail_mean: self.drift_thresholds.fail_mean,
            dz_seconds: self.dz_seconds,
            imu_seconds: self.imu_seconds,
            btn_auto_finish: self.btn_auto_finish,
        }
    }

    fn save_settings_if_changed(&mut self) {
        let cur = self.current_settings();
        if cur != self.settings_saved {
            if settings::save(&cur).is_ok() {
                self.settings_saved = cur;
            }
        }
    }

    pub fn start_test(&mut self, kind: TestKind) {
        // Only one test can run at a time; finish any active one first so
        // its partial data is not silently discarded.
        if self.active.is_some() {
            self.stop_test();
        }
        let Some(uuid) = self.current_uuid() else {
            self.status_msg = "No controller connected".into();
            return;
        };
        let Some(t0) = self.latest_t(&uuid) else {
            self.status_msg = "Waiting for first frame".into();
            return;
        };
        let deadline = match kind {
            TestKind::Drift => Some(t0 + self.drift_seconds * 1_000_000),
            TestKind::Deadzone => Some(t0 + self.dz_seconds * 1_000_000),
            TestKind::Imu => Some(t0 + self.imu_seconds * 1_000_000),
            _ => None,
        };
        let stick = if kind == TestKind::Sweep {
            Some(self.sweep_stick)
        } else {
            None
        };
        self.save_settings_if_changed();
        self.active = Some(ActiveTest {
            kind,
            uuid,
            t0,
            deadline,
            stick,
            started_wall: chrono::Local::now().to_rfc3339(),
        });
        self.live = LiveCache::default();
        self.refresh_live();
        self.status_msg = format!("Started {}", kind.label());
    }

    pub fn stop_test(&mut self) {
        let Some(active) = self.active.take() else {
            return;
        };
        let result = self.finish_test(&active);
        if let Some(r) = result {
            self.completed.push(r);
            self.status_msg = format!("Finished {}", active.kind.label());
        }
        self.live = LiveCache::default();
    }

    /// Recompute the live analysis for the running test. Called at a
    /// throttled rate from tick() because the analyzers scan the whole
    /// test window and are too heavy for every UI frame.
    fn refresh_live(&mut self) {
        let Some(a) = self.active.as_ref() else {
            return;
        };
        let kind = a.kind;
        let uuid = a.uuid.clone();
        let t0 = a.t0;
        let stick = a.stick.unwrap_or(self.sweep_stick);

        match kind {
            TestKind::Drift => {
                let th = self.drift_thresholds;
                self.live.drift = self.with_pad_history(&uuid, |_, hist| {
                    drift::analyze_drift(
                        hist,
                        t0,
                        hist.back().map(|f| f.t_micros).unwrap_or(t0),
                        th,
                    )
                });
            }
            TestKind::Deadzone => {
                self.live.deadzone = self.with_pad_history(&uuid, |_, hist| {
                    deadzone::analyze_deadzone(
                        hist,
                        t0,
                        hist.back().map(|f| f.t_micros).unwrap_or(t0),
                    )
                });
            }
            TestKind::Sweep => {
                self.live.sweep = self.with_pad_history(&uuid, |_, hist| {
                    sweep::analyze_sweep(
                        hist,
                        t0,
                        hist.back().map(|f| f.t_micros).unwrap_or(t0),
                        stick,
                    )
                });
            }
            TestKind::Buttons => {
                self.live.buttons = self.with_pad_history(&uuid, |pad, hist| {
                    let t1 = hist.back().map(|f| f.t_micros).unwrap_or(t0);
                    let (tested, total, untested, lt, rt) =
                        buttons::live_progress(hist, t0, t1, pad.caps.as_ref());
                    ButtonsLive {
                        tested,
                        total,
                        untested,
                        lt,
                        rt,
                    }
                });
            }
            TestKind::Imu => {
                self.live.imu = self.with_pad(&uuid, |pad| {
                    let t1 = pad.latest.map(|f| f.t_micros).unwrap_or(t0);
                    imu::analyze_imu(&pad.imu, t0, t1)
                });
            }
            TestKind::Triggers => {
                self.live.triggers = self.with_pad_history(&uuid, |_, hist| {
                    let t1 = hist.back().map(|f| f.t_micros).unwrap_or(t0);
                    trigger::analyze_triggers(hist, t0, t1)
                });
            }
        }
    }

    fn finish_test(&mut self, active: &ActiveTest) -> Option<CompletedTest> {
        let s = self.shared.lock().unwrap();
        let idx = s.pad_index(&active.uuid)?;
        let pad = &s.pads[idx];
        let t1 = pad.latest.map(|f| f.t_micros).unwrap_or(active.t0);
        let frames: Vec<PadFrame> = pad
            .history
            .iter()
            .filter(|f| f.t_micros >= active.t0)
            .copied()
            .collect();

        let name = pad.info.name.clone();
        let uuid = pad.info.uuid.clone();
        let n = frames.len();
        let dur = crate::tests::common::duration_secs(active.t0, t1);

        let (verdict, summary, details) = match active.kind {
            TestKind::Drift => {
                let rep = drift::analyze_drift(
                    &pad.history,
                    active.t0,
                    t1,
                    self.drift_thresholds,
                );
                let worst = rep.axes.iter().map(|a| a.score).fold(0.0f32, f32::max);
                let summary = format!(
                    "worst drift score {:.2}% over {:.0}s",
                    worst * 100.0,
                    rep.duration_secs
                );
                (
                    rep.verdict,
                    summary,
                    serde_json::to_value(&rep).unwrap_or_default(),
                )
            }
            TestKind::Deadzone => {
                let rep = deadzone::analyze_deadzone(&pad.history, active.t0, t1);
                let max_rec = rep
                    .axes
                    .iter()
                    .map(|a| a.recommended)
                    .fold(0.0f32, f32::max);
                let summary = format!(
                    "max recommended deadzone {:.2}%",
                    max_rec * 100.0
                );
                (
                    rep.verdict,
                    summary,
                    serde_json::to_value(&rep).unwrap_or_default(),
                )
            }
            TestKind::Sweep => {
                let stick = active.stick.unwrap_or(Stick::Left);
                let rep = sweep::analyze_sweep(&pad.history, active.t0, t1, stick);
                let summary = format!(
                    "{} coverage {:.0}%, max radius {:.0}%",
                    stick.label(),
                    rep.angular_coverage * 100.0,
                    rep.radius_max * 100.0
                );
                (
                    rep.verdict,
                    summary,
                    serde_json::to_value(&rep).unwrap_or_default(),
                )
            }
            TestKind::Buttons => {
                let rep =
                    buttons::analyze_buttons(&pad.history, active.t0, t1, pad.caps.as_ref());
                let summary = if rep.chatty_inputs.is_empty() {
                    format!("{}/{} inputs tested", rep.tested_count, rep.total_count)
                } else {
                    format!(
                        "{}/{} inputs, chatter on {}",
                        rep.tested_count,
                        rep.total_count,
                        rep.chatty_inputs.join(", ")
                    )
                };
                (
                    rep.verdict,
                    summary,
                    serde_json::to_value(&rep).unwrap_or_default(),
                )
            }
            TestKind::Imu => {
                let rep = imu::analyze_imu(&pad.imu, active.t0, t1);
                let summary = if rep.sample_count == 0 {
                    "no IMU data (pad may not expose motion sensors)".to_string()
                } else {
                    format!(
                        "gyro noise {:.2} dps, accel noise {:.3} g, gravity {:.2}g",
                        rep.worst_gyro_stddev,
                        rep.worst_accel_stddev,
                        rep.gravity_g
                    )
                };
                (
                    rep.verdict,
                    summary,
                    serde_json::to_value(&rep).unwrap_or_default(),
                )
            }
            TestKind::Triggers => {
                let rep = trigger::analyze_triggers(&pad.history, active.t0, t1);
                let cov = rep
                    .axes
                    .iter()
                    .map(|a| a.coverage)
                    .fold(1.0f32, f32::min);
                let summary = format!(
                    "worst trigger coverage {:.0}%, {} samples",
                    cov * 100.0,
                    rep.sample_count
                );
                (
                    rep.verdict,
                    summary,
                    serde_json::to_value(&rep).unwrap_or_default(),
                )
            }
        };

        let result = TestResult::new(
            active.kind,
            &name,
            &uuid,
            active.started_wall.clone(),
            dur,
            n,
            verdict,
            summary,
            details,
        );
        // Persist to history; a write failure must not lose the result.
        let _ = settings::append_history(&result);
        self.history.push(result.clone());
        if self.history.len() > 500 {
            let excess = self.history.len() - 500;
            self.history.drain(0..excess);
        }
        Some(CompletedTest { result, frames })
    }

    /// Per-frame housekeeping: auto-stop tests whose deadline passed or
    /// whose pad went silent, and throttled live analysis refreshes.
    pub fn tick(&mut self, ctx: &egui::Context) {
        self.ui_frame = self.ui_frame.wrapping_add(1);
        if self.request_stop_after_frame {
            self.request_stop_after_frame = false;
            self.stop_test();
        }
        if let Some(active) = &self.active {
            // Check deadline using the pad's latest frame time.
            let now_t = self.latest_t(&active.uuid);
            let stale = now_t.map(|t| {
                active
                    .deadline
                    .map(|d| t >= d)
                    .unwrap_or(false)
                    || t.saturating_sub(active.t0) > 120_000_000 // 120s hard cap
            });
            let pad_gone = self
                .shared
                .lock()
                .map(|s| s.pad_index(&active.uuid).is_none())
                .unwrap_or(true);

            if stale == Some(true) {
                // Small delay so the UI can show the final state once.
                self.stop_test();
            } else if pad_gone {
                self.status_msg = "controller disconnected, test aborted".into();
                self.stop_test();
            }
        }
        // Refresh live analysis while a test runs. The deadzone analyzer
        // sorts the whole window, so it runs at ~1 Hz; the others are
        // single-pass and run at ~10 Hz.
        if self.active.is_some() {
            let every = match self.active.as_ref().map(|a| a.kind) {
                Some(TestKind::Deadzone) => 60,
                _ => 6,
            };
            if self.ui_frame.is_multiple_of(every) {
                self.refresh_live();
            }
        }
        // Persist settings when they drift from the last saved snapshot.
        if self.ui_frame.is_multiple_of(120) {
            self.save_settings_if_changed();
        }
        self.tick_rumble_verify();
        // Repaint quickly while a pad is connected (live scopes need it);
        // idle with no pads the UI is static, so relax to ~4 Hz.
        let interval = {
            let has_pads = self
                .shared
                .lock()
                .map(|s| !s.pads.is_empty())
                .unwrap_or(false);
            if has_pads {
                std::time::Duration::from_millis(16)
            } else {
                std::time::Duration::from_millis(250)
            }
        };
        ctx.request_repaint_after(interval);
    }

    pub fn export_json(&self) -> Result<String, String> {
        let results: Vec<&TestResult> = self.completed.iter().map(|c| &c.result).collect();
        let pads = self.pad_views();
        let doc = serde_json::json!({
            "suite": "CtrlBench",
            "version": env!("CARGO_PKG_VERSION"),
            "exported_at": chrono::Local::now().to_rfc3339(),
            "devices": pads.iter().map(|p| serde_json::json!({
                "name": p.info.name,
                "uuid": p.info.uuid,
                "vid": p.info.vendor_id,
                "pid": p.info.product_id,
                "axes": p.info.axes_count,
                "buttons": p.info.buttons_count,
                "battery": format!("{:?} {:?}", p.battery.state, p.battery.percent),
                "hid_profile": p.hid.as_ref().and_then(|h| h.profile.clone()),
                "firmware": p.hid.as_ref().and_then(|h| h.firmware.clone()),
                "caps": p.caps,
            })).collect::<Vec<_>>(),
            "results": results,
        });
        let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let path = format!("ctrlbench-report-{ts}.json");
        std::fs::write(&path, serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        Ok(path)
    }

    /// Self-contained HTML report: inline CSS, no external resources.
    pub fn export_html(&self) -> Result<String, String> {
        fn esc(s: &str) -> String {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
        }
        fn badge(v: crate::tests::Verdict) -> &'static str {
            match v {
                crate::tests::Verdict::Pass => "<span class=\"b pass\">PASS</span>",
                crate::tests::Verdict::Warn => "<span class=\"b warn\">WARN</span>",
                crate::tests::Verdict::Fail => "<span class=\"b fail\">FAIL</span>",
                crate::tests::Verdict::Incomplete => "<span class=\"b inc\">INCOMPLETE</span>",
            }
        }
        // Stick-position sparkline as an inline SVG polyline pair.
        fn sparkline(frames: &[PadFrame]) -> String {
            if frames.len() < 2 {
                return String::new();
            }
            let step = (frames.len() / 400).max(1);
            let mut lx = String::new();
            let mut ly = String::new();
            for (i, f) in frames.iter().step_by(step).enumerate() {
                let x = i as f32 / (frames.len() / step).max(1) as f32 * 280.0 + 10.0;
                lx.push_str(&format!("{x:.1},{:.1} ", 50.0 - f.axes[0] * 40.0));
                ly.push_str(&format!("{x:.1},{:.1} ", 50.0 - f.axes[1] * 40.0));
            }
            format!(
                "<svg width=\"300\" height=\"100\" class=\"spark\">\
                 <rect x=\"10\" y=\"10\" width=\"280\" height=\"80\" fill=\"#1a1d24\"/>\
                 <line x1=\"10\" y1=\"50\" x2=\"290\" y2=\"50\" stroke=\"#333\"/>\
                 <polyline points=\"{lx}\" fill=\"none\" stroke=\"#4da3ff\" stroke-width=\"1\"/>\
                 <polyline points=\"{ly}\" fill=\"none\" stroke=\"#51c878\" stroke-width=\"1\"/>\
                 </svg>"
            )
        }

        let mut h = String::with_capacity(8192);
        h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\">");
        h.push_str("<title>CtrlBench Report</title><style>");
        h.push_str(
            "body{background:#14161a;color:#d7dae0;font-family:system-ui,sans-serif;\
             max-width:960px;margin:24px auto;padding:0 16px}\
             h1{font-size:22px}h2{font-size:16px;margin-top:28px;color:#9fb4d8}\
             table{border-collapse:collapse;width:100%;font-size:13px}\
             td,th{border-bottom:1px solid #2a2e36;padding:5px 8px;text-align:left}\
             th{color:#8a93a3;font-weight:600}\
             .b{padding:2px 8px;border-radius:4px;font:600 11px monospace}\
             .pass{background:#14532d;color:#86efac}.warn{background:#713f12;color:#fde047}\
             .fail{background:#7f1d1d;color:#fca5a5}.inc{background:#3f3f46;color:#d4d4d8}\
             details{margin:6px 0}summary{cursor:pointer;color:#9fb4d8}\
             pre{background:#1a1d24;padding:10px;border-radius:6px;overflow:auto;\
             font-size:11px;color:#a8b3c5}\
             .spark{border:1px solid #2a2e36;border-radius:6px}\
             .muted{color:#8a93a3;font-size:12px}\
             </style></head><body>");
        h.push_str(&format!(
            "<h1>CtrlBench Report</h1><p class=\"muted\">suite v{} &middot; exported {}</p>",
            env!("CARGO_PKG_VERSION"),
            esc(&chrono::Local::now().to_rfc3339())
        ));

        // Devices section.
        h.push_str("<h2>Devices</h2><table><tr><th>Name</th><th>USB ID</th><th>Bus</th><th>Profile</th><th>Battery</th><th>Firmware</th></tr>");
        for p in self.pad_views() {
            let (vidpid, bus, profile, fw) = match &p.hid {
                Some(hid) => {
                    let vp = p
                        .info
                        .vid_pid()
                        .map(|(v, pr)| format!("{:04x}:{:04x}", v, pr))
                        .unwrap_or_else(|| "-".into());
                    let f = hid
                        .firmware
                        .as_ref()
                        .and_then(|f| f.firmware.map(|x| format!("0x{x:08x}")))
                        .unwrap_or_else(|| "-".into());
                    (
                        vp,
                        hid.bus.clone().unwrap_or_else(|| "-".into()),
                        hid.profile.clone().unwrap_or_else(|| "-".into()),
                        f,
                    )
                }
                None => (
                    p.info
                        .vid_pid()
                        .map(|(v, pr)| format!("{:04x}:{:04x}", v, pr))
                        .unwrap_or_else(|| "-".into()),
                    "-".into(),
                    "-".into(),
                    "-".into(),
                ),
            };
            let batt = format!("{:?} {:?}", p.battery.state, p.battery.percent);
            h.push_str(&format!(
                "<tr><td>{}</td><td class=\"muted\">{}</td><td>{}</td><td>{}</td><td>{}</td><td class=\"muted\">{}</td></tr>",
                esc(&p.info.name),
                esc(&vidpid),
                esc(&bus),
                esc(&profile),
                esc(&batt),
                esc(&fw),
            ));
        }
        h.push_str("</table>");

        // Results section.
        h.push_str("<h2>Test Results</h2>");
        if self.completed.is_empty() {
            h.push_str("<p class=\"muted\">No tests in this session.</p>");
        }
        for t in &self.completed {
            h.push_str(&format!(
                "<h2 style=\"font-size:14px\">{}{}</h2>",
                esc(&t.result.kind.label()),
                badge(t.result.verdict)
            ));
            h.push_str(&format!(
                "<p class=\"muted\">{} &middot; {} &middot; {:.0}s &middot; {} samples &middot; {}</p>",
                esc(&t.result.pad_name),
                esc(&t.result.started_at),
                t.result.duration_secs,
                t.result.samples,
                esc(&t.result.summary)
            ));
            h.push_str(&sparkline(&t.frames));
            h.push_str("<details><summary>details</summary><pre>");
            h.push_str(&esc(&serde_json::to_string_pretty(&t.result.details).unwrap_or_default()));
            h.push_str("</pre></details>");
        }

        if !self.history.is_empty() {
            h.push_str(&format!(
                "<h2>History</h2><p class=\"muted\">{} persisted results on record.</p>",
                self.history.len()
            ));
        }
        h.push_str("</body></html>");

        let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let path = format!("ctrlbench-report-{ts}.html");
        std::fs::write(&path, h).map_err(|e| e.to_string())?;
        Ok(path)
    }

    pub fn export_csv(&self, idx: usize) -> Result<String, String> {
        let Some(test) = self.completed.get(idx) else {
            return Err("no such test".into());
        };
        let mut out = String::from(
            "t_micros,lx,ly,rx,ry,lt,rt,dpx,dpy,\
             south,east,north,west,c,z,lt1,rt1,lt2,rt2,select,start,mode,l3,r3,dup,ddown,dleft,dright\n",
        );
        for f in &test.frames {
            let mut line = format!(
                "{},{:.5},{:.5},{:.5},{:.5},{:.5},{:.5},{:.5},{:.5}",
                f.t_micros,
                f.axes[0], f.axes[1], f.axes[2], f.axes[3],
                f.axes[4], f.axes[5], f.axes[6], f.axes[7],
            );
            for &b in f.buttons.iter() {
                line.push(',');
                line.push(if b { '1' } else { '0' });
            }
            out.push_str(&line);
            out.push('\n');
        }
        let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let kind = match test.result.kind {
            TestKind::Drift => "drift",
            TestKind::Deadzone => "deadzone",
            TestKind::Sweep => "sweep",
            TestKind::Buttons => "buttons",
            TestKind::Imu => "imu",
            TestKind::Triggers => "triggers",
        };
        let path = format!("ctrlbench-{kind}-{ts}.csv");
        std::fs::write(&path, out).map_err(|e| e.to_string())?;
        Ok(path)
    }

    pub fn status(&self) -> &str {
        &self.status_msg
    }

    /// Most recent completed test of a kind.
    pub fn last_completed(&self, kind: TestKind) -> Option<&CompletedTest> {
        self.completed
            .iter()
            .rev()
            .find(|c| c.result.kind == kind)
    }
}
