//! Results page: completed tests, JSON/CSV export.

use crate::app::CtrlBenchApp;
use crate::tests::TestKind;
use crate::ui::widgets::verdict_badge;
use eframe::egui::{self, Color32};

pub fn draw(app: &mut CtrlBenchApp, ui: &mut egui::Ui) {
    let mut pending_msg: Option<String> = None;

    ui.horizontal(|ui| {
        if ui.button("Export JSON report").clicked() {
            match app.export_json() {
                Ok(p) => pending_msg = Some(format!("wrote {p}")),
                Err(e) => pending_msg = Some(format!("export failed: {e}")),
            }
        }
        if ui.button("Export HTML report").clicked() {
            match app.export_html() {
                Ok(p) => pending_msg = Some(format!("wrote {p}")),
                Err(e) => pending_msg = Some(format!("export failed: {e}")),
            }
        }
        if ui.button("Clear all").clicked() {
            app.completed.clear();
        }
        ui.label(
            egui::RichText::new("(files are written to the current directory)")
                .small()
                .color(Color32::GRAY),
        );
    });
    ui.add_space(6.0);

    if app.completed.is_empty() {
        if let Some(m) = pending_msg.take() {
            app.status_msg = m;
        }
        ui.label("No tests completed yet.");
        return;
    }

    egui::ScrollArea::vertical().show(ui, |ui| {
        for i in (0..app.completed.len()).rev() {
            let t = &app.completed[i];
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    verdict_badge(ui, t.result.verdict, false);
                    ui.label(egui::RichText::new(t.result.kind.label()).strong());
                    ui.label(egui::RichText::new(&t.result.pad_name).color(Color32::GRAY));
                    ui.label(
                        egui::RichText::new(&t.result.started_at)
                            .monospace()
                            .small()
                            .color(Color32::GRAY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("CSV").clicked() {
                            match app.export_csv(i) {
                                Ok(p) => pending_msg = Some(format!("wrote {p}")),
                                Err(e) => pending_msg = Some(format!("export failed: {e}")),
                            }
                        }
                        ui.label(format!(
                            "{:.0}s, {} samples",
                            t.result.duration_secs, t.result.samples
                        ));
                    });
                });
                ui.label(&t.result.summary);
                match t.result.kind {
                    TestKind::Drift => {
                        if let Some(axes) =
                            t.result.details.get("axes").and_then(|a| a.as_array())
                        {
                            let scores: Vec<String> = axes
                                .iter()
                                .filter_map(|a| a.get("score").and_then(|s| s.as_f64()))
                                .map(|s| format!("{:.2}%", s * 100.0))
                                .collect();
                            ui.label(format!("scores: {}", scores.join("  ")));
                        }
                    }
                    TestKind::Deadzone => {
                        if let Some(axes) =
                            t.result.details.get("axes").and_then(|a| a.as_array())
                        {
                            let recs: Vec<String> = axes
                                .iter()
                                .filter_map(|a| a.get("recommended").and_then(|s| s.as_f64()))
                                .map(|s| format!("{:.2}%", s * 100.0))
                                .collect();
                            ui.label(format!("recommended DZ: {}", recs.join("  ")));
                        }
                    }
                    TestKind::Sweep => {
                        if let Some(v) = t
                            .result
                            .details
                            .get("angular_coverage")
                            .and_then(|v| v.as_f64())
                        {
                            ui.label(format!("angular coverage: {:.0}%", v * 100.0));
                        }
                    }
                    TestKind::Buttons => {
                        if let (Some(t_), Some(tt)) = (
                            t.result.details.get("tested_count").and_then(|v| v.as_u64()),
                            t.result.details.get("total_count").and_then(|v| v.as_u64()),
                        ) {
                            ui.label(format!("inputs tested: {t_}/{tt}"));
                        }
                        if let Some(chatty) = t
                            .result
                            .details
                            .get("chatty_inputs")
                            .and_then(|v| v.as_array())
                            .filter(|a| !a.is_empty())
                        {
                            let names: Vec<String> = chatty
                                .iter()
                                .filter_map(|v| v.as_str().map(String::from))
                                .collect();
                            ui.label(
                                egui::RichText::new(format!("chatter: {}", names.join(", ")))
                                    .color(Color32::YELLOW),
                            );
                        }
                    }
                    TestKind::Imu => {
                        if let (Some(g), Some(a)) = (
                            t.result.details.get("worst_gyro_stddev").and_then(|v| v.as_f64()),
                            t.result.details.get("worst_accel_stddev").and_then(|v| v.as_f64()),
                        ) {
                            ui.label(format!("gyro noise {g:.2} dps, accel noise {a:.3} g"));
                        }
                        if let Some(ge) = t
                            .result
                            .details
                            .get("gravity_error")
                            .and_then(|v| v.as_f64())
                        {
                            ui.label(format!("gravity scale error: {:.1}%", ge * 100.0));
                        }
                    }
                    TestKind::Triggers => {
                        if let Some(axes) =
                            t.result.details.get("axes").and_then(|a| a.as_array())
                        {
                            let parts: Vec<String> = axes
                                .iter()
                                .filter_map(|a| {
                                    let n = a.get("name")?.as_str()?;
                                    let c = a.get("coverage")?.as_f64()?;
                                    let d = a.get("dead_bins")?.as_u64()?;
                                    Some(format!("{n}: {:.0}% cov, {d} dead", c * 100.0))
                                })
                                .collect();
                            ui.label(parts.join("  "));
                        }
                    }
                }
            });
            ui.add_space(4.0);
        }
    });

    if let Some(m) = pending_msg {
        app.status_msg = m;
    }

    draw_history(app, ui);
}

