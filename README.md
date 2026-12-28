<p align="center">
  <img src="assets/icon.png" alt="BrightTray Icon" width="96" height="96" />
</p>

<h1 align="center">BrightTray</h1>

<p align="center">
  Lightweight, pure-Rust Windows system tray utility for multi-monitor brightness control (DDC/CI hardware + calibrated software Filter overlay).
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Language-Rust-orange?style=flat-square" alt="Rust" />
  <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6?style=flat-square" alt="Windows" />
  <img src="https://img.shields.io/badge/License-MIT-green?style=flat-square" alt="MIT License" />
</p>

---

## Features

- **Pure Rust & Native Win32 UI**: Custom Fluent Dark popup rendered with zero Electron/WebView overhead (~9 MB RAM, single portable `.exe`).
- **Hybrid Multi-Monitor Control**:
  - **DDC/CI Hardware Brightness**: Directly adjusts backlight on supported monitors while keeping Filter OFF by default to preserve native panel clarity.
  - **Calibrated Software Filter Overlay**: Click-through dimming layer for non-DDC/VGA monitors or night-time dimming beyond hardware minimum.
- **Per-Monitor & Synced Modes**:
  - Individual `Filter` toggle and expandable `Filter` slider on every monitor card.
  - **Sync (`Đồng bộ`)**: Synchronizes DDC/CI hardware monitors with each other, and links non-DDC/VGA monitors exclusively to the primary monitor's Filter level without interfering with hardware DDC brightness.
- **Persistent State & Auto-Restore**:
  - Automatically saves per-monitor brightness, Filter levels, sync state, and card expand/collapse state to `%APPDATA%\BrightTray\config.ini`.
  - Restores saved levels on Windows startup, wake from Sleep, and display change events.

## Project Structure

```text
bright_tray/
├── assets/
│   ├── icon.ico          # Multi-resolution Windows app icon (16..256px)
│   └── icon.png          # High-resolution icon preview
├── src/
│   ├── main.rs           # Application entry point & single-instance guard
│   ├── ui.rs             # Win32 tray popup, sliders, Sync & Filter state machine
│   ├── canvas.rs         # Software anti-aliased Fluent Dark renderer
│   ├── monitor.rs        # Monitor enumeration & async DDC/CI worker
│   ├── overlay.rs        # Click-through layered overlay manager & dimming curve
│   ├── config.rs         # %APPDATA%\BrightTray\config.ini parser & serializer
│   └── autostart.rs      # Windows startup registry toggle
├── app.rc                # Windows icon resource script
├── build.rs              # Compiles app.rc via windres into the executable
├── Cargo.toml
├── LICENSE               # MIT License
└── README.md
```

## Usage & Configuration

1. Launch `BrightTray.exe` — a sun icon appears in the Windows system tray.
2. Left-click the tray icon to open the control popup:
   - Drag the main slider on DDC/CI monitors to adjust hardware backlight.
   - Use the **Filter** toggle or expandable **Filter** slider to dim via software overlay.
   - Toggle **Đồng bộ (Sync)** to link hardware DDC monitors together and link VGA/Overlay monitors to the primary monitor's Filter.
3. Right-click the tray icon for quick actions:
   - **Áp dụng lại độ sáng đã lưu** (Re-apply saved brightness)
   - **Khôi phục độ sáng khi mở máy** (Restore on startup)
   - **Khởi động cùng Windows** (Run at Windows startup)

Configuration is automatically stored at `%APPDATA%\BrightTray\config.ini`.

## Build from Source

### Prerequisites
- Rust toolchain (`x86_64-pc-windows-gnu`)
- `windres` (from MinGW / LLVM-MinGW) in `PATH` to embed `assets/icon.ico`

### Commands

```powershell
# Run unit tests
cargo test

# Build optimized release binary
cargo build --release
```

The compiled executable will be at `target/release/bright_tray.exe`.

## License

This project is licensed under the **MIT License** — see the [LICENSE](LICENSE) file for details.
