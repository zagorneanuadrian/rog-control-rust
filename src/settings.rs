use std::fs;
use std::path::Path;

pub const APP_VERSION: &str = "7.5.0";
pub const SETTINGS_PATH: &str = r"D:\Apps\Armory VC\settings_v65.cfg";
pub const DAEMON_CMD_PATH: &str = r"D:\Apps\Armory VC\.daemon_cmd";
pub const DAEMON_STATE_PATH: &str = r"D:\Apps\Armory VC\.daemon_state";

#[derive(Clone)]
pub struct AppSettings {
    pub ui_theme: u8,
    pub ui_layout: u8, // 0=Classic Tabs, 1=Compact Deck, 2=Sidebar Dashboard, 3=Minimal Fluent
    pub start_minimized: bool,
    pub perf_mode: u32,
    pub battery_limit: u32,
    pub kbd_level: u8,
    pub rgb_color: [u8; 3],
    pub rgb_color2: [u8; 3],
    pub aura_mode: u8, // 0=Static, 1=Breathing, 2=Color Cycle, 3=Rainbow, 4=Strobe
    pub aura_speed: u8,
    pub kbd_zone_enabled: bool,
    pub lightbar_enabled: bool,
    pub aura_boot_sleep: bool,
    pub cpu_boost: u8,
    pub ppt_enabled: bool,
    pub ppt_spl_w: u32,
    pub ppt_sppt_w: u32,
    pub fan_mode: u8, // 0=BIOS Auto, 1=Manual, 2=Custom Curve
    pub manual_cpu_pct: u8,
    pub manual_gpu_pct: u8,
    pub cpu_curve: [u8; 8],
    pub gpu_curve: [u8; 8],
    pub auto_power_switch: bool,
    pub auto_kill_ac: bool,
    pub show_osd: bool,
    pub idle_kbd_off_mins: u32,
    pub always_on_top: bool,
    pub boot_sound: bool,
    pub panel_overdrive: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            ui_theme: 0,
            ui_layout: 1, // Default to Compact Deck, Classic Tabs still selectable as 0
            start_minimized: true,
            perf_mode: 0,
            battery_limit: 80,
            kbd_level: 3,
            rgb_color: [235, 20, 45],
            rgb_color2: [0, 0, 0],
            aura_mode: 0,
            aura_speed: 1,
            kbd_zone_enabled: true,
            lightbar_enabled: true,
            aura_boot_sleep: false,
            cpu_boost: 2,
            ppt_enabled: false,
            ppt_spl_w: 45,
            ppt_sppt_w: 65,
            fan_mode: 0,
            manual_cpu_pct: 50,
            manual_gpu_pct: 50,
            cpu_curve: [20, 30, 40, 50, 65, 80, 90, 100],
            gpu_curve: [20, 30, 45, 55, 70, 85, 95, 100],
            auto_power_switch: true,
            auto_kill_ac: true,
            show_osd: true,
            idle_kbd_off_mins: 0,
            always_on_top: false,
            boot_sound: true,
            panel_overdrive: true,
        }
    }
}

impl AppSettings {
    pub fn save(&self) {
        let cpu_s: Vec<String> = self.cpu_curve.iter().map(|v| v.to_string()).collect();
        let gpu_s: Vec<String> = self.gpu_curve.iter().map(|v| v.to_string()).collect();
        let content = format!(
            "ui_theme={}\nui_layout={}\nstart_minimized={}\nperf_mode={}\nbattery_limit={}\nkbd_level={}\nrgb={},{},{}\nrgb2={},{},{}\naura_mode={}\naura_speed={}\nkbd_zone_enabled={}\nlightbar_enabled={}\naura_boot_sleep={}\ncpu_boost={}\nppt_enabled={}\nppt_spl_w={}\nppt_sppt_w={}\nfan_mode={}\nmanual_cpu_pct={}\nmanual_gpu_pct={}\ncpu_curve={}\ngpu_curve={}\nauto_power_switch={}\nauto_kill_ac={}\nshow_osd={}\nidle_kbd_off_mins={}\nalways_on_top={}\nboot_sound={}\npanel_overdrive={}\n",
            self.ui_theme.min(4),
            self.ui_layout.min(3),
            self.start_minimized,
            self.perf_mode.min(2),
            self.battery_limit.clamp(40, 100),
            self.kbd_level.min(3),
            self.rgb_color[0],
            self.rgb_color[1],
            self.rgb_color[2],
            self.rgb_color2[0],
            self.rgb_color2[1],
            self.rgb_color2[2],
            self.aura_mode.min(4),
            self.aura_speed.min(2),
            self.kbd_zone_enabled,
            self.lightbar_enabled,
            self.aura_boot_sleep,
            self.cpu_boost.min(2),
            self.ppt_enabled,
            self.ppt_spl_w.clamp(15, 80),
            self.ppt_sppt_w.clamp(15, 80),
            self.fan_mode.min(2),
            self.manual_cpu_pct.min(100),
            self.manual_gpu_pct.min(100),
            cpu_s.join(","),
            gpu_s.join(","),
            self.auto_power_switch,
            self.auto_kill_ac,
            self.show_osd,
            self.idle_kbd_off_mins.min(10),
            self.always_on_top,
            self.boot_sound,
            self.panel_overdrive,
        );
        if let Some(parent) = Path::new(SETTINGS_PATH).parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(SETTINGS_PATH, content);
    }

