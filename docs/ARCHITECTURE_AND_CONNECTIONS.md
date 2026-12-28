# Architecture & Connection Details

This document explains how **DeskKeep** connects to a remote Linux workstation, keeps latency low without piling up background work, streams audio, shares mouse/keyboard input cleanly, and manages remote displays and telemetry.

---

## 1. High-Level Module Map

| File | Responsibility |
| :--- | :--- |
| `src/main.rs` | Application state, UI layout (`Hub`, `Tasks`, `Settings`), icon loading, HDMI resolution confirmation countdown, and shutdown cleanup (`Drop` stops Deskflow). |
| `src/config.rs` | `serde_json` schema (`AppConfig`), sanitization rules, CLI parsing (`--init-config`, `--config`, `--tab`), and safe shell quoting (`shell_quote`). |
| `src/ssh_session.rs` | Single persistent `ssh.exe -T sh` shell session with framed subshells and completion markers. |
| `src/poller.rs` | React `useEffect`-style **latest-wins** async poller with adaptive RTT backoff and zero request queue. |
| `src/audio.rs` | Native Rust WASAPI (`cpal`) LAN PCM receiver over a single persistent TCP socket with kernel keepalive. |
| `src/kvm_shield.rs` | Background Win32 cursor-hiding & Precision Touchpad scroll-relay shield for Deskflow 1.27.0 (`0.5×` Linux scroll scaling). |
| `src/platform.rs` | Win32 borderless window subclass, DWM Mica/Acrylic/BlurBehind, Kill-on-Close Job Object, Deskflow config generator & launcher, Moonlight launcher. |
| `src/panel.rs` | Remote `xrandr` display state detection, Windows-style base + scale preset math (including Native `1080p` `--scale-from`), and laptop panel backlight control. |
| `src/tasks.rs` | Remote (Linux SSH `/proc`) and Local (Windows PDH/ToolHelp/Battery) process list, instantaneous CPU% deltas, TDP/power sampling, sorting, filtering, and kill commands. |
| `src/ui.rs` | Theme palette (Dark/Light), premultiplied alpha helpers, custom vector icons, snapping slider, styled opaque dropdown, toggle switch, and virtualized slim scrollbar. |
| `build.rs` | Compiles `assets/deskkeep.ico` into the Windows executable resource (`ID 1`) via Windows SDK `rc.exe`. |

---

## 2. Persistent SSH Shell (`src/ssh_session.rs`)

Instead of spawning a new `ssh.exe` TCP/TLS handshake for every button click or poll tick, DeskKeep maintains **one persistent interactive-free shell**:

```text
ssh -T -o BatchMode=yes -o ConnectTimeout=3 -o ServerAliveInterval=5 -o ServerAliveCountMax=2 -o TCPKeepAlive=yes <user@host> sh
```

- **Hidden execution:** Spawned with `CREATE_NO_WINDOW` (`0x0800_0000`) so zero console windows flash.
- **Subshell framing:** Every command is wrapped in a subshell with a unique monotonic marker:
  ```sh
  (
  <command>
  )
  printf '\n__DL_END_<req_id>__:%d\n' "$?"
  ```
  Running inside `(...)` prevents `cd`, shell variables, or `exit` inside one command from corrupting the persistent session.
- **Timeout & auto-reconnect:** Commands default to a `6s` timeout. If the pipe breaks or `ssh_host` / `ssh_key_path` changes, the session is torn down and transparently respawned on the next call.
- **Authentication:** Always `BatchMode=yes` — DeskKeep never stores SSH passwords or bypasses interactive authentication.

---

## 3. Adaptive Latest-Wins Poller (`src/poller.rs`)

Traditional interval timers queue up requests when a network link slows down. DeskKeep uses a **single-slot latest-wins poller** modeled on React's `useEffect` cleanup behavior:

1. **Zero queue:** While a request is executing on the worker thread, new poll triggers **overwrite** the single pending slot and discard all intermediate triggers (`coalesced_discarded`).
2. **Stale-result invalidation:** Calling `invalidate()` (for example, when switching `Remote` ↔ `Local` or changing SSH host) bumps an epoch counter. Any in-flight result from the old epoch is **dropped on arrival** (`stale_results_discarded`).
3. **Adaptive latency backoff:**
   ```text
   effective_interval_ms = clamp(max(base_interval_ms, ceil(ewma_rtt_ms * 1.25)), 100ms, 10_000ms)
   ```
   When SSH RTT is fast, `RT` polls every `100 ms`. When RTT spikes, polling automatically stretches to stay ahead of saturation.
4. **Graph vs. Process List cadence:** In `RT` mode, the lightweight CPU/RAM/TDP graphs update at the full poll cadence, while the full process list refreshes at most once per `1000 ms` (`MIN_TASK_LIST_MS`) to keep CPU and UI rendering crisp.

---

## 4. Persistent TCP LAN Audio Receiver (`src/audio.rs`)

DeskKeep plays low-latency uncompressed audio sent from Linux over a single persistent TCP socket:

- **Wire format:** Raw interleaved little-endian **16-bit signed stereo PCM (`s16le`) at 48 kHz** (4 bytes per frame), default port **`24801`**.
- **Partial-frame safety:** `decode_pcm_s16le_stereo()` carries any trailing `0..3` bytes across TCP chunk boundaries so frames never become misaligned or emit static.
- **Persistent socket keepalive:** `configure_persistent_audio_socket()` enables Windows `SO_KEEPALIVE` + `SIO_KEEPALIVE_VALS` (`WSAIoctl`) so silence or read timeouts never tear down the TCP connection while still detecting a dead peer.
- **Output:** Played via `cpal` → Windows **WASAPI** using a shared `VecDeque<(f32, f32)>` ring buffer with resampling and automatic recovery if you switch headphones/speakers.

