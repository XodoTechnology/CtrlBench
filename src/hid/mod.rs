//! HID manager thread: matches connected pads to their raw HID interfaces,
//! reads battery/firmware/IMU/touch data that the OS input layer does not
//! expose, and sends output reports (rumble, Nintendo subcommands).
//!
//! Matching is by USB VID:PID (from gilrs) against hidapi's device list.
//! Opened devices are polled in a loop; every queued input report is
//! drained per cycle so nothing is dropped at high report rates.

pub mod profile;
pub mod reports;

use crate::model::*;
use hidapi::{BusType, HidApi, HidDevice};
use profile::Profile;
use reports as rp;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const MATCH_RETRY: Duration = Duration::from_secs(5);
/// How often report-rate stats are recomputed and published.
const RATE_PUBLISH: Duration = Duration::from_millis(500);
/// Spacing between Nintendo subcommands at init (kernel rate limits
/// these to ~20 ms USB / ~60 ms BT; we stay well clear).
const SUBCMD_GAP_USB: Duration = Duration::from_millis(60);
const SUBCMD_GAP_BT: Duration = Duration::from_millis(90);

enum Command {
    /// Force re-enumeration and re-matching.
    Rescan,
    /// Drive rumble motors. Intensities are 0-100 per motor; ms == 0
    /// (or the auto-stop deadline) sends a neutral report.
    Rumble {
        uuid: [u8; 16],
        left: u8,
        right: u8,
        ms: u32,
    },
}

/// Handle to the HID manager.
pub struct HidManager {
    pub shared: Arc<Mutex<Shared>>,
    cmd: Sender<Command>,
    handle: Option<JoinHandle<()>>,
}

impl HidManager {
    pub fn start(shared: Arc<Mutex<Shared>>) -> Self {
        let (cmd, rx) = channel();
        let shared2 = Arc::clone(&shared);
        let handle = std::thread::Builder::new()
            .name("ctrlbench-hid".into())
            .spawn(move || hid_loop(shared2, rx))
            .expect("failed to spawn hid thread");
        HidManager {
            shared,
            cmd,
            handle: Some(handle),
        }
    }

    /// Ask the manager to re-enumerate HID devices.
    pub fn rescan(&self) {
        let _ = self.cmd.send(Command::Rescan);
    }

    /// Fire the pad's rumble motors. `ms == 0` stops them immediately;
    /// otherwise they run for `ms` and then auto-stop.
    pub fn rumble(&self, uuid: &[u8; 16], left: u8, right: u8, ms: u32) {
        let _ = self.cmd.send(Command::Rumble {
            uuid: *uuid,
            left,
            right,
            ms,
        });
    }
}

