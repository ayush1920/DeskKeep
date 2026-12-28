# DeskKeep

**DeskKeep** is a lightweight, native Rust desktop utility for Windows 11 (`eframe` / `egui` + `cpal` + Win32 Mica/Acrylic) that controls **any remote Linux machine** from one static, scrollbar-free panel.

It combines display/Moonlight stream mode switching, Deskflow KVM edge & toggle control, a zero-overhead WASAPI LAN PCM audio receiver, a Remote/Local Task Manager, and a generic JSON-driven Settings panel with zero hardcoded host details.

## Features
- **Control Panel (`Hub`):**
  - Mode switcher (`Control HDMI Only`, `Stream High-Res + HDMI On`, `Stream High-Res Only`, `Stop Video Stream`)
  - Live remote volume slider + mute toggle
  - Audio output switch, Deskflow KVM pause/start & edge selector (`Left` / `Top` / `Right`), HDMI resolution toggle (`Native` / `Alt`), and screen backlight toggle
  - Customizable remote app launcher buttons
  - Live 2-line telemetry band showing display mode, live SSH RTT latency, audio sink/volume, and KVM state
- **Process Manager (`Tasks`):**
  - Switch between **Remote** (Linux over SSH: `ps`, `free`, `/proc/loadavg`) and **Local** (Windows: `tasklist` / `taskkill`)
  - Search filter (`name` or `PID`), `Apps` / `All` scope toggle, `CPU` / `MEM` / `PID` sorting
  - Static 10-row table with `Prev` / `Next` pagination (zero scrollbars)
  - 2-click inline kill confirm (`Kill` → `Stop` / `Force`)
- **Settings Panel (`Settings`):**
  - **Appearance:** `Dark` / `Light` theme, `Acrylic` / `Mica` / `Solid` window material, **Acrylic Blur** (`Off` / `Light` / `Full`), live **Tint Opacity** (`20%–95%`), **Always on Top**, **LAN Audio Receiver**, **Poll Interval** (`2s`–`10s`), and config file Open / Reset
  - **Connection:** Hub Title, SSH Host (`user@host`), optional SSH Key Path (blank uses default key / agent), Display & Xauthority, TCP Audio Port, optional Sunshine API URL & credentials, plus **Test SSH**
  - **Apps & KVM:** Deskflow executable/config dir, Local/Remote screen names, Moonlight launch script, Native/Alt `xrandr` modes, and customizable launcher buttons
- **Static Borderless UI:** Fixed `448×626` logical utility window with native Win32 borderless dragging (`WM_NCHITTEST`), custom vector line icons, and zero scrollbars.

## Getting Started

### Prerequisites (Windows Host)
- Rust toolchain (edition `2024`, tested on `rustc 1.100+`)
- OpenSSH client (`ssh.exe`, built into Windows 11) with key-based login to your Linux host
- Optional: [Moonlight](https://moonlight-stream.org/) + [Sunshine](https://github.com/LizardByte/Sunshine) on Linux for video streaming
- Optional: [Deskflow](https://github.com/deskflow/deskflow) for mouse/keyboard sharing
- Optional: A TCP 48 kHz stereo `s16le` PCM sender on your Linux host (default port `24801`) for LAN audio streaming

### Build
```powershell
cargo build --release
```
The compiled binary is written to `target\release\deskkeep.exe`.

### Initialize Configuration
Generate a clean default config file (no personal data or paths baked in):
```powershell
.\deskkeep.exe --init-config
```
By default this writes `%APPDATA%\deskkeep\config.json`. See [`config.example.json`](config.example.json) for all fields.

### Keyboard Shortcuts
| Key | Action |
| --- | --- |
| `Tab` / `Shift+Tab` | Move focus across all controls with a visible focus ring |
| `Enter` / `Space` | Activate focused tab, mode row, button, toggle, or kill action |
| `←` / `→` (or `↓` / `↑`) | Step focused **Volume** or **Tint Opacity** slider by **`±2%`** (`Shift` = `±10%`, `Home`/`End` = min/max); switch focused tabs/sub-tabs |
| `Ctrl+1` / `Ctrl+2` / `Ctrl+3` | Jump to **Hub** / **Tasks** / **Settings** |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Cycle primary tabs |
| `F5` / `Ctrl+R` | Refresh status or process list |
| `Ctrl+F` *(Tasks)* | Focus process filter input |
| `PageUp` / `PageDown` *(Tasks)* | Previous / next process page |
| `Ctrl+S` *(Settings)* | Save & Apply connection or apps settings |
| `Esc` | Cancel armed **Kill** confirm, clear focused filter, or unfocus input |

### CLI Options
| Flag | Description |
| --- | --- |
| `--init-config` | Write a default template config file and exit |
| `--config <path>` | Load and save configuration from a custom JSON file |
| `--tab <name>` | Launch directly on `hub`, `tasks`, `settings-appearance`, `settings-connection`, or `settings-apps` |

## Architecture
| Module | Purpose |
| --- | --- |
| `src/main.rs` | App state, live polling/action threads, Hub / Tasks / Settings views, minimal footer |
| `src/config.rs` | Generic `serde_json` config schema, defaults, CLI parsing, shell quoting |
| `src/platform.rs` | Win32 borderless static subclass, DWM Mica / Acrylic / BlurBehind, SSH, Deskflow, Moonlight launchers |
| `src/audio.rs` | Live-reconfigurable stereo `VecDeque` WASAPI LAN PCM audio receiver with resampling & device-change recovery |
| `src/tasks.rs` | Remote (SSH `ps`) and Local (`tasklist`) process fetcher, filter/sort, and `SIGTERM` / `SIGKILL` / `taskkill` |
| `src/ui.rs` | Slate-blue palette, premultiplied alpha helpers, vector line icons, flat list/control widgets |

## Notes on Windows 11 Backdrops
- **Acrylic** shows and blurs whatever is directly behind the window and stays active when unfocused; **Acrylic Blur** switches between Windows's discrete native blur modes (`Off` = clear tinted glass, `Light` = `ACCENT_ENABLE_BLURBEHIND`, `Full` = `ACCENT_ENABLE_ACRYLICBLURBEHIND`).
- **Mica** (`DWMSBT_MAINWINDOW`) applies Windows 11's subtle wallpaper-only tint (it ignores windows behind it and turns flat when unfocused).
- **Solid** renders flat `#1A1C1E` (Dark) or `#F9F9FC` (Light).

## License
[MIT](LICENSE)
