//! Test pages: drift, deadzone, sweep, buttons.

use crate::app::CtrlBenchApp;
use crate::tests::deadzone as dz;
use crate::tests::drift::{self, DRIFT_AXIS_NAMES};
use crate::tests::sweep::Stick;
use crate::tests::{imu as imu_mod, TestKind};
use crate::ui::widgets::{button_grid, histogram, imu_charts, trigger_bar, verdict_badge};
use eframe::egui::{self, Color32, Sense, Stroke, Vec2};

/// Common header: title, instructions, start/stop controls.
fn test_header(
    app: &mut CtrlBenchApp,
    ui: &mut egui::Ui,
    kind: TestKind,
    instructions: &str,
) -> bool {
    let is_active = app.active.as_ref().map(|a| a.kind) == Some(kind);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(kind.label()).heading());
        if is_active {
            ui.colored_label(Color32::LIGHT_GREEN, "running");
        }
    });
    if !instructions.is_empty() {
        ui.label(egui::RichText::new(instructions).color(Color32::GRAY));
    }
    ui.horizontal(|ui| {
        if is_active {
            if ui.button("Stop").clicked() {
                app.stop_test();
            }
        } else if ui.button("Start").clicked() {
            app.start_test(kind);
        }
    });
    ui.add_space(6.0);
    is_active
}

/// Clone the bits of ActiveTest we need, ending the borrow on app.
fn active_info(app: &CtrlBenchApp, kind: TestKind) -> Option<(String, u64, Option<Stick>)> {
    app.active
        .as_ref()
        .filter(|a| a.kind == kind)
        .map(|a| (a.uuid.clone(), a.t0, a.stick))
}

fn show_last_result(app: &CtrlBenchApp, ui: &mut egui::Ui, kind: TestKind) {
    if let Some(last) = app.last_completed(kind) {
        ui.separator();
        ui.label("Last result:");
        ui.horizontal(|ui| {
            verdict_badge(ui, last.result.verdict, false);
            ui.label(&last.result.summary);
        });
    } else {
        ui.label(egui::RichText::new("No completed run yet.").color(Color32::GRAY));
    }
}

// ---------------------------------------------------------------- drift

pub fn draw_drift(app: &mut CtrlBenchApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label("Duration:");
        for secs in [10u64, 15, 30, 60] {
            ui.selectable_value(&mut app.drift_seconds, secs, format!("{secs}s"));
        }
    });
    ui.horizontal(|ui| {
        ui.label("Thresholds:");
        ui.add(
            egui::Slider::new(&mut app.drift_thresholds.warn_std, 0.001..=0.02)
                .text("warn")
                .fixed_decimals(3),
        );
        ui.add(
            egui::Slider::new(&mut app.drift_thresholds.fail_std, 0.005..=0.05)
                .text("fail")
                .fixed_decimals(3),
        );
        ui.add(
            egui::Slider::new(&mut app.drift_thresholds.fail_mean, 0.005..=0.10)
                .text("offset")
                .fixed_decimals(3),
        );
    });

    let running = test_header(
        app,
        ui,
        TestKind::Drift,
        "Leave the controller untouched, sticks centered, for the whole run.",
    );

    if running {
        if let Some(rep) = &app.live.drift {
            draw_drift_table(ui, rep);
        }
    } else {
        show_last_result(app, ui, TestKind::Drift);
    }
}

fn draw_drift_table(ui: &mut egui::Ui, rep: &drift::DriftReport) {
    ui.horizontal(|ui| {
        verdict_badge(ui, rep.verdict, true);
        ui.label(format!(
            "{} samples, {:.1}s",
            rep.sample_count, rep.duration_secs
        ));
    });
    egui::Grid::new("drift_grid").num_columns(7).show(ui, |ui| {
        for h in ["Axis", "Mean", "Stddev", "Min", "Max", "P-P", "Score"] {
            ui.label(egui::RichText::new(h).strong());
        }
        ui.end_row();
        for (i, name) in DRIFT_AXIS_NAMES.iter().enumerate() {
            let a = &rep.axes[i];
            ui.label(*name);
            ui.label(format!("{:+.2}%", a.mean * 100.0));
            ui.label(format!("{:.2}%", a.stddev * 100.0));
            ui.label(format!("{:+.1}%", a.min * 100.0));
            ui.label(format!("{:+.1}%", a.max * 100.0));
            ui.label(format!("{:.1}%", a.peak_to_peak * 100.0));
            let score_color = if a.score > 0.012 {
                Color32::LIGHT_RED
            } else if a.score > 0.004 {
                Color32::YELLOW
            } else {
                Color32::LIGHT_GREEN
            };
            ui.label(
                egui::RichText::new(format!("{:.2}%", a.score * 100.0))
                    .monospace()
                    .color(score_color),
            );
            ui.end_row();
        }
    });
}

