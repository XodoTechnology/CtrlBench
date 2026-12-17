//! Compare page: pick two persisted test results and diff their key
//! metrics side by side.

use crate::app::CtrlBenchApp;
use crate::tests::{TestKind, TestResult, Verdict};
use crate::ui::widgets::verdict_badge;
use eframe::egui::{self, Color32};

fn result_label(r: &TestResult) -> String {
    format!(
        "{} | {} | {} | {}",
        r.kind.label(),
        r.pad_name,
        r.started_at,
        verdict_str(r.verdict)
    )
}

fn verdict_str(v: Verdict) -> &'static str {
    match v {
        Verdict::Pass => "PASS",
        Verdict::Warn => "WARN",
        Verdict::Fail => "FAIL",
        Verdict::Incomplete => "INCOMPLETE",
    }
}

/// Key metrics pulled out of a result's details JSON, per kind.
fn metrics(r: &TestResult) -> Vec<(String, String)> {
    let d = &r.details;
    let f = |path: &[&str]| -> Option<f64> {
        let mut v = d;
        for k in path {
            v = v.get(*k)?;
        }
        v.as_f64()
    };
    match r.kind {
        TestKind::Drift => {
            let worst = d
                .get("axes")
                .and_then(|a| a.as_array())
                .and_then(|axes| {
                    axes.iter()
                        .filter_map(|a| a.get("score").and_then(|s| s.as_f64()))
                        .fold(None::<f64>, |m, s| Some(m.map_or(s, |m| m.max(s))))
                });
            vec![
                ("worst drift score".into(), pct(worst)),
                ("samples".into(), r.samples.to_string()),
            ]
        }
        TestKind::Deadzone => {
            let max_rec = d
                .get("axes")
                .and_then(|a| a.as_array())
                .and_then(|axes| {
                    axes.iter()
                        .filter_map(|a| a.get("recommended").and_then(|s| s.as_f64()))
                        .fold(None::<f64>, |m, s| Some(m.map_or(s, |m| m.max(s))))
                });
            vec![
                ("max recommended DZ".into(), pct(max_rec)),
                ("samples".into(), r.samples.to_string()),
            ]
        }
        TestKind::Sweep => vec![
            ("angular coverage".into(), pct(f(&["angular_coverage"]))),
            ("largest gap".into(), f(&["largest_gap_deg"]).map(|v| format!("{v:.0} deg")).unwrap_or_else(|| "-".into())),
            ("roughness".into(), f(&["roughness"]).map(|v| format!("{v:.4}")).unwrap_or_else(|| "-".into())),
        ],
        TestKind::Buttons => {
            let tested = d.get("tested_count").and_then(|v| v.as_u64());
            let total = d.get("total_count").and_then(|v| v.as_u64());
            let chatty = d
                .get("chatty_inputs")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            vec![
                (
                    "inputs tested".into(),
                    match (tested, total) {
                        (Some(t), Some(tt)) => format!("{t}/{tt}"),
                        _ => "-".into(),
                    },
                ),
                ("chatty inputs".into(), chatty.to_string()),
            ]
        }
        TestKind::Imu => vec![
            (
                "worst gyro stddev".into(),
                f(&["worst_gyro_stddev"]).map(|v| format!("{v:.2} dps")).unwrap_or_else(|| "-".into()),
            ),
            (
                "gravity error".into(),
                f(&["gravity_error"]).map(|v| pct(Some(v))).unwrap_or_else(|| "-".into()),
            ),
            ("samples".into(), r.samples.to_string()),
        ],
        TestKind::Triggers => {
            let cov = d
                .get("axes")
                .and_then(|a| a.as_array())
                .and_then(|axes| {
                    axes.iter()
                        .filter_map(|a| a.get("coverage").and_then(|s| s.as_f64()))
                        .fold(None::<f64>, |m, s| Some(m.map_or(s, |m| m.min(s))))
                });
            vec![
                ("worst coverage".into(), pct(cov)),
                ("samples".into(), r.samples.to_string()),
            ]
        }
    }
}

fn pct(v: Option<f64>) -> String {
    v.map(|x| format!("{:.1}%", x * 100.0)).unwrap_or_else(|| "-".into())
}

fn picker(
    app: &mut CtrlBenchApp,
    ui: &mut egui::Ui,
    which: usize,
) {
    let selected = if which == 0 {
        app.compare_a.clone()
    } else {
        app.compare_b.clone()
    };
    let mut new_sel = selected.clone();
    egui::ComboBox::from_id_salt(("cmp", which))
        .selected_text(
            selected
                .as_ref()
                .map(result_label)
                .unwrap_or_else(|| "pick a result...".into()),
        )
        .show_ui(ui, |ui| {
            for r in app.history.iter().rev().take(200) {
                let is_sel = selected.as_ref().map(|s| {
                    s.kind == r.kind
                        && s.pad_uuid == r.pad_uuid
                        && s.started_at == r.started_at
                        && s.summary == r.summary
                });
                if ui
                    .selectable_label(is_sel.unwrap_or(false), result_label(r))
                    .clicked()
                {
                    new_sel = Some(r.clone());
                }
            }
        });
    if which == 0 {
        app.compare_a = new_sel;
    } else {
        app.compare_b = new_sel;
    }
}

fn draw_side(ui: &mut egui::Ui, r: Option<&TestResult>) {
    ui.vertical(|ui| {
        let Some(r) = r else {
            ui.label(egui::RichText::new("no result selected").color(Color32::GRAY));
            return;
        };
        ui.horizontal(|ui| {
            verdict_badge(ui, r.verdict, false);
            ui.label(egui::RichText::new(r.kind.label()).strong());
        });
        ui.label(egui::RichText::new(&r.pad_name).color(Color32::GRAY));
        ui.label(egui::RichText::new(&r.summary));
        ui.label(
            egui::RichText::new(format!(
                "{} | {:.0}s | {} samples",
                r.started_at, r.duration_secs, r.samples
            ))
            .small()
            .color(Color32::GRAY),
        );
        ui.add_space(4.0);
        egui::Grid::new(ui.scope_id().with("m")).num_columns(2).show(ui, |ui| {
            for (k, v) in metrics(r) {
                ui.label(egui::RichText::new(k).color(Color32::GRAY));
                ui.label(egui::RichText::new(v).monospace());
                ui.end_row();
            }
        });
    });
}

pub fn draw(app: &mut CtrlBenchApp, ui: &mut egui::Ui) {
    ui.label(egui::RichText::new("Compare Results").heading());
    if app.history.is_empty() {
        ui.label("No persisted results yet. Finish a test and it lands here.");
        return;
    }
    ui.horizontal(|ui| {
        ui.label("A:");
        picker(app, ui, 0);
        ui.label("B:");
        picker(app, ui, 1);
    });
    ui.add_space(8.0);
    ui.columns(2, |cols| {
        draw_side(&mut cols[0], app.compare_a.as_ref());
        draw_side(&mut cols[1], app.compare_b.as_ref());
    });
}
