//! Live dashboard: stick scopes, triggers, button grid, raw values.

use crate::app::CtrlBenchApp;
use crate::model::{A_LT, A_RT, AXIS_NAMES, TRACKED_AXES};
use crate::tests::TestKind;
use crate::ui::widgets::{button_grid, stick_plot, touchpad_viewer, trigger_bar};
use eframe::egui;

/// Recommended deadzone ring for a stick, from the pad's most recent
/// completed deadzone run. Axis order in the report is LS X, LS Y,
/// RS X, RS Y; the ring uses the larger of the two axes' values.
fn deadzone_ring(app: &CtrlBenchApp, uuid: &str, left: bool) -> Option<f32> {
    let last = app.last_completed(TestKind::Deadzone)?;
    if last.result.pad_uuid != uuid {
        return None;
    }
    let axes = last.result.details.get("axes")?.as_array()?;
    let idx = if left { [0usize, 1] } else { [2, 3] };
    let mut ring = 0.0f32;
    for i in idx {
        ring = ring.max(axes.get(i)?.get("recommended")?.as_f64()? as f32);
    }
    Some(ring)
}

pub fn draw(app: &mut CtrlBenchApp, ui: &mut egui::Ui) {
    let pad = app.current_pad_view();
    let Some(pad) = pad else {
        ui.label("No controller connected. Plug one in and it will appear here.");
        return;
    };

    let Some(frame) = pad.latest else {
        ui.label("Waiting for input...");
        return;
    };

    let dz_left = deadzone_ring(app, &pad.uuid, true);
    let dz_right = deadzone_ring(app, &pad.uuid, false);

    ui.horizontal(|ui| {
        // Left stick scope + trail.
        ui.vertical(|ui| {
            ui.label("Left stick");
            let trail = app.stick_trail(&pad.uuid, true, 1_000_000);
            stick_plot(ui, pad.left_stick(), &trail, dz_left, 220.0);
        });
        ui.vertical(|ui| {
            ui.label("Right stick");
            let trail = app.stick_trail(&pad.uuid, false, 1_000_000);
            stick_plot(ui, pad.right_stick(), &trail, dz_right, 220.0);
        });

        ui.vertical(|ui| {
            ui.add_space(18.0);
            trigger_bar(ui, "L2", frame.axes[A_LT], egui::vec2(48.0, 180.0));
            ui.add_space(8.0);
            trigger_bar(ui, "R2", frame.axes[A_RT], egui::vec2(48.0, 180.0));
        });
    });

    ui.add_space(8.0);
    ui.separator();
    ui.add_space(4.0);

    button_grid(ui, &frame, pad.caps.as_ref());

    ui.add_space(8.0);
    ui.separator();
    ui.label(egui::RichText::new("Raw axes").strong());
    ui.horizontal_wrapped(|ui| {
        for (i, name) in AXIS_NAMES.iter().enumerate() {
            let v = frame.axes[i];
            let is_trigger = matches!(TRACKED_AXES[i], gilrs::Axis::LeftZ | gilrs::Axis::RightZ);
            let text = if is_trigger {
                format!("{name}: {:.0}%", v * 100.0)
            } else {
                format!("{name}: {:+.3}", v)
            };
            ui.label(egui::RichText::new(text).monospace().color(egui::Color32::LIGHT_GRAY));
        }
    });

    // Touchpad viewer for pads that report contacts (DualSense/DS4).
    let (touch, trail, now) = app.touch_snapshot(&pad.uuid);
    if touch.is_some() || !trail.is_empty() {
        ui.add_space(8.0);
        ui.separator();
        ui.label(egui::RichText::new("Touchpad").strong());
        touchpad_viewer(ui, touch, &trail, now, egui::vec2(280.0, 110.0));
    }
}
