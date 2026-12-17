//! Core data model: tracked elements, sampled frames, pad state shared
//! between the input monitor thread, the HID thread and the UI.

use gilrs::{Axis, Button, PowerInfo};
use std::collections::VecDeque;
use std::time::Instant;

/// Number of axes tracked per frame.
pub const AXIS_COUNT: usize = 8;
/// Number of buttons tracked per frame.
pub const BUTTON_COUNT: usize = 19;
/// Rolling history depth per pad. At 250 Hz this covers ~128 seconds,
/// which must exceed the 120 s hard cap on test duration or early frames
/// of long tests would be evicted before analysis.
pub const HISTORY_CAP: usize = 32_000;
/// Rolling IMU sample depth per pad. Motion-capable pads stream at
/// roughly 200-1000 Hz, so this covers ~30-160 s depending on the pad.
pub const IMU_CAP: usize = 32_768;
/// Touchpad trail depth, roughly one second of reports.
pub const TOUCH_CAP: usize = 1024;

/// Axes we sample every tick, in frame order.
pub const TRACKED_AXES: [Axis; AXIS_COUNT] = [
    Axis::LeftStickX,
    Axis::LeftStickY,
    Axis::RightStickX,
    Axis::RightStickY,
    Axis::LeftZ,  // L2 / LT analog
    Axis::RightZ, // R2 / RT analog
    Axis::DPadX,
    Axis::DPadY,
];

pub const AXIS_NAMES: [&str; AXIS_COUNT] = [
    "LS X", "LS Y", "RS X", "RS Y", "L2", "R2", "DP X", "DP Y",
];

/// Buttons we sample every tick, in frame order.
pub const TRACKED_BUTTONS: [Button; BUTTON_COUNT] = [
    Button::South,
    Button::East,
    Button::North,
    Button::West,
    Button::C,
    Button::Z,
    Button::LeftTrigger,  // L1
    Button::RightTrigger, // R1
    Button::LeftTrigger2, // L2 (digital edge of analog trigger)
    Button::RightTrigger2,
    Button::Select,
    Button::Start,
    Button::Mode,
    Button::LeftThumb,  // L3
    Button::RightThumb, // R3
    Button::DPadUp,
    Button::DPadDown,
    Button::DPadLeft,
    Button::DPadRight,
];

pub const BUTTON_NAMES: [&str; BUTTON_COUNT] = [
    "South (A/Cross)",
    "East (B/Circle)",
    "North (Y/Triangle)",
    "West (X/Square)",
    "C (right face)",
    "Z (left face)",
    "L1",
    "R1",
    "L2",
    "R2",
    "Select/Share",
    "Start/Options",
    "Mode/PS/Home",
    "L3 (LS click)",
    "R3 (RS click)",
    "DPad Up",
    "DPad Down",
    "DPad Left",
    "DPad Right",
];

/// Index of the first d-pad entry in TRACKED_BUTTONS; the last four
/// buttons are always the four directions.
pub const DPAD_FIRST: usize = BUTTON_COUNT - 4;

// Axis indices (frame order)
pub const A_LSX: usize = 0;
pub const A_LSY: usize = 1;
pub const A_RSX: usize = 2;
pub const A_RSY: usize = 3;
pub const A_LT: usize = 4;
pub const A_RT: usize = 5;

/// One sample of a pad. Cheap to copy: ~64 bytes.
#[derive(Clone, Copy, Debug)]
pub struct PadFrame {
    /// Microseconds since the shared epoch (same clock as IMU/touch
    /// timestamps from the HID thread).
    pub t_micros: u64,
    /// Axis values: sticks and dpad in [-1, 1] (Y positive = up),
    /// analog triggers normalized to [0, 1].
    pub axes: [f32; AXIS_COUNT],
    pub buttons: [bool; BUTTON_COUNT],
}

impl PadFrame {
    /// Left stick position as (x, y) with y positive = up.
    pub fn left_stick(&self) -> (f32, f32) {
        (self.axes[A_LSX], self.axes[A_LSY])
    }

    pub fn right_stick(&self) -> (f32, f32) {
        (self.axes[A_RSX], self.axes[A_RSY])
    }
}

/// Static identity of a pad, captured at connect time.
#[derive(Clone, Debug, serde::Serialize)]
pub struct PadInfo {
    pub name: String,
    pub uuid: String,
    pub uuid_bytes: [u8; 16],
    pub vendor_id: Option<u16>,
    pub product_id: Option<u16>,
    pub axes_count: usize,
    pub buttons_count: usize,
}

impl PadInfo {
    pub fn vid_pid(&self) -> Option<(u16, u16)> {
        match (self.vendor_id, self.product_id) {
            (Some(v), Some(p)) => Some((v, p)),
            _ => None,
        }
    }
}

