//! Raw data debug page: the actual bytes on the wire plus decoded live
//! values, for diagnosing pads that enumerate but misbehave. Input and
//! output reports come from the HID thread's latest snapshots; frames,
//! IMU and touch come from the shared pad state.

use crate::app::CtrlBenchApp;
use crate::model::BUTTON_NAMES;
use eframe::egui::{self, Color32, RichText};

const AXIS_NAMES: [&str; 6] = ["LSX", "LSY", "RSX", "RSY", "LT", "RT"];

fn hex_dump(ui: &mut egui::Ui, bytes: &[u8]) {
    for (i, chunk) in bytes.chunks(16).enumerate() {
        let mut line = format!("{:04x}  ", i * 16);
        for b in chunk {
            line.push_str(&format!("{b:02x} "));
        }
        for _ in chunk.len()..16 {
            line.push_str("   ");
        }
        line.push('|');
        for b in chunk {
            line.push(if b.is_ascii_graphic() || *b == b' ' {
                *b as char
            } else {
                '.'
            });
        }
        line.push('|');
        ui.label(RichText::new(line).monospace().small());
    }
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).strong().small());
}

fn pad_section(app: &CtrlBenchApp, ui: &mut egui::Ui, v: &crate::app::PadView) {
    let uuid = v.uuid.clone();
    let pad_name = v.info.name.clone();
    let info = v.info.clone();
    let hid = v.hid.clone();
    let battery = v.battery;
    let latest = v.latest;

    // IMU count/latest and touch trail length need the live pad record.
    let (imu_count, imu_latest, touch_trail_len) = app
        .with_pad(&uuid, |pad| {
            (
                pad.imu.len(),
                pad.imu.back().copied(),
                pad.touch_trail.len(),
            )
        })
        .unwrap_or((0, None, 0));

    ui.group(|ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&pad_name).strong());
            ui.label(
                RichText::new(format!(
                    "uuid {}..{}",
                    &info.uuid[..8.min(info.uuid.len())],
                    &info.uuid[info.uuid.len().saturating_sub(4)..]
                ))
                .small()
                .color(Color32::GRAY),
            );
            if let Some(h) = &hid {
                ui.label(
                    RichText::new(format!(
                        "{} / {}",
                        h.profile.clone().unwrap_or_else(|| "?".into()),
                        h.bus.clone().unwrap_or_else(|| "?".into()),
                    ))
                    .small()
                    .color(Color32::GRAY),
                );
            }
        });
        ui.label(
            RichText::new(format!(
                "vid={:?} pid={:?} axes={} buttons={} battery={} {} imu_buf={} touch_trail={}",
                info.vendor_id,
                info.product_id,
                info.axes_count,
                info.buttons_count,
                battery
                    .percent
                    .map(|p| format!("{p}%"))
                    .unwrap_or_else(|| "?".into()),
                battery.state.label(),
                imu_count,
                touch_trail_len,
            ))
            .small()
            .color(Color32::GRAY),
        );
        if let Some(h) = &hid {
            if let Some(e) = &h.error {
                ui.colored_label(Color32::LIGHT_RED, format!("hid error: {e}"));
            }
            if let Some(p) = &h.path {
                ui.label(
                    RichText::new(format!("node: {p}")).small().color(Color32::GRAY),
                );
            }
        }

        section(ui, "Last input report (HID -> app)");
        match hid.as_ref().and_then(|h| h.last_input_report.clone()) {
            Some(bytes) if !bytes.is_empty() => {
                ui.label(
                    RichText::new(format!("{} bytes, report id 0x{:02x}", bytes.len(), bytes[0]))
                        .small()
                        .color(Color32::GRAY),
                );
                hex_dump(ui, &bytes);
            }
            _ => {
                ui.label(
                    RichText::new("none yet (pad silent or no HID handle)")
                        .small()
                        .color(Color32::GRAY),
                );
            }
        }

        section(ui, "Last output report (app -> HID)");
        match hid.as_ref().and_then(|h| h.last_output_report.clone()) {
            Some(bytes) => {
                ui.label(
                    RichText::new(format!("{} bytes", bytes.len()))
                        .small()
                        .color(Color32::GRAY),
                );
                hex_dump(ui, &bytes);
                if let Some(st) = hid.as_ref().and_then(|h| h.output_status.clone()) {
                    let color = if st == "ok" {
                        Color32::GRAY
                    } else {
                        Color32::LIGHT_RED
                    };
                    ui.label(RichText::new(format!("write: {st}")).small().color(color));
                }
            }
            None => {
                ui.label(
                    RichText::new("nothing sent yet")
                        .small()
                        .color(Color32::GRAY),
                );
            }
        }

        section(ui, "Live frame (gilrs)");
        match latest {
            Some(f) => {
                ui.label(
                    RichText::new(format!(
                        "t={} axes:",
                        f.t_micros
                    ))
                    .small()
                    .color(Color32::GRAY),
                );
                ui.horizontal_wrapped(|ui| {
                    for (i, name) in AXIS_NAMES.iter().enumerate() {
                        ui.label(
                            RichText::new(format!("{name}={:.4}", f.axes[i]))
                                .monospace()
                                .small(),
                        );
                    }
                });
                let mut bits = String::new();
                for (i, &b) in f.buttons.iter().enumerate() {
                    bits.push(if b { '1' } else { '0' });
                    if i % 8 == 7 {
                        bits.push(' ');
                    }
                }
                ui.label(RichText::new(format!("buttons: {bits}")).monospace().small());
                let pressed: Vec<&str> = f
                    .buttons
                    .iter()
                    .enumerate()
                    .filter(|&(_, &b)| b)
                    .map(|(i, _)| BUTTON_NAMES[i])
                    .collect();
                if pressed.is_empty() {
                    ui.label(
                        RichText::new("pressed: none").small().color(Color32::GRAY),
                    );
                } else {
                    ui.label(
                        RichText::new(format!("pressed: {}", pressed.join(", ")))
                            .small(),
                    );
                }
            }
            None => {
                ui.label(
                    RichText::new("no frames yet").small().color(Color32::GRAY),
                );
            }
        }

        section(ui, "IMU (latest sample)");
        match imu_latest {
            Some(s) => {
                const AXES: [char; 3] = ['x', 'y', 'z'];
                ui.horizontal_wrapped(|ui| {
                    for (i, ax) in s.accel.iter().enumerate() {
                        ui.label(
                            RichText::new(format!("a{}={:.3}g", AXES[i], ax))
                                .monospace()
                                .small(),
                        );
                    }
                    for (i, gy) in s.gyro.iter().enumerate() {
                        ui.label(
                            RichText::new(format!("g{}={:.1}dps", AXES[i], gy))
                                .monospace()
                                .small(),
                        );
                    }
                });
            }
            None => {
                ui.label(
                    RichText::new(format!("no IMU samples buffered ({imu_count} total)"))
                        .small()
                        .color(Color32::GRAY),
                );
            }
        }

        section(ui, "Touchpad");
        match hid.as_ref().and_then(|h| h.touch) {
            Some(t) => {
                for p in t.points.iter().filter(|p| p.active) {
                    ui.label(
                        RichText::new(format!(
                            "id {} at ({:.3}, {:.3})",
                            p.id, p.x, p.y
                        ))
                        .monospace()
                        .small(),
                    );
                }
                if !t.points.iter().any(|p| p.active) {
                    ui.label(
                        RichText::new("no active contacts")
                            .small()
                            .color(Color32::GRAY),
                    );
                }
            }
            None => {
                ui.label(
                    RichText::new("no touch data")
                        .small()
                        .color(Color32::GRAY),
                );
            }
        }

        section(ui, "Report rate");
        match (hid.as_ref().and_then(|h| h.report_hz), hid.as_ref().and_then(|h| h.report_jitter_us)) {
            (Some(hz), Some(j)) => {
                ui.label(
                    RichText::new(format!("{hz:.1} Hz, jitter {j:.0} us"))
                        .monospace()
                        .small(),
                );
            }
            _ => {
                ui.label(
                    RichText::new("not measured yet")
                        .small()
                        .color(Color32::GRAY),
                );
            }
        }
    });
}

