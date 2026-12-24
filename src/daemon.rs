use crate::acpi::{
    self, CURVE_TEMPS, DEV_BATTERY_LIMIT, DEV_CPU_FAN_CURVE, DEV_CPU_TEMP, DEV_GPU_ECO,
    DEV_GPU_FAN_CURVE, DEV_PERF_MODE,
};
use crate::hid::{
    aura_mode_name, spawn_daemon_hid_engine, HidCommand, HidSharedView, AURA_MODE_COUNT,
};
use crate::settings::{AppSettings, DAEMON_CMD_PATH};
use crate::win32::{
    self, create_named_event, get_display_refresh_rates, get_idle_ms,
    kill_armoury_crate_bloatware_if_needed, query_ac_online_fast, remove_tray_icon,
    run_tray_and_osd_message_loop, set_display_refresh_rate, show_screen_osd_popup,
    signal_named_event, wait_named_event, EV_DAEMON_CMD, EV_UI_CLOSE, EV_UI_HUD_TOGGLE,
    EV_UI_SYNC, SHOW_OSD_ENABLED,
};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct DaemonRuntime {
    auto_power_switch: bool,
    idle_kbd_off_mins: u32,
    kbd_turned_off_by_idle: bool,
    trip_mode_100: bool,
    saved_limit_before_trip: u32,
    fan_mode: u8,
    manual_cpu_pct: u8,
    manual_gpu_pct: u8,
    thermal_override: bool,
    max_hz: u32,
}

static UI_SPAWN_LOCK: AtomicBool = AtomicBool::new(false);

/// Check if the on-demand `--ui` window process is currently running.
fn is_ui_open() -> bool {
    !win32::get_main_hwnd().is_null()
}

fn spawn_ui_process(start_hud: bool) {
    if UI_SPAWN_LOCK.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut cmd = Command::new(exe);
        cmd.arg("--ui");
        if start_hud {
            cmd.arg("--hud");
        }
        let _ = cmd.creation_flags(0x08000000).spawn();
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(450));
        UI_SPAWN_LOCK.store(false, Ordering::SeqCst);
    });
}

fn toggle_ui_process() {
    if signal_named_event(EV_UI_CLOSE) {
        // UI process received EV_UI_CLOSE and will exit cleanly, freeing 100% OpenGL/NVML RAM!
    } else if !is_ui_open() {
        spawn_ui_process(false);
    }
}

fn open_or_focus_ui() {
    if is_ui_open() {
        win32::bring_window_to_front_respecting_pin();
    } else {
        spawn_ui_process(false);
    }
}

fn toggle_hud_process() {
    if signal_named_event(EV_UI_HUD_TOGGLE) {
        // Existing UI toggled Mini-HUD live
    } else {
        spawn_ui_process(true);
    }
}

/// Send an IPC command from the on-demand `--ui` process to the running pure-Win32 daemon.
/// Appends atomically so rapid back-to-back commands (e.g. AURA + OSD) never overwrite each other.
pub fn send_ipc_command(cmd_line: &str) {
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(DAEMON_CMD_PATH)
    {
        let _ = writeln!(f, "{}", cmd_line);
    }
    let _ = signal_named_event(EV_DAEMON_CMD);
}

