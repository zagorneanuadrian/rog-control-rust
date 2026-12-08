use crate::acpi::{self, DEV_PERF_MODE};
use crate::win32::{
    bring_window_to_front_respecting_pin, hide_main_window_to_tray, read_asus_kbd_level,
    request_ui_paint, show_screen_osd_popup, sync_asus_kbd_level,
};
use hidapi::{HidApi, HidDevice};
use std::fs;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Logical Aura mode indices (0..=4), mapped to exact ASUS PID_1866 hardware bytes.
pub const AURA_MODE_COUNT: u8 = 5;

#[derive(Clone, Copy)]
pub enum HidCommand {
    SetBrightness(u8),
    SetAura {
        mode: u8,
        r: u8,
        g: u8,
        b: u8,
        r2: u8,
        g2: u8,
        b2: u8,
        speed: u8,
        wake_brightness: Option<u8>,
    },
    SetAuraPower {
        kbd_awake: bool,
        lightbar_awake: bool,
        boot_sleep: bool,
    },
    WakeAndReset,
    ReInit,
}

pub struct HidSharedView {
    pub kbd_level: u8,
    pub aura_mode: u8,
    pub aura_speed: u8,
    pub rgb_color: [u8; 3],
    pub rgb_color2: [u8; 3],
    pub kbd_zone_enabled: bool,
    pub lightbar_enabled: bool,
    pub aura_boot_sleep: bool,
    pub perf_mode: u32,
    pub fan_mode: u8,
    pub last_hid_code: u8,
    pub connected_ifaces: usize,
    pub detected_pid: u16,
    pub hw_backlight_type: String,
    pub hid_status: String,
    pub status_msg: String,
    pub dirty_settings: bool,
}

pub const COLOR_PRESETS: [(&str, [u8; 3]); 12] = [
    ("ROG Red", [235, 20, 45]),
    ("Cyber Cyan", [0, 225, 255]),
    ("Neon Purple", [175, 45, 255]),
    ("Matrix Green", [20, 220, 75]),
    ("Amber Gold", [255, 145, 0]),
    ("Pure White", [245, 248, 255]),
    ("Sakura Pink", [255, 75, 165]),
    ("Ocean Blue", [30, 110, 255]),
    ("Sunset Orange", [255, 70, 25]),
    ("Toxic Lime", [155, 240, 25]),
    ("Ice Blue", [125, 215, 255]),
    ("Warm Gold", [255, 205, 115]),
];

pub fn aura_mode_name(mode: u8) -> &'static str {
    match mode {
        0 => "Static",
        1 => "Breathing",
        2 => "Color Cycle",
        3 => "Rainbow",
        _ => "Strobe",
    }
}

/// Convert logical mode index (0..=4) to exact ASUS N-KEY PID_1866 hardware Aura mode byte.
fn aura_mode_hw_byte(mode: u8) -> u8 {
    match mode {
        0 => 0x00, // Static
        1 => 0x01, // Breathing (2-color pulse with msg[9]=0x01)
        2 => 0x02, // Color Cycle
        3 => 0x03, // Rainbow Wave across 4 zones + Lightbar
        _ => 0x0A, // Real hardware Strobe
    }
}

pub fn kbd_level_name(lvl: u8) -> &'static str {
    match lvl {
        0 => "Off (0%)",
        1 => "Low (33%)",
        2 => "Med (66%)",
        _ => "Max (100%)",
    }
}

struct AsusHidEndpoint {
    dev: HidDevice,
    usage: u16,
    pid: u16,
}

struct AsusHidRig {
    endpoints: Vec<AsusHidEndpoint>,
    hw_type: String,
    pid: u16,
}

