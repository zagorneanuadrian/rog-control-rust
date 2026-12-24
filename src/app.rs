use crate::acpi::{
    self, CURVE_TEMPS, DEV_BATTERY_LIMIT, DEV_CPU_FAN_CURVE, DEV_CPU_FAN_RPM, DEV_CPU_TEMP,
    DEV_GPU_ECO, DEV_GPU_FAN_CURVE, DEV_GPU_FAN_RPM, DEV_GPU_TEMP, DEV_PERF_MODE,
};
use crate::daemon;
use crate::hid::{aura_mode_name, kbd_level_name, COLOR_PRESETS};
use crate::nvml::NvmlReader;
use crate::settings::{AppSettings, APP_VERSION, DAEMON_STATE_PATH};
use crate::theme::{
    apply_egui_theme, badge_pill, circular_gauge_card, clickable_mode_tile, draw_card,
    draw_card_compact, draw_thermal_chart, get_palette_for_layout, power_draw_color,
    section_header, slim_progress_bar, temp_color, toggle_switch, ThemePalette,
};
use crate::win32::{
    self, apply_dwm_dark_titlebar, apply_topmost_state, check_github_update, close_egui_viewport,
    close_handle_raw, create_named_event, download_and_install_github_update, format_duration_hm,
    get_display_refresh_rates, get_main_hwnd, get_windows_dynamic_lighting,
    is_start_with_windows_enabled, kill_armoury_crate_bloatware_if_needed, query_battery,
    query_memory, query_system_static_info_fast, request_ui_paint, set_cpu_turbo_boost,
    set_display_refresh_rate, set_egui_context, set_start_with_windows,
    set_windows_dynamic_lighting, wait_named_event, CpuUsageSampler, GitHubReleaseInfo,
    EV_UI_CLOSE, EV_UI_HUD_TOGGLE, EV_UI_SYNC, PIN_ALWAYS_ON_TOP, SHOW_OSD_ENABLED,
};
use eframe::egui;
use std::collections::VecDeque;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
pub struct HardwareStats {
    pub cpu_temp: u32,
    pub gpu_temp: u32,
    pub cpu_fan_rpm: u32,
    pub gpu_fan_rpm: u32,
    pub cpu_usage: f32,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub ram_load_pct: u32,
    pub ac_online: bool,
    pub battery_pct: u8,
    pub battery_rate_w: f32,
    pub battery_remaining_wh: f32,
    pub battery_full_wh: f32,
    pub battery_design_wh: f32,
    pub battery_health_pct: f32,
    pub battery_est_secs: Option<u32>,
    pub gpu_power_w: f32,
    pub gpu_util_pct: u32,
    pub cpu_history: VecDeque<f32>,
    pub gpu_history: VecDeque<f32>,
}

#[derive(PartialEq, Clone, Copy)]
enum ViewPage {
    Dashboard,
    Cooling,
    Lighting,
    Settings,
}

#[derive(PartialEq, Clone, Copy)]
enum CurveTarget {
    Cpu,
    Gpu,
}

#[derive(Clone)]
enum UpdateState {
    Idle,
    Checking,
    UpToDate(String),
    Available(GitHubReleaseInfo),
    Installing(String),
    Error(String),
}

struct SharedUiState {
    gpu_eco: u32,
    gpu_switching: bool,
    status_msg: String,
    stats: HardwareStats,
    current_hz: u32,
    max_hz: u32,
    trip_mode_100: bool,
    saved_limit_before_trip: u32,
    laptop_model: String,
    hid_status: String,
    last_hid_code: u8,
    update_state: UpdateState,
}

pub struct RogApp {
    page: ViewPage,
    curve_target: CurveTarget,
    shared: Arc<Mutex<SharedUiState>>,
    nvml: Arc<Mutex<Option<NvmlReader>>>,
    sync_flag: Arc<AtomicBool>,
    hud_toggle_flag: Arc<AtomicBool>,
    settings: AppSettings,
    applied_visual_key: Option<(u8, u8)>,
    last_rgb_color: [u8; 3],
    last_rgb_color2: [u8; 3],
    last_rgb_send: Instant,
    // BIOS & OS feature states
    boot_sound_supported: bool,
    boot_sound_enabled: bool,
    panel_overdrive_supported: bool,
    panel_overdrive_enabled: bool,
    cpu_ppt_supported: bool,
    acpi_ok: bool,
    win_dynamic_lighting_on: bool,
    start_with_windows: bool,
    dwm_theme_applied: bool,
    mini_hud_mode: bool,
    initial_hud_pending: bool,
}

fn layout_window_size(layout_id: u8) -> egui::Vec2 {
    match layout_id {
        0 => egui::vec2(595.0, 705.0), // Classic Tabs
        1 => egui::vec2(650.0, 650.0), // Compact Deck
        2 => egui::vec2(790.0, 585.0), // Sidebar Dashboard
        _ => egui::vec2(620.0, 705.0), // Minimal Fluent
    }
}

fn layout_name(layout_id: u8) -> &'static str {
    match layout_id {
        0 => "Classic Tabs",
        1 => "Compact Deck",
        2 => "Sidebar Dashboard",
        _ => "Minimal Fluent",
    }
}

fn read_daemon_hid_state() -> (String, u8) {
    let mut status = "Daemon Active".to_string();
    let mut code = 0u8;
    if let Ok(txt) = fs::read_to_string(DAEMON_STATE_PATH) {
        for line in txt.lines() {
            if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "hid_status" => status = v.trim().to_string(),
                    "last_hid_code" => code = v.trim().parse::<u8>().unwrap_or(0),
                    _ => {}
                }
            }
        }
    }
    (status, code)
}

fn send_osd(msg: &str) {
    daemon::send_ipc_command(&format!("OSD:{}", msg));
}

fn format_power_summary(stats: &HardwareStats) -> String {
    if stats.ac_online {
        if stats.battery_rate_w > 1.2 {
            if let Some(secs) = stats.battery_est_secs {
                format!(
                    "AC {}% • +{:.1}W ({})",
                    stats.battery_pct,
                    stats.battery_rate_w,
                    format_duration_hm(secs)
                )
            } else {
                format!("AC {}% • +{:.1}W", stats.battery_pct, stats.battery_rate_w)
            }
        } else {
            format!("AC {}% • Plugged", stats.battery_pct)
        }
    } else {
        let draw_w = (-stats.battery_rate_w).max(0.0);
        if let Some(secs) = stats.battery_est_secs {
            format!(
                "BAT {}% • {} • -{:.1}W",
                stats.battery_pct,
                format_duration_hm(secs),
                draw_w
            )
        } else if draw_w > 0.2 {
            format!("BAT {}% • -{:.1}W", stats.battery_pct, draw_w)
        } else {
            format!("BAT {}%", stats.battery_pct)
        }
    }
}

fn switch_gpu_in_background(
    shared: Arc<Mutex<SharedUiState>>,
    nvml: Arc<Mutex<Option<NvmlReader>>>,
    target_eco: u32,
) {
    {
        let mut s = shared.lock().unwrap();
        if s.gpu_switching {
            return;
        }
        s.gpu_switching = true;
        s.status_msg = if target_eco == 1 {
            "Switching to Eco Mode (releasing NVML & powering off dGPU)...".into()
        } else {
            "Switching to Standard Mode (enabling discrete NVIDIA GPU)...".into()
        };
    }

    std::thread::spawn(move || {
        // Deterministically drop NVML handle BEFORE disabling dGPU so we never trigger "GPU Busy"
        if target_eco == 1 {
            if let Ok(mut guard) = nvml.lock() {
                *guard = None;
            }
            std::thread::sleep(Duration::from_millis(120));
        }

        let res = acpi::acpi_set(DEV_GPU_ECO, target_eco);
        std::thread::sleep(Duration::from_millis(700));
        let current = acpi::get_gpu_eco().unwrap_or(target_eco);

        if let Ok(mut s) = shared.lock() {
            s.gpu_switching = false;
            s.gpu_eco = current;
            match res {
                Ok(_) => {
                    if target_eco == 1 && current != 1 {
                        s.status_msg =
                            "GPU Busy: Close apps/games using the NVIDIA GPU first.".into();
                        send_osd("GPU Busy: Close Active Apps");
                    } else if current == 1 {
                        s.status_msg =
                            "Eco Mode active: Discrete NVIDIA GPU powered off (0W).".into();
                        send_osd("GPU Mode: Eco (dGPU Off)");
                    } else {
                        s.status_msg = "Standard Mode active: Discrete NVIDIA GPU ready.".into();
                        send_osd("GPU Mode: Standard (NVIDIA On)");
                    }
                }
                Err(e) => s.status_msg = e,
            }
        }
        request_ui_paint();
    });
}

impl RogApp {
    fn new(start_hud: bool, mut settings: AppSettings) -> Self {
        SHOW_OSD_ENABLED.store(settings.show_osd, Ordering::SeqCst);
        PIN_ALWAYS_ON_TOP.store(settings.always_on_top, Ordering::SeqCst);

        let gpu_eco = acpi::get_gpu_eco().unwrap_or(0);
        if let Some(hw_mode) = acpi::get_perf_mode() {
            settings.perf_mode = hw_mode;
        }

        let acpi_ok = acpi::has_admin_acpi_access();
        let cpu_ppt_supported = acpi::supports_cpu_ppt();
        let (boot_sound_supported, boot_sound_enabled) = match acpi::get_boot_sound() {
            Some(v) => {
                settings.boot_sound = v;
                (true, v)
            }
            None => (false, settings.boot_sound),
        };
        let (panel_overdrive_supported, panel_overdrive_enabled) = match acpi::get_panel_overdrive()
        {
            Some(v) => {
                settings.panel_overdrive = v;
                (true, v)
            }
            None => (false, settings.panel_overdrive),
        };

        let (current_hz, max_hz) = get_display_refresh_rates();
        let (design_wh_opt, model_opt) = query_system_static_info_fast();
        let (hid_status, last_hid_code) = read_daemon_hid_state();
        let start_with_windows = is_start_with_windows_enabled();

        let shared = Arc::new(Mutex::new(SharedUiState {
            gpu_eco,
            gpu_switching: false,
            status_msg: format!(
                "ROG Control v{} Ready  |  Zero-OpenGL Tray Daemon Active",
                APP_VERSION
            ),
            stats: HardwareStats {
                cpu_history: VecDeque::from(vec![45.0; 60]),
                gpu_history: VecDeque::from(vec![40.0; 60]),
                battery_design_wh: design_wh_opt.unwrap_or(90.0),
                ..Default::default()
            },
            current_hz,
            max_hz,
            trip_mode_100: false,
            saved_limit_before_trip: settings.battery_limit,
            laptop_model: model_opt.unwrap_or_else(|| "ASUS ROG Laptop".into()),
            hid_status,
            last_hid_code,
            update_state: UpdateState::Idle,
        }));

        let nvml: Arc<Mutex<Option<NvmlReader>>> = Arc::new(Mutex::new(if gpu_eco == 0 {
            NvmlReader::new()
        } else {
            None
        }));

        let sync_flag = Arc::new(AtomicBool::new(false));
        let hud_toggle_flag = Arc::new(AtomicBool::new(false));

        // IPC Event Listener 1: EV_UI_CLOSE (daemon toggles window off -> clean process exit!)
        std::thread::spawn(|| {
            if let Some(ev) = create_named_event(EV_UI_CLOSE) {
                if wait_named_event(ev, 0xFFFF_FFFF) {
                    close_egui_viewport();
                }
                close_handle_raw(ev);
            }
        });

        // IPC Event Listener 2: EV_UI_SYNC (daemon updated brightness/profile/Hz via Fn keys or tray)
        {
            let sf = Arc::clone(&sync_flag);
            std::thread::spawn(move || {
                if let Some(ev) = create_named_event(EV_UI_SYNC) {
                    loop {
                        if !wait_named_event(ev, 0xFFFF_FFFF) {
                            break;
                        }
                        sf.store(true, Ordering::SeqCst);
                        request_ui_paint();
                    }
                    close_handle_raw(ev);
                }
            });
        }

        // IPC Event Listener 3: EV_UI_HUD_TOGGLE (daemon requested Mini-HUD toggle)
        {
            let hf = Arc::clone(&hud_toggle_flag);
            std::thread::spawn(move || {
                if let Some(ev) = create_named_event(EV_UI_HUD_TOGGLE) {
                    loop {
                        if !wait_named_event(ev, 0xFFFF_FFFF) {
                            break;
                        }
                        hf.store(true, Ordering::SeqCst);
                        request_ui_paint();
                    }
                    close_handle_raw(ev);
                }
            });
        }

        // Active Telemetry Sampler (ONLY runs while `--ui` window is open! Unloaded completely on close!)
        {
            let shared_bg = Arc::clone(&shared);
            let nvml_bg = Arc::clone(&nvml);
            std::thread::spawn(move || {
                let mut cpu_sampler = CpuUsageSampler::default();
                let mut last_nvml_retry = Instant::now() - Duration::from_secs(10);

                loop {
                    let (gpu_eco, gpu_switching, design_wh) = {
                        let s = shared_bg.lock().unwrap();
                        (s.gpu_eco, s.gpu_switching, s.stats.battery_design_wh)
                    };

                    let cpu_temp = acpi::acpi_get_sensor(DEV_CPU_TEMP).unwrap_or(0);
                    let gpu_temp_acpi = acpi::acpi_get_sensor(DEV_GPU_TEMP).unwrap_or(0);
                    let cpu_fan_raw = acpi::acpi_get_sensor(DEV_CPU_FAN_RPM).unwrap_or(0);
                    let gpu_fan_raw = acpi::acpi_get_sensor(DEV_GPU_FAN_RPM).unwrap_or(0);

                    let cpu_fan_rpm = if cpu_fan_raw < 150 {
                        cpu_fan_raw * 100
                    } else {
                        0
                    };
                    let gpu_fan_rpm = if gpu_fan_raw < 150 {
                        gpu_fan_raw * 100
                    } else {
                        0
                    };

                    let mem = query_memory();
                    let cpu_usage = cpu_sampler.sample();
                    let batt = query_battery();

                    let mut final_gpu_temp = gpu_temp_acpi;
                    let mut gpu_power_w = 0.0f32;
                    let mut gpu_util_pct = 0u32;

                    if gpu_eco == 0 && !gpu_switching {
                        if let Ok(mut guard) = nvml_bg.lock() {
                            if guard.is_none()
                                && last_nvml_retry.elapsed() >= Duration::from_secs(4)
                            {
                                last_nvml_retry = Instant::now();
                                *guard = NvmlReader::new();
                            }
                            if let Some(ref reader) = *guard {
                                let sample = reader.query();
                                if sample.ok {
                                    if let Some(t) = sample.temp {
                                        final_gpu_temp = t;
                                    }
                                    gpu_power_w = sample.power_w;
                                    gpu_util_pct = sample.util_pct;
                                } else {
                                    *guard = None;
                                    last_nvml_retry = Instant::now();
                                }
                            }
                        }
                    }

                    let full_wh = if batt.full_wh > 1.0 {
                        batt.full_wh
                    } else {
                        design_wh
                    };
                    let eff_design_wh = design_wh.max(full_wh).max(1.0);
                    let health_pct = ((full_wh / eff_design_wh) * 100.0).clamp(10.0, 100.0);

                    if let Ok(mut s) = shared_bg.lock() {
                        if s.stats.cpu_history.len() >= 60 {
                            s.stats.cpu_history.pop_front();
                        }
                        if s.stats.gpu_history.len() >= 60 {
                            s.stats.gpu_history.pop_front();
                        }
                        s.stats.cpu_history.push_back(cpu_temp as f32);
                        s.stats.gpu_history.push_back(final_gpu_temp as f32);

                        s.stats.cpu_temp = cpu_temp;
                        s.stats.gpu_temp = final_gpu_temp;
                        s.stats.cpu_fan_rpm = cpu_fan_rpm;
                        s.stats.gpu_fan_rpm = gpu_fan_rpm;
                        s.stats.cpu_usage = cpu_usage;
                        s.stats.ram_used_gb = mem.used_gb;
                        s.stats.ram_total_gb = mem.total_gb;
                        s.stats.ram_load_pct = mem.load_pct;
                        s.stats.ac_online = batt.ac_online;
                        s.stats.battery_pct = batt.percent;
                        s.stats.battery_rate_w = batt.rate_w;
                        s.stats.battery_remaining_wh = batt.remaining_wh;
                        s.stats.battery_full_wh = full_wh;
                        s.stats.battery_design_wh = eff_design_wh;
                        s.stats.battery_health_pct = health_pct;
                        s.stats.battery_est_secs = batt.est_secs;
                        s.stats.gpu_power_w = gpu_power_w;
                        s.stats.gpu_util_pct = gpu_util_pct;
                    }

                    request_ui_paint();
                    std::thread::sleep(Duration::from_millis(1000));
                }
            });
        }

        let initial_visual = (settings.ui_theme, settings.ui_layout);
        Self {
            page: ViewPage::Dashboard,
            curve_target: CurveTarget::Cpu,
            shared,
            nvml,
            sync_flag,
            hud_toggle_flag,
            last_rgb_color: settings.rgb_color,
            last_rgb_color2: settings.rgb_color2,
            last_rgb_send: Instant::now(),
            settings,
            applied_visual_key: Some(initial_visual),
            boot_sound_supported,
            boot_sound_enabled,
            panel_overdrive_supported,
            panel_overdrive_enabled,
            cpu_ppt_supported,
            acpi_ok,
            win_dynamic_lighting_on: get_windows_dynamic_lighting(),
            start_with_windows,
            dwm_theme_applied: false,
            mini_hud_mode: false,
            initial_hud_pending: start_hud,
        }
    }

