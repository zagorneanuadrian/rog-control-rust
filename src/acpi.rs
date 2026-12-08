use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::os::windows::io::AsRawHandle;
use std::sync::Mutex;

#[link(name = "kernel32")]
extern "system" {
    fn DeviceIoControl(
        hDevice: *mut c_void,
        dwIoControlCode: u32,
        lpInBuffer: *const u8,
        nInBufferSize: u32,
        lpOutBuffer: *mut u8,
        nOutBufferSize: u32,
        lpBytesReturned: *mut u32,
        lpOverlapped: *mut c_void,
    ) -> i32;
}

const ATK_IOCTL: u32 = 0x0022240C;
const DSTS_PRESENCE_BIT: u32 = 0x0001_0000;

pub const DEV_PANEL_OVERDRIVE: u32 = 0x00050019; // 0 = Off, 1 = On (3ms)
pub const DEV_GPU_ECO: u32 = 0x00090020;         // 0 = Standard, 1 = Eco
pub const DEV_CPU_FAN_RPM: u32 = 0x00110013;
pub const DEV_GPU_FAN_RPM: u32 = 0x00110014;
pub const DEV_CPU_FAN_CURVE: u32 = 0x00110024;
pub const DEV_GPU_FAN_CURVE: u32 = 0x00110025;
pub const DEV_BATTERY_LIMIT: u32 = 0x00120057;   // 40..100
pub const DEV_PERF_MODE: u32 = 0x00120075;       // 0 = Performance, 1 = Turbo, 2 = Silent
pub const DEV_CPU_TEMP: u32 = 0x00120094;
pub const DEV_GPU_TEMP: u32 = 0x00120097;
pub const DEV_PPT_SPPT: u32 = 0x001200A0;        // Slow Boost / sPPT (Watts)
pub const DEV_PPT_SPL: u32 = 0x001200A3;         // Sustained Power Limit / SPL (Watts)
pub const DEV_BOOT_SOUND: u32 = 0x00130022;      // 0 = Off (Muted), 1 = On (Enabled)

pub const CURVE_TEMPS: [u8; 8] = [30, 40, 50, 60, 70, 80, 90, 100];

static ACPI_HANDLE: Mutex<Option<File>> = Mutex::new(None);

fn open_atk_handle() -> Result<File, String> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(r"\\.\ATKACPI")
        .map_err(|_| "Administrator privileges required for ATKACPI.".to_string())
}

fn with_atk_handle<T>(f: impl Fn(&File) -> Result<T, String>) -> Result<T, String> {
    let mut guard = ACPI_HANDLE
        .lock()
        .map_err(|_| "ACPI handle mutex poisoned.".to_string())?;
    if guard.is_none() {
        *guard = Some(open_atk_handle()?);
    }
    let res = {
        let file = guard.as_ref().unwrap();
        f(file)
    };
    if res.is_err() {
        *guard = open_atk_handle().ok();
        if let Some(file) = guard.as_ref() {
            return f(file);
        }
    }
    res
}

pub fn has_admin_acpi_access() -> bool {
    open_atk_handle().is_ok()
}

pub fn acpi_set(device_id: u32, value: u32) -> Result<u32, String> {
    with_atk_handle(|file| {
        let mut in_buf = [0u8; 16];
        in_buf[0..4].copy_from_slice(b"DEVS");
        in_buf[4..8].copy_from_slice(&8u32.to_le_bytes());
        in_buf[8..12].copy_from_slice(&device_id.to_le_bytes());
        in_buf[12..16].copy_from_slice(&value.to_le_bytes());

        let mut out_buf = [0u8; 16];
        let mut returned = 0u32;

        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                ATK_IOCTL,
                in_buf.as_ptr(),
                16,
                out_buf.as_mut_ptr(),
                16,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(format!("ACPI DEVS (0x{:08X}) command failed.", device_id));
        }
        let ret = u32::from_le_bytes([out_buf[0], out_buf[1], out_buf[2], out_buf[3]]);
        if ret == 0xFFFFFFFE || ret == 0xFFFFFFFF {
            return Err(format!(
                "BIOS rejected or does not support control 0x{:08X}.",
                device_id
            ));
        }
        Ok(ret)
    })
}

