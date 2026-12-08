use crate::acpi::{self, DEV_PERF_MODE};
use crate::win32::{
    hide_main_window_to_tray, read_asus_kbd_level, request_ui_paint, show_screen_osd_popup,
    sync_asus_kbd_level, toggle_main_window, WINDOW_HIDDEN,
};
use hidapi::{HidApi, HidDevice};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

fn aura_mode_hw_byte(mode: u8) -> u8 {
    match mode {
        0 => 0x00, // Static
        1 => 0x01, // Breathing
        2 => 0x02, // Color Cycle
        3 => 0x03, // Rainbow Wave
        _ => 0x0A, // True Hardware Strobe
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
                        let usage = info.usage();
                        let dev_pid = info.product_id();
                        if pid == 0 {
                            pid = dev_pid;
                        }

                        if usage == 0x0076 {
                            let mut init_5a = [0u8; 64];
                            init_5a[0] = 0x5A;
                            init_5a[1..15].copy_from_slice(b"ASUS Tech.Inc.");
                            let _ = d.send_feature_report(&init_5a);
                        }

                        if usage == 0x0079 {
                            let mut primer_b9 = [0u8; 64];
                            primer_b9[0] = 0x5D;
                            primer_b9[1] = 0xB9;
                            let _ = d.send_feature_report(&primer_b9);

                            let mut init_5d = [0u8; 64];
                            init_5d[0] = 0x5D;
                            init_5d[1..15].copy_from_slice(b"ASUS Tech.Inc.");
                            let _ = d.send_feature_report(&init_5d);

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

                        endpoints.push(AsusHidEndpoint { dev: d, usage });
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

fn open_hotkey_input_device() -> Option<HidDevice> {
    let api = HidApi::new().ok()?;
    // Prefer Usage 0x0076 (col04 0x5A hotkey input endpoint on PID_1866)
    for info in api.device_list() {
        if info.vendor_id() == 0x0B05 && info.usage_page() == 0xFF31 && info.usage() == 0x0076 {
            if let Ok(d) = info.open_device(&api) {
                let _ = d.set_blocking_mode(true);
                return Some(d);
            }
        }
    }
    // Fallback to any 0xFF31 interface
    for info in api.device_list() {
        if info.vendor_id() == 0x0B05 && info.usage_page() == 0xFF31 {
            if let Ok(d) = info.open_device(&api) {
                let _ = d.set_blocking_mode(true);
                return Some(d);
            }
        }
    }
    None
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

/// Exact G-Helper AuraPowerMessage (0x5D 0xBD 0x01) verified live on ROG Strix G513IM PID_1866.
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
            keyb |= (1 << 0) | (1 << 1) | (1 << 4) | (1 << 5);
        }
        if lightbar_awake {
            bar |= (1 << 1) | (1 << 3);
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
    std::thread::sleep(Duration::from_millis(5));

    let mut set_m = [0u8; 64];
    set_m[0] = 0x5D;
    set_m[1] = 0xB5;
    let _ = rig.send_5d_output(&set_m);
    std::thread::sleep(Duration::from_millis(4));

    let mut apply_m = [0u8; 64];
    apply_m[0] = 0x5D;
    apply_m[1] = 0xB4;
    let _ = rig.send_5d_output(&apply_m);
    ok
}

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
        0 => 0xE1,
        2 => 0xF5,
        _ => 0xEB,
    };
    let hw_mode = aura_mode_hw_byte(mode);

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
    msg[2] = 0x00;
    msg[3] = hw_mode;
    msg[4] = r;
    msg[5] = g;
    msg[6] = b;
    msg[7] = speed_byte;
    msg[8] = 0x00;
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
    std::thread::sleep(Duration::from_millis(4));
    let _ = rig.send_5d_output(&set_m);
    std::thread::sleep(Duration::from_millis(4));
    let _ = rig.send_5d_output(&apply_m);

    if let Some(lvl) = wake_brightness {
        std::thread::sleep(Duration::from_millis(4));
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

/// Zero-polling dual-thread HID engine:
///  - Thread A: Blocks on `hid_rx.recv()` (0.000% CPU idle!) for Aura/Brightness writes.
///  - Thread B: Blocks on `dev.read_timeout(1800)` (0.000% CPU idle, <1ms reaction!) for ROG/Fn keys
///              and syncs live brightness from ASUSOptimization while UI is visible.
pub fn spawn_hid_listener(
    start_hidden: bool,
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
    let last_write_ts = Arc::new(Mutex::new(Instant::now() - Duration::from_secs(5)));

    // THREAD A: Blocking HID Command Writer (0.000% CPU when idle)
    {
        let shared_w = Arc::clone(&shared_hid);
        let write_ts_w = Arc::clone(&last_write_ts);
        std::thread::spawn(move || {
            if start_hidden {
                std::thread::sleep(Duration::from_millis(450));
                hide_main_window_to_tray();
            }

            let mut rig = AsusHidRig::open();

            // Read live brightness from ASUSOptimization on startup (fallback saved setting)
            let startup_lvl = read_asus_kbd_level().unwrap_or(init_lvl).min(3);
            if let Ok(mut s) = shared_w.lock() {
                if s.kbd_level != startup_lvl {
                    s.kbd_level = startup_lvl;
                    s.dirty_settings = true;
                }
            }

            // Guarantee Top Keyboard (0x08) + Lightbar (0x05) power bits are cleanly active!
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
            if let Ok(mut ts) = write_ts_w.lock() {
                *ts = Instant::now();
            }
            update_hid_diagnostics(&shared_w, &rig, ok_pwr && ok_aura);

            // Blocking receive loop: 0% CPU until a command arrives!
            while let Ok(first_cmd) = hid_rx.recv() {
                let mut pending_brightness: Option<u8> = None;
                let mut pending_aura: Option<(u8, u8, u8, u8, u8, u8, u8, u8, Option<u8>)> = None;
                let mut pending_power: Option<(bool, bool, bool)> = None;
                let mut need_reinit = false;
                let mut need_wake_reset = false;

                let mut apply_cmd = |cmd: HidCommand| match cmd {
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
                };

                apply_cmd(first_cmd);
                // Coalesce any burst of commands already queued
                while let Ok(more) = hid_rx.try_recv() {
                    apply_cmd(more);
                }

                if need_reinit || need_wake_reset {
                    rig = AsusHidRig::open();
                    let (m, spd, c1, c2, lvl, kz, lb, bs) = {
                        let mut s = shared_w.lock().unwrap();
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
                    if let Ok(mut ts) = write_ts_w.lock() {
                        *ts = Instant::now();
                    }
                    update_hid_diagnostics(&shared_w, &rig, ok1 && ok2);
                    request_ui_paint();
                    continue;
                }

                if let Some((ka, la, bs)) = pending_power {
                    if rig.is_empty() {
                        rig = AsusHidRig::open();
                    }
                    let ok = hw_apply_aura_power(&rig, ka, la, bs);
                    update_hid_diagnostics(&shared_w, &rig, ok);
                }
                if let Some((mode, r, g, b, r2, g2, b2, speed, wake_br)) = pending_aura {
                    if rig.is_empty() {
                        rig = AsusHidRig::open();
                    }
                    let ok = hw_apply_aura(&rig, mode, r, g, b, r2, g2, b2, speed, wake_br);
                    if wake_br.is_some() {
                        if let Ok(mut ts) = write_ts_w.lock() {
                            *ts = Instant::now();
                        }
                    }
                    update_hid_diagnostics(&shared_w, &rig, ok);
                }
                if let Some(lvl) = pending_brightness {
                    if rig.is_empty() {
                        rig = AsusHidRig::open();
                    }
                    let ok = hw_apply_brightness(&rig, lvl);
                    if let Ok(mut ts) = write_ts_w.lock() {
                        *ts = Instant::now();
                    }
                    update_hid_diagnostics(&shared_w, &rig, ok);
                }
            }
        });
    }

    // THREAD B: Blocking Hardware Key Listener (0.000% CPU idle, <1ms wakeup on ROG / Fn keys!)
    {
        let shared_r = Arc::clone(&shared_hid);
        let tx_keys = hid_tx.clone();
        let write_ts_r = Arc::clone(&last_write_ts);

        std::thread::spawn(move || {
            let mut input_dev = open_hotkey_input_device();
            let mut last_key_instant = Instant::now() - Duration::from_secs(1);
            let mut last_observed_reg_lvl = read_asus_kbd_level();

            loop {
                if input_dev.is_none() {
                    std::thread::sleep(Duration::from_secs(4));
                    input_dev = open_hotkey_input_device();
                    continue;
                }

                let mut buf = [0u8; 64];
                // Blocks inside Windows kernel WaitForSingleObject — 0.000% CPU until a key is pressed
                // or 1500ms timeout fires for live brightness sync (only when window is visible).
                let read_res = input_dev.as_ref().unwrap().read_timeout(&mut buf, 1500);

                match read_res {
                    Ok(0) => {
                        // Timeout: sync live brightness from ASUSOptimization only when UI is visible
                        if !WINDOW_HIDDEN.load(Ordering::Relaxed) {
                            let recent_write = write_ts_r
                                .lock()
                                .map(|t| t.elapsed() < Duration::from_millis(900))
                                .unwrap_or(false);
                            if !recent_write {
                                if let Some(live_lvl) = read_asus_kbd_level() {
                                    if last_observed_reg_lvl != Some(live_lvl) {
                                        last_observed_reg_lvl = Some(live_lvl);
                                        let changed = {
                                            let mut s = shared_r.lock().unwrap();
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
                        }
                    }
                    Ok(len) => {
                        if len >= 2 && (buf[0] == 0x5A || buf[0] == 0x5D) {
                            let code = if buf[1] != 0 {
                                buf[1]
                            } else if len >= 3 {
                                buf[2]
                            } else {
                                0
                            };
                            if code == 0 {
                                continue;
                            }
                            if let Ok(mut s) = shared_r.lock() {
                                s.last_hid_code = code;
                            }

                            if last_key_instant.elapsed() < Duration::from_millis(190) {
                                continue;
                            }

                            match code {
                                // Physical ROG Key -> Toggle Open / Hide immediately!
                                0x38 => {
                                    last_key_instant = Instant::now();
                                    toggle_main_window();
                                }
                                // Fn + F4 (Cycle all 5 Aura Modes)
                                0xB3 | 0xB2 => {
                                    last_key_instant = Instant::now();
                                    let (new_mode, rgb, rgb2, spd, wake_br) = {
                                        let mut s = shared_r.lock().unwrap();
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
                                    let _ = tx_keys.send(HidCommand::SetAura {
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
                                    show_screen_osd_popup(&format!(
                                        "Aura Mode: {}",
                                        aura_mode_name(new_mode)
                                    ));
                                    request_ui_paint();
                                }
                                // Fn + F5 (Operating Profile cycle)
                                0xAE | 0x9E => {
                                    last_key_instant = Instant::now();
                                    let cur_perf =
                                        shared_r.lock().map(|s| s.perf_mode).unwrap_or(0);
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
                                    if let Ok(mut s) = shared_r.lock() {
                                        s.perf_mode = next;
                                        s.fan_mode = 0;
                                        s.dirty_settings = true;
                                        s.status_msg =
                                            format!("Profile switched to {} (BIOS Auto).", name);
                                    }
                                    show_screen_osd_popup(&format!("Profile: {}", name));
                                    request_ui_paint();
                                }
                                // Fn + F2 / Fn + F3: sync cleanly with ASUSOptimization without double-stepping
                                0xC5 | 0xC4 => {
                                    last_key_instant = Instant::now();
                                    let before_reg = read_asus_kbd_level();
                                    std::thread::sleep(Duration::from_millis(85));
                                    let after_reg = read_asus_kbd_level();

                                    let final_lvl =
                                        if let (Some(b), Some(a)) = (before_reg, after_reg) {
                                            if a != b {
                                                a
                                            } else {
                                                let cur = shared_r
                                                    .lock()
                                                    .map(|s| s.kbd_level)
                                                    .unwrap_or(a);
                                                let next = if code == 0xC5 {
                                                    cur.saturating_sub(1)
                                                } else {
                                                    (cur + 1).min(3)
                                                };
                                                let _ = tx_keys.send(HidCommand::SetBrightness(next));
                                                next
                                            }
                                        } else {
                                            let cur = shared_r
                                                .lock()
                                                .map(|s| s.kbd_level)
                                                .unwrap_or(2);
                                            let next = if code == 0xC5 {
                                                cur.saturating_sub(1)
                                            } else {
                                                (cur + 1).min(3)
                                            };
                                            let _ = tx_keys.send(HidCommand::SetBrightness(next));
                                            next
                                        };

                                    last_observed_reg_lvl = Some(final_lvl);
                                    if let Ok(mut s) = shared_r.lock() {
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
                    Err(_) => {
                        // Device disconnected (e.g. sleep/wake) — cleanly reopen
                        input_dev = None;
                        let _ = tx_keys.send(HidCommand::ReInit);
                    }
                }
            }
        });
    }

    hid_tx
}