    fn apply_perf_mode(&mut self, id: u32) {
        let id = id.min(2);
        self.settings.perf_mode = id;
        self.settings.fan_mode = 0;
        self.settings.save();
        let _ = acpi::acpi_set(DEV_PERF_MODE, id);
        if self.cpu_ppt_supported && self.settings.ppt_enabled {
            let _ = acpi::set_cpu_ppt(self.settings.ppt_spl_w, self.settings.ppt_sppt_w);
        }
        let name = match id {
            2 => "Silent",
            1 => "Turbo",
            _ => "Performance",
        };
        if let Ok(mut s) = self.shared.lock() {
            s.status_msg = format!("{} profile active (BIOS Auto fan curve).", name);
        }
        daemon::send_ipc_command("RELOAD");
        send_osd(&format!("Profile: {}", name));
    }

    fn send_brightness_only(&mut self, lvl: u8) {
        let lvl = lvl.min(3);
        self.settings.kbd_level = lvl;
        self.settings.save();
        daemon::send_ipc_command(&format!("BRIGHTNESS:{}", lvl));
    }

    fn send_current_aura(&mut self, wake_if_off: bool) {
        let wake_brightness = if wake_if_off && self.settings.kbd_level == 0 {
            self.settings.kbd_level = 2;
            Some(2u8)
        } else {
            None
        };
        self.last_rgb_color = self.settings.rgb_color;
        self.last_rgb_color2 = self.settings.rgb_color2;
        self.last_rgb_send = Instant::now();
        self.settings.save();

        if self.settings.kbd_level == 0 && wake_brightness.is_none() {
            daemon::send_ipc_command("BRIGHTNESS:0");
        } else {
            let wake_arg = wake_brightness
                .map(|w| w.to_string())
                .unwrap_or_default();
            daemon::send_ipc_command(&format!("AURA:{}", wake_arg));
        }
    }

    fn send_aura_power(&mut self) {
        self.settings.save();
        daemon::send_ipc_command("POWER");
        if let Ok(mut s) = self.shared.lock() {
            s.status_msg = format!(
                "Lighting Zones: Keyboard {}, Lightbar {}, Boot/Sleep {}.",
                if self.settings.kbd_zone_enabled {
                    "ON"
                } else {
                    "OFF"
                },
                if self.settings.lightbar_enabled {
                    "ON"
                } else {
                    "OFF"
                },
                if self.settings.aura_boot_sleep {
                    "ON"
                } else {
                    "OFF"
                }
            );
        }
    }

    fn toggle_boot_sound(&mut self, target: bool) {
        match acpi::set_boot_sound(target) {
            Ok(actual) => {
                self.boot_sound_supported = true;
                self.boot_sound_enabled = actual;
                self.settings.boot_sound = actual;
                self.settings.save();
                let label = if actual { "Enabled" } else { "Muted (Off)" };
                if let Ok(mut s) = self.shared.lock() {
                    s.status_msg = format!("BIOS Boot Sound set to {} (0x00130022).", label);
                }
                send_osd(&format!("BIOS Boot Sound: {}", label));
            }
            Err(e) => {
                if let Ok(mut s) = self.shared.lock() {
                    s.status_msg = format!("Boot Sound error: {}", e);
                }
                send_osd("Boot Sound: BIOS Rejected");
            }
        }
    }

    fn toggle_panel_overdrive(&mut self, target: bool) {
        match acpi::set_panel_overdrive(target) {
            Ok(actual) => {
                self.panel_overdrive_supported = true;
                self.panel_overdrive_enabled = actual;
                self.settings.panel_overdrive = actual;
                self.settings.save();
                let label = if actual { "On (3ms)" } else { "Off" };
                if let Ok(mut s) = self.shared.lock() {
                    s.status_msg = format!("LCD Panel Overdrive: {}.", label);
                }
                send_osd(&format!("Panel Overdrive: {}", label));
            }
            Err(e) => {
                if let Ok(mut s) = self.shared.lock() {
                    s.status_msg = format!("Panel Overdrive error: {}", e);
                }
            }
        }
    }

    fn refresh_bios_toggles(&mut self) {
        if let Some(v) = acpi::get_boot_sound() {
            self.boot_sound_supported = true;
            self.boot_sound_enabled = v;
            self.settings.boot_sound = v;
        } else {
            self.boot_sound_supported = false;
        }
        if let Some(v) = acpi::get_panel_overdrive() {
            self.panel_overdrive_supported = true;
            self.panel_overdrive_enabled = v;
            self.settings.panel_overdrive = v;
        } else {
            self.panel_overdrive_supported = false;
        }
        self.start_with_windows = is_start_with_windows_enabled();
        if let Ok(mut s) = self.shared.lock() {
            s.status_msg = format!(
                "BIOS synced  |  Boot Sound: {}  |  Overdrive: {}",
                if !self.boot_sound_supported {
                    "N/A"
                } else if self.boot_sound_enabled {
                    "ON"
                } else {
                    "OFF"
                },
                if !self.panel_overdrive_supported {
                    "N/A"
                } else if self.panel_overdrive_enabled {
                    "ON"
                } else {
                    "OFF"
                }
            );
        }
    }