// ------------------------------------------------------------- deadzone

pub fn draw_deadzone(app: &mut CtrlBenchApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label("Duration:");
        for secs in [5u64, 10, 20] {
            ui.selectable_value(&mut app.dz_seconds, secs, format!("{secs}s"));
        }
    });

    let running = test_header(
        app,
        ui,
        TestKind::Deadzone,
        "Keep sticks at rest. The measured noise floor becomes the recommended deadzone.",
    );

    if running {
        if let Some(rep) = &app.live.deadzone {
            draw_dz_table(ui, rep);
        }
    } else {
        show_last_result(app, ui, TestKind::Deadzone);
    }
}

fn draw_dz_table(ui: &mut egui::Ui, rep: &dz::DeadzoneReport) {
    ui.horizontal(|ui| {
        verdict_badge(ui, rep.verdict, true);
        ui.label(format!("{} samples", rep.sample_count));
    });
    egui::Grid::new("dz_grid").num_columns(4).show(ui, |ui| {
        for h in ["Axis", "Noise floor (p99.5)", "Peak", "Recommended DZ"] {
            ui.label(egui::RichText::new(h).strong());
        }
        ui.end_row();
        for a in &rep.axes {
            ui.label(a.axis_name);
            ui.label(format!("{:.2}%", a.noise_floor * 100.0));
            ui.label(format!("{:.2}%", a.peak * 100.0));
            ui.label(
                egui::RichText::new(format!("{:.2}%", a.recommended * 100.0))
                    .monospace()
                    .strong(),
            );
            ui.end_row();
        }
    });
    ui.label(
        egui::RichText::new(
            "Recommended deadzone = noise floor x1.5 (min 0.2%). Higher values mean a noisier stick.",
        )
        .small()
        .color(Color32::GRAY),
    );
}

// ---------------------------------------------------------------- sweep

pub fn draw_sweep(app: &mut CtrlBenchApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label("Stick:");
        ui.selectable_value(&mut app.sweep_stick, Stick::Left, "Left");
        ui.selectable_value(&mut app.sweep_stick, Stick::Right, "Right");
    });

    let running = test_header(
        app,
        ui,
        TestKind::Sweep,
        "Slowly rotate the selected stick through full circles, edge to edge, for ~10 seconds.",
    );

    if running {
        let (uuid, _, stick_opt) =
            active_info(app, TestKind::Sweep).unwrap_or_default();
        let stick = stick_opt.unwrap_or(app.sweep_stick);
        let live = app.stick_live(&uuid, stick, 1_000_000);
        if let (Some((pos, trail)), Some(rep)) = (live, app.live.sweep.as_ref()) {
            ui.horizontal(|ui| {
                polar_scope(ui, &rep.sector_map, pos, &trail, 240.0);
                ui.vertical(|ui| {
                    ui.label(format!("Coverage: {:.0}%", rep.angular_coverage * 100.0));
                    ui.add(egui::ProgressBar::new(rep.angular_coverage).desired_width(160.0));
                    ui.label(format!("Max radius: {:.0}%", rep.radius_max * 100.0));
                    ui.label(format!("Mean radius: {:.0}%", rep.radius_mean * 100.0));
                    ui.label(format!("Largest gap: {:.0} deg", rep.largest_gap_deg));
                    ui.label(format!("Roughness: {:.4}", rep.roughness));
                    ui.label(format!("Samples: {}", rep.sample_count));
                });
            });
        }
        if ui.button("Finish early").clicked() {
            app.stop_test();
        }
    } else {
        show_last_result(app, ui, TestKind::Sweep);
    }
}

