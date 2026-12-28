# BrightTray

Lightweight, pure-Rust Windows system tray utility for controlling multi-monitor brightness (DDC/CI hardware + calibrated software Filter overlay).

## Features
- **Pure Rust & Native Win32**: Fluent Dark UI, zero Electron/WebView overhead (~9 MB RAM, single portable `.exe`).
- **Hybrid Multi-Monitor Support**:
  - **DDC/CI Hardware Control** for supported monitors (preserves native panel clarity with Filter OFF by default).
  - **Calibrated Software Filter Overlay** for non-DDC/VGA monitors or night-time dimming beyond hardware minimum.
- **Independent & Synced Controls**:
  - Per-monitor `Filter` toggle and expandable `Filter` slider.
  - **Sync (`Đồng bộ`)** mode links DDC/CI monitors together and links software Filter monitors to the primary monitor's Filter level without interfering with hardware DDC brightness.
- **Persistent Settings & Auto-Restore**:
  - Automatically saves per-monitor brightness, Filter levels, sync state, and card expand/collapse state to `%APPDATA%\BrightTray\config.ini`.
  - Restores saved levels on Windows startup, wake from Sleep, and display change events.

## Build from Source

```powershell
cargo test
cargo build --release
```

Requires Rust toolchain (`x86_64-pc-windows-gnu`) and `windres` in `PATH` to embed the application icon.