impl AsusHidRig {
    fn open() -> Self {
        let mut endpoints = Vec::new();
        let mut pid = 0u16;
        let mut hw_type = "Detecting...".to_string();

        if let Ok(api) = HidApi::new() {
            for info in api.device_list() {
                if info.vendor_id() == 0x0B05 && info.usage_page() == 0xFF31 {
                    if let Ok(d) = info.open_device(&api) {
                        let _ = d.set_blocking_mode(false);
                        let usage = info.usage();
                        let dev_pid = info.product_id();
                        if pid == 0 {
                            pid = dev_pid;
                        }

                        // 0x5A Input/Brightness channel (col04 Usage 0x0076 on ROG Strix G513IM PID_1866)
                        if usage == 0x0076 {
                            let mut init_5a = [0u8; 64];
                            init_5a[0] = 0x5A;
                            init_5a[1..15].copy_from_slice(b"ASUS Tech.Inc.");
                            let _ = d.send_feature_report(&init_5a);
                        }

                        // 0x5D Aura RGB/Lightbar channel (col05 Usage 0x0079 on ROG Strix G513IM PID_1866)
                        if usage == 0x0079 {
                            let mut primer_b9 = [0u8; 64];
                            primer_b9[0] = 0x5D;
                            primer_b9[1] = 0xB9;
                            let _ = d.send_feature_report(&primer_b9);

                            let mut init_5d = [0u8; 64];
                            init_5d[0] = 0x5D;
                            init_5d[1..15].copy_from_slice(b"ASUS Tech.Inc.");
                            let _ = d.send_feature_report(&init_5d);

                            // Live hardware capability probe (G-Helper AuraProbe: 0x5D 0x05 0x20 0x31 0x00 0x20)
                            let mut query = [0u8; 64];
                            query[0] = 0x5D;
                            query[1] = 0x05;
                            query[2] = 0x20;
                            query[3] = 0x31;
                            query[4] = 0x00;
                            query[5] = 0x20;
                            if d.send_feature_report(&query).is_ok() {
                                let mut resp = [0u8; 64];
                                resp[0] = 0x5D;
                                if d.get_feature_report(&mut resp).is_ok()
                                    && resp[1] == 0x05
                                    && resp[2] == 0x20
                                {
                                    let zone_desc = match resp[9] {
                                        0x01 => "1-Zone RGB",
                                        0x02 => "4-Zone RGB",
                                        0x03 => "Per-Key RGB",
                                        _ => "ASUS RGB",
                                    };
                                    let has_bar = (resp[13] & 0x02) != 0;
                                    let has_logo = (resp[13] & 0x01) != 0;
                                    hw_type = match (has_bar, has_logo) {
                                        (true, true) => format!("{} + Lightbar + Logo", zone_desc),
                                        (true, false) => format!("{} + Lightbar", zone_desc),
                                        (false, true) => format!("{} + Logo", zone_desc),
                                        (false, false) => zone_desc.to_string(),
                                    };
                                }
                            }
                        }

                        endpoints.push(AsusHidEndpoint {
                            dev: d,
                            usage,
                            pid: dev_pid,
                        });
                    }
                }
            }
        }

        if endpoints.is_empty() {
            hw_type = "No ASUS HID Found".into();
        } else if hw_type == "Detecting..." {
            hw_type = format!("ASUS HID (PID 0x{:04X})", pid);
        }

        Self {
            endpoints,
            hw_type,
            pid,
        }
    }

    fn is_empty(&self) -> bool {
        self.endpoints.is_empty()
    }

    /// Send 0x5A brightness report strictly via SetFeature to Usage 0x0076 (fallback any).
    fn send_5a_feature(&self, pkt: &[u8; 64]) -> bool {
        let mut any_ok = false;
        let has_76 = self.endpoints.iter().any(|e| e.usage == 0x0076);
        for ep in &self.endpoints {
            if !has_76 || ep.usage == 0x0076 {
                if ep.dev.send_feature_report(pkt).is_ok() {
                    any_ok = true;
                }
            }
        }
        if !any_ok {
            for ep in &self.endpoints {
                if ep.dev.send_feature_report(pkt).is_ok() {
                    any_ok = true;
                }
            }
        }
        any_ok
    }