/// Polar scope: 36 coverage sectors + trail + position dot.
fn polar_scope(
    ui: &mut egui::Ui,
    sectors: &[bool; 36],
    pos: (f32, f32),
    trail: &[(f32, f32)],
    size: f32,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let r = size * 0.44;

    p.circle_stroke(c, r, Stroke::new(1.5, Color32::from_gray(120)));
    p.circle_stroke(c, r * 0.5, Stroke::new(1.0, Color32::from_gray(60)));

    for (i, &hit) in sectors.iter().enumerate() {
        let a0 = (i as f32 / 36.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let a1 = ((i + 1) as f32 / 36.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let col = if hit {
            Color32::from_rgba_unmultiplied(60, 160, 80, 60)
        } else {
            Color32::from_rgba_unmultiplied(200, 60, 60, 25)
        };
        let pts = vec![
            c,
            c + Vec2::new(a0.cos() * r, a0.sin() * r),
            c + Vec2::new(a1.cos() * r, a1.sin() * r),
        ];
        p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
    }

    for &(x, y) in trail {
        let pp = c + Vec2::new(x * r, -y * r);
        p.circle_filled(pp, 1.5, Color32::from_rgba_unmultiplied(80, 180, 255, 120));
    }

    let pp = c + Vec2::new(pos.0 * r, -pos.1 * r);
    p.circle_stroke(pp, 7.0, Stroke::new(2.0, Color32::LIGHT_GREEN));
    p.circle_filled(pp, 4.0, Color32::LIGHT_GREEN);
}

// -------------------------------------------------------------- buttons

pub fn draw_buttons(app: &mut CtrlBenchApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.checkbox(&mut app.btn_auto_finish, "Auto-finish when all tested");
    });

    let running = test_header(
        app,
        ui,
        TestKind::Buttons,
        "Press every button, both D-pad directions, click both sticks, and pull both triggers fully.",
    );

    if running {
        let (uuid, _, _) = active_info(app, TestKind::Buttons).unwrap_or_default();
        let latest = app.with_pad_history(&uuid, |_, hist| hist.back().copied());
        let caps = app.with_pad_history(&uuid, |pad, _| pad.caps).flatten();
        if let Some(caps) = &caps {
            let mut absent: Vec<&str> = crate::model::BUTTON_NAMES
                .iter()
                .enumerate()
                .filter(|(i, _)| !caps.buttons[*i])
                .map(|(_, n)| *n)
                .collect();
            if !caps.triggers[0] {
                absent.push("L2 analog");
            }
            if !caps.triggers[1] {
                absent.push("R2 analog");
            }
            if !absent.is_empty() {
                ui.label(
                    egui::RichText::new(format!("Not present on this pad: {}", absent.join(", ")))
                        .small()
                        .color(Color32::GRAY),
                );
            }
        }
        let mut auto_finish = false;
        if let Some(lb) = &app.live.buttons {
            ui.horizontal(|ui| {
                ui.label(format!("Progress: {}/{}", lb.tested, lb.total));
                ui.add(
                    egui::ProgressBar::new(lb.tested as f32 / lb.total as f32)
                        .desired_width(200.0),
                );
                trigger_bar(ui, "L2", lb.lt, egui::vec2(44.0, 80.0));
                trigger_bar(ui, "R2", lb.rt, egui::vec2(44.0, 80.0));
            });
            if !lb.untested.is_empty() {
                ui.label(
                    egui::RichText::new(format!("Untested: {}", lb.untested.join(", ")))
                        .color(Color32::YELLOW),
                );
            } else {
                ui.colored_label(Color32::LIGHT_GREEN, "All inputs tested!");
                if app.btn_auto_finish {
                    auto_finish = true;
                }
            }
        }
        if auto_finish {
            app.request_stop_after_frame = true;
        }
        if let Some(f) = latest.flatten() {
            button_grid(ui, &f, caps.as_ref());
        }
        if ui.button("Finish").clicked() {
            app.stop_test();
        }
    } else {
        show_last_result(app, ui, TestKind::Buttons);
    }
}

// ------------------------------------------------------------------- imu

