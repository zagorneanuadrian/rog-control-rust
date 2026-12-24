# ROG Control Center v7.5 (Rust)

A lightweight, native Rust hardware control center for **ASUS ROG** laptops (tested & tuned for **ROG Strix G513IM**, Ryzen 7 4800H + RTX 3060) — replacing Armoury Crate with **0% CPU** and **~2–4 MB RAM** in the System Tray.

## What's New in v7.5

- **True Zero-OpenGL Tray Daemon + On-Demand UI (`--ui`):** Single binary architecture. The background daemon runs pure Win32 (System Tray, OSD popups, global hotkeys, USB HID & AC/Battery automation) with **zero OpenGL and zero NVML loaded**. Pressing the **ROG Key** or clicking the tray icon opens the UI instantly; closing it or pressing **ROG Key** again exits the UI process completely and frees 100% of GPU/OpenGL/NVML memory.
- **4 Selectable Dashboard Layouts (Live Switching in Settings):**
  - **Classic Tabs** — Familiar v7.4 top-tab vertical layout.
  - **Compact Deck** — G-Helper Pro style 2-column daily cockpit (zero scrolling) with gradient thermal chart.
  - **Sidebar Dashboard** — Modern vertical left navigation rail + 4 live circular vector arc gauges (`CPU`, `GPU`, `RAM`, `Battery`).
  - **Minimal Fluent (Windows 11)** — Soft `11px` rounded cards, slim horizontal metric progress bars, and pill tabs.
  - All 4 layouts work seamlessly with all **5 color themes** (`ROG Crimson`, `Stealth Dark`, `Cyber Cyan`, `Slate Blue`, `Clean Light`).
- **100% Event-Driven Keyboard Sync (`RegNotifyChangeKeyValue`):** Zero periodic registry polling — kernel-level notification syncs `Fn+F2` / `Fn+F3` brightness changes with 0 wakeups.
- **Battery Remaining Time & Total Power Draw:** Live estimated time remaining (`~3h 20m`) and color-coded total system wattage (`-14.2W` on battery / `+28.4W` charging on AC) directly in the top telemetry bar and gauges.
- **Startup & Tray Switches in Settings:** Enable/disable **Start with Windows** (`ROGControl_Admin`) and **Minimize to Tray on Launch** directly from Settings.
- **Built-in GitHub Auto-Updater:** Check for new releases on `zagorneanuadrian/rog-control-rust` and download/install updates in one click from Settings.

## Core Hardware Features

- **Direct `\\.\ATKACPI` Control:** Operating Profiles (`Silent`, `Performance`, `Turbo`), GPU Eco Mode (safely releases NVML before disabling dGPU), Battery Charge Limit (`40–100%` + `Charge 100% Once` Trip Mode), BIOS Boot Sound (`0x00130022`), LCD Panel Overdrive 3ms (`0x00050019`), and Ryzen CPU Power Limits (`SPL` / `sPPT`).
- **Fan Control & Thermal Safety:** `BIOS Auto`, `Manual Fixed %` (with `>=78°C` daemon safety override), and interactive 8-point **Custom Fan Curve** (`Load BIOS` + safety floor enforced).
- **ASUS USB HID Aura Engine (`VID_0B05`, `PID_1866`):** Fast Output Reports (`0x5D`), all 5 native modes (`Static`, `Breathing` with dual color, `Color Cycle`, `Rainbow`, `Strobe`), Top Keyboard + Chassis Lightbar + Boot/Sleep zone toggles, Windows 11 Dynamic Lighting switch, and Idle Auto-Off.
- **Hardware Hotkeys:** Physical `ROG Key` (`0x38`) & `Ctrl+Shift+F12` toggle UI, `Fn+F2/F3` brightness, `Fn+F4` Aura cycle, `Fn+F5` profile cycle, plus **Always-On-Top Mini-HUD**.

## Building from Source

```powershell
cargo build --release
```

## Installing / Updating

Run `Update-ROG-Control.bat` (installs `rog-control.exe` into `C:\ROGControl\` and starts `ROGControl_Admin`), or use **Settings → Updates (GitHub)** inside the app.