---

## 5. Deskflow KVM, Background Lifecycle & `KvmShield` (`src/platform.rs`, `src/kvm_shield.rs`)

### Hidden Process & Kill-on-Close Job Object
- When DeskKeep starts `deskflow-core.exe`, it creates a Windows Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and assigns the child process handle to it.
- Spawned with `CREATE_NO_WINDOW` so zero terminal window is visible.
- `Drop for RemoteHubApp` also invokes `stop_deskflow()`, ensuring even externally launched `deskflow-core.exe` processes shut down when DeskKeep closes.

### Inverted `win32KeepForeground` Configuration
- In Deskflow `1.27.0` on Windows, `win32KeepForeground` is read from **`[server]` in `deskflow-server.conf`** (not `server-layout.conf`) and has **inverted semantics**:
  - `win32KeepForeground=true` (default) → does **not** grab the foreground capture window.
  - `win32KeepForeground=false` → **grabs** the foreground capture window (`DeskflowDesk`).
- `upsert_ini_key()` in `src/platform.rs` automatically ensures `win32KeepForeground=false` is persisted in `deskflow-server.conf`.

### Why `KvmShield` Exists
Even with `DeskflowDesk` holding foreground focus, Deskflow `1.27.0` marks that 1×1 px capture window with `WS_EX_TRANSPARENT`. On Windows Precision Touchpads, scroll events bypass `WH_MOUSE_LL` and go straight to `WindowFromPoint`, which falls through `DeskflowDesk` to the Windows app underneath — leaving a ghost cursor visible and stealing scroll events.

`KvmShield` runs on a dedicated background thread and activates **only** when `GetForegroundWindow()` has class `DeskflowDesk`:
1. Displays a `128×128` `alpha=1` layered window (`WS_EX_NOACTIVATE`, **no** `WS_EX_TRANSPARENT`) centered on the cursor.
2. Returns `SetCursor(NULL)` on `WM_SETCURSOR` so the parked Windows cursor disappears completely.
3. Follows cursor recentering automatically (`cursor_outside_comfort_zone`).
4. Captures `WM_MOUSEWHEEL` / `WM_MOUSEHWHEEL`, applies **`LINUX_SCROLL_SCALE = 0.5`** with fractional remainder carry (`rem_y`, `rem_x`, so tiny touchpad deltas are never lost), and re-injects via `SendInput` tagged with `SHIELD_TAG = 0x4453_4B50` (loop guard) so Deskflow forwards smooth half-speed scrolling to Linux.

> [!NOTE]
> Because Windows UIPI blocks `Medium`-integrity `WH_MOUSE_LL` hooks over `High`-integrity (Admin) windows, running DeskKeep as Administrator allows seamless cursor crossing even when an elevated app is focused.

---

## 6. Display Scaling & HDMI Overscan Fix (`src/panel.rs`)

- **Dynamic Mode Detection:** DeskKeep queries `xrandr --current` on startup, after any resolution change, and periodically every 5 minutes (`RES_SYNC_INTERVAL_SECS = 300`).
- **Base + Scale Slider:** Select a base mode from the styled opaque dropdown (`Native`, `1080p`, `720p`, etc.) and drag the snapping slider across `1×`, `1.25×`, `1.5×`, `2×`.
- **Exact `1080p` Preset on Sub-1080p 16:9 Displays:** Many HD-Ready TVs report a preferred native mode of `1366×768` and physically overscan (crop ~5% of edges) when fed a native `1920×1080` HDMI signal. On sub-1080p 16:9 bases (like `1366×768`), DeskKeep automatically inserts a **`1080p` (`1920×1080`)** stop on the slider that sends:
  ```sh
  xrandr --output HDMI-1 --auto --transform none --scale-from 1920x1080
  ```
  This renders a sharp `1920×1080` desktop framebuffer and GPU-downscales it into the TV's native `1366×768` signal with zero cropping.
- **Contextual Confirmation:** Changing resolution shows an inline **`Apply`** button. Once applied, it switches to **`Keep`** / **`Revert`** with a 15-second countdown (`RES_CONFIRM_SECS = 15`), automatically reverting if you don't confirm.

---

## 7. CPU, RAM & TDP / Power Telemetry (`src/tasks.rs`)

| Platform | CPU% | RAM | TDP / Power (Optional) |
| :--- | :--- | :--- | :--- |
| **Remote (Linux)** | Instantaneous `/proc/<pid>/stat` tick deltas (matches `top`) | `/proc/meminfo` / `free` | **Intel RAPL** (`/sys/class/powercap/intel-rapl:*`) delta over monotonic `/proc/uptime`; falls back to `CPU + DRAM` when `psys < package-0`. |
| **Local (Windows)** | Native `pdh.dll` / Win32 process counters | Native Windows memory status | Combined `CPU + GPU` via `pdh.dll` + cached `nvidia-smi` (or `SystemBatteryState` discharge rate on laptops without discrete readings). |

On Linux kernels that restrict RAPL energy counters to `root` (`0400`), DeskKeep surfaces the exact path so the user can grant read access to their group via `systemd-tmpfiles` (never bypassing `sudo`).
