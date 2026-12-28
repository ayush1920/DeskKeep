<p align="center">
  <img src="assets/deskkeep.svg" width="96" height="96" alt="DeskKeep Logo" />
</p>

# <p align="center">DeskKeep</p>
### <p align="center">Native Rust Windows Control Hub for Remote Linux Workstations</p>

<p align="center">
  <a href="https://github.com/ayush1920/DeskKeep/releases"><img src="https://img.shields.io/github/v/release/ayush1920/DeskKeep?color=4a9eff&label=DeskKeep%20Release" alt="Release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-green.svg" alt="License" /></a>
  <a href="https://github.com/ayush1920/DeskKeep"><img src="https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011%20(x64)-blue" alt="Platform" /></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Built%20with-Rust%202024-orange" alt="Rust" /></a>
</p>

---

**DeskKeep** is a lightweight, native Rust desktop utility for Windows 10/11 (`eframe` / `egui` + `glow` + `cpal` + Win32 Mica/Acrylic) that controls **any remote Linux workstation** from one crisp, borderless window — with zero hardcoded host details.

It unifies **display & Moonlight stream mode switching**, **Deskflow KVM control** (with cursor-hiding & precision-touchpad scroll relay), a **persistent-socket WASAPI LAN PCM audio receiver**, a **Remote & Local Task Manager** with real-time CPU / RAM / optional TDP power graphs, and a **JSON-driven Settings panel**.

---

## Downloads & Installers

