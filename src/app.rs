use crate::acpi::{
    self, CURVE_TEMPS, DEV_BATTERY_LIMIT, DEV_CPU_FAN_CURVE, DEV_CPU_FAN_RPM, DEV_CPU_TEMP,
    DEV_GPU_ECO, DEV_GPU_FAN_CURVE, DEV_GPU_FAN_RPM, DEV_GPU_TEMP, DEV_PERF_MODE,
};
use crate::hid::{
    aura_mode_name, kbd_level_name, spawn_hid_listener, HidCommand, HidSharedView,
    AURA_MODE_COUNT, COLOR_PRESETS,
};
use crate::nvml::NvmlReader;
use crate::settings::AppSettings;
use crate::theme::{
    apply_egui_theme, badge_pill, clickable_mode_tile, draw_card, get_palette, section_header,
    temp_color, toggle_switch, ThemePalette,
};
use crate::win32::{
    self, apply_dwm_dark_titlebar, apply_topmost_state, get_display_refresh_rates, get_idle_ms,
    get_main_hwnd, get_windows_dynamic_lighting, hide_main_window_to_tray,
    kill_armoury_crate_bloatware_if_needed, query_ac_online_fast, query_battery, query_memory,
    query_system_static_info_fast, request_ui_paint, set_cpu_turbo_boost,
    set_display_refresh_rate, set_egui_context, set_windows_dynamic_lighting,
    show_screen_osd_popup, spawn_system_tray_and_osd_thread, spawn_wakeup_event_listener,
    CpuUsageSampler, HOTKEY_EVENT, MINI_HUD_ACTIVE, PIN_ALWAYS_ON_TOP, SHOW_OSD_ENABLED,
    TRAY_ACTION, WINDOW_HIDDEN,
};
use eframe::egui;
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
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
    pub battery_full_wh: f32,
    pub battery_design_wh: f32,
    pub battery_health_pct: f32,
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

struct SharedState {
    gpu_eco: u32,
    gpu_switching: bool,
    status_msg: String,
    stats: HardwareStats,
    fan_mode: u8, // 0 = BIOS Auto, 1 = Manual Fixed %, 2 = Custom Curve
    manual_cpu_pct: u8,
    manual_gpu_pct: u8,
    thermal_override_active: bool,
    auto_power_switch: bool,
    idle_kbd_off_mins: u32,
    trip_mode_100: bool,
    saved_limit_before_trip: u32,
    battery_limit: u32,
    current_hz: u32,
    max_hz: u32,
    kbd_turned_off_by_idle: bool,
    laptop_model: String,
    settings_dirty_from_bg: bool,
}

pub struct RogApp {
    page: ViewPage,
    curve_target: CurveTarget,
    shared: Arc<Mutex<SharedState>>,
    hid_shared: Arc<Mutex<HidSharedView>>,
    nvml: Arc<Mutex<Option<NvmlReader>>>,
    hid_tx: Sender<HidCommand>,
    settings: AppSettings,
    applied_theme_id: Option<u8>,
    last_rgb_color: [u8; 3],
    last_rgb_color2: [u8; 3],
    last_rgb_send: Instant,
    // BIOS & hardware feature capabilities
    boot_sound_supported: bool,
    boot_sound_enabled: bool,
    panel_overdrive_supported: bool,
    panel_overdrive_enabled: bool,
    cpu_ppt_supported: bool,
    win_dynamic_lighting_on: bool,
    dwm_theme_applied: bool,
    mini_hud_mode: bool,
}

fn switch_gpu_in_background(
    shared: Arc<Mutex<SharedState>>,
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
            "Switching to Eco Mode (releasing GPU & disabling dGPU)...".into()
        } else {
            "Switching to Standard Mode (enabling discrete NVIDIA GPU)...".into()
        };
    }

    std::thread::spawn(move || {
        // Deterministically release our own NVML handle BEFORE disabling the dGPU
        // so rog-control itself never causes "GPU Busy".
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
                        show_screen_osd_popup("GPU Busy: Close Active Apps");
                    } else if current == 1 {
                        s.status_msg = "Eco Mode active: Discrete NVIDIA GPU powered off (0W)."
                            .into();
                        show_screen_osd_popup("GPU Mode: Eco (dGPU Off)");
                    } else {
                        s.status_msg =
                            "Standard Mode active: Discrete NVIDIA GPU ready.".into();
                        show_screen_osd_popup("GPU Mode: Standard (NVIDIA On)");
                    }
                }
                Err(e) => s.status_msg = e,
            }
        }
        request_ui_paint();
    });
}

