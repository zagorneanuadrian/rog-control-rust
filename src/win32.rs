use eframe::egui;
use std::ffi::c_void;
use std::fs;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

pub const WINDOW_TITLE: &str = "ROG Control Center";
pub const DAEMON_MUTEX_NAME: &str = "Local\\ROGControlDaemonMutexV75";
pub const UI_MUTEX_NAME: &str = "Local\\ROGControlUiMutexV75";
pub const EV_DAEMON_CMD: &str = "Local\\ROGControlDaemonCmdV75";
pub const EV_UI_CLOSE: &str = "Local\\ROGControlUiCloseV75";
pub const EV_UI_SYNC: &str = "Local\\ROGControlUiSyncV75";
pub const EV_UI_HUD_TOGGLE: &str = "Local\\ROGControlUiHudToggleV75";
pub const GITHUB_REPO: &str = "zagorneanuadrian/rog-control-rust";

pub static MAIN_HWND: AtomicUsize = AtomicUsize::new(0);
pub static OSD_HWND: AtomicUsize = AtomicUsize::new(0);
pub static PIN_ALWAYS_ON_TOP: AtomicBool = AtomicBool::new(false);
pub static SHOW_OSD_ENABLED: AtomicBool = AtomicBool::new(true);
static OSD_TEXT: Mutex<String> = Mutex::new(String::new());
static EGUI_CTX: Mutex<Option<egui::Context>> = Mutex::new(None);

