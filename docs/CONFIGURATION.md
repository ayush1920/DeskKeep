# Configuration Reference (`config.json`)

By default, DeskKeep stores its configuration at:

```text
%APPDATA%\deskkeep\config.json
```

You can generate a clean template at any time with:

```powershell
deskkeep.exe --init-config
```

Or pass a custom file path with `--config <path>`. Missing fields automatically fall back to safe defaults (`#[serde(default)]`), and `AppConfig::sanitize()` clamps out-of-range values on load.

---

## 1. Top-Level Fields

| Field | Type | Default | Valid Values / Range | Description |
| :--- | :--- | :--- | :--- | :--- |
| `app_title` | `string` | `"DeskKeep"` | Non-empty string | Window title shown in the custom titlebar and taskbar. Blank values revert to `"DeskKeep"`. |
| `theme_dark` | `bool` | `true` | `true` / `false` | `true` = Dark theme; `false` = Light theme. |
| `backdrop` | `string` | `"Mica"` | `"Acrylic"`, `"Mica"`, `"Solid"` | Windows 11 DWM backdrop material. **Acrylic** blurs windows directly behind DeskKeep; **Mica** tints from the desktop wallpaper; **Solid** uses a flat opaque surface. |
| `acrylic_blur` | `string` | `"Light"` | `"Off"`, `"Light"`, `"Full"` | Native Windows blur level when `backdrop` is `"Acrylic"`. `Off` = clear tinted glass, `Light` = `ACCENT_ENABLE_BLURBEHIND`, `Full` = `ACCENT_ENABLE_ACRYLICBLURBEHIND`. |
| `tint_opacity` | `u8` | `44` | `20`–`95` | Tint opacity percentage layered over `Mica` / `Acrylic`. Clamped automatically to `20..=95`. |
| `always_on_top` | `bool` | `false` | `true` / `false` | Keeps DeskKeep floating above other windows via `HWND_TOPMOST`. |
| `poll_interval_secs` | `u64` | `3` | `1`, `3`, `5`, `10`, `30`, `60` | Legacy/summary polling interval in seconds. Automatically kept in sync with `poll_interval_ms`. |
| `poll_interval_ms` | `u64` | `3000` | `100`, `1000`, `3000`, `5000`, `10000`, `30000`, `60000` | Exact polling cadence in milliseconds (`100` = `RT` / 0.1s Realtime). When `0` (legacy configs), derived from `poll_interval_secs * 1000`. |
| `lan_audio_enabled` | `bool` | `true` | `true` / `false` | Enables or pauses the persistent TCP LAN PCM audio receiver (`cpal` / WASAPI). |
| `show_tdp_monitor` | `bool` | `false` | `true` / `false` | Shows the optional 60-second **TDP / Power** (Watts) graph row in the **Tasks** tab. Disabled by default. |
| `kvm_edge` | `string` | `"Right"` | `"Left"`, `"Top"`, `"Right"` | Which edge of your Windows screen transitions the Deskflow KVM cursor onto the Linux workstation (Linux direction is automatically inverted). |
| `panel_mode` | `string` | `"Auto"` | `"Auto"`, `"On"`, `"Off"` | Desired state for the remote laptop's internal display panel (`Auto` turns it off when HDMI is connected; `On` keeps it lit; `Off` forces it off/blanked). |

---

## 2. `connection` Object

Defines how DeskKeep connects to the remote Linux workstation over SSH, audio TCP, and (optionally) Sunshine.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `ssh_host` | `string` | `"user@192.168.1.100"` | SSH target in `user@host` (or SSH config alias) format. Also parsed by `host_only()` to derive the IP/hostname for the LAN audio TCP socket. |
| `ssh_key_path` | `string` | Auto (`~/.ssh/id_ed25519` if it exists, else `""`) | Path to a private SSH key passed to `ssh -i`. Leave blank to use the default OpenSSH key or `ssh-agent`. |
| `display` | `string` | `":0"` | Remote X11 `DISPLAY` environment variable exported for `xrandr` and GUI app launchers. |
| `xauthority` | `string` | `""` | Remote `XAUTHORITY` file path. When empty, DeskKeep expands `"$HOME/.Xauthority"` on the remote host. |
| `audio_port` | `u16` | `24801` | TCP port on the remote Linux host serving raw 48 kHz stereo `s16le` PCM audio. `0` falls back to `24801`. |
| `sunshine_api_url` | `string` | `"https://localhost:47990"` | Optional Sunshine HTTPS API endpoint for advanced stream integration. |
| `sunshine_user` | `string` | `""` | Optional Sunshine API username. |
| `sunshine_pass` | `string` | `""` | Optional Sunshine API password. Stored locally in your `%APPDATA%` config only — never commit this file. |