impl RogApp {
    pub fn new(start_hidden: bool, mut settings: AppSettings) -> Self {
        spawn_system_tray_and_osd_thread();
        spawn_wakeup_event_listener();

        SHOW_OSD_ENABLED.store(settings.show_osd, Ordering::SeqCst);
        PIN_ALWAYS_ON_TOP.store(settings.always_on_top, Ordering::SeqCst);

        if settings.auto_kill_ac {
            // Instant 0ms registry check — skips PowerShell completely if already disabled!
            kill_armoury_crate_bloatware_if_needed(false);
        }

        let _ = acpi::acpi_set(DEV_BATTERY_LIMIT, settings.battery_limit);
        let gpu_eco = acpi::get_gpu_eco().unwrap_or(0);

        let perf_mode = match acpi::get_perf_mode() {
            Some(hw_mode) => hw_mode,
            None => settings.perf_mode.min(2),
        };
        settings.perf_mode = perf_mode;
        let _ = acpi::acpi_set(DEV_PERF_MODE, perf_mode);

        let cpu_ppt_supported = acpi::supports_cpu_ppt();
        if cpu_ppt_supported && settings.ppt_enabled {
            let _ = acpi::set_cpu_ppt(settings.ppt_spl_w, settings.ppt_sppt_w);
        }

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
        // Instant 0.05ms Registry-only lookup (ZERO PowerShell spawned!)
        let (design_wh_opt, model_opt) = query_system_static_info_fast();

        let shared = Arc::new(Mutex::new(SharedState {
            gpu_eco,
            gpu_switching: false,
            status_msg: "ROG Control v7.3 Ready  |  ROG Key Toggle  •  Zero-Idle Engine".into(),
            stats: HardwareStats {
                cpu_history: VecDeque::from(vec![45.0; 60]),
                gpu_history: VecDeque::from(vec![40.0; 60]),
                battery_design_wh: design_wh_opt.unwrap_or(90.0),
                ..Default::default()
            },
            fan_mode: 0,
            manual_cpu_pct: 50,
            manual_gpu_pct: 50,
            thermal_override_active: false,
            auto_power_switch: settings.auto_power_switch,
            idle_kbd_off_mins: settings.idle_kbd_off_mins,
            trip_mode_100: false,
            saved_limit_before_trip: settings.battery_limit,
            battery_limit: settings.battery_limit,
            current_hz,
            max_hz,
            kbd_turned_off_by_idle: false,
            laptop_model: model_opt.unwrap_or_else(|| "ASUS ROG Laptop".into()),
            settings_dirty_from_bg: false,
        }));

        let hid_shared = Arc::new(Mutex::new(HidSharedView {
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
            connected_ifaces: 0,
            detected_pid: 0,
            hw_backlight_type: "Detecting...".into(),
            hid_status: "Initializing HID...".into(),
            status_msg: String::new(),
            dirty_settings: false,
        }));

        let nvml: Arc<Mutex<Option<NvmlReader>>> = Arc::new(Mutex::new(if gpu_eco == 0 {
            NvmlReader::new()
        } else {
            None
        }));

        let hid_tx = spawn_hid_listener(
            start_hidden,
            settings.aura_mode,
            settings.aura_speed,
            settings.rgb_color,
            settings.rgb_color2,
            settings.kbd_level,
            settings.kbd_zone_enabled,
            settings.lightbar_enabled,
            settings.aura_boot_sleep,
            Arc::clone(&hid_shared),
        );

        // THREAD 1: Adaptive Smart Telemetry, Thermal Guard & Background Automation
        // Uses ~0.0% CPU when hidden in tray by skipping heavy GPU/sensor queries!
        {
            let shared_bg = Arc::clone(&shared);
            let hid_shared_bg = Arc::clone(&hid_shared);
            let nvml_bg = Arc::clone(&nvml);
            let hid_tx_bg = hid_tx.clone();

            std::thread::spawn(move || {
                let mut cpu_sampler = CpuUsageSampler::default();
                let mut last_ac_state: Option<bool> = None;
                let mut last_nvml_retry = Instant::now() - Duration::from_secs(10);

                loop {
                    let is_visible = !WINDOW_HIDDEN.load(Ordering::Relaxed)
                        || MINI_HUD_ACTIVE.load(Ordering::Relaxed);

                    let (
                        gpu_eco,
                        gpu_switching,
                        fan_mode,
                        man_cpu,
                        man_gpu,
                        mut thermal_override,
                        design_wh,
                        auto_power_switch,
                        idle_mins,
                        kbd_off_idle,
                        trip_100,
                        saved_limit,
                        max_hz,
                    ) = {
                        let s = shared_bg.lock().unwrap();
                        (
                            s.gpu_eco,
                            s.gpu_switching,
                            s.fan_mode,
                            s.manual_cpu_pct,
                            s.manual_gpu_pct,
                            s.thermal_override_active,
                            s.stats.battery_design_wh,
                            s.auto_power_switch,
                            s.idle_kbd_off_mins,
                            s.kbd_turned_off_by_idle,
                            s.trip_mode_100,
                            s.saved_limit_before_trip,
                            s.max_hz,
                        )
                    };

                    // Ultra-low-CPU idle path when minimized to tray & not in Manual Fan override
                    if !is_visible && fan_mode != 1 {
                        let ac_online = query_ac_online_fast();
                        if let Some(prev_ac) = last_ac_state {
                            if prev_ac != ac_online {
                                if !ac_online && trip_100 {
                                    let _ = acpi::acpi_set(DEV_BATTERY_LIMIT, saved_limit);
                                    if let Ok(mut s) = shared_bg.lock() {
                                        s.trip_mode_100 = false;
                                        s.battery_limit = saved_limit;
                                        s.settings_dirty_from_bg = true;
                                    }
                                }
                                if auto_power_switch {
                                    if ac_online {
                                        let _ = acpi::acpi_set(DEV_PERF_MODE, 0);
                                        let new_hz = set_display_refresh_rate(max_hz).ok();
                                        if let Ok(mut hs) = hid_shared_bg.lock() {
                                            hs.perf_mode = 0;
                                            hs.fan_mode = 0;
                                            hs.dirty_settings = true;
                                        }
                                        if let Ok(mut s) = shared_bg.lock() {
                                            s.fan_mode = 0;
                                            if let Some(hz) = new_hz {
                                                s.current_hz = hz;
                                            }
                                            s.status_msg = format!(
                                                "AC Connected: Performance + {} Hz applied.",
                                                new_hz.unwrap_or(max_hz)
                                            );
                                        }
                                        show_screen_osd_popup("AC Connected: Performance Mode");
                                    } else {
                                        let _ = acpi::acpi_set(DEV_PERF_MODE, 2);
                                        let new_hz = set_display_refresh_rate(60).ok();
                                        if let Ok(mut hs) = hid_shared_bg.lock() {
                                            hs.perf_mode = 2;
                                            hs.fan_mode = 0;
                                            hs.dirty_settings = true;
                                        }
                                        if let Ok(mut s) = shared_bg.lock() {
                                            s.fan_mode = 0;
                                            if let Some(hz) = new_hz {
                                                s.current_hz = hz;
                                            }
                                            s.status_msg =
                                                "On Battery: Silent + 60 Hz applied.".into();
                                        }
                                        show_screen_osd_popup("On Battery: Silent 60 Hz");
                                    }
                                }
                            }
                        }
                        last_ac_state = Some(ac_online);

                        let cur_kbd_level = hid_shared_bg.lock().map(|h| h.kbd_level).unwrap_or(0);
                        if idle_mins > 0 && cur_kbd_level > 0 {
                            if let Some(idle_ms) = get_idle_ms() {
                                let threshold_ms = idle_mins.saturating_mul(60_000);
                                if idle_ms >= threshold_ms && !kbd_off_idle {
                                    if let Ok(mut s) = shared_bg.lock() {
                                        s.kbd_turned_off_by_idle = true;
                                    }
                                    let _ = hid_tx_bg.send(HidCommand::SetBrightness(0));
                                } else if idle_ms < 2600 && kbd_off_idle {
                                    if let Ok(mut s) = shared_bg.lock() {
                                        s.kbd_turned_off_by_idle = false;
                                    }
                                    let _ = hid_tx_bg.send(HidCommand::SetBrightness(cur_kbd_level));
                                }
                            }
                        } else if kbd_off_idle {
                            if let Ok(mut s) = shared_bg.lock() {
                                s.kbd_turned_off_by_idle = false;
                            }
                            let _ = hid_tx_bg.send(HidCommand::SetBrightness(cur_kbd_level));
                        }

                        // Sleep 2.5s in tray — wakes immediately if UI becomes visible on next check
                        for _ in 0..5 {
                            std::thread::sleep(Duration::from_millis(500));
                            if !WINDOW_HIDDEN.load(Ordering::Relaxed)
                                || MINI_HUD_ACTIVE.load(Ordering::Relaxed)
                            {
                                break;
                            }
                        }
                        continue;
                    }

                    // Active telemetry path (window visible OR manual fan thermal guard active)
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

                    // Thermal safety with hysteresis (trigger >= 78°C, release <= 72°C)
                    if fan_mode == 1 {
                        if cpu_temp >= 78 || final_gpu_temp >= 78 {
                            let safe_c = man_cpu.max(85);
                            let safe_g = man_gpu.max(85);
                            let _ = acpi::acpi_set_fan_curve(
                                DEV_CPU_FAN_CURVE,
                                &CURVE_TEMPS,
                                &[safe_c; 8],
                            );
                            let _ = acpi::acpi_set_fan_curve(
                                DEV_GPU_FAN_CURVE,
                                &CURVE_TEMPS,
                                &[safe_g; 8],
                            );
                            thermal_override = true;
                        } else if thermal_override && cpu_temp <= 72 && final_gpu_temp <= 72 {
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
                    } else {
                        thermal_override = false;
                    }

                    if let Some(prev_ac) = last_ac_state {
                        if prev_ac != batt.ac_online {
                            if !batt.ac_online && trip_100 {
                                let _ = acpi::acpi_set(DEV_BATTERY_LIMIT, saved_limit);
                                if let Ok(mut s) = shared_bg.lock() {
                                    s.trip_mode_100 = false;
                                    s.battery_limit = saved_limit;
                                    s.settings_dirty_from_bg = true;
                                }
                            }
                            if auto_power_switch {
                                if batt.ac_online {
                                    let _ = acpi::acpi_set(DEV_PERF_MODE, 0);
                                    let new_hz = set_display_refresh_rate(max_hz).ok();
                                    if let Ok(mut hs) = hid_shared_bg.lock() {
                                        hs.perf_mode = 0;
                                        hs.fan_mode = 0;
                                        hs.dirty_settings = true;
                                    }
                                    if let Ok(mut s) = shared_bg.lock() {
                                        s.fan_mode = 0;
                                        if let Some(hz) = new_hz {
                                            s.current_hz = hz;
                                        }
                                        s.status_msg = format!(
                                            "AC Connected: Performance + {} Hz applied.",
                                            new_hz.unwrap_or(max_hz)
                                        );
                                    }
                                    show_screen_osd_popup("AC Connected: Performance Mode");
                                } else {
                                    let _ = acpi::acpi_set(DEV_PERF_MODE, 2);
                                    let new_hz = set_display_refresh_rate(60).ok();
                                    if let Ok(mut hs) = hid_shared_bg.lock() {
                                        hs.perf_mode = 2;
                                        hs.fan_mode = 0;
                                        hs.dirty_settings = true;
                                    }
                                    if let Ok(mut s) = shared_bg.lock() {
                                        s.fan_mode = 0;
                                        if let Some(hz) = new_hz {
                                            s.current_hz = hz;
                                        }
                                        s.status_msg =
                                            "On Battery: Silent + 60 Hz applied.".into();
                                    }
                                    show_screen_osd_popup("On Battery: Silent 60 Hz");
                                }
                            }
                        }
                    }
                    last_ac_state = Some(batt.ac_online);

                    let cur_kbd_level = hid_shared_bg.lock().map(|h| h.kbd_level).unwrap_or(0);
                    if idle_mins > 0 && cur_kbd_level > 0 {
                        if let Some(idle_ms) = get_idle_ms() {
                            let threshold_ms = idle_mins.saturating_mul(60_000);
                            if idle_ms >= threshold_ms && !kbd_off_idle {
                                if let Ok(mut s) = shared_bg.lock() {
                                    s.kbd_turned_off_by_idle = true;
                                }
                                let _ = hid_tx_bg.send(HidCommand::SetBrightness(0));
                            } else if idle_ms < 1200 && kbd_off_idle {
                                if let Ok(mut s) = shared_bg.lock() {
                                    s.kbd_turned_off_by_idle = false;
                                }
                                let _ = hid_tx_bg.send(HidCommand::SetBrightness(cur_kbd_level));
                            }
                        }
                    } else if kbd_off_idle {
                        if let Ok(mut s) = shared_bg.lock() {
                            s.kbd_turned_off_by_idle = false;
                        }
                        let _ = hid_tx_bg.send(HidCommand::SetBrightness(cur_kbd_level));
                    }

                    let full_wh = if batt.full_wh > 1.0 {
                        batt.full_wh
                    } else {
                        design_wh
                    };
                    let eff_design_wh = design_wh.max(full_wh).max(1.0);
                    let health_pct = ((full_wh / eff_design_wh) * 100.0).clamp(10.0, 100.0);

                    if let Ok(mut s) = shared_bg.lock() {
                        s.thermal_override_active = thermal_override;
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
                        s.stats.battery_full_wh = full_wh;
                        s.stats.battery_design_wh = eff_design_wh;
                        s.stats.battery_health_pct = health_pct;
                        s.stats.gpu_power_w = gpu_power_w;
                        s.stats.gpu_util_pct = gpu_util_pct;
                    }

                    if is_visible {
                        request_ui_paint();
                        std::thread::sleep(Duration::from_millis(1000));
                    } else {
                        std::thread::sleep(Duration::from_millis(3000));
                    }
                }
            });
        }

        let initial_theme = settings.ui_theme;
        Self {
            page: ViewPage::Dashboard,
            curve_target: CurveTarget::Cpu,
            shared,
            hid_shared,
            nvml,
            hid_tx,
            last_rgb_color: settings.rgb_color,
            last_rgb_color2: settings.rgb_color2,
            last_rgb_send: Instant::now(),
            settings,
            applied_theme_id: Some(initial_theme),
            boot_sound_supported,
            boot_sound_enabled,
            panel_overdrive_supported,
            panel_overdrive_enabled,
            cpu_ppt_supported,
            win_dynamic_lighting_on: get_windows_dynamic_lighting(),
            dwm_theme_applied: false,
            mini_hud_mode: false,
        }
    }

    fn apply_perf_mode(&mut self, id: u32) {
        let id = id.min(2);
        self.settings.perf_mode = id;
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
        if let Ok(mut hs) = self.hid_shared.lock() {
            hs.perf_mode = id;
            hs.fan_mode = 0;
        }
        if let Ok(mut s) = self.shared.lock() {
            s.fan_mode = 0;
            s.thermal_override_active = false;
            s.status_msg = format!("{} profile active (BIOS Auto fan curve).", name);
        }
        show_screen_osd_popup(&format!("Profile: {}", name));
    }

    fn send_brightness_only(&mut self, lvl: u8) {
        let lvl = lvl.min(3);
        self.settings.kbd_level = lvl;
        if let Ok(mut hs) = self.hid_shared.lock() {
            hs.kbd_level = lvl;
        }
        if let Ok(mut s) = self.shared.lock() {
            s.kbd_turned_off_by_idle = false;
        }
        self.settings.save();
        let _ = self.hid_tx.send(HidCommand::SetBrightness(lvl));
    }

    fn send_current_aura(&mut self, wake_if_off: bool) {
        let wake_brightness = if wake_if_off && self.settings.kbd_level == 0 {
            self.settings.kbd_level = 2;
            Some(2)
        } else {
            None
        };
        let lvl = self.settings.kbd_level;
        let mode = self.settings.aura_mode.min(AURA_MODE_COUNT - 1);
        let speed = self.settings.aura_speed;
        let [r, g, b] = self.settings.rgb_color;
        let [r2, g2, b2] = self.settings.rgb_color2;

        if let Ok(mut hs) = self.hid_shared.lock() {
            hs.kbd_level = lvl;
            hs.aura_mode = mode;
            hs.aura_speed = speed;
            hs.rgb_color = [r, g, b];
            hs.rgb_color2 = [r2, g2, b2];
        }
        if let Ok(mut s) = self.shared.lock() {
            s.kbd_turned_off_by_idle = false;
        }
        self.last_rgb_color = [r, g, b];
        self.last_rgb_color2 = [r2, g2, b2];
        self.last_rgb_send = Instant::now();
        self.settings.save();

        if lvl == 0 && wake_brightness.is_none() {
            let _ = self.hid_tx.send(HidCommand::SetBrightness(0));
        } else {
            let _ = self.hid_tx.send(HidCommand::SetAura {
                mode,
                r,
                g,
                b,
                r2,
                g2,
                b2,
                speed,
                wake_brightness,
            });
        }
    }

    fn send_aura_power(&mut self) {
        let kz = self.settings.kbd_zone_enabled;
        let lb = self.settings.lightbar_enabled;
        let bs = self.settings.aura_boot_sleep;
        if let Ok(mut hs) = self.hid_shared.lock() {
            hs.kbd_zone_enabled = kz;
            hs.lightbar_enabled = lb;
            hs.aura_boot_sleep = bs;
        }
        self.settings.save();
        let _ = self.hid_tx.send(HidCommand::SetAuraPower {
            kbd_awake: kz,
            lightbar_awake: lb,
            boot_sleep: bs,
        });
        if let Ok(mut s) = self.shared.lock() {
            s.status_msg = format!(
                "Lighting Zones: Keyboard {}, Lightbar {}, Boot/Sleep {}.",
                if kz { "ON" } else { "OFF" },
                if lb { "ON" } else { "OFF" },
                if bs { "ON" } else { "OFF" }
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
                show_screen_osd_popup(&format!("BIOS Boot Sound: {}", label));
            }
            Err(e) => {
                if let Ok(mut s) = self.shared.lock() {
                    s.status_msg = format!("Boot Sound error: {}", e);
                }
                show_screen_osd_popup("Boot Sound: BIOS Rejected");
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
                show_screen_osd_popup(&format!("Panel Overdrive: {}", label));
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
        MINI_HUD_ACTIVE.store(enable, Ordering::SeqCst);
        if enable {
            apply_topmost_state(true);
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                egui::WindowLevel::AlwaysOnTop,
            ));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(540.0, 42.0)));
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
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(590.0, 700.0)));
        }
    }

    fn sync_from_background(
        &mut self,
    ) -> (
        u32,
        bool,
        String,
        HardwareStats,
        u8,
        String,
        u32,
        u32,
        bool,
        u8,
        u8,
        u8,
        bool,
        String,
    ) {
        let mut need_save = false;

        let (last_hid_code, hid_status) = if let Ok(mut hs) = self.hid_shared.lock() {
            if hs.dirty_settings {
                hs.dirty_settings = false;
                self.settings.kbd_level = hs.kbd_level;
                self.settings.aura_mode = hs.aura_mode;
                self.settings.perf_mode = hs.perf_mode;
                self.settings.kbd_zone_enabled = hs.kbd_zone_enabled;
                need_save = true;
                if !hs.status_msg.is_empty() {
                    if let Ok(mut s) = self.shared.lock() {
                        s.status_msg = hs.status_msg.clone();
                        s.fan_mode = hs.fan_mode;
                    }
                    hs.status_msg.clear();
                }
            }
            (hs.last_hid_code, hs.hid_status.clone())
        } else {
            (0, "HID Unavailable".into())
        };

        let (
            gpu_eco,
            gpu_switching,
            status_msg,
            stats,
            current_hz,
            max_hz,
            trip_mode_100,
            fan_mode,
            man_cpu,
            man_gpu,
            thermal_override,
            laptop_model,
        ) = {
            let mut s = self.shared.lock().unwrap();
            if s.settings_dirty_from_bg {
                s.settings_dirty_from_bg = false;
                self.settings.battery_limit = s.battery_limit;
                need_save = true;
            }
            (
                s.gpu_eco,
                s.gpu_switching,
                s.status_msg.clone(),
                s.stats.clone(),
                s.current_hz,
                s.max_hz,
                s.trip_mode_100,
                s.fan_mode,
                s.manual_cpu_pct,
                s.manual_gpu_pct,
                s.thermal_override_active,
                s.laptop_model.clone(),
            )
        };

        if need_save {
            self.settings.save();
        }

        (
            gpu_eco,
            gpu_switching,
            status_msg,
            stats,
            last_hid_code,
            hid_status,
            current_hz,
            max_hz,
            trip_mode_100,
            fan_mode,
            man_cpu,
            man_gpu,
            thermal_override,
            laptop_model,
        )
    }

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
                    ui.label(egui::RichText::new("CPU").size(11.0).color(pal.text_sub).strong());
                    ui.label(
                        egui::RichText::new(format!("{}°C", stats.cpu_temp))
                            .size(12.0)
                            .strong()
                            .color(temp_color(stats.cpu_temp, pal)),
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "{:.0}% • {} RPM",
                            stats.cpu_usage, stats.cpu_fan_rpm
                        ))
                        .size(11.0)
                        .color(pal.text_sub),
                    );

                    ui.separator();

                    ui.label(egui::RichText::new("GPU").size(11.0).color(pal.text_sub).strong());
                    if gpu_eco == 1 {
                        ui.label(
                            egui::RichText::new("Eco 0W")
                                .size(11.5)
                                .strong()
                                .color(pal.ok),
                        );
                    } else {
                        ui.label(
                            egui::RichText::new(format!("{}°C", stats.gpu_temp))
                                .size(12.0)
                                .strong()
                                .color(temp_color(stats.gpu_temp, pal)),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "{:.0}W • {} RPM",
                                stats.gpu_power_w, stats.gpu_fan_rpm
                            ))
                            .size(11.0)
                            .color(pal.text_sub),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let pwr_col = if stats.ac_online { pal.ok } else { pal.warn };
                        let pwr_str = if stats.ac_online {
                            format!("AC {}% ({:+.1}W)", stats.battery_pct, stats.battery_rate_w)
                        } else {
                            format!("BAT {}% ({:.1}W)", stats.battery_pct, stats.battery_rate_w)
                        };
                        ui.label(egui::RichText::new(pwr_str).size(11.0).strong().color(pwr_col));
                        ui.separator();
                        ui.label(
                            egui::RichText::new(format!(
                                "RAM {:.1}/{:.0}G",
                                stats.ram_used_gb, stats.ram_total_gb
                            ))
                            .size(11.0)
                            .color(pal.text_sub),
                        );
                    });
                });
            });
    }

    fn render_dashboard(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        stats: &HardwareStats,
        gpu_eco: u32,
        gpu_switching: bool,
        current_hz: u32,
        max_hz: u32,
        trip_mode_100: bool,
        fan_mode: u8,
    ) {
        // 1. PERFORMANCE PROFILE
        draw_card(ui, pal, |ui| {
            let fan_badge = match fan_mode {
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

        // 2. GPU MODE + DISTINCT SUPER ECO MACRO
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
                                self.apply_perf_mode(2);
                                if gpu_eco != 1 {
                                    switch_gpu_in_background(
                                        Arc::clone(&self.shared),
                                        Arc::clone(&self.nvml),
                                        1,
                                    );
                                }
                                if let Ok(hz) = set_display_refresh_rate(60) {
                                    if let Ok(mut s) = self.shared.lock() {
                                        s.current_hz = hz;
                                    }
                                }
                                self.send_brightness_only(0);
                                show_screen_osd_popup("Super Eco Preset Applied");
                            }
                        });
                    });
                });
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
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Refresh Rate:").size(12.0).color(pal.text_sub));
                let is_60 = current_hz <= 65;
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("60 Hz")
                                .size(11.8)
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
                        .min_size(egui::vec2(64.0, 26.0)),
                    )
                    .clicked()
                {
                    if let Ok(hz) = set_display_refresh_rate(60) {
                        if let Ok(mut s) = self.shared.lock() {
                            s.current_hz = hz;
                            s.status_msg = "Display refresh rate set to 60 Hz.".into();
                        }
                        show_screen_osd_popup("Display: 60 Hz");
                    }
                }

                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new(format!("{} Hz", max_hz))
                                .size(11.8)
                                .strong()
                                .color(if !is_60 {
                                    egui::Color32::WHITE
                                } else {
                                    pal.text_main
                                }),
                        )
                        .fill(if !is_60 { pal.accent } else { pal.btn_inactive })
                        .min_size(egui::vec2(68.0, 26.0)),
                    )
                    .clicked()
                {
                    if let Ok(hz) = set_display_refresh_rate(max_hz) {
                        if let Ok(mut s) = self.shared.lock() {
                            s.current_hz = hz;
                            s.status_msg = format!("Display refresh rate set to {} Hz.", hz);
                        }
                        show_screen_osd_popup(&format!("Display: {} Hz", hz));
                    }
                }

                if self.panel_overdrive_supported {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut od = self.panel_overdrive_enabled;
                        if toggle_switch(ui, &mut od, true, pal) {
                            self.toggle_panel_overdrive(od);
                        }
                        ui.label(
                            egui::RichText::new("Overdrive (3ms)")
                                .size(11.5)
                                .color(pal.text_sub),
                        );
                    });
                }
            });

            ui.add_space(7.0);
            ui.separator();
            ui.add_space(6.0);

            let health_text = format!(
                "Health {:.0}% ({:.1}/{:.0} Wh)",
                stats.battery_health_pct, stats.battery_full_wh, stats.battery_design_wh
            );
            section_header(ui, "Battery Care", Some((&health_text, pal.text_sub)), pal);
            ui.add_space(5.0);

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("Limit: {}%", self.settings.battery_limit))
                        .size(12.0)
                        .strong(),
                );
                let slider =
                    egui::Slider::new(&mut self.settings.battery_limit, 40..=100).show_value(false);
                if ui.add(slider).changed() {
                    let _ = acpi::acpi_set(DEV_BATTERY_LIMIT, self.settings.battery_limit);
                    if let Ok(mut s) = self.shared.lock() {
                        s.battery_limit = self.settings.battery_limit;
                        s.trip_mode_100 = false;
                    }
                    self.settings.save();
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
                        self.settings.battery_limit = preset;
                        let _ = acpi::acpi_set(DEV_BATTERY_LIMIT, preset);
                        if let Ok(mut s) = self.shared.lock() {
                            s.battery_limit = preset;
                            s.trip_mode_100 = false;
                            s.status_msg = format!("Battery charge limit set to {}%.", preset);
                        }
                        self.settings.save();
                        show_screen_osd_popup(&format!("Battery Limit: {}%", preset));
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
                        let next_trip = !trip_mode_100;
                        if next_trip {
                            let prev = self.settings.battery_limit.min(80);
                            self.settings.battery_limit = 100;
                            let _ = acpi::acpi_set(DEV_BATTERY_LIMIT, 100);
                            if let Ok(mut s) = self.shared.lock() {
                                s.saved_limit_before_trip = prev;
                                s.battery_limit = 100;
                                s.trip_mode_100 = true;
                                s.status_msg = format!(
                                    "Trip Mode ON: Charging to 100% once (will restore {}%).",
                                    prev
                                );
                            }
                            show_screen_osd_popup("Trip Mode: Charge 100% Once");
                        } else {
                            let restore = self
                                .shared
                                .lock()
                                .map(|s| s.saved_limit_before_trip)
                                .unwrap_or(80);
                            self.settings.battery_limit = restore;
                            let _ = acpi::acpi_set(DEV_BATTERY_LIMIT, restore);
                            if let Ok(mut s) = self.shared.lock() {
                                s.battery_limit = restore;
                                s.trip_mode_100 = false;
                                s.status_msg =
                                    format!("Trip Mode OFF: Restored {}% charge limit.", restore);
                            }
                        }
                        self.settings.save();
                    }
                });
            });
        });

        ui.add_space(7.0);

        // 4. COMPACT KEYBOARD QUICK BAR
        draw_card(ui, pal, |ui| {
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
                        show_screen_osd_popup(&format!(
                            "Keyboard Brightness: {}",
                            kbd_level_name(lvl)
                        ));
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
        });

        ui.add_space(7.0);

        // 5. LIVE THERMAL HISTORY (60s)
        draw_card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                let (bar_rect, _) =
                    ui.allocate_exact_size(egui::vec2(3.5, 14.0), egui::Sense::hover());
                ui.painter().rect_filled(bar_rect, 2.0, pal.accent);
                ui.label(
                    egui::RichText::new("Live Thermal History (60s)")
                        .size(12.5)
                        .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!("● GPU {}°C", stats.gpu_temp))
                            .size(11.2)
                            .strong()
                            .color(egui::Color32::from_rgb(46, 204, 113)),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(format!("● CPU {}°C", stats.cpu_temp))
                            .size(11.2)
                            .strong()
                            .color(egui::Color32::from_rgb(240, 62, 82)),
                    );
                });
            });

            ui.add_space(5.0);
            let desired = egui::vec2(ui.available_width(), 92.0);
            let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::hover());
            let painter = ui.painter_at(rect);

            painter.rect_filled(rect, 5.0, pal.surface);
            painter.rect_stroke(rect, 5.0, egui::Stroke::new(1.0_f32, pal.card_border));

            let plot_left = rect.left() + 34.0;
            let plot_right = rect.right() - 8.0;
            let plot_top = rect.top() + 8.0;
            let plot_bottom = rect.bottom() - 8.0;
            let plot_w = (plot_right - plot_left).max(10.0);
            let plot_h = (plot_bottom - plot_top).max(10.0);

            for temp_line in [40.0f32, 65.0, 90.0] {
                let norm = ((temp_line - 20.0) / 80.0).clamp(0.0, 1.0);
                let y = plot_bottom - norm * plot_h;
                painter.line_segment(
                    [egui::pos2(plot_left, y), egui::pos2(plot_right, y)],
                    egui::Stroke::new(0.8_f32, pal.card_border),
                );
                painter.text(
                    egui::pos2(rect.left() + 5.0, y),
                    egui::Align2::LEFT_CENTER,
                    format!("{:.0}°", temp_line),
                    egui::FontId::proportional(10.0),
                    pal.text_sub,
                );
            }

            let draw_series = |hist: &VecDeque<f32>, col: egui::Color32| {
                if hist.len() < 2 {
                    return;
                }
                let step_x = plot_w / 59.0;
                let pts: Vec<egui::Pos2> = hist
                    .iter()
                    .enumerate()
                    .map(|(i, &val)| {
                        let x = plot_left + (i as f32) * step_x;
                        let norm = ((val - 20.0) / 80.0).clamp(0.0, 1.0);
                        let y = plot_bottom - norm * plot_h;
                        egui::pos2(x, y)
                    })
                    .collect();
                for w in pts.windows(2) {
                    painter.line_segment([w[0], w[1]], egui::Stroke::new(2.0_f32, col));
                }
            };

            draw_series(&stats.gpu_history, egui::Color32::from_rgb(46, 204, 113));
            draw_series(&stats.cpu_history, egui::Color32::from_rgb(240, 62, 82));

            if let Some(mouse_pos) = response.hover_pos() {
                if mouse_pos.x >= plot_left && mouse_pos.x <= plot_right {
                    let ratio = ((mouse_pos.x - plot_left) / plot_w).clamp(0.0, 1.0);
                    let idx = ((ratio * 59.0).round() as usize).min(59);
                    let x_snap = plot_left + (idx as f32 / 59.0) * plot_w;
                    painter.line_segment(
                        [egui::pos2(x_snap, plot_top), egui::pos2(x_snap, plot_bottom)],
                        egui::Stroke::new(1.0_f32, pal.text_sub),
                    );
                    let c_val = stats.cpu_history.get(idx).copied().unwrap_or(0.0);
                    let g_val = stats.gpu_history.get(idx).copied().unwrap_or(0.0);
                    let secs_ago = 59usize.saturating_sub(idx);
                    painter.text(
                        egui::pos2(plot_left + 6.0, plot_top + 2.0),
                        egui::Align2::LEFT_TOP,
                        format!("-{}s  |  CPU: {:.0}°C  •  GPU: {:.0}°C", secs_ago, c_val, g_val),
                        egui::FontId::proportional(11.0),
                        pal.text_main,
                    );
                }
            }
        });
    }

    fn render_cooling(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        stats: &HardwareStats,
        mut fan_mode: u8,
        mut man_cpu: u8,
        mut man_gpu: u8,
        thermal_override: bool,
    ) {
        let mut changed = false;

        // 1. MASTER FAN CONTROL MODE
        draw_card(ui, pal, |ui| {
            let badge = if thermal_override {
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
                    show_screen_osd_popup("Fans: BIOS Auto");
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
                    show_screen_osd_popup("Fans: Manual Speed");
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
                    show_screen_osd_popup("Fans: Custom Curve");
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
                        if thermal_override {
                            "Overridden to >=85% until <=72°C"
                        } else {
                            "Auto-boosts >=78°C"
                        },
                        if thermal_override {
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
            if let Ok(mut hs) = self.hid_shared.lock() {
                hs.fan_mode = fan_mode;
            }
            if let Ok(mut s) = self.shared.lock() {
                s.fan_mode = fan_mode;
                s.manual_cpu_pct = man_cpu;
                s.manual_gpu_pct = man_gpu;
                if fan_mode != 1 {
                    s.thermal_override_active = false;
                }
            }
            if fan_mode == 1 {
                let _ = acpi::acpi_set_fan_curve(DEV_CPU_FAN_CURVE, &CURVE_TEMPS, &[man_cpu; 8]);
                let _ = acpi::acpi_set_fan_curve(DEV_GPU_FAN_CURVE, &CURVE_TEMPS, &[man_gpu; 8]);
            } else if fan_mode == 2 {
                self.settings.cpu_curve =
                    acpi::sanitize_fan_curve(&CURVE_TEMPS, &self.settings.cpu_curve);
                self.settings.gpu_curve =
                    acpi::sanitize_fan_curve(&CURVE_TEMPS, &self.settings.gpu_curve);
                self.settings.save();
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
                        show_screen_osd_popup(&format!("CPU Boost: {}", b_title));
                    }
                }
            });
        });

        // 4. RYZEN CPU POWER LIMITS (SPL & sPPT — Supported natively on ROG Strix G513IM!)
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
                            .add(egui::Slider::new(&mut self.settings.ppt_spl_w, 15..=80).suffix(" W"))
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
                            .add(egui::Slider::new(&mut self.settings.ppt_sppt_w, 15..=80).suffix(" W"))
                            .changed()
                        {
                            if self.settings.ppt_sppt_w < self.settings.ppt_spl_w {
                                self.settings.ppt_spl_w = self.settings.ppt_sppt_w;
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

    fn render_lighting(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, hid_status: &str) {
        // 1. BRIGHTNESS & AURA EFFECT MODES (All 5 real PID_1866 modes!)
        draw_card(ui, pal, |ui| {
            let ok_col = if !hid_status.starts_with("Disconnected") && !hid_status.starts_with("HID ") {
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
                    egui::RichText::new("Live Brightness (Synced with Fn+F2 / Fn+F3)")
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
                        let _ = self.hid_tx.send(HidCommand::WakeAndReset);
                        show_screen_osd_popup("Keyboard Lights Restored");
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
                        show_screen_osd_popup(&format!("Keyboard Brightness: {}", name));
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
                        show_screen_osd_popup(&format!("Aura Mode: {}", aura_mode_name(m_id)));
                    }
                }
            });
        });

        ui.add_space(7.0);

        // 2. COLOR STUDIO & 12 PRESETS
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
                    // Secondary color picker for Breathing mode!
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
                        let border = if is_sel {
                            swatch_col
                        } else {
                            pal.card_border
                        };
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
                ui.label(egui::RichText::new("Top Keyboard Backlight (Awake)").size(11.8).strong());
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
                    if toggle_switch(ui, &mut dl, true, pal) {
                        if set_windows_dynamic_lighting(dl) {
                            self.win_dynamic_lighting_on = dl;
                            if !dl {
                                let _ = self.hid_tx.send(HidCommand::WakeAndReset);
                            }
                            show_screen_osd_popup(if dl {
                                "Win Dynamic Lighting: ON"
                            } else {
                                "Win Dynamic Lighting: OFF"
                            });
                        }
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
                    if let Ok(mut s) = self.shared.lock() {
                        s.idle_kbd_off_mins = self.settings.idle_kbd_off_mins;
                    }
                    self.settings.save();
                }
            });
        });
    }

    fn render_settings(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        stats: &HardwareStats,
        last_hid_code: u8,
        hid_status: &str,
        laptop_model: &str,
    ) {
        // 1. BIOS & FIRMWARE CONTROLS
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

            // BIOS BOOT SOUND ROW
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
                                        .size(12.2)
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
                                .size(10.8)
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

            // LCD PANEL OVERDRIVE ROW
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
                                        .size(12.2)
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
                                .size(10.8)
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

        // 2. AUTOMATION & BEHAVIOR
        draw_card(ui, pal, |ui| {
            section_header(ui, "Automation & Behavior", None, pal);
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

            if row_toggle(
                ui,
                "Auto-Switch Profile & Refresh Rate on AC / Battery",
                "Performance + Max Hz on AC, Silent + 60 Hz on Battery (active even in tray)",
                &mut self.settings.auto_power_switch,
            ) {
                if let Ok(mut s) = self.shared.lock() {
                    s.auto_power_switch = self.settings.auto_power_switch;
                }
                self.settings.save();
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
            }

            if row_toggle(
                ui,
                "Auto-Stop Armoury Crate & ROG Live Service on Startup",
                "Stops conflicting Armoury Crate + ROG Live Aura daemon while keeping AsusOptimization active",
                &mut self.settings.auto_kill_ac,
            ) {
                self.settings.save();
            }
        });

        ui.add_space(6.0);

        // 3. UI THEME
        draw_card(ui, pal, |ui| {
            section_header(ui, "Appearance & Theme", None, pal);
            ui.add_space(5.0);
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
                                    .size(11.5)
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

        // 4. SERVICES & DIAGNOSTICS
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
                    let _ = self.hid_tx.send(HidCommand::ReInit);
                    show_screen_osd_popup("Stopped Conflicting ASUS Services");
                }

                if ui.button("Reconnect Keyboard HID").clicked() {
                    let _ = self.hid_tx.send(HidCommand::ReInit);
                    show_screen_osd_popup("Keyboard USB HID Re-Initialized");
                }
            });

            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(format!(
                    "HID: {}  |  Last Key: 0x{:02X}  |  Battery: {:.1}/{:.1} Wh ({:.0}%)",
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
                    "Fn+F2/F3 Kbd  •  Fn+F4 Aura (5 modes)  •  Fn+F5 Profile  •  ROG Key / Ctrl+Shift+F12 Window",
                )
                .size(10.4)
                .color(pal.text_sub),
            );
        });
    }
}