Official Windows installers, portable executables, and source archives are published under **[Releases](https://github.com/ayush1920/DeskKeep/releases)**:

| Package | Description | Prerequisites |
| :--- | :--- | :--- |
| **[DeskKeep-Setup-v0.1.0-x64.exe](https://github.com/ayush1920/DeskKeep/releases/tag/v0.1.0)** *(Recommended)* | **Inno Setup 6** Windows installer (`lzma2/max`). Statically linked CRT binary (`VCRUNTIME140.dll` not required). Checks/enables OpenSSH Client and offers optional one-click **Deskflow** & **Moonlight** installation via `winget`. | Windows 10 / 11 (x64) |
| **`DeskKeep-v0.1.0-win-x64-portable.exe`** | Standalone single-file portable executable with static CRT. Zero installation required. | Windows 10 / 11 (x64) |
| **`DeskKeep-v0.1.0-source.tar.gz`** / **`.zip`** | Complete source code archive for `v0.1.0`. | Rust toolchain (if building from source) |
| **`SHA256SUMS.txt`** | SHA-256 verification checksums for every release asset. | — |

### Installer Features (Inno Setup 6)
- **Zero External Runtime Required:** Built with `+crt-static` so `deskkeep.exe` runs out-of-the-box on clean Windows 10/11 systems without needing a separate VC++ Redistributable.
- **Automated Dependency Handling:** Verifies Windows OpenSSH Client (`ssh.exe`) and offers optional tasks during setup to automatically install **Deskflow** (KVM sharing) and **Moonlight** (video streaming) via `winget`.
- **Clean Per-User or All-Users Install:** Defaults to per-user (`PrivilegesRequired=lowest`) with an optional admin elevation prompt (`PrivilegesRequiredOverridesAllowed=dialog`).
- **Windows Integration:** Registers `App Paths\deskkeep.exe`, `Applications\deskkeep.exe\DefaultIcon`, Start Menu shortcut, optional Desktop shortcut, and optional launch-after-install checkbox.
- **Clean Uninstall:** Removes installed files, shortcuts, and registry entries cleanly via Windows Installed Apps.

---

## Key Capabilities

### 1. Control Panel (`Hub`)
- **Mode Switcher:** One-click switching between `Control HDMI Only`, `Stream High-Res + HDMI On`, `Stream High-Res Only`, and `Stop Video Stream`.
- **Live Remote Audio Control:** Real-time volume slider (`←`/`→` stepping) and mute toggle, plus remote audio output switcher.
- **Deskflow KVM Control:** Start/stop `deskflow-core.exe` hidden in the background (`CREATE_NO_WINDOW`), bound to a **Kill-on-Close Job Object** so it exits automatically with DeskKeep. Choose screen edge (`Left` / `Top` / `Right`).
- **Built-in KVM Shield (`src/kvm_shield.rs`):** Works around Deskflow 1.27.0's `WS_EX_TRANSPARENT` capture window by hiding the parked Windows cursor and relaying Precision Touchpad scroll deltas (`0.5×` scaled for Linux with fractional remainder carry).
- **Windows-Style HDMI Resolution Selector:** Base resolution dropdown (`Native`, `1080p`, `720p`, etc.) paired with a snapping scale slider — including an exact **`1080p` (`--scale-from 1920x1080`)** preset on sub-1080p 16:9 TVs/panels to eliminate HDMI overscan. Includes contextual **`Apply`** / **`Keep`** / **`Revert`** 15-second countdown bar and automatic resolution sync on startup, change, and every 5 minutes.
- **Laptop Panel Backlight Toggle:** `Auto` / `On` / `Off` mode with physical backlight (`bl_power` + `brightness`) awareness.
- **Custom Remote App Launchers:** Configurable buttons (e.g., Terminal, Browser) executed over SSH.
- **Live Telemetry Band:** Displays active display mode, live SSH RTT latency, audio sink/volume, and KVM status.

### 2. Process Manager (`Tasks`)
- **Remote & Local Views:** Switch seamlessly between **Remote** (Linux over SSH via `/proc/<pid>/stat` instantaneous deltas, `free`, `/proc/loadavg`) and **Local** (Windows native `pdh.dll` / `ToolHelp` / `taskkill`).
- **Split Real-Time Graphs:** Side-by-side **CPU** and **RAM** 60-second history graphs with labeled Y-axes, updated strictly when new data arrives (no jittery phantom scrolling).
- **Optional TDP / Power Monitor:** Disabled by default (`show_tdp_monitor: false`). Enable via **Settings → Appearance** toggle to display a dedicated 60-second power-draw row (Linux **Intel RAPL** with `CPU+DRAM` fallback; Windows **PDH / `nvidia-smi` / Battery discharge**).
- **Virtualized Smooth Scrolling:** Zero pagination — smooth slim floating overlay scrollbar.
- **Filter, Scope, Sort & Safe Kill:** Live `Filter / PID...` search, `Apps` / `Tree` / `Rel` scope toggle, `CPU` / `MEM` / `PID` sorting, and 2-click inline kill confirmation (`Kill` → `Stop` / `Force`).
- **Adaptive Latest-Wins Polling (`src/poller.rs`):** Snapping poll interval slider (`RT` 0.1s, `1s`, `3s`, `5s`, `10s`, `30s`, `1m`) with React `useEffect`-style single-slot coalescing (never queues stale polls) and automatic latency backoff (`ewma_rtt × 1.25`). Process list refresh is capped to ≥ 1s even in `RT` mode.

### 3. Settings Panel (`Settings`)
- **Appearance:** `Dark` / `Light` theme, `Acrylic` / `Mica` / `Solid` material, **Acrylic Blur** (`Off` / `Light` / `Full`), live **Tint Opacity** (`20%–95%`), **Always on Top**, **LAN Audio Receiver**, **TDP Monitor** toggle, **Poll Interval** snapping slider, and config Open / Reset.
- **Connection:** Hub Title, SSH Host (`user@host`), SSH Key Path, Display & Xauthority, TCP Audio Port, Sunshine API URL & credentials, plus **Test SSH**.
- **Apps & KVM:** Deskflow binary/config paths, Local/Remote screen names, Moonlight launch script, remote helper scripts, HDMI/Internal output names, Native/Alt modes, and custom launcher buttons.

### 4. Native Borderless Windows 11 UI
- Custom frameless window (`568×626` minimum) with native DWM rounded corners, drag-anywhere titlebar, **Minimize / Close** only (zero default Windows `− □ ✕` chrome), custom mascot app icon, and scrollbar-free **Hub** & **Settings** tabs.

---

## How Everything Connects

```mermaid
flowchart LR
    subgraph WIN["Windows 10/11 PC (DeskKeep)"]
        UI["DeskKeep UI\n(eframe / egui + Win32)"]
        POL["LatestWinsPoller\n(adaptive, zero queue)"]
        SSH["Persistent SSH Session\n(ssh.exe -T sh)"]
        AUD["WASAPI Audio Receiver\n(cpal + TCP keepalive)"]
        SHD["KvmShield\n(cursor hide + 0.5x scroll)"]
        DFW["deskflow-core.exe\n(hidden, Job Object)"]
        ML["Moonlight Client\n(optional video stream)"]
    end

    subgraph LIN["Remote Linux Workstation"]
        SSHD["OpenSSH Server (TCP 22)"]
        X11["Xorg / xrandr / Backlight"]
        PROC["/proc, ps, free, RAPL"]
        PCM["TCP s16le PCM Sender\n(default TCP 24801)"]
        DFC["deskflow-core client\n(TCP 24800)"]
        SUN["Sunshine Host\n(HTTPS 47990 + stream)"]
    end

    UI --> POL --> SSH <-->|"Key-based SSH\n(framed subshells)"| SSHD
    SSHD --> X11
    SSHD --> PROC
    AUD <-->|"Persistent TCP\n48kHz stereo s16le"| PCM
    UI --> DFW <-->|"KVM events"| DFC
    SHD -.->|"WM_SETCURSOR /\nSendInput relay"| DFW
    UI --> ML <-->|"Video / Input"| SUN
```

---

## Documentation

| Document | Contents |
| :--- | :--- |
| **[docs/CONFIGURATION.md](docs/CONFIGURATION.md)** | Complete field-by-field reference for every setting in `config.json` (`connection`, `paths`, `modes`, `launchers`, appearance & polling options), defaults, valid ranges, and examples. |
| **[docs/ARCHITECTURE_AND_CONNECTIONS.md](docs/ARCHITECTURE_AND_CONNECTIONS.md)** | Deep dive into how DeskKeep connects and communicates: persistent SSH shell framing, adaptive latest-wins poller, persistent TCP audio socket, Deskflow KVM + `kvm_shield` + Job Object, HDMI/xrandr scaling, and TDP/power telemetry. |
| **[docs/DEPENDENCIES_AND_SOFTWARE.md](docs/DEPENDENCIES_AND_SOFTWARE.md)** | Every Rust crate, Windows API/DLL, external software tool (OpenSSH, Deskflow, Moonlight, Sunshine, Linux tools), network ports, and how the Inno Setup installer handles each dependency. |

---

## Quick Start

### 1. Initialize Config (Optional)
DeskKeep automatically creates `%APPDATA%\deskkeep\config.json` on first launch, or you can generate it manually:
```powershell
deskkeep.exe --init-config
```
See [`config.example.json`](config.example.json) for a clean template.

### 2. CLI Options
| Flag | Description |
| :--- | :--- |
| `--init-config` | Write a default template config file and exit |
| `--config <path>` | Load and save configuration from a custom JSON file |
| `--tab <name>` | Launch directly on `hub`, `tasks`, `settings-appearance`, `settings-connection`, or `settings-apps` |

### 3. Keyboard Shortcuts
| Key | Action |
| :--- | :--- |
| `Tab` / `Shift+Tab` | Move focus across controls with a visible focus ring |
| `Enter` / `Space` | Activate focused tab, mode row, button, toggle, or kill action |
| `←` / `→` (or `↓` / `↑`) | Step focused **Volume**, **Tint Opacity**, or **Slider** (`Shift` = larger step, `Home`/`End` = min/max) |
| `Ctrl+1` / `Ctrl+2` / `Ctrl+3` | Jump to **Hub** / **Tasks** / **Settings** |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Cycle primary tabs |
| `F5` / `Ctrl+R` | Refresh status or process list |
| `Ctrl+F` *(Tasks)* | Focus process filter input |
| `Ctrl+S` *(Settings)* | Save & Apply connection or apps settings |
| `Esc` | Cancel armed **Kill** confirm, clear focused filter, or unfocus input |

> [!TIP]
> **Windows UIPI note for Admin apps:** If you frequently focus elevated (Administrator) windows on Windows, run DeskKeep as Administrator (e.g., via Start Menu shortcut properties → *Run as administrator*) so Deskflow's low-level mouse hook and `KvmShield` can cross cleanly even while an Admin app is active.

---

## Building from Source

### Prerequisites
- Windows 10 / 11 (x64)
- [Rust toolchain](https://rustup.rs/) (edition `2024`, MSVC target `x86_64-pc-windows-msvc`)
- Windows 10/11 SDK (`rc.exe`, used by `build.rs` to embed `assets/deskkeep.ico`)
- [Inno Setup 6](https://jrsoftware.org/isdl.php) (optional, only for building the setup installer)

### Build Self-Contained Release Binary
```powershell
$env:RUSTFLAGS = "-C target-feature=+crt-static"
cargo build --release
```
Output: `target\release\deskkeep.exe` (statically linked CRT — zero external `VCRUNTIME140.dll` dependency).

### Run Test Suite
```powershell
cargo test
```

### Build Windows Installer (Inno Setup 6)
```powershell
& "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" /DMyAppVersion=0.1.0 installer\DeskKeep_Setup.iss
```
Output: `installer\Output\DeskKeep-Setup-v0.1.0-x64.exe`.

---

## License

Distributed under the MIT License. See [LICENSE](LICENSE) for details.