    fn set_mini_hud(&mut self, ctx: &egui::Context, enable: bool) {
        self.mini_hud_mode = enable;
        if enable {
            apply_topmost_state(true);
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                egui::WindowLevel::AlwaysOnTop,
            ));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(610.0, 40.0)));
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(16.0, 16.0)));
        } else {
            let pinned = PIN_ALWAYS_ON_TOP.load(Ordering::SeqCst);
            apply_topmost_state(pinned);
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
            let level = if pinned {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(layout_window_size(
                self.settings.ui_layout,
            )));
        }
    }

    fn trigger_github_check(&self) {
        let shared = Arc::clone(&self.shared);
        {
            let mut s = shared.lock().unwrap();
            if matches!(
                s.update_state,
                UpdateState::Checking | UpdateState::Installing(_)
            ) {
                return;
            }
            s.update_state = UpdateState::Checking;
            s.status_msg = "Checking GitHub for latest ROG Control release...".into();
        }
        std::thread::spawn(move || {
            let res = check_github_update(APP_VERSION);
            if let Ok(mut s) = shared.lock() {
                match res {
                    Ok(info) => {
                        if info.is_newer {
                            s.status_msg = format!("New release available on GitHub: {}!", info.tag);
                            s.update_state = UpdateState::Available(info);
                        } else {
                            s.status_msg = format!(
                                "You are on the latest version (v{}, GitHub: {}).",
                                APP_VERSION, info.tag
                            );
                            s.update_state = UpdateState::UpToDate(info.tag);
                        }
                    }
                    Err(e) => {
                        s.status_msg = format!("Update check failed: {}", e);
                        s.update_state = UpdateState::Error(e);
                    }
                }
            }
            request_ui_paint();
        });
    }

    fn trigger_github_install(&self, tag: String, url: String) {
        let shared = Arc::clone(&self.shared);
        {
            let mut s = shared.lock().unwrap();
            s.update_state = UpdateState::Installing(tag.clone());
            s.status_msg = format!("Downloading & installing {} from GitHub...", tag);
        }
        std::thread::spawn(move || {
            match download_and_install_github_update(&url) {
                Ok(()) => {
                    send_osd(&format!("Installing ROG Control {}...", tag));
                    close_egui_viewport();
                }
                Err(e) => {
                    if let Ok(mut s) = shared.lock() {
                        s.status_msg = format!("Install failed: {}", e);
                        s.update_state = UpdateState::Error(e);
                    }
                    request_ui_paint();
                }
            }
        });
    }

    fn apply_super_eco(&mut self, gpu_eco: u32) {
        self.apply_perf_mode(2);
        if gpu_eco != 1 {
            switch_gpu_in_background(Arc::clone(&self.shared), Arc::clone(&self.nvml), 1);
        }
        if let Ok(hz) = set_display_refresh_rate(60) {
            if let Ok(mut s) = self.shared.lock() {
                s.current_hz = hz;
            }
        }
        self.send_brightness_only(0);
        send_osd("Super Eco Preset Applied");
    }

    fn sync_from_daemon_if_needed(&mut self) {
        if self.sync_flag.swap(false, Ordering::SeqCst) {
            let disk = AppSettings::load();
            self.settings.kbd_level = disk.kbd_level;
            self.settings.aura_mode = disk.aura_mode;
            self.settings.perf_mode = disk.perf_mode;
            self.settings.fan_mode = disk.fan_mode;
            self.settings.battery_limit = disk.battery_limit;
            self.settings.kbd_zone_enabled = disk.kbd_zone_enabled;
            let (hid_status, last_hid_code) = read_daemon_hid_state();
            let (cur_hz, max_hz) = get_display_refresh_rates();
            let live_eco = acpi::get_gpu_eco();
            if let Ok(mut s) = self.shared.lock() {
                s.hid_status = hid_status;
                s.last_hid_code = last_hid_code;
                s.current_hz = cur_hz;
                s.max_hz = max_hz;
                if let Some(eco) = live_eco {
                    s.gpu_eco = eco;
                }
            }
        }
    }

    // ==================== SHARED TELEMETRY BARS ====================

    fn render_telemetry_bar(
        &self,
        ui: &mut egui::Ui,
        stats: &HardwareStats,
        gpu_eco: u32,
        pal: &ThemePalette,
    ) {
        egui::Frame::none()
            .fill(pal.card_bg)
            .stroke(egui::Stroke::new(1.0_f32, pal.card_border))
            .rounding(egui::Rounding::same(pal.rounding))
            .inner_margin(egui::Margin::symmetric(10.0, 6.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("CPU")
                            .size(10.8)
                            .color(pal.text_sub)
                            .strong(),
                    );
                    ui.label(
                        egui::RichText::new(format!("{}°C", stats.cpu_temp))
                            .size(11.8)
                            .strong()
                            .color(temp_color(stats.cpu_temp, pal)),
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "{:.0}% • {} RPM",
                            stats.cpu_usage, stats.cpu_fan_rpm
                        ))
                        .size(10.6)
                        .color(pal.text_sub),
                    );

                    ui.separator();

                    ui.label(
                        egui::RichText::new("GPU")
                            .size(10.8)
                            .color(pal.text_sub)
                            .strong(),
                    );
                    if gpu_eco == 1 {
                        ui.label(egui::RichText::new("Eco 0W").size(11.3).strong().color(pal.ok));
                    } else {
                        ui.label(
                            egui::RichText::new(format!("{}°C", stats.gpu_temp))
                                .size(11.8)
                                .strong()
                                .color(temp_color(stats.gpu_temp, pal)),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "{:.0}W • {} RPM",
                                stats.gpu_power_w, stats.gpu_fan_rpm
                            ))
                            .size(10.6)
                            .color(pal.text_sub),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let pwr_col = power_draw_color(stats.ac_online, stats.battery_rate_w, pal);
                        let pwr_str = format_power_summary(stats);
                        ui.label(egui::RichText::new(pwr_str).size(10.8).strong().color(pwr_col));
                        ui.separator();
                        ui.label(
                            egui::RichText::new(format!(
                                "RAM {:.1}/{:.0}G",
                                stats.ram_used_gb, stats.ram_total_gb
                            ))
                            .size(10.6)
                            .color(pal.text_sub),
                        );
                    });
                });
            });
    }

    fn render_fluent_metric_strip(
        &self,
        ui: &mut egui::Ui,
        stats: &HardwareStats,
        gpu_eco: u32,
        pal: &ThemePalette,
    ) {
        let gap = 7.0;
        let card_w = (ui.available_width() - gap * 3.0) / 4.0;
        ui.horizontal(|ui| {
            // CPU Tile
            egui::Frame::none()
                .fill(pal.card_bg)
                .stroke(egui::Stroke::new(1.0_f32, pal.card_border))
                .rounding(egui::Rounding::same(pal.rounding))
                .inner_margin(egui::Margin::symmetric(9.0, 7.0))
                .show(ui, |ui| {
                    ui.set_width((card_w - 20.0).max(90.0));
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("CPU").size(10.5).color(pal.text_sub).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(format!("{}°C", stats.cpu_temp))
                                    .size(12.2)
                                    .strong()
                                    .color(temp_color(stats.cpu_temp, pal)),
                            );
                        });
                    });
                    ui.label(
                        egui::RichText::new(format!(
                            "{:.0}%  •  {} RPM",
                            stats.cpu_usage, stats.cpu_fan_rpm
                        ))
                        .size(10.0)
                        .color(pal.text_sub),
                    );
                    ui.add_space(3.0);
                    slim_progress_bar(
                        ui,
                        (stats.cpu_temp as f32 / 100.0).clamp(0.0, 1.0),
                        temp_color(stats.cpu_temp, pal),
                        pal,
                        4.0,
                    );
                });

            // GPU Tile
            egui::Frame::none()
                .fill(pal.card_bg)
                .stroke(egui::Stroke::new(1.0_f32, pal.card_border))
                .rounding(egui::Rounding::same(pal.rounding))
                .inner_margin(egui::Margin::symmetric(9.0, 7.0))
                .show(ui, |ui| {
                    ui.set_width((card_w - 20.0).max(90.0));
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("GPU").size(10.5).color(pal.text_sub).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if gpu_eco == 1 {
                                ui.label(egui::RichText::new("Eco").size(12.0).strong().color(pal.ok));
                            } else {
                                ui.label(
                                    egui::RichText::new(format!("{}°C", stats.gpu_temp))
                                        .size(12.2)
                                        .strong()
                                        .color(temp_color(stats.gpu_temp, pal)),
                                );
                            }
                        });
                    });
                    let sub = if gpu_eco == 1 {
                        "dGPU Off (0W)".to_string()
                    } else {
                        format!("{:.0}W  •  {} RPM", stats.gpu_power_w, stats.gpu_fan_rpm)
                    };
                    ui.label(egui::RichText::new(sub).size(10.0).color(pal.text_sub));
                    ui.add_space(3.0);
                    slim_progress_bar(
                        ui,
                        if gpu_eco == 1 {
                            0.0
                        } else {
                            (stats.gpu_temp as f32 / 100.0).clamp(0.0, 1.0)
                        },
                        if gpu_eco == 1 {
                            pal.ok
                        } else {
                            temp_color(stats.gpu_temp, pal)
                        },
                        pal,
                        4.0,
                    );
                });

            // RAM Tile
            egui::Frame::none()
                .fill(pal.card_bg)
                .stroke(egui::Stroke::new(1.0_f32, pal.card_border))
                .rounding(egui::Rounding::same(pal.rounding))
                .inner_margin(egui::Margin::symmetric(9.0, 7.0))
                .show(ui, |ui| {
                    ui.set_width((card_w - 20.0).max(90.0));
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("RAM").size(10.5).color(pal.text_sub).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(format!("{}%", stats.ram_load_pct))
                                    .size(12.2)
                                    .strong()
                                    .color(pal.text_main),
                            );
                        });
                    });
                    ui.label(
                        egui::RichText::new(format!(
                            "{:.1} / {:.0} GB",
                            stats.ram_used_gb, stats.ram_total_gb
                        ))
                        .size(10.0)
                        .color(pal.text_sub),
                    );
                    ui.add_space(3.0);
                    slim_progress_bar(
                        ui,
                        stats.ram_load_pct as f32 / 100.0,
                        pal.accent,
                        pal,
                        4.0,
                    );
                });

            // Battery & Power Draw Tile
            let pwr_col = power_draw_color(stats.ac_online, stats.battery_rate_w, pal);
            egui::Frame::none()
                .fill(pal.card_bg)
                .stroke(egui::Stroke::new(1.0_f32, pal.card_border))
                .rounding(egui::Rounding::same(pal.rounding))
                .inner_margin(egui::Margin::symmetric(9.0, 7.0))
                .show(ui, |ui| {
                    ui.set_width((card_w - 20.0).max(90.0));
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(if stats.ac_online { "AC" } else { "BAT" })
                                .size(10.5)
                                .color(pwr_col)
                                .strong(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(format!("{}%", stats.battery_pct))
                                    .size(12.2)
                                    .strong()
                                    .color(pwr_col),
                            );
                        });
                    });
                    let sub = if stats.ac_online {
                        if stats.battery_rate_w > 1.2 {
                            format!("+{:.1}W charging", stats.battery_rate_w)
                        } else {
                            "Plugged in".to_string()
                        }
                    } else {
                        let draw = (-stats.battery_rate_w).max(0.0);
                        match stats.battery_est_secs {
                            Some(s) => format!("{} • -{:.1}W", format_duration_hm(s), draw),
                            None => format!("-{:.1}W draw", draw),
                        }
                    };
                    ui.label(egui::RichText::new(sub).size(10.0).color(pal.text_sub));
                    ui.add_space(3.0);
                    slim_progress_bar(ui, stats.battery_pct as f32 / 100.0, pwr_col, pal, 4.0);
                });
        });
    }

    // ==================== LAYOUT 0 & 3: CLASSIC / FLUENT DASHBOARD ====================

    fn render_dashboard_classic(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        stats: &HardwareStats,
        gpu_eco: u32,
        gpu_switching: bool,
        current_hz: u32,
        max_hz: u32,
        trip_mode_100: bool,
    ) {
        // 1. PERFORMANCE PROFILE
        draw_card(ui, pal, |ui| {
            let fan_badge = match self.settings.fan_mode {
                1 => ("Manual Fan", pal.warn),
                2 => ("Custom Curve", egui::Color32::from_rgb(65, 155, 245)),
                _ => ("BIOS Auto", pal.ok),
            };
            ui.horizontal(|ui| {
                let (bar_rect, _) =
                    ui.allocate_exact_size(egui::vec2(3.5, 14.0), egui::Sense::hover());
                ui.painter().rect_filled(bar_rect, 2.0, pal.accent);
                ui.label(
                    egui::RichText::new("Performance Profile")
                        .size(13.0)
                        .strong()
                        .color(pal.text_main),
                );
                ui.label(egui::RichText::new("(Fn+F5)").size(11.0).color(pal.text_sub));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("Fan Curve ->").size(11.0))
                                .fill(pal.btn_inactive),
                        )
                        .clicked()
                    {
                        self.page = ViewPage::Cooling;
                    }
                    badge_pill(ui, fan_badge.0, fan_badge.1, pal);
                });
            });

            ui.add_space(6.0);
            let w = (ui.available_width() - 14.0) / 3.0;
            ui.horizontal(|ui| {
                if clickable_mode_tile(
                    ui,
                    "Silent",
                    "Quiet • Low Power",
                    self.settings.perf_mode == 2,
                    true,
                    egui::Color32::from_rgb(40, 120, 210),
                    pal,
                    egui::vec2(w, 48.0),
                ) {
                    self.apply_perf_mode(2);
                }
                if clickable_mode_tile(
                    ui,
                    "Performance",
                    "Balanced Daily & Gaming",
                    self.settings.perf_mode == 0,
                    true,
                    pal.accent,
                    pal,
                    egui::vec2(w, 48.0),
                ) {
                    self.apply_perf_mode(0);
                }
                if clickable_mode_tile(
                    ui,
                    "Turbo",
                    "Max Power & Cooling",
                    self.settings.perf_mode == 1,
                    true,
                    egui::Color32::from_rgb(225, 38, 52),
                    pal,
                    egui::vec2(w, 48.0),
                ) {
                    self.apply_perf_mode(1);
                }
            });
        });

        ui.add_space(7.0);

        // 2. GPU MODE + SUPER ECO MACRO
        draw_card(ui, pal, |ui| {
            let gpu_badge = if gpu_switching {
                ("Switching...", pal.warn)
            } else if gpu_eco == 1 {
                ("dGPU Off (0W)", pal.ok)
            } else {
                ("NVIDIA Active", pal.accent)
            };
            section_header(ui, "GPU Mode", Some(gpu_badge), pal);
            ui.add_space(6.0);

            let w2 = (ui.available_width() - 7.0) / 2.0;
            ui.horizontal(|ui| {
                if clickable_mode_tile(
                    ui,
                    "Standard",
                    "Discrete NVIDIA GPU Active",
                    gpu_eco == 0,
                    !gpu_switching,
                    pal.accent,
                    pal,
                    egui::vec2(w2, 46.0),
                ) && gpu_eco != 0
                {
                    switch_gpu_in_background(
                        Arc::clone(&self.shared),
                        Arc::clone(&self.nvml),
                        0,
                    );
                }

                if clickable_mode_tile(
                    ui,
                    "Eco Mode",
                    "iGPU Only • Max Battery",
                    gpu_eco == 1,
                    !gpu_switching,
                    egui::Color32::from_rgb(35, 165, 88),
                    pal,
                    egui::vec2(w2, 46.0),
                ) && gpu_eco != 1
                {
                    switch_gpu_in_background(
                        Arc::clone(&self.shared),
                        Arc::clone(&self.nvml),
                        1,
                    );
                }
            });

            ui.add_space(6.0);
            self.render_super_eco_bar(ui, pal, gpu_eco, gpu_switching, current_hz);
        });

        ui.add_space(7.0);

        // 3. DISPLAY & BATTERY CARE
        draw_card(ui, pal, |ui| {
            section_header(
                ui,
                "Display",
                Some((&format!("{} Hz", current_hz), pal.accent)),
                pal,
            );
            ui.add_space(5.0);
            self.render_display_controls_row(ui, pal, current_hz, max_hz);

            ui.add_space(7.0);
            ui.separator();
            ui.add_space(6.0);

            let health_text = format!(
                "Health {:.0}% ({:.1}/{:.0} Wh)",
                stats.battery_health_pct, stats.battery_full_wh, stats.battery_design_wh
            );
            section_header(ui, "Battery Care", Some((&health_text, pal.text_sub)), pal);
            ui.add_space(5.0);
            self.render_battery_care_controls(ui, pal, trip_mode_100);
        });

        ui.add_space(7.0);

        // 4. COMPACT KEYBOARD QUICK BAR
        draw_card(ui, pal, |ui| {
            self.render_quick_keyboard_row(ui, pal);
        });

        ui.add_space(7.0);

        // 5. LIVE THERMAL HISTORY (60s) WITH GRADIENT AREA FILL
        draw_card(ui, pal, |ui| {
            draw_thermal_chart(
                ui,
                &stats.cpu_history,
                &stats.gpu_history,
                stats.cpu_temp,
                stats.gpu_temp,
                gpu_eco,
                92.0,
                pal,
            );
        });
    }

    // ==================== LAYOUT 1: COMPACT DECK (G-HELPER PRO 2-COLUMN COCKPIT) ====================

    fn render_dashboard_compact(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        stats: &HardwareStats,
        gpu_eco: u32,
        gpu_switching: bool,
        current_hz: u32,
        max_hz: u32,
        trip_mode_100: bool,
    ) {
        ui.columns(2, |cols| {
            // LEFT COLUMN: Performance + GPU + Display
            cols[0].vertical(|ui| {
                // Performance Profile
                draw_card_compact(ui, pal, |ui| {
                    let fan_badge = match self.settings.fan_mode {
                        1 => ("Manual", pal.warn),
                        2 => ("Curve", egui::Color32::from_rgb(65, 155, 245)),
                        _ => ("Auto", pal.ok),
                    };
                    section_header(ui, "Performance", Some(fan_badge), pal);
                    ui.add_space(5.0);
                    let w3 = (ui.available_width() - 14.0) / 3.0;
                    ui.horizontal(|ui| {
                        if clickable_mode_tile(
                            ui,
                            "Silent",
                            "Quiet",
                            self.settings.perf_mode == 2,
                            true,
                            egui::Color32::from_rgb(40, 120, 210),
                            pal,
                            egui::vec2(w3, 44.0),
                        ) {
                            self.apply_perf_mode(2);
                        }
                        if clickable_mode_tile(
                            ui,
                            "Perf",
                            "Balanced",
                            self.settings.perf_mode == 0,
                            true,
                            pal.accent,
                            pal,
                            egui::vec2(w3, 44.0),
                        ) {
                            self.apply_perf_mode(0);
                        }
                        if clickable_mode_tile(
                            ui,
                            "Turbo",
                            "Max",
                            self.settings.perf_mode == 1,
                            true,
                            egui::Color32::from_rgb(225, 38, 52),
                            pal,
                            egui::vec2(w3, 44.0),
                        ) {
                            self.apply_perf_mode(1);
                        }
                    });
                });

                ui.add_space(6.0);

                // GPU Mode + Super Eco
                draw_card_compact(ui, pal, |ui| {
                    let gpu_badge = if gpu_switching {
                        ("Switching", pal.warn)
                    } else if gpu_eco == 1 {
                        ("Eco 0W", pal.ok)
                    } else {
                        ("NVIDIA On", pal.accent)
                    };
                    section_header(ui, "GPU Mode", Some(gpu_badge), pal);
                    ui.add_space(5.0);
                    let w2 = (ui.available_width() - 7.0) / 2.0;
                    ui.horizontal(|ui| {
                        if clickable_mode_tile(
                            ui,
                            "Standard",
                            "RTX Active",
                            gpu_eco == 0,
                            !gpu_switching,
                            pal.accent,
                            pal,
                            egui::vec2(w2, 42.0),
                        ) && gpu_eco != 0
                        {
                            switch_gpu_in_background(
                                Arc::clone(&self.shared),
                                Arc::clone(&self.nvml),
                                0,
                            );
                        }
                        if clickable_mode_tile(
                            ui,
                            "Eco Mode",
                            "iGPU Only",
                            gpu_eco == 1,
                            !gpu_switching,
                            egui::Color32::from_rgb(35, 165, 88),
                            pal,
                            egui::vec2(w2, 42.0),
                        ) && gpu_eco != 1
                        {
                            switch_gpu_in_background(
                                Arc::clone(&self.shared),
                                Arc::clone(&self.nvml),
                                1,
                            );
                        }
                    });
                    ui.add_space(5.0);
                    let is_super = self.settings.perf_mode == 2
                        && gpu_eco == 1
                        && current_hz <= 65
                        && self.settings.kbd_level == 0;
                    let btn = egui::Button::new(
                        egui::RichText::new(if is_super {
                            "Super Eco Active (Silent + Eco + 60Hz)"
                        } else {
                            "Apply Super Eco (Max Battery)"
                        })
                        .size(11.0)
                        .strong()
                        .color(if is_super {
                            egui::Color32::WHITE
                        } else {
                            pal.text_main
                        }),
                    )
                    .fill(if is_super {
                        egui::Color32::from_rgb(35, 165, 88)
                    } else {
                        pal.btn_inactive
                    })
                    .min_size(egui::vec2(ui.available_width(), 25.0));
                    if ui.add_enabled(!gpu_switching, btn).clicked() {
                        self.apply_super_eco(gpu_eco);
                    }
                });

                ui.add_space(6.0);

                // Display Compact
                draw_card_compact(ui, pal, |ui| {
                    section_header(
                        ui,
                        "Display",
                        Some((&format!("{} Hz", current_hz), pal.accent)),
                        pal,
                    );
                    ui.add_space(5.0);
                    self.render_display_controls_row(ui, pal, current_hz, max_hz);
                });
            });

            // RIGHT COLUMN: Battery Care + Quick Keyboard & Aura Studio
            cols[1].vertical(|ui| {
                // Battery Care
                draw_card_compact(ui, pal, |ui| {
                    let h_lbl = format!("Health {:.0}%", stats.battery_health_pct);
                    section_header(ui, "Battery Care", Some((&h_lbl, pal.text_sub)), pal);
                    ui.add_space(5.0);

                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("Limit {}%", self.settings.battery_limit))
                                .size(11.6)
                                .strong(),
                        );
                        if ui
                            .add(
                                egui::Slider::new(&mut self.settings.battery_limit, 40..=100)
                                    .show_value(false),
                            )
                            .changed()
                        {
                            self.apply_battery_limit(self.settings.battery_limit, false);
                        }
                    });

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        for preset in [60u32, 80, 100] {
                            let active = self.settings.battery_limit == preset && !trip_mode_100;
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(format!("{}%", preset))
                                            .size(11.0)
                                            .color(if active {
                                                egui::Color32::WHITE
                                            } else {
                                                pal.text_main
                                            }),
                                    )
                                    .fill(if active {
                                        pal.accent
                                    } else {
                                        pal.btn_inactive
                                    })
                                    .min_size(egui::vec2(40.0, 23.0)),
                                )
                                .clicked()
                            {
                                self.apply_battery_limit(preset, true);
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(if trip_mode_100 {
                                            "Trip 100% ON"
                                        } else {
                                            "100% Once"
                                        })
                                        .size(10.8)
                                        .strong()
                                        .color(if trip_mode_100 {
                                            egui::Color32::WHITE
                                        } else {
                                            pal.text_main
                                        }),
                                    )
                                    .fill(if trip_mode_100 {
                                        egui::Color32::from_rgb(35, 165, 88)
                                    } else {
                                        pal.btn_inactive
                                    })
                                    .min_size(egui::vec2(74.0, 23.0)),
                                )
                                .clicked()
                            {
                                self.toggle_trip_mode_100(trip_mode_100);
                            }
                        });
                    });

                    ui.add_space(4.0);
                    let detail = if stats.ac_online {
                        format!(
                            "{:.1}/{:.1} Wh  •  {}",
                            stats.battery_remaining_wh,
                            stats.battery_full_wh,
                            format_power_summary(stats)
                        )
                    } else {
                        format!(
                            "{:.1} Wh left  •  {}",
                            stats.battery_remaining_wh,
                            format_power_summary(stats)
                        )
                    };
                    ui.label(egui::RichText::new(detail).size(10.4).color(pal.text_sub));
                });

                ui.add_space(6.0);

                // Quick Keyboard & Aura Cockpit
                draw_card_compact(ui, pal, |ui| {
                    ui.horizontal(|ui| {
                        let (bar_rect, _) =
                            ui.allocate_exact_size(egui::vec2(3.5, 14.0), egui::Sense::hover());
                        ui.painter().rect_filled(bar_rect, 2.0, pal.accent);
                        ui.label(egui::RichText::new("Keyboard & Aura").size(12.6).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Studio ->").clicked() {
                                self.page = ViewPage::Lighting;
                            }
                        });
                    });

                    ui.add_space(5.0);
                    let bw4 = (ui.available_width() - 21.0) / 4.0;
                    ui.horizontal(|ui| {
                        for (lvl, short) in [(0u8, "Off"), (1, "33%"), (2, "66%"), (3, "100%")] {
                            let active = self.settings.kbd_level == lvl;
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(short)
                                            .size(11.0)
                                            .strong()
                                            .color(if active {
                                                egui::Color32::WHITE
                                            } else {
                                                pal.text_main
                                            }),
                                    )
                                    .fill(if active {
                                        pal.accent
                                    } else {
                                        pal.btn_inactive
                                    })
                                    .min_size(egui::vec2(bw4, 24.0)),
                                )
                                .clicked()
                            {
                                self.send_brightness_only(lvl);
                                send_osd(&format!(
                                    "Keyboard Brightness: {}",
                                    kbd_level_name(lvl)
                                ));
                            }
                        }
                    });

                    ui.add_space(5.0);
                    let bw5 = (ui.available_width() - 28.0) / 5.0;
                    ui.horizontal(|ui| {
                        for (m_id, m_short) in [
                            (0u8, "Stat"),
                            (1, "Brea"),
                            (2, "Cycl"),
                            (3, "Rain"),
                            (4, "Strb"),
                        ] {
                            let active = self.settings.aura_mode == m_id;
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(m_short)
                                            .size(10.5)
                                            .strong()
                                            .color(if active {
                                                egui::Color32::WHITE
                                            } else {
                                                pal.text_main
                                            }),
                                    )
                                    .fill(if active {
                                        pal.accent
                                    } else {
                                        pal.btn_inactive
                                    })
                                    .min_size(egui::vec2(bw5, 23.0)),
                                )
                                .on_hover_text(aura_mode_name(m_id))
                                .clicked()
                            {
                                self.settings.aura_mode = m_id;
                                self.send_current_aura(true);
                                send_osd(&format!("Aura Mode: {}", aura_mode_name(m_id)));
                            }
                        }
                    });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.color_edit_button_srgb(&mut self.settings.rgb_color);
                        ui.add_space(2.0);
                        for &(_, rgb) in COLOR_PRESETS.iter().take(6) {
                            let is_sel = self.settings.rgb_color == rgb;
                            let (dot, resp) = ui.allocate_exact_size(
                                egui::vec2(20.0, 20.0),
                                egui::Sense::click(),
                            );
                            let col = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                            ui.painter().circle_filled(dot.center(), 7.5, col);
                            if is_sel {
                                ui.painter().circle_stroke(
                                    dot.center(),
                                    9.0,
                                    egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
                                );
                            }
                            if resp.clicked() {
                                self.settings.rgb_color = rgb;
                                self.send_current_aura(true);
                            }
                        }
                    });
                    if self.settings.rgb_color != self.last_rgb_color
                        && self.last_rgb_send.elapsed() >= Duration::from_millis(120)
                    {
                        self.send_current_aura(true);
                    }
                });
            });
        });

        ui.add_space(7.0);

        // BOTTOM FULL-WIDTH LIVE THERMAL CHART
        draw_card_compact(ui, pal, |ui| {
            draw_thermal_chart(
                ui,
                &stats.cpu_history,
                &stats.gpu_history,
                stats.cpu_temp,
                stats.gpu_temp,
                gpu_eco,
                118.0,
                pal,
            );
        });
    }

    // ==================== LAYOUT 2: SIDEBAR DASHBOARD (4 CIRCULAR ARC GAUGES) ====================

    fn render_dashboard_sidebar(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        stats: &HardwareStats,
        gpu_eco: u32,
        gpu_switching: bool,
        current_hz: u32,
        max_hz: u32,
        trip_mode_100: bool,
    ) {
        // 1. TOP 4 CIRCULAR VECTOR GAUGES
        let gap = 7.0;
        let gauge_w = (ui.available_width() - gap * 3.0) / 4.0;
        ui.horizontal(|ui| {
            circular_gauge_card(
                ui,
                "CPU TEMP",
                &format!("{}°C", stats.cpu_temp),
                &format!("{:.0}% • {} RPM", stats.cpu_usage, stats.cpu_fan_rpm),
                (stats.cpu_temp as f32 / 100.0).clamp(0.0, 1.0),
                temp_color(stats.cpu_temp, pal),
                pal,
                gauge_w,
            );

            let (gpu_main, gpu_sub, gpu_frac, gpu_col) = if gpu_eco == 1 {
                ("Eco".to_string(), "dGPU Off (0W)".to_string(), 0.05, pal.ok)
            } else {
                (
                    format!("{}°C", stats.gpu_temp),
                    format!("{:.0}W • {} RPM", stats.gpu_power_w, stats.gpu_fan_rpm),
                    (stats.gpu_temp as f32 / 100.0).clamp(0.0, 1.0),
                    temp_color(stats.gpu_temp, pal),
                )
            };
            circular_gauge_card(
                ui,
                "GPU TEMP",
                &gpu_main,
                &gpu_sub,
                gpu_frac,
                gpu_col,
                pal,
                gauge_w,
            );

            circular_gauge_card(
                ui,
                "MEMORY",
                &format!("{}%", stats.ram_load_pct),
                &format!("{:.1}/{:.0} GB", stats.ram_used_gb, stats.ram_total_gb),
                stats.ram_load_pct as f32 / 100.0,
                pal.accent,
                pal,
                gauge_w,
            );

            let bat_col = power_draw_color(stats.ac_online, stats.battery_rate_w, pal);
            let bat_sub = if stats.ac_online {
                if stats.battery_rate_w > 1.2 {
                    format!("AC +{:.1}W", stats.battery_rate_w)
                } else {
                    "AC Plugged".to_string()
                }
            } else {
                let draw = (-stats.battery_rate_w).max(0.0);
                match stats.battery_est_secs {
                    Some(secs) => format!("{} • -{:.0}W", format_duration_hm(secs), draw),
                    None => format!("-{:.1}W", draw),
                }
            };
            circular_gauge_card(
                ui,
                if stats.ac_online { "POWER (AC)" } else { "BATTERY" },
                &format!("{}%", stats.battery_pct),
                &bat_sub,
                stats.battery_pct as f32 / 100.0,
                bat_col,
                pal,
                gauge_w,
            );
        });

        ui.add_space(7.0);

        // 2. COMPACT 2-COLUMN CONTROLS
        self.render_dashboard_compact(
            ui,
            pal,
            stats,
            gpu_eco,
            gpu_switching,
            current_hz,
            max_hz,
            trip_mode_100,
        );
    }

    // ==================== REUSABLE DASHBOARD WIDGETS ====================

    fn render_super_eco_bar(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        gpu_eco: u32,
        gpu_switching: bool,
        current_hz: u32,
    ) {
        let is_super_eco_active = self.settings.perf_mode == 2
            && gpu_eco == 1
            && current_hz <= 65
            && self.settings.kbd_level == 0;
        egui::Frame::none()
            .fill(pal.surface)
            .stroke(egui::Stroke::new(
                1.0_f32,
                if is_super_eco_active {
                    pal.ok
                } else {
                    pal.card_border
                },
            ))
            .rounding(egui::Rounding::same(pal.rounding))
            .inner_margin(egui::Margin::symmetric(10.0, 6.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Quick Macro: Super Eco")
                            .size(11.8)
                            .strong()
                            .color(if is_super_eco_active {
                                pal.ok
                            } else {
                                pal.text_main
                            }),
                    );
                    ui.label(
                        egui::RichText::new("Silent + Eco + 60 Hz + Kbd Off")
                            .size(11.0)
                            .color(pal.text_sub),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = if is_super_eco_active {
                            "Active"
                        } else {
                            "Apply Preset"
                        };
                        if ui
                            .add_enabled(
                                !gpu_switching,
                                egui::Button::new(
                                    egui::RichText::new(label).size(11.2).strong().color(
                                        if is_super_eco_active {
                                            egui::Color32::WHITE
                                        } else {
                                            pal.text_main
                                        },
                                    ),
                                )
                                .fill(if is_super_eco_active {
                                    egui::Color32::from_rgb(35, 165, 88)
                                } else {
                                    pal.btn_inactive
                                }),
                            )
                            .clicked()
                        {
                            self.apply_super_eco(gpu_eco);
                        }
                    });
                });
            });
    }

    fn render_display_controls_row(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        current_hz: u32,
        max_hz: u32,
    ) {
        ui.horizontal(|ui| {
            let is_60 = current_hz <= 65;
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new("60 Hz")
                            .size(11.5)
                            .strong()
                            .color(if is_60 {
                                egui::Color32::WHITE
                            } else {
                                pal.text_main
                            }),
                    )
                    .fill(if is_60 {
                        egui::Color32::from_rgb(35, 165, 88)
                    } else {
                        pal.btn_inactive
                    })
                    .min_size(egui::vec2(58.0, 25.0)),
                )
                .clicked()
            {
                if let Ok(hz) = set_display_refresh_rate(60) {
                    if let Ok(mut s) = self.shared.lock() {
                        s.current_hz = hz;
                        s.status_msg = "Display refresh rate set to 60 Hz.".into();
                    }
                    send_osd("Display: 60 Hz");
                }
            }

            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(format!("{} Hz", max_hz))
                            .size(11.5)
                            .strong()
                            .color(if !is_60 {
                                egui::Color32::WHITE
                            } else {
                                pal.text_main
                            }),
                    )
                    .fill(if !is_60 { pal.accent } else { pal.btn_inactive })
                    .min_size(egui::vec2(62.0, 25.0)),
                )
                .clicked()
            {
                if let Ok(hz) = set_display_refresh_rate(max_hz) {
                    if let Ok(mut s) = self.shared.lock() {
                        s.current_hz = hz;
                        s.status_msg = format!("Display refresh rate set to {} Hz.", hz);
                    }
                    send_osd(&format!("Display: {} Hz", hz));
                }
            }

            if self.panel_overdrive_supported {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut od = self.panel_overdrive_enabled;
                    if toggle_switch(ui, &mut od, true, pal) {
                        self.toggle_panel_overdrive(od);
                    }
                    ui.label(
                        egui::RichText::new("Overdrive 3ms")
                            .size(11.0)
                            .color(pal.text_sub),
                    );
                });
            }
        });
    }

    fn apply_battery_limit(&mut self, limit: u32, with_osd: bool) {
        let limit = limit.clamp(40, 100);
        self.settings.battery_limit = limit;
        let _ = acpi::acpi_set(DEV_BATTERY_LIMIT, limit);
        if let Ok(mut s) = self.shared.lock() {
            s.trip_mode_100 = false;
            s.status_msg = format!("Battery charge limit set to {}%.", limit);
        }
        self.settings.save();
        daemon::send_ipc_command(&format!("TRIP:0:{}", limit));
        if with_osd {
            send_osd(&format!("Battery Limit: {}%", limit));
        }
    }

    fn toggle_trip_mode_100(&mut self, trip_mode_100: bool) {
        let next_trip = !trip_mode_100;
        if next_trip {
            let prev = self.settings.battery_limit.min(80);
            self.settings.battery_limit = 100;
            let _ = acpi::acpi_set(DEV_BATTERY_LIMIT, 100);
            if let Ok(mut s) = self.shared.lock() {
                s.saved_limit_before_trip = prev;
                s.trip_mode_100 = true;
                s.status_msg = format!(
                    "Trip Mode ON: Charging to 100% once (will restore {}%).",
                    prev
                );
            }
            daemon::send_ipc_command(&format!("TRIP:1:{}", prev));
            send_osd("Trip Mode: Charge 100% Once");
        } else {
            let restore = self
                .shared
                .lock()
                .map(|s| s.saved_limit_before_trip)
                .unwrap_or(80);
            self.settings.battery_limit = restore;
            let _ = acpi::acpi_set(DEV_BATTERY_LIMIT, restore);
            if let Ok(mut s) = self.shared.lock() {
                s.trip_mode_100 = false;
                s.status_msg = format!("Trip Mode OFF: Restored {}% charge limit.", restore);
            }
            daemon::send_ipc_command(&format!("TRIP:0:{}", restore));
        }
        self.settings.save();
    }

    fn render_battery_care_controls(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        trip_mode_100: bool,
    ) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("Limit: {}%", self.settings.battery_limit))
                    .size(12.0)
                    .strong(),
            );
            let slider =
                egui::Slider::new(&mut self.settings.battery_limit, 40..=100).show_value(false);
            if ui.add(slider).changed() {
                self.apply_battery_limit(self.settings.battery_limit, false);
            }

            for preset in [60u32, 80, 100] {
                let active = self.settings.battery_limit == preset && !trip_mode_100;
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new(format!("{}%", preset))
                                .size(11.2)
                                .color(if active {
                                    egui::Color32::WHITE
                                } else {
                                    pal.text_main
                                }),
                        )
                        .fill(if active { pal.accent } else { pal.btn_inactive })
                        .min_size(egui::vec2(42.0, 24.0)),
                    )
                    .clicked()
                {
                    self.apply_battery_limit(preset, true);
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let trip_btn = egui::Button::new(
                    egui::RichText::new(if trip_mode_100 {
                        "100% Trip: ON"
                    } else {
                        "Charge 100% Once"
                    })
                    .size(11.0)
                    .strong()
                    .color(if trip_mode_100 {
                        egui::Color32::WHITE
                    } else {
                        pal.text_main
                    }),
                )
                .fill(if trip_mode_100 {
                    egui::Color32::from_rgb(35, 165, 88)
                } else {
                    pal.btn_inactive
                });

                if ui
                    .add(trip_btn)
                    .on_hover_text(
                        "Temporarily raises charge limit to 100%, then restores your previous limit when unplugged.",
                    )
                    .clicked()
                {
                    self.toggle_trip_mode_100(trip_mode_100);
                }
            });
        });
    }

    fn render_quick_keyboard_row(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        ui.horizontal(|ui| {
            let (bar_rect, _) =
                ui.allocate_exact_size(egui::vec2(3.5, 14.0), egui::Sense::hover());
            ui.painter().rect_filled(bar_rect, 2.0, pal.accent);
            ui.label(egui::RichText::new("Keyboard").size(12.5).strong());

            for (lvl, short) in [(0u8, "Off"), (1, "33%"), (2, "66%"), (3, "100%")] {
                let active = self.settings.kbd_level == lvl;
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new(short)
                                .size(11.2)
                                .strong()
                                .color(if active {
                                    egui::Color32::WHITE
                                } else {
                                    pal.text_main
                                }),
                        )
                        .fill(if active { pal.accent } else { pal.btn_inactive })
                        .min_size(egui::vec2(44.0, 24.0)),
                    )
                    .clicked()
                {
                    self.send_brightness_only(lvl);
                    send_osd(&format!("Keyboard Brightness: {}", kbd_level_name(lvl)));
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(egui::RichText::new("Aura Studio ->").size(11.2))
                            .fill(pal.btn_inactive),
                    )
                    .clicked()
                {
                    self.page = ViewPage::Lighting;
                }

                let [r, g, b] = self.settings.rgb_color;
                ui.label(
                    egui::RichText::new(aura_mode_name(self.settings.aura_mode))
                        .size(11.2)
                        .color(pal.text_sub),
                );
                let (dot_rect, _) =
                    ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                ui.painter().circle_filled(
                    dot_rect.center(),
                    5.5,
                    egui::Color32::from_rgb(r, g, b),
                );
                ui.painter().circle_stroke(
                    dot_rect.center(),
                    5.5,
                    egui::Stroke::new(1.0_f32, pal.card_border),
                );
            });
        });
    }

    // ==================== COOLING PAGE ====================

    fn render_cooling(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, stats: &HardwareStats) {
        let mut changed = false;
        let mut fan_mode = self.settings.fan_mode;
        let mut man_cpu = self.settings.manual_cpu_pct;
        let mut man_gpu = self.settings.manual_gpu_pct;
        let thermal_warn = fan_mode == 1 && (stats.cpu_temp >= 78 || stats.gpu_temp >= 78);

        // 1. MASTER FAN CONTROL MODE
        draw_card(ui, pal, |ui| {
            let badge = if thermal_warn {
                ("SAFETY OVERRIDE >=78°C", pal.danger)
            } else {
                ("Thermal Guard Active", pal.ok)
            };
            section_header(ui, "Fan Control Mode", Some(badge), pal);
            ui.add_space(6.0);

            let w = (ui.available_width() - 14.0) / 3.0;
            ui.horizontal(|ui| {
                if clickable_mode_tile(
                    ui,
                    "BIOS Auto",
                    "Factory Profile Curve",
                    fan_mode == 0,
                    true,
                    egui::Color32::from_rgb(35, 165, 88),
                    pal,
                    egui::vec2(w, 46.0),
                ) {
                    fan_mode = 0;
                    changed = true;
                    let _ = acpi::acpi_set(DEV_PERF_MODE, self.settings.perf_mode);
                    send_osd("Fans: BIOS Auto");
                }

                if clickable_mode_tile(
                    ui,
                    "Manual Speed",
                    "Fixed Duty Cycle %",
                    fan_mode == 1,
                    true,
                    pal.accent,
                    pal,
                    egui::vec2(w, 46.0),
                ) {
                    fan_mode = 1;
                    changed = true;
                    send_osd("Fans: Manual Speed");
                }

                if clickable_mode_tile(
                    ui,
                    "Custom Curve",
                    "Interactive 8-Point",
                    fan_mode == 2,
                    true,
                    egui::Color32::from_rgb(45, 130, 225),
                    pal,
                    egui::vec2(w, 46.0),
                ) {
                    fan_mode = 2;
                    changed = true;
                    send_osd("Fans: Custom Curve");
                }
            });
        });

        ui.add_space(7.0);

        // 2. MODE-SPECIFIC FAN CONTROLS
        if fan_mode == 0 {
            draw_card(ui, pal, |ui| {
                section_header(
                    ui,
                    "Factory BIOS Control Active",
                    Some((
                        &format!(
                            "CPU {} RPM  •  GPU {} RPM",
                            stats.cpu_fan_rpm, stats.gpu_fan_rpm
                        ),
                        pal.ok,
                    )),
                    pal,
                );
                ui.add_space(5.0);
                ui.label(
                    egui::RichText::new(
                        "Fans are fully managed by ASUS EC/BIOS based on your active Operating Profile (Silent / Performance / Turbo). Switch to Manual Speed or Custom Curve above to override.",
                    )
                    .size(11.8)
                    .color(pal.text_sub),
                );
            });
        } else if fan_mode == 1 {
            draw_card(ui, pal, |ui| {
                section_header(
                    ui,
                    "Manual Fixed Fan Speed",
                    Some((
                        if thermal_warn {
                            "Overridden to >=85% until <=72°C"
                        } else {
                            "Auto-boosts >=78°C (active in daemon)"
                        },
                        if thermal_warn {
                            pal.danger
                        } else {
                            pal.text_sub
                        },
                    )),
                    pal,
                );
                ui.add_space(7.0);

                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("CPU Fan:").size(12.2).strong());
                    if ui
                        .add(egui::Slider::new(&mut man_cpu, 0..=100).suffix("%"))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!("{} RPM", stats.cpu_fan_rpm))
                                .size(12.0)
                                .strong()
                                .color(pal.accent),
                        );
                    });
                });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("GPU Fan:").size(12.2).strong());
                    if ui
                        .add(egui::Slider::new(&mut man_gpu, 0..=100).suffix("%"))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!("{} RPM", stats.gpu_fan_rpm))
                                .size(12.0)
                                .strong()
                                .color(pal.ok),
                        );
                    });
                });

                ui.add_space(7.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Presets:").size(11.5).color(pal.text_sub));
                    for (pct, label) in [
                        (25u8, "Quiet 25%"),
                        (50, "Balanced 50%"),
                        (75, "Cool 75%"),
                        (100, "Max 100%"),
                    ] {
                        if ui.button(label).clicked() {
                            man_cpu = pct;
                            man_gpu = pct;
                            changed = true;
                        }
                    }
                });
            });
        } else {
            draw_card(ui, pal, |ui| {
                ui.horizontal(|ui| {
                    let (bar_rect, _) =
                        ui.allocate_exact_size(egui::vec2(3.5, 14.0), egui::Sense::hover());
                    ui.painter().rect_filled(bar_rect, 2.0, pal.accent);
                    ui.label(
                        egui::RichText::new("Interactive Fan Curve (Drag Points)")
                            .size(12.8)
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("Load BIOS")
                            .on_hover_text("Read real factory fan curve from ROG BIOS")
                            .clicked()
                        {
                            if let Some(c) = acpi::read_factory_fan_curve(DEV_CPU_FAN_CURVE) {
                                self.settings.cpu_curve = c;
                                changed = true;
                            }
                            if let Some(g) = acpi::read_factory_fan_curve(DEV_GPU_FAN_CURVE) {
                                self.settings.gpu_curve = g;
                                changed = true;
                            }
                        }
                        if ui.small_button("Max").clicked() {
                            self.settings.cpu_curve = [40, 50, 65, 75, 85, 95, 100, 100];
                            self.settings.gpu_curve = [40, 50, 65, 75, 85, 95, 100, 100];
                            changed = true;
                        }
                        if ui.small_button("Balanced").clicked() {
                            self.settings.cpu_curve = [20, 30, 40, 50, 65, 80, 90, 100];
                            self.settings.gpu_curve = [20, 30, 45, 55, 70, 85, 95, 100];
                            changed = true;
                        }
                        if ui.small_button("Silent").clicked() {
                            self.settings.cpu_curve = [0, 15, 25, 35, 55, 70, 90, 100];
                            self.settings.gpu_curve = [0, 15, 25, 40, 60, 75, 90, 100];
                            changed = true;
                        }
                    });
                });

                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    let is_cpu = self.curve_target == CurveTarget::Cpu;
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(format!(
                                    "Editing: CPU Curve ({}°C • {} RPM)",
                                    stats.cpu_temp, stats.cpu_fan_rpm
                                ))
                                .size(11.3)
                                .strong()
                                .color(if is_cpu {
                                    egui::Color32::WHITE
                                } else {
                                    pal.text_main
                                }),
                            )
                            .fill(if is_cpu {
                                egui::Color32::from_rgb(235, 55, 72)
                            } else {
                                pal.btn_inactive
                            }),
                        )
                        .clicked()
                    {
                        self.curve_target = CurveTarget::Cpu;
                    }

                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(format!(
                                    "Editing: GPU Curve ({}°C • {} RPM)",
                                    stats.gpu_temp, stats.gpu_fan_rpm
                                ))
                                .size(11.3)
                                .strong()
                                .color(if !is_cpu {
                                    egui::Color32::WHITE
                                } else {
                                    pal.text_main
                                }),
                            )
                            .fill(if !is_cpu {
                                egui::Color32::from_rgb(38, 175, 95)
                            } else {
                                pal.btn_inactive
                            }),
                        )
                        .clicked()
                    {
                        self.curve_target = CurveTarget::Gpu;
                    }
                });

                ui.add_space(5.0);
                let canvas_size = egui::vec2(ui.available_width(), 165.0);
                let (rect, response) =
                    ui.allocate_exact_size(canvas_size, egui::Sense::click_and_drag());
                let painter = ui.painter_at(rect);

                painter.rect_filled(rect, 6.0, pal.surface);
                painter.rect_stroke(rect, 6.0, egui::Stroke::new(1.0_f32, pal.card_border));

                let left = rect.left() + 36.0;
                let right = rect.right() - 16.0;
                let top = rect.top() + 14.0;
                let bottom = rect.bottom() - 22.0;
                let w = (right - left).max(10.0);
                let h = (bottom - top).max(10.0);

                for pct in [0u8, 25, 50, 75, 100] {
                    let y = bottom - (pct as f32 / 100.0) * h;
                    painter.line_segment(
                        [egui::pos2(left, y), egui::pos2(right, y)],
                        egui::Stroke::new(0.8_f32, pal.card_border),
                    );
                    painter.text(
                        egui::pos2(rect.left() + 4.0, y),
                        egui::Align2::LEFT_CENTER,
                        format!("{}%", pct),
                        egui::FontId::proportional(9.8),
                        pal.text_sub,
                    );
                }

                for (i, &t) in CURVE_TEMPS.iter().enumerate() {
                    let x = left + (i as f32 / 7.0) * w;
                    painter.line_segment(
                        [egui::pos2(x, top), egui::pos2(x, bottom)],
                        egui::Stroke::new(
                            0.6_f32,
                            egui::Color32::from_rgba_unmultiplied(128, 128, 145, 45),
                        ),
                    );
                    painter.text(
                        egui::pos2(x, rect.bottom() - 9.0),
                        egui::Align2::CENTER_CENTER,
                        format!("{}°", t),
                        egui::FontId::proportional(10.0),
                        pal.text_sub,
                    );
                }

                let live_temp = match self.curve_target {
                    CurveTarget::Cpu => stats.cpu_temp,
                    CurveTarget::Gpu => stats.gpu_temp,
                };
                if (30..=100).contains(&live_temp) {
                    let tx = left + ((live_temp as f32 - 30.0) / 70.0) * w;
                    painter.line_segment(
                        [egui::pos2(tx, top), egui::pos2(tx, bottom)],
                        egui::Stroke::new(1.5_f32, pal.warn),
                    );
                }

                if response.dragged() || response.clicked() {
                    if let Some(pos) = response.interact_pointer_pos() {
                        let ratio_x = ((pos.x - left) / w).clamp(0.0, 1.0);
                        let idx = ((ratio_x * 7.0).round() as usize).min(7);
                        let ratio_y = ((bottom - pos.y) / h).clamp(0.0, 1.0);
                        let mut val = (ratio_y * 100.0).round() as u8;

                        let min_v = if CURVE_TEMPS[idx] >= 85 {
                            90
                        } else if CURVE_TEMPS[idx] >= 75 {
                            70
                        } else {
                            0
                        };
                        val = val.clamp(min_v, 100);

                        let target_curve = match self.curve_target {
                            CurveTarget::Cpu => &mut self.settings.cpu_curve,
                            CurveTarget::Gpu => &mut self.settings.gpu_curve,
                        };
                        if target_curve[idx] != val {
                            target_curve[idx] = val;
                            changed = true;
                        }
                    }
                }

                let cpu_col = egui::Color32::from_rgb(240, 62, 82);
                let gpu_col = egui::Color32::from_rgb(46, 204, 113);

                let draw_curve = |curve: &[u8; 8], col: egui::Color32, active: bool| {
                    let stroke_col = if active {
                        col
                    } else {
                        egui::Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 80)
                    };
                    let pts: Vec<egui::Pos2> = (0..8)
                        .map(|i| {
                            let x = left + (i as f32 / 7.0) * w;
                            let y = bottom - (curve[i] as f32 / 100.0) * h;
                            egui::pos2(x, y)
                        })
                        .collect();
                    for win in pts.windows(2) {
                        painter.line_segment(
                            [win[0], win[1]],
                            egui::Stroke::new(if active { 2.5_f32 } else { 1.4_f32 }, stroke_col),
                        );
                    }
                    for (i, p) in pts.iter().enumerate() {
                        painter.circle_filled(*p, if active { 5.2 } else { 2.8 }, stroke_col);
                        if active {
                            painter.circle_stroke(
                                *p,
                                5.2,
                                egui::Stroke::new(1.2_f32, egui::Color32::WHITE),
                            );
                            painter.text(
                                egui::pos2(p.x, (p.y - 12.0).max(top + 4.0)),
                                egui::Align2::CENTER_CENTER,
                                format!("{}%", curve[i]),
                                egui::FontId::proportional(9.5),
                                pal.text_main,
                            );
                        }
                    }
                };

                match self.curve_target {
                    CurveTarget::Cpu => {
                        draw_curve(&self.settings.gpu_curve, gpu_col, false);
                        draw_curve(&self.settings.cpu_curve, cpu_col, true);
                    }
                    CurveTarget::Gpu => {
                        draw_curve(&self.settings.cpu_curve, cpu_col, false);
                        draw_curve(&self.settings.gpu_curve, gpu_col, true);
                    }
                }

                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "Click or drag points directly on the chart. Safety floor enforced (>=80°C min 70%, >=90°C min 90%).",
                    )
                    .size(10.6)
                    .color(pal.text_sub),
                );
            });
        }

        if changed {
            self.settings.fan_mode = fan_mode;
            self.settings.manual_cpu_pct = man_cpu;
            self.settings.manual_gpu_pct = man_gpu;
            if fan_mode == 1 {
                let _ = acpi::acpi_set_fan_curve(DEV_CPU_FAN_CURVE, &CURVE_TEMPS, &[man_cpu; 8]);
                let _ = acpi::acpi_set_fan_curve(DEV_GPU_FAN_CURVE, &CURVE_TEMPS, &[man_gpu; 8]);
            } else if fan_mode == 2 {
                self.settings.cpu_curve =
                    acpi::sanitize_fan_curve(&CURVE_TEMPS, &self.settings.cpu_curve);
                self.settings.gpu_curve =
                    acpi::sanitize_fan_curve(&CURVE_TEMPS, &self.settings.gpu_curve);
                let _ = acpi::acpi_set_fan_curve(
                    DEV_CPU_FAN_CURVE,
                    &CURVE_TEMPS,
                    &self.settings.cpu_curve,
                );
                let _ = acpi::acpi_set_fan_curve(
                    DEV_GPU_FAN_CURVE,
                    &CURVE_TEMPS,
                    &self.settings.gpu_curve,
                );
            }
            self.settings.save();
            daemon::send_ipc_command("RELOAD");
        }

        ui.add_space(7.0);

        // 3. CPU TURBO BOOST
        draw_card(ui, pal, |ui| {
            section_header(
                ui,
                "CPU Turbo Boost",
                Some(("Lowers temps up to 15°C when Disabled", pal.text_sub)),
                pal,
            );
            ui.add_space(6.0);
            let w = (ui.available_width() - 14.0) / 3.0;
            ui.horizontal(|ui| {
                for (b_id, b_title, b_sub) in [
                    (0u8, "Disabled", "Base Clock • Coolest"),
                    (1, "Efficient", "Smart Boost • Balanced"),
                    (2, "Aggressive", "Full Boost (Default)"),
                ] {
                    if clickable_mode_tile(
                        ui,
                        b_title,
                        b_sub,
                        self.settings.cpu_boost == b_id,
                        true,
                        pal.accent,
                        pal,
                        egui::vec2(w, 44.0),
                    ) {
                        self.settings.cpu_boost = b_id;
                        self.settings.save();
                        set_cpu_turbo_boost(b_id);
                        if let Ok(mut s) = self.shared.lock() {
                            s.status_msg = format!("CPU Turbo Boost set to {}.", b_title);
                        }
                        send_osd(&format!("CPU Boost: {}", b_title));
                    }
                }
            });
        });

        // 4. RYZEN CPU POWER LIMITS (SPL & sPPT)
        if self.cpu_ppt_supported {
            ui.add_space(7.0);
            draw_card(ui, pal, |ui| {
                ui.horizontal(|ui| {
                    let (bar_rect, _) =
                        ui.allocate_exact_size(egui::vec2(3.5, 14.0), egui::Sense::hover());
                    ui.painter().rect_filled(bar_rect, 2.0, pal.accent);
                    ui.label(
                        egui::RichText::new("CPU Power Limits (SPL / sPPT)")
                            .size(12.8)
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut en = self.settings.ppt_enabled;
                        if toggle_switch(ui, &mut en, true, pal) {
                            self.settings.ppt_enabled = en;
                            self.settings.save();
                            if en {
                                let _ = acpi::set_cpu_ppt(
                                    self.settings.ppt_spl_w,
                                    self.settings.ppt_sppt_w,
                                );
                                if let Ok(mut s) = self.shared.lock() {
                                    s.status_msg = format!(
                                        "CPU PPT Applied: SPL {}W / sPPT {}W.",
                                        self.settings.ppt_spl_w, self.settings.ppt_sppt_w
                                    );
                                }
                            } else {
                                let _ = acpi::acpi_set(DEV_PERF_MODE, self.settings.perf_mode);
                                if let Ok(mut s) = self.shared.lock() {
                                    s.status_msg = "CPU PPT reset to active profile defaults.".into();
                                }
                            }
                        }
                        ui.label(
                            egui::RichText::new(if self.settings.ppt_enabled {
                                "Custom Active"
                            } else {
                                "Profile Default"
                            })
                            .size(11.0)
                            .color(if self.settings.ppt_enabled {
                                pal.ok
                            } else {
                                pal.text_sub
                            }),
                        );
                    });
                });

                if self.settings.ppt_enabled {
                    ui.add_space(6.0);
                    let mut ppt_changed = false;
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Sustained (SPL):").size(11.8));
                        if ui
                            .add(
                                egui::Slider::new(&mut self.settings.ppt_spl_w, 15..=80)
                                    .suffix(" W"),
                            )
                            .changed()
                        {
                            if self.settings.ppt_sppt_w < self.settings.ppt_spl_w {
                                self.settings.ppt_sppt_w = self.settings.ppt_spl_w;
                            }
                            ppt_changed = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Short Boost (sPPT):").size(11.8));
                        if ui
                            .add(
                                egui::Slider::new(&mut self.settings.ppt_sppt_w, 15..=80)
                                    .suffix(" W"),
                            )
                            .changed()
                        {
                            if self.settings.ppt_sppt_w < self.settings.ppt_spl_w {
                                self.settings.ppt_sppt_w = self.settings.ppt_spl_w;
                            }
                            ppt_changed = true;
                        }
                    });
                    if ppt_changed {
                        let _ =
                            acpi::set_cpu_ppt(self.settings.ppt_spl_w, self.settings.ppt_sppt_w);
                        self.settings.save();
                        if let Ok(mut s) = self.shared.lock() {
                            s.status_msg = format!(
                                "CPU Power Limits: SPL {}W / sPPT {}W.",
                                self.settings.ppt_spl_w, self.settings.ppt_sppt_w
                            );
                        }
                    }
                }
            });
        }
    }

    // ==================== LIGHTING PAGE ====================

    fn render_lighting(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, hid_status: &str) {
        draw_card(ui, pal, |ui| {
            let ok_col =
                if !hid_status.starts_with("Disconnected") && !hid_status.starts_with("HID ") {
                    pal.ok
                } else {
                    pal.warn
                };
            section_header(
                ui,
                "Keyboard Backlight & Aura",
                Some((hid_status, ok_col)),
                pal,
            );
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Live Brightness (Event-Driven Registry Sync)")
                        .size(11.3)
                        .color(pal.text_sub),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("Wake / Reset Lights")
                        .on_hover_text(
                            "Re-enables Top Keyboard + Lightbar power zones and refreshes Aura controller",
                        )
                        .clicked()
                    {
                        self.settings.kbd_zone_enabled = true;
                        if self.settings.kbd_level == 0 {
                            self.settings.kbd_level = 3;
                        }
                        self.settings.save();
                        daemon::send_ipc_command("WAKE_RESET");
                        send_osd("Keyboard Lights Restored");
                    }
                });
            });
            ui.add_space(3.0);
            let bw4 = (ui.available_width() - 21.0) / 4.0;
            ui.horizontal(|ui| {
                for (lvl, name) in [
                    (0u8, "Off (0%)"),
                    (1, "Low (33%)"),
                    (2, "Med (66%)"),
                    (3, "Max (100%)"),
                ] {
                    let active = self.settings.kbd_level == lvl;
                    let btn = egui::Button::new(
                        egui::RichText::new(name)
                            .size(11.8)
                            .strong()
                            .color(if active {
                                egui::Color32::WHITE
                            } else {
                                pal.text_main
                            }),
                    )
                    .fill(if active { pal.accent } else { pal.btn_inactive })
                    .min_size(egui::vec2(bw4, 28.0));

                    if ui.add(btn).clicked() {
                        self.send_brightness_only(lvl);
                        send_osd(&format!("Keyboard Brightness: {}", name));
                    }
                }
            });

            ui.add_space(7.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Aura Effect (Fn+F4)").size(11.3).color(pal.text_sub));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for (spd_id, spd_name) in [(2u8, "Fast"), (1, "Med"), (0, "Slow")] {
                        let active = self.settings.aura_speed == spd_id;
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(spd_name)
                                        .size(10.8)
                                        .color(if active {
                                            egui::Color32::WHITE
                                        } else {
                                            pal.text_main
                                        }),
                                )
                                .fill(if active { pal.accent } else { pal.btn_inactive }),
                            )
                            .clicked()
                        {
                            self.settings.aura_speed = spd_id;
                            self.send_current_aura(true);
                        }
                    }
                    ui.label(egui::RichText::new("Speed:").size(11.2).color(pal.text_sub));
                });
            });

            ui.add_space(3.0);
            let bw5 = (ui.available_width() - 28.0) / 5.0;
            ui.horizontal(|ui| {
                for (m_id, m_name) in [
                    (0u8, "Static"),
                    (1, "Breathing"),
                    (2, "Cycle"),
                    (3, "Rainbow"),
                    (4, "Strobe"),
                ] {
                    let active = self.settings.aura_mode == m_id;
                    let btn = egui::Button::new(
                        egui::RichText::new(m_name)
                            .size(11.5)
                            .strong()
                            .color(if active {
                                egui::Color32::WHITE
                            } else {
                                pal.text_main
                            }),
                    )
                    .fill(if active { pal.accent } else { pal.btn_inactive })
                    .min_size(egui::vec2(bw5, 27.0));

                    if ui.add(btn).clicked() {
                        self.settings.aura_mode = m_id;
                        self.send_current_aura(true);
                        send_osd(&format!("Aura Mode: {}", aura_mode_name(m_id)));
                    }
                }
            });
        });

        ui.add_space(7.0);

        // 2. COLOR PALETTE & 12 PRESETS
        draw_card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                let (bar_rect, _) =
                    ui.allocate_exact_size(egui::vec2(3.5, 14.0), egui::Sense::hover());
                ui.painter().rect_filled(bar_rect, 2.0, pal.accent);
                ui.label(egui::RichText::new("Color Palette").size(12.8).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.color_edit_button_srgb(&mut self.settings.rgb_color);
                    let [r, g, b] = self.settings.rgb_color;
                    ui.label(
                        egui::RichText::new(format!("Primary #{:02X}{:02X}{:02X}", r, g, b))
                            .size(11.0)
                            .color(pal.text_sub),
                    );
                    if self.settings.aura_mode == 1 {
                        ui.separator();
                        ui.color_edit_button_srgb(&mut self.settings.rgb_color2);
                        ui.label(
                            egui::RichText::new("Pulse Color 2:")
                                .size(11.0)
                                .color(pal.text_sub),
                        );
                    }
                });
            });

            if (self.settings.rgb_color != self.last_rgb_color
                || self.settings.rgb_color2 != self.last_rgb_color2)
                && self.last_rgb_send.elapsed() >= Duration::from_millis(120)
            {
                self.send_current_aura(true);
            }

            ui.add_space(6.0);
            let cw = (ui.available_width() - 21.0) / 4.0;
            for row in 0..3 {
                ui.horizontal(|ui| {
                    for col_idx in 0..4 {
                        let (name, rgb) = COLOR_PRESETS[row * 4 + col_idx];
                        let is_sel = self.settings.rgb_color == rgb;
                        let swatch_col = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);

                        let (rect, resp) =
                            ui.allocate_exact_size(egui::vec2(cw, 29.0), egui::Sense::click());
                        let bg = if is_sel {
                            pal.accent_soft
                        } else if resp.hovered() {
                            pal.btn_hover
                        } else {
                            pal.btn_inactive
                        };
                        let border = if is_sel { swatch_col } else { pal.card_border };
                        let painter = ui.painter();
                        painter.rect_filled(rect, pal.rounding, bg);
                        painter.rect_stroke(
                            rect,
                            pal.rounding,
                            egui::Stroke::new(if is_sel { 1.8_f32 } else { 1.0_f32 }, border),
                        );
                        painter.circle_filled(
                            egui::pos2(rect.left() + 14.0, rect.center().y),
                            6.2,
                            swatch_col,
                        );
                        painter.text(
                            egui::pos2(rect.left() + 25.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            name,
                            egui::FontId::proportional(11.3),
                            pal.text_main,
                        );

                        if resp.clicked() {
                            self.settings.rgb_color = rgb;
                            self.send_current_aura(true);
                        }
                    }
                });
                if row < 2 {
                    ui.add_space(4.0);
                }
            }
        });

        ui.add_space(7.0);

        // 3. LIGHTING ZONES, WINDOWS DYNAMIC LIGHTING & IDLE AUTO-OFF
        draw_card(ui, pal, |ui| {
            section_header(ui, "Lighting Zones & Power Saving", None, pal);
            ui.add_space(5.0);

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Top Keyboard Backlight (Awake)")
                        .size(11.8)
                        .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, &mut self.settings.kbd_zone_enabled, true, pal) {
                        self.send_aura_power();
                    }
                });
            });

            ui.add_space(3.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Chassis Lightbar (ROG Strix Underglow)")
                        .size(11.8)
                        .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, &mut self.settings.lightbar_enabled, true, pal) {
                        self.send_aura_power();
                    }
                });
            });

            ui.add_space(3.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Boot & Sleep Lighting Animation")
                        .size(11.8)
                        .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, &mut self.settings.aura_boot_sleep, true, pal) {
                        self.send_aura_power();
                    }
                });
            });

            ui.add_space(3.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Windows 11 Dynamic Lighting")
                        .size(11.8)
                        .strong(),
                );
                if self.win_dynamic_lighting_on {
                    badge_pill(ui, "Can conflict with Aura", pal.warn, pal);
                } else {
                    badge_pill(ui, "Off (Recommended)", pal.ok, pal);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut dl = self.win_dynamic_lighting_on;
                    if toggle_switch(ui, &mut dl, true, pal) && set_windows_dynamic_lighting(dl) {
                        self.win_dynamic_lighting_on = dl;
                        if !dl {
                            daemon::send_ipc_command("WAKE_RESET");
                        }
                        send_osd(if dl {
                            "Win Dynamic Lighting: ON"
                        } else {
                            "Win Dynamic Lighting: OFF"
                        });
                    }
                });
            });

            ui.add_space(5.0);
            ui.separator();
            ui.add_space(4.0);

            ui.horizontal(|ui| {
                ui.label("Auto-off backlight when idle (0 = Disabled):");
                if ui
                    .add(
                        egui::Slider::new(&mut self.settings.idle_kbd_off_mins, 0..=10)
                            .suffix(" min"),
                    )
                    .changed()
                {
                    self.settings.save();
                    daemon::send_ipc_command("RELOAD");
                }
            });
        });
    }

    // ==================== SETTINGS PAGE (LAYOUTS, STARTUP, BIOS, GITHUB UPDATE) ====================

    fn render_settings(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        stats: &HardwareStats,
        last_hid_code: u8,
        hid_status: &str,
        laptop_model: &str,
        update_state: &UpdateState,
    ) {
        // 1. INTERFACE LAYOUT & COLOR THEME
        draw_card(ui, pal, |ui| {
            section_header(
                ui,
                "Appearance & Interface Layout",
                Some((layout_name(self.settings.ui_layout), pal.accent)),
                pal,
            );
            ui.add_space(6.0);

            ui.label(
                egui::RichText::new("Dashboard Layout Style (switch anytime, saved automatically)")
                    .size(11.0)
                    .color(pal.text_sub),
            );
            ui.add_space(4.0);
            let lw = (ui.available_width() - 21.0) / 4.0;
            ui.horizontal(|ui| {
                for (l_id, l_title, l_sub) in [
                    (0u8, "Classic Tabs", "Familiar v7.4"),
                    (1, "Compact Deck", "2-Col Cockpit"),
                    (2, "Sidebar", "Arc Gauges"),
                    (3, "Win11 Fluent", "Soft Cards"),
                ] {
                    if clickable_mode_tile(
                        ui,
                        l_title,
                        l_sub,
                        self.settings.ui_layout == l_id,
                        true,
                        pal.accent,
                        pal,
                        egui::vec2(lw, 44.0),
                    ) && self.settings.ui_layout != l_id
                    {
                        self.settings.ui_layout = l_id;
                        self.settings.save();
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(
                            layout_window_size(l_id),
                        ));
                        if let Ok(mut s) = self.shared.lock() {
                            s.status_msg = format!("Layout switched to {}.", layout_name(l_id));
                        }
                    }
                }
            });

            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("Color Theme Palette")
                    .size(11.0)
                    .color(pal.text_sub),
            );
            ui.add_space(3.0);
            ui.horizontal_wrapped(|ui| {
                for (t_id, t_name) in [
                    (0u8, "ROG Crimson"),
                    (1, "Stealth Dark"),
                    (2, "Cyber Cyan"),
                    (3, "Slate Blue"),
                    (4, "Clean Light"),
                ] {
                    let active = self.settings.ui_theme == t_id;
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(t_name)
                                    .size(11.4)
                                    .strong()
                                    .color(if active {
                                        egui::Color32::WHITE
                                    } else {
                                        pal.text_main
                                    }),
                            )
                            .fill(if active { pal.accent } else { pal.btn_inactive }),
                        )
                        .clicked()
                    {
                        self.settings.ui_theme = t_id;
                        self.settings.save();
                    }
                }
            });
        });

        ui.add_space(6.0);

        // 2. STARTUP, TRAY & AUTOMATION
        draw_card(ui, pal, |ui| {
            section_header(
                ui,
                "Startup, Tray & Automation",
                Some(("Zero-OpenGL Daemon", pal.ok)),
                pal,
            );
            ui.add_space(5.0);

            let row_toggle = |ui: &mut egui::Ui, label: &str, desc: &str, val: &mut bool| -> bool {
                let mut changed = false;
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new(label).size(11.8).strong());
                        ui.label(egui::RichText::new(desc).size(10.5).color(pal.text_sub));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if toggle_switch(ui, val, true, pal) {
                            changed = true;
                        }
                    });
                });
                ui.add_space(3.0);
                changed
            };

            let mut sww = self.start_with_windows;
            if row_toggle(
                ui,
                "Start with Windows (Admin Task)",
                "Automatically start pure-Win32 tray daemon on Windows sign-in (~2-4 MB RAM, 0% CPU)",
                &mut sww,
            ) {
                match set_start_with_windows(sww) {
                    Ok(()) => {
                        self.start_with_windows = sww;
                        if let Ok(mut s) = self.shared.lock() {
                            s.status_msg = if sww {
                                "Start with Windows enabled (ROGControl_Admin).".into()
                            } else {
                                "Start with Windows disabled.".into()
                            };
                        }
                    }
                    Err(e) => {
                        if let Ok(mut s) = self.shared.lock() {
                            s.status_msg = e;
                        }
                    }
                }
            }

            if row_toggle(
                ui,
                "Minimize to Tray on Launch",
                "Start silently in System Tray without opening OpenGL UI until ROG Key / click",
                &mut self.settings.start_minimized,
            ) {
                self.settings.save();
                daemon::send_ipc_command("RELOAD");
            }

            if row_toggle(
                ui,
                "Auto-Switch Profile & Refresh Rate on AC / Battery",
                "Performance + Max Hz on AC, Silent + 60 Hz on Battery (active in background daemon)",
                &mut self.settings.auto_power_switch,
            ) {
                self.settings.save();
                daemon::send_ipc_command("RELOAD");
            }

            if row_toggle(
                ui,
                "Keep Window Always On Top",
                "Pin ROG Control Center above browsers and apps (saved across restarts)",
                &mut self.settings.always_on_top,
            ) {
                PIN_ALWAYS_ON_TOP.store(self.settings.always_on_top, Ordering::SeqCst);
                apply_topmost_state(self.settings.always_on_top);
                self.settings.save();
            }

            if row_toggle(
                ui,
                "Show On-Screen Display (OSD) Popups",
                "Display clean toast notification on Fn+F2/F3/F4/F5 and mode switches",
                &mut self.settings.show_osd,
            ) {
                SHOW_OSD_ENABLED.store(self.settings.show_osd, Ordering::SeqCst);
                self.settings.save();
                daemon::send_ipc_command("RELOAD");
            }

            if row_toggle(
                ui,
                "Auto-Stop Armoury Crate & ROG Live Service on Startup",
                "Stops conflicting ASUS bloatware while keeping AsusOptimization active",
                &mut self.settings.auto_kill_ac,
            ) {
                self.settings.save();
            }
        });

        ui.add_space(6.0);

        // 3. BIOS & FIRMWARE CONTROLS
        draw_card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                let (bar_rect, _) =
                    ui.allocate_exact_size(egui::vec2(3.5, 14.0), egui::Sense::hover());
                ui.painter().rect_filled(bar_rect, 2.0, pal.accent);
                ui.label(
                    egui::RichText::new("BIOS & Firmware Controls")
                        .size(12.8)
                        .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("Sync from BIOS")
                        .on_hover_text("Re-read current BIOS toggle states via ASUS ACPI")
                        .clicked()
                    {
                        self.refresh_bios_toggles();
                    }
                });
            });
            ui.add_space(6.0);

            // BIOS BOOT SOUND
            egui::Frame::none()
                .fill(pal.surface)
                .stroke(egui::Stroke::new(1.0_f32, pal.card_border))
                .rounding(egui::Rounding::same(pal.rounding))
                .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("BIOS Boot Sound (POST Logo Chime)")
                                        .size(12.0)
                                        .strong(),
                                );
                                if self.boot_sound_supported {
                                    badge_pill(
                                        ui,
                                        if self.boot_sound_enabled {
                                            "ON in BIOS"
                                        } else {
                                            "OFF in BIOS"
                                        },
                                        if self.boot_sound_enabled {
                                            pal.ok
                                        } else {
                                            pal.text_sub
                                        },
                                        pal,
                                    );
                                } else {
                                    badge_pill(ui, "ACPI Unverified", pal.warn, pal);
                                }
                            });
                            ui.label(
                                egui::RichText::new(
                                    "Toggle ROG startup sound directly via ASUS ACPI (0x00130022) without entering BIOS.",
                                )
                                .size(10.6)
                                .color(pal.text_sub),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let mut bs = self.boot_sound_enabled;
                            if toggle_switch(ui, &mut bs, true, pal) {
                                self.toggle_boot_sound(bs);
                            }
                        });
                    });
                });

            ui.add_space(5.0);

            // LCD PANEL OVERDRIVE
            egui::Frame::none()
                .fill(pal.surface)
                .stroke(egui::Stroke::new(1.0_f32, pal.card_border))
                .rounding(egui::Rounding::same(pal.rounding))
                .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("LCD Panel Overdrive (3ms Response)")
                                        .size(12.0)
                                        .strong(),
                                );
                                if self.panel_overdrive_supported {
                                    badge_pill(
                                        ui,
                                        if self.panel_overdrive_enabled { "ON" } else { "OFF" },
                                        if self.panel_overdrive_enabled {
                                            pal.ok
                                        } else {
                                            pal.text_sub
                                        },
                                        pal,
                                    );
                                } else {
                                    badge_pill(ui, "Not reported", pal.text_sub, pal);
                                }
                            });
                            ui.label(
                                egui::RichText::new(
                                    "Reduces motion blur on supported ASUS ROG panels (ACPI 0x00050019).",
                                )
                                .size(10.6)
                                .color(pal.text_sub),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let mut od = self.panel_overdrive_enabled;
                            if toggle_switch(ui, &mut od, self.panel_overdrive_supported, pal) {
                                self.toggle_panel_overdrive(od);
                            }
                        });
                    });
                });
        });

        ui.add_space(6.0);

        // 4. GITHUB AUTO-UPDATER
        draw_card(ui, pal, |ui| {
            let ver_badge = format!("v{}", APP_VERSION);
            section_header(ui, "Updates (GitHub)", Some((&ver_badge, pal.accent)), pal);
            ui.add_space(5.0);

            ui.horizontal(|ui| {
                let busy = matches!(
                    update_state,
                    UpdateState::Checking | UpdateState::Installing(_)
                );
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new(
                            egui::RichText::new(if matches!(update_state, UpdateState::Checking) {
                                "Checking GitHub..."
                            } else {
                                "Check for Updates"
                            })
                            .size(11.5)
                            .strong(),
                        )
                        .fill(pal.btn_inactive),
                    )
                    .clicked()
                {
                    self.trigger_github_check();
                }

                match update_state {
                    UpdateState::Idle => {
                        ui.label(
                            egui::RichText::new("Repo: zagorneanuadrian/rog-control-rust")
                                .size(10.8)
                                .color(pal.text_sub),
                        );
                    }
                    UpdateState::Checking => {
                        ui.label(
                            egui::RichText::new("Contacting GitHub Releases API...")
                                .size(11.0)
                                .color(pal.warn),
                        );
                    }
                    UpdateState::UpToDate(tag) => {
                        badge_pill(ui, &format!("Up to date ({})", tag), pal.ok, pal);
                    }
                    UpdateState::Available(info) => {
                        badge_pill(ui, &format!("New: {}", info.tag), pal.ok, pal);
                        if !info.download_url.is_empty()
                            && ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(format!(
                                            "Download & Install {}",
                                            info.tag
                                        ))
                                        .size(11.3)
                                        .strong()
                                        .color(egui::Color32::WHITE),
                                    )
                                    .fill(egui::Color32::from_rgb(35, 165, 88)),
                                )
                                .clicked()
                        {
                            self.trigger_github_install(info.tag.clone(), info.download_url.clone());
                        }
                    }
                    UpdateState::Installing(tag) => {
                        ui.label(
                            egui::RichText::new(format!("Downloading & installing {}...", tag))
                                .size(11.0)
                                .color(pal.ok),
                        );
                    }
                    UpdateState::Error(e) => {
                        ui.label(egui::RichText::new(e).size(10.6).color(pal.danger));
                    }
                }
            });
        });

        ui.add_space(6.0);

        // 5. SERVICES & DIAGNOSTICS
        draw_card(ui, pal, |ui| {
            section_header(
                ui,
                "Services & Diagnostics",
                Some((laptop_model, pal.text_sub)),
                pal,
            );
            ui.add_space(5.0);

            ui.horizontal(|ui| {
                if ui.button("Stop Armoury Crate & ROG Live Now").clicked() {
                    kill_armoury_crate_bloatware_if_needed(true);
                    daemon::send_ipc_command("REINIT");
                    send_osd("Stopped Conflicting ASUS Services");
                }

                if ui.button("Reconnect Keyboard HID").clicked() {
                    daemon::send_ipc_command("REINIT");
                    send_osd("Keyboard USB HID Re-Initialized");
                }
            });

            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(format!(
                    "ACPI: {}  |  HID: {}  |  Last Key: 0x{:02X}  |  Battery: {:.1}/{:.1} Wh ({:.0}%)",
                    if self.acpi_ok { "OK" } else { "No Admin" },
                    hid_status,
                    last_hid_code,
                    stats.battery_full_wh,
                    stats.battery_design_wh,
                    stats.battery_health_pct
                ))
                .size(10.6)
                .color(pal.text_sub),
            );
            ui.label(
                egui::RichText::new(
                    "Fn+F2/F3 Kbd  •  Fn+F4 Aura (5 modes)  •  Fn+F5 Profile  •  ROG Key / Ctrl+Shift+F12 Toggle UI",
                )
                .size(10.4)
                .color(pal.text_sub),
            );
        });
    }

    // ==================== PAGE DISPATCHER ====================

    fn render_active_page(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        stats: &HardwareStats,
        gpu_eco: u32,
        gpu_switching: bool,
        current_hz: u32,
        max_hz: u32,
        trip_mode_100: bool,
        last_hid_code: u8,
        hid_status: &str,
        laptop_model: &str,
        update_state: &UpdateState,
    ) {
        match self.page {
            ViewPage::Dashboard => match self.settings.ui_layout {
                1 => self.render_dashboard_compact(
                    ui,
                    pal,
                    stats,
                    gpu_eco,
                    gpu_switching,
                    current_hz,
                    max_hz,
                    trip_mode_100,
                ),
                2 => self.render_dashboard_sidebar(
                    ui,
                    pal,
                    stats,
                    gpu_eco,
                    gpu_switching,
                    current_hz,
                    max_hz,
                    trip_mode_100,
                ),
                _ => self.render_dashboard_classic(
                    ui,
                    pal,
                    stats,
                    gpu_eco,
                    gpu_switching,
                    current_hz,
                    max_hz,
                    trip_mode_100,
                ),
            },
            ViewPage::Cooling => {
                self.render_cooling(ui, pal, stats);
            }
            ViewPage::Lighting => {
                self.render_lighting(ui, pal, hid_status);
            }
            ViewPage::Settings => {
                self.render_settings(
                    ctx,
                    ui,
                    pal,
                    stats,
                    last_hid_code,
                    hid_status,
                    laptop_model,
                    update_state,
                );
            }
        }
    }
}

