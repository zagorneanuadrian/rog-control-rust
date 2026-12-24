#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod acpi;
mod app;
mod daemon;
mod hid;
mod nvml;
mod settings;
mod theme;
mod win32;

use std::os::windows::process::CommandExt;
use std::process::Command;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let is_ui_mode = args.iter().any(|a| a == "--ui");
    let start_hud = args.iter().any(|a| a == "--hud");
    let start_tray_arg = args.iter().any(|a| a == "--tray");

    // MODE 2: On-demand OpenGL/egui UI process (spawned by daemon on ROG Key / Tray click).
    // Exits completely when closed -> frees 100% of OpenGL & NVML RAM!
    if is_ui_mode {
        let Some(_ui_mutex) = win32::try_acquire_named_mutex(win32::UI_MUTEX_NAME) else {
            win32::bring_window_to_front_respecting_pin();
            return Ok(());
        };
        return app::run_ui(start_hud);
    }

    // MODE 1: Pure Win32 Zero-OpenGL Background Daemon (~2-4 MB RAM, 0.0% CPU).
    // If daemon is already running (e.g. user clicked Start Menu shortcut), open/focus the UI!
    let Some(_daemon_mutex) = win32::try_acquire_named_mutex(win32::DAEMON_MUTEX_NAME) else {
        daemon::send_ipc_command("OPEN_UI");
        return Ok(());
    };

    // Ensure elevated admin privileges for full ACPI/PowerCfg/Service control
    if !win32::is_elevated_admin() {
        let _ = Command::new("schtasks")
            .args(["/run", "/tn", "ROGControl_Admin"])
            .creation_flags(0x08000000)
            .spawn();
        return Ok(());
    }

    daemon::run_daemon(start_tray_arg);
    Ok(())
}
