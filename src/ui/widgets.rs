//! Shared egui drawing helpers.

use crate::model::{BUTTON_NAMES, PadCaps, PadFrame};
use crate::tests::Verdict;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2};

/// Draw a stick position plot: range circle, optional deadzone ring,
/// fading trail and the current position dot.
///
/// `stick` is (x, y) normalized, y positive = up.
/// `trail` is oldest->newest positions in the same space.
pub fn stick_plot(
    ui: &mut egui::Ui,
    stick: (f32, f32),
    trail: &[(f32, f32)],
    deadzone: Option<f32>,
    size: f32,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let r = size * 0.44;

    // Range circle + crosshair.
    p.circle_stroke(c, r, Stroke::new(1.5, Color32::from_gray(120)));
    p.line_segment(
        [c - Vec2::new(r, 0.0), c + Vec2::new(r, 0.0)],
        Stroke::new(1.0, Color32::from_gray(70)),
    );
    p.line_segment(
        [c - Vec2::new(0.0, r), c + Vec2::new(0.0, r)],
        Stroke::new(1.0, Color32::from_gray(70)),
    );

    // Deadzone ring.
    if let Some(dz) = deadzone {
        if dz > 0.0 {
            p.circle_stroke(c, r * dz.clamp(0.0, 1.0), Stroke::new(1.0, Color32::YELLOW));
        }
    }

    // Trail, oldest -> newest, alpha fades in.
    let n = trail.len();
    for (i, &(x, y)) in trail.iter().enumerate() {
        let t = i as f32 / n.max(1) as f32;
        let pos = c + Vec2::new(x * r, -y * r);
        let alpha = (40.0 + 180.0 * t) as u8;
        p.circle_filled(pos, 1.5 + 1.5 * t, Color32::from_rgba_unmultiplied(80, 180, 255, alpha));
    }

    // Current position.
    let pos = c + Vec2::new(stick.0 * r, -stick.1 * r);
    let outside = (stick.0 * stick.0 + stick.1 * stick.1).sqrt() > 1.0;
    let color = if outside {
        Color32::LIGHT_RED
    } else {
        Color32::from_rgb(120, 220, 120)
    };
    p.circle_stroke(pos, 7.0, Stroke::new(2.0, color));
    p.circle_filled(pos, 4.0, color);
}

/// Draw a vertical analog bar (0..1) with percent label.
pub fn trigger_bar(ui: &mut egui::Ui, label: &str, value: f32, size: Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3.0, Color32::from_gray(45));
    let h = rect.height() * value.clamp(0.0, 1.0);
    let fill = Rect::from_min_size(
        Pos2::new(rect.left(), rect.bottom() - h),
        Vec2::new(rect.width(), h),
    );
    let color = if value > 0.95 {
        Color32::LIGHT_GREEN
    } else {
        Color32::from_rgb(90, 170, 255)
    };
    p.rect_filled(fill, 3.0, color);
    p.rect_stroke(rect, 3.0, Stroke::new(1.0, Color32::from_gray(90)), egui::StrokeKind::Inside);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        format!("{label}\n{:.0}%", value * 100.0),
        egui::FontId::monospace(11.0),
        Color32::WHITE,
    );
}

/// Button grid: draws all tracked buttons in a compact layout.
/// Inputs the pad does not expose (per `caps`) render dimmed.
pub fn button_grid(ui: &mut egui::Ui, frame: &PadFrame, caps: Option<&PadCaps>) {
    use egui::Align2;

    // Labeled chips in a wrapping row; fixed-size cells keep it scannable.
    ui.horizontal_wrapped(|ui| {
        for (i, &name) in BUTTON_NAMES.iter().enumerate() {
            let pressed = frame.buttons[i];
            let present = caps.map(|c| c.buttons[i]).unwrap_or(true);
            let short = short_button_name(name);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(86.0, 24.0), Sense::hover());
            let p = ui.painter();
            let (bg, fg) = if !present {
                (Color32::from_gray(38), Color32::from_gray(90))
            } else if pressed {
                (Color32::from_rgb(40, 140, 60), Color32::WHITE)
            } else {
                (Color32::from_gray(55), Color32::WHITE)
            };
            p.rect_filled(rect, 4.0, bg);
            p.rect_stroke(rect, 4.0, Stroke::new(1.0, Color32::from_gray(90)), egui::StrokeKind::Inside);
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                short,
                egui::FontId::proportional(11.0),
                fg,
            );
        }
    });
}