#[repr(C)]
struct MemoryStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FileTime {
    dw_low_date_time: u32,
    dw_high_date_time: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SystemPowerStatus {
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    system_status_flag: u8,
    battery_life_time: u32,
    battery_full_life_time: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SystemBatteryState {
    ac_on_line: u8,
    battery_present: u8,
    charging: u8,
    discharging: u8,
    spare1: [u8; 3],
    tag: u8,
    max_capacity: u32,
    remaining_capacity: u32,
    rate: i32,
    estimated_time: u32,
    default_alert1: u32,
    default_alert2: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct LastInputInfo {
    cb_size: u32,
    dw_time: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DevModeW {
    dm_device_name: [u16; 32],
    dm_spec_version: u16,
    dm_driver_version: u16,
    dm_size: u16,
    dm_driver_extra: u16,
    dm_fields: u32,
    dm_union1: [u8; 16],
    dm_color: i16,
    dm_duplex: i16,
    dm_y_resolution: i16,
    dm_tt_option: i16,
    dm_collate: i16,
    dm_form_name: [u16; 32],
    dm_log_pixels: u16,
    dm_bits_per_pel: u32,
    dm_pels_width: u32,
    dm_pels_height: u32,
    dm_display_flags: u32,
    dm_display_frequency: u32,
    dm_padding: [u32; 8],
}

impl Default for DevModeW {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Size {
    cx: i32,
    cy: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct PaintStruct {
    hdc: *mut c_void,
    f_erase: i32,
    rc_paint: Rect,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct NotifyIconDataW {
    cb_size: u32,
    h_wnd: *mut c_void,
    u_id: u32,
    u_flags: u32,
    u_callback_message: u32,
    h_icon: *mut c_void,
    sz_tip: [u16; 128],
    dw_state: u32,
    dw_state_mask: u32,
    sz_info: [u16; 256],
    u_timeout_or_version: u32,
    sz_info_title: [u16; 64],
    dw_info_flags: u32,
    guid_item: Guid,
    h_balloon_icon: *mut c_void,
}

#[repr(C)]
struct WndClassW {
    style: u32,
    lpfn_wnd_proc: unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: *mut c_void,
    h_icon: *mut c_void,
    h_cursor: *mut c_void,
    hbr_background: *mut c_void,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

#[repr(C)]
struct Msg {
    hwnd: *mut c_void,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt: Point,
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalMemoryStatusEx(lpBuffer: *mut MemoryStatusEx) -> i32;
    fn GetSystemTimes(
        lpIdleTime: *mut FileTime,
        lpKernelTime: *mut FileTime,
        lpUserTime: *mut FileTime,
    ) -> i32;
    fn GetSystemPowerStatus(lpSystemPowerStatus: *mut SystemPowerStatus) -> i32;
    fn GetTickCount() -> u32;
    fn GetCurrentThreadId() -> u32;
    fn GetCurrentProcess() -> *mut c_void;
    fn GetLastError() -> u32;
    fn SetProcessWorkingSetSize(
        hProcess: *mut c_void,
        dwMinimumWorkingSetSize: usize,
        dwMaximumWorkingSetSize: usize,
    ) -> i32;
    fn CreateMutexW(
        lpMutexAttributes: *mut c_void,
        bInitialOwner: i32,
        lpName: *const u16,
    ) -> *mut c_void;
    fn CreateEventW(
        lpEventAttributes: *mut c_void,
        bManualReset: i32,
        bInitialState: i32,
        lpName: *const u16,
    ) -> *mut c_void;
    fn OpenEventW(dwDesiredAccess: u32, bInheritHandle: i32, lpName: *const u16) -> *mut c_void;
    fn SetEvent(hEvent: *mut c_void) -> i32;
    fn WaitForSingleObject(hHandle: *mut c_void, dwMilliseconds: u32) -> u32;
    fn CloseHandle(hObject: *mut c_void) -> i32;
}

#[link(name = "powrprof")]
extern "system" {
    fn CallNtPowerInformation(
        information_level: i32,
        input_buffer: *const c_void,
        input_buffer_length: u32,
        output_buffer: *mut c_void,
        output_buffer_length: u32,
    ) -> i32;
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: *mut c_void,
        dwAttribute: u32,
        pvAttribute: *const c_void,
        cbAttribute: u32,
    ) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowW(lpClassName: *const u16, lpWindowName: *const u16) -> *mut c_void;
    fn IsWindow(hWnd: *mut c_void) -> i32;
    fn ShowWindow(hWnd: *mut c_void, nCmdShow: i32) -> i32;
    fn IsIconic(hWnd: *mut c_void) -> i32;
    fn IsWindowVisible(hWnd: *mut c_void) -> i32;
    fn SetForegroundWindow(hWnd: *mut c_void) -> i32;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(hWnd: *mut c_void, lpdwProcessId: *mut u32) -> u32;
    fn AttachThreadInput(idAttach: u32, idAttachTo: u32, fAttach: i32) -> i32;
    fn BringWindowToTop(hWnd: *mut c_void) -> i32;
    fn SetWindowPos(
        hWnd: *mut c_void,
        hWndInsertAfter: *mut c_void,
        X: i32,
        Y: i32,
        cx: i32,
        cy: i32,
        uFlags: u32,
    ) -> i32;
    fn GetLastInputInfo(plii: *mut LastInputInfo) -> i32;
    fn EnumDisplaySettingsW(
        lpszDeviceName: *const u16,
        iModeNum: u32,
        lpDevMode: *mut DevModeW,
    ) -> i32;
    fn ChangeDisplaySettingsW(lpDevMode: *mut DevModeW, dwFlags: u32) -> i32;
    fn RegisterClassW(lpWndClass: *const WndClassW) -> u16;
    fn CreateWindowExW(
        dwExStyle: u32,
        lpClassName: *const u16,
        lpWindowName: *const u16,
        dwStyle: u32,
        x: i32,
        y: i32,
        nWidth: i32,
        nHeight: i32,
        hWndParent: *mut c_void,
        hMenu: *mut c_void,
        hInstance: *mut c_void,
        lpParam: *mut c_void,
    ) -> *mut c_void;
    fn DefWindowProcW(hWnd: *mut c_void, msg: u32, wParam: usize, lParam: isize) -> isize;
    fn GetMessageW(
        lpMsg: *mut Msg,
        hWnd: *mut c_void,
        wMsgFilterMin: u32,
        wMsgFilterMax: u32,
    ) -> i32;
    fn TranslateMessage(lpMsg: *const Msg) -> i32;
    fn DispatchMessageW(lpMsg: *const Msg) -> isize;
    fn CreatePopupMenu() -> *mut c_void;
    fn AppendMenuW(hMenu: *mut c_void, uFlags: u32, uIDNewItem: usize, lpNewItem: *const u16)
        -> i32;
    fn TrackPopupMenu(
        hMenu: *mut c_void,
        uFlags: u32,
        x: i32,
        y: i32,
        nReserved: i32,
        hWnd: *mut c_void,
        prcRect: *const c_void,
    ) -> i32;
    fn DestroyMenu(hMenu: *mut c_void) -> i32;
    fn GetCursorPos(lpPoint: *mut Point) -> i32;
    fn LoadImageW(
        hInst: *mut c_void,
        name: *const u16,
        type_: u32,
        cx: i32,
        cy: i32,
        fuLoad: u32,
    ) -> *mut c_void;
    fn LoadIconW(hInstance: *mut c_void, lpIconName: *const u16) -> *mut c_void;
    fn RegisterHotKey(hWnd: *mut c_void, id: i32, fsModifiers: u32, vk: u32) -> i32;
    fn GetSystemMetrics(nIndex: i32) -> i32;
    fn SetLayeredWindowAttributes(hwnd: *mut c_void, crKey: u32, bAlpha: u8, dwFlags: u32) -> i32;
    fn InvalidateRect(hWnd: *mut c_void, lpRect: *const Rect, bErase: i32) -> i32;
    fn BeginPaint(hWnd: *mut c_void, lpPaint: *mut PaintStruct) -> *mut c_void;
    fn EndPaint(hWnd: *mut c_void, lpPaint: *const PaintStruct) -> i32;
    fn SetTimer(
        hWnd: *mut c_void,
        nIDEvent: usize,
        uElapse: u32,
        lpTimerFunc: *mut c_void,
    ) -> usize;
    fn KillTimer(hWnd: *mut c_void, uIDEvent: usize) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> *mut c_void;
    fn CreatePen(iStyle: i32, cWidth: i32, color: u32) -> *mut c_void;
    fn SelectObject(hdc: *mut c_void, h: *mut c_void) -> *mut c_void;
    fn DeleteObject(ho: *mut c_void) -> i32;
    fn RoundRect(
        hdc: *mut c_void,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> i32;
    fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    fn CreateFontW(
        cHeight: i32,
        cWidth: i32,
        cEscapement: i32,
        cOrientation: i32,
        cWeight: i32,
        bItalic: u32,
        bUnderline: u32,
        bStrikeOut: u32,
        iCharSet: u32,
        iOutPrecision: u32,
        iClipPrecision: u32,
        iQuality: u32,
        iPitchAndFamily: u32,
        pszFaceName: *const u16,
    ) -> *mut c_void;
    fn GetTextExtentPoint32W(
        hdc: *mut c_void,
        lpString: *const u16,
        c: i32,
        psizl: *mut Size,
    ) -> i32;
    fn TextOutW(hdc: *mut c_void, x: i32, y: i32, lpString: *const u16, c: i32) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(dwMessage: u32, lpData: *const NotifyIconDataW) -> i32;
    fn IsUserAnAdmin() -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(
        hKey: usize,
        lpSubKey: *const u16,
        ulOptions: u32,
        samDesired: u32,
        phkResult: *mut usize,
    ) -> i32;
    fn RegQueryValueExW(
        hKey: usize,
        lpValueName: *const u16,
        lpReserved: *mut u32,
        lpType: *mut u32,
        lpData: *mut u8,
        lpcbData: *mut u32,
    ) -> i32;
    fn RegSetValueExW(
        hKey: usize,
        lpValueName: *const u16,
        Reserved: u32,
        dwType: u32,
        lpData: *const u8,
        cbData: u32,
    ) -> i32;
    fn RegNotifyChangeKeyValue(
        hKey: usize,
        bWatchSubtree: i32,
        dwNotifyFilter: u32,
        hEvent: *mut c_void,
        fAsynchronous: i32,
    ) -> i32;
    fn RegCloseKey(hKey: usize) -> i32;
}

const HKEY_CURRENT_USER: usize = 0x8000_0001;
const HKEY_LOCAL_MACHINE: usize = 0x8000_0002;
const KEY_READ: u32 = 0x20019;
const KEY_NOTIFY: u32 = 0x0010;
const KEY_WRITE: u32 = 0x20006;
const REG_SZ: u32 = 1;
const REG_DWORD: u32 = 4;
const REG_NOTIFY_CHANGE_LAST_SET: u32 = 0x0000_0004;

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn is_elevated_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// Acquire a single-instance named mutex. Returns `Some(handle)` if first owner, `None` if already exists.
pub fn try_acquire_named_mutex(name: &str) -> Option<usize> {
    let w = to_wide(name);
    unsafe {
        let h = CreateMutexW(std::ptr::null_mut(), 1, w.as_ptr());
        if h.is_null() {
            return None;
        }
        if GetLastError() == 183 {
            // ERROR_ALREADY_EXISTS
            CloseHandle(h);
            return None;
        }
        Some(h as usize)
    }
}

pub fn create_named_event(name: &str) -> Option<usize> {
    let w = to_wide(name);
    unsafe {
        let h = CreateEventW(std::ptr::null_mut(), 0, 0, w.as_ptr());
        if h.is_null() {
            None
        } else {
            Some(h as usize)
        }
    }
}

pub fn signal_named_event(name: &str) -> bool {
    let w = to_wide(name);
    unsafe {
        let h = OpenEventW(0x0002, 0, w.as_ptr()); // EVENT_MODIFY_STATE
        if !h.is_null() {
            SetEvent(h);
            CloseHandle(h);
            return true;
        }
    }
    false
}

pub fn wait_named_event(handle: usize, timeout_ms: u32) -> bool {
    unsafe { WaitForSingleObject(handle as *mut c_void, timeout_ms) == 0 }
}

pub fn close_handle_raw(handle: usize) {
    if handle != 0 {
        unsafe {
            CloseHandle(handle as *mut c_void);
        }
    }
}

pub fn set_egui_context(ctx: egui::Context) {
    if let Ok(mut g) = EGUI_CTX.lock() {
        *g = Some(ctx);
    }
}

pub fn request_ui_paint() {
    if let Ok(g) = EGUI_CTX.lock() {
        if let Some(ref ctx) = *g {
            ctx.request_repaint();
        }
    }
}

pub fn close_egui_viewport() {
    if let Ok(g) = EGUI_CTX.lock() {
        if let Some(ref ctx) = *g {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            ctx.request_repaint();
        }
    }
}

pub fn trim_working_set() {
    unsafe {
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

pub fn apply_dwm_dark_titlebar(dark: bool) {
    let hwnd = get_main_hwnd();
    if !hwnd.is_null() {
        let val: i32 = if dark { 1 } else { 0 };
        unsafe {
            DwmSetWindowAttribute(hwnd, 20, &val as *const i32 as *const c_void, 4);
        }
    }
}

fn reg_read_dword(root: usize, subkey: &str, value_name: &str) -> Option<u32> {
    let mut hkey: usize = 0;
    let sub_w = to_wide(subkey);
    let val_w = to_wide(value_name);
    unsafe {
        if RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return None;
        }
        let mut data: u32 = 0;
        let mut data_len: u32 = 4;
        let mut reg_type: u32 = 0;
        let res = RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            &mut data as *mut u32 as *mut u8,
            &mut data_len,
        );
        RegCloseKey(hkey);
        if res == 0 && reg_type == REG_DWORD {
            Some(data)
        } else {
            None
        }
    }
}

fn reg_read_string(root: usize, subkey: &str, value_name: &str) -> Option<String> {
    let mut hkey: usize = 0;
    let sub_w = to_wide(subkey);
    let val_w = to_wide(value_name);
    unsafe {
        if RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return None;
        }
        let mut buf = [0u16; 256];
        let mut byte_len: u32 = (buf.len() * 2) as u32;
        let mut reg_type: u32 = 0;
        let res = RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            buf.as_mut_ptr() as *mut u8,
            &mut byte_len,
        );
        RegCloseKey(hkey);
        if res == 0 && reg_type == REG_SZ && byte_len >= 2 {
            let u16_len = (byte_len as usize / 2).min(buf.len());
            let end = buf[..u16_len]
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(u16_len);
            let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
        None
    }
}

fn reg_write_dword(root: usize, subkey: &str, value_name: &str, value: u32) -> bool {
    let mut hkey: usize = 0;
    let sub_w = to_wide(subkey);
    let val_w = to_wide(value_name);
    unsafe {
        if RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_WRITE, &mut hkey) != 0 {
            return false;
        }
        let res = RegSetValueExW(
            hkey,
            val_w.as_ptr(),
            0,
            REG_DWORD,
            &value as *const u32 as *const u8,
            4,
        );
        RegCloseKey(hkey);
        res == 0
    }
}

const ASUS_KBD_REG_PATH: &str =
    r"SOFTWARE\ASUS\ASUS System Control Interface\AsusOptimization\ASUS Keyboard Hotkeys";

pub fn read_asus_kbd_level() -> Option<u8> {
    if let Some(raw) = reg_read_dword(HKEY_LOCAL_MACHINE, ASUS_KBD_REG_PATH, "KeybdLightLevel") {
        return Some((raw & 0x03) as u8);
    }
    if let Some(raw) = reg_read_dword(HKEY_LOCAL_MACHINE, ASUS_KBD_REG_PATH, "HidKeybdLightLevel") {
        return Some((raw & 0x03) as u8);
    }
    None
}

pub fn sync_asus_kbd_level(level: u8) {
    let lvl = (level.min(3)) as u32;
    let base = reg_read_dword(HKEY_LOCAL_MACHINE, ASUS_KBD_REG_PATH, "KeybdLightLevel")
        .unwrap_or(0x0020_0080);
    let updated = (base & !0x03) | lvl;
    let _ = reg_write_dword(HKEY_LOCAL_MACHINE, ASUS_KBD_REG_PATH, "KeybdLightLevel", updated);

    let hid_base = reg_read_dword(HKEY_LOCAL_MACHINE, ASUS_KBD_REG_PATH, "HidKeybdLightLevel")
        .unwrap_or(0x0000_0080);
    let hid_updated = (hid_base & !0x03) | lvl;
    let _ = reg_write_dword(
        HKEY_LOCAL_MACHINE,
        ASUS_KBD_REG_PATH,
        "HidKeybdLightLevel",
        hid_updated,
    );
}

/// 100% Event-Driven Registry watcher using kernel `RegNotifyChangeKeyValue` — ZERO periodic wakeups!
pub fn spawn_asus_kbd_registry_watcher(on_level_change: impl Fn(u8) + Send + 'static) {
    std::thread::spawn(move || {
        let sub_w = to_wide(ASUS_KBD_REG_PATH);
        let mut hkey: usize = 0;
        let opened = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                sub_w.as_ptr(),
                0,
                KEY_READ | KEY_NOTIFY,
                &mut hkey,
            ) == 0
        };
        if !opened {
            return;
        }
        let mut last_lvl = read_asus_kbd_level();
        loop {
            // Blocks completely in Windows kernel (0.000% CPU, 0 wakeups until ASUSOptimization writes!)
            let res = unsafe {
                RegNotifyChangeKeyValue(
                    hkey,
                    0,
                    REG_NOTIFY_CHANGE_LAST_SET,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if res != 0 {
                break;
            }
            if let Some(lvl) = read_asus_kbd_level() {
                if last_lvl != Some(lvl) {
                    last_lvl = Some(lvl);
                    on_level_change(lvl);
                }
            }
        }
        unsafe {
            RegCloseKey(hkey);
        }
    });
}

pub fn get_windows_dynamic_lighting() -> bool {
    reg_read_dword(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Lighting",
        "AmbientLightingEnabled",
    )
    .map(|v| v != 0)
    .unwrap_or(false)
}

pub fn set_windows_dynamic_lighting(enabled: bool) -> bool {
    reg_write_dword(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Lighting",
        "AmbientLightingEnabled",
        if enabled { 1 } else { 0 },
    )
}

pub fn query_system_static_info_fast() -> (Option<f32>, Option<String>) {
    let design_wh = reg_read_string(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\ASUS\ASUS System Control Interface\AsusSystemAnalysis",
        "battery_design_capacity",
    )
    .and_then(|s| s.parse::<f32>().ok())
    .filter(|&v| v > 5000.0)
    .map(|mwh| mwh / 1000.0)
    .or_else(|| {
        reg_read_dword(
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\ASUS\ASUS System Control Interface\AsusSystemAnalysis",
            "battery_design_capacity",
        )
        .filter(|&v| v > 5000)
        .map(|mwh| (mwh as f32) / 1000.0)
    });

    let model = reg_read_string(
        HKEY_LOCAL_MACHINE,
        r"HARDWARE\DESCRIPTION\System\BIOS",
        "SystemProductName",
    );

    (design_wh, model)
}

/// Query whether Windows Scheduled Task `ROGControl_Admin` (Start with Windows) is enabled.
pub fn is_start_with_windows_enabled() -> bool {
    let out = Command::new("schtasks")
        .args(["/query", "/tn", "ROGControl_Admin", "/fo", "LIST", "/v"])
        .creation_flags(0x08000000)
        .output();
    if let Ok(o) = out {
        if o.status.success() {
            let txt = String::from_utf8_lossy(&o.stdout);
            for line in txt.lines() {
                if line.to_ascii_lowercase().contains("scheduled task state") {
                    return line.to_ascii_lowercase().contains("enabled");
                }
            }
            return true;
        }
    }
    false
}

/// Enable or disable `ROGControl_Admin` logon task directly from Settings.
pub fn set_start_with_windows(enable: bool) -> Result<(), String> {
    let flag = if enable { "/enable" } else { "/disable" };
    let out = Command::new("schtasks")
        .args(["/change", "/tn", "ROGControl_Admin", flag])
        .creation_flags(0x08000000)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    if enable {
        // Create task if it was deleted
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.to_str().map(|s| s.to_string()))
            .unwrap_or_else(|| r"C:\ROGControl\rog-control.exe".to_string());
        let create = Command::new("schtasks")
            .args([
                "/create",
                "/tn",
                "ROGControl_Admin",
                "/tr",
                &format!("\"{}\"", exe),
                "/sc",
                "ONLOGON",
                "/rl",
                "HIGHEST",
                "/f",
            ])
            .creation_flags(0x08000000)
            .output()
            .map_err(|e| e.to_string())?;
        if create.status.success() {
            return Ok(());
        }
    }
    Err("Failed to update Windows startup task (requires Admin).".into())
}

#[derive(Clone, Debug)]
pub struct GitHubReleaseInfo {
    pub tag: String,
    pub download_url: String,
    pub is_newer: bool,
}

fn parse_semver(tag: &str) -> (u32, u32, u32) {
    let clean = tag.trim().trim_start_matches(['v', 'V']);
    let mut parts = clean.split('.').filter_map(|p| p.parse::<u32>().ok());
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

/// Check latest GitHub release on `zagorneanuadrian/rog-control-rust` on demand (only when user clicks).
pub fn check_github_update(current_version: &str) -> Result<GitHubReleaseInfo, String> {
    let script = format!(
        "$ProgressPreference='SilentlyContinue'; $r = Invoke-RestMethod -Uri 'https://api.github.com/repos/{}/releases/latest' -Headers @{{'User-Agent'='ROGControl'}} -TimeoutSec 10; $asset = $r.assets | Where-Object {{ $_.name -eq 'rog-control.exe' }} | Select-Object -First 1; Write-Output \"$($r.tag_name)|$($asset.browser_download_url)\"",
        GITHUB_REPO
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .creation_flags(0x08000000)
        .output()
        .map_err(|e| format!("Update check failed: {}", e))?;
    if !out.status.success() {
        return Err("Could not reach GitHub API (check internet connection).".into());
    }
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let (tag, url) = line
        .split_once('|')
        .ok_or_else(|| "Unexpected GitHub release response.".to_string())?;
    let tag = tag.trim().to_string();
    let url = url.trim().to_string();
    if tag.is_empty() {
        return Err("No GitHub releases found.".into());
    }
    let is_newer = parse_semver(&tag) > parse_semver(current_version);
    Ok(GitHubReleaseInfo {
        tag,
        download_url: url,
        is_newer,
    })
}

/// Download `rog-control.exe` from GitHub Release, validate PE header, and cleanly replace `C:\ROGControl\rog-control.exe`.
pub fn download_and_install_github_update(download_url: &str) -> Result<(), String> {
    if !download_url.starts_with("https://github.com/")
        && !download_url.starts_with("https://objects.githubusercontent.com/")
    {
        return Err("Invalid download URL.".into());
    }
    let temp_exe = r"C:\Windows\Temp\rog-control-new.exe";
    let dl_script = format!(
        "$ProgressPreference='SilentlyContinue'; Invoke-WebRequest -Uri '{}' -OutFile '{}' -UseBasicParsing -TimeoutSec 45",
        download_url.replace('\'', "''"),
        temp_exe
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &dl_script])
        .creation_flags(0x08000000)
        .output()
        .map_err(|e| format!("Download failed: {}", e))?;
    if !out.status.success() {
        return Err("Failed to download update from GitHub.".into());
    }
    let bytes = fs::read(temp_exe).map_err(|_| "Downloaded file missing.".to_string())?;
    if bytes.len() < 1_000_000 || &bytes[0..2] != b"MZ" {
        let _ = fs::remove_file(temp_exe);
        return Err("Downloaded binary failed integrity check.".into());
    }

    let helper_bat = r"C:\Windows\Temp\rog-control-selfupdate.bat";
    let bat_content = format!(
        "@echo off\r\ntimeout /t 1 /nobreak >nul\r\nschtasks /end /tn \"ROGControl_Admin\" >nul 2>&1\r\ntaskkill /F /IM rog-control.exe >nul 2>&1\r\ntimeout /t 1 /nobreak >nul\r\ncopy /Y \"{}\" \"C:\\ROGControl\\rog-control.exe\" >nul\r\ndel /Q \"{}\" >nul 2>&1\r\nschtasks /run /tn \"ROGControl_Admin\" >nul 2>&1\r\ndel /Q \"%~f0\" >nul 2>&1\r\n",
        temp_exe, temp_exe
    );
    fs::write(helper_bat, bat_content).map_err(|e| e.to_string())?;
    Command::new("cmd")
        .args(["/C", "start", "", "/MIN", helper_bat])
        .creation_flags(0x08000000)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn get_main_hwnd() -> *mut c_void {
    let cached = MAIN_HWND.load(Ordering::SeqCst);
    if cached != 0 {
        let h = cached as *mut c_void;
        if unsafe { IsWindow(h) != 0 } {
            return h;
        }
        MAIN_HWND.store(0, Ordering::SeqCst);
    }
    let title = to_wide(WINDOW_TITLE);
    let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
    if !hwnd.is_null() {
        MAIN_HWND.store(hwnd as usize, Ordering::SeqCst);
    }
    hwnd
}

pub fn bring_window_to_front_respecting_pin() {
    let hwnd = get_main_hwnd();
    if !hwnd.is_null() {
        let keep_pinned = PIN_ALWAYS_ON_TOP.load(Ordering::SeqCst);
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, 9);
            } else if IsWindowVisible(hwnd) == 0 {
                ShowWindow(hwnd, 5);
            }
            let fg_hwnd = GetForegroundWindow();
            let fg_tid = if !fg_hwnd.is_null() {
                GetWindowThreadProcessId(fg_hwnd, std::ptr::null_mut())
            } else {
                0
            };
            let cur_tid = GetCurrentThreadId();
            if fg_tid != 0 && fg_tid != cur_tid {
                AttachThreadInput(fg_tid, cur_tid, 1);
                BringWindowToTop(hwnd);
                SetForegroundWindow(hwnd);
                AttachThreadInput(fg_tid, cur_tid, 0);
            } else {
                BringWindowToTop(hwnd);
                SetForegroundWindow(hwnd);
            }
            if keep_pinned {
                SetWindowPos(
                    hwnd,
                    (-1isize) as *mut c_void,
                    0,
                    0,
                    0,
                    0,
                    0x0001 | 0x0002 | 0x0010,
                );
            }
        }
    }
}

pub fn apply_topmost_state(always_on_top: bool) {
    let hwnd = get_main_hwnd();
    if !hwnd.is_null() {
        let insert_after = if always_on_top {
            (-1isize) as *mut c_void
        } else {
            (-2isize) as *mut c_void
        };
        unsafe {
            SetWindowPos(hwnd, insert_after, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010);
        }
    }
}

pub fn show_screen_osd_popup(message: &str) {
    if !SHOW_OSD_ENABLED.load(Ordering::SeqCst) {
        return;
    }
    if let Ok(mut txt) = OSD_TEXT.lock() {
        *txt = message.to_string();
    }
    let osd_h = OSD_HWND.load(Ordering::SeqCst) as *mut c_void;
    if !osd_h.is_null() {
        unsafe {
            let sw = GetSystemMetrics(0);
            let sh = GetSystemMetrics(1);
            let w = 380;
            let h = 50;
            let x = (sw - w) / 2;
            let y = sh - 115;

            SetWindowPos(
                osd_h,
                (-1isize) as *mut c_void,
                x,
                y,
                w,
                h,
                0x0010 | 0x0040,
            );
            ShowWindow(osd_h, 4);
            InvalidateRect(osd_h, std::ptr::null(), 1);
            SetTimer(osd_h, 101, 1450, std::ptr::null_mut());
        }
    }
}

unsafe extern "system" fn osd_wnd_proc(
    hwnd: *mut c_void,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    const WM_PAINT: u32 = 0x000F;
    const WM_TIMER: u32 = 0x0113;

    if msg == WM_TIMER && w_param == 101 {
        KillTimer(hwnd, 101);
        ShowWindow(hwnd, 0);
        return 0;
    }

    if msg == WM_PAINT {
        let mut ps: PaintStruct = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        if !hdc.is_null() {
            let w = 380;
            let h = 50;

            let bg_brush = CreateSolidBrush(0x001B1615);
            let border_pen = CreatePen(0, 2, 0x00301CE4);
            let old_brush = SelectObject(hdc, bg_brush);
            let old_pen = SelectObject(hdc, border_pen);

            RoundRect(hdc, 1, 1, w - 1, h - 1, 12, 12);

            let font = CreateFontW(
                -17,
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                to_wide("Segoe UI").as_ptr(),
            );
            let old_font = SelectObject(hdc, font);
            SetBkMode(hdc, 1);
            SetTextColor(hdc, 0x00F5F6FA);

            let text_str = OSD_TEXT
                .lock()
                .map(|s| s.clone())
                .unwrap_or_else(|_| "ROG Control".into());
            let wide_no_null: Vec<u16> = text_str.encode_utf16().collect();
            let char_len = wide_no_null.len() as i32;

            let mut sz = Size::default();
            GetTextExtentPoint32W(hdc, wide_no_null.as_ptr(), char_len, &mut sz);
            let tx = ((w - sz.cx) / 2).max(12);
            let ty = ((h - sz.cy) / 2).max(6);

            TextOutW(hdc, tx, ty, wide_no_null.as_ptr(), char_len);

            SelectObject(hdc, old_font);
            DeleteObject(font);
            SelectObject(hdc, old_pen);
            DeleteObject(border_pen);
            SelectObject(hdc, old_brush);
            DeleteObject(bg_brush);
        }
        EndPaint(hwnd, &ps);
        return 0;
    }

    DefWindowProcW(hwnd, msg, w_param, l_param)
}

static TRAY_CALLBACK: Mutex<Option<Box<dyn Fn(usize) + Send>>> = Mutex::new(None);
static TRAY_HWND: AtomicUsize = AtomicUsize::new(0);

pub fn remove_tray_icon() {
    let hwnd = TRAY_HWND.load(Ordering::SeqCst) as *mut c_void;
    if !hwnd.is_null() {
        unsafe {
            let mut nid: NotifyIconDataW = std::mem::zeroed();
            nid.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
            nid.h_wnd = hwnd;
            nid.u_id = 1;
            Shell_NotifyIconW(2, &nid);
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: *mut c_void,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    const WM_TRAY: u32 = 0x0400 + 1;
    const WM_HOTKEY: u32 = 0x0312;
    const WM_LBUTTONUP: isize = 0x0202;
    const WM_RBUTTONUP: isize = 0x0205;
    const TPM_RETURNCMD: u32 = 0x0100;
    const TPM_NONOTIFY: u32 = 0x0080;
    const MF_STRING: u32 = 0x0000;
    const MF_SEPARATOR: u32 = 0x0800;

    let dispatch = |code: usize| {
        if let Ok(cb) = TRAY_CALLBACK.lock() {
            if let Some(ref f) = *cb {
                f(code);
            }
        }
    };

    if msg == WM_HOTKEY {
        match w_param {
            1 | 2 => dispatch(1), // Toggle UI
            3 => dispatch(103),   // Ctrl+Shift+F4 Aura
            4 => dispatch(104),   // Ctrl+Shift+F5 Profile
            _ => {}
        }
        return 0;
    }

    if msg == WM_TRAY {
        let event = l_param & 0xFFFF;
        if event == WM_LBUTTONUP {
            dispatch(1);
        } else if event == WM_RBUTTONUP {
            let menu = CreatePopupMenu();
            AppendMenuW(
                menu,
                MF_STRING,
                1,
                to_wide("Open / Close ROG Control Center (ROG Key)").as_ptr(),
            );
            AppendMenuW(menu, MF_STRING, 2, to_wide("Toggle Mini-HUD").as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            AppendMenuW(menu, MF_STRING, 10, to_wide("Profile: Silent").as_ptr());
            AppendMenuW(
                menu,
                MF_STRING,
                11,
                to_wide("Profile: Performance").as_ptr(),
            );
            AppendMenuW(menu, MF_STRING, 12, to_wide("Profile: Turbo").as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            AppendMenuW(
                menu,
                MF_STRING,
                20,
                to_wide("GPU: Eco Mode (dGPU Off)").as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING,
                21,
                to_wide("GPU: Standard (NVIDIA On)").as_ptr(),
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            AppendMenuW(menu, MF_STRING, 30, to_wide("Display: 60 Hz").as_ptr());
            AppendMenuW(menu, MF_STRING, 31, to_wide("Display: Max Hz").as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            AppendMenuW(menu, MF_STRING, 99, to_wide("Exit Completely").as_ptr());

            let mut pt = Point::default();
            GetCursorPos(&mut pt);
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            DestroyMenu(menu);

            if cmd > 0 {
                dispatch(cmd);
            }
        }
        return 0;
    }
    DefWindowProcW(hwnd, msg, w_param, l_param)
}

/// Pure Win32 System Tray + OSD + Global Hotkeys loop (ZERO OpenGL, runs on daemon main thread!).
pub fn run_tray_and_osd_message_loop(on_action: impl Fn(usize) + Send + 'static) {
    if let Ok(mut cb) = TRAY_CALLBACK.lock() {
        *cb = Some(Box::new(on_action));
    }
    unsafe {
        let class_name = to_wide("ROGControlTrayClassV75");
        let wc = WndClassW {
            style: 0,
            lpfn_wnd_proc: tray_wnd_proc,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: std::ptr::null_mut(),
            h_icon: std::ptr::null_mut(),
            h_cursor: std::ptr::null_mut(),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            to_wide("ROGTrayHiddenV75").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        TRAY_HWND.store(hwnd as usize, Ordering::SeqCst);

        let osd_class = to_wide("ROGControlOSDPopupClassV75");
        let osd_wc = WndClassW {
            style: 0x0002 | 0x0001,
            lpfn_wnd_proc: osd_wnd_proc,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: std::ptr::null_mut(),
            h_icon: std::ptr::null_mut(),
            h_cursor: std::ptr::null_mut(),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: osd_class.as_ptr(),
        };
        RegisterClassW(&osd_wc);

        let osd_hwnd = CreateWindowExW(
            0x00000008 | 0x00000080 | 0x00080000 | 0x08000000,
            osd_class.as_ptr(),
            to_wide("ROG_OSD_Popup").as_ptr(),
            0x80000000u32,
            0,
            0,
            380,
            50,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        if !osd_hwnd.is_null() {
            SetLayeredWindowAttributes(osd_hwnd, 0, 242, 0x02);
            OSD_HWND.store(osd_hwnd as usize, Ordering::SeqCst);
        }

        const MOD_CONTROL: u32 = 0x0002;
        const MOD_SHIFT: u32 = 0x0004;
        const MOD_NOREPEAT: u32 = 0x4000;
        let _ = RegisterHotKey(hwnd, 1, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, 0x7B); // Ctrl+Shift+F12
        let _ = RegisterHotKey(hwnd, 2, MOD_NOREPEAT, 0xB7); // ROG Key
        let _ = RegisterHotKey(hwnd, 3, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, 0x73); // Ctrl+Shift+F4
        let _ = RegisterHotKey(hwnd, 4, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, 0x74); // Ctrl+Shift+F5

        let ico_path = to_wide(r"C:\ROGControl\rog-icon.ico");
        let mut h_icon = LoadImageW(
            std::ptr::null_mut(),
            ico_path.as_ptr(),
            1,
            32,
            32,
            0x00000010,
        );
        if h_icon.is_null() {
            h_icon = LoadIconW(std::ptr::null_mut(), 32512 as *const u16);
        }

        let mut nid: NotifyIconDataW = std::mem::zeroed();
        nid.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
        nid.h_wnd = hwnd;
        nid.u_id = 1;
        nid.u_flags = 0x01 | 0x02 | 0x04;
        nid.u_callback_message = 0x0400 + 1;
        nid.h_icon = h_icon;

        let tip = to_wide("ROG Control Center v7.5 (ROG Key / Ctrl+Shift+F12)");
        for (i, &c) in tip.iter().take(127).enumerate() {
            nid.sz_tip[i] = c;
        }

        Shell_NotifyIconW(0, &nid);
        trim_working_set();

        let mut msg: Msg = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

pub fn kill_armoury_crate_bloatware_if_needed(force: bool) {
    let services = [
        "ArmouryCrateService",
        "ArmouryCrateControlInterface",
        "ArmouryCrateKeyControl",
        "AsusAppService",
        "ASUSROGLSLService",
        "LightingService",
        "ROG Live Service",
    ];
    if !force {
        let any_enabled = services.iter().any(|svc| {
            let key = format!(r"SYSTEM\CurrentControlSet\Services\{}", svc);
            match reg_read_dword(HKEY_LOCAL_MACHINE, &key, "Start") {
                Some(start_type) => start_type != 4,
                None => false,
            }
        });
        if !any_enabled {
            return;
        }
    }

    std::thread::spawn(move || {
        let script = r#"
        Set-Service -Name 'AsusOptimization' -StartupType Automatic -ErrorAction SilentlyContinue
        Start-Service -Name 'AsusOptimization' -ErrorAction SilentlyContinue
        $svcs = @('ArmouryCrateService','ArmouryCrateControlInterface','ArmouryCrateKeyControl','AsusAppService','ASUSROGLSLService','LightingService','ROG Live Service')
        foreach ($s in $svcs) {
            Stop-Service -Name $s -Force -ErrorAction SilentlyContinue
            Set-Service -Name $s -StartupType Disabled -ErrorAction SilentlyContinue
        }
        $procs = @('ArmouryCrate','ArmouryCrate.Service','ArmouryCrate.UserSessionHelper','ArmourySocketServer','LightingService','AuraWallpaperService','NoiseCancelingEngine','ROGLiveService')
        foreach ($p in $procs) {
            Stop-Process -Name $p -Force -ErrorAction SilentlyContinue
        }
        "#;

        let _ = Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script])
            .creation_flags(0x08000000)
            .output();
    });
}

pub fn set_cpu_turbo_boost(mode: u8) {
    let val = match mode {
        0 => "0",
        1 => "4",
        _ => "2",
    };
    std::thread::spawn(move || {
        const SUB_PROC: &str = "54533251-82be-4824-96c1-47b60b740d00";
        const BOOST_GUID: &str = "be337238-0d82-4146-a960-4f3749d470c7";
        let _ = Command::new("powercfg")
            .args(["/setacvalueindex", "SCHEME_CURRENT", SUB_PROC, BOOST_GUID, val])
            .creation_flags(0x08000000)
            .status();
        let _ = Command::new("powercfg")
            .args(["/setdcvalueindex", "SCHEME_CURRENT", SUB_PROC, BOOST_GUID, val])
            .creation_flags(0x08000000)
            .status();
        let _ = Command::new("powercfg")
            .args(["/setactive", "SCHEME_CURRENT"])
            .creation_flags(0x08000000)
            .status();
    });
}

pub fn get_display_refresh_rates() -> (u32, u32) {
    unsafe {
        let mut dm = DevModeW::default();
        dm.dm_size = std::mem::size_of::<DevModeW>() as u16;
        let mut current_hz = 60;
        let mut cur_w = 1920;
        let mut cur_h = 1080;

        if EnumDisplaySettingsW(std::ptr::null(), 0xFFFFFFFF, &mut dm) != 0 {
            current_hz = dm.dm_display_frequency;
            cur_w = dm.dm_pels_width;
            cur_h = dm.dm_pels_height;
        }

        let mut max_hz = current_hz;
        let mut idx = 0;
        while EnumDisplaySettingsW(std::ptr::null(), idx, &mut dm) != 0 {
            if dm.dm_pels_width == cur_w
                && dm.dm_pels_height == cur_h
                && dm.dm_display_frequency > max_hz
            {
                max_hz = dm.dm_display_frequency;
            }
            idx += 1;
        }
        (current_hz, max_hz.max(144))
    }
}

pub fn set_display_refresh_rate(target_hz: u32) -> Result<u32, String> {
    unsafe {
        let mut dm = DevModeW::default();
        dm.dm_size = std::mem::size_of::<DevModeW>() as u16;
        if EnumDisplaySettingsW(std::ptr::null(), 0xFFFFFFFF, &mut dm) == 0 {
            return Err("Could not read display refresh rate.".into());
        }
        dm.dm_display_frequency = target_hz;
        dm.dm_fields = 0x00400000;
        let res = ChangeDisplaySettingsW(&mut dm, 0);
        if res == 0 {
            Ok(target_hz)
        } else {
            Err(format!("Display does not support {} Hz.", target_hz))
        }
    }
}

pub struct SystemMemorySample {
    pub used_gb: f32,
    pub total_gb: f32,
    pub load_pct: u32,
}

pub fn query_memory() -> SystemMemorySample {
    let mut mem = MemoryStatusEx {
        dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    unsafe {
        GlobalMemoryStatusEx(&mut mem);
    }
    let total_gb = mem.ull_total_phys as f32 / (1024.0 * 1024.0 * 1024.0);
    let avail_gb = mem.ull_avail_phys as f32 / (1024.0 * 1024.0 * 1024.0);
    SystemMemorySample {
        used_gb: (total_gb - avail_gb).max(0.0),
        total_gb,
        load_pct: mem.dw_memory_load,
    }
}

#[derive(Default)]
pub struct CpuUsageSampler {
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
}

impl CpuUsageSampler {
    pub fn sample(&mut self) -> f32 {
        let (mut idle, mut kernel, mut user) =
            (FileTime::default(), FileTime::default(), FileTime::default());
        let mut usage = 0.0f32;
        unsafe {
            if GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0 {
                let i = ((idle.dw_high_date_time as u64) << 32) | (idle.dw_low_date_time as u64);
                let k =
                    ((kernel.dw_high_date_time as u64) << 32) | (kernel.dw_low_date_time as u64);
                let u = ((user.dw_high_date_time as u64) << 32) | (user.dw_low_date_time as u64);
                let sys = k
                    .saturating_sub(self.prev_kernel)
                    .saturating_add(u.saturating_sub(self.prev_user));
                let idl = i.saturating_sub(self.prev_idle);
                if sys > 0 && self.prev_kernel > 0 {
                    usage = ((sys.saturating_sub(idl)) as f32 / sys as f32) * 100.0;
                }
                self.prev_idle = i;
                self.prev_kernel = k;
                self.prev_user = u;
            }
        }
        usage.clamp(0.0, 100.0)
    }
}

pub struct BatterySample {
    pub ac_online: bool,
    pub percent: u8,
    pub rate_w: f32,
    pub remaining_wh: f32,
    pub full_wh: f32,
    pub est_secs: Option<u32>,
}

pub fn query_battery() -> BatterySample {
    let mut sps = SystemPowerStatus::default();
    let mut batt_state = SystemBatteryState::default();
    unsafe {
        GetSystemPowerStatus(&mut sps);
        CallNtPowerInformation(
            5,
            std::ptr::null(),
            0,
            &mut batt_state as *mut _ as *mut c_void,
            std::mem::size_of::<SystemBatteryState>() as u32,
        );
    }
    let ac_online = sps.ac_line_status == 1 || batt_state.ac_on_line == 1;
    let percent = sps.battery_life_percent.min(100);
    let rate_w = (batt_state.rate as f32) / 1000.0;
    let full_wh = if batt_state.max_capacity > 1000 {
        (batt_state.max_capacity as f32) / 1000.0
    } else {
        0.0
    };
    let remaining_wh = if batt_state.remaining_capacity > 0 {
        (batt_state.remaining_capacity as f32) / 1000.0
    } else {
        full_wh * (percent as f32 / 100.0)
    };

    // Estimate remaining time on battery (or time to full on AC when charging > 1.5W)
    let est_secs = if !ac_online {
        if batt_state.estimated_time > 60 && batt_state.estimated_time < 86_400 * 3 {
            Some(batt_state.estimated_time)
        } else if sps.battery_life_time > 60 && sps.battery_life_time < 86_400 * 3 {
            Some(sps.battery_life_time)
        } else if rate_w < -1.0 && remaining_wh > 0.1 {
            let secs = ((remaining_wh / (-rate_w)) * 3600.0) as u32;
            Some(secs.clamp(60, 86_400 * 2))
        } else {
            None
        }
    } else if rate_w > 1.5 && full_wh > remaining_wh {
        let secs = (((full_wh - remaining_wh) / rate_w) * 3600.0) as u32;
        Some(secs.clamp(60, 86_400))
    } else {
        None
    };

    BatterySample {
        ac_online,
        percent,
        rate_w,
        remaining_wh,
        full_wh,
        est_secs,
    }
}

pub fn format_duration_hm(secs: u32) -> String {
    let total_mins = secs / 60;
    let h = total_mins / 60;
    let m = total_mins % 60;
    if h > 0 {
        format!("~{}h {:02}m", h, m)
    } else {
        format!("~{}m", m.max(1))
    }
}

pub fn query_ac_online_fast() -> bool {
    let mut sps = SystemPowerStatus::default();
    unsafe {
        GetSystemPowerStatus(&mut sps);
    }
    sps.ac_line_status == 1
}

pub fn get_idle_ms() -> Option<u32> {
    unsafe {
        let mut lii = LastInputInfo {
            cb_size: std::mem::size_of::<LastInputInfo>() as u32,
            dw_time: 0,
        };
        if GetLastInputInfo(&mut lii) != 0 {
            Some(GetTickCount().wrapping_sub(lii.dw_time))
        } else {
            None
        }
    }
}