impl eframe::App for RogApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let pal = get_palette_for_layout(self.settings.ui_theme, self.settings.ui_layout);
        pal.bg.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let _ = get_main_hwnd();

        if !self.dwm_theme_applied {
            let pal = get_palette_for_layout(self.settings.ui_theme, self.settings.ui_layout);
            apply_dwm_dark_titlebar(!pal.is_light);
            if self.settings.always_on_top {
                apply_topmost_state(true);
            }
            self.dwm_theme_applied = true;
        }

        if self.initial_hud_pending {
            self.initial_hud_pending = false;
            self.set_mini_hud(ctx, true);
        }

        if self.hud_toggle_flag.swap(false, Ordering::SeqCst) {
            self.set_mini_hud(ctx, !self.mini_hud_mode);
        }

        // Sync any daemon changes (Fn+F2/F3/F4/F5, AC/Battery switch, Tray actions)
        self.sync_from_daemon_if_needed();

        let (
            gpu_eco,
            gpu_switching,
            status_msg,
            stats,
            current_hz,
            max_hz,
            trip_mode_100,
            laptop_model,
            hid_status,
            last_hid_code,
            update_state,
        ) = {
            let s = self.shared.lock().unwrap();
            (
                s.gpu_eco,
                s.gpu_switching,
                s.status_msg.clone(),
                s.stats.clone(),
                s.current_hz,
                s.max_hz,
                s.trip_mode_100,
                s.laptop_model.clone(),
                s.hid_status.clone(),
                s.last_hid_code,
                s.update_state.clone(),
            )
        };

        let pal = get_palette_for_layout(self.settings.ui_theme, self.settings.ui_layout);
        let visual_key = (self.settings.ui_theme, self.settings.ui_layout);
        if self.applied_visual_key != Some(visual_key) {
            apply_egui_theme(ctx, &pal);
            apply_dwm_dark_titlebar(!pal.is_light);
            self.applied_visual_key = Some(visual_key);
        }

        // ==================== MINI-HUD OVERLAY ====================
        if self.mini_hud_mode {
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::none()
                        .fill(pal.bg)
                        .inner_margin(egui::Margin::symmetric(10.0, 0.0)),
                )
                .show(ctx, |ui| {
                    ui.horizontal_centered(|ui| {
                        let pwr_short = format_power_summary(&stats);
                        let gpu_txt = if gpu_eco == 1 {
                            "GPU Eco".to_string()
                        } else {
                            format!("GPU {}°C ({:.0}W)", stats.gpu_temp, stats.gpu_power_w)
                        };
                        ui.label(
                            egui::RichText::new(format!(
                                "CPU {}°C ({:.0}%)  |  {}  |  {} RPM  |  {}  |  RAM {}%",
                                stats.cpu_temp,
                                stats.cpu_usage,
                                gpu_txt,
                                stats.cpu_fan_rpm,
                                pwr_short,
                                stats.ram_load_pct
                            ))
                            .size(11.6)
                            .strong(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Expand").clicked() {
                                self.set_mini_hud(ctx, false);
                            }
                        });
                    });
                });
            return;
        }

        // ==================== BOTTOM STATUS FOOTER ====================
        egui::TopBottomPanel::bottom("status_footer")
            .exact_height(26.0)
            .frame(
                egui::Frame::none()
                    .fill(pal.surface)
                    .stroke(egui::Stroke::new(1.0_f32, pal.card_border))
                    .inner_margin(egui::Margin::symmetric(12.0, 0.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        egui::RichText::new(&status_msg)
                            .size(10.8)
                            .color(pal.text_sub),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!("v{}", APP_VERSION))
                                .size(10.8)
                                .strong()
                                .color(pal.accent),
                        );
                    });
                });
            });

        // ==================== LAYOUT 2: SIDEBAR SHELL ====================
        if self.settings.ui_layout == 2 {
            egui::SidePanel::left("rog_sidebar_nav")
                .exact_width(148.0)
                .resizable(false)
                .frame(
                    egui::Frame::none()
                        .fill(pal.surface)
                        .stroke(egui::Stroke::new(1.0_f32, pal.card_border))
                        .inner_margin(egui::Margin::symmetric(10.0, 12.0)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("ROG")
                                .size(17.5)
                                .strong()
                                .color(pal.accent),
                        );
                        ui.label(
                            egui::RichText::new("CONTROL")
                                .size(14.0)
                                .strong()
                                .color(pal.text_main),
                        );
                    });
                    ui.label(
                        egui::RichText::new(match self.settings.perf_mode {
                            2 => "● Silent Profile",
                            1 => "● Turbo Profile",
                            _ => "● Performance",
                        })
                        .size(10.6)
                        .color(pal.text_sub),
                    );
                    ui.add_space(12.0);

                    for (pg, label) in [
                        (ViewPage::Dashboard, "Dashboard"),
                        (ViewPage::Cooling, "Cooling & Fans"),
                        (ViewPage::Lighting, "Aura Lighting"),
                        (ViewPage::Settings, "Settings"),
                    ] {
                        let active = self.page == pg;
                        let (rect, resp) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 34.0),
                            egui::Sense::click(),
                        );
                        let bg = if active {
                            pal.accent_soft
                        } else if resp.hovered() {
                            pal.btn_hover
                        } else {
                            egui::Color32::TRANSPARENT
                        };
                        ui.painter().rect_filled(rect, pal.rounding, bg);
                        if active {
                            let pill = egui::Rect::from_min_size(
                                egui::pos2(rect.left() + 2.0, rect.top() + 7.0),
                                egui::vec2(3.5, rect.height() - 14.0),
                            );
                            ui.painter().rect_filled(pill, 2.0, pal.accent);
                        }
                        ui.painter().text(
                            egui::pos2(rect.left() + 14.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            label,
                            egui::FontId::proportional(12.5),
                            if active { pal.text_main } else { pal.text_sub },
                        );
                        if resp.clicked() {
                            self.page = pg;
                            if pg == ViewPage::Settings {
                                self.refresh_bios_toggles();
                            } else if pg == ViewPage::Lighting {
                                self.win_dynamic_lighting_on = get_windows_dynamic_lighting();
                            }
                        }
                        ui.add_space(3.0);
                    }

                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                        let w2 = (ui.available_width() - 6.0) / 2.0;
                        ui.horizontal(|ui| {
                            let is_pinned = PIN_ALWAYS_ON_TOP.load(Ordering::SeqCst);
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("PIN")
                                            .size(11.0)
                                            .strong()
                                            .color(if is_pinned {
                                                egui::Color32::WHITE
                                            } else {
                                                pal.text_main
                                            }),
                                    )
                                    .fill(if is_pinned {
                                        pal.accent
                                    } else {
                                        pal.btn_inactive
                                    })
                                    .min_size(egui::vec2(w2, 26.0)),
                                )
                                .on_hover_text("Pin Window Always On Top")
                                .clicked()
                            {
                                let next_pin = !is_pinned;
                                self.settings.always_on_top = next_pin;
                                PIN_ALWAYS_ON_TOP.store(next_pin, Ordering::SeqCst);
                                apply_topmost_state(next_pin);
                                self.settings.save();
                            }

                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("HUD").size(11.0).strong(),
                                    )
                                    .fill(pal.btn_inactive)
                                    .min_size(egui::vec2(w2, 26.0)),
                                )
                                .on_hover_text("Compact Always-On-Top Mini-HUD")
                                .clicked()
                            {
                                self.set_mini_hud(ctx, true);
                            }
                        });
                        ui.add_space(4.0);
                        ui.separator();
                        ui.label(
                            egui::RichText::new(format_power_summary(&stats))
                                .size(10.0)
                                .strong()
                                .color(power_draw_color(
                                    stats.ac_online,
                                    stats.battery_rate_w,
                                    &pal,
                                )),
                        );
                    });
                });

            egui::CentralPanel::default()
                .frame(
                    egui::Frame::none()
                        .fill(pal.bg)
                        .inner_margin(egui::Margin::symmetric(12.0, 10.0)),
                )
                .show(ctx, |ui| {
                    if self.page != ViewPage::Dashboard {
                        self.render_telemetry_bar(ui, &stats, gpu_eco, &pal);
                        ui.add_space(7.0);
                    }
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            self.render_active_page(
                                ctx,
                                ui,
                                &pal,
                                &stats,
                                gpu_eco,
                                gpu_switching,
                                current_hz,
                                max_hz,
                                trip_mode_100,
                                last_hid_code,
                                &hid_status,
                                &laptop_model,
                                &update_state,
                            );
                        });
                });
            return;
        }

        // ==================== TOP-NAV SHELL (LAYOUT 0: CLASSIC, 1: COMPACT DECK, 3: FLUENT) ====================
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(pal.bg)
                    .inner_margin(egui::Margin::symmetric(12.0, 10.0)),
            )
            .show(ctx, |ui| {
                // 1. TOP NAVIGATION BAR
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("ROG")
                            .size(16.5)
                            .strong()
                            .color(pal.accent),
                    );
                    ui.label(
                        egui::RichText::new("CONTROL")
                            .size(14.5)
                            .strong()
                            .color(pal.text_main),
                    );

                    ui.add_space(6.0);

                    let first_tab_label = if self.settings.ui_layout == 1 {
                        "Deck"
                    } else {
                        "Dashboard"
                    };

                    let nav_frame = if self.settings.ui_layout == 3 {
                        egui::Frame::none()
                            .fill(pal.surface)
                            .stroke(egui::Stroke::new(1.0_f32, pal.card_border))
                            .rounding(egui::Rounding::same(14.0))
                            .inner_margin(egui::Margin::symmetric(4.0, 2.0))
                    } else {
                        egui::Frame::none()
                    };

                    nav_frame.show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (pg, label) in [
                                (ViewPage::Dashboard, first_tab_label),
                                (ViewPage::Cooling, "Cooling"),
                                (ViewPage::Lighting, "Lighting"),
                                (ViewPage::Settings, "Settings"),
                            ] {
                                let active = self.page == pg;
                                let btn = egui::Button::new(
                                    egui::RichText::new(label)
                                        .size(11.8)
                                        .strong()
                                        .color(if active {
                                            egui::Color32::WHITE
                                        } else {
                                            pal.text_main
                                        }),
                                )
                                .fill(if active {
                                    pal.accent
                                } else if self.settings.ui_layout == 3 {
                                    egui::Color32::TRANSPARENT
                                } else {
                                    pal.btn_inactive
                                })
                                .stroke(if self.settings.ui_layout == 3 && !active {
                                    egui::Stroke::NONE
                                } else {
                                    egui::Stroke::new(1.0_f32, pal.card_border)
                                })
                                .min_size(egui::vec2(72.0, 26.0));

                                if ui.add(btn).clicked() {
                                    self.page = pg;
                                    if pg == ViewPage::Settings {
                                        self.refresh_bios_toggles();
                                    } else if pg == ViewPage::Lighting {
                                        self.win_dynamic_lighting_on =
                                            get_windows_dynamic_lighting();
                                    }
                                }
                            }
                        });
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(egui::RichText::new("HUD").size(11.3).strong())
                                    .fill(pal.btn_inactive)
                                    .min_size(egui::vec2(42.0, 26.0)),
                            )
                            .on_hover_text("Compact Always-On-Top Mini-HUD Overlay")
                            .clicked()
                        {
                            self.set_mini_hud(ctx, true);
                        }

                        let is_pinned = PIN_ALWAYS_ON_TOP.load(Ordering::SeqCst);
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("PIN")
                                        .size(11.0)
                                        .strong()
                                        .color(if is_pinned {
                                            egui::Color32::WHITE
                                        } else {
                                            pal.text_main
                                        }),
                                )
                                .fill(if is_pinned {
                                    pal.accent
                                } else {
                                    pal.btn_inactive
                                })
                                .min_size(egui::vec2(38.0, 26.0)),
                            )
                            .on_hover_text("Pin Window Always On Top")
                            .clicked()
                        {
                            let next_pin = !is_pinned;
                            self.settings.always_on_top = next_pin;
                            PIN_ALWAYS_ON_TOP.store(next_pin, Ordering::SeqCst);
                            apply_topmost_state(next_pin);
                            self.settings.save();
                        }
                    });
                });

                ui.add_space(6.0);
                if self.settings.ui_layout == 3 {
                    self.render_fluent_metric_strip(ui, &stats, gpu_eco, &pal);
                } else {
                    self.render_telemetry_bar(ui, &stats, gpu_eco, &pal);
                }
                ui.add_space(7.0);

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.render_active_page(
                            ctx,
                            ui,
                            &pal,
                            &stats,
                            gpu_eco,
                            gpu_switching,
                            current_hz,
                            max_hz,
                            trip_mode_100,
                            last_hid_code,
                            &hid_status,
                            &laptop_model,
                            &update_state,
                        );
                    });
            });
    }
}