---

## 3. `paths` Object

Defines local Windows tool paths, Deskflow configuration, remote Linux helper scripts, and display output identifiers.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `deskflow_core_exe` | `string` | `"C:\\Program Files\\Deskflow\\deskflow-core.exe"` | Path to the Deskflow core binary on Windows. Spawned hidden with `CREATE_NO_WINDOW` and attached to a Kill-on-Close Job Object. |
| `deskflow_config_dir` | `string` | `"<HOME>\\.deskflow"` | Directory containing `deskflow-server.conf` and `server-layout.conf`. DeskKeep updates `win32KeepForeground=false` under `[server]` in `deskflow-server.conf` and writes screen edge links into `server-layout.conf`. |
| `deskflow_local_name` | `string` | `%COMPUTERNAME%` (fallback `"Windows-PC"`) | Screen name of the Windows host in Deskflow's server layout. |
| `deskflow_remote_name` | `string` | `"linux-host"` | Screen name of the remote Linux client in Deskflow's server layout. |
| `moonlight_launch_script` | `string` | `"<HOME>\\.moonlight\\Launch-Remote.ps1"` | Optional PowerShell script invoked when launching Moonlight streaming profiles from **Hub**. |
| `remote_stop_script` | `string` | `"/usr/local/bin/sunshine-virt-stop.sh"` | Remote Linux script executed when clicking **Stop Video Stream** to tear down virtual displays/streams cleanly. |
| `remote_toggle_audio_script` | `string` | `"/usr/local/bin/toggle-audio-output.sh"` | Remote Linux script executed when switching audio output sinks (e.g., speakers vs. HDMI vs. LAN PCM). |
| `remote_toggle_screen_cmd` | `string` | `"sudo /usr/local/bin/toggle-screen"` | Remote command executed when toggling the physical screen backlight/power state. |
| `remote_set_dpi_script` | `string` | `"/usr/local/bin/set-dpi.sh"` | Optional remote script to adjust X11/XFCE DPI when switching between scaled display modes. |
| `hdmi_output` | `string` | `"HDMI-1"` | `xrandr` output name of the external HDMI monitor/TV on the Linux host. |
| `internal_output` | `string` | `"eDP-1"` | `xrandr` output name of the built-in laptop panel on the Linux host. |
| `native_mode` | `string` | `""` | Preferred HDMI resolution (e.g., `"1366x768"` or `"1920x1080"`). Empty or `"auto"` dynamically detects the preferred (`+`) mode from `xrandr --current`. |
| `native_label` | `string` | `""` | Optional custom label for the native mode. Empty auto-formats (e.g., `"1366x768"` → `"Native (768p)"`, `"3840x2160"` → `"Native (4K)"`). |
| `alt_mode` | `string` | `"1920x1080"` | Alternate HDMI resolution preset. |
| `alt_label` | `string` | `"1080p"` | Display label for the alternate HDMI preset. |

---

## 4. `modes` Object

Labels displayed in the **Hub** mode switcher for your Moonlight streaming profiles.

| Field | Type | Default | Description |
| :--- | :--- | :--- | :--- |
| `profile_hdmi_highres` | `string` | `"1. High-Res + HDMI On"` | Label for the combined streaming + local HDMI active mode. |
| `profile_virtual_only` | `string` | `"2. High-Res Only (HDMI Off)"` | Label for the headless/virtual-display streaming mode with HDMI turned off. |

---

## 5. `launchers` Array

List of quick-launch app buttons rendered on the **Hub** tab. Each entry is executed detached on the remote Linux host with `DISPLAY`, `XAUTHORITY`, and `XDG_RUNTIME_DIR` exported.

| Field | Type | Example | Description |
| :--- | :--- | :--- | :--- |
| `name` | `string` | `"Terminal"` | Button text shown in **Hub**. |
| `command` | `string` | `"xfce4-terminal"` | Remote shell command to launch when clicked. |

DeskKeep ensures at least 2 launcher slots exist when sanitizing config so the **Settings → Apps & KVM** editor always renders clean rows.

---

## 6. Example `config.json`

See [`config.example.json`](../config.example.json) at the repository root for a ready-to-edit template containing zero personal credentials or machine-specific paths.