    /// Send 0x5D Aura packet via FAST Output Report (dev.write — matching G-Helper AsusHid.Write!)
    /// strictly to Usage 0x0079, with SetFeature fallback only if Write fails.
    fn send_5d_output(&self, pkt: &[u8; 64]) -> bool {
        let mut any_ok = false;
        let has_79 = self.endpoints.iter().any(|e| e.usage == 0x0079);
        for ep in &self.endpoints {
            if !has_79 || ep.usage == 0x0079 {
                if ep.dev.write(pkt).is_ok() || ep.dev.send_feature_report(pkt).is_ok() {
                    any_ok = true;
                }
            }
        }
        if !any_ok {
            for ep in &self.endpoints {
                if ep.dev.write(pkt).is_ok() || ep.dev.send_feature_report(pkt).is_ok() {
                    any_ok = true;
                }
            }
        }
        any_ok
    }
}

fn hw_apply_brightness(rig: &AsusHidRig, level: u8) -> bool {
    let clean = level.min(3);
    let mut msg = [0u8; 64];
    msg[0] = 0x5A;
    msg[1] = 0xBA;
    msg[2] = 0xC5;
    msg[3] = 0xC4;
    msg[4] = clean;
    let ok = rig.send_5a_feature(&msg);
    sync_asus_kbd_level(clean);
    ok
}

/// Exact G-Helper AuraPowerMessage (0x5D 0xBD 0x01) verified live on ROG Strix G513IM PID_1866:
///   keyb: BootLogo(0x01) | BootKeyb(0x02) | AwakeLogo(0x04) | AwakeKeyb(0x08) | SleepLogo(0x10) | SleepKeyb(0x20)
///   bar:  AwakeBar(0x01|0x04=0x05) | BootBar(0x02) | SleepBar(0x08)
///   lid:  BootLid(0x11) | AwakeLid(0x22) | SleepLid(0x44)
///   rear: BootRear(0x11) | AwakeRear(0x22) | SleepRear(0x44)
fn hw_apply_aura_power(
    rig: &AsusHidRig,
    kbd_awake: bool,
    lightbar_awake: bool,
    boot_sleep: bool,
) -> bool {
    let mut keyb: u8 = 0;
    let mut bar: u8 = 0;
    let mut lid: u8 = 0;
    let mut rear: u8 = 0;

    if kbd_awake {
        keyb |= (1 << 2) | (1 << 3); // AwakeLogo (0x04) | AwakeKeyb (0x08)
    }
    if lightbar_awake {
        bar |= (1 << 0) | (1 << 2); // AwakeBar (0x05)
        lid |= (1 << 1) | (1 << 5); // AwakeLid (0x22)
        rear |= (1 << 1) | (1 << 5); // AwakeRear (0x22)
    }
    if boot_sleep {
        if kbd_awake {
            keyb |= (1 << 0) | (1 << 1) | (1 << 4) | (1 << 5); // Boot + Sleep Keyb & Logo
        }
        if lightbar_awake {
            bar |= (1 << 1) | (1 << 3); // Boot + Sleep Bar
            lid |= (1 << 0) | (1 << 4) | (1 << 2) | (1 << 6);
            rear |= (1 << 0) | (1 << 4) | (1 << 2) | (1 << 6);
        }
    }

    let mut pwr = [0u8; 64];
    pwr[0] = 0x5D;
    pwr[1] = 0xBD;
    pwr[2] = 0x01;
    pwr[3] = keyb;
    pwr[4] = bar;
    pwr[5] = lid;
    pwr[6] = rear;
    pwr[7] = 0xFF;

    let ok = rig.send_5d_output(&pwr);
    std::thread::sleep(Duration::from_millis(6));

    let mut set_m = [0u8; 64];
    set_m[0] = 0x5D;
    set_m[1] = 0xB5;
    let _ = rig.send_5d_output(&set_m);
    std::thread::sleep(Duration::from_millis(5));

    let mut apply_m = [0u8; 64];
    apply_m[0] = 0x5D;
    apply_m[1] = 0xB4;
    let _ = rig.send_5d_output(&apply_m);
    ok
}

