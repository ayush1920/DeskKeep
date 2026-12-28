use crate::panel::PanelMode;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum BackdropKind {
    Acrylic,
    Mica,
    Solid,
}

impl BackdropKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Acrylic => "Acrylic",
            Self::Mica => "Mica",
            Self::Solid => "Solid",
        }
    }
    pub fn all() -> [Self; 3] {
        [Self::Acrylic, Self::Mica, Self::Solid]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum BlurLevel {
    Off,
    Light,
    Full,
}

impl BlurLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Light => "Light",
            Self::Full => "Full",
        }
    }
    pub fn all() -> [Self; 3] {
        [Self::Off, Self::Light, Self::Full]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum KvmEdge {
    Left,
    Top,
    Right,
}

impl KvmEdge {
    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Top => "Top",
            Self::Right => "Right",
        }
    }
    pub fn win_dir(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Top => "up",
            Self::Right => "right",
        }
    }
    pub fn linux_dir(self) -> &'static str {
        match self {
            Self::Left => "right",
            Self::Top => "down",
            Self::Right => "left",
        }
    }
    pub fn all() -> [Self; 3] {
        [Self::Left, Self::Top, Self::Right]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionConfig {
    pub ssh_host: String,
    pub ssh_key_path: String,
    pub display: String,
    pub xauthority: String,
    pub audio_port: u16,
    pub sunshine_api_url: String,
    pub sunshine_user: String,
    pub sunshine_pass: String,
}

impl Default for ConnectionConfig {
    fn default() -> Self {
        let user_home = detect_user_home();
        let default_key = user_home.join(".ssh").join("id_ed25519");
        let ssh_key_path = if default_key.exists() {
            default_key.to_string_lossy().into_owned()
        } else {
            String::new()
        };
        Self {
            ssh_host: "user@192.168.1.100".to_string(),
            ssh_key_path,
            display: ":0".to_string(),
            xauthority: String::new(), // Empty => remote $HOME/.Xauthority
            audio_port: 24801,
            sunshine_api_url: "https://localhost:47990".to_string(),
            sunshine_user: String::new(),
            sunshine_pass: String::new(),
        }
    }
}

impl ConnectionConfig {
    pub fn host_only(&self) -> &str {
        self.ssh_host
            .split('@')
            .nth(1)
            .unwrap_or(&self.ssh_host)
            .trim()
    }

    pub fn audio_addr(&self) -> String {
        format!("{}:{}", self.host_only(), self.audio_port)
    }

    pub fn remote_xauth_expr(&self) -> String {
        let trimmed = self.xauthority.trim();
        if trimmed.is_empty() {
            "$HOME/.Xauthority".to_string()
        } else {
            trimmed.to_string()
        }
    }

    pub fn remote_env_prefix(&self) -> String {
        format!(
            r#"export XDG_RUNTIME_DIR="/run/user/$(id -u)" DISPLAY={} XAUTHORITY={}"#,
            shell_quote(self.display.trim()),
            shell_quote(&self.remote_xauth_expr())
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PathsConfig {
    pub deskflow_core_exe: String,
    pub deskflow_config_dir: String,
    pub deskflow_local_name: String,
    pub deskflow_remote_name: String,
    pub moonlight_launch_script: String,
    pub remote_stop_script: String,
    pub remote_toggle_audio_script: String,
    pub remote_toggle_screen_cmd: String,
    pub remote_set_dpi_script: String,
    pub hdmi_output: String,
    pub internal_output: String,
    pub native_mode: String,
    pub native_label: String,
    pub alt_mode: String,
    pub alt_label: String,
}

impl Default for PathsConfig {
    fn default() -> Self {
        let user_home = detect_user_home();
        let local_name = env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows-PC".to_string());
        Self {
            deskflow_core_exe: r"C:\Program Files\Deskflow\deskflow-core.exe".to_string(),
            deskflow_config_dir: user_home.join(".deskflow").to_string_lossy().into_owned(),
            deskflow_local_name: local_name,
            deskflow_remote_name: "linux-host".to_string(),
            moonlight_launch_script: user_home
                .join(".moonlight")
                .join("Launch-Remote.ps1")
                .to_string_lossy()
                .into_owned(),
            remote_stop_script: "/usr/local/bin/sunshine-virt-stop.sh".to_string(),
            remote_toggle_audio_script: "/usr/local/bin/toggle-audio-output.sh".to_string(),
            remote_toggle_screen_cmd: "sudo /usr/local/bin/toggle-screen".to_string(),
            remote_set_dpi_script: "/usr/local/bin/set-dpi.sh".to_string(),
            hdmi_output: "HDMI-1".to_string(),
            internal_output: "eDP-1".to_string(),
            native_mode: String::new(), // Empty (or "auto") => detect dynamically from xrandr preferred (+) mode
            native_label: String::new(),
            alt_mode: "1920x1080".to_string(),
            alt_label: "1080p".to_string(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ModesConfig {
    pub profile_hdmi_highres: String,
    pub profile_virtual_only: String,
}

impl Default for ModesConfig {
    fn default() -> Self {
        Self {
            profile_hdmi_highres: "1. High-Res + HDMI On".to_string(),
            profile_virtual_only: "2. High-Res Only (HDMI Off)".to_string(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LauncherEntry {
    pub name: String,
    pub command: String,
}

impl Default for LauncherEntry {
    fn default() -> Self {
        Self {
            name: String::new(),
            command: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub app_title: String,
    pub theme_dark: bool,
    pub backdrop: BackdropKind,
    /// Discrete native Windows blur level for Acrylic (`Off` = 0% clear glass, `Light` = reduced BlurBehind, `Full` = heavy Acrylic).
    pub acrylic_blur: BlurLevel,
    /// Tint opacity percentage (20..=95) applied over Mica / Acrylic backdrops.
    pub tint_opacity: u8,
    pub always_on_top: bool,
    pub poll_interval_secs: u64,
    /// Polling cadence in milliseconds (`100` = Realtime 0.1s, or `1000`/`2000`/`3000`/`5000`/`10000`).
    /// When `0` (legacy config), derived automatically from `poll_interval_secs * 1000`.
    pub poll_interval_ms: u64,
    pub lan_audio_enabled: bool,
    /// Optional 60s TDP / power-draw (W) graph row in Tasks (disabled by default).
    pub show_tdp_monitor: bool,
    pub kvm_edge: KvmEdge,
    pub panel_mode: PanelMode,
    pub connection: ConnectionConfig,
    pub paths: PathsConfig,
    pub modes: ModesConfig,
    pub launchers: Vec<LauncherEntry>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            app_title: "DeskKeep".to_string(),
            theme_dark: true,
            backdrop: BackdropKind::Mica,
            acrylic_blur: BlurLevel::Light,
            tint_opacity: 44,
            always_on_top: false,
            poll_interval_secs: 3,
            poll_interval_ms: 3000,
            lan_audio_enabled: true,
            show_tdp_monitor: false,
            kvm_edge: KvmEdge::Right,
            panel_mode: PanelMode::Auto,
            connection: ConnectionConfig::default(),
            paths: PathsConfig::default(),
            modes: ModesConfig::default(),
            launchers: vec![
                LauncherEntry {
                    name: "Terminal".to_string(),
                    command: "xfce4-terminal".to_string(),
                },
                LauncherEntry {
                    name: "Browser".to_string(),
                    command: "google-chrome".to_string(),
                },
            ],
        }
    }
}

impl AppConfig {
    pub fn sanitize(&mut self) {
        self.tint_opacity = self.tint_opacity.clamp(20, 95);
        if ![1, 3, 5, 10, 30, 60].contains(&self.poll_interval_secs) {
            self.poll_interval_secs = 3;
        }
        if self.poll_interval_ms == 0 {
            self.poll_interval_ms = self.poll_interval_secs * 1000;
        }
        if ![100, 1000, 3000, 5000, 10_000, 30_000, 60_000].contains(&self.poll_interval_ms) {
            self.poll_interval_ms = 3000;
        }
        self.poll_interval_secs = (self.poll_interval_ms / 1000).max(1);
        if self.app_title.trim().is_empty() {
            self.app_title = "DeskKeep".to_string();
        }
        if self.connection.audio_port == 0 {
            self.connection.audio_port = 24801;
        }
        while self.launchers.len() < 2 {
            self.launchers.push(LauncherEntry::default());
        }
    }

    pub fn load_or_init(path: &Path) -> (Self, Option<String>) {
        if path.exists() {
            match fs::read_to_string(path) {
                Ok(raw) => match serde_json::from_str::<AppConfig>(&raw) {
                    Ok(mut cfg) => {
                        cfg.sanitize();
                        return (cfg, None);
                    }
                    Err(e) => {
                        let cfg = Self::default();
                        return (cfg, Some(format!("Config parse error (using defaults): {e}")));
                    }
                },
                Err(e) => {
                    let cfg = Self::default();
                    return (cfg, Some(format!("Config read error: {e}")));
                }
            }
        }
        let cfg = Self::default();
        if let Err(e) = cfg.save(path) {
            return (cfg, Some(format!("Could not create config: {e}")));
        }
        (cfg, Some("Initialized default config.json".to_string()))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, json).map_err(|e| e.to_string())
    }
}

/// Real user home directory (prefers standard C:\Users\<name> APPDATA parent if available).
pub fn detect_user_home() -> PathBuf {
    if let Ok(appdata) = env::var("APPDATA") {
        let p = PathBuf::from(&appdata);
        if let Some(home) = p.parent().and_then(|x| x.parent())
            && home.exists()
        {
            return home.to_path_buf();
        }
    }
    if let Ok(profile) = env::var("USERPROFILE") {
        return PathBuf::from(profile);
    }
    PathBuf::from(".")
}

pub fn default_config_path() -> PathBuf {
    if let Ok(appdata) = env::var("APPDATA") {
        return PathBuf::from(appdata).join("deskkeep").join("config.json");
    }
    detect_user_home()
        .join(".config")
        .join("deskkeep")
        .join("config.json")
}

pub fn resolve_cli_args() -> (PathBuf, bool, Option<String>) {
    let args: Vec<String> = env::args().collect();
    let mut init_only = false;
    let mut custom_path: Option<PathBuf> = None;
    let mut start_tab: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--init-config" => {
                init_only = true;
            }
            "--config" if i + 1 < args.len() => {
                custom_path = Some(PathBuf::from(&args[i + 1]));
                i += 1;
            }
            "--tab" if i + 1 < args.len() => {
                start_tab = Some(args[i + 1].to_lowercase());
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    (custom_path.unwrap_or_else(default_config_path), init_only, start_tab)
}

/// Safely quote a shell argument while allowing `$HOME` expansion when unquoted.
pub fn shell_quote(s: &str) -> String {
    if s.contains("$HOME") {
        // Double-quote so $HOME expands cleanly on remote shell without breaking spaces
        let escaped = s.replace('"', "\\\"");
        format!("\"{escaped}\"")
    } else {
        let escaped = s.replace('\'', "'\"'\"'");
        format!("'{escaped}'")
    }
}

/// Format a human-friendly button label from a dynamic mode like `"1366x768"` -> `"Native (768p)"`.
pub fn format_native_label(mode: &str) -> String {
    let trimmed = mode.trim();
    if let Some((_, h_str)) = trimmed.split_once('x')
        && let Ok(h) = h_str.parse::<u32>()
    {
        return match h {
            2160 => "Native (4K)".to_string(),
            4320 => "Native (8K)".to_string(),
            _ => format!("Native ({h}p)"),
        };
    }
    "Native".to_string()
}

pub fn is_auto_setting(s: &str) -> bool {
    let t = s.trim();
    t.is_empty() || t.eq_ignore_ascii_case("auto")
}