pub fn draw(app: &mut CtrlBenchApp, ui: &mut egui::Ui) {
    ui.label(egui::RichText::new("Raw Data").heading());
    ui.label(
        egui::RichText::new(
            "Exact bytes the pad sent and received, plus decoded live values. \
             Updated a few times per second.",
        )
        .color(Color32::GRAY),
    );
    ui.add_space(6.0);

    let views = app.pad_views_ui();
    if views.is_empty() {
        ui.label("No controller connected.");
    }
    for v in &views {
        pad_section(app, ui, v);
    }
    hid_device_dump(app, ui);
}

/// Every HID interface hidapi enumerated on the last rematch. When a pad
/// shows no profile/bus, this is where the mismatch becomes visible.
fn hid_device_dump(app: &CtrlBenchApp, ui: &mut egui::Ui) {
    let devices = app
        .shared
        .lock()
        .map(|s| s.hid_devices.clone())
        .unwrap_or_default();
    section(ui, "Enumerated HID devices");
    if devices.is_empty() {
        ui.label(RichText::new("none reported by hidapi").color(Color32::GRAY));
        return;
    }
    egui::ScrollArea::vertical()
        .max_height(220.0)
        .show(ui, |ui| {
            for d in &devices {
                let gamepad = d.usage_page == 0x01 && d.usage == 0x05;
                let tag = if gamepad { " [gamepad]" } else { "" };
                let mut line = format!(
                    "{:04x}:{:04x} u{:04x}/{} if{} {}{}",
                    d.vendor_id,
                    d.product_id,
                    d.usage_page,
                    d.usage,
                    d.interface_number,
                    d.bus,
                    tag
                );
                if let Some(p) = &d.product {
                    line.push_str(&format!("  \"{p}\""));
                }
                ui.label(RichText::new(line).monospace().small());
            }
        });
}
