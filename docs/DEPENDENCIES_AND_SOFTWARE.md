# Dependencies & Software Stack

DeskKeep is intentionally built with a small, native dependency footprint. This document lists every Rust crate, Windows system API/DLL, external tool, and network port involved — plus how the Windows installer handles each one.

---

## 1. Windows Installer Dependency Handling (Inno Setup 6)

The official installer **`DeskKeep-Setup-v0.1.0-x64.exe`** is built with **Inno Setup 6** (the same installer toolchain used by **AgVerse**):

- **Compression:** `lzma2/max` with `SolidCompression=yes` and `WizardStyle=modern`.
- **Static CRT (`+crt-static`):** `deskkeep.exe` is compiled with `RUSTFLAGS="-C target-feature=+crt-static"` so it does **not** depend on `VCRUNTIME140.dll`. Zero VC++ Redistributable download or installation is required.
- **OpenSSH Client (`ssh.exe`):** Built into Windows 10/11. The installer checks for `ssh.exe` in `System32\OpenSSH` / `PATH` and, if missing, offers an optional step to install the Windows capability (`OpenSSH.Client~~~~0.0.1.0`) via PowerShell/DISM.
- **Deskflow (Optional):** Provided as a selectable setup task (*"Install Deskflow (KVM mouse/keyboard sharing) via winget"*). Automatically detects whether `deskflow-core.exe` is already installed and skips reinstalling if present.
- **Moonlight (Optional):** Provided as a selectable setup task (*"Install Moonlight (remote video streaming client) via winget"*). Automatically detects whether Moonlight is already installed and skips if present.
- **Registry & Shortcuts:** Registers `App Paths\deskkeep.exe`, `Applications\deskkeep.exe\DefaultIcon`, Start Menu shortcut, and optional Desktop shortcut using the embedded mascot icon (`assets/deskkeep.ico`).

---

## 2. Rust Crates (`Cargo.toml`)

| Crate | Version | Purpose |
| :--- | :--- | :--- |
| `eframe` | `0.31` (`glow`, `default_fonts`) | Native cross-platform windowing & OpenGL renderer |
| `egui` | `0.31` | Immediate-mode UI widgets, graphs, and layout |
| `cpal` | `0.15` | Low-level WASAPI audio output for LAN PCM streaming |
| `serde` | `1.0` (`derive`) | Serialization / deserialization for `config.json` |
| `serde_json` | `1.0` | JSON config parser and pretty writer |
| `raw-window-handle` | `0.6` | Extracts the native Win32 `HWND` for DWM/subclassing |
| `windows-sys` | `0.59` | Lightweight bindings for Win32 APIs (DWM, GDI, WinSock, Security, ToolHelp, JobObjects, LibraryLoader, ProcessStatus, SystemInformation, Threading, Controls, KeyboardAndMouse, Shell, WindowsAndMessaging) |

---

## 3. Windows System Libraries (Built into Windows 10/11)

All linked dynamically from `System32` (always present on Windows 10/11 — no external DLLs shipped):

- `KERNEL32.dll`, `ntdll.dll`, `USER32.dll`, `GDI32.dll`, `ADVAPI32.dll`, `shell32.dll`, `shlwapi.dll`, `ole32.dll`, `oleaut32.dll`, `comctl32.dll`, `imm32.dll`, `uxtheme.dll`
- `dwmapi.dll` — Windows 11 Mica, Acrylic, rounded corners, dark titlebar attribute
- `OPENGL32.dll` — Hardware-accelerated `glow` rendering backend
- `WS2_32.dll` — TCP socket & `SIO_KEEPALIVE_VALS` (`WSAIoctl`) for persistent LAN audio
- `pdh.dll` — Native Windows performance counters for Local CPU & telemetry
- `POWRPROF.dll` — `SystemBatteryState` power/discharge telemetry
- `bcryptprimitives.dll` — Rust standard library CSPRNG

Build-time tool:
- **Windows SDK `rc.exe`** (`10.0.x`) — Called by `build.rs` to embed `assets/deskkeep.ico` as PE resource ID `1`.

---

## 4. External Software & Network Ports

| Software | Side | Required? | Default Port | Purpose |
| :--- | :--- | :--- | :--- | :--- |
| **OpenSSH Client (`ssh.exe`)** | Windows | **Yes** (for Remote features) | TCP `22` | Persistent SSH control channel, display switching, remote stats, app launching |
| **OpenSSH Server (`sshd`)** | Linux | **Yes** (for Remote features) | TCP `22` | Accepts key-based `BatchMode=yes` connections from DeskKeep |
| **Deskflow** (`deskflow-core`) | Both | Optional | TCP `24800` | Mouse & keyboard sharing (KVM). Managed hidden in the background by DeskKeep |
| **Moonlight** | Windows | Optional | — | Hardware-accelerated low-latency video streaming client |
| **Sunshine** | Linux | Optional | HTTPS `47990` (+ stream ports) | Video streaming host paired with Moonlight |
| **LAN PCM Sender** | Linux | Optional | TCP `24801` | Streams raw 48 kHz stereo `s16le` PCM over TCP to DeskKeep's WASAPI receiver |
| **`xrandr` / Xorg** | Linux | Optional (display controls) | — | Queries active/preferred modes and switches resolution, scaling, or panel state |
| **Intel RAPL** (`/sys/class/powercap`) | Linux | Optional (TDP graph) | — | Hardware CPU/DRAM/package energy counters in microjoules |
| **`nvidia-smi`** | Windows | Optional (TDP graph) | — | Optional discrete GPU power draw reading for Local TDP graph |

---

## 5. Comparing Installer Strategy with AgVerse

DeskKeep intentionally mirrors **[AgVerse](https://github.com/ayush1920/AgVerse)**'s proven Windows release pipeline:

| Aspect | AgVerse | DeskKeep |
| :--- | :--- | :--- |
| **Installer Engine** | Inno Setup 6 (`ISCC.exe`) | Inno Setup 6 (`ISCC.exe`) |
| **Compression** | `lzma2/max`, `SolidCompression=yes` | `lzma2/max`, `SolidCompression=yes` |
| **Wizard & Privileges** | `WizardStyle=modern`, `PrivilegesRequired=lowest` + dialog override | `WizardStyle=modern`, `PrivilegesRequired=lowest` + dialog override |
| **Runtime Independence** | .NET self-contained publish (`~50 MB`) | Native Rust `+crt-static` (`~3–4 MB`, zero VC++ runtime needed) |
| **Dependency Handling** | Bundles .NET runtime directly | Statically links CRT; checks/enables OpenSSH & offers optional `winget` installs for Deskflow & Moonlight |
| **CI/CD Automation** | `.github/workflows/release.yml` on `v*` tags | `.github/workflows/release.yml` on `v*` tags |
| **Release Assets** | Setup installers + portable executables | Setup installer + portable executable + source `.tar.gz`/`.zip` + `SHA256SUMS.txt` |