pub fn draw_imu(app: &mut CtrlBenchApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label("Duration:");
        for secs in [5u64, 10, 20, 30] {
            ui.selectable_value(&mut app.imu_seconds, secs, format!("{secs}s"));
        }
    });

    let running = test_header(
        app,
        ui,
        TestKind::Imu,
        "Set the controller down and keep it still. Works on pads with a motion sensor (DualSense, DS4, Switch Pro, Joy-Cons).",
    );

    if running {
        let (uuid, _, _) = active_info(app, TestKind::Imu).unwrap_or_default();
        let samples = app.imu_window(&uuid, 2_000_000);
        imu_charts(ui, &samples, egui::vec2(300.0, 110.0));
        ui.add_space(4.0);
        if let Some(rep) = &app.live.imu {
            draw_imu_stats(ui, rep);
        } else {
            ui.label(
                egui::RichText::new("collecting samples...")
                    .color(Color32::GRAY),
            );
        }
    } else {
        show_last_result(app, ui, TestKind::Imu);
    }
}

fn draw_imu_stats(ui: &mut egui::Ui, rep: &imu_mod::ImuReport) {
    ui.horizontal(|ui| {
        verdict_badge(ui, rep.verdict, true);
        ui.label(format!(
            "{} samples, {:.1}s",
            rep.sample_count, rep.duration_secs
        ));
    });
    egui::Grid::new("imu_grid").num_columns(6).show(ui, |ui| {
        for h in ["Axis", "Acc mean", "Acc stddev", "Gyro mean", "Gyro stddev"] {
            ui.label(egui::RichText::new(h).strong());
        }
        ui.label(egui::RichText::new("Min/Max g").strong());
        ui.end_row();
        for i in 0..3 {
            let a = &rep.accel[i];
            let g = &rep.gyro[i];
            ui.label(["X", "Y", "Z"][i]);
            ui.label(format!("{:+.3}", a.mean));
            ui.label(format!("{:.4}", a.stddev));
            ui.label(format!("{:+.2}", g.mean));
            ui.label(format!("{:.2}", g.stddev));
            ui.label(format!("[{:+.2},{:+.2}]", a.min, a.max));
            ui.end_row();
        }
    });
    ui.horizontal(|ui| {
        ui.label(format!("gravity: {:.3} g", rep.gravity_g));
        let gcol = if rep.gravity_error > 0.2 {
            Color32::LIGHT_RED
        } else if rep.gravity_error > 0.08 {
            Color32::YELLOW
        } else {
            Color32::LIGHT_GREEN
        };
        ui.label(
            egui::RichText::new(format!("scale error: {:.1}%", rep.gravity_error * 100.0))
                .monospace()
                .color(gcol),
        );
    });
    ui.label(
        egui::RichText::new(
            "Stillness: accel stddev under ~0.02g and gyro under ~0.8dps is clean. \
             A still pad should read ~1g on one accel axis.",
        )
        .small()
        .color(Color32::GRAY),
    );
}

// -------------------------------------------------------------- triggers

pub fn draw_triggers(app: &mut CtrlBenchApp, ui: &mut egui::Ui) {
    let running = test_header(
        app,
        ui,
        TestKind::Triggers,
        "Slowly pull L2 and R2 from rest to fully pressed and back, a few full sweeps.",
    );

    if running {
        let (uuid, _, _) = active_info(app, TestKind::Triggers).unwrap_or_default();
        let latest = app
            .with_pad_history(&uuid, |_, hist| hist.back().copied())
            .flatten();
        let mut finish = false;
        if let Some(rep) = &app.live.triggers {
            ui.horizontal(|ui| {
                verdict_badge(ui, rep.verdict, false);
                ui.label(format!("{} samples", rep.sample_count));
            });
            ui.horizontal(|ui| {
                for a in rep.axes.iter() {
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new(a.name).strong());
                        histogram(ui, &a.histogram, egui::vec2(220.0, 90.0));
                        ui.label(format!(
                            "coverage {:.0}%  dead {}  rev {}  jit {:.3}",
                            a.coverage * 100.0,
                            a.dead_bins,
                            a.reversals,
                            a.jitter
                        ));
                    });
                }
            });
            // Live analog bars.
            if let Some(f) = latest {
                ui.horizontal(|ui| {
                    trigger_bar(ui, "L2", f.axes[crate::model::A_LT], egui::vec2(60.0, 90.0));
                    trigger_bar(ui, "R2", f.axes[crate::model::A_RT], egui::vec2(60.0, 90.0));
                });
            }
        } else {
            ui.label(
                egui::RichText::new("collecting samples...")
                    .color(Color32::GRAY),
            );
        }
        if ui.button("Finish").clicked() {
            finish = true;
        }
        if finish {
            app.stop_test();
        }
    } else {
        show_last_result(app, ui, TestKind::Triggers);
    }
}