/// One 6-axis IMU sample in physical units: accel in g, gyro in deg/s.
/// Produced by the HID thread from vendor input reports; the monitor's
/// gilrs frames do not carry IMU data.
#[derive(Clone, Copy, Debug)]
pub struct ImuSample {
    /// Microseconds since the shared epoch (same clock as PadFrame).
    pub t_micros: u64,
    pub accel: [f32; 3],
    pub gyro: [f32; 3],
}

/// Decoded IMU values before timestamping, as returned by report parsers.
#[derive(Clone, Copy, Debug)]
pub struct ImuData {
    pub accel: [f32; 3],
    pub gyro: [f32; 3],
}

/// One touchpad contact, normalized to 0..1 across the pad surface.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct TouchPoint {
    pub active: bool,
    /// Contact id reported by the device (0 when unused).
    pub id: u8,
    pub x: f32,
    pub y: f32,
}

/// Latest touchpad state published by the HID thread.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct TouchState {
    pub points: [TouchPoint; 2],
}

/// Touch state plus arrival time, kept as a short trail for display.
#[derive(Clone, Copy, Debug)]
pub struct TouchFrame {
    pub t_micros: u64,
    pub points: [TouchPoint; 2],
}

/// Factory motion-sensor calibration read from the device's calibration
/// feature report (PlayStation pads). Raw register values; interpretation
/// follows hid-playstation.c (gyro axes are pitch/yaw/roll order, accel
/// axes are x/y/z).
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct CalData {
    pub gyro_bias: [i16; 3],
    pub gyro_plus: [i16; 3],
    pub gyro_minus: [i16; 3],
    pub gyro_speed_plus: i16,
    pub gyro_speed_minus: i16,
    pub acc_plus: [i16; 3],
    pub acc_minus: [i16; 3],
}

/// Where a battery reading came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum BatterySource {
    /// No data yet.
    None,
    /// Reported by the OS input layer (gilrs power_info).
    Os,
    /// Reported by raw HID input reports.
    Hid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum PowerState {
    Unknown,
    Wired,
    Discharging,
    Charging,
    Charged,
}

impl PowerState {
    pub fn label(&self) -> &'static str {
        match self {
            PowerState::Unknown => "unknown",
            PowerState::Wired => "wired",
            PowerState::Discharging => "discharging",
            PowerState::Charging => "charging",
            PowerState::Charged => "charged",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct BatteryReading {
    /// 0-100 when known.
    pub percent: Option<u8>,
    pub state: PowerState,
    pub source: BatterySource,
}

impl Default for BatteryReading {
    fn default() -> Self {
        BatteryReading {
            percent: None,
            state: PowerState::Unknown,
            source: BatterySource::None,
        }
    }
}

/// Firmware / hardware version data pulled from the device itself.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct FirmwareInfo {
    /// Raw hardware version word (meaning is vendor specific).
    pub hardware: Option<u32>,
    /// Raw firmware version word.
    pub firmware: Option<u32>,
    /// DualSense "update version" (feature version), e.g. 0x0630.
    pub update: Option<u16>,
    /// Bluetooth MAC address when the device exposes it.
    pub mac: Option<[u8; 6]>,
    /// True once a query has been attempted.
    pub queried: bool,
    pub error: Option<String>,
}

/// Everything the HID side knows about a pad.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct HidStatus {
    /// Human readable profile name, e.g. "DualSense".
    pub profile: Option<String>,
    /// "USB" or "Bluetooth".
    pub bus: Option<String>,
    /// Device node path, e.g. /dev/hidraw3.
    pub path: Option<String>,
    /// Latest battery reading parsed from HID input reports.
    pub battery: Option<BatteryReading>,
    pub firmware: Option<FirmwareInfo>,
    /// Latest decoded touchpad contacts (DualSense/DS4 only).
    pub touch: Option<TouchState>,
    /// HID input report arrival rate and interval jitter, refreshed
    /// periodically by the HID thread.
    pub report_hz: Option<f32>,
    pub report_jitter_us: Option<f32>,
    /// Factory IMU calibration values (PlayStation pads).
    pub calibration: Option<CalData>,
    /// True when the HID profile has a rumble output path we can drive.
    pub rumble: bool,
    /// Set when opening/reading failed (e.g. permissions).
    pub error: Option<String>,
    /// Raw bytes of the most recent input report (report id first),
    /// for the raw-data debug view.
    pub last_input_report: Option<Vec<u8>>,
    /// Raw bytes of the most recent output report we sent.
    pub last_output_report: Option<Vec<u8>>,
    /// Outcome of the last output-report write ("ok" or the error).
    pub output_status: Option<String>,
}