impl Drop for HidManager {
    fn drop(&mut self) {
        if let Ok(mut s) = self.shared.lock() {
            s.running = false;
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Consecutive read errors before a handle is dropped and re-matched.
const MAX_READ_ERRORS: u32 = 50;
/// Cap on reports drained per device per poll cycle.
const MAX_DRAIN: usize = 256;
/// Arrival timestamps kept per device for rate/jitter stats.
const RATE_CAP: usize = 4096;

/// An active rumble pulse; the motors are silenced when `until` passes.
/// Intensities were already sent; only the deadline is needed here.
struct ActiveRumble {
    until: Instant,
}

/// An opened HID device bound to a pad.
struct HidHandle {
    /// Pad uuid this device belongs to.
    pad_uuid: [u8; 16],
    /// Device path, used to avoid double-claiming an interface.
    path: String,
    device: HidDevice,
    profile: Profile,
    bus: BusType,
    packet_num: u8,
    /// Consecutive read failures; the handle is dropped past the limit.
    err_streak: u32,
    /// Last battery reading published, to avoid a mutex write per report.
    last_batt: Option<BatteryReading>,
    /// IMU samples parsed since the last shared-state flush.
    imu_pending: Vec<ImuSample>,
    /// Latest decoded touch state; `touch_dirty` marks it unpublished.
    touch_state: Option<TouchState>,
    touch_dirty: bool,
    /// Touch frames parsed since the last flush.
    touch_pending: Vec<TouchFrame>,
    /// Arrival times (shared-clock micros) of recent input reports.
    rate_times: VecDeque<u64>,
    last_rate_pub: Instant,
    /// Ongoing rumble pulse, if any.
    rumble: Option<ActiveRumble>,
    /// Most recent raw input report (report id first) for the debug view.
    last_report: [u8; 256],
    last_report_len: usize,
    /// Set when a report arrived since the last shared-state flush.
    report_pending: bool,
}

fn hid_loop(shared: Arc<Mutex<Shared>>, rx: Receiver<Command>) {
    let api = match HidApi::new() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("ctrlbench: hidapi init failed: {e}");
            return;
        }
    };

    // Shared time origin so report-derived timestamps line up with
    // PadFrame.t_micros from the monitor thread.
    let epoch = shared.lock().map(|s| s.epoch).unwrap_or_else(|_| Instant::now());

    let mut handles: Vec<HidHandle> = Vec::new();
    let mut last_gen: u64 = u64::MAX;
    let mut last_match_try = Instant::now() - MATCH_RETRY;
    let mut force_rematch = false;
    // Read buffer reused across polls; reports never exceed 256 bytes.
    let mut buf = vec![0u8; 256];

    while shared.lock().map(|s| s.running).unwrap_or(false) {
        let mut pending_rumble: Vec<([u8; 16], u8, u8, u32)> = Vec::new();
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                Command::Rescan => force_rematch = true,
                Command::Rumble {
                    uuid,
                    left,
                    right,
                    ms,
                } => pending_rumble.push((uuid, left, right, ms)),
            }
        }
        for (uuid, left, right, ms) in pending_rumble {
            if let Some(h) = handles.iter_mut().find(|h| h.pad_uuid == uuid) {
                if ms == 0 {
                    h.rumble = None;
                    send_rumble(&shared, h, 0, 0);
                } else {
                    h.rumble = Some(ActiveRumble {
                        until: Instant::now() + Duration::from_millis(ms as u64),
                    });
                    send_rumble(&shared, h, left, right);
                }
            }
        }

