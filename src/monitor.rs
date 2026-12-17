//! Input monitor thread: owns the gilrs context, samples every connected
//! pad at a fixed rate and maintains the rolling frame history used by the
//! test modules.

use crate::model::*;
use gilrs::ev::AxisOrBtn;
use gilrs::{Axis, Button, Gamepad, Gilrs};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Sampling period: 250 Hz.
const TICK: Duration = Duration::from_micros(4_000);
/// How often OS power info (sysfs on Linux) is refreshed.
const POWER_REFRESH: Duration = Duration::from_secs(2);

/// Handle to the running monitor. Dropping it stops the thread.
pub struct Monitor {
    pub shared: Arc<Mutex<Shared>>,
    handle: Option<JoinHandle<()>>,
}

impl Monitor {
    pub fn start() -> Self {
        let shared = Arc::new(Mutex::new(Shared::new()));
        let shared2 = Arc::clone(&shared);
        let handle = std::thread::Builder::new()
            .name("ctrlbench-monitor".into())
            .spawn(move || monitor_loop(shared2))
            .expect("failed to spawn monitor thread");
        Monitor {
            shared,
            handle: Some(handle),
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        if let Ok(mut s) = self.shared.lock() {
            s.running = false;
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn monitor_loop(shared: Arc<Mutex<Shared>>) {
    let mut gilrs = match Gilrs::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("ctrlbench: gilrs init failed: {e}");
            return;
        }
    };

    // Time origin shared with the HID thread so IMU/touch timestamps
    // and PadFrame timestamps live on the same clock.
    let epoch = shared.lock().map(|s| s.epoch).unwrap_or_else(|_| Instant::now());
    let mut last_power = Instant::now() - POWER_REFRESH;

    while shared.lock().map(|s| s.running).unwrap_or(false) {
        // Block briefly for the next event, then drain everything pending.
        // Connect/disconnect are handled by the reconcile pass below.
        if gilrs.next_event_blocking(Some(TICK)).is_some() {
            while gilrs.next_event().is_some() {}
        }

        // Sample all pads and reconcile the pad list with reality.
        let t = epoch.elapsed().as_micros() as u64;
        let mut uuids: HashSet<[u8; 16]> = HashSet::new();

        let mut added = false;
        {
            let mut s = shared.lock().unwrap();
            for (_, gp) in gilrs.gamepads() {
                let uuid = gp.uuid();
                uuids.insert(uuid);
                let frame = sample_pad(&gp, t);
                match s.pad_index_bytes(&uuid) {
                    Some(idx) => {
                        let p = &mut s.pads[idx];
                        // Counts grow as the pad reports more elements;
                        // identity fields never change, so only refresh
                        // the cheap counters instead of rebuilding PadInfo.
                        p.info.axes_count = gp.state().axes().count();
                        p.info.buttons_count = gp.state().buttons().count();
                        p.latest = Some(frame);
                        p.history.push_back(frame);
                        if p.history.len() > HISTORY_CAP {
                            p.history.pop_front();
                        }
                    }
                    None => {
                        let mut p = PadShared::new(pad_info(&gp));
                        p.caps = pad_caps(&gp);
                        p.latest = Some(frame);
                        p.history.push_back(frame);
                        s.pads.push(p);
                        added = true;
                    }
                }
            }
            // Drop pads that disappeared.
            let before = s.pads.len();
            s.pads.retain(|p| uuids.contains(&p.info.uuid_bytes));
            if added || s.pads.len() != before {
                s.pads_generation += 1;
            }
        }

        // Refresh OS power info at a slower cadence.
        if last_power.elapsed() >= POWER_REFRESH {
            last_power = Instant::now();
            let powers: Vec<([u8; 16], BatteryReading)> = gilrs
                .gamepads()
                .map(|(_, gp)| (gp.uuid(), power_info_to_battery(gp.power_info())))
                .collect();
            if let Ok(mut s) = shared.lock() {
                for (uuid, reading) in powers {
                    if let Some(idx) = s.pad_index_bytes(&uuid) {
                        s.pads[idx].os_power = reading;
                    }
                }
            }
        }
    }
}

fn pad_info(gp: &Gamepad<'_>) -> PadInfo {
    let uuid = gp.uuid();
    PadInfo {
        name: gp.os_name().to_string(),
        uuid: hex_uuid(uuid),
        uuid_bytes: uuid,
        vendor_id: gp.vendor_id(),
        product_id: gp.product_id(),
        axes_count: gp.state().axes().count(),
        buttons_count: gp.state().buttons().count(),
    }
}

/// Detect which tracked inputs the pad exposes. gilrs builds a per-device
/// element mapping from the reported capabilities, so `button_code` /
/// `axis_code` return None for inputs the pad does not have.
fn pad_caps(gp: &Gamepad<'_>) -> Option<PadCaps> {
    let mut buttons = [false; BUTTON_COUNT];
    for (i, b) in TRACKED_BUTTONS.iter().enumerate() {
        buttons[i] = gp.button_code(*b).is_some();
    }
    // Hat-style d-pads (PlayStation pads) expose ABS_HAT axes instead of
    // BTN_DPAD_* buttons; gilrs synthesizes the button events for them.
    if gp.axis_code(Axis::DPadX).is_some() || gp.axis_code(Axis::DPadY).is_some() {
        for i in DPAD_FIRST..BUTTON_COUNT {
            buttons[i] = true;
        }
    }
    let triggers = [
        gp.axis_code(Axis::LeftZ).is_some(),
        gp.axis_code(Axis::RightZ).is_some(),
    ];
    let any = buttons.iter().any(|&b| b) || triggers.iter().any(|&t| t);
    // All-false means the mapping was not ready or the pad is exotic;
    // report None so callers fall back to requiring the full set.
    any.then_some(PadCaps { buttons, triggers })
}

fn sample_pad(gp: &Gamepad<'_>, t: u64) -> PadFrame {
    let mut axes = [0.0f32; AXIS_COUNT];
    for (i, ax) in TRACKED_AXES.iter().enumerate() {
        let v = axis_raw(gp, *ax);
        let v = if v.is_finite() { v } else { 0.0 };
        axes[i] = match ax {
            // gilrs reports trigger axes in [-1, 1]; normalize to [0, 1].
            Axis::LeftZ | Axis::RightZ => ((v + 1.0) * 0.5).clamp(0.0, 1.0),
            _ => v.clamp(-1.0, 1.0),
        };
    }
    let mut buttons = [false; BUTTON_COUNT];
    for (i, b) in TRACKED_BUTTONS.iter().enumerate() {
        buttons[i] = gp.is_pressed(*b);
    }
    PadFrame {
        t_micros: t,
        axes,
        buttons,
    }
}

/// Raw axis value in gilrs' [-1, 1] space, or the axis's neutral value
/// when the pad does not report it. `Gamepad::value` yields 0.0 for dead
/// axes, which sticks tolerate (that is centered) but triggers would read
/// as a phantom half-press after the [0, 1] normalization.
fn axis_raw(gp: &Gamepad<'_>, axis: Axis) -> f32 {
    let is_trigger = matches!(axis, Axis::LeftZ | Axis::RightZ);
    if gp.axis_data(axis).is_some() {
        return gp.value(axis);
    }
    if is_trigger {
        // Some backends (Windows WGI) expose analog triggers as LT2/RT2
        // axis codes mapped onto the digital trigger buttons instead of
        // LeftZ/RightZ. Find the axis-kind code carrying that value.
        let btn = match axis {
            Axis::LeftZ => Button::LeftTrigger2,
            _ => Button::RightTrigger2,
        };
        for (code, data) in gp.state().axes() {
            if gp.axis_or_btn_name(code) == Some(AxisOrBtn::Btn(btn)) {
                let v = data.value();
                if v.is_finite() {
                    return v;
                }
            }
        }
    }
    if is_trigger { -1.0 } else { 0.0 }
}

pub fn hex_uuid(uuid: [u8; 16]) -> String {
    uuid.iter().map(|b| format!("{b:02x}")).collect()
}
