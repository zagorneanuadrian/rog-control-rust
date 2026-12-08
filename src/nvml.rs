use std::ffi::c_void;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryA(lpLibFileName: *const u8) -> *mut c_void;
    fn GetProcAddress(hModule: *mut c_void, lpProcName: *const u8) -> *mut c_void;
    fn FreeLibrary(hLibModule: *mut c_void) -> i32;
}

#[repr(C)]
struct NvmlUtilization {
    gpu: u32,
    memory: u32,
}

pub struct NvmlSample {
    pub temp: Option<u32>,
    pub power_w: f32,
    pub util_pct: u32,
    pub ok: bool,
}

pub struct NvmlReader {
    lib: *mut c_void,
    dev: *mut c_void,
    fn_shutdown: Option<unsafe extern "C" fn() -> i32>,
    fn_temp: Option<unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32>,
    fn_power: Option<unsafe extern "C" fn(*mut c_void, *mut u32) -> i32>,
    fn_util: Option<unsafe extern "C" fn(*mut c_void, *mut NvmlUtilization) -> i32>,
}

// Safety: NvmlReader is owned exclusively by the telemetry thread.
unsafe impl Send for NvmlReader {}

impl NvmlReader {
    pub fn new() -> Option<Self> {
        unsafe {
            let mut lib = LoadLibraryA(b"nvml.dll\0".as_ptr());
            if lib.is_null() {
                lib = LoadLibraryA(b"C:\\Windows\\System32\\nvml.dll\0".as_ptr());
            }
            if lib.is_null() {
                return None;
            }
            let init_ptr = GetProcAddress(lib, b"nvmlInit_v2\0".as_ptr());
            let get_dev_ptr = GetProcAddress(lib, b"nvmlDeviceGetHandleByIndex_v2\0".as_ptr());
            let shutdown_ptr = GetProcAddress(lib, b"nvmlShutdown\0".as_ptr());
            if init_ptr.is_null() || get_dev_ptr.is_null() {
                FreeLibrary(lib);
                return None;
            }
            let nvml_init: unsafe extern "C" fn() -> i32 = std::mem::transmute(init_ptr);
            let nvml_get_dev: unsafe extern "C" fn(u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(get_dev_ptr);
            let fn_shutdown: Option<unsafe extern "C" fn() -> i32> = if !shutdown_ptr.is_null() {
                Some(std::mem::transmute(shutdown_ptr))
            } else {
                None
            };

            if nvml_init() != 0 {
                FreeLibrary(lib);
                return None;
            }
            let mut dev: *mut c_void = std::ptr::null_mut();
            if nvml_get_dev(0, &mut dev) != 0 || dev.is_null() {
                if let Some(sd) = fn_shutdown {
                    let _ = sd();
                }
                FreeLibrary(lib);
                return None;
            }
            let p_temp = GetProcAddress(lib, b"nvmlDeviceGetTemperature\0".as_ptr());
            let p_power = GetProcAddress(lib, b"nvmlDeviceGetPowerUsage\0".as_ptr());
            let p_util = GetProcAddress(lib, b"nvmlDeviceGetUtilizationRates\0".as_ptr());

            Some(Self {
                lib,
                dev,
                fn_shutdown,
                fn_temp: if !p_temp.is_null() {
                    Some(std::mem::transmute(p_temp))
                } else {
                    None
                },
                fn_power: if !p_power.is_null() {
                    Some(std::mem::transmute(p_power))
                } else {
                    None
                },
                fn_util: if !p_util.is_null() {
                    Some(std::mem::transmute(p_util))
                } else {
                    None
                },
            })
        }
    }

    pub fn query(&self) -> NvmlSample {
        unsafe {
            let mut any_ok = false;
            let mut temp = None;
            if let Some(f) = self.fn_temp {
                let mut t = 0u32;
                if f(self.dev, 0, &mut t) == 0 && t > 0 && t < 120 {
                    temp = Some(t);
                    any_ok = true;
                }
            }
            let mut power_w = 0.0f32;
            if let Some(f) = self.fn_power {
                let mut mw = 0u32;
                if f(self.dev, &mut mw) == 0 {
                    power_w = (mw as f32) / 1000.0;
                    any_ok = true;
                }
            }
            let mut util_pct = 0u32;
            if let Some(f) = self.fn_util {
                let mut u = NvmlUtilization { gpu: 0, memory: 0 };
                if f(self.dev, &mut u) == 0 {
                    util_pct = u.gpu;
                    any_ok = true;
                }
            }
            NvmlSample {
                temp,
                power_w,
                util_pct,
                ok: any_ok,
            }
        }
    }
}

impl Drop for NvmlReader {
    fn drop(&mut self) {
        unsafe {
            if let Some(sd) = self.fn_shutdown {
                let _ = sd();
            }
            if !self.lib.is_null() {
                FreeLibrary(self.lib);
            }
        }
    }
}