        let (generation, pads) = {
            let s = shared.lock().unwrap();
            (
                s.pads_generation,
                s.pads
                    .iter()
                    .map(|p| {
                        (
                            p.info.uuid_bytes,
                            p.info.vid_pid(),
                            p.info.name.clone(),
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        };

        // Retry matching whenever a matchable pad has no handle (covers
        // partial matches and handles dropped after read errors),
        // throttled. Pads with unknown profiles can never match, so they
        // do not keep the rematch loop busy.
        let missing = pads.iter().any(|p| {
            let matchable = match p.1 {
                Some((v, pid)) => profile::profile_for(v, pid) != Profile::Unknown,
                None => true,
            };
            matchable && !handles.iter().any(|h| h.pad_uuid == p.0)
        });
        let need_match = force_rematch
            || generation != last_gen
            || (missing && last_match_try.elapsed() >= MATCH_RETRY);

        if need_match {
            force_rematch = false;
            last_match_try = Instant::now();
            last_gen = generation;
            handles = rematch(&api, &shared, &pads, handles);
        }

        // Poll open devices round-robin. A handle that keeps erroring is
        // dropped so the next rematch can retry the open.
        let mut i = 0;
        while i < handles.len() {
            // Auto-stop expired rumble pulses before reading.
            let expired = handles[i]
                .rumble
                .as_ref()
                .map(|r| Instant::now() >= r.until)
                .unwrap_or(false);
            if expired {
                handles[i].rumble = None;
                send_rumble(&shared, &mut handles[i], 0, 0);
            }

            match handles[i].device.read_timeout(&mut buf, 20) {
                Ok(0) => {
                    // Timeout: device is alive but silent, keep streak.
                }
                Ok(n) => {
                    handles[i].err_streak = 0;
                    // Stamp after the read returns; the 20 ms timeout
                    // would otherwise skew arrival times.
                    let t = epoch.elapsed().as_micros() as u64;
                    process_report(&shared, &mut handles[i], &buf[..n], t);
                    // Drain every queued report so high-rate IMU data is
                    // not dropped. hidraw buffers a limited number of
                    // reports; falling behind loses the oldest.
                    for _ in 0..MAX_DRAIN {
                        match handles[i].device.read_timeout(&mut buf, 1) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let t = epoch.elapsed().as_micros() as u64;
                                process_report(&shared, &mut handles[i], &buf[..n], t);
                            }
                        }
                    }
                    flush_handle(&shared, &mut handles[i]);
                }
                Err(_) => {
                    handles[i].err_streak += 1;
                    if handles[i].err_streak >= MAX_READ_ERRORS {
                        let h = handles.remove(i);
                        set_hid_error(&shared, &h.pad_uuid, "device read failed");
                        continue;
                    }
                }
            }
            i += 1;
        }

        std::thread::sleep(Duration::from_millis(4));
    }
}

/// Parse one input report: battery, IMU samples, touch state, and the
/// arrival timestamp for rate stats. High-rate data lands in handle-local
/// buffers and is flushed to shared state once per poll cycle; battery
/// publishes immediately since it changes rarely.
fn process_report(
    shared: &Arc<Mutex<Shared>>,
    h: &mut HidHandle,
    report: &[u8],
    t_micros: u64,
) {
    h.rate_times.push_back(t_micros);
    if h.rate_times.len() > RATE_CAP {
        h.rate_times.pop_front();
    }
    // Keep the raw bytes for the debug view; published once per cycle.
    let n = report.len().min(h.last_report.len());
    h.last_report[..n].copy_from_slice(&report[..n]);
    h.last_report_len = n;
    h.report_pending = true;

    if let Some(sample) = rp::parse_battery(h.profile, report) {
        let reading = rp::to_battery_reading(sample);
        if h.last_batt != Some(reading) {
            h.last_batt = Some(reading);
            publish_battery(shared, h.pad_uuid, reading);
        }
    }

    if let Some((samples, n)) = rp::parse_imu(h.profile, report) {
        for s in &samples[..n] {
            h.imu_pending.push(ImuSample {
                t_micros,
                accel: s.accel,
                gyro: s.gyro,
            });
        }
    }

    if let Some(ts) = rp::parse_touch(h.profile, report) {
        h.touch_state = Some(ts);
        h.touch_dirty = true;
        h.touch_pending.push(TouchFrame {
            t_micros,
            points: ts.points,
        });
    }
}

/// Write pending IMU/touch/rate/raw-report data into the pad's shared
/// state. Runs once per poll cycle per device.
fn flush_handle(shared: &Arc<Mutex<Shared>>, h: &mut HidHandle) {
    let publish_rate = h.last_rate_pub.elapsed() >= RATE_PUBLISH;
    if publish_rate {
        h.last_rate_pub = Instant::now();
    }
    let rate = if publish_rate {
        rate_stats(&h.rate_times)
    } else {
        None
    };
    // Raw report snapshot rides the same 500 ms cadence as rate stats;
    // the debug view does not need per-report freshness and this keeps
    // the per-cycle hot path to a memcpy + flag.
    let report_snapshot = if publish_rate && h.report_pending {
        Some(h.last_report[..h.last_report_len].to_vec())
    } else {
        None
    };
    h.report_pending = false;

    if h.imu_pending.is_empty()
        && h.touch_pending.is_empty()
        && !h.touch_dirty
        && rate.is_none()
        && report_snapshot.is_none()
    {
        return;
    }
    let touch = if h.touch_dirty { h.touch_state } else { None };
    h.touch_dirty = false;

    let Ok(mut s) = shared.lock() else {
        return;
    };
    let Some(idx) = s.pad_index_bytes(&h.pad_uuid) else {
        return;
    };
    let pad = &mut s.pads[idx];

    if let Some(bytes) = report_snapshot {
        if let Some(hid) = pad.hid.as_mut() {
            hid.last_input_report = Some(bytes);
        }
    }
    for sample in h.imu_pending.drain(..) {
        pad.imu.push_back(sample);
    }
    while pad.imu.len() > IMU_CAP {
        pad.imu.pop_front();
    }
    for frame in h.touch_pending.drain(..) {
        pad.touch_trail.push_back(frame);
    }
    while pad.touch_trail.len() > TOUCH_CAP {
        pad.touch_trail.pop_front();
    }
    if let Some(hid) = pad.hid.as_mut() {
        if let Some(ts) = touch {
            hid.touch = Some(ts);
        }
        if let Some((hz, jitter)) = rate {
            hid.report_hz = Some(hz);
            hid.report_jitter_us = Some(jitter);
        }
    }
}

/// Report arrival rate (Hz) and interval jitter (stddev, microseconds)
/// over the kept sample window.
fn rate_stats(times: &VecDeque<u64>) -> Option<(f32, f32)> {
    if times.len() < 8 {
        return None;
    }
    let first = *times.front()?;
    let last = *times.back()?;
    let span_us = last.saturating_sub(first);
    if span_us < 200_000 {
        return None;
    }
    let hz = (times.len() - 1) as f32 / (span_us as f32 / 1_000_000.0);
    // Jitter over the most recent intervals only; the full window can
    // be seconds long and old samples are irrelevant for "current" rate.
    let n = times.len().min(600);
    let skip = times.len() - n;
    let diffs: Vec<u64> = times
        .iter()
        .skip(skip)
        .collect::<Vec<_>>()
        .windows(2)
        .map(|w| w[1].saturating_sub(*w[0]))
        .collect();
    if diffs.len() < 4 {
        return Some((hz, 0.0));
    }
    let mean = diffs.iter().sum::<u64>() as f32 / diffs.len() as f32;
    let var = diffs
        .iter()
        .map(|d| {
            let x = *d as f32 - mean;
            x * x
        })
        .sum::<f32>()
        / diffs.len() as f32;
    Some((hz, var.sqrt()))
}

/// Send a rumble output report for the handle's profile/bus and record
/// the packet bytes plus the write outcome on shared state.
fn send_rumble(
    shared: &Arc<Mutex<Shared>>,
    h: &mut HidHandle,
    left: u8,
    right: u8,
) {
    let bt = matches!(h.bus, BusType::Bluetooth);
    if let Some(pkt) = rp::rumble_report(h.profile, bt, left, right, h.packet_num)
    {
        h.packet_num = (h.packet_num + 1) & 0x0F;
        let status = match h.device.write(&pkt) {
            Ok(_) => "ok".to_string(),
            Err(e) => format!("write failed: {e}"),
        };
        publish_output(shared, &h.pad_uuid, &pkt, &status);
    }
}

/// Record the last output-report bytes we sent plus the write result.
fn publish_output(
    shared: &Arc<Mutex<Shared>>,
    uuid: &[u8; 16],
    pkt: &[u8],
    status: &str,
) {
    let Ok(mut s) = shared.lock() else {
        return;
    };
    let Some(idx) = s.pad_index_bytes(uuid) else {
        return;
    };
    if let Some(hid) = s.pads[idx].hid.as_mut() {
        hid.last_output_report = Some(pkt.to_vec());
        hid.output_status = Some(status.to_string());
    }
}

/// Snapshot every enumerated HID interface into shared state so the UI
/// can show what the OS actually exposes when matching fails.
fn publish_hid_devices(shared: &Arc<Mutex<Shared>>, infos: &[hidapi::DeviceInfo]) {
    let bus_label = |b: BusType| match b {
        BusType::Bluetooth => "Bluetooth",
        BusType::Usb => "USB",
        _ => "unknown",
    };
    let devices: Vec<HidDeviceInfo> = infos
        .iter()
        .map(|i| HidDeviceInfo {
            path: i.path().to_string_lossy().to_string(),
            vendor_id: i.vendor_id(),
            product_id: i.product_id(),
            usage_page: i.usage_page(),
            usage: i.usage(),
            interface_number: i.interface_number(),
            product: i.product_string().map(|s| s.to_string()),
            serial: i.serial_number().map(|s| s.to_string()),
            bus: bus_label(i.bus_type()).to_string(),
        })
        .collect();
    if let Ok(mut s) = shared.lock() {
        s.hid_devices = devices;
    }
}

/// Re-enumerate HID devices, match them to pads and (re)open missing handles.
fn rematch(
    api: &HidApi,
    shared: &Arc<Mutex<Shared>>,
    pads: &[([u8; 16], Option<(u16, u16)>, String)],
    old: Vec<HidHandle>,
) -> Vec<HidHandle> {
    let live: HashSet<[u8; 16]> = pads.iter().map(|p| p.0).collect();
    let mut handles: Vec<HidHandle> = old
        .into_iter()
        .filter(|h| live.contains(&h.pad_uuid))
        .collect();

    let infos: Vec<hidapi::DeviceInfo> = api.device_list().cloned().collect();
    publish_hid_devices(shared, &infos);

    // Group pads by vid:pid so multiple identical pads pair in order.
    let mut by_model: HashMap<(u16, u16), Vec<[u8; 16]>> = HashMap::new();
    let mut nameless: Vec<([u8; 16], String)> = Vec::new();
    for (uuid, vpid, name) in pads {
        match vpid {
            Some(vp) => by_model.entry(*vp).or_default().push(*uuid),
            None => nameless.push((*uuid, name.clone())),
        }
    }

    // Candidate HID interfaces grouped by vid:pid. Prefer the gamepad
    // usage (page 1, usage 5); fall back to any interface of the device.
    let mut hid_by_model: HashMap<(u16, u16), Vec<hidapi::DeviceInfo>> = HashMap::new();
    for info in &infos {
        if info.usage_page() == 0x01 && info.usage() == 0x05 {
            hid_by_model
                .entry((info.vendor_id(), info.product_id()))
                .or_default()
                .push(info.clone());
        }
    }
    for info in &infos {
        let key = (info.vendor_id(), info.product_id());
        if !hid_by_model.contains_key(&key) {
            hid_by_model.entry(key).or_default().push(info.clone());
        }
    }
    for v in hid_by_model.values_mut() {
        v.sort_by_key(|i| i.interface_number());
    }

    for ((vid, pid), uuids) in &by_model {
        let profile = profile::profile_for(*vid, *pid);
        // Unknown profiles have no parsers; opening them would only burn
        // a read loop. The OS power info still covers the battery.
        if profile == Profile::Unknown {
            continue;
        }
        let Some(candidates) = hid_by_model.get(&(*vid, *pid)) else {
            continue;
        };
        for (i, uuid) in uuids.iter().enumerate() {
            if handles.iter().any(|h| &h.pad_uuid == uuid) {
                continue;
            }
            let Some(info) = candidates.get(i) else {
                break;
            };
            match open_and_init(api, info, *uuid, profile, shared) {
                Ok(h) => handles.push(h),
                Err(e) => set_hid_error(shared, uuid, &e),
            }
        }
    }

    // Pads without vid/pid: try matching by product string. Best effort.
    for (uuid, name) in &nameless {
        if handles.iter().any(|h| &h.pad_uuid == uuid) {
            continue;
        }
        let needle = name.to_lowercase();
        if needle.is_empty() {
            continue;
        }
        for info in &infos {
            if info.usage_page() != 0x01 || info.usage() != 0x05 {
                continue;
            }
            let pname = info
                .product_string()
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            if pname.contains(&needle) || (!pname.is_empty() && needle.contains(&pname)) {
                let profile =
                    profile::profile_for(info.vendor_id(), info.product_id());
                if profile == Profile::Unknown {
                    break;
                }
                match open_and_init(api, info, *uuid, profile, shared) {
                    Ok(h) => {
                        handles.push(h);
                        break;
                    }
                    Err(e) => {
                        set_hid_error(shared, uuid, &e);
                        break;
                    }
                }
            }
        }
    }

    // Last resort for nameless pads: only when exactly one pad is still
    // unmatched and exactly one known-profile gamepad interface is free.
    // That is the common single-pad case where WGI reports no vid:pid and
    // the product string does not resemble the HID interface's (e.g.
    // "Sony DualShock4 Gamepad" vs "Wireless Controller"). With multiple
    // candidates the pairing would be a guess, so we leave it unmatched
    // rather than risk binding the wrong physical device.
    let used_paths: HashSet<&str> = handles.iter().map(|h| h.path.as_str()).collect();
    let free_gamepads: Vec<&hidapi::DeviceInfo> = infos
        .iter()
        .filter(|i| {
            i.usage_page() == 0x01
                && i.usage() == 0x05
                && profile::profile_for(i.vendor_id(), i.product_id()) != Profile::Unknown
                && !used_paths.contains(i.path().to_string_lossy().as_ref())
        })
        .collect();
    let still_nameless: Vec<[u8; 16]> = nameless
        .iter()
        .map(|n| n.0)
        .filter(|u| !handles.iter().any(|h| &h.pad_uuid == u))
        .collect();
    if still_nameless.len() == 1 && free_gamepads.len() == 1 {
        let uuid = still_nameless[0];
        let info = free_gamepads[0];
        let profile = profile::profile_for(info.vendor_id(), info.product_id());
        match open_and_init(api, info, uuid, profile, shared) {
            Ok(h) => handles.push(h),
            Err(e) => set_hid_error(shared, &uuid, &e),
        }
    }

    handles
}

/// Open a HID device, run profile-specific init and publish its status.
fn open_and_init(
    api: &HidApi,
    info: &hidapi::DeviceInfo,
    pad_uuid: [u8; 16],
    profile: Profile,
    shared: &Arc<Mutex<Shared>>,
) -> Result<HidHandle, String> {
    let device = info
        .open_device(api)
        .map_err(|e| format!("open {} failed: {e}", info.path().to_string_lossy()))?;

    let bus = info.bus_type();
    let path = info.path().to_string_lossy().to_string();
    let bus_label = match bus {
        BusType::Bluetooth => "Bluetooth",
        BusType::Usb => "USB",
        _ => "unknown",
    }
    .to_string();
    publish_hid_meta(shared, pad_uuid, profile.label(), &bus_label, &path, None);
    // Whether this profile has a rumble output path we can drive.
    let rumble_ok = rp::rumble_report(profile, matches!(bus, BusType::Bluetooth), 0, 0, 0)
        .is_some();
    if let Ok(mut s) = shared.lock() {
        if let Some(hid) = pad_hid_mut(&mut s, &pad_uuid) {
            hid.rumble = rumble_ok;
        }
    }

    let mut h = HidHandle {
        pad_uuid,
        path,
        device,
        profile,
        bus,
        packet_num: 0,
        err_streak: 0,
        last_batt: None,
        imu_pending: Vec::new(),
        touch_state: None,
        touch_dirty: false,
        touch_pending: Vec::new(),
        rate_times: VecDeque::with_capacity(256),
        last_rate_pub: Instant::now(),
        rumble: None,
        last_report: [0u8; 256],
        last_report_len: 0,
        report_pending: false,
    };
    init_device(&mut h, shared)?;
    Ok(h)
}

/// Send a Nintendo subcommand packet and advance the packet counter.
fn nintendo_subcmd(
    shared: &Arc<Mutex<Shared>>,
    h: &mut HidHandle,
    subcmd_id: u8,
    data: &[u8],
) {
    let pkt = rp::nintendo_subcmd_report(h.packet_num, subcmd_id, data);
    h.packet_num = (h.packet_num + 1) & 0x0F;
    let status = match h.device.write(&pkt) {
        Ok(_) => "ok".to_string(),
        Err(e) => format!("write failed: {e}"),
    };
    publish_output(shared, &h.pad_uuid, &pkt, &status);
}

/// One-time setup for a freshly opened device.
fn init_device(h: &mut HidHandle, shared: &Arc<Mutex<Shared>>) -> Result<(), String> {
    let bt = matches!(h.bus, BusType::Bluetooth);
    let gap = if bt { SUBCMD_GAP_BT } else { SUBCMD_GAP_USB };

    if matches!(h.profile, Profile::SwitchPro | Profile::JoyCon) {
        if !bt {
            // USB-connected Nintendo pads need the mode handshake before
            // they accept subcommands (the kernel driver does this at
            // probe time; harmless to repeat).
            let _ = h.device.write(&[0x80, 0x02]); // handshake
            std::thread::sleep(Duration::from_millis(60));
            let _ = h.device.write(&[0x80, 0x03]); // 3 Mbaud
            std::thread::sleep(Duration::from_millis(30));
            let _ = h.device.write(&[0x80, 0x02]); // handshake again
            let _ = h.device.write(&[0x80, 0x04]); // stay in USB mode
            std::thread::sleep(Duration::from_millis(60));
        }
        // Full init sequence mirrors joycon_init() in hid-nintendo.c:
        // device info, IMU enable, full report mode, rumble enable.
        nintendo_subcmd(shared, h, rp::JC_SUBCMD_REQ_DEV_INFO, &[]);
        std::thread::sleep(gap);
        nintendo_subcmd(shared, h, rp::JC_SUBCMD_ENABLE_IMU, &[0x01]);
        std::thread::sleep(gap);
        nintendo_subcmd(shared, h, rp::JC_SUBCMD_SET_REPORT_MODE, &[0x30]);
        std::thread::sleep(gap);
        nintendo_subcmd(shared, h, rp::JC_SUBCMD_ENABLE_RUMBLE, &[0x01]);
    }

    // Firmware info feature report.
    if let Some((id, size)) = rp::firmware_query(h.profile) {
        let mut buf = vec![0u8; size];
        buf[0] = id;
        match h.device.get_feature_report(&mut buf) {
            Ok(_) => match rp::parse_firmware(h.profile, &buf) {
                Some(fw) => publish_firmware(shared, h.pad_uuid, fw),
                None => publish_fw_error(shared, h.pad_uuid, "bad firmware report".into()),
            },
            Err(e) => publish_fw_error(shared, h.pad_uuid, format!("query failed: {e}")),
        }
    }

    // MAC address feature report (DS4: USB only).
    if let Some((id, size)) = rp::mac_query(h.profile) {
        if h.profile != Profile::DualShock4 || matches!(h.bus, BusType::Usb) {
            let mut buf = vec![0u8; size];
            buf[0] = id;
            if h.device.get_feature_report(&mut buf).is_ok() {
                if let Some(mac) = rp::parse_mac(h.profile, &buf) {
                    publish_mac(shared, h.pad_uuid, mac);
                }
            }
        }
    }

    // Motion-sensor factory calibration (PlayStation pads).
    if let Some((id, size)) = rp::cal_query(h.profile, bt) {
        let mut buf = vec![0u8; size];
        buf[0] = id;
        if h.device.get_feature_report(&mut buf).is_ok() {
            if let Some(cal) = rp::parse_calibration(h.profile, bt, &buf) {
                publish_cal(shared, h.pad_uuid, cal);
            }
        }
    }

    // Ensure the motors start in the off state; a pad that was left
    // buzzing before we attached would otherwise stay that way.
    send_rumble(shared, h, 0, 0);

    Ok(())
}

fn pad_hid_mut<'a>(s: &'a mut Shared, uuid: &[u8; 16]) -> Option<&'a mut HidStatus> {
    let idx = s.pad_index_bytes(uuid)?;
    Some(s.pads[idx].hid.get_or_insert_with(HidStatus::default))
}