fn short_button_name(name: &str) -> &str {
    match name {
        "South (A/Cross)" => "A / Cross",
        "East (B/Circle)" => "B / Circle",
        "North (Y/Triangle)" => "Y / Triangle",
        "West (X/Square)" => "X / Square",
        "C (right face)" => "C",
        "Z (left face)" => "Z",
        "L1" => "L1",
        "R1" => "R1",
        "L2" => "L2",
        "R2" => "R2",
        "Select/Share" => "Select",
        "Start/Options" => "Start",
        "Mode/PS/Home" => "Mode",
        "L3 (LS click)" => "L3",
        "R3 (RS click)" => "R3",
        "DPad Up" => "D-Up",
        "DPad Down" => "D-Down",
        "DPad Left" => "D-Left",
        "DPad Right" => "D-Right",
        _ => name,
    }
}

/// Colored verdict badge.
pub fn verdict_badge(ui: &mut egui::Ui, verdict: Verdict, large: bool) {
    let (text, color) = match verdict {
        Verdict::Pass => ("PASS", Color32::from_rgb(60, 180, 80)),
        Verdict::Warn => ("WARN", Color32::from_rgb(220, 170, 40)),
        Verdict::Fail => ("FAIL", Color32::from_rgb(210, 60, 60)),
        Verdict::Incomplete => ("INCOMPLETE", Color32::from_gray(110)),
    };
    let size = if large { 22.0 } else { 13.0 };
    let galley = ui.painter().layout_no_wrap(
        text.to_string(),
        egui::FontId::monospace(size),
        color,
    );
    let (rect, _) = ui.allocate_exact_size(
        galley.size() + egui::vec2(16.0, 8.0),
        Sense::hover(),
    );
    ui.painter().rect_filled(rect, 4.0, Color32::from_gray(35));
    ui.painter().galley(
        rect.center() - galley.size() / 2.0,
        galley,
        color,
    );
}

/// Small labeled stat row.
pub fn stat_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).color(Color32::GRAY));
        ui.label(egui::RichText::new(value).monospace());
    });
}

/// Scrolling multi-series line chart. `series` is (label, values, color);
/// all series share the x axis (sample index) and a symmetric y range
/// auto-fitted to the largest absolute value seen (with `min_span`).
pub fn line_chart(
    ui: &mut egui::Ui,
    series: &[(&str, &[f32], Color32)],
    min_span: f32,
    size: Vec2,
) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 4.0, Color32::from_gray(30));

    let max_abs = series
        .iter()
        .flat_map(|(_, v, _)| v.iter())
        .fold(0.0f32, |m, &x| m.max(x.abs()))
        .max(min_span);
    let mid = rect.center().y;
    let half_h = rect.height() * 0.44;

    // Zero line + top/bottom bounds.
    p.line_segment(
        [Pos2::new(rect.left(), mid), Pos2::new(rect.right(), mid)],
        Stroke::new(1.0, Color32::from_gray(80)),
    );

    let n = series.iter().map(|(_, v, _)| v.len()).max().unwrap_or(0);
    if n < 2 {
        return;
    }
    let plot_w = rect.width() - 8.0;
    for &(label, values, color) in series {
        if values.len() < 2 {
            continue;
        }
        let mut pts = Vec::with_capacity(values.len());
        for (i, &v) in values.iter().enumerate() {
            let x = rect.left() + 4.0 + (i as f32 / (values.len() - 1) as f32) * plot_w;
            let y = mid - (v / max_abs) * half_h;
            pts.push(Pos2::new(x, y.clamp(rect.top() + 2.0, rect.bottom() - 2.0)));
        }
        p.add(egui::Shape::line(pts, Stroke::new(1.2, color)));
        let _ = label;
    }

    // Legend in the top-left corner.
    let mut lx = rect.left() + 6.0;
    for &(label, _, color) in series {
        p.text(
            Pos2::new(lx, rect.top() + 4.0),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::monospace(10.0),
            color,
        );
        lx += 34.0;
    }
}