/// Entry point for the on-demand `--ui` process (spawned by daemon on ROG Key / Tray click).
/// Exits cleanly on close -> releases 100% of OpenGL + NVML RAM!
pub fn run_ui(start_hud: bool) -> eframe::Result<()> {
    let settings = AppSettings::load();
    let initial_pal = get_palette_for_layout(settings.ui_theme, settings.ui_layout);
    let init_size = layout_window_size(settings.ui_layout);
    let icon = Arc::new(build_rog_window_icon());

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([init_size.x, init_size.y])
            .with_min_inner_size([560.0, 520.0])
            .with_resizable(true)
            .with_icon(icon),
        ..Default::default()
    };

    eframe::run_native(
        win32::WINDOW_TITLE,
        options,
        Box::new(move |cc| {
            configure_native_fonts(&cc.egui_ctx);
            apply_egui_theme(&cc.egui_ctx, &initial_pal);
            set_egui_context(cc.egui_ctx.clone());
            Ok(Box::new(RogApp::new(start_hud, settings)))
        }),
    )
}

fn configure_native_fonts(ctx: &egui::Context) {
    if let Ok(segoe_bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        let mut fonts = egui::FontDefinitions::empty();
        fonts.font_data.insert(
            "segoe_ui".to_owned(),
            egui::FontData::from_owned(segoe_bytes),
        );
        fonts
            .families
            .insert(egui::FontFamily::Proportional, vec!["segoe_ui".to_owned()]);
        fonts
            .families
            .insert(egui::FontFamily::Monospace, vec!["segoe_ui".to_owned()]);
        ctx.set_fonts(fonts);
    }
}

fn build_rog_window_icon() -> egui::IconData {
    let w = 64u32;
    let h = 64u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            let dx = (x as i32 - 32).abs();
            let dy = (y as i32 - 32).abs();
            if dx + dy < 28 {
                let is_border = dx + dy >= 24;
                let is_bolt = (x as i32 - y as i32).abs() <= 4 && dx < 14 && dy < 16;
                if is_border || is_bolt {
                    rgba[idx] = 235;
                    rgba[idx + 1] = 25;
                    rgba[idx + 2] = 50;
                    rgba[idx + 3] = 255;
                } else {
                    rgba[idx] = 20;
                    rgba[idx + 1] = 22;
                    rgba[idx + 2] = 30;
                    rgba[idx + 3] = 255;
                }
            }
        }
    }
    egui::IconData {
        rgba,
        width: w,
        height: h,
    }
}