pub fn acpi_get_raw_buf(device_id: u32) -> Option<[u8; 16]> {
    with_atk_handle(|file| {
        let mut in_buf = [0u8; 12];
        in_buf[0..4].copy_from_slice(b"DSTS");
        in_buf[4..8].copy_from_slice(&4u32.to_le_bytes());
        in_buf[8..12].copy_from_slice(&device_id.to_le_bytes());

        let mut out_buf = [0u8; 16];
        let mut returned = 0u32;

        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                ATK_IOCTL,
                in_buf.as_ptr(),
                12,
                out_buf.as_mut_ptr(),
                16,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err("DSTS failed".into());
        }
        Ok(out_buf)
    })
    .ok()
}

pub fn acpi_get_raw(device_id: u32) -> Option<u32> {
    let out_buf = acpi_get_raw_buf(device_id)?;
    Some(u32::from_le_bytes([
        out_buf[0], out_buf[1], out_buf[2], out_buf[3],
    ]))
}

/// Strict DSTS read for feature toggles / flags: requires the ASUS presence bit (0x00010000).
pub fn acpi_get_dsts(device_id: u32) -> Option<u32> {
    let raw = acpi_get_raw(device_id)?;
    if raw == 0xFFFFFFFF || raw == 0xFFFFFFFE || (raw & DSTS_PRESENCE_BIT) == 0 {
        return None;
    }
    Some(raw & 0xFFFF)
}

/// Sensor DSTS read (temps & fan RPM): rejects error sentinels (0xFFFFFFFE / 0xFFFFFFFF).
pub fn acpi_get_sensor(device_id: u32) -> Option<u32> {
    let raw = acpi_get_raw(device_id)?;
    if raw == 0xFFFFFFFF || raw == 0xFFFFFFFE {
        return None;
    }
    Some(raw & 0xFFFF)
}

/// Read BIOS Performance Mode, validated strictly to {0=Performance, 1=Turbo, 2=Silent}.
/// Note: On ROG Strix G513IM, DSTS(0x00120075) returns 3 (status bitmask), so None triggers saved fallback.
pub fn get_perf_mode() -> Option<u32> {
    let v = acpi_get_dsts(DEV_PERF_MODE)?;
    if v <= 2 {
        Some(v)
    } else {
        None
    }
}

/// Read GPU Eco state (0 = Standard, 1 = Eco).
pub fn get_gpu_eco() -> Option<u32> {
    let v = acpi_get_dsts(DEV_GPU_ECO)?;
    Some(if v != 0 { 1 } else { 0 })
}

/// Query BIOS POST Boot Sound state via ASUS ACPI 0x00130022.
pub fn get_boot_sound() -> Option<bool> {
    let v = acpi_get_dsts(DEV_BOOT_SOUND)?;
    Some((v & 1) != 0)
}

/// Set BIOS POST Boot Sound directly without entering BIOS menu (0 = Off, 1 = On).
pub fn set_boot_sound(enabled: bool) -> Result<bool, String> {
    let val = if enabled { 1u32 } else { 0u32 };
    acpi_set(DEV_BOOT_SOUND, val)?;
    if let Some(actual) = get_boot_sound() {
        Ok(actual)
    } else {
        Ok(enabled)
    }
}

/// Query LCD Panel Overdrive (3ms) state via ASUS ACPI 0x00050019.
pub fn get_panel_overdrive() -> Option<bool> {
    let v = acpi_get_dsts(DEV_PANEL_OVERDRIVE)?;
    Some((v & 1) != 0)
}

/// Set LCD Panel Overdrive (0 = Off, 1 = On).
pub fn set_panel_overdrive(enabled: bool) -> Result<bool, String> {
    acpi_set(DEV_PANEL_OVERDRIVE, if enabled { 1 } else { 0 })?;
    Ok(get_panel_overdrive().unwrap_or(enabled))
}