    pub fn load() -> Self {
        let mut s = Self::default();
        if let Ok(txt) = fs::read_to_string(SETTINGS_PATH) {
            for line in txt.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    let v = v.trim();
                    match k.trim() {
                        "ui_theme" => s.ui_theme = v.parse::<u8>().unwrap_or(0).min(4),
                        "ui_layout" => s.ui_layout = v.parse::<u8>().unwrap_or(1).min(3),
                        "start_minimized" => s.start_minimized = v == "true",
                        "perf_mode" => {
                            let pm = v.parse::<u32>().unwrap_or(0);
                            s.perf_mode = if pm <= 2 { pm } else { 0 };
                        }
                        "battery_limit" => {
                            s.battery_limit = v.parse::<u32>().unwrap_or(80).clamp(40, 100);
                        }
                        "kbd_level" => s.kbd_level = v.parse::<u8>().unwrap_or(3).min(3),
                        "rgb" => {
                            let p: Vec<u8> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                            if p.len() == 3 {
                                s.rgb_color = [p[0], p[1], p[2]];
                            }
                        }
                        "rgb2" => {
                            let p: Vec<u8> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                            if p.len() == 3 {
                                s.rgb_color2 = [p[0], p[1], p[2]];
                            }
                        }
                        "aura_mode" => s.aura_mode = v.parse::<u8>().unwrap_or(0).min(4),
                        "aura_speed" => s.aura_speed = v.parse::<u8>().unwrap_or(1).min(2),
                        "kbd_zone_enabled" => s.kbd_zone_enabled = v == "true",
                        "lightbar_enabled" => s.lightbar_enabled = v == "true",
                        "aura_boot_sleep" => s.aura_boot_sleep = v == "true",
                        "cpu_boost" => s.cpu_boost = v.parse::<u8>().unwrap_or(2).min(2),
                        "ppt_enabled" => s.ppt_enabled = v == "true",
                        "ppt_spl_w" => s.ppt_spl_w = v.parse::<u32>().unwrap_or(45).clamp(15, 80),
                        "ppt_sppt_w" => s.ppt_sppt_w = v.parse::<u32>().unwrap_or(65).clamp(15, 80),
                        "fan_mode" => s.fan_mode = v.parse::<u8>().unwrap_or(0).min(2),
                        "manual_cpu_pct" => s.manual_cpu_pct = v.parse::<u8>().unwrap_or(50).min(100),
                        "manual_gpu_pct" => s.manual_gpu_pct = v.parse::<u8>().unwrap_or(50).min(100),
                        "cpu_curve" => {
                            let p: Vec<u8> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                            if p.len() == 8 {
                                s.cpu_curve.copy_from_slice(&p);
                            }
                        }
                        "gpu_curve" => {
                            let p: Vec<u8> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                            if p.len() == 8 {
                                s.gpu_curve.copy_from_slice(&p);
                            }
                        }
                        "auto_power_switch" => s.auto_power_switch = v == "true",
                        "auto_kill_ac" => s.auto_kill_ac = v == "true",
                        "show_osd" => s.show_osd = v == "true",
                        "idle_kbd_off_mins" => {
                            s.idle_kbd_off_mins = v.parse::<u32>().unwrap_or(0).min(10);
                        }
                        "always_on_top" => s.always_on_top = v == "true",
                        "boot_sound" => s.boot_sound = v == "true",
                        "panel_overdrive" => s.panel_overdrive = v == "true",
                        _ => {}
                    }
                }
            }
        }
        s
    }
}
