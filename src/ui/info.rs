//! Device info page: identity, battery, firmware, HID status.

use crate::app::CtrlBenchApp;
use crate::model::PowerState;
use crate::ui::widgets::stat_row;
use eframe::egui::{self, Color32};

pub fn draw(app: &mut CtrlBenchApp, ui: &mut egui::Ui) {
    let views = app.pad_views_ui();
    if views.is_empty() {
        ui.label("No controller connected.");
        return;
    }

    for (i, pad) in views.iter().enumerate() {
        let selected = app
            .selected_uuid
            .as_ref()
            .map(|s| s == &pad.uuid)
            .unwrap_or(i == 0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(selected, pad.info.name.as_str())
                    .clicked()
                {
                    app.selected_uuid = Some(pad.uuid.clone());
                }
                ui.label(egui::RichText::new(&pad.info.uuid).monospace().small().color(Color32::GRAY));
            });

            egui::Grid::new(format!("info_grid_{i}")).num_columns(2).show(ui, |ui| {
                stat_row(ui, "Name", &pad.info.name);
                ui.end_row();
                if let Some((v, p)) = pad.info.vid_pid() {
                    stat_row(ui, "USB ID", &format!("{:04x}:{:04x}", v, p));
                    ui.end_row();
                }
                stat_row(ui, "Axes / buttons", &format!("{} / {}", pad.info.axes_count, pad.info.buttons_count));
                ui.end_row();
                if let Some(caps) = &pad.caps {
                    let nb = caps.buttons.iter().filter(|&&b| b).count();
                    let nt = caps.triggers.iter().filter(|&&t| t).count();
                    stat_row(ui, "Detected inputs", &format!("{nb}/{} buttons, {nt} triggers", crate::model::BUTTON_COUNT));
                    ui.end_row();
                }

                // Battery
                let b = pad.battery;
                let src = match b.source {
                    crate::model::BatterySource::Os => "OS",
                    crate::model::BatterySource::Hid => "HID",
                    crate::model::BatterySource::None => "-",
                };
                let pct = b.percent.map(|p| format!("{p}%")).unwrap_or_else(|| "?".into());
                stat_row(ui, "Battery", &format!("{pct} {} ({src})", b.state.label()));
                ui.end_row();
                if b.state == PowerState::Wired {
                    ui.label(egui::RichText::new("on USB power").small().color(Color32::GRAY));
                    ui.end_row();
                }

                // HID extras
                if let Some(hid) = &pad.hid {
                    if let Some(hz) = hid.report_hz {
                        let jit = hid.report_jitter_us.unwrap_or(0.0);
                        stat_row(ui, "Report rate", &format!("{hz:.0} Hz (jitter {jit:.0} us)"));
                        ui.end_row();
                    }
                    if hid.touch.is_some() {
                        stat_row(ui, "Touchpad", "yes");
                        ui.end_row();
                    }
                    if let Some(profile) = &hid.profile {
                        stat_row(ui, "Profile", profile);
                        ui.end_row();
                    }
                    if let Some(bus) = &hid.bus {
                        stat_row(ui, "Bus", bus);
                        ui.end_row();
                    }
                    if let Some(path) = &hid.path {
                        stat_row(ui, "HID node", path);
                        ui.end_row();
                    }
                    if let Some(fw) = &hid.firmware {
                        if let Some(hw) = fw.hardware {
                            stat_row(ui, "HW version", &format!("0x{hw:08x}"));
                            ui.end_row();
                        }
                        if let Some(f) = fw.firmware {
                            stat_row(ui, "FW version", &format!("0x{f:08x}"));
                            ui.end_row();
                        }
                        if let Some(u) = fw.update {
                            stat_row(ui, "Update version", &format!("0x{u:04x}"));
                            ui.end_row();
                        }
                        if let Some(mac) = fw.mac {
                            stat_row(
                                ui,
                                "MAC",
                                &mac.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":"),
                            );
                            ui.end_row();
                        }
                        if let Some(err) = &fw.error {
                            ui.label(egui::RichText::new(format!("fw: {err}")).small().color(Color32::YELLOW));
                            ui.end_row();
                        }
                    } else {
                        ui.label(egui::RichText::new("firmware: not queried").small().color(Color32::GRAY));
                        ui.end_row();
                    }
                    if let Some(err) = &hid.error {
                        ui.label(egui::RichText::new(format!("HID error: {err}")).small().color(Color32::LIGHT_RED));
                        ui.end_row();
                    }
                    if let Some(cal) = &hid.calibration {
                        ui.label("");
                        ui.end_row();
                        ui.label(egui::RichText::new("IMU factory calibration (raw)").strong());
                        ui.end_row();
                        let fmt3 = |v: &[i16; 3]| {
                            v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ")
                        };
                        stat_row(ui, "gyro bias", &fmt3(&cal.gyro_bias));
                        ui.end_row();
                        stat_row(ui, "gyro plus", &fmt3(&cal.gyro_plus));
                        ui.end_row();
                        stat_row(ui, "gyro minus", &fmt3(&cal.gyro_minus));
                        ui.end_row();
                        stat_row(
                            ui,
                            "gyro speed +/-",
                            &format!("{:+} / {:+}", cal.gyro_speed_plus, cal.gyro_speed_minus),
                        );
                        ui.end_row();
                        stat_row(ui, "accel plus", &fmt3(&cal.acc_plus));
                        ui.end_row();
                        stat_row(ui, "accel minus", &fmt3(&cal.acc_minus));
                        ui.end_row();
                    }
                } else {
                    ui.label(egui::RichText::new("HID: no matching device (unsupported or no permission)").small().color(Color32::GRAY));
                    ui.end_row();
                }
            });
        });
        ui.add_space(8.0);
    }

    ui.horizontal(|ui| {
        if ui.button("Rescan HID devices").clicked() {
            app.hid.rescan();
        }
    });
}