/// Six-channel IMU chart: accel (g) and gyro (dps) side by side.
pub fn imu_charts(ui: &mut egui::Ui, samples: &[crate::model::ImuSample], size: Vec2) {
    if samples.is_empty() {
        ui.label(
            egui::RichText::new("no IMU samples yet (HID reports may still be initializing)")
                .small()
                .color(Color32::GRAY),
        );
        return;
    }
    let accel: [Vec<f32>; 3] = [
        samples.iter().map(|s| s.accel[0]).collect(),
        samples.iter().map(|s| s.accel[1]).collect(),
        samples.iter().map(|s| s.accel[2]).collect(),
    ];
    let gyro: [Vec<f32>; 3] = [
        samples.iter().map(|s| s.gyro[0]).collect(),
        samples.iter().map(|s| s.gyro[1]).collect(),
        samples.iter().map(|s| s.gyro[2]).collect(),
    ];
    let accel_colors = [
        Color32::from_rgb(255, 120, 120),
        Color32::from_rgb(120, 255, 120),
        Color32::from_rgb(120, 160, 255),
    ];
    let gyro_colors = [
        Color32::from_rgb(255, 220, 120),
        Color32::from_rgb(220, 120, 255),
        Color32::from_rgb(120, 255, 255),
    ];
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(egui::RichText::new("Accelerometer (g)").small().color(Color32::GRAY));
            let series: Vec<(&str, &[f32], Color32)> = ["X", "Y", "Z"]
                .iter()
                .enumerate()
                .map(|(i, n)| (*n, accel[i].as_slice(), accel_colors[i]))
                .collect();
            line_chart(ui, &series, 0.05, size);
        });
        ui.vertical(|ui| {
            ui.label(egui::RichText::new("Gyroscope (dps)").small().color(Color32::GRAY));
            let series: Vec<(&str, &[f32], Color32)> = ["X", "Y", "Z"]
                .iter()
                .enumerate()
                .map(|(i, n)| (*n, gyro[i].as_slice(), gyro_colors[i]))
                .collect();
            line_chart(ui, &series, 5.0, size);
        });
    });
}

/// 100-bin trigger value histogram.
pub fn histogram(ui: &mut egui::Ui, bins: &[u32], size: Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 4.0, Color32::from_gray(30));
    let max = bins.iter().copied().max().unwrap_or(0).max(1) as f32;
    let bw = rect.width() / bins.len() as f32;
    for (i, &c) in bins.iter().enumerate() {
        let h = rect.height() * (c as f32 / max);
        let x = rect.left() + i as f32 * bw;
        let color = if c == 0 {
            Color32::from_gray(45)
        } else {
            Color32::from_rgb(90, 170, 255)
        };
        p.rect_filled(
            Rect::from_min_size(Pos2::new(x, rect.bottom() - h), Vec2::new(bw.max(1.0), h)),
            0.0,
            color,
        );
    }
    p.rect_stroke(rect, 4.0, Stroke::new(1.0, Color32::from_gray(90)), egui::StrokeKind::Inside);
}

/// Touchpad viewer: pad outline with live contact points and a fading
/// trail of recent touches.
pub fn touchpad_viewer(
    ui: &mut egui::Ui,
    touch: Option<crate::model::TouchState>,
    trail: &[crate::model::TouchFrame],
    now_micros: u64,
    size: Vec2,
) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    let r = 8.0;
    p.rect_filled(rect, r, Color32::from_gray(35));
    p.rect_stroke(rect, r, Stroke::new(1.5, Color32::from_gray(100)), egui::StrokeKind::Inside);

    let to_pos = |x: f32, y: f32| {
        Pos2::new(
            rect.left() + 6.0 + (x.clamp(0.0, 1.0)) * (rect.width() - 12.0),
            rect.top() + 6.0 + (y.clamp(0.0, 1.0)) * (rect.height() - 12.0),
        )
    };

    // Fading trail: alpha decays with the age of each frame (~800 ms).
    for f in trail {
        let age = now_micros.saturating_sub(f.t_micros) as f32 / 800_000.0;
        let t = (1.0 - age).clamp(0.0, 1.0);
        if t <= 0.0 {
            continue;
        }
        for pt in f.points.iter().filter(|pt| pt.active) {
            let pos = to_pos(pt.x, pt.y);
            p.circle_filled(
                pos,
                2.0 + 3.0 * t,
                Color32::from_rgba_unmultiplied(
                    90,
                    200,
                    255,
                    (40.0 + 120.0 * t) as u8,
                ),
            );
        }
    }

    if let Some(ts) = touch {
        for pt in ts.points.iter().filter(|pt| pt.active) {
            let pos = to_pos(pt.x, pt.y);
            p.circle_stroke(pos, 9.0, Stroke::new(2.0, Color32::LIGHT_GREEN));
            p.circle_filled(pos, 5.0, Color32::LIGHT_GREEN);
        }
    }
}
