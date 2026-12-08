# ROG Control Center (v7.1)

A lightweight, native **Rust** control utility for **ASUS ROG** laptops on Windows (tuned and verified on **ROG Strix G513IM**, `VID_0B05 & PID_1866`) — built with `eframe`/`egui`, direct `\\.\ATKACPI` IOCTL calls, `hidapi` for Aura/Lightbar/Fn keys, and direct `nvml.dll` FFI telemetry.

## Features

- **Dashboard**
  - Live telemetry bar (CPU temp/load/RPM, GPU temp/power/RPM or Eco 0W, RAM usage, AC/Battery charge rate & real WMI battery health).
  - **Performance Profiles**: Silent / Performance / Turbo (`ACPI 0x00120075`).
  - **GPU Mode**: Standard (NVIDIA dGPU Active) / Eco Mode (dGPU Off, 0W — `ACPI 0x00090020`), with deterministic `nvmlShutdown()` before disabling dGPU to prevent "GPU Busy" locks.
  - **Quick Macro: Super Eco**: One-click Silent + Eco + 60 Hz + Keyboard Off.
  - **Display & Battery Care**: 60 Hz / Max Hz switching, Panel Overdrive toggle (`ACPI 0x00050019`), Battery Charge Limit (40%–100%), and **Charge 100% Once** (Trip Mode).
  - Live 60-second CPU/GPU thermal graph with legend and hover crosshair.
- **Cooling**
  - **BIOS Auto**, **Manual Fixed Speed (%)** (with NVML-aware thermal safety hysteresis: auto-boosts at `>= 78°C` and restores at `<= 72°C`), and **Interactive 8-Point Visual Fan Curve Editor** (drag points directly on the chart, live current-temperature line, plus **Load BIOS** factory curve reader).
  - **CPU Turbo Boost** switcher (Disabled / Efficient / Aggressive).
  - **Ryzen CPU Power Limits (SPL `0x001200A3` / sPPT `0x001200A0`)** in Watts (`15W–80W`) on supported ASUS ROG models.
- **Lighting (ASUS N-KEY `PID_1866` Native Support)**
  - Proper separation of `0x5A` (`Usage 0x76`) brightness/Fn channel and `0x5D` (`Usage 0x79`) Aura RGB/Lightbar channel with unlock handshake (`0x5D 0x05 0x20 0x31 0x00 0x1A`).
  - **All 5 hardware Aura modes**: Static (`0x00`), Breathing (`0x01`, with configurable secondary pulse color), Color Cycle (`0x02`), Rainbow Wave (`0x03`), and true Strobe (`0x0A`).
  - **Chassis Lightbar (ROG Strix Underglow)** & **Boot/Sleep Lighting** power toggles (`0x5D 0xBD 0x01`).
  - Automatic cleanup of conflicting **`ROG Live Service`** + Armoury Crate bloatware while preserving `AsusOptimization`.
  - **Idle Backlight Auto-Off** (works even when minimized to System Tray).
- **Settings**
  - **BIOS Boot Sound (POST Logo Chime)** toggle directly from Windows via `ASUS ACPI 0x00130022` — no need to enter BIOS/UEFI!
  - **LCD Panel Overdrive (3ms)** toggle (`ACPI 0x00050019`).
  - **Auto-Switch Profile & Refresh Rate** on AC plug / battery unplug (runs in background even in System Tray).
  - Always-On-Top pin, OSD toast popups, 5 UI themes, and live HID diagnostics.

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `ROG Key` / `Ctrl + Shift + F12` | Toggle ROG Control Center window |
| `Fn + F2` / `Fn + F3` | Keyboard brightness down / up |
| `Fn + F4` / `Ctrl + Shift + F4` | Cycle all 5 Aura lighting modes |
| `Fn + F5` / `Ctrl + Shift + F5` | Cycle Operating Profile (Silent / Performance / Turbo) |

## Building from Source

Requires Rust (`edition = "2021"`) on Windows:

```powershell
cargo build --release
```

## Updating Existing Installation

Run `release\Update-ROG-Control.bat` as Administrator to stop any older version + conflicting `ROG Live Service`, replace `C:\ROGControl\rog-control.exe` in-place (one single app bound to the ROG key), and launch **v7.1**.
