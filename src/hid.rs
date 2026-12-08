use crate::acpi::{self, DEV_PERF_MODE};
use crate::win32::{
    bring_window_to_front_respecting_pin, hide_main_window_to_tray, request_ui_paint,
    show_screen_osd_popup,
};
use hidapi::HidApi;
use std::fs;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub enum HidCommand {
    SetBrightness(u8),
    SetAura {
        mode: u8,
        r: u8,
        g: u8,
        b: u8,
        speed: u8,
        brightness: u8,
    },
    ReInit,
}

pub struct HidSharedView {
    pub kbd_level: u8,
    pub aura_mode: u8,
    pub aura_speed: u8,
    pub rgb_color: [u8; 3],
    pub perf_mode: u32,
    pub fan_mode: u8,
    pub last_hid_code: u8,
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
        _ => "Strobe",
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

fn open_asus_devices() -> Vec<hidapi::HidDevice> {
    let mut devs = Vec::new();
    if let Ok(api) = HidApi::new() {
        for info in api.device_list() {
            if info.vendor_id() == 0x0B05 && info.usage_page() == 0xFF31 {
                if let Ok(d) = info.open_device(&api) {
                    let _ = d.set_blocking_mode(false);
                    let mut init1 = [0u8; 64];
                    init1[0] = 0x5A;
                    init1[1..15].copy_from_slice(b"ASUS Tech.Inc.");
                    let _ = d.send_feature_report(&init1);

                    let mut init2 = [0u8; 64];
                    init2[0] = 0x5D;
                    init2[1..15].copy_from_slice(b"ASUS Tech.Inc.");
                    let _ = d.send_feature_report(&init2);
                    devs.push(d);
                }
            }
        }
    }
    devs
}

fn hw_apply_brightness(devices: &[hidapi::HidDevice], level: u8) {
    let clean = level.min(3);
    let mut msg = [0u8; 64];
    msg[0] = 0x5A;
    msg[1] = 0xBA;
    msg[2] = 0xC5;
    msg[3] = 0xC4;
    msg[4] = clean;
    for dev in devices {
        let _ = dev.send_feature_report(&msg);
    }
}

fn hw_apply_aura(
    devices: &[hidapi::HidDevice],
    mode: u8,
    r: u8,
    g: u8,
    b: u8,
    speed: u8,
    brightness: u8,
) {
    let active_lvl = if brightness == 0 { 2 } else { brightness.min(3) };
    let speed_byte = match speed {
        0 => 0xE1, // Slow
        2 => 0xF5, // Fast
        _ => 0xEB, // Medium
    };

    let mut msg = [0u8; 64];
    msg[0] = 0x5D;
    msg[1] = 0xB3;
    msg[2] = 0x00;
    msg[3] = mode.min(3);
    msg[4] = r;
    msg[5] = g;
    msg[6] = b;
    msg[7] = speed_byte;
    msg[8] = 0x00;
    msg[9] = 0x00;
    msg[10] = r;
    msg[11] = g;
    msg[12] = b;

    let mut set_m = [0u8; 64];
    set_m[0] = 0x5D;
    set_m[1] = 0xB5;

    let mut apply_m = [0u8; 64];
    apply_m[0] = 0x5D;
    apply_m[1] = 0xB4;

    let mut br_msg = [0u8; 64];
    br_msg[0] = 0x5A;
    br_msg[1] = 0xBA;
    br_msg[2] = 0xC5;
    br_msg[3] = 0xC4;
    br_msg[4] = active_lvl;

    for dev in devices {
        let _ = dev.send_feature_report(&msg);
        let _ = dev.send_feature_report(&set_m);
        let _ = dev.send_feature_report(&apply_m);
        let _ = dev.send_feature_report(&br_msg);
    }
}

pub fn spawn_hid_listener(
    start_hidden: bool,
    wakeup_path: &'static str,
    init_mode: u8,
    init_speed: u8,
    init_rgb: [u8; 3],
    init_lvl: u8,
    shared_hid: Arc<Mutex<HidSharedView>>,
) -> Sender<HidCommand> {
    let (hid_tx, hid_rx) = mpsc::channel::<HidCommand>();

    std::thread::spawn(move || {
        if start_hidden {
            std::thread::sleep(Duration::from_millis(600));
            hide_main_window_to_tray();
        }

        let mut devices = open_asus_devices();
        hw_apply_aura(
            &devices,
            init_mode,
            init_rgb[0],
            init_rgb[1],
            init_rgb[2],
            init_speed,
            init_lvl,
        );
        hw_apply_brightness(&devices, init_lvl);

        let mut last_key_instant = Instant::now();
        let mut last_reinit_check = Instant::now();

        loop {
            if fs::metadata(wakeup_path).is_ok() {
                let _ = fs::remove_file(wakeup_path);
                bring_window_to_front_respecting_pin();
            }

            // Auto-reconnect HID devices if none were found initially (e.g. after sleep/wake)
            if devices.is_empty() && last_reinit_check.elapsed() >= Duration::from_secs(5) {
                last_reinit_check = Instant::now();
                devices = open_asus_devices();
            }

            while let Ok(cmd) = hid_rx.try_recv() {
                match cmd {
                    HidCommand::ReInit => {
                        devices = open_asus_devices();
                    }
                    HidCommand::SetBrightness(lvl) => {
                        if devices.is_empty() {
                            devices = open_asus_devices();
                        }
                        hw_apply_brightness(&devices, lvl);
                    }
                    HidCommand::SetAura {
                        mode,
                        r,
                        g,
                        b,
                        speed,
                        brightness,
                    } => {
                        if devices.is_empty() {
                            devices = open_asus_devices();
                        }
                        hw_apply_aura(&devices, mode, r, g, b, speed, brightness);
                    }
                }
            }

            let mut caught_code: Option<u8> = None;
            for dev in &devices {
                let mut buf = [0u8; 64];
                while let Ok(len) = dev.read(&mut buf) {
                    if len == 0 {
                        break;
                    }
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
                        // Fn + F4 (Aura Mode)
                        0xB3 | 0xB2 => {
                            last_key_instant = Instant::now();
                            let (new_mode, rgb, spd, kbd_lvl) = {
                                let mut s = shared_hid.lock().unwrap();
                                s.aura_mode = (s.aura_mode + 1) % 4;
                                if s.kbd_level == 0 {
                                    s.kbd_level = 2;
                                }
                                s.dirty_settings = true;
                                (s.aura_mode, s.rgb_color, s.aura_speed, s.kbd_level)
                            };
                            hw_apply_aura(&devices, new_mode, rgb[0], rgb[1], rgb[2], spd, kbd_lvl);
                            show_screen_osd_popup(&format!("Aura Mode: {}", aura_mode_name(new_mode)));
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
                                s.status_msg = format!("Profile switched to {} (BIOS Auto).", name);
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
                            hw_apply_brightness(&devices, lvl);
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
                            hw_apply_brightness(&devices, lvl);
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
