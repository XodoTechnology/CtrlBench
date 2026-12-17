// GUI app: no console window on Windows (cmd would otherwise sit
// behind the window). --selftest still works from a terminal since
// stdout/stderr are inherited when launched from one.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app;
mod hid;
mod model;
mod monitor;
mod settings;
mod tests;
mod ui;

use app::{CtrlBenchApp, Page};
use eframe::egui;

fn main() -> eframe::Result<()> {
    if std::env::args().any(|a| a == "--selftest") {
        return selftest();
    }

    let monitor = monitor::Monitor::start();
    let shared = monitor.shared.clone();
    let hid = hid::HidManager::start(shared.clone());

    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
        .expect("embedded app icon must be a valid PNG");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("CtrlBench - Controller Test Suite")
            .with_icon(icon)
            .with_inner_size([980.0, 680.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };

    eframe::run_native(
        "CtrlBench",
        options,
        Box::new(move |cc| Ok(Box::new(CtrlBenchApp::new(monitor, hid, shared, cc)))),
    )
}

/// Windows GUI-subsystem builds have no console, so --selftest would
/// print into the void. Borrow the launching terminal's console (or
/// allocate a fresh one) and point the std handles at CONOUT$ so the
/// report is actually visible.
#[cfg(target_os = "windows")]
fn attach_console() {
    use std::ptr;
    use windows_sys::Win32::Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, OPEN_EXISTING};
    use windows_sys::Win32::System::Console::{
        AllocConsole, AttachConsole, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE,
        STD_OUTPUT_HANDLE,
    };

    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 && AllocConsole() == 0 {
            return;
        }
        let conout: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
        let h = CreateFileW(
            conout.as_ptr(),
            GENERIC_WRITE,
            0,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        );
        if h != INVALID_HANDLE_VALUE {
            SetStdHandle(STD_OUTPUT_HANDLE, h);
            SetStdHandle(STD_ERROR_HANDLE, h);
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn attach_console() {}

/// Headless smoke test: run the monitor for a few seconds and print what
/// it sees. Useful for CI and for verifying controller detection without
/// a display.
fn selftest() -> eframe::Result<()> {
    attach_console();
    let monitor = monitor::Monitor::start();
    let shared = monitor.shared.clone();
    let _hid = hid::HidManager::start(shared.clone());

    println!("selftest: listening for controllers for 8 seconds...");
    std::thread::sleep(std::time::Duration::from_secs(8));

    let s = shared.lock().unwrap();
    if s.pads.is_empty() {
        println!("selftest: no controllers detected");
        return Ok(());
    }
    for p in &s.pads {
        println!(
            "pad: {} uuid={} vid={:?} pid={:?} axes={} buttons={} hist={} latest={:?}",
            p.info.name,
            p.info.uuid,
            p.info.vendor_id,
            p.info.product_id,
            p.info.axes_count,
            p.info.buttons_count,
            p.history.len(),
            p.latest.map(|f| (f.axes, f.buttons.iter().filter(|&&b| b).count())),
        );
        // Per-axis stats over the whole capture: exposes frozen or
        // offset axes that a single `latest` snapshot would hide.
        const NAMES: [&str; 6] = ["LSX", "LSY", "RSX", "RSY", "LT", "RT"];
        for (i, name) in NAMES.iter().enumerate() {
            let vals: Vec<f32> = p
                .history
                .iter()
                .map(|f| f.axes[i])
                .filter(|v| v.is_finite())
                .collect();
            if vals.is_empty() {
                continue;
            }
            let n = vals.len() as f32;
            let mean = vals.iter().sum::<f32>() / n;
            let min = vals.iter().fold(f32::INFINITY, |a, &b| a.min(b));
            let max = vals.iter().fold(f32::NEG_INFINITY, |a, &b| a.max(b));
            let var = vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n;
            println!(
                "  axis {name}: mean={mean:+.3} min={min:+.3} max={max:+.3} std={:.4} n={}",
                var.sqrt(),
                vals.len()
            );
        }
        if let Some(h) = &p.hid {
            println!(
                "  hid: profile={:?} bus={:?} path={:?} batt={:?} fw={:?} err={:?}",
                h.profile, h.bus, h.path, h.battery, h.firmware, h.error
            );
        } else {
            println!("  hid: none");
        }
        match &p.caps {
            Some(c) => {
                let nb = c.buttons.iter().filter(|&&b| b).count();
                println!(
                    "  caps: {}/{} buttons, analog triggers={:?}",
                    nb,
                    model::BUTTON_COUNT,
                    c.triggers
                );
            }
            None => println!("  caps: unknown (assuming full layout)"),
        }
    }
    let hid_devs = s.hid_devices.clone();
    drop(s);
    println!("enumerated HID devices: {}", hid_devs.len());
    for d in &hid_devs {
        println!(
            "  {:04x}:{:04x} usage={:04x}/{:04x} if{} bus={} prod={:?} serial={:?} path={}",
            d.vendor_id,
            d.product_id,
            d.usage_page,
            d.usage,
            d.interface_number,
            d.bus,
            d.product,
            d.serial,
            d.path
        );
    }
    Ok(())
}

impl CtrlBenchApp {
    fn draw_ui(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("CtrlBench").heading().strong());
                ui.separator();

                // Pad selector.
                let views = self.pad_views_ui();
                if views.is_empty() {
                    ui.label(
                        egui::RichText::new("no controller")
                            .color(egui::Color32::LIGHT_RED),
                    );
                } else {
                    for (i, v) in views.iter().enumerate() {
                        let selected = self
                            .selected_uuid
                            .as_ref()
                            .map(|s| s == &v.uuid)
                            .unwrap_or(i == 0);
                        if ui
                            .selectable_label(selected, v.info.name.as_str())
                            .clicked()
                        {
                            self.selected_uuid = Some(v.uuid.clone());
                        }
                    }
                }

                ui.separator();
                ui.label(
                    egui::RichText::new(self.status())
                        .small()
                        .color(egui::Color32::GRAY),
                );
            });
        });

        egui::Panel::left("nav")
            .resizable(false)
            .exact_size(150.0)
            .show(ui, |ui| {
                ui.add_space(8.0);
                for page in Page::ALL {
                    let selected = self.page == page;
                    if ui.selectable_label(selected, page.label()).clicked() {
                        self.page = page;
                    }
                }
            });

        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(10.0);
            match self.page {
                Page::Dashboard => ui::dashboard::draw(self, ui),
                Page::Drift => ui::tests::draw_drift(self, ui),
                Page::Deadzone => ui::tests::draw_deadzone(self, ui),
                Page::Sweep => ui::tests::draw_sweep(self, ui),
                Page::Buttons => ui::tests::draw_buttons(self, ui),
                Page::Imu => ui::tests::draw_imu(self, ui),
                Page::Triggers => ui::tests::draw_triggers(self, ui),
                Page::Rumble => ui::rumble::draw(self, ui),
                Page::Compare => ui::compare::draw(self, ui),
                Page::DeviceInfo => ui::info::draw(self, ui),
                Page::Raw => ui::raw::draw(self, ui),
                Page::Results => ui::results::draw(self, ui),
            }
        });
    }
}

impl eframe::App for CtrlBenchApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw_ui(ui);
    }
}