/// Check whether Ryzen CPU Power Limits (SPL 0x001200A3 & sPPT 0x001200A0) are supported by BIOS.
pub fn supports_cpu_ppt() -> bool {
    acpi_get_dsts(DEV_PPT_SPL).is_some() && acpi_get_dsts(DEV_PPT_SPPT).is_some()
}

/// Apply Ryzen CPU Sustained (SPL) and Short Boost (sPPT) power limits in Watts (15..80W).
pub fn set_cpu_ppt(spl_watts: u32, sppt_watts: u32) -> Result<(), String> {
    let spl = spl_watts.clamp(15, 80);
    let sppt = sppt_watts.clamp(spl, 80);
    acpi_set(DEV_PPT_SPL, spl)?;
    acpi_set(DEV_PPT_SPPT, sppt)?;
    Ok(())
}

/// Read the factory BIOS 8-point fan curve mapped onto CURVE_TEMPS [30..100°C].
pub fn read_factory_fan_curve(device_id: u32) -> Option<[u8; 8]> {
    let buf = acpi_get_raw_buf(device_id)?;
    let bios_temps = &buf[0..8];
    let bios_speeds = &buf[8..16];
    // Validate monotonic temperatures in a plausible range
    if bios_temps[0] < 20 || bios_temps[7] > 110 || bios_temps[0] >= bios_temps[7] {
        return None;
    }
    let mut mapped = [0u8; 8];
    for (i, &t) in CURVE_TEMPS.iter().enumerate() {
        let pct = if t <= bios_temps[0] {
            bios_speeds[0]
        } else if t >= bios_temps[7] {
            bios_speeds[7]
        } else {
            let mut val = bios_speeds[7];
            for k in 0..7 {
                if t >= bios_temps[k] && t <= bios_temps[k + 1] {
                    let span = (bios_temps[k + 1] - bios_temps[k]).max(1) as f32;
                    let frac = (t - bios_temps[k]) as f32 / span;
                    let s0 = bios_speeds[k] as f32;
                    let s1 = bios_speeds[k + 1] as f32;
                    val = (s0 + frac * (s1 - s0)).round() as u8;
                    break;
                }
            }
            val
        };
        mapped[i] = pct.min(100);
    }
    Some(sanitize_fan_curve(&CURVE_TEMPS, &mapped))
}

/// Enforce thermal safety floor on fan curves before sending to EC.
pub fn sanitize_fan_curve(temps: &[u8; 8], speeds: &[u8; 8]) -> [u8; 8] {
    let mut safe_speeds = *speeds;
    for i in 0..8 {
        if temps[i] >= 85 && safe_speeds[i] < 90 {
            safe_speeds[i] = 90;
        } else if temps[i] >= 75 && safe_speeds[i] < 70 {
            safe_speeds[i] = 70;
        }
        if safe_speeds[i] > 100 {
            safe_speeds[i] = 100;
        }
    }
    safe_speeds
}

pub fn acpi_set_fan_curve(device_id: u32, temps: &[u8; 8], speeds: &[u8; 8]) -> Result<(), String> {
    let safe_speeds = sanitize_fan_curve(temps, speeds);
    with_atk_handle(|file| {
        let mut in_buf = [0u8; 28];
        in_buf[0..4].copy_from_slice(b"DEVS");
        in_buf[4..8].copy_from_slice(&20u32.to_le_bytes());
        in_buf[8..12].copy_from_slice(&device_id.to_le_bytes());
        in_buf[12..20].copy_from_slice(temps);
        in_buf[20..28].copy_from_slice(&safe_speeds);

        let mut out_buf = [0u8; 16];
        let mut returned = 0u32;

        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                ATK_IOCTL,
                in_buf.as_ptr(),
                28,
                out_buf.as_mut_ptr(),
                16,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err("Failed to apply custom fan curve.".into());
        }
        Ok(())
    })
}