/// Which tracked inputs a pad actually exposes, derived from gilrs'
/// per-device element mapping (built from evdev capabilities on Linux,
/// SDL/XInput mappings elsewhere). Lets the buttons test scope its
/// requirements to what the pad can physically produce: an Xbox pad has
/// no C/Z face buttons, a hat-style d-pad exposes axes not buttons.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct PadCaps {
    /// Presence per TRACKED_BUTTONS index.
    pub buttons: [bool; BUTTON_COUNT],
    /// Analog trigger axes present: [left L2/LT, right R2/RT].
    pub triggers: [bool; 2],
}

/// Per-pad state shared between monitor thread, HID thread and UI.
pub struct PadShared {
    pub info: PadInfo,
    /// Latest sampled frame.
    pub latest: Option<PadFrame>,
    /// Rolling frame history for tests.
    pub history: VecDeque<PadFrame>,
    /// Battery as reported by the OS (gilrs power_info).
    pub os_power: BatteryReading,
    /// HID-side status (battery from reports, firmware, errors).
    pub hid: Option<HidStatus>,
    /// Detected input capabilities; None means "unknown, assume all".
    pub caps: Option<PadCaps>,
    /// Rolling IMU samples from HID reports, time-ordered on the same
    /// clock as `history`. Empty for pads without a motion sensor or
    /// without a matched HID handle.
    pub imu: VecDeque<ImuSample>,
    /// Short trail of touchpad states for the viewer.
    pub touch_trail: VecDeque<TouchFrame>,
}

impl PadShared {
    pub fn new(info: PadInfo) -> Self {
        PadShared {
            info,
            latest: None,
            history: VecDeque::with_capacity(1024),
            os_power: BatteryReading::default(),
            hid: None,
            caps: None,
            imu: VecDeque::with_capacity(1024),
            touch_trail: VecDeque::with_capacity(256),
        }
    }

    /// Effective battery reading: prefer raw HID data, fall back to OS.
    pub fn battery(&self) -> BatteryReading {
        if let Some(h) = &self.hid {
            if let Some(b) = h.battery {
                if b.source == BatterySource::Hid && b.state != PowerState::Unknown {
                    return b;
                }
            }
        }
        self.os_power
    }
}

/// One HID interface as reported by hidapi, for the debug view. Lets us
/// see exactly what the OS exposes when pad matching fails.
#[derive(Clone, Debug, serde::Serialize)]
pub struct HidDeviceInfo {
    pub path: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub usage_page: u16,
    pub usage: u16,
    pub interface_number: i32,
    pub product: Option<String>,
    pub serial: Option<String>,
    pub bus: String,
}

/// State shared between worker threads and the UI.
pub struct Shared {
    pub pads: Vec<PadShared>,
    /// Snapshot of every HID interface hidapi enumerated on the last
    /// rematch, for diagnosing match failures.
    pub hid_devices: Vec<HidDeviceInfo>,
    /// Bumped whenever the connected pad set changes. The HID thread
    /// watches this to re-run device matching.
    pub pads_generation: u64,
    /// Set false on shutdown so worker threads exit.
    pub running: bool,
    /// Time origin shared by the monitor (PadFrame.t_micros) and the HID
    /// thread (ImuSample/TouchFrame timestamps) so test windows line up.
    pub epoch: Instant,
}

impl Shared {
    pub fn new() -> Self {
        Shared {
            pads: Vec::new(),
            hid_devices: Vec::new(),
            pads_generation: 0,
            running: true,
            epoch: Instant::now(),
        }
    }

    /// Find pad index by uuid string.
    pub fn pad_index(&self, uuid: &str) -> Option<usize> {
        self.pads.iter().position(|p| p.info.uuid == uuid)
    }

    /// Find pad index by raw uuid bytes (hot path, no string alloc).
    pub fn pad_index_bytes(&self, uuid: &[u8; 16]) -> Option<usize> {
        self.pads.iter().position(|p| &p.info.uuid_bytes == uuid)
    }
}

/// Convert a gilrs PowerInfo into our BatteryReading.
pub fn power_info_to_battery(info: PowerInfo) -> BatteryReading {
    match info {
        PowerInfo::Discharging(p) => BatteryReading {
            percent: Some(p),
            state: PowerState::Discharging,
            source: BatterySource::Os,
        },
        PowerInfo::Charging(p) => BatteryReading {
            percent: Some(p),
            state: PowerState::Charging,
            source: BatterySource::Os,
        },
        PowerInfo::Charged => BatteryReading {
            percent: Some(100),
            state: PowerState::Charged,
            source: BatterySource::Os,
        },
        PowerInfo::Wired => BatteryReading {
            percent: None,
            state: PowerState::Wired,
            source: BatterySource::Os,
        },
        PowerInfo::Unknown => BatteryReading::default(),
    }
}
