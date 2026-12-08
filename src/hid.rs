use crate::acpi::{self, DEV_PERF_MODE};
use crate::win32::{
    bring_window_to_front_respecting_pin, hide_main_window_to_tray, request_ui_paint,
    show_screen_osd_popup,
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
        brightness: u8,
    },
    SetAuraPower {
        kbd_awake: bool,
        lightbar_awake: bool,
        boot_sleep: bool,
    },
    ReInit,
}

pub struct HidSharedView {
    pub kbd_level: u8,
    pub aura_mode: u8,
    pub aura_speed: u8,
    pub rgb_color: [u8; 3],
    pub rgb_color2: [u8; 3],
    pub lightbar_enabled: bool,
    pub aura_boot_sleep: bool,
    pub perf_mode: u32,
    pub fan_mode: u8,
    pub last_hid_code: u8,
    pub connected_ifaces: usize,
    pub detected_pid: u16,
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

/// Convert logical mode index (0..4) to exact ASUS N-KEY PID_1866 hardware Aura mode byte.
fn aura_mode_hw_byte(mode: u8) -> u8 {
    match mode {
        0 => 0x00, // Static
        1 => 0x01, // Breathing (uses Color 1 + Color 2)
        2 => 0x02, // Color Cycle
        3 => 0x03, // Rainbow Wave across zones + lightbar
        _ => 0x0A, // Real hardware Strobe (0x0A, NOT 0x03!)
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

fn send_report(ep: &AsusHidEndpoint, pkt: &[u8; 64]) -> bool {
    if ep.dev.send_feature_report(pkt).is_ok() {
        return true;
    }
    // Fallback to Output Report (PID_1866 col05 Usage 0x79 supports both Feat=64 and Out=64)
    ep.dev.write(pkt).is_ok()
}

fn send_to_channel(devices: &[AsusHidEndpoint], preferred_usage: u16, pkt: &[u8; 64]) -> bool {
    let mut any_ok = false;
    let has_preferred = devices.iter().any(|d| d.usage == preferred_usage);
    for ep in devices {
        if !has_preferred || ep.usage == preferred_usage {
            if send_report(ep, pkt) {
                any_ok = true;
            }
        }
    }
    // Fallback across all 0xFF31 interfaces if preferred interface rejected the report
    if !any_ok {
        for ep in devices {
            if send_report(ep, pkt) {
                any_ok = true;
            }
        }
    }
    any_ok
}

fn open_asus_devices() -> Vec<AsusHidEndpoint> {
    let mut devs = Vec::new();
    if let Ok(api) = HidApi::new() {
        for info in api.device_list() {
            if info.vendor_id() == 0x0B05 && info.usage_page() == 0xFF31 {
                if let Ok(d) = info.open_device(&api) {
                    let _ = d.set_blocking_mode(false);
                    let usage = info.usage();
                    let pid = info.product_id();
                    let ep = AsusHidEndpoint { dev: d, usage, pid };

                    // 0x5A channel handshake (Usage 0x76 on ROG Strix G513IM PID_1866)
                    if usage == 0x0076 || usage != 0x0079 {
                        let mut init_5a = [0u8; 64];
                        init_5a[0] = 0x5A;
                        init_5a[1..15].copy_from_slice(b"ASUS Tech.Inc.");
                        let _ = send_report(&ep, &init_5a);
                    }

                    // 0x5D Aura channel handshake (Usage 0x79 on ROG Strix G513IM PID_1866)
                    if usage == 0x0079 || usage != 0x0076 {
                        let mut init_5d = [0u8; 64];
                        init_5d[0] = 0x5D;
                        init_5d[1..15].copy_from_slice(b"ASUS Tech.Inc.");
                        let _ = send_report(&ep, &init_5d);

                        // ASUS N-KEY PID_1866 Aura unlock handshake
                        let mut unlock = [0u8; 64];
                        unlock[0] = 0x5D;
                        unlock[1] = 0x05;
                        unlock[2] = 0x20;
                        unlock[3] = 0x31;
                        unlock[4] = 0x00;
                        unlock[5] = 0x1A;
                        let _ = send_report(&ep, &unlock);
                    }

                    devs.push(ep);
                }
            }
        }
    }
    devs
}

fn hw_apply_brightness(devices: &[AsusHidEndpoint], level: u8) -> bool {
    let clean = level.min(3);
    let mut msg = [0u8; 64];
    msg[0] = 0x5A;
    msg[1] = 0xBA;
    msg[2] = 0xC5;
    msg[3] = 0xC4;
    msg[4] = clean;
    send_to_channel(devices, 0x0076, &msg)
}

/// Enable/disable Keyboard & ROG Strix G513IM Lightbar power states via 0x5D 0xBD 0x01.
fn hw_apply_aura_power(
    devices: &[AsusHidEndpoint],
    kbd_awake: bool,
    lightbar_awake: bool,
    boot_sleep: bool,
) -> bool {
    let mut flags: u8 = 0;
    if kbd_awake {
        flags |= 0x02; // Keyboard Awake
    }
    if lightbar_awake {
        flags |= 0x20; // Lightbar Awake (ROG Strix underglow)
    }
    if boot_sleep {
        if kbd_awake {
            flags |= 0x01 | 0x04; // Keyboard Boot + Sleep
        }
        if lightbar_awake {
            flags |= 0x10 | 0x40; // Lightbar Boot + Sleep
        }
    }

    let mut pwr = [0u8; 64];
    pwr[0] = 0x5D;
    pwr[1] = 0xBD;
    pwr[2] = 0x01;
    pwr[3] = flags;
    pwr[4] = if lightbar_awake { 0xFF } else { 0x00 };
    pwr[5] = 0xFF;
    pwr[6] = 0xFF;

    let mut set_m = [0u8; 64];
    set_m[0] = 0x5D;
    set_m[1] = 0xB5;

    let mut apply_m = [0u8; 64];
    apply_m[0] = 0x5D;
    apply_m[1] = 0xB4;

    let ok = send_to_channel(devices, 0x0079, &pwr);
    let _ = send_to_channel(devices, 0x0079, &set_m);
    let _ = send_to_channel(devices, 0x0079, &apply_m);
    ok
}

fn hw_apply_aura(
    devices: &[AsusHidEndpoint],
    mode: u8,
    r: u8,
    g: u8,
    b: u8,
    r2: u8,
    g2: u8,
    b2: u8,
    speed: u8,
    brightness: u8,
) -> bool {
    let active_lvl = if brightness == 0 { 2 } else { brightness.min(3) };
    let speed_byte = match speed {
        0 => 0xE1, // Slow
        2 => 0xF5, // Fast
        _ => 0xEB, // Medium
    };
    let hw_mode = aura_mode_hw_byte(mode);

    let mut msg = [0u8; 64];
    msg[0] = 0x5D;
    msg[1] = 0xB3;
    msg[2] = 0x00; // All zones (Keyboard + Lightbar)
    msg[3] = hw_mode;
    msg[4] = r;
    msg[5] = g;
    msg[6] = b;
    msg[7] = speed_byte;
    msg[8] = 0x00; // Direction: Right
    msg[9] = 0x00;
    // Second color (critical for Breathing mode — if equal to Color 1, breathing doesn't pulse!)
    msg[10] = r2;
    msg[11] = g2;
    msg[12] = b2;

    let mut set_m = [0u8; 64];
    set_m[0] = 0x5D;
    set_m[1] = 0xB5;

    let mut apply_m = [0u8; 64];
    apply_m[0] = 0x5D;
    apply_m[1] = 0xB4;

    let ok_aura = send_to_channel(devices, 0x0079, &msg);
    let _ = send_to_channel(devices, 0x0079, &set_m);
    let _ = send_to_channel(devices, 0x0079, &apply_m);
    let ok_br = hw_apply_brightness(devices, active_lvl);
    ok_aura || ok_br
}

fn update_hid_diagnostics(shared_hid: &Arc<Mutex<HidSharedView>>, devices: &[AsusHidEndpoint], last_ok: bool) {
    if let Ok(mut s) = shared_hid.lock() {
        s.connected_ifaces = devices.len();
        s.detected_pid = devices.first().map(|d| d.pid).unwrap_or(0);
        s.hid_status = if devices.is_empty() {
            "Disconnected (retrying...)".into()
        } else if last_ok {
            format!("Connected (PID 0x{:04X} • {} ifaces)", s.detected_pid, devices.len())
        } else {
            format!("HID Write Warning (PID 0x{:04X})", s.detected_pid)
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

        let mut devices = open_asus_devices();
        let ok_pwr = hw_apply_aura_power(&devices, true, init_lightbar, init_boot_sleep);
        let ok_aura = hw_apply_aura(
            &devices,
            init_mode,
            init_rgb[0],
            init_rgb[1],
            init_rgb[2],
            init_rgb2[0],
            init_rgb2[1],
            init_rgb2[2],
            init_speed,
            init_lvl,
        );
        let _ = hw_apply_brightness(&devices, init_lvl);
        update_hid_diagnostics(&shared_hid, &devices, ok_pwr || ok_aura);

        let mut last_key_instant = Instant::now();
        let mut last_reinit_check = Instant::now();

        loop {
            if fs::metadata(wakeup_path).is_ok() {
                let _ = fs::remove_file(wakeup_path);
                bring_window_to_front_respecting_pin();
            }

            if devices.is_empty() && last_reinit_check.elapsed() >= Duration::from_secs(4) {
                last_reinit_check = Instant::now();
                devices = open_asus_devices();
                update_hid_diagnostics(&shared_hid, &devices, !devices.is_empty());
            }

            while let Ok(cmd) = hid_rx.try_recv() {
                match cmd {
                    HidCommand::ReInit => {
                        devices = open_asus_devices();
                        let (m, spd, c1, c2, lvl, lb, bs) = {
                            let s = shared_hid.lock().unwrap();
                            (
                                s.aura_mode,
                                s.aura_speed,
                                s.rgb_color,
                                s.rgb_color2,
                                s.kbd_level,
                                s.lightbar_enabled,
                                s.aura_boot_sleep,
                            )
                        };
                        let _ = hw_apply_aura_power(&devices, true, lb, bs);
                        let ok = hw_apply_aura(
                            &devices, m, c1[0], c1[1], c1[2], c2[0], c2[1], c2[2], spd, lvl,
                        );
                        if lvl == 0 {
                            let _ = hw_apply_brightness(&devices, 0);
                        }
                        update_hid_diagnostics(&shared_hid, &devices, ok);
                    }
                    HidCommand::SetBrightness(lvl) => {
                        if devices.is_empty() {
                            devices = open_asus_devices();
                        }
                        let ok = hw_apply_brightness(&devices, lvl);
                        update_hid_diagnostics(&shared_hid, &devices, ok);
                    }
                    HidCommand::SetAura {
                        mode,
                        r,
                        g,
                        b,
                        r2,
                        g2,
                        b2,
                        speed,
                        brightness,
                    } => {
                        if devices.is_empty() {
                            devices = open_asus_devices();
                        }
                        let ok = hw_apply_aura(
                            &devices, mode, r, g, b, r2, g2, b2, speed, brightness,
                        );
                        update_hid_diagnostics(&shared_hid, &devices, ok);
                    }
                    HidCommand::SetAuraPower {
                        kbd_awake,
                        lightbar_awake,
                        boot_sleep,
                    } => {
                        if devices.is_empty() {
                            devices = open_asus_devices();
                        }
                        let ok =
                            hw_apply_aura_power(&devices, kbd_awake, lightbar_awake, boot_sleep);
                        update_hid_diagnostics(&shared_hid, &devices, ok);
                    }
                }
            }

            let mut caught_code: Option<u8> = None;
            let mut had_read_error = false;
            for ep in &devices {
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
                devices = open_asus_devices();
                update_hid_diagnostics(&shared_hid, &devices, !devices.is_empty());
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
                        // Fn + F4 (Aura Mode cycle across all 5 real hardware modes)
                        0xB3 | 0xB2 => {
                            last_key_instant = Instant::now();
                            let (new_mode, rgb, rgb2, spd, kbd_lvl) = {
                                let mut s = shared_hid.lock().unwrap();
                                s.aura_mode = (s.aura_mode + 1) % AURA_MODE_COUNT;
                                if s.kbd_level == 0 {
                                    s.kbd_level = 2;
                                }
                                s.dirty_settings = true;
                                (s.aura_mode, s.rgb_color, s.rgb_color2, s.aura_speed, s.kbd_level)
                            };
                            let _ = hw_apply_aura(
                                &devices,
                                new_mode,
                                rgb[0],
                                rgb[1],
                                rgb[2],
                                rgb2[0],
                                rgb2[1],
                                rgb2[2],
                                spd,
                                kbd_lvl,
                            );
                            show_screen_osd_popup(&format!(
                                "Aura Mode: {}",
                                aura_mode_name(new_mode)
                            ));
                            request_ui_paint();
                        }
                        // Fn + F5 (Operating Mode cycle: Silent -> Performance -> Turbo)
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
                        // Fn + F2 (Keyboard Brightness -)
                        0xC5 => {
                            last_key_instant = Instant::now();
                            let lvl = {
                                let mut s = shared_hid.lock().unwrap();
                                if s.kbd_level > 0 {
                                    s.kbd_level -= 1;
                                }
                                s.dirty_settings = true;
                                s.kbd_level
                            };
                            let _ = hw_apply_brightness(&devices, lvl);
                            show_screen_osd_popup(&format!(
                                "Keyboard Brightness: {}",
                                kbd_level_name(lvl)
                            ));
                            request_ui_paint();
                        }
                        // Fn + F3 (Keyboard Brightness +)
                        0xC4 => {
                            last_key_instant = Instant::now();
                            let lvl = {
                                let mut s = shared_hid.lock().unwrap();
                                if s.kbd_level < 3 {
                                    s.kbd_level += 1;
                                }
                                s.dirty_settings = true;
                                s.kbd_level
                            };
                            let _ = hw_apply_brightness(&devices, lvl);
                            show_screen_osd_popup(&format!(
                                "Keyboard Brightness: {}",
                                kbd_level_name(lvl)
                            ));
                            request_ui_paint();
                        }
                        _ => {}
                    }
                }
            }

            std::thread::sleep(Duration::from_millis(35));
        }
    });

    hid_tx
}