impl eframe::App for RogApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let pal = get_palette(self.settings.ui_theme);
        pal.bg.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let _ = get_main_hwnd();

        if !self.dwm_theme_applied {
            let pal = get_palette(self.settings.ui_theme);
            apply_dwm_dark_titlebar(!pal.is_light);
            if self.settings.always_on_top {
                apply_topmost_state(true);
            }
            self.dwm_theme_applied = true;
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            hide_main_window_to_tray();
        }

        let hk_ev = HOTKEY_EVENT.lock().ok().and_then(|mut h| h.take());
        if let Some(hk_id) = hk_ev {
            match hk_id {
                3 => {
                    self.settings.aura_mode = (self.settings.aura_mode + 1) % AURA_MODE_COUNT;
                    self.send_current_aura(true);
                    show_screen_osd_popup(&format!(
                        "Aura Mode: {}",
                        aura_mode_name(self.settings.aura_mode)
                    ));
                }
                4 => {
                    let next = match self.settings.perf_mode {
                        2 => 0,
                        0 => 1,
                        _ => 2,
                    };
                    self.apply_perf_mode(next);
                }
                _ => {}
            }
        }

        let tray_cmd = TRAY_ACTION.lock().ok().and_then(|mut a| a.take());
        if let Some(cmd) = tray_cmd {
            match cmd {
                1 => {
                    if self.mini_hud_mode {
                        self.set_mini_hud(ctx, false);
                    }
                }
                2 => self.set_mini_hud(ctx, !self.mini_hud_mode),
                10 => self.apply_perf_mode(2),
                11 => self.apply_perf_mode(0),
                12 => self.apply_perf_mode(1),
                20 => switch_gpu_in_background(
                    Arc::clone(&self.shared),
                    Arc::clone(&self.nvml),
                    1,
                ),
                21 => switch_gpu_in_background(
                    Arc::clone(&self.shared),
                    Arc::clone(&self.nvml),
                    0,
                ),
                30 => {
                    if let Ok(hz) = set_display_refresh_rate(60) {
                        if let Ok(mut s) = self.shared.lock() {
                            s.current_hz = hz;
                        }
                        show_screen_osd_popup("Display: 60 Hz");
                    }
                }
                31 => {
                    let max_hz = self.shared.lock().map(|s| s.max_hz).unwrap_or(144);
                    if let Ok(hz) = set_display_refresh_rate(max_hz) {
                        if let Ok(mut s) = self.shared.lock() {
                            s.current_hz = hz;
                        }
                        show_screen_osd_popup(&format!("Display: {} Hz", hz));
                    }
                }
                _ => {}
            }
        }

        let (
            gpu_eco,
            gpu_switching,
            status_msg,
            stats,
            last_hid_code,
            hid_status,
            current_hz,
            max_hz,
            trip_mode_100,
            fan_mode,
            man_cpu,
            man_gpu,
            thermal_override,
            laptop_model,
        ) = self.sync_from_background();

        let pal = get_palette(self.settings.ui_theme);
        if self.applied_theme_id != Some(self.settings.ui_theme) {
            apply_egui_theme(ctx, &pal);
            apply_dwm_dark_titlebar(!pal.is_light);
            self.applied_theme_id = Some(self.settings.ui_theme);
        }

        // ==================== MINI-HUD OVERLAY ====================
        if self.mini_hud_mode {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "CPU {}°C ({:.0}%)  |  GPU {}°C ({:.0}W)  |  {} RPM  |  {}% ({:.1}W)  |  RAM {}%",
                            stats.cpu_temp,
                            stats.cpu_usage,
                            stats.gpu_temp,
                            stats.gpu_power_w,
                            stats.cpu_fan_rpm,
                            stats.battery_pct,
                            stats.battery_rate_w,
                            stats.ram_load_pct
                        ))
                        .size(12.0)
                        .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Expand").clicked() {
                            self.set_mini_hud(ctx, false);
                        }
                    });
                });
            });
            ctx.request_repaint_after(Duration::from_millis(800));
            return;
        }

        // ==================== BOTTOM STATUS BAR (Fixed height, never clipped!) ====================
        egui::TopBottomPanel::bottom("status_footer")
            .exact_height(28.0)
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
                            .size(11.0)
                            .color(pal.text_sub),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new("v7.3")
                                .size(11.0)
                                .strong()
                                .color(pal.accent),
                        );
                    });
                });
            });

        // ==================== MAIN WINDOW v7.1 ====================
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

                    for (pg, label) in [
                        (ViewPage::Dashboard, "Dashboard"),
                        (ViewPage::Cooling, "Cooling"),
                        (ViewPage::Lighting, "Lighting"),
                        (ViewPage::Settings, "Settings"),
                    ] {
                        let active = self.page == pg;
                        let btn = egui::Button::new(
                            egui::RichText::new(label)
                                .size(12.0)
                                .strong()
                                .color(if active {
                                    egui::Color32::WHITE
                                } else {
                                    pal.text_main
                                }),
                        )
                        .fill(if active { pal.accent } else { pal.btn_inactive })
                        .min_size(egui::vec2(74.0, 27.0));

                        if ui.add(btn).clicked() {
                            self.page = pg;
                            if pg == ViewPage::Settings {
                                self.refresh_bios_toggles();
                            } else if pg == ViewPage::Lighting {
                                self.win_dynamic_lighting_on = get_windows_dynamic_lighting();
                            }
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(egui::RichText::new("HUD").size(11.5).strong())
                                    .fill(pal.btn_inactive)
                                    .min_size(egui::vec2(44.0, 27.0)),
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
                                        .size(11.2)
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
                                .min_size(egui::vec2(38.0, 27.0)),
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
                self.render_telemetry_bar(ui, &stats, gpu_eco, &pal);
                ui.add_space(8.0);

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.page {
                        ViewPage::Dashboard => {
                            self.render_dashboard(
                                ui,
                                &pal,
                                &stats,
                                gpu_eco,
                                gpu_switching,
                                current_hz,
                                max_hz,
                                trip_mode_100,
                                fan_mode,
                            );
                        }
                        ViewPage::Cooling => {
                            self.render_cooling(
                                ui,
                                &pal,
                                &stats,
                                fan_mode,
                                man_cpu,
                                man_gpu,
                                thermal_override,
                            );
                        }
                        ViewPage::Lighting => {
                            self.render_lighting(ui, &pal, &hid_status);
                        }
                        ViewPage::Settings => {
                            self.render_settings(
                                ui,
                                &pal,
                                &stats,
                                last_hid_code,
                                &hid_status,
                                &laptop_model,
                            );
                        }
                    });
            });

        // Telemetry thread triggers clean 1s repaints when visible; zero wasted wakeups when hidden!
    }
}

pub fn run_app(start_hidden: bool) -> eframe::Result<()> {
    let settings = AppSettings::load();
    let initial_pal = get_palette(settings.ui_theme);
    let icon = Arc::new(build_rog_window_icon());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([590.0, 700.0])
            .with_min_inner_size([540.0, 560.0])
            .with_resizable(true)
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        win32::WINDOW_TITLE,
        options,
        Box::new(move |cc| {
            // Configure lightweight native font & theme BEFORE frame 0 -> ZERO flicker!
            configure_native_fonts(&cc.egui_ctx);
            apply_egui_theme(&cc.egui_ctx, &initial_pal);
            set_egui_context(cc.egui_ctx.clone());
            Ok(Box::new(RogApp::new(start_hidden, settings)))
        }),
    )
}

fn configure_native_fonts(ctx: &egui::Context) {
    if let Ok(segoe_bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        // Lightweight single-font setup (drops unused ~3MB Ubuntu/NotoEmoji bundled fonts for lower RAM!)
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