/// Entry point for the Pure Win32 Zero-OpenGL Background Daemon (~2-4 MB RAM, 0.0% CPU).
pub fn run_daemon(start_tray_arg: bool) {
    let mut settings = AppSettings::load();
    SHOW_OSD_ENABLED.store(settings.show_osd, Ordering::SeqCst);

    if settings.auto_kill_ac {
        kill_armoury_crate_bloatware_if_needed(false);
    }

    // Apply saved hardware state cleanly on boot
    let _ = acpi::acpi_set(DEV_BATTERY_LIMIT, settings.battery_limit);
    let perf_mode = match acpi::get_perf_mode() {
        Some(hw) => hw,
        None => settings.perf_mode.min(2),
    };
    settings.perf_mode = perf_mode;
    let _ = acpi::acpi_set(DEV_PERF_MODE, perf_mode);
    if acpi::supports_cpu_ppt() && settings.ppt_enabled {
        let _ = acpi::set_cpu_ppt(settings.ppt_spl_w, settings.ppt_sppt_w);
    }

    let (_, max_hz) = get_display_refresh_rates();

    let shared_hid = Arc::new(Mutex::new(HidSharedView {
        kbd_level: settings.kbd_level,
        aura_mode: settings.aura_mode,
        aura_speed: settings.aura_speed,
        rgb_color: settings.rgb_color,
        rgb_color2: settings.rgb_color2,
        kbd_zone_enabled: settings.kbd_zone_enabled,
        lightbar_enabled: settings.lightbar_enabled,
        aura_boot_sleep: settings.aura_boot_sleep,
        perf_mode,
        fan_mode: 0,
        last_hid_code: 0,
        hid_status: "Initializing HID...".into(),
    }));

    let runtime = Arc::new(Mutex::new(DaemonRuntime {
        auto_power_switch: settings.auto_power_switch,
        idle_kbd_off_mins: settings.idle_kbd_off_mins,
        kbd_turned_off_by_idle: false,
        trip_mode_100: false,
        saved_limit_before_trip: settings.battery_limit,
        fan_mode: 0,
        manual_cpu_pct: settings.manual_cpu_pct,
        manual_gpu_pct: settings.manual_gpu_pct,
        thermal_override: false,
        max_hz,
    }));

    // Start 100% event-driven zero-polling HID + Registry watcher engine
    let hid_tx = spawn_daemon_hid_engine(Arc::clone(&shared_hid), || {
        toggle_ui_process();
    });

    // Thread 1: Zero-CPU blocking IPC command listener (wakes only when --ui sends a command!)
    {
        let shared_ipc = Arc::clone(&shared_hid);
        let rt_ipc = Arc::clone(&runtime);
        let tx_ipc = hid_tx.clone();
        std::thread::spawn(move || {
            let Some(ev) = create_named_event(EV_DAEMON_CMD) else {
                return;
            };
            loop {
                if !wait_named_event(ev, 0xFFFF_FFFF) {
                    break;
                }
                let proc_path = format!("{}.proc", DAEMON_CMD_PATH);
                if fs::rename(DAEMON_CMD_PATH, &proc_path).is_ok() {
                    let raw = fs::read_to_string(&proc_path).unwrap_or_default();
                    let _ = fs::remove_file(&proc_path);
                    for line in raw.lines() {
                        let line = line.trim();
                        if line.is_empty() {
                            continue;
                        }
                        handle_ipc_line(line, &shared_ipc, &rt_ipc, &tx_ipc);
                    }
                }
            }
        });
    }

    // Thread 2: Ultra-lightweight background automation (AC/Battery auto-switch, Idle Kbd Off, Manual Fan safety)
    // ZERO OpenGL, ZERO NVML -> ~0.00% CPU!
    {
        let shared_auto = Arc::clone(&shared_hid);
        let rt_auto = Arc::clone(&runtime);
        let tx_auto = hid_tx.clone();
        std::thread::spawn(move || {
            let mut last_ac: Option<bool> = None;
            loop {
                let (
                    auto_switch,
                    idle_mins,
                    kbd_off_idle,
                    trip_100,
                    saved_limit,
                    fan_mode,
                    man_cpu,
                    man_gpu,
                    mut thermal_override,
                    max_hz_val,
                ) = {
                    let r = rt_auto.lock().unwrap();
                    (
                        r.auto_power_switch,
                        r.idle_kbd_off_mins,
                        r.kbd_turned_off_by_idle,
                        r.trip_mode_100,
                        r.saved_limit_before_trip,
                        r.fan_mode,
                        r.manual_cpu_pct,
                        r.manual_gpu_pct,
                        r.thermal_override,
                        r.max_hz,
                    )
                };

                // 1. AC / Battery auto-switch & Trip Mode 100% auto-restore
                let ac_online = query_ac_online_fast();
                if let Some(prev) = last_ac {
                    if prev != ac_online {
                        if !ac_online && trip_100 {
                            let _ = acpi::acpi_set(DEV_BATTERY_LIMIT, saved_limit);
                            if let Ok(mut r) = rt_auto.lock() {
                                r.trip_mode_100 = false;
                            }
                            let mut cfg = AppSettings::load();
                            cfg.battery_limit = saved_limit;
                            cfg.save();
                            let _ = signal_named_event(EV_UI_SYNC);
                        }
                        if auto_switch {
                            if ac_online {
                                let _ = acpi::acpi_set(DEV_PERF_MODE, 0);
                                let _ = set_display_refresh_rate(max_hz_val);
                                if let Ok(mut hs) = shared_auto.lock() {
                                    hs.perf_mode = 0;
                                    hs.fan_mode = 0;
                                }
                                if let Ok(mut r) = rt_auto.lock() {
                                    r.fan_mode = 0;
                                    r.thermal_override = false;
                                }
                                let mut cfg = AppSettings::load();
                                cfg.perf_mode = 0;
                                cfg.fan_mode = 0;
                                cfg.save();
                                show_screen_osd_popup("AC Connected: Performance Mode");
                            } else {
                                let _ = acpi::acpi_set(DEV_PERF_MODE, 2);
                                let _ = set_display_refresh_rate(60);
                                if let Ok(mut hs) = shared_auto.lock() {
                                    hs.perf_mode = 2;
                                    hs.fan_mode = 0;
                                }
                                if let Ok(mut r) = rt_auto.lock() {
                                    r.fan_mode = 0;
                                    r.thermal_override = false;
                                }
                                let mut cfg = AppSettings::load();
                                cfg.perf_mode = 2;
                                cfg.fan_mode = 0;
                                cfg.save();
                                show_screen_osd_popup("On Battery: Silent 60 Hz");
                            }
                            let _ = signal_named_event(EV_UI_SYNC);
                        }
                    }
                }
                last_ac = Some(ac_online);

                // 2. Idle Keyboard Backlight Auto-Off
                let cur_kbd = shared_auto.lock().map(|h| h.kbd_level).unwrap_or(0);
                if idle_mins > 0 && cur_kbd > 0 {
                    if let Some(idle_ms) = get_idle_ms() {
                        let threshold_ms = idle_mins.saturating_mul(60_000);
                        if idle_ms >= threshold_ms && !kbd_off_idle {
                            if let Ok(mut r) = rt_auto.lock() {
                                r.kbd_turned_off_by_idle = true;
                            }
                            let _ = tx_auto.send(HidCommand::SetBrightness(0));
                        } else if idle_ms < 2500 && kbd_off_idle {
                            if let Ok(mut r) = rt_auto.lock() {
                                r.kbd_turned_off_by_idle = false;
                            }
                            let _ = tx_auto.send(HidCommand::SetBrightness(cur_kbd));
                        }
                    }
                } else if kbd_off_idle {
                    if let Ok(mut r) = rt_auto.lock() {
                        r.kbd_turned_off_by_idle = false;
                    }
                    let _ = tx_auto.send(HidCommand::SetBrightness(cur_kbd));
                }

                // 3. Lightweight thermal safety guard if user left Manual Fan Speed enabled
                if fan_mode == 1 {
                    let cpu_t = acpi::acpi_get_sensor(DEV_CPU_TEMP).unwrap_or(0);
                    if cpu_t >= 78 {
                        let safe_c = man_cpu.max(85);
                        let safe_g = man_gpu.max(85);
                        let _ =
                            acpi::acpi_set_fan_curve(DEV_CPU_FAN_CURVE, &CURVE_TEMPS, &[safe_c; 8]);
                        let _ =
                            acpi::acpi_set_fan_curve(DEV_GPU_FAN_CURVE, &CURVE_TEMPS, &[safe_g; 8]);
                        thermal_override = true;
                    } else if thermal_override && cpu_t <= 72 {
                        let _ = acpi::acpi_set_fan_curve(
                            DEV_CPU_FAN_CURVE,
                            &CURVE_TEMPS,
                            &[man_cpu; 8],
                        );
                        let _ = acpi::acpi_set_fan_curve(
                            DEV_GPU_FAN_CURVE,
                            &CURVE_TEMPS,
                            &[man_gpu; 8],
                        );
                        thermal_override = false;
                    }
                    if let Ok(mut r) = rt_auto.lock() {
                        r.thermal_override = thermal_override;
                    }
                }

                std::thread::sleep(Duration::from_millis(2500));
            }
        });
    }

    // Open UI window on startup ONLY if user did not enable "Minimize to Tray on Launch" (and no --tray flag)
    if !start_tray_arg && !settings.start_minimized {
        spawn_ui_process(false);
    }

    // Run pure Win32 Tray + OSD + Global Hotkeys message loop on main daemon thread (0% CPU!)
    let shared_tray = Arc::clone(&shared_hid);
    let rt_tray = Arc::clone(&runtime);
    let tx_tray = hid_tx.clone();
    run_tray_and_osd_message_loop(move |cmd| match cmd {
        1 => toggle_ui_process(),
        2 => toggle_hud_process(),
        10 | 11 | 12 => {
            let mode = match cmd {
                10 => 2u32, // Silent
                12 => 1,    // Turbo
                _ => 0,     // Performance
            };
            let _ = acpi::acpi_set(DEV_PERF_MODE, mode);
            if let Ok(mut hs) = shared_tray.lock() {
                hs.perf_mode = mode;
                hs.fan_mode = 0;
            }
            if let Ok(mut r) = rt_tray.lock() {
                r.fan_mode = 0;
                r.thermal_override = false;
            }
            let mut cfg = AppSettings::load();
            cfg.perf_mode = mode;
            cfg.fan_mode = 0;
            cfg.save();
            let name = match mode {
                2 => "Silent",
                1 => "Turbo",
                _ => "Performance",
            };
            show_screen_osd_popup(&format!("Profile: {}", name));
            let _ = signal_named_event(EV_UI_SYNC);
        }
        20 | 21 => {
            let target = if cmd == 20 { 1u32 } else { 0u32 };
            std::thread::spawn(move || {
                // If switching to Eco while --ui is open, close --ui briefly so NVML releases the dGPU
                let was_open = if target == 1 {
                    signal_named_event(EV_UI_CLOSE)
                } else {
                    false
                };
                if was_open {
                    std::thread::sleep(Duration::from_millis(220));
                }
                let _ = acpi::acpi_set(DEV_GPU_ECO, target);
                show_screen_osd_popup(if target == 1 {
                    "GPU Mode: Eco (dGPU Off)"
                } else {
                    "GPU Mode: Standard (NVIDIA On)"
                });
                let _ = signal_named_event(EV_UI_SYNC);
            });
        }
        30 => {
            if set_display_refresh_rate(60).is_ok() {
                show_screen_osd_popup("Display: 60 Hz");
                let _ = signal_named_event(EV_UI_SYNC);
            }
        }
        31 => {
            let max_hz_val = rt_tray.lock().map(|r| r.max_hz).unwrap_or(144);
            if let Ok(hz) = set_display_refresh_rate(max_hz_val) {
                show_screen_osd_popup(&format!("Display: {} Hz", hz));
                let _ = signal_named_event(EV_UI_SYNC);
            }
        }
        103 => {
            // Ctrl+Shift+F4 Aura cycle
            let (new_mode, rgb, rgb2, spd, wake_br) = {
                let mut s = shared_tray.lock().unwrap();
                s.aura_mode = (s.aura_mode + 1) % AURA_MODE_COUNT;
                let wake = if s.kbd_level == 0 {
                    s.kbd_level = 2;
                    Some(2)
                } else {
                    None
                };
                (s.aura_mode, s.rgb_color, s.rgb_color2, s.aura_speed, wake)
            };
            let _ = tx_tray.send(HidCommand::SetAura {
                mode: new_mode,
                r: rgb[0],
                g: rgb[1],
                b: rgb[2],
                r2: rgb2[0],
                g2: rgb2[1],
                b2: rgb2[2],
                speed: spd,
                wake_brightness: wake_br,
            });
            let mut cfg = AppSettings::load();
            cfg.aura_mode = new_mode;
            if let Some(w) = wake_br {
                cfg.kbd_level = w;
            }
            cfg.save();
            show_screen_osd_popup(&format!("Aura Mode: {}", aura_mode_name(new_mode)));
            let _ = signal_named_event(EV_UI_SYNC);
        }
        104 => {
            // Ctrl+Shift+F5 Profile cycle
            let cur = shared_tray.lock().map(|s| s.perf_mode).unwrap_or(0);
            let next = match cur {
                2 => 0,
                0 => 1,
                _ => 2,
            };
            let _ = acpi::acpi_set(DEV_PERF_MODE, next);
            if let Ok(mut hs) = shared_tray.lock() {
                hs.perf_mode = next;
                hs.fan_mode = 0;
            }
            if let Ok(mut r) = rt_tray.lock() {
                r.fan_mode = 0;
            }
            let mut cfg = AppSettings::load();
            cfg.perf_mode = next;
            cfg.fan_mode = 0;
            cfg.save();
            let name = match next {
                2 => "Silent",
                1 => "Turbo",
                _ => "Performance",
            };
            show_screen_osd_popup(&format!("Profile: {}", name));
            let _ = signal_named_event(EV_UI_SYNC);
        }
        99 => {
            let _ = signal_named_event(EV_UI_CLOSE);
            remove_tray_icon();
            std::process::exit(0);
        }
        _ => {}
    });
}

