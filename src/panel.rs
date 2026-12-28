use crate::config::{AppConfig, shell_quote};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum PanelMode {
    Auto,
    On,
    Off,
}

impl Default for PanelMode {
    fn default() -> Self {
        Self::Auto
    }
}

impl PanelMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::On => "On",
            Self::Off => "Off",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::On => "on",
            Self::Off => "off",
        }
    }

    pub fn all() -> [Self; 3] {
        [Self::Auto, Self::On, Self::Off]
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScreenTarget {
    HdmiNative,
    HdmiAlt,
    StreamHdmiOn,
    StreamVirtualOnly,
    LaptopOnly,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PanelPlan {
    pub want_lit: bool,
    pub want_xrandr_on: bool,
    pub keep_primary_when_off: bool,
    pub right_of_output: Option<String>,
}

/// Computes the exact panel state for any combination of user preference,
/// HDMI hotplug state, and active screen mode.
#[cfg_attr(not(test), allow(dead_code))]
pub fn resolve_panel_plan(
    mode: PanelMode,
    hdmi_connected: bool,
    target: ScreenTarget,
    hdmi_out: &str,
    virtual_out: &str,
) -> PanelPlan {
    let want_lit = match mode {
        PanelMode::Auto => !hdmi_connected,
        PanelMode::On => true,
        PanelMode::Off => false,
    };

    match target {
        ScreenTarget::LaptopOnly => PanelPlan {
            want_lit,
            want_xrandr_on: true, // Never drop the sole CRTC on Xorg; blank backlight instead
            keep_primary_when_off: !want_lit,
            right_of_output: None,
        },
        ScreenTarget::StreamVirtualOnly => PanelPlan {
            want_lit,
            want_xrandr_on: want_lit,
            keep_primary_when_off: false,
            right_of_output: if want_lit {
                Some(virtual_out.to_string())
            } else {
                None
            },
        },
        ScreenTarget::HdmiNative | ScreenTarget::HdmiAlt | ScreenTarget::StreamHdmiOn => PanelPlan {
            want_lit,
            want_xrandr_on: want_lit,
            keep_primary_when_off: false,
            right_of_output: if want_lit {
                Some(hdmi_out.to_string())
            } else {
                None
            },
        },
    }
}

/// True only when the laptop panel CRTC is enabled AND backlight is lit (bl_power == 0 && brightness > 0).
/// If backlight sysfs is absent (bl_power < 0 or brightness < 0), falls back to xrandr enabled state.
pub fn is_panel_physically_on(xrandr_on: bool, bl_power: i32, bl_brightness: i32) -> bool {
    if !xrandr_on {
        return false;
    }
    if bl_power > 0 {
        return false;
    }
    if bl_brightness >= 0 {
        return bl_brightness > 0;
    }
    true
}

pub fn format_panel_badge(mode: PanelMode, panel_on: bool, online: bool) -> String {
    if !online {
        return format!("{} · —", mode.label());
    }
    let state = if panel_on { "On" } else { "Off" };
    match mode {
        PanelMode::Auto => format!("Auto · {state}"),
        PanelMode::On | PanelMode::Off => state.to_string(),
    }
}

pub fn format_panel_header(mode: PanelMode, panel_on: bool, online: bool) -> String {
    if !online {
        return "Panel —".to_string();
    }
    let state = if panel_on { "On" } else { "Off" };
    match mode {
        PanelMode::Auto => format!("Panel Auto · {state}"),
        PanelMode::On | PanelMode::Off => format!("Panel {state}"),
    }
}

/// Generates the shell snippet that persists `~/.config/deskkeep/panel-mode`
/// and applies `Auto` / `On` / `Off` cleanly against the currently primary output.
pub fn build_panel_apply_cmd(cfg: &AppConfig, mode: PanelMode) -> String {
    let env = cfg.connection.remote_env_prefix();
    let hdmi_q = shell_quote(cfg.paths.hdmi_output.trim());
    let int_q = shell_quote(cfg.paths.internal_output.trim());
    let slug = mode.slug();
    let toggle_cmd = cfg.paths.remote_toggle_screen_cmd.trim();
    let bl_toggle_on = if toggle_cmd.is_empty() {
        "true".to_string()
    } else {
        format!("{toggle_cmd} 2>/dev/null || true")
    };
    let bl_toggle_off = bl_toggle_on.clone();
    format!(
        r#"{env}
mkdir -p "$HOME/.config/deskkeep"
printf '%s\n' '{slug}' > "$HOME/.config/deskkeep/panel-mode"
if [ -x "$HOME/.local/bin/deskkeep-apply-panel.sh" ]; then
    "$HOME/.local/bin/deskkeep-apply-panel.sh" '{slug}' {hdmi_q} {int_q}
else
    HDMI_OUT={hdmi_q}
    INT_OUT={int_q}
    HDMI_CONN=$(cat /sys/class/drm/card*-HDMI-A-*/status 2>/dev/null | grep -m1 "^connected$" || echo "disconnected")
    PRIMARY=$(xrandr --query 2>/dev/null | awk '/ connected primary/{{print $1; exit}}')
    [ -z "$PRIMARY" ] && PRIMARY="$INT_OUT"
    case '{slug}' in
        on)  WANT_LIT=1 ;;
        off) WANT_LIT=0 ;;
        *)   [ "$HDMI_CONN" = "connected" ] && WANT_LIT=0 || WANT_LIT=1 ;;
    esac
    BL_DIR=$(ls -d /sys/class/backlight/* 2>/dev/null | head -n1 || true)
    if [ "$WANT_LIT" -eq 1 ]; then
        if [ "$PRIMARY" = "$INT_OUT" ]; then
            xrandr --output "$INT_OUT" --auto --transform none --scale 1x1 --primary 2>/dev/null || true
        else
            xrandr --output "$INT_OUT" --auto --transform none --scale 1x1 --right-of "$PRIMARY" 2>/dev/null || true
        fi
        CUR=$([ -n "$BL_DIR" ] && cat "$BL_DIR/brightness" 2>/dev/null || echo -1)
        if [ "$CUR" -eq 0 ] 2>/dev/null; then {bl_toggle_on}; fi
    else
        CUR=$([ -n "$BL_DIR" ] && cat "$BL_DIR/brightness" 2>/dev/null || echo -1)
        if [ "$CUR" -gt 0 ] 2>/dev/null; then {bl_toggle_off}; fi
        if [ "$PRIMARY" != "$INT_OUT" ]; then
            xrandr --output "$INT_OUT" --off 2>/dev/null || true
        fi
    fi
fi"#
    )
}

/// Parses a mode string like `"1366x768"` into `(width, height)`.
pub fn parse_mode_dims(mode: &str) -> Option<(u32, u32)> {
    let mut it = mode.trim().split(['x', '×']);
    let w: u32 = it.next()?.trim().parse().ok()?;
    let h: u32 = it.next()?.trim().parse().ok()?;
    if w >= 320 && h >= 200 {
        Some((w, h))
    } else {
        None
    }
}

/// Computes even-rounded effective framebuffer dimensions for a base mode and scale factor.
pub fn compute_scaled_dims(base_mode: &str, scale: f32) -> Option<(u32, u32)> {
    let (w, h) = parse_mode_dims(base_mode)?;
    let s = scale.clamp(0.5, 4.0) as f64;
    let sw = (((w as f64 * s) / 2.0).round() * 2.0).max(320.0) as u32;
    let sh = (((h as f64 * s) / 2.0).round() * 2.0).max(200.0) as u32;
    Some((sw, sh))
}

/// Formats a mode string like `"1920x1080"` as a compact display label (`"1080p"`).
pub fn format_mode_label(mode: &str) -> String {
    match mode.trim() {
        "3840x2160" => "4K".to_string(),
        "2560x1440" => "1440p".to_string(),
        "1920x1080" => "1080p".to_string(),
        "1600x900" => "900p".to_string(),
        "1366x768" => "768p".to_string(),
        "1280x720" => "720p".to_string(),
        other => other.to_string(),
    }
}

/// Scale stop shown on the HDMI resolution slider.
#[derive(Clone, Debug, PartialEq)]
pub struct ScalePreset {
    pub ratio: f32,
    pub label: &'static str,
    /// Exact framebuffer target emitted via `xrandr --scale-from WxH` (e.g. pure 1080p on 768p).
    pub exact_dims: Option<(u32, u32)>,
}

/// Builds the ordered slider presets for a physical base mode.
/// On sub-1080p 16:9 native displays (such as `1366x768`), inserts an exact `1080p`
/// (`--scale-from 1920x1080`) stop between `1.25×` and `1.5×` when no existing multiplier hits it.
pub fn scale_presets_for_base(base_mode: &str) -> Vec<ScalePreset> {
    let mut presets = vec![
        ScalePreset { ratio: 1.0, label: "1×", exact_dims: None },
        ScalePreset { ratio: 1.25, label: "1.25×", exact_dims: None },
        ScalePreset { ratio: 1.5, label: "1.5×", exact_dims: None },
        ScalePreset { ratio: 2.0, label: "2×", exact_dims: None },
    ];
    if let Some((w, h)) = parse_mode_dims(base_mode)
        && w < 1920
        && h < 1080
    {
        let aspect = w as f32 / h as f32;
        let is_16_9 = (aspect - (16.0 / 9.0)).abs() <= 0.03;
        let already_hits_1080p = presets
            .iter()
            .any(|p| compute_scaled_dims(base_mode, p.ratio) == Some((1920, 1080)));
        if is_16_9 && !already_hits_1080p {
            presets.push(ScalePreset {
                ratio: 1920.0 / w as f32,
                label: "1080p",
                exact_dims: Some((1920, 1080)),
            });
            presets.sort_by(|a, b| a.ratio.total_cmp(&b.ratio));
        }
    }
    presets
}

/// Computes effective framebuffer dimensions for a `ScalePreset` on `base_mode`.
pub fn preset_effective_dims(base_mode: &str, preset: &ScalePreset) -> Option<(u32, u32)> {
    preset
        .exact_dims
        .or_else(|| compute_scaled_dims(base_mode, preset.ratio))
}

/// Infers `(base_mode_key, scale_idx)` using `scale_presets_for_base`, matching exact
/// `--scale-from` presets (such as `1920x1080` on `1366x768`) before falling back to closest ratio.
pub fn infer_hdmi_res_state_with_presets(
    phys_mode: &str,
    fb_res: &str,
    preferred_mode: &str,
) -> Option<(String, usize)> {
    let (pw, _ph) = parse_mode_dims(phys_mode)?;
    let mode = if preferred_mode.trim().is_empty()
        || preferred_mode.trim() == "—"
        || phys_mode.trim() == preferred_mode.trim()
    {
        "native".to_string()
    } else {
        phys_mode.trim().to_string()
    };
    let presets = scale_presets_for_base(phys_mode);
    let fb_dims = parse_mode_dims(fb_res);
    let scale_idx = fb_dims
        .and_then(|dims| presets.iter().position(|p| p.exact_dims == Some(dims)))
        .unwrap_or_else(|| {
            let ratio = fb_dims
                .map(|(fw, _)| (fw as f32 / pw as f32).clamp(0.5, 4.0))
                .unwrap_or(1.0);
            presets
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| (a.ratio - ratio).abs().total_cmp(&(b.ratio - ratio).abs()))
                .map(|(i, _)| i)
                .unwrap_or(0)
        });
    Some((mode, scale_idx))
}

/// Infers `(base_mode_key, scale_idx)` from live HDMI physical mode, framebuffer resolution,
/// and preferred native EDID mode. Returns `("native", idx)` when running the preferred mode.
pub fn infer_hdmi_res_state(
    phys_mode: &str,
    fb_res: &str,
    preferred_mode: &str,
    scales: &[(f32, &str)],
) -> Option<(String, usize)> {
    let (pw, _ph) = parse_mode_dims(phys_mode)?;
    let mode = if preferred_mode.trim().is_empty()
        || preferred_mode.trim() == "—"
        || phys_mode.trim() == preferred_mode.trim()
    {
        "native".to_string()
    } else {
        phys_mode.trim().to_string()
    };
    let ratio = parse_mode_dims(fb_res)
        .map(|(fw, _)| (fw as f32 / pw as f32).clamp(0.5, 4.0))
        .unwrap_or(1.0);
    let scale_idx = scales
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (a.0 - ratio).abs().total_cmp(&(b.0 - ratio).abs()))
        .map(|(i, _)| i)
        .unwrap_or(0);
    Some((mode, scale_idx))
}

/// Generates the full remote shell command to switch HDMI resolution (Native or explicit mode)
/// with either exact `--scale-from WxH` or uniform `--scale SxS`, disable Virtual displays,
/// wake DPMS, and re-apply `panel_mode`.
pub fn build_hdmi_res_target_cmd(
    cfg: &AppConfig,
    mode: &str,
    use_auto: bool,
    scale: f32,
    scale_from: Option<(u32, u32)>,
    dpi: u32,
) -> String {
    let env = cfg.connection.remote_env_prefix();
    let out_hdmi = shell_quote(cfg.paths.hdmi_output.trim());
    let mode_flag = if use_auto || mode.trim().is_empty() {
        "--auto".to_string()
    } else {
        format!("--mode {}", shell_quote(mode.trim()))
    };
    let scale_flag = if let Some((tw, th)) = scale_from {
        format!("--transform none --scale-from {tw}x{th}")
    } else {
        let s = scale.clamp(0.5, 4.0);
        if (s - 1.0).abs() < 0.01 {
            "--transform none --scale 1x1".to_string()
        } else {
            let f = format!("{s:.2}");
            let trimmed = f.trim_end_matches('0').trim_end_matches('.');
            format!("--transform none --scale {trimmed}x{trimmed}")
        }
    };
    let dpi_script = cfg.paths.remote_set_dpi_script.trim();
    let dpi_tail = if dpi_script.is_empty() {
        String::new()
    } else {
        format!("; {dpi_script} {dpi}")
    };
    let panel_apply = build_panel_apply_cmd(cfg, cfg.panel_mode);
    format!(
        r#"{env}
VOUT=$(xrandr 2>/dev/null | awk '/^Virtual.* connected/{{print $1; exit}}')
xrandr --output {out_hdmi} {mode_flag} {scale_flag} --primary ${{VOUT:+--output "$VOUT" --off}} && xrandr --output {out_hdmi} --set audio on{dpi_tail}
{panel_apply}
export DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$(id -u)/bus"
xfce4-screensaver-command -d 2>/dev/null || true
xset s reset 2>/dev/null || true
xset dpms force on 2>/dev/null || true"#
    )
}

/// Generates the full remote shell command to switch HDMI resolution (Native or explicit mode)
/// with optional X11 framebuffer scaling (`--scale SxS`), disable Virtual displays, wake DPMS,
/// and re-apply `panel_mode`.
pub fn build_hdmi_res_scaled_cmd(
    cfg: &AppConfig,
    mode: &str,
    use_auto: bool,
    scale: f32,
    dpi: u32,
) -> String {
    build_hdmi_res_target_cmd(cfg, mode, use_auto, scale, None, dpi)
}

/// Generates the full remote shell command to switch HDMI resolution (Native or Alt),
/// disable any Virtual display, wake DPMS/screensaver, and re-apply `panel_mode`.
pub fn build_hdmi_res_cmd(
    cfg: &AppConfig,
    use_alt_mode: bool,
    alt_mode: &str,
    dpi: u32,
) -> String {
    build_hdmi_res_scaled_cmd(cfg, alt_mode, !use_alt_mode, 1.0, dpi)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedPoll {
    pub audio_label: String,
    pub active_output: String,
    pub phys_mode: String,
    pub resolution: String,
    pub preferred_mode: String,
    pub alt_supported: bool,
    pub hdmi_modes: Vec<String>,
    pub hdmi_active_mode: String,
    pub hdmi_active_res: String,
    pub volume_pct: u32,
    pub muted: bool,
    pub screensaver_active: bool,
    pub hdmi_connected: bool,
    pub panel_xrandr_on: bool,
    pub bl_power: i32,
    pub bl_brightness: i32,
}

impl ParsedPoll {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn panel_physically_on(&self) -> bool {
        is_panel_physically_on(self.panel_xrandr_on, self.bl_power, self.bl_brightness)
    }
}

/// Parses the pipe-delimited telemetry line returned by `poll_status()`.
/// Format: `sink|active_out|phys_mode|fb_res|pref_mode|alt_ok|vol|mute|ss|hdmi_conn|edp_on|bl_power|bl_br`
pub fn parse_poll_line(line: &str) -> ParsedPoll {
    let mut parts = line.trim().split('|');
    let sink = parts.next().unwrap_or("");
    let aout = parts.next().unwrap_or("none");
    let pmode = parts.next().unwrap_or("—");
    let fb = parts.next().unwrap_or("—");
    let pref = parts.next().unwrap_or("—");
    let halt = parts.next().unwrap_or("0").trim() == "1";
    let vol: u32 = parts.next().unwrap_or("100").trim().parse().unwrap_or(100);
    let muted = parts.next().unwrap_or("no").trim() == "yes";
    let ss = parts.next().unwrap_or("0").trim() == "1";
    let hdmi_conn = parts.next().unwrap_or("0").trim() == "1";
    let edp_on = parts.next().unwrap_or("0").trim() == "1";
    let bl_power: i32 = parts.next().unwrap_or("-1").trim().parse().unwrap_or(-1);
    let bl_br: i32 = parts.next().unwrap_or("-1").trim().parse().unwrap_or(-1);
    let hdmi_modes = parts
        .next()
        .map(|s| {
            let mut out = Vec::new();
            for m in s.split(',') {
                let m = m.trim();
                if parse_mode_dims(m).is_some() && !out.iter().any(|x: &String| x == m) {
                    out.push(m.to_string());
                }
            }
            out
        })
        .unwrap_or_default();
    let hdmi_active_mode = parts.next().unwrap_or("").trim().to_string();
    let hdmi_active_res = parts.next().unwrap_or("").trim().to_string();

    let audio_label = if sink.contains("sunshine") {
        "Moonlight"
    } else if sink.contains("windows_lan_audio") {
        "Win LAN"
    } else if sink.contains("hdmi") {
        "HDMI"
    } else if sink.contains("analog") {
        "Speaker"
    } else if sink.is_empty() || sink == "unknown" {
        "Offline"
    } else {
        "Other"
    }
    .to_string();

    ParsedPoll {
        audio_label,
        active_output: if aout.is_empty() { "none" } else { aout }.to_string(),
        phys_mode: if pmode.is_empty() { "—" } else { pmode }.to_string(),
        resolution: if fb.is_empty() { "—" } else { fb }.to_string(),
        preferred_mode: if pref.is_empty() { "—" } else { pref }.to_string(),
        alt_supported: halt,
        hdmi_modes,
        hdmi_active_mode,
        hdmi_active_res,
        volume_pct: vol.min(150),
        muted,
        screensaver_active: ss,
        hdmi_connected: hdmi_conn,
        panel_xrandr_on: edp_on,
        bl_power,
        bl_brightness: bl_br,
    }
}
