//! Rumble test page: drive the pad's vibration motors and verify they
//! actually fire. Output reports are sent through the HID thread, which
//! auto-stops the motors when the pulse expires.

use crate::app::CtrlBenchApp;
use eframe::egui::{self, Color32};

pub fn draw(app: &mut CtrlBenchApp, ui: &mut egui::Ui) {
    ui.label(egui::RichText::new("Rumble Test").heading());
    ui.label(
        egui::RichText::new(
            "Fire the vibration motors and feel for output. Pulses auto-stop; \
             an ongoing pulse can be killed with Stop.",
        )
        .color(Color32::GRAY),
    );
    ui.add_space(6.0);

    let pad = app.current_pad_view();
    let Some(pad) = pad else {
        ui.label("No controller connected.");
        return;
    };
    let uuid = pad.uuid.clone();

    let (profile, bus, rumble_ok) = match &pad.hid {
        Some(h) => (
            h.profile.clone().unwrap_or_else(|| "unknown".into()),
            h.bus.clone().unwrap_or_else(|| "?".into()),
            h.rumble,
        ),
        None => ("none".into(), "-".into(), false),
    };
    ui.horizontal(|ui| {
        ui.label(format!("pad: {} ({}, {})", pad.info.name, profile, bus));
        if !rumble_ok {
            ui.colored_label(
                Color32::YELLOW,
                "rumble not supported over this connection",
            );
        }
    });
    ui.add_space(6.0);

    ui.horizontal(|ui| {
        ui.label("Left motor:");
        ui.add(egui::Slider::new(&mut app.rumble_left, 0..=100).suffix("%"));
        ui.label("Right motor:");
        ui.add(egui::Slider::new(&mut app.rumble_right, 0..=100).suffix("%"));
    });
    ui.horizontal(|ui| {
        ui.label("Pulse:");
        for ms in [200u32, 500, 800, 1500, 3000] {
            ui.selectable_value(&mut app.rumble_ms, ms, format!("{ms}ms"));
        }
    });
    ui.add_space(6.0);

    ui.horizontal(|ui| {
        let (l, r, ms) = (app.rumble_left, app.rumble_right, app.rumble_ms);
        if ui
            .add_enabled(rumble_ok, egui::Button::new("Pulse both"))
            .clicked()
        {
            app.send_rumble(&uuid, l, r, ms);
            app.status_msg = format!("rumble {ms}ms at L{l}%/R{r}%");
        }
        if ui
            .add_enabled(rumble_ok, egui::Button::new("Left only"))
            .clicked()
        {
            app.send_rumble(&uuid, l, 0, ms);
        }
        if ui
            .add_enabled(rumble_ok, egui::Button::new("Right only"))
            .clicked()
        {
            app.send_rumble(&uuid, 0, r, ms);
        }
        if ui.button("Stop").clicked() {
            app.send_rumble(&uuid, 0, 0, 0);
            app.status_msg = "rumble stopped".into();
        }
    });

    // Last output-report write outcome, straight from the HID thread.
    if let Some(status) = pad.hid.as_ref().and_then(|h| h.output_status.clone()) {
        let color = if status == "ok" {
            Color32::GRAY
        } else {
            Color32::LIGHT_RED
        };
        ui.label(
            egui::RichText::new(format!("last write: {status}"))
                .small()
                .color(color),
        );
    }

    ui.add_space(10.0);
    ui.separator();
    ui.add_space(6.0);
    ui.label(egui::RichText::new("IMU verify").strong());
    ui.label(
        egui::RichText::new(
            "Set the pad still on a hard surface, then run this: it pulses \
             the motors and checks whether the accelerometer noise floor \
             rises. Needs an IMU stream (PlayStation / Nintendo pads).",
        )
        .small()
        .color(Color32::GRAY),
    );
    ui.horizontal(|ui| {
        if ui
            .add_enabled(rumble_ok, egui::Button::new("Verify with IMU"))
            .clicked()
        {
            app.start_rumble_verify();
        }
        if let Some(v) = &app.rumble_verify {
            if v.uuid == uuid {
                match (v.during, v.detected) {
                    (None, _) => {
                        ui.spinner();
                        ui.label("measuring...");
                    }
                    (Some(d), Some(true)) => {
                        ui.colored_label(
                            Color32::LIGHT_GREEN,
                            format!(
                                "vibration detected: noise {:.4} g vs {:.4} g baseline",
                                d, v.baseline
                            ),
                        );
                    }
                    (Some(d), Some(false)) => {
                        ui.colored_label(
                            Color32::YELLOW,
                            format!(
                                "no vibration seen in IMU: {:.4} g vs {:.4} g baseline \
                                 (write may still have succeeded; check with your hands)",
                                d, v.baseline
                            ),
                        );
                    }
                    (Some(_), None) => {}
                }
            }
        }
    });

    ui.add_space(8.0);
    ui.label(
        egui::RichText::new(
            "Supported: DualSense, DualShock 4, Switch Pro Controller and Joy-Cons. \
             Xbox pads use a different output protocol and are not supported yet.",
        )
        .small()
        .color(Color32::GRAY),
    );
}
