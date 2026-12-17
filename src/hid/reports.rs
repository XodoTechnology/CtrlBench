//! Pure parsers for raw HID input/feature reports. No I/O here so every
//! parser is unit-testable against captured report bytes.
//!
//! Report layouts are taken from the Linux kernel drivers
//! (drivers/hid/hid-playstation.c, hid-nintendo.c) and SDL's HIDAPI
//! backends, which are the authoritative references for these devices.

use crate::model::{
    BatteryReading, BatterySource, CalData, FirmwareInfo, ImuData, PowerState, TouchPoint,
    TouchState,
};
use crate::hid::profile::Profile;

/// Battery state decoded from a vendor report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BattState {
    Discharging,
    Charging,
    Charged,
    Full,
    /// On external power but battery not charging (temp/voltage limit,
    /// or USB-powered mode). Matches kernel POWER_SUPPLY_STATUS_NOT_CHARGING.
    Wired,
    Unknown,
}

impl BattState {
    fn to_power(self) -> PowerState {
        match self {
            BattState::Discharging => PowerState::Discharging,
            BattState::Charging => PowerState::Charging,
            BattState::Charged | BattState::Full => PowerState::Charged,
            BattState::Wired => PowerState::Wired,
            BattState::Unknown => PowerState::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BattSample {
    pub percent: Option<u8>,
    pub state: BattState,
}

/// Parse an input report and extract battery info, if the report carries it.
/// Returns `None` when the report id is not one this profile uses for
/// battery data (or the report is too short).
pub fn parse_battery(profile: Profile, report: &[u8]) -> Option<BattSample> {
    if report.is_empty() {
        return None;
    }
    match profile {
        Profile::DualSense | Profile::DualSenseEdge => parse_sony_ds_battery(report),
        Profile::DualShock4 => parse_ds4_battery(report),
        Profile::XboxBt => parse_xbox_battery(report),
        Profile::SwitchPro | Profile::JoyCon => parse_nintendo_battery(report),
        Profile::Unknown => None,
    }
}

/// DualSense / DualSense Edge.
///
/// USB: report id 0x01, 64 bytes, status byte at index 53.
/// BT:  report id 0x31, 78 bytes, status byte at index 54.
/// Status byte: low nibble = level 0-10 (percent = level*10+5, capped 100),
/// high nibble = charge state (0 discharging, 1 charging, 2 full).
fn parse_sony_ds_battery(report: &[u8]) -> Option<BattSample> {
    let idx = match report[0] {
        0x01 if report.len() >= 64 => 53,
        0x31 if report.len() >= 78 => 54,
        _ => return None,
    };
    let b = report[idx];
    let level = b & 0x0F;
    let state = (b >> 4) & 0x0F;
    let pct = (level as u16 * 10 + 5).min(100) as u8;
    match state {
        0x0 => Some(BattSample {
            percent: Some(pct),
            state: BattState::Discharging,
        }),
        0x1 => Some(BattSample {
            percent: Some(pct),
            state: BattState::Charging,
        }),
        0x2 => Some(BattSample {
            percent: Some(100),
            state: BattState::Full,
        }),
        // 0xa/0xb: on USB power but not charging (voltage/temperature
        // out of range or charge error), per hid-playstation.c.
        0xA | 0xB => Some(BattSample {
            percent: Some(pct),
            state: BattState::Wired,
        }),
        // 0xf and anything else are error states; the kernel reports
        // them as unknown.
        _ => Some(BattSample {
            percent: None,
            state: BattState::Unknown,
        }),
    }
}

/// DualShock 4.
///
/// USB: report id 0x01, 64 bytes, status byte at index 30.
/// BT:  report id 0x11, 78 bytes, status byte at index 32.
/// Low nibble = level 0-10, bit 4 = cable connected.
fn parse_ds4_battery(report: &[u8]) -> Option<BattSample> {
    let idx = match report[0] {
        0x01 if report.len() >= 64 => 30,
        0x11 if report.len() >= 78 => 32,
        _ => return None,
    };
    let b = report[idx];
    let cable = (b & 0x10) != 0;
    let level = b & 0x0F;
    if cable {
        // On cable: 0-9 = level*10+5 charging, 10 = charging(100%),
        // 11 = full, 14/15 = error states.
        if level < 10 {
            Some(BattSample {
                percent: Some((level as u16 * 10 + 5).min(100) as u8),
                state: BattState::Charging,
            })
        } else if level == 10 {
            Some(BattSample {
                percent: Some(100),
                state: BattState::Charging,
            })
        } else if level == 11 {
            Some(BattSample {
                percent: Some(100),
                state: BattState::Full,
            })
        } else {
            Some(BattSample {
                percent: None,
                state: BattState::Unknown,
            })
        }
    } else {
        let pct = if level < 10 {
            (level as u16 * 10 + 5).min(100) as u8
        } else {
            100
        };
        Some(BattSample {
            percent: Some(pct),
            state: BattState::Discharging,
        })
    }
}

/// Xbox One / Series controllers over Bluetooth.
///
/// Report id 0x04 carries a flags byte at index 1:
/// bits 0-1 = level quarter (0=10%, 1=40%, 2=70%, 3=100%),
/// bits 2-3 = power source (0 = USB/wired).
fn parse_xbox_battery(report: &[u8]) -> Option<BattSample> {
    if report[0] != 0x04 || report.len() < 2 {
        return None;
    }
    let flags = report[1];
    let pct = [10u8, 40, 70, 100][(flags & 0x03) as usize];
    let wired = (flags & 0x0C) >> 2 == 0;
    Some(BattSample {
        percent: Some(pct),
        state: if wired {
            BattState::Charging
        } else {
            BattState::Discharging
        },
    })
}

/// Nintendo Switch Pro Controller / Joy-Cons.
///
/// Reports 0x21 (subcommand reply), 0x30/0x31/0x32/0x33 (full mode) carry
/// battery in byte 2 (`bat_con`): bit 0 = host powered, bit 4 = charging,
/// bits 5-7 = level 0-4 (empty/low/medium/high/full). Values above 4 are
/// invalid per hid-nintendo.c. Report 0x3F (simple mode) has no battery.
fn parse_nintendo_battery(report: &[u8]) -> Option<BattSample> {
    match report[0] {
        0x21 | 0x30 | 0x31 | 0x32 | 0x33 if report.len() >= 3 => {
            let b = report[2];
            let level = b >> 5;
            let charging = (b & 0x10) != 0;
            let host_powered = (b & 0x01) != 0;
            if level > 4 {
                return Some(BattSample {
                    percent: None,
                    state: BattState::Unknown,
                });
            }
            let pct = level as u16 * 25;
            let state = if charging {
                if level == 4 {
                    BattState::Charged
                } else {
                    BattState::Charging
                }
            } else if host_powered {
                // On USB power but not charging (charge done or
                // power-saving mode); the kernel has no wired state for
                // these pads, we just report it more precisely.
                if level == 4 {
                    BattState::Charged
                } else {
                    BattState::Wired
                }
            } else {
                BattState::Discharging
            };
            Some(BattSample {
                percent: Some(pct as u8),
                state,
            })
        }
        _ => None,
    }
}

/// Parse a firmware-info feature report.
///
/// DualSense: report 0x20, 64 bytes. hw_version LE32 @24, fw_version LE32
/// @28, update_version LE16 @44.
/// DS4: report 0xa3, 49 bytes. hw_version LE16 @35, fw_version LE16 @41.
pub fn parse_firmware(profile: Profile, report: &[u8]) -> Option<FirmwareInfo> {
    match profile {
        Profile::DualSense | Profile::DualSenseEdge => {
            if report.len() < 46 || report[0] != 0x20 {
                return None;
            }
            Some(FirmwareInfo {
                hardware: Some(u32::from_le_bytes([
                    report[24], report[25], report[26], report[27],
                ])),
                firmware: Some(u32::from_le_bytes([
                    report[28], report[29], report[30], report[31],
                ])),
                update: Some(u16::from_le_bytes([report[44], report[45]])),
                ..Default::default()
            })
        }
        Profile::DualShock4 => {
            if report.len() < 43 || report[0] != 0xA3 {
                return None;
            }
            Some(FirmwareInfo {
                hardware: Some(u16::from_le_bytes([report[35], report[36]]) as u32),
                firmware: Some(u16::from_le_bytes([report[41], report[42]]) as u32),
                ..Default::default()
            })
        }
        _ => None,
    }
}

/// Parse a MAC-address feature report.
///
/// DualSense: report 0x09, 20 bytes, MAC at bytes 1..7.
/// DS4 (USB only): report 0x12, 16 bytes, MAC at bytes 1..7.
pub fn parse_mac(profile: Profile, report: &[u8]) -> Option<[u8; 6]> {
    let expected = match profile {
        Profile::DualSense | Profile::DualSenseEdge => 0x09,
        // DS4 MAC report (0x12) only exists over USB.
        Profile::DualShock4 => 0x12,
        _ => return None,
    };
    if report.len() >= 7 && report[0] == expected {
        Some([
            report[1], report[2], report[3], report[4], report[5], report[6],
        ])
    } else {
        None
    }
}

/// Feature report id + size used for firmware info, if the profile has one.
pub fn firmware_query(profile: Profile) -> Option<(u8, usize)> {
    match profile {
        Profile::DualSense | Profile::DualSenseEdge => Some((0x20, 64)),
        Profile::DualShock4 => Some((0xA3, 49)),
        _ => None,
    }
}

/// Feature report id + size used for the MAC address, if any.
pub fn mac_query(profile: Profile) -> Option<(u8, usize)> {
    match profile {
        Profile::DualSense | Profile::DualSenseEdge => Some((0x09, 20)),
        // DS4 MAC report (0x12) only exists over USB.
        Profile::DualShock4 => Some((0x12, 16)),
        _ => None,
    }
}

/// Convert a parsed battery sample into the shared BatteryReading.
pub fn to_battery_reading(sample: BattSample) -> BatteryReading {
    BatteryReading {
        percent: sample.percent,
        state: sample.state.to_power(),
        source: BatterySource::Hid,
    }
}

// ---------------------------------------------------------------- IMU

/// Parse IMU samples from an input report.
///
/// Returns up to 3 samples (Nintendo reports carry 3 per packet; Sony
/// pads carry 1) as (accel g, gyro deg/s) with the timestamp left for
/// the caller to stamp. `None` when the report does not carry IMU data.
pub fn parse_imu(profile: Profile, report: &[u8]) -> Option<([ImuData; 3], usize)> {
    if report.is_empty() {
        return None;
    }
    match profile {
        Profile::DualSense | Profile::DualSenseEdge => parse_sony_imu(report),
        Profile::DualShock4 => parse_ds4_imu(report),
        Profile::SwitchPro | Profile::JoyCon => parse_nintendo_imu(report),
        _ => None,
    }
}

fn le16_i16(b: &[u8], i: usize) -> f32 {
    i16::from_le_bytes([b[i], b[i + 1]]) as f32
}

/// DualSense / DualSense Edge.
///
/// The common report body starts at buf[1] on USB (report 0x01, 64 B)
/// and buf[2] on Bluetooth (report 0x31, 78 B). Within it: gyro le16 x3
/// at +15, accel le16 x3 at +21. Nominal scales: 1024 counts/deg/s,
/// 8192 counts/g (DS_GYRO_RES_PER_DEG_S, DS_ACC_RES_PER_G).
fn parse_sony_imu(report: &[u8]) -> Option<([ImuData; 3], usize)> {
    let base = match report[0] {
        0x01 if report.len() >= 64 => 1usize,
        0x31 if report.len() >= 78 => 2,
        _ => return None,
    };
    let g = base + 15;
    let a = base + 21;
    let mut out = [ImuData {
        accel: [0.0; 3],
        gyro: [0.0; 3],
    }; 3];
    for i in 0..3 {
        out[0].gyro[i] = le16_i16(report, g + i * 2) / 1024.0;
        out[0].accel[i] = le16_i16(report, a + i * 2) / 8192.0;
    }
    Some((out, 1))
}

/// DualShock 4.
///
/// Common body at buf[1] on USB (report 0x01, 64 B) and buf[3] on
/// Bluetooth (report 0x11, 78 B). Within it: gyro le16 x3 at +12,
/// accel le16 x3 at +18. Same nominal scales as DualSense.
fn parse_ds4_imu(report: &[u8]) -> Option<([ImuData; 3], usize)> {
    let base = match report[0] {
        0x01 if report.len() >= 64 => 1usize,
        0x11 if report.len() >= 78 => 3,
        _ => return None,
    };
    let g = base + 12;
    let a = base + 18;
    let mut out = [ImuData {
        accel: [0.0; 3],
        gyro: [0.0; 3],
    }; 3];
    for i in 0..3 {
        out[0].gyro[i] = le16_i16(report, g + i * 2) / 1024.0;
        out[0].accel[i] = le16_i16(report, a + i * 2) / 8192.0;
    }
    Some((out, 1))
}

/// Nintendo Switch Pro Controller / Joy-Cons.
///
/// Report 0x30 carries 3 IMU samples at offset 13, each 6 x le16:
/// accel xyz then gyro xyz. Nominal scales: 4096 counts/g for accel,
/// ~14.25 counts/deg/s for gyro (kernel-corrected value; see
/// JC_IMU_PREC_RANGE_SCALE in hid-nintendo.c).
fn parse_nintendo_imu(report: &[u8]) -> Option<([ImuData; 3], usize)> {
    if report[0] != 0x30 || report.len() < 49 {
        return None;
    }
    let mut out = [ImuData {
        accel: [0.0; 3],
        gyro: [0.0; 3],
    }; 3];
    for s in 0..3 {
        let b = 13 + s * 12;
        for i in 0..3 {
            out[s].accel[i] = le16_i16(report, b + i * 2) / 4096.0;
            out[s].gyro[i] = le16_i16(report, b + 6 + i * 2) / 14.25;
        }
    }
    Some((out, 3))
}

// ------------------------------------------------------------- touchpad

/// Decode one 4-byte packed touch point (shared by DualSense and DS4).
/// Layout: contact u8 (bit7 = released), x_lo u8, packed x_hi:4/y_lo:4,
/// y_hi u8. Coordinates are 12-bit, normalized here to 0..1.
fn decode_touch_point(b: &[u8]) -> TouchPoint {
    let active = b[0] & 0x80 == 0;
    let x = b[1] as u16 | (((b[2] & 0x0F) as u16) << 8);
    let y = ((b[2] >> 4) as u16) | ((b[3] as u16) << 4);
    TouchPoint {
        active,
        id: b[0] & 0x7F,
        x: x as f32 / 4095.0,
        y: y as f32 / 4095.0,
    }
}

/// Parse touchpad contacts from an input report.
///
/// DualSense: 2 fixed points after the common body (buf[33] USB,
/// buf[34] BT). DS4: `num_touch_reports` 9-byte records (timestamp +
/// 2 points) starting at buf[34] USB / buf[36] BT; the last record is
/// the most recent state, matching how the kernel replays them.
pub fn parse_touch(profile: Profile, report: &[u8]) -> Option<TouchState> {
    if report.is_empty() {
        return None;
    }
    match profile {
        Profile::DualSense | Profile::DualSenseEdge => parse_sony_touch(report),
        Profile::DualShock4 => parse_ds4_touch(report),
        _ => None,
    }
}

fn parse_sony_touch(report: &[u8]) -> Option<TouchState> {
    let base = match report[0] {
        0x01 if report.len() >= 64 => 33usize,
        0x31 if report.len() >= 78 => 34,
        _ => return None,
    };
    Some(TouchState {
        points: [
            decode_touch_point(&report[base..base + 4]),
            decode_touch_point(&report[base + 4..base + 8]),
        ],
    })
}

fn parse_ds4_touch(report: &[u8]) -> Option<TouchState> {
    let (num_idx, rec_idx, max_recs) = match report[0] {
        0x01 if report.len() >= 64 => (33usize, 34usize, 3usize),
        0x11 if report.len() >= 78 => (35usize, 36usize, 4usize),
        _ => return None,
    };
    let n = (report[num_idx] as usize).min(max_recs);
    // Each record is 9 bytes; clamp to what fits in the report.
    let fits = (report.len() - rec_idx) / 9;
    let n = n.min(fits);
    if n == 0 {
        return Some(TouchState::default());
    }
    // Last record holds the most recent contact state.
    let last = rec_idx + (n - 1) * 9 + 1; // skip the timestamp byte
    Some(TouchState {
        points: [
            decode_touch_point(&report[last..last + 4]),
            decode_touch_point(&report[last + 4..last + 8]),
        ],
    })
}

// -------------------------------------------------------- calibration

/// Feature report id + size for the motion-sensor calibration block.
/// DualSense uses 0x05/41 B on both buses; DS4 uses 0x02/37 B on USB and
/// 0x05/41 B on Bluetooth (different field order, see parser).
pub fn cal_query(profile: Profile, bluetooth: bool) -> Option<(u8, usize)> {
    match profile {
        Profile::DualSense | Profile::DualSenseEdge => Some((0x05, 41)),
        Profile::DualShock4 => {
            if bluetooth {
                Some((0x05, 41))
            } else {
                Some((0x02, 37))
            }
        }
        _ => None,
    }
}

/// Parse a calibration feature report into raw register values.
///
/// Both layouts start: gyro pitch/yaw/roll bias at buf[1,3,5], then the
/// per-axis plus/minus pairs, gyro speed endpoints at buf[19,21], and
/// accel x/y/z plus/minus at buf[23..34]. The difference is the order of
/// the gyro plus/minus pairs: USB interleaves them per axis
/// (pitch+, pitch-, yaw+, yaw-, ...), Bluetooth lists all pluses first.
pub fn parse_calibration(
    profile: Profile,
    bluetooth: bool,
    report: &[u8],
) -> Option<CalData> {
    let expected = cal_query(profile, bluetooth)?;
    if report.len() < 35 || report[0] != expected.0 {
        return None;
    }
    let g16 = |i: usize| i16::from_le_bytes([report[i], report[i + 1]]);
    let mut cal = CalData {
        gyro_bias: [g16(1), g16(3), g16(5)],
        gyro_speed_plus: g16(19),
        gyro_speed_minus: g16(21),
        ..Default::default()
    };
    if profile == Profile::DualShock4 && bluetooth {
        // BT order: pitch+, yaw+, roll+, pitch-, yaw-, roll-.
        cal.gyro_plus = [g16(7), g16(9), g16(11)];
        cal.gyro_minus = [g16(13), g16(15), g16(17)];
    } else {
        // USB order (also DualSense): pitch+, pitch-, yaw+, yaw-, ...
        cal.gyro_plus = [g16(7), g16(11), g16(15)];
        cal.gyro_minus = [g16(9), g16(13), g16(17)];
    }
    cal.acc_plus = [g16(23), g16(27), g16(31)];
    cal.acc_minus = [g16(25), g16(29), g16(33)];
    Some(cal)
}

// ---------------------------------------------------------------- rumble

/// CRC-32 (zlib polynomial, init/xorout 0xFFFFFFFF) used to sign
/// Bluetooth output reports for PlayStation pads.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Build an output report that drives the pad's rumble motors.
///
/// `left_pct`/`right_pct` are 0-100 intensity per motor. `seq` is the
/// per-device output sequence nibble (Sony BT pads require it to
/// increment; Nintendo uses it as the packet counter). Returns `None`
/// for profiles we cannot control (Xbox over Bluetooth uses the GIP
/// vendor protocol, not plain output reports).
pub fn rumble_report(
    profile: Profile,
    bluetooth: bool,
    left_pct: u8,
    right_pct: u8,
    seq: u8,
) -> Option<Vec<u8>> {
    match profile {
        Profile::DualSense | Profile::DualSenseEdge => {
            sony_rumble(profile, bluetooth, left_pct, right_pct, seq)
        }
        Profile::DualShock4 => sony_rumble(profile, bluetooth, left_pct, right_pct, seq),
        Profile::SwitchPro | Profile::JoyCon => {
            Some(nintendo_rumble_report(left_pct, right_pct, seq))
        }
        _ => None,
    }
}

/// PlayStation rumble output report. Magnitudes are 0-255 bytes; the
/// kernel maps FF strong_magnitude to motor_left and weak to
/// motor_right, so "left" here means the strong/primary motor.
fn sony_rumble(
    profile: Profile,
    bluetooth: bool,
    left_pct: u8,
    right_pct: u8,
    seq: u8,
) -> Option<Vec<u8>> {
    let to_byte = |pct: u8| ((pct.min(100) as u16 * 255) / 100) as u8;
    let (motor_left, motor_right) = (to_byte(left_pct), to_byte(right_pct));
    let is_ds = profile == Profile::DualShock4;

    if !bluetooth {
        if is_ds {
            // DS4 USB: report 0x05, 32 bytes. valid_flag0 = MOTOR only
            // (0x01) so the lightbar state is left untouched.
            let mut r = vec![0u8; 32];
            r[0] = 0x05;
            r[1] = 0x01;
            r[4] = motor_right;
            r[5] = motor_left;
            return Some(r);
        }
        // DualSense USB: report 0x02, 63 bytes. valid_flag0 =
        // HAPTICS_SELECT | COMPATIBLE_VIBRATION (0x03).
        let mut r = vec![0u8; 63];
        r[0] = 0x02;
        r[1] = 0x03;
        r[3] = motor_right;
        r[4] = motor_left;
        return Some(r);
    }

    // Bluetooth reports are 78 bytes and must end with a CRC32 computed
    // over seed byte 0xA2 followed by all but the last 4 bytes.
    let mut r = vec![0u8; 78];
    if is_ds {
        // DS4 BT: report 0x11, hw_control = HID|CRC32|4ms poll (0xC4),
        // common starts at buf[3]: flag0 @3, motor_right @6, motor_left @7.
        r[0] = 0x11;
        r[1] = 0xC4;
        r[3] = 0x01;
        r[6] = motor_right;
        r[7] = motor_left;
    } else {
        // DualSense BT: report 0x31, seq_tag = seq<<4, tag = 0x10,
        // common starts at buf[3]: flag0 @3, motor_right @5, motor_left @6.
        r[0] = 0x31;
        r[1] = (seq & 0x0F) << 4;
        r[2] = 0x10;
        r[3] = 0x03;
        r[5] = motor_right;
        r[6] = motor_left;
    }
    let mut signed = Vec::with_capacity(79);
    signed.push(0xA2);
    signed.extend_from_slice(&r[..74]);
    let crc = crc32(&signed);
    r[74..78].copy_from_slice(&crc.to_le_bytes());
    Some(r)
}

// Nintendo rumble amplitude table, from dekuNukem's reverse-engineering
// doc (mirrors joycon_rumble_amplitudes in hid-nintendo.c). Entries are
// (amp_data.high, amp_data.low, amplitude); amplitude max is 1003.
const JC_AMP_TABLE: [(u8, u16, u16); 101] = [
    (0x00, 0x0040, 0), (0x02, 0x8040, 10), (0x04, 0x0041, 12),
    (0x06, 0x8041, 14), (0x08, 0x0042, 17), (0x0a, 0x8042, 20),
    (0x0c, 0x0043, 24), (0x0e, 0x8043, 28), (0x10, 0x0044, 33),
    (0x12, 0x8044, 40), (0x14, 0x0045, 47), (0x16, 0x8045, 56),
    (0x18, 0x0046, 67), (0x1a, 0x8046, 80), (0x1c, 0x0047, 95),
    (0x1e, 0x8047, 112), (0x20, 0x0048, 117), (0x22, 0x8048, 123),
    (0x24, 0x0049, 128), (0x26, 0x8049, 134), (0x28, 0x004a, 140),
    (0x2a, 0x804a, 146), (0x2c, 0x004b, 152), (0x2e, 0x804b, 159),
    (0x30, 0x004c, 166), (0x32, 0x804c, 173), (0x34, 0x004d, 181),
    (0x36, 0x804d, 189), (0x38, 0x004e, 198), (0x3a, 0x804e, 206),
    (0x3c, 0x004f, 215), (0x3e, 0x804f, 225), (0x40, 0x0050, 230),
    (0x42, 0x8050, 235), (0x44, 0x0051, 240), (0x46, 0x8051, 245),
    (0x48, 0x0052, 251), (0x4a, 0x8052, 256), (0x4c, 0x0053, 262),
    (0x4e, 0x8053, 268), (0x50, 0x0054, 273), (0x52, 0x8054, 279),
    (0x54, 0x0055, 286), (0x56, 0x8055, 292), (0x58, 0x0056, 298),
    (0x5a, 0x8056, 305), (0x5c, 0x0057, 311), (0x5e, 0x8057, 318),
    (0x60, 0x0058, 325), (0x62, 0x8058, 332), (0x64, 0x0059, 340),
    (0x66, 0x8059, 347), (0x68, 0x005a, 355), (0x6a, 0x805a, 362),
    (0x6c, 0x005b, 370), (0x6e, 0x805b, 378), (0x70, 0x005c, 387),
    (0x72, 0x805c, 395), (0x74, 0x005d, 404), (0x76, 0x805d, 413),
    (0x78, 0x005e, 422), (0x7a, 0x805e, 431), (0x7c, 0x005f, 440),
    (0x7e, 0x805f, 450), (0x80, 0x0060, 460), (0x82, 0x8060, 470),
    (0x84, 0x0061, 480), (0x86, 0x8061, 491), (0x88, 0x0062, 501),
    (0x8a, 0x8062, 512), (0x8c, 0x0063, 524), (0x8e, 0x8063, 535),
    (0x90, 0x0064, 547), (0x92, 0x8064, 559), (0x94, 0x0065, 571),
    (0x96, 0x8065, 584), (0x98, 0x0066, 596), (0x9a, 0x8066, 609),
    (0x9c, 0x0067, 623), (0x9e, 0x8067, 636), (0xa0, 0x0068, 650),
    (0xa2, 0x8068, 665), (0xa4, 0x0069, 679), (0xa6, 0x8069, 694),
    (0xa8, 0x006a, 709), (0xaa, 0x806a, 725), (0xac, 0x006b, 741),
    (0xae, 0x806b, 757), (0xb0, 0x006c, 773), (0xb2, 0x806c, 790),
    (0xb4, 0x006d, 808), (0xb6, 0x806d, 825), (0xb8, 0x006e, 843),
    (0xba, 0x806e, 862), (0xbc, 0x006f, 881), (0xbe, 0x806f, 900),
    (0xc0, 0x0070, 920), (0xc2, 0x8070, 940), (0xc4, 0x0071, 960),
    (0xc6, 0x8071, 981), (0xc8, 0x0072, 1003),
];

/// Encode one Nintendo motor's 4 rumble bytes at the default
/// frequencies (160 Hz low / 320 Hz high, same as the kernel defaults).
fn nintendo_encode_motor(out: &mut [u8], pct: u8) {
    let target = (pct.min(100) as u32 * 1003 / 100) as u16;
    // Smallest table amplitude >= target, matching the kernel lookup.
    let &(amp_hi, amp_lo, _) = JC_AMP_TABLE
        .iter()
        .find(|e| e.2 >= target)
        .unwrap_or(&JC_AMP_TABLE[JC_AMP_TABLE.len() - 1]);
    // freq_data for 160 Hz = {high:0x8000, low:0x40}, 320 Hz = {0x0001,0x60}.
    out[0] = 0x00; // (freq_high.high >> 8) & 0xFF = (0x0001 >> 8)
    out[1] = 0x01 + amp_hi; // (freq_high.high & 0xFF) + amp.high
    out[2] = 0x40 + (((amp_lo >> 8) & 0xFF) as u8); // freq_low.low + amp.low hi
    out[3] = (amp_lo & 0xFF) as u8;
}

/// Nintendo rumble-only output report (id 0x10, 10 bytes):
/// packet_num cycling 0-15, then two 4-byte motor blocks. The first
/// block drives the left grip motor, the second the right.
fn nintendo_rumble_report(left_pct: u8, right_pct: u8, seq: u8) -> Vec<u8> {
    let mut r = vec![0u8; 10];
    r[0] = 0x10;
    r[1] = seq & 0x0F;
    nintendo_encode_motor(&mut r[2..6], left_pct);
    nintendo_encode_motor(&mut r[6..10], right_pct);
    r
}

// Nintendo subcommand ids (hid-nintendo.c).
pub const JC_SUBCMD_REQ_DEV_INFO: u8 = 0x02;
pub const JC_SUBCMD_SET_REPORT_MODE: u8 = 0x03;
pub const JC_SUBCMD_ENABLE_IMU: u8 = 0x40;
pub const JC_SUBCMD_ENABLE_RUMBLE: u8 = 0x48;

/// Build a Nintendo subcommand output report (id 0x01): packet number,
/// neutral rumble, subcommand id, then subcommand data. Same packet
/// format the kernel uses for every subcommand exchange.
pub fn nintendo_subcmd_report(packet_num: u8, subcmd_id: u8, data: &[u8]) -> Vec<u8> {
    let mut r = Vec::with_capacity(11 + data.len());
    r.push(0x01);
    r.push(packet_num & 0x0F);
    // Neutral rumble for both motors so the pad does not buzz.
    r.extend_from_slice(&[0x00, 0x01, 0x40, 0x40, 0x00, 0x01, 0x40, 0x40]);
    r.push(subcmd_id);
    r.extend_from_slice(data);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ds_report(id: u8, len: usize, status_idx: usize, status: u8) -> Vec<u8> {
        let mut r = vec![0u8; len];
        r[0] = id;
        r[status_idx] = status;
        r
    }

    #[test]
    fn dualsense_battery_usb() {
        // level 7, charging -> 75%
        let r = ds_report(0x01, 64, 53, 0x17);
        let s = parse_battery(Profile::DualSense, &r).unwrap();
        assert_eq!(s.percent, Some(75));
        assert_eq!(s.state, BattState::Charging);
    }

    #[test]
    fn dualsense_battery_bt_full() {
        let r = ds_report(0x31, 78, 54, 0x2A);
        let s = parse_battery(Profile::DualSense, &r).unwrap();
        assert_eq!(s.percent, Some(100));
        assert_eq!(s.state, BattState::Full);
    }

    #[test]
    fn dualsense_battery_discharge() {
        let r = ds_report(0x01, 64, 53, 0x03);
        let s = parse_battery(Profile::DualSense, &r).unwrap();
        assert_eq!(s.percent, Some(35));
        assert_eq!(s.state, BattState::Discharging);
    }

    #[test]
    fn ds4_battery_on_cable() {
        // cable bit set, level 4 -> 45% charging
        let r = ds_report(0x01, 64, 30, 0x14);
        let s = parse_battery(Profile::DualShock4, &r).unwrap();
        assert_eq!(s.percent, Some(45));
        assert_eq!(s.state, BattState::Charging);
    }

    #[test]
    fn ds4_battery_bt() {
        // BT report, no cable, level 6 -> 65%
        let r = ds_report(0x11, 78, 32, 0x06);
        let s = parse_battery(Profile::DualShock4, &r).unwrap();
        assert_eq!(s.percent, Some(65));
        assert_eq!(s.state, BattState::Discharging);
    }

    #[test]
    fn ds4_battery_cable_full() {
        let r = ds_report(0x01, 64, 30, 0x1B); // cable + level 11 = full
        let s = parse_battery(Profile::DualShock4, &r).unwrap();
        assert_eq!(s.state, BattState::Full);
    }

    #[test]
    fn xbox_battery_report() {
        // level 2 (70%), bits2-3 = 01 -> on battery
        let r = vec![0x04, 0x06];
        let s = parse_battery(Profile::XboxBt, &r).unwrap();
        assert_eq!(s.percent, Some(70));
        assert_eq!(s.state, BattState::Discharging);

        // wired: bits2-3 = 00
        let r = vec![0x04, 0x03];
        let s = parse_battery(Profile::XboxBt, &r).unwrap();
        assert_eq!(s.state, BattState::Charging);
    }

    #[test]
    fn nintendo_battery_full_mode() {
        // report 0x30, byte2 = 0x80 -> level 8, not charging -> 100%
        let r = vec![0x30, 0x00, 0x80];
        let s = parse_battery(Profile::SwitchPro, &r).unwrap();
        assert_eq!(s.percent, Some(100));
        assert_eq!(s.state, BattState::Discharging);

        // charging (bit4 set), level 6 -> 75% charging
        let r = vec![0x21, 0x00, 0x70];
        let s = parse_battery(Profile::SwitchPro, &r).unwrap();
        assert_eq!(s.percent, Some(75));
        assert_eq!(s.state, BattState::Charging);
    }

    #[test]
    fn nintendo_simple_mode_ignored() {
        let r = vec![0x3F, 0x00, 0x80];
        assert!(parse_battery(Profile::SwitchPro, &r).is_none());
    }

    #[test]
    fn nintendo_invalid_level() {
        // bits 5-7 = 5 is outside the valid 0-4 range per hid-nintendo.c.
        let r = vec![0x30, 0x00, 0xA0];
        let s = parse_battery(Profile::SwitchPro, &r).unwrap();
        assert_eq!(s.percent, None);
        assert_eq!(s.state, BattState::Unknown);
    }

    #[test]
    fn nintendo_host_powered_not_charging() {
        // bit0 host powered, level 2, not charging -> wired at 50%
        let r = vec![0x30, 0x00, 0x41];
        let s = parse_battery(Profile::SwitchPro, &r).unwrap();
        assert_eq!(s.percent, Some(50));
        assert_eq!(s.state, BattState::Wired);
    }

    #[test]
    fn nintendo_charging_full() {
        // bit4 charging + level 4 (full) -> charged
        let r = vec![0x30, 0x00, 0x90];
        let s = parse_battery(Profile::SwitchPro, &r).unwrap();
        assert_eq!(s.percent, Some(100));
        assert_eq!(s.state, BattState::Charged);
    }

    #[test]
    fn dualsense_wired_state() {
        // high nibble 0xa = on USB power, not charging
        let r = ds_report(0x01, 64, 53, 0xA6);
        let s = parse_battery(Profile::DualSense, &r).unwrap();
        assert_eq!(s.percent, Some(65));
        assert_eq!(s.state, BattState::Wired);
    }

    #[test]
    fn dualsense_firmware_parse() {
        let mut r = vec![0u8; 64];
        r[0] = 0x20;
        r[24..28].copy_from_slice(&0x12345678u32.to_le_bytes());
        r[28..32].copy_from_slice(&0xAABBCCDDu32.to_le_bytes());
        r[44..46].copy_from_slice(&0x0630u16.to_le_bytes());
        let f = parse_firmware(Profile::DualSense, &r).unwrap();
        assert_eq!(f.hardware, Some(0x12345678));
        assert_eq!(f.firmware, Some(0xAABBCCDD));
        assert_eq!(f.update, Some(0x0630));
    }

    #[test]
    fn ds4_firmware_parse() {
        let mut r = vec![0u8; 49];
        r[0] = 0xA3;
        r[35..37].copy_from_slice(&0x0110u16.to_le_bytes());
        r[41..43].copy_from_slice(&0x0205u16.to_le_bytes());
        let f = parse_firmware(Profile::DualShock4, &r).unwrap();
        assert_eq!(f.hardware, Some(0x0110));
        assert_eq!(f.firmware, Some(0x0205));
    }

    #[test]
    fn mac_parse() {
        let mut r = vec![0u8; 20];
        r[0] = 0x09;
        r[1..7].copy_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]);
        assert_eq!(
            parse_mac(Profile::DualSense, &r),
            Some([0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF])
        );
    }

    // ------------------------------------------------------------- IMU

    #[test]
    fn sony_imu_usb_layout() {
        // 64-byte USB report; gyro at buf[16..22], accel at buf[22..28].
        let mut r = vec![0u8; 64];
        r[0] = 0x01;
        // gyro x = 1024 raw -> 1.0 deg/s; accel z = 8192 raw -> 1.0 g
        r[16..18].copy_from_slice(&1024i16.to_le_bytes());
        r[22..24].copy_from_slice(&0i16.to_le_bytes());
        r[26..28].copy_from_slice(&8192i16.to_le_bytes());
        let (samples, n) = parse_imu(Profile::DualSense, &r).unwrap();
        assert_eq!(n, 1);
        assert!((samples[0].gyro[0] - 1.0).abs() < 1e-6);
        assert!((samples[0].accel[2] - 1.0).abs() < 1e-6);
        assert_eq!(samples[0].accel[0], 0.0);
    }

    #[test]
    fn sony_imu_bt_layout() {
        // 78-byte BT report; gyro at buf[17..23], accel at buf[23..29].
        let mut r = vec![0u8; 78];
        r[0] = 0x31;
        r[17..19].copy_from_slice(&(-2048i16).to_le_bytes());
        r[23..25].copy_from_slice(&4096i16.to_le_bytes());
        let (samples, n) = parse_imu(Profile::DualSenseEdge, &r).unwrap();
        assert_eq!(n, 1);
        assert!((samples[0].gyro[0] + 2.0).abs() < 1e-6);
        assert!((samples[0].accel[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn ds4_imu_layouts() {
        let mut usb = vec![0u8; 64];
        usb[0] = 0x01;
        usb[13..15].copy_from_slice(&512i16.to_le_bytes()); // gyro x @13
        usb[19..21].copy_from_slice(&(-8192i16).to_le_bytes()); // accel x @19
        let (s, n) = parse_imu(Profile::DualShock4, &usb).unwrap();
        assert_eq!(n, 1);
        assert!((s[0].gyro[0] - 0.5).abs() < 1e-6);
        assert!((s[0].accel[0] + 1.0).abs() < 1e-6);

        let mut bt = vec![0u8; 78];
        bt[0] = 0x11;
        bt[15..17].copy_from_slice(&1024i16.to_le_bytes()); // gyro x @15
        bt[21..23].copy_from_slice(&8192i16.to_le_bytes()); // accel x @21
        let (s, _) = parse_imu(Profile::DualShock4, &bt).unwrap();
        assert!((s[0].gyro[0] - 1.0).abs() < 1e-6);
        assert!((s[0].accel[0] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn nintendo_imu_three_samples() {
        // 49-byte report 0x30; sample stride 12 at offset 13.
        let mut r = vec![0u8; 49];
        r[0] = 0x30;
        // sample 0: accel x = 4096 -> 1g; sample 2: gyro y = 1425 -> ~100 dps
        r[13..15].copy_from_slice(&4096i16.to_le_bytes());
        let b2 = 13 + 2 * 12;
        r[b2 + 8..b2 + 10].copy_from_slice(&1425i16.to_le_bytes());
        let (samples, n) = parse_imu(Profile::SwitchPro, &r).unwrap();
        assert_eq!(n, 3);
        assert!((samples[0].accel[0] - 1.0).abs() < 1e-6);
        assert!((samples[2].gyro[1] - 100.0).abs() < 0.1);
    }

    #[test]
    fn imu_rejects_wrong_reports() {
        assert!(parse_imu(Profile::DualSense, &[0x02, 0, 0]).is_none());
        assert!(parse_imu(Profile::DualShock4, &[0x05, 0, 0]).is_none());
        assert!(parse_imu(Profile::SwitchPro, &[0x3F, 0, 0]).is_none());
        assert!(parse_imu(Profile::XboxBt, &[0x01; 32]).is_none());
    }

    // ------------------------------------------------------------ touch

    #[test]
    fn sony_touch_decode() {
        let mut r = vec![0u8; 64];
        r[0] = 0x01;
        // point 0 @33: contact active id=1, x=0xABC, y=0x123
        // x = x_lo | (x_hi<<8): x_lo=0xBC, x_hi=0xA -> b2 low nibble=0xA
        // y = y_lo | (y_hi<<4): y_lo=0x3, y_hi=0x12 -> b2 high nibble=0x3, b3=0x12
        r[33] = 0x01;
        r[34] = 0xBC;
        r[35] = 0x3A;
        r[36] = 0x12;
        // point 1 @37: released (bit7 set)
        r[37] = 0x81;
        let t = parse_touch(Profile::DualSense, &r).unwrap();
        assert!(t.points[0].active);
        assert_eq!(t.points[0].id, 1);
        let x = 0xABC as f32 / 4095.0;
        let y = 0x123 as f32 / 4095.0;
        assert!((t.points[0].x - x).abs() < 1e-6);
        assert!((t.points[0].y - y).abs() < 1e-6);
        assert!(!t.points[1].active);
    }

    #[test]
    fn ds4_touch_last_record_wins() {
        let mut r = vec![0u8; 64];
        r[0] = 0x01;
        r[33] = 2; // two touch records
        // record 0 @34: timestamp + points (inactive)
        // record 1 @43: timestamp + active point
        let rec1 = 43;
        r[rec1] = 0x00; // timestamp
        r[rec1 + 1] = 0x02; // contact id 2, active
        r[rec1 + 2] = 0xFF; // x_lo
        r[rec1 + 3] = 0xFF; // x_hi=0xF (low nibble), y_lo=0xF (high nibble)
        r[rec1 + 4] = 0xFF; // y_hi -> x=y=0xFFF
        let t = parse_touch(Profile::DualShock4, &r).unwrap();
        assert!(t.points[0].active);
        assert!((t.points[0].x - 1.0).abs() < 0.01);
    }

    // -------------------------------------------------------- calibration

    #[test]
    fn dualsense_cal_parse() {
        let mut r = vec![0u8; 41];
        r[0] = 0x05;
        // pitch bias @1, yaw bias @3, roll bias @5
        r[1..3].copy_from_slice(&100i16.to_le_bytes());
        r[3..5].copy_from_slice(&(-50i16).to_le_bytes());
        r[5..7].copy_from_slice(&25i16.to_le_bytes());
        // pitch+ @7, pitch- @9, yaw+ @11, yaw- @13, roll+ @15, roll- @17
        for (i, v) in [200i16, 0, 300, 100, 400, 200].iter().enumerate() {
            let off = 7 + i * 2;
            r[off..off + 2].copy_from_slice(&v.to_le_bytes());
        }
        r[19..21].copy_from_slice(&1000i16.to_le_bytes());
        r[21..23].copy_from_slice(&(-1000i16).to_le_bytes());
        // acc plus @23,27,31 minus @25,29,33
        for (i, v) in [16000i16, 0, 16000].iter().enumerate() {
            r[23 + i * 4..25 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        for (i, v) in [-16000i16, 0, -16000].iter().enumerate() {
            r[25 + i * 4..27 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        let c = parse_calibration(Profile::DualSense, false, &r).unwrap();
        assert_eq!(c.gyro_bias, [100, -50, 25]);
        assert_eq!(c.gyro_plus, [200, 300, 400]);
        assert_eq!(c.gyro_minus, [0, 100, 200]);
        assert_eq!(c.gyro_speed_plus, 1000);
        assert_eq!(c.acc_plus[0], 16000);
        assert_eq!(c.acc_minus[2], -16000);
    }

    #[test]
    fn ds4_bt_cal_order() {
        // BT layout lists all pluses then all minuses.
        let mut r = vec![0u8; 41];
        r[0] = 0x05;
        for (i, v) in [10i16, 20, 30, 40, 50, 60].iter().enumerate() {
            let off = 7 + i * 2;
            r[off..off + 2].copy_from_slice(&v.to_le_bytes());
        }
        let c = parse_calibration(Profile::DualShock4, true, &r).unwrap();
        assert_eq!(c.gyro_plus, [10, 20, 30]);
        assert_eq!(c.gyro_minus, [40, 50, 60]);
        // USB report id must not parse as BT.
        assert!(parse_calibration(Profile::DualShock4, true, &{
            let mut x = r.clone();
            x[0] = 0x02;
            x.truncate(37);
            x
        }).is_none());
    }

    // ------------------------------------------------------------ rumble

    #[test]
    fn sony_rumble_usb_sizes() {
        let ds = rumble_report(Profile::DualShock4, false, 100, 50, 0).unwrap();
        assert_eq!(ds.len(), 32);
        assert_eq!(ds[0], 0x05);
        assert_eq!(ds[1], 0x01); // motor flag only, lightbar untouched
        assert_eq!(ds[5], 255); // left motor full
        assert_eq!(ds[4], 127); // right motor ~50%

        let dss = rumble_report(Profile::DualSense, false, 100, 0, 0).unwrap();
        assert_eq!(dss.len(), 63);
        assert_eq!(dss[0], 0x02);
        assert_eq!(dss[1], 0x03);
        assert_eq!(dss[4], 255);
        assert_eq!(dss[3], 0);
    }

    #[test]
    fn sony_rumble_bt_crc_present() {
        let r = rumble_report(Profile::DualSense, true, 80, 20, 3).unwrap();
        assert_eq!(r.len(), 78);
        assert_eq!(r[0], 0x31);
        assert_eq!(r[1], 0x30); // seq 3 << 4
        assert_eq!(r[2], 0x10); // magic tag
        // CRC is nonzero for nonzero payload.
        assert_ne!(&r[74..78], &[0, 0, 0, 0]);

        let ds4 = rumble_report(Profile::DualShock4, true, 100, 100, 0).unwrap();
        assert_eq!(ds4[0], 0x11);
        assert_eq!(ds4[1], 0xC4);
        assert_eq!(ds4[6], 255);
        assert_eq!(ds4[7], 255);
    }

    #[test]
    fn crc32_known_vector() {
        // Standard CRC-32 check value.
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn nintendo_rumble_encoding() {
        // Full intensity both motors.
        let r = rumble_report(Profile::SwitchPro, true, 100, 100, 5).unwrap();
        assert_eq!(r.len(), 10);
        assert_eq!(r[0], 0x10);
        assert_eq!(r[1], 5);
        // Max amp entry {0xc8, 0x0072} -> [0x00, 0xc9, 0x40, 0x72].
        assert_eq!(&r[2..6], &[0x00, 0xc9, 0x40, 0x72]);
        assert_eq!(&r[6..10], &[0x00, 0xc9, 0x40, 0x72]);

        // Zero intensity -> neutral encoding [0x00,0x01,0x40,0x40].
        let z = rumble_report(Profile::JoyCon, false, 0, 0, 0).unwrap();
        assert_eq!(&z[2..6], &[0x00, 0x01, 0x40, 0x40]);
        assert_eq!(&z[6..10], &[0x00, 0x01, 0x40, 0x40]);

        // ~50% -> amp target 501 -> table entry amp=501 {0x88,0x0062}:
        // d0 = 0x00, d1 = 0x01+0x88 = 0x89, d2 = 0x40+0x00 = 0x40, d3 = 0x62
        let m = rumble_report(Profile::SwitchPro, false, 50, 0, 0).unwrap();
        assert_eq!(&m[2..6], &[0x00, 0x89, 0x40, 0x62]);
        assert_eq!(&m[6..10], &[0x00, 0x01, 0x40, 0x40]);
    }

    #[test]
    fn nintendo_subcmd_packet() {
        let p = nintendo_subcmd_report(7, JC_SUBCMD_ENABLE_IMU, &[0x01]);
        assert_eq!(p[0], 0x01);
        assert_eq!(p[1], 7);
        assert_eq!(&p[2..10], &[0x00, 0x01, 0x40, 0x40, 0x00, 0x01, 0x40, 0x40]);
        assert_eq!(p[10], JC_SUBCMD_ENABLE_IMU);
        assert_eq!(p[11], 0x01);
        assert_eq!(p.len(), 12);
    }

    #[test]
    fn rumble_unsupported_profiles() {
        assert!(rumble_report(Profile::XboxBt, true, 100, 100, 0).is_none());
        assert!(rumble_report(Profile::Unknown, false, 100, 100, 0).is_none());
    }
}