fn publish_battery(shared: &Arc<Mutex<Shared>>, uuid: [u8; 16], reading: BatteryReading) {
    if let Ok(mut s) = shared.lock() {
        if let Some(hid) = pad_hid_mut(&mut s, &uuid) {
            hid.battery = Some(reading);
        }
    }
}

fn publish_hid_meta(
    shared: &Arc<Mutex<Shared>>,
    uuid: [u8; 16],
    profile: &str,
    bus: &str,
    path: &str,
    error: Option<String>,
) {
    if let Ok(mut s) = shared.lock() {
        if let Some(hid) = pad_hid_mut(&mut s, &uuid) {
            hid.profile = Some(profile.to_string());
            hid.bus = Some(bus.to_string());
            hid.path = Some(path.to_string());
            hid.error = error;
        }
    }
}

fn publish_firmware(shared: &Arc<Mutex<Shared>>, uuid: [u8; 16], fw: FirmwareInfo) {
    if let Ok(mut s) = shared.lock() {
        if let Some(hid) = pad_hid_mut(&mut s, &uuid) {
            let mut fw = fw;
            fw.queried = true;
            hid.firmware = Some(fw);
        }
    }
}

fn publish_fw_error(shared: &Arc<Mutex<Shared>>, uuid: [u8; 16], err: String) {
    if let Ok(mut s) = shared.lock() {
        if let Some(hid) = pad_hid_mut(&mut s, &uuid) {
            hid.firmware = Some(FirmwareInfo {
                queried: true,
                error: Some(err),
                ..Default::default()
            });
        }
    }
}

fn publish_mac(shared: &Arc<Mutex<Shared>>, uuid: [u8; 16], mac: [u8; 6]) {
    if let Ok(mut s) = shared.lock() {
        if let Some(hid) = pad_hid_mut(&mut s, &uuid) {
            let fw = hid.firmware.get_or_insert_with(|| FirmwareInfo {
                queried: true,
                ..Default::default()
            });
            fw.mac = Some(mac);
        }
    }
}

fn publish_cal(shared: &Arc<Mutex<Shared>>, uuid: [u8; 16], cal: CalData) {
    if let Ok(mut s) = shared.lock() {
        if let Some(hid) = pad_hid_mut(&mut s, &uuid) {
            hid.calibration = Some(cal);
        }
    }
}

fn set_hid_error(shared: &Arc<Mutex<Shared>>, uuid: &[u8; 16], err: &str) {
    if let Ok(mut s) = shared.lock() {
        if let Some(hid) = pad_hid_mut(&mut s, uuid) {
            hid.error = Some(err.to_string());
        }
    }
}
