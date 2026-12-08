# ROG Control Center (v7.0)

A lightweight, native **Rust** control utility for **ASUS ROG** laptops on Windows — built with `eframe`/`egui`, direct `\\.\ATKACPI` IOCTL calls, `hidapi` for Aura/Fn keys, and direct `nvml.dll` FFI telemetry.

## Features

- **Dashboard**
  - Live telemetry bar (CPU temp/load/RPM, GPU temp/power/RPM or Eco 0W, RAM usage, AC/Battery charge rate & real WMI battery health).
  - **Performance Profiles**: Silent / Performance / Turbo (`ACPI 0x00120075`).
  - **GPU Mode**: Standard (NVIDIA dGPU Active) / Eco Mode (dGPU Off, 0W — `ACPI 0x00090020`), with deterministic `nvmlShutdown()` before disabling dGPU to prevent "GPU Busy" locks.
  - **Quick Macro: Super Eco**: One-click Silent + Eco + 60 Hz + Keyboard Off.
  - **Display & Battery Care**: 60 Hz / Max Hz switching, Panel Overdrive toggle (`ACPI 0x00050019`), Battery Charge Limit (40%–100%), and **Charge 100% Once** (Trip Mode).
  - Live 60-second CPU/GPU thermal graph with legend and hover crosshair.
- **Cooling**
  - **BIOS Auto**, **Manual Fixed Speed (%)** (with thermal safety hysteresis: auto-boosts at `>= 78°C` and restores at `<= 72°C`), and **Interactive 8-Point Visual Fan Curve Editor** (drag points directly on the chart with live current-temperature indicator).
  - **CPU Turbo Boost** switcher (Disabled / Efficient / Aggressive).
- **Lighting**
  - Keyboard backlight brightness (0% / 33% / 66% / 100%), Aura effects (Static, Breathing, Color Cycle, Strobe), speed, custom RGB picker, 12 color presets, and **Idle Backlight Auto-Off** (works even when minimized to tray).
- **Settings**
  - **BIOS Boot Sound (POST Logo Chime)** toggle directly from Windows via `ASUS ACPI 0x00130022` — no need to enter BIOS/UEFI!
  - **LCD Panel Overdrive (3ms)** toggle (`ACPI 0x00050019`).
  - **Auto-Switch Profile & Refresh Rate** on AC plug / battery unplug (runs in background even in System Tray).
  - Always-On-Top pin, OSD toast popups, 5 UI themes, and Armoury Crate bloatware cleanup.

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `ROG Key` / `Ctrl + Shift + F12` | Toggle ROG Control Center window |
| `Fn + F2` / `Fn + F3` | Keyboard brightness down / up |
| `Fn + F4` / `Ctrl + Shift + F4` | Cycle Aura lighting mode |
| `Fn + F5` / `Ctrl + Shift + F5` | Cycle Operating Profile (Silent / Performance / Turbo) |

## Building from Source

Requires Rust (`edition = "2021"`) on Windows:

```powershell
cargo build --release
```

The compiled executable will be at `target\release\rog-control.exe`.

### UI Preview Mode (without Admin)

```powershell
.\release\rog-control.exe --preview
```

## Installation

Pre-built executable and installer script are in the [`release/`](./release) directory:
- `release/rog-control.exe`
- `release/rog-icon.ico`
- `release/Install-ROG-v7.bat`

> **Note:** Hardware ACPI controls (`\\.\ATKACPI`) require Administrator privileges.