/// Exact G-Helper AuraMessage + MESSAGE_SET + MESSAGE_APPLY sequence over fast 0x5D Output pipe.
fn hw_apply_aura(
    rig: &AsusHidRig,
    mode: u8,
    r: u8,
    g: u8,
    b: u8,
    r2: u8,
    g2: u8,
    b2: u8,
    speed: u8,
    wake_brightness: Option<u8>,
) -> bool {
    let speed_byte = match speed {
        0 => 0xE1, // Slow
        2 => 0xF5, // Fast
        _ => 0xEB, // Normal
    };
    let hw_mode = aura_mode_hw_byte(mode);

    // Exact G-Helper byte 9 rule: 0xFF if black/random, 0x01 for 2-color Breathing, 0x00 otherwise
    let flag9 = if r == 0 && g == 0 && b == 0 {
        0xFF
    } else if mode == 1 {
        0x01
    } else {
        0x00
    };

    let mut msg = [0u8; 64];
    msg[0] = 0x5D;
    msg[1] = 0xB3;
    msg[2] = 0x00; // All zones
    msg[3] = hw_mode;
    msg[4] = r;
    msg[5] = g;
    msg[6] = b;
    msg[7] = speed_byte;
    msg[8] = 0x00; // Direction
    msg[9] = flag9;
    msg[10] = r2;
    msg[11] = g2;
    msg[12] = b2;

    let mut set_m = [0u8; 64];
    set_m[0] = 0x5D;
    set_m[1] = 0xB5;

    let mut apply_m = [0u8; 64];
    apply_m[0] = 0x5D;
    apply_m[1] = 0xB4;

    let ok1 = rig.send_5d_output(&msg);
    std::thread::sleep(Duration::from_millis(5));
    let _ = rig.send_5d_output(&set_m);
    std::thread::sleep(Duration::from_millis(5));
    let _ = rig.send_5d_output(&apply_m);

    if let Some(lvl) = wake_brightness {
        std::thread::sleep(Duration::from_millis(5));
        let _ = hw_apply_brightness(rig, lvl);
    }

    ok1
}

fn update_hid_diagnostics(shared_hid: &Arc<Mutex<HidSharedView>>, rig: &AsusHidRig, last_ok: bool) {
    if let Ok(mut s) = shared_hid.lock() {
        s.connected_ifaces = rig.endpoints.len();
        s.detected_pid = rig.pid;
        s.hw_backlight_type = rig.hw_type.clone();
        s.hid_status = if rig.is_empty() {
            "Disconnected (retrying...)".into()
        } else if last_ok {
            format!("{} (0x{:04X})", rig.hw_type, rig.pid)
        } else {
            format!("HID Warning (0x{:04X})", rig.pid)
        };
    }
}