/// Persisted history: per-pad health scores plus the recent result list.
fn draw_history(app: &mut CtrlBenchApp, ui: &mut egui::Ui) {
    if app.history.is_empty() {
        return;
    }
    ui.add_space(12.0);
    ui.separator();
    ui.label(egui::RichText::new("History & Health").strong());

    // Per-pad health: aggregate verdicts across all persisted results
    // for each uuid seen in history.
    let mut by_pad: std::collections::BTreeMap<String, (String, u32, u32, u32, u32)> =
        std::collections::BTreeMap::new();
    for r in &app.history {
        let e = by_pad
            .entry(r.pad_uuid.clone())
            .or_insert_with(|| (r.pad_name.clone(), 0, 0, 0, 0));
        match r.verdict {
            crate::tests::Verdict::Pass => e.1 += 1,
            crate::tests::Verdict::Warn => e.2 += 1,
            crate::tests::Verdict::Fail => e.3 += 1,
            crate::tests::Verdict::Incomplete => e.4 += 1,
        }
    }
    if !by_pad.is_empty() {
        egui::Grid::new("health_grid").num_columns(5).show(ui, |ui| {
            for h in ["Pad", "Pass", "Warn", "Fail", "Health"] {
                ui.label(egui::RichText::new(h).strong());
            }
            ui.end_row();
            for (_uuid, (name, p, w, f, _i)) in &by_pad {
                let scored = p + w + f;
                let score = if scored > 0 {
                    (*p as f32 + 0.6 * *w as f32 + 0.2 * *f as f32) / scored as f32 * 100.0
                } else {
                    0.0
                };
                let color = if score >= 80.0 {
                    Color32::LIGHT_GREEN
                } else if score >= 50.0 {
                    Color32::YELLOW
                } else {
                    Color32::LIGHT_RED
                };
                ui.label(name);
                ui.label(p.to_string());
                ui.label(w.to_string());
                ui.label(f.to_string());
                ui.label(
                    egui::RichText::new(format!("{score:.0}%"))
                        .monospace()
                        .color(color),
                );
                ui.end_row();
            }
        });
    }

    ui.add_space(6.0);
    ui.label(
        egui::RichText::new("Recent persisted results (most recent first):")
            .small()
            .color(Color32::GRAY),
    );
    egui::ScrollArea::vertical()
        .max_height(220.0)
        .show(ui, |ui| {
            for r in app.history.iter().rev().take(50) {
                ui.horizontal(|ui| {
                    verdict_badge(ui, r.verdict, false);
                    ui.label(egui::RichText::new(r.kind.label()).strong());
                    ui.label(egui::RichText::new(&r.pad_name).color(Color32::GRAY));
                    ui.label(
                        egui::RichText::new(&r.started_at)
                            .monospace()
                            .small()
                            .color(Color32::GRAY),
                    );
                    ui.label(egui::RichText::new(&r.summary).small().color(Color32::GRAY));
                });
            }
        });
}
