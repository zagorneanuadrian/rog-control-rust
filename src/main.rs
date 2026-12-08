#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod acpi;
mod app;
mod hid;
mod nvml;
mod settings;
mod theme;
mod win32;

use std::fs;
use std::os::windows::process::CommandExt;
use std::process::Command;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let start_hidden = args.iter().any(|a| a == "--tray");
    let preview_mode = args.iter().any(|a| a == "--preview");

    if preview_mode {
        return app::run_app(false, true);
    }

    let existing = win32::get_main_hwnd();
    if !existing.is_null() {
        let _ = fs::write(settings::WAKEUP_SIGNAL_PATH, "wake");
        win32::bring_window_to_front_respecting_pin();
        return Ok(());
    }

    if !acpi::has_admin_acpi_access() {
        let _ = fs::write(settings::WAKEUP_SIGNAL_PATH, "wake");
        let _ = Command::new("schtasks")
            .args(["/run", "/tn", "ROGControl_Admin"])
            .creation_flags(0x08000000)
            .spawn();
        return Ok(());
    }

    app::run_app(start_hidden, false)
}