pub fn spawn_hid_listener(
    start_hidden: bool,
    wakeup_path: &'static str,
    init_mode: u8,
    init_speed: u8,
    init_rgb: [u8; 3],
    init_rgb2: [u8; 3],
    init_lvl: u8,
    init_kbd_zone: bool,
    init_lightbar: bool,
    init_boot_sleep: bool,
    shared_hid: Arc<Mutex<HidSharedView>>,
) -> Sender<HidCommand> {
    let (hid_tx, hid_rx) = mpsc::channel::<HidCommand>();

    std::thread::spawn(move || {
        if start_hidden {
            std::thread::sleep(Duration::from_millis(600));
            hide_main_window_to_tray();
        }

        let mut rig = AsusHidRig::open();

        // Read real-time keyboard brightness from ASUSOptimization on startup if available
        let startup_lvl = read_asus_kbd_level().unwrap_or(init_lvl).min(3);
        if let Ok(mut s) = shared_hid.lock() {
            if s.kbd_level != startup_lvl {
                s.kbd_level = startup_lvl;
                s.dirty_settings = true;
            }
        }

        // Always restore exact AwakeKeyb + Lightbar power bits on startup!
        let ok_pwr = hw_apply_aura_power(&rig, init_kbd_zone, init_lightbar, init_boot_sleep);
        let ok_aura = hw_apply_aura(
            &rig,
            init_mode,
            init_rgb[0],
            init_rgb[1],
            init_rgb[2],
            init_rgb2[0],
            init_rgb2[1],
            init_rgb2[2],
            init_speed,
            Some(startup_lvl),
        );
        update_hid_diagnostics(&shared_hid, &rig, ok_pwr && ok_aura);

        let mut last_key_instant = Instant::now();
        let mut last_reinit_check = Instant::now();
        let mut last_reg_poll = Instant::now();
        let mut last_our_brightness_write = Instant::now() - Duration::from_secs(5);
        let mut last_observed_reg_lvl = read_asus_kbd_level();

        loop {
            if fs::metadata(wakeup_path).is_ok() {
                let _ = fs::remove_file(wakeup_path);
                bring_window_to_front_respecting_pin();
            }

            if rig.is_empty() && last_reinit_check.elapsed() >= Duration::from_secs(4) {
                last_reinit_check = Instant::now();
                rig = AsusHidRig::open();
                update_hid_diagnostics(&shared_hid, &rig, !rig.is_empty());
            }

            // Real-time keyboard brightness synchronization every 450ms!
            // If ASUSOptimization or Fn+F2/F3 changes brightness externally, reflect it live in UI.
            if last_reg_poll.elapsed() >= Duration::from_millis(450)
                && last_our_brightness_write.elapsed() >= Duration::from_millis(750)
            {
                last_reg_poll = Instant::now();
                if let Some(live_lvl) = read_asus_kbd_level() {
                    if last_observed_reg_lvl != Some(live_lvl) {
                        last_observed_reg_lvl = Some(live_lvl);
                        let changed = {
                            let mut s = shared_hid.lock().unwrap();
                            if s.kbd_level != live_lvl {
                                s.kbd_level = live_lvl;
                                s.dirty_settings = true;
                                true
                            } else {
                                false
                            }
                        };
                        if changed {
                            request_ui_paint();
                        }
                    }
                }
            }

            // Drain & coalesce queued HID commands so rapid color/mode changes NEVER lag or glitch!
            let mut pending_brightness: Option<u8> = None;
            let mut pending_aura: Option<(u8, u8, u8, u8, u8, u8, u8, u8, Option<u8>)> = None;
            let mut pending_power: Option<(bool, bool, bool)> = None;
            let mut need_reinit = false;
            let mut need_wake_reset = false;

            while let Ok(cmd) = hid_rx.try_recv() {
                match cmd {
                    HidCommand::ReInit => need_reinit = true,
                    HidCommand::WakeAndReset => need_wake_reset = true,
                    HidCommand::SetBrightness(lvl) => pending_brightness = Some(lvl),
                    HidCommand::SetAura {
                        mode,
                        r,
                        g,
                        b,
                        r2,
                        g2,
                        b2,
                        speed,
                        wake_brightness,
                    } => {
                        pending_aura = Some((mode, r, g, b, r2, g2, b2, speed, wake_brightness));
                    }
                    HidCommand::SetAuraPower {
                        kbd_awake,
                        lightbar_awake,
                        boot_sleep,
                    } => {
                        pending_power = Some((kbd_awake, lightbar_awake, boot_sleep));
                    }
                }
            }

            if need_reinit || need_wake_reset {
                rig = AsusHidRig::open();
                let (m, spd, c1, c2, lvl, kz, lb, bs) = {
                    let mut s = shared_hid.lock().unwrap();
                    if need_wake_reset {
                        s.kbd_zone_enabled = true;
                        if s.kbd_level == 0 {
                            s.kbd_level = 3;
                        }
                        s.dirty_settings = true;
                    }
                    (
                        s.aura_mode,
                        s.aura_speed,
                        s.rgb_color,
                        s.rgb_color2,
                        s.kbd_level,
                        s.kbd_zone_enabled,
                        s.lightbar_enabled,
                        s.aura_boot_sleep,
                    )
                };
                let ok1 = hw_apply_aura_power(&rig, kz, lb, bs);
                let ok2 = hw_apply_aura(
                    &rig,
                    m,
                    c1[0],
                    c1[1],
                    c1[2],
                    c2[0],
                    c2[1],
                    c2[2],
                    spd,
                    Some(lvl),
                );
                last_our_brightness_write = Instant::now();
                last_observed_reg_lvl = Some(lvl);
                update_hid_diagnostics(&shared_hid, &rig, ok1 && ok2);
                request_ui_paint();
            } else {
                if let Some((ka, la, bs)) = pending_power {
                    if rig.is_empty() {
                        rig = AsusHidRig::open();
                    }
                    let ok = hw_apply_aura_power(&rig, ka, la, bs);
                    update_hid_diagnostics(&shared_hid, &rig, ok);
                }
                if let Some((mode, r, g, b, r2, g2, b2, speed, wake_br)) = pending_aura {
                    if rig.is_empty() {
                        rig = AsusHidRig::open();
                    }
                    let ok = hw_apply_aura(&rig, mode, r, g, b, r2, g2, b2, speed, wake_br);
                    if let Some(lvl) = wake_br {
                        last_our_brightness_write = Instant::now();
                        last_observed_reg_lvl = Some(lvl);
                    }
                    update_hid_diagnostics(&shared_hid, &rig, ok);
                }
                if let Some(lvl) = pending_brightness {
                    if rig.is_empty() {
                        rig = AsusHidRig::open();
                    }
                    let ok = hw_apply_brightness(&rig, lvl);
                    last_our_brightness_write = Instant::now();
                    last_observed_reg_lvl = Some(lvl);
                    update_hid_diagnostics(&shared_hid, &rig, ok);
                }
            }

            // Read hardware Fn / ROG special key events
            let mut caught_code: Option<u8> = None;
            let mut had_read_error = false;
            for ep in &rig.endpoints {
                let mut buf = [0u8; 64];
                loop {
                    match ep.dev.read(&mut buf) {
                        Ok(0) => break,
                        Ok(len) => {
                            if len >= 2 && (buf[0] == 0x5A || buf[0] == 0x5D) {
                                let c = if buf[1] != 0 {
                                    buf[1]
                                } else if len >= 3 {
                                    buf[2]
                                } else {
                                    0
                                };
                                if c != 0 {
                                    caught_code = Some(c);
                                }
                            }
                        }
                        Err(_) => {
                            had_read_error = true;
                            break;
                        }
                    }
                }
            }

            if had_read_error && last_reinit_check.elapsed() >= Duration::from_secs(3) {
                last_reinit_check = Instant::now();
                rig = AsusHidRig::open();
                update_hid_diagnostics(&shared_hid, &rig, !rig.is_empty());
            }

            if let Some(code) = caught_code {
                if let Ok(mut s) = shared_hid.lock() {
                    s.last_hid_code = code;
                }

                if last_key_instant.elapsed() >= Duration::from_millis(190) {
                    match code {
                        // Physical ROG Key
                        0x38 => {
                            last_key_instant = Instant::now();
                            bring_window_to_front_respecting_pin();
                        }
                        // Fn + F4 (Cycle all 5 Aura Modes)
                        0xB3 | 0xB2 => {
                            last_key_instant = Instant::now();
                            let (new_mode, rgb, rgb2, spd, wake_br) = {
                                let mut s = shared_hid.lock().unwrap();
                                s.aura_mode = (s.aura_mode + 1) % AURA_MODE_COUNT;
                                let wake = if s.kbd_level == 0 {
                                    s.kbd_level = 2;
                                    Some(2)
                                } else {
                                    None
                                };
                                s.dirty_settings = true;
                                (s.aura_mode, s.rgb_color, s.rgb_color2, s.aura_speed, wake)
                            };
                            let _ = hw_apply_aura(
                                &rig, new_mode, rgb[0], rgb[1], rgb[2], rgb2[0], rgb2[1], rgb2[2],
                                spd, wake_br,
                            );
                            if let Some(w) = wake_br {
                                last_our_brightness_write = Instant::now();
                                last_observed_reg_lvl = Some(w);
                            }
                            show_screen_osd_popup(&format!(
                                "Aura Mode: {}",
                                aura_mode_name(new_mode)
                            ));
                            request_ui_paint();
                        }
                        // Fn + F5 (Operating Profile cycle)
                        0xAE | 0x9E => {
                            last_key_instant = Instant::now();
                            let cur_perf = {
                                let s = shared_hid.lock().unwrap();
                                s.perf_mode
                            };
                            let next = match cur_perf {
                                2 => 0,
                                0 => 1,
                                _ => 2,
                            };
                            let _ = acpi::acpi_set(DEV_PERF_MODE, next);
                            let name = match next {
                                2 => "Silent",
                                1 => "Turbo",
                                _ => "Performance",
                            };
                            if let Ok(mut s) = shared_hid.lock() {
                                s.perf_mode = next;
                                s.fan_mode = 0;
                                s.dirty_settings = true;
                                s.status_msg =
                                    format!("Profile switched to {} (BIOS Auto).", name);
                            }
                            show_screen_osd_popup(&format!("Profile: {}", name));
                            request_ui_paint();
                        }
                        // Fn + F2 (Brightness -) & Fn + F3 (Brightness +)
                        // Smart sync with ASUSOptimization: wait 80ms; if ASUSOptimization already
                        // changed KeybdLightLevel, adopt its exact hardware level without double-stepping!
                        0xC5 | 0xC4 => {
                            last_key_instant = Instant::now();
                            let before_reg = read_asus_kbd_level();
                            std::thread::sleep(Duration::from_millis(85));
                            let after_reg = read_asus_kbd_level();

                            let final_lvl = if let (Some(b), Some(a)) = (before_reg, after_reg) {
                                if a != b {
                                    // ASUSOptimization already stepped hardware brightness cleanly!
                                    a
                                } else {
                                    let cur = shared_hid.lock().map(|s| s.kbd_level).unwrap_or(a);
                                    let next = if code == 0xC5 {
                                        cur.saturating_sub(1)
                                    } else {
                                        (cur + 1).min(3)
                                    };
                                    let _ = hw_apply_brightness(&rig, next);
                                    last_our_brightness_write = Instant::now();
                                    next
                                }
                            } else {
                                let cur = shared_hid.lock().map(|s| s.kbd_level).unwrap_or(2);
                                let next = if code == 0xC5 {
                                    cur.saturating_sub(1)
                                } else {
                                    (cur + 1).min(3)
                                };
                                let _ = hw_apply_brightness(&rig, next);
                                last_our_brightness_write = Instant::now();
                                next
                            };

                            last_observed_reg_lvl = Some(final_lvl);
                            if let Ok(mut s) = shared_hid.lock() {
                                s.kbd_level = final_lvl;
                                s.dirty_settings = true;
                            }
                            show_screen_osd_popup(&format!(
                                "Keyboard Brightness: {}",
                                kbd_level_name(final_lvl)
                            ));
                            request_ui_paint();
                        }
                        _ => {}
                    }
                }
            }

            std::thread::sleep(Duration::from_millis(30));
        }
    });

    hid_tx
}