fn handle_ipc_line(
    line: &str,
    shared_hid: &Arc<Mutex<HidSharedView>>,
    runtime: &Arc<Mutex<DaemonRuntime>>,
    hid_tx: &Sender<HidCommand>,
) {
    if line == "OPEN_UI" {
        open_or_focus_ui();
        return;
    }
    if line == "TOGGLE_UI" {
        toggle_ui_process();
        return;
    }
    if let Some(msg) = line.strip_prefix("OSD:") {
        show_screen_osd_popup(msg);
        return;
    }
    if line == "WAKE_RESET" {
        let _ = hid_tx.send(HidCommand::WakeAndReset);
        return;
    }
    if line == "REINIT" {
        let _ = hid_tx.send(HidCommand::ReInit);
        return;
    }
    if let Some(rest) = line.strip_prefix("BRIGHTNESS:") {
        if let Ok(lvl) = rest.parse::<u8>() {
            let lvl = lvl.min(3);
            if let Ok(mut hs) = shared_hid.lock() {
                hs.kbd_level = lvl;
            }
            if let Ok(mut r) = runtime.lock() {
                r.kbd_turned_off_by_idle = false;
            }
            let _ = hid_tx.send(HidCommand::SetBrightness(lvl));
        }
        return;
    }
    if let Some(rest) = line.strip_prefix("TRIP:") {
        if let Some((on_s, lim_s)) = rest.split_once(':') {
            if let Ok(mut r) = runtime.lock() {
                r.trip_mode_100 = on_s == "1";
                if let Ok(lim) = lim_s.parse::<u32>() {
                    r.saved_limit_before_trip = lim.clamp(40, 100);
                }
            }
        }
        return;
    }

    // For RELOAD / AURA / POWER, read latest AppSettings cleanly from disk
    let cfg = AppSettings::load();
    SHOW_OSD_ENABLED.store(cfg.show_osd, Ordering::SeqCst);
    if let Ok(mut r) = runtime.lock() {
        r.auto_power_switch = cfg.auto_power_switch;
        r.idle_kbd_off_mins = cfg.idle_kbd_off_mins;
        r.fan_mode = cfg.fan_mode;
        r.manual_cpu_pct = cfg.manual_cpu_pct;
        r.manual_gpu_pct = cfg.manual_gpu_pct;
    }
    if let Ok(mut hs) = shared_hid.lock() {
        hs.kbd_level = cfg.kbd_level;
        hs.aura_mode = cfg.aura_mode;
        hs.aura_speed = cfg.aura_speed;
        hs.rgb_color = cfg.rgb_color;
        hs.rgb_color2 = cfg.rgb_color2;
        hs.kbd_zone_enabled = cfg.kbd_zone_enabled;
        hs.lightbar_enabled = cfg.lightbar_enabled;
        hs.aura_boot_sleep = cfg.aura_boot_sleep;
        hs.perf_mode = cfg.perf_mode;
        hs.fan_mode = cfg.fan_mode;
    }

    if let Some(wake_str) = line.strip_prefix("AURA:") {
        let wake_br = wake_str.parse::<u8>().ok();
        let _ = hid_tx.send(HidCommand::SetAura {
            mode: cfg.aura_mode,
            r: cfg.rgb_color[0],
            g: cfg.rgb_color[1],
            b: cfg.rgb_color[2],
            r2: cfg.rgb_color2[0],
            g2: cfg.rgb_color2[1],
            b2: cfg.rgb_color2[2],
            speed: cfg.aura_speed,
            wake_brightness: wake_br,
        });
    } else if line == "POWER" {
        let _ = hid_tx.send(HidCommand::SetAuraPower {
            kbd_awake: cfg.kbd_zone_enabled,
            lightbar_awake: cfg.lightbar_enabled,
            boot_sleep: cfg.aura_boot_sleep,
        });
    }
}
