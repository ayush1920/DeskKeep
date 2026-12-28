#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use deskkeep::audio::{AudioTarget, spawn_lan_audio_receiver};
use deskkeep::config::{
    self, AppConfig, BackdropKind, BlurLevel, KvmEdge, is_auto_setting,
    resolve_cli_args, shell_quote,
};
use deskkeep::kvm_shield::KvmShield;
use deskkeep::panel::{
    PanelMode, build_hdmi_res_target_cmd, build_panel_apply_cmd, format_mode_label,
    format_panel_badge, format_panel_header, infer_hdmi_res_state_with_presets,
    is_panel_physically_on, parse_mode_dims, parse_poll_line, preset_effective_dims,
    scale_presets_for_base,
};
use deskkeep::platform::{
    MIN_WINDOW_H, MIN_WINDOW_W, TITLEBAR_LOGICAL_H, UI_SCALE_BITS, apply_window_style,
    is_win_proc_running, launch_moonlight_profile, load_system_font, open_folder, run_ssh,
    start_deskflow_with_edge, stop_deskflow, stop_video_stream,
};
use deskkeep::poller::LatestWinsPoller;
use deskkeep::ssh_session::SshSession;
use deskkeep::tasks::{
    CpuDisplayMode, CpuStatSample, LocalSysTracker, RaplBundle, TaskSnapshot, TaskSort,
    TaskTarget, UsageHistory, build_process_tree, compute_cpu_usage_pct,
    fetch_remote_metrics_with_bundle, fetch_remote_tasks_with_bundle, filter_and_sort,
    format_cpu_value, format_mem_mb, format_ram_pct, kill_process_via,
};
use deskkeep::ui::{
    IconKind, MainTab, Palette, SettingsSection, TdpGraphMeta, TreeAction, apply_slim_scroll_style,
    compact_input, draw_focus_ring, draw_icon, flat_button_icon, flat_button_sized,
    hairline, infer_launcher_icon, keyboard_activated, mode_row,
    nav_tab, section_label, settings_list_row, slim_slider, styled_dropdown, task_columns,
    tiny_title_btn, toggle_switch, tree_disclosure_btn, truncate_chars, usage_graph_with_tdp,
};
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const RES_CONFIRM_SECS: u64 = 15;
/// Force a periodic re-sync of the HDMI resolution selector at least every 5 minutes.
const RES_SYNC_INTERVAL_SECS: u64 = 300;

#[derive(Clone, Debug, PartialEq)]
struct ResConfig {
    /// `"native"` (uses `xrandr --auto`) or explicit mode string such as `"1920x1080"`.
    mode: String,
    /// Index into `scale_presets_for_base(base_mode)`.
    scale_idx: usize,
}

impl Default for ResConfig {
    fn default() -> Self {
        Self {
            mode: "native".to_string(),
            scale_idx: 0,
        }
    }
}

/// Minimum interval between automatic process-list refreshes, even in Realtime (`RT`) mode.
/// CPU/RAM graph metrics still poll at `cfg.poll_interval_ms` (e.g. 100ms in `RT`).
const MIN_TASK_LIST_MS: u64 = 1000;

#[derive(Clone, Default)]
struct LiveStatus {
    ssh_online: bool,
    ssh_socket_live: bool,
    ssh_rtt_ms: u32,
    moonlight_running: bool,
    deskflow_running: bool,
    audio_rx_connected: bool,
    audio_label: String,
    active_output: String,
    phys_mode: String,
    preferred_mode: String,
    alt_supported: bool,
    hdmi_modes: Vec<String>,
    hdmi_active_mode: String,
    hdmi_active_res: String,
    resolution: String,
    screensaver_active: bool,
    hdmi_connected: bool,
    panel_xrandr_on: bool,
    bl_power: i32,
    bl_brightness: i32,
    volume_pct: u32,
    muted: bool,
    last_message: String,
    message_at: Option<Instant>,
    busy: bool,
}

#[derive(Clone, Default)]
struct PollSnapshot {
    online: bool,
    socket_live: bool,
    rtt_ms: u32,
    moonlight: bool,
    deskflow: bool,
    audio_rx_ok: bool,
    audio_label: String,
    active_output: String,
    phys_mode: String,
    preferred_mode: String,
    alt_supported: bool,
    hdmi_modes: Vec<String>,
    hdmi_active_mode: String,
    hdmi_active_res: String,
    resolution: String,
    screensaver_active: bool,
    hdmi_connected: bool,
    panel_xrandr_on: bool,
    bl_power: i32,
    bl_brightness: i32,
    volume_pct: u32,
    muted: bool,
}

fn poll_status(
    cfg: &AppConfig,
    audio_rx_connected: bool,
    session: &SshSession,
) -> PollSnapshot {
    let moonlight = is_win_proc_running("Moonlight.exe");
    let deskflow = is_win_proc_running("deskflow-core.exe");

    let env = cfg.connection.remote_env_prefix();
    let hdmi_q = shell_quote(cfg.paths.hdmi_output.trim());
    let int_q = shell_quote(cfg.paths.internal_output.trim());
    let alt_q = shell_quote(cfg.paths.alt_mode.trim());
    let script = format!(
        r#"{env}
export DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$(id -u)/bus"
SINK=$(pactl get-default-sink 2>/dev/null || echo "unknown")
DISP=$(xrandr --current 2>/dev/null | awk -v hdmi={hdmi_q} -v intr={int_q} -v alt={alt_q} '
  /current/{{fb=$8"x"$10; gsub(/,/,"",fb)}}
  / connected/{{
    cur=$1
    is_p=($0 ~ / primary/)
    geom=""
    for (i=3; i<=NF; i++) if ($i ~ /^[0-9]+x[0-9]+\+/) {{ split($i,g,"+"); geom=g[1]; break }}
    if (is_p && geom!="") {{ pgeom=geom }}
    if (cur==hdmi && geom!="") {{ hgeom=geom }}
    if (ageom=="" && geom!="") {{ ageom=geom }}
    next
  }}
  / disconnected/{{cur=""; is_p=0; next}}
  cur!="" && $1 ~ /^[0-9]+x[0-9]+/{{
    m=$1; sub(/_.*$/,"",m)
    if ($0 ~ /\*/) {{
      if (is_p) {{ pout=cur; pmode=m }}
      if (cur==hdmi) {{ hmode=m }}
      if (aout=="") {{ aout=cur; amode=m }}
      if (cur==intr) {{ edp_on=1 }}
    }}
    if (cur==hdmi && $0 ~ /\+/ && hpref=="") {{ hpref=m }}
    if (cur==hdmi && alt!="" && m==alt) {{ halt=1 }}
    if (cur==hdmi && hmodes_seen[m]==0) {{ hmodes_seen[m]=1; hmodes=(hmodes==""?m:hmodes","m) }}
    if (cur!=hdmi && cur !~ /^Virtual/ && $0 ~ /\+/ && apref=="") {{ apref=m }}
  }}
  END{{
    fout=(pout!=""?pout:(aout==""?"none":aout))
    fmode=(pmode!=""?pmode:(amode==""?"—":amode))
    fres=(pgeom!=""?pgeom:(ageom!=""?ageom:(fb==""?"—":fb)))
    pref=(hpref!=""?hpref:apref)
    print fout "|" fmode "|" fres "|" (pref==""?"—":pref) "|" (halt+0) "|" (edp_on+0) "|" hmodes "|" hmode "|" hgeom
  }}
')
VOL=$(pactl get-sink-volume @DEFAULT_SINK@ 2>/dev/null | grep -oE '[0-9]+%' | head -n1 | tr -d '%')
MUTE=$(pactl get-sink-mute @DEFAULT_SINK@ 2>/dev/null | awk '{{print $2}}')
SS=$(xfce4-screensaver-command -q 2>/dev/null | grep -q 'is active' && echo 1 || echo 0)
HCONN=$(cat /sys/class/drm/card*-HDMI-A-*/status 2>/dev/null | grep -q '^connected$' && echo 1 || echo 0)
BL_DIR=$(ls -d /sys/class/backlight/* 2>/dev/null | head -n1 || true)
BL_PWR=$([ -n "$BL_DIR" ] && cat "$BL_DIR/bl_power" 2>/dev/null || echo -1)
BL_CUR=$([ -n "$BL_DIR" ] && cat "$BL_DIR/brightness" 2>/dev/null || echo -1)
# Reassemble to: sink|active_out|phys_mode|fb_res|pref_mode|alt_ok|vol|mute|ss|hdmi_conn|edp_on|bl_power|bl_br|hdmi_modes|hdmi_mode|hdmi_res
AOUT=$(echo "$DISP" | cut -d'|' -f1-5)
EDP_ON=$(echo "$DISP" | cut -d'|' -f6)
HMODES=$(echo "$DISP" | cut -d'|' -f7)
HMODE=$(echo "$DISP" | cut -d'|' -f8)
HRES=$(echo "$DISP" | cut -d'|' -f9)
echo "${{SINK}}|${{AOUT}}|${{VOL:-100}}|${{MUTE:-no}}|${{SS}}|${{HCONN}}|${{EDP_ON:-0}}|${{BL_PWR:--1}}|${{BL_CUR:--1}}|${{HMODES}}|${{HMODE}}|${{HRES}}""#
    );

    let t0 = Instant::now();
    let ssh_res = session.exec(&cfg.connection, &script);
    let rtt_ms = t0.elapsed().as_millis().min(9999) as u32;
    let socket_live = session.is_connected();

    match ssh_res {
        Ok(line) => {
            let p = parse_poll_line(&line);
            PollSnapshot {
                online: true,
                socket_live,
                rtt_ms,
                moonlight,
                deskflow,
                audio_rx_ok: audio_rx_connected,
                audio_label: p.audio_label,
                active_output: p.active_output,
                phys_mode: p.phys_mode,
                preferred_mode: p.preferred_mode,
                alt_supported: p.alt_supported,
                hdmi_modes: p.hdmi_modes,
                hdmi_active_mode: p.hdmi_active_mode,
                hdmi_active_res: p.hdmi_active_res,
                resolution: p.resolution,
                screensaver_active: p.screensaver_active,
                hdmi_connected: p.hdmi_connected,
                panel_xrandr_on: p.panel_xrandr_on,
                bl_power: p.bl_power,
                bl_brightness: p.bl_brightness,
                volume_pct: p.volume_pct,
                muted: p.muted,
            }
        }
        Err(_) => PollSnapshot {
            online: false,
            socket_live: false,
            rtt_ms,
            moonlight,
            deskflow,
            audio_rx_ok: audio_rx_connected,
            audio_label: "Offline".to_string(),
            active_output: "none".to_string(),
            phys_mode: "—".to_string(),
            preferred_mode: "—".to_string(),
            alt_supported: false,
            hdmi_modes: Vec::new(),
            hdmi_active_mode: String::new(),
            hdmi_active_res: String::new(),
            resolution: "—".to_string(),
            screensaver_active: false,
            hdmi_connected: false,
            panel_xrandr_on: false,
            bl_power: -1,
            bl_brightness: -1,
            volume_pct: 100,
            muted: false,
        },
    }
}

fn apply_poll(s: &mut LiveStatus, snap: PollSnapshot) {
    s.ssh_online = snap.online;
    s.ssh_socket_live = snap.socket_live;
    s.ssh_rtt_ms = snap.rtt_ms;
    s.moonlight_running = snap.moonlight;
    s.deskflow_running = snap.deskflow;
    s.audio_rx_connected = snap.audio_rx_ok;
    s.audio_label = snap.audio_label;
    s.active_output = snap.active_output;
    s.phys_mode = snap.phys_mode;
    s.preferred_mode = snap.preferred_mode;
    s.alt_supported = snap.alt_supported;
    s.hdmi_modes = snap.hdmi_modes;
    s.hdmi_active_mode = snap.hdmi_active_mode;
    s.hdmi_active_res = snap.hdmi_active_res;
    s.resolution = snap.resolution;
    s.screensaver_active = snap.screensaver_active;
    s.hdmi_connected = snap.hdmi_connected;
    s.panel_xrandr_on = snap.panel_xrandr_on;
    s.bl_power = snap.bl_power;
    s.bl_brightness = snap.bl_brightness;
    s.volume_pct = snap.volume_pct;
    s.muted = snap.muted;
}

fn effective_native_mode(cfg: &AppConfig, st: &LiveStatus) -> String {
    if !is_auto_setting(&cfg.paths.native_mode) {
        cfg.paths.native_mode.trim().to_string()
    } else if !st.preferred_mode.is_empty() && st.preferred_mode != "—" {
        st.preferred_mode.clone()
    } else {
        String::new()
    }
}

fn spawn_volume_worker(
    pending_vol: Arc<AtomicI32>,
    conn_shared: Arc<Mutex<config::ConnectionConfig>>,
    action_session: Arc<SshSession>,
    status: Arc<Mutex<LiveStatus>>,
) {
    thread::spawn(move || loop {
        let target = pending_vol.swap(-1, Ordering::AcqRel);
        if target >= 0 {
            let conn = conn_shared.lock().map(|g| g.clone()).unwrap_or_default();
            let cmd = format!(
                r#"XDG_RUNTIME_DIR="/run/user/$(id -u)" pactl set-sink-mute @DEFAULT_SINK@ 0 && XDG_RUNTIME_DIR="/run/user/$(id -u)" pactl set-sink-volume @DEFAULT_SINK@ {}%"#,
                target
            );
            match action_session.exec(&conn, &cmd) {
                Ok(_) => {
                    if let Ok(mut s) = status.lock() {
                        s.volume_pct = target as u32;
                        s.muted = false;
                    }
                }
                Err(e) => {
                    if let Ok(mut s) = status.lock() {
                        s.last_message = format!("Vol error: {e}");
                        s.message_at = Some(Instant::now());
                    }
                }
            }
        } else {
            thread::sleep(Duration::from_millis(60));
        }
    });
}

struct StatusReq {
    cfg: AppConfig,
    audio_rx_ok: bool,
}

struct CachedDispRow {
    pid: u32,
    name: String,
    depth: usize,
    has_children: bool,
    is_expanded: bool,
    child_count: usize,
    cpu_pct: Option<f32>,
    mem_mb: f32,
    is_last_sibling: bool,
    ancestor_continuations: Vec<bool>,
}

#[derive(Clone, PartialEq, Eq)]
struct TaskCacheKey {
    snap_ver: u64,
    expanded_ver: u64,
    target: TaskTarget,
    apps_only: bool,
    tree_view: bool,
    sort: TaskSort,
    query: String,
    ssh_host: String,
}

struct TaskReq {
    target: TaskTarget,
    conn: config::ConnectionConfig,
    manual: bool,
}

struct RemoteHubApp {
    config_path: PathBuf,
    cfg: AppConfig,
    draft_cfg: AppConfig,
    conn_shared: Arc<Mutex<config::ConnectionConfig>>,
    telemetry_session: Arc<SshSession>,
    task_session: Arc<SshSession>,
    action_session: Arc<SshSession>,
    status_poller: LatestWinsPoller<StatusReq>,
    task_poller: LatestWinsPoller<TaskReq>,
    audio_target: Arc<Mutex<AudioTarget>>,
    audio_rx_connected: Arc<AtomicBool>,
    status: Arc<Mutex<LiveStatus>>,
    pending_vol: Arc<AtomicI32>,

    tab: MainTab,
    settings_section: SettingsSection,
    dwm_dirty: bool,
    visuals_dirty: bool,
    vol_ui: f32,
    vol_dragging: bool,
    last_vol_push: Instant,
    last_poll: Instant,

    // Windows-style HDMI resolution selector state
    res_applied: ResConfig,
    res_staged: Option<ResConfig>,
    res_confirm: Option<(ResConfig, Instant)>,
    res_last_sync: Option<Instant>,
    res_last_sig: (String, String),

    // Task manager state
    task_target: TaskTarget,
    task_sort: TaskSort,
    task_apps_only: bool,
    task_tree_view: bool,
    task_cpu_mode: CpuDisplayMode,
    task_expanded: HashSet<u32>,
    task_query: String,
    task_scroll_gen: u64,
    tasks_data: Arc<Mutex<TaskSnapshot>>,
    tasks_version: Arc<AtomicU64>,
    tasks_history: Arc<Mutex<UsageHistory>>,
    tasks_prev_stat: Arc<Mutex<Option<CpuStatSample>>>,
    tasks_prev_list_stat: Arc<Mutex<Option<CpuStatSample>>>,
    tasks_prev_ticks: Arc<Mutex<Option<HashMap<u32, u64>>>>,
    tasks_prev_rapl: Arc<Mutex<Option<RaplBundle>>>,
    show_tdp_flag: Arc<AtomicBool>,
    local_tracker: Arc<Mutex<LocalSysTracker>>,
    tasks_epoch: Instant,
    manual_task_refresh: Arc<AtomicBool>,
    last_task_poll: Arc<Mutex<Instant>>,
    task_expanded_ver: u64,
    cached_task_snap: TaskSnapshot,
    cached_task_snap_ver: u64,
    cached_task_rows: Vec<CachedDispRow>,
    cached_task_key: Option<TaskCacheKey>,
    armed_kill: Option<(u32, Instant)>,
    focus_armed_stop: bool,
    focus_task_search: bool,
    focus_main_tab: Option<MainTab>,
    focus_settings_sec: Option<SettingsSection>,

    // Editable numeric input buffer for Settings -> Connection
    audio_port_buf: String,
    app_icon_tex: egui::TextureHandle,
    kvm_shield: KvmShield,
}

const APP_ICON_RGBA: &[u8] = include_bytes!("../assets/deskkeep_64.rgba");
const APP_ICON_SIZE: usize = 64;

impl RemoteHubApp {
    fn new(cc: &eframe::CreationContext<'_>, config_path: PathBuf, start_tab: Option<String>) -> Self {
        load_system_font(&cc.egui_ctx);

        let (cfg, init_msg) = AppConfig::load_or_init(&config_path);
        let audio_target = Arc::new(Mutex::new(AudioTarget {
            enabled: cfg.lan_audio_enabled,
            addr: cfg.connection.audio_addr(),
        }));
        let audio_rx_connected = Arc::new(AtomicBool::new(false));
        spawn_lan_audio_receiver(Arc::clone(&audio_target), Arc::clone(&audio_rx_connected));

        let conn_shared = Arc::new(Mutex::new(cfg.connection.clone()));
        let has_init = init_msg.is_some();
        let status = Arc::new(Mutex::new(LiveStatus {
            audio_label: "…".into(),
            resolution: "—".into(),
            volume_pct: 100,
            last_message: init_msg.unwrap_or_default(),
            message_at: if has_init { Some(Instant::now()) } else { None },
            ..Default::default()
        }));

        let pending_vol = Arc::new(AtomicI32::new(-1));
        let telemetry_session = Arc::new(SshSession::new());
        let task_session = Arc::new(SshSession::new());
        let action_session = Arc::new(SshSession::new());
        spawn_volume_worker(
            Arc::clone(&pending_vol),
            Arc::clone(&conn_shared),
            Arc::clone(&action_session),
            Arc::clone(&status),
        );

        let tasks_data = Arc::new(Mutex::new(TaskSnapshot::default()));
        let tasks_version = Arc::new(AtomicU64::new(0));
        let tasks_history = Arc::new(Mutex::new(UsageHistory::default()));
        let tasks_prev_stat = Arc::new(Mutex::new(None));
        let tasks_prev_list_stat = Arc::new(Mutex::new(None));
        let tasks_prev_ticks = Arc::new(Mutex::new(None));
        let tasks_prev_rapl = Arc::new(Mutex::new(None));
        let show_tdp_flag = Arc::new(AtomicBool::new(cfg.show_tdp_monitor));
        let local_tracker = Arc::new(Mutex::new(LocalSysTracker::default()));
        let tasks_epoch = Instant::now();
        let manual_task_refresh = Arc::new(AtomicBool::new(false));

        let status_poller = {
            let sess = Arc::clone(&telemetry_session);
            let st_out = Arc::clone(&status);
            let ctx_cb = cc.egui_ctx.clone();
            LatestWinsPoller::new(
                cfg.poll_interval_ms,
                move |req: StatusReq| poll_status(&req.cfg, req.audio_rx_ok, &sess),
                move |snap, _stats| {
                    if let Ok(mut s) = st_out.lock() {
                        apply_poll(&mut s, snap);
                    }
                    ctx_cb.request_repaint();
                },
            )
        };

        let last_task_poll = Arc::new(Mutex::new(Instant::now() - Duration::from_secs(10)));
        let task_poller = {
            let sess = Arc::clone(&task_session);
            let prev_stat_w = Arc::clone(&tasks_prev_stat);
            let prev_list_stat_w = Arc::clone(&tasks_prev_list_stat);
            let prev_ticks_w = Arc::clone(&tasks_prev_ticks);
            let prev_rapl_w = Arc::clone(&tasks_prev_rapl);
            let tdp_flag_w = Arc::clone(&show_tdp_flag);
            let last_list_w = Arc::clone(&last_task_poll);
            let local_w = Arc::clone(&local_tracker);
            let data_out = Arc::clone(&tasks_data);
            let ver_out = Arc::clone(&tasks_version);
            let hist_out = Arc::clone(&tasks_history);
            let manual_out = Arc::clone(&manual_task_refresh);
            let ctx_cb = cc.egui_ctx.clone();
            let base_task_ms = cfg.poll_interval_ms;
            LatestWinsPoller::new(
                base_task_ms,
                move |req: TaskReq| {
                    let include_tdp = tdp_flag_w.load(Ordering::Relaxed);
                    let include_procs = req.manual
                        || last_list_w
                            .lock()
                            .map(|t| t.elapsed() >= Duration::from_millis(MIN_TASK_LIST_MS))
                            .unwrap_or(true);
                    let snap = match req.target {
                        TaskTarget::Remote if include_procs => {
                            let prev_sys = prev_stat_w.lock().ok().and_then(|g| *g);
                            let prev_list = prev_list_stat_w.lock().ok().and_then(|g| *g);
                            let prev_t = prev_ticks_w.lock().ok().and_then(|g| g.clone());
                            let prev_r = if include_tdp {
                                prev_rapl_w.lock().ok().and_then(|g| *g)
                            } else {
                                None
                            };
                            let mut s = fetch_remote_tasks_with_bundle(
                                &req.conn,
                                prev_list,
                                prev_t.as_ref(),
                                prev_r.as_ref(),
                                include_tdp,
                                Some(&sess),
                            );
                            if let (Some(ps), Some(cur)) = (prev_sys, s.cpu_stat) {
                                s.system_cpu_pct = compute_cpu_usage_pct(ps, cur);
                            }
                            if let Some(st) = s.cpu_stat {
                                if let Ok(mut g) = prev_stat_w.lock() {
                                    *g = Some(st);
                                }
                                if let Ok(mut g) = prev_list_stat_w.lock() {
                                    *g = Some(st);
                                }
                            }
                            if include_tdp
                                && let Some(rb) = s.rapl_bundle
                                && let Ok(mut g) = prev_rapl_w.lock()
                            {
                                *g = Some(rb);
                            }
                            if !s.proc_ticks.is_empty()
                                && let Ok(mut g) = prev_ticks_w.lock()
                            {
                                *g = Some(s.proc_ticks.clone());
                            }
                            s
                        }
                        TaskTarget::Remote => {
                            let prev_sys = prev_stat_w.lock().ok().and_then(|g| *g);
                            let prev_r = if include_tdp {
                                prev_rapl_w.lock().ok().and_then(|g| *g)
                            } else {
                                None
                            };
                            let s = fetch_remote_metrics_with_bundle(
                                &req.conn,
                                prev_sys,
                                prev_r.as_ref(),
                                include_tdp,
                                Some(&sess),
                            );
                            if let Some(st) = s.cpu_stat
                                && let Ok(mut g) = prev_stat_w.lock()
                            {
                                *g = Some(st);
                            }
                            if include_tdp
                                && let Some(rb) = s.rapl_bundle
                                && let Ok(mut g) = prev_rapl_w.lock()
                            {
                                *g = Some(rb);
                            }
                            s
                        }
                        TaskTarget::Local if include_procs => local_w
                            .lock()
                            .map(|mut t| t.sample_snapshot_with_tdp(include_tdp))
                            .unwrap_or_default(),
                        TaskTarget::Local => local_w
                            .lock()
                            .map(|mut t| t.sample_metrics_only_with_tdp(include_tdp))
                            .unwrap_or_default(),
                    };
                    if include_procs && let Ok(mut t) = last_list_w.lock() {
                        *t = Instant::now();
                    }
                    snap
                },
                move |snap, _stats| {
                    if snap.error.is_none()
                        && let (Some(cpu_pct), Some(ram_pct)) =
                            (snap.system_cpu_pct, snap.ram_usage_pct())
                    {
                        let elapsed = tasks_epoch.elapsed().as_secs_f64();
                        if let Ok(mut h) = hist_out.lock() {
                            h.push_with_tdp(elapsed, cpu_pct, ram_pct, snap.tdp_watts);
                        }
                    }
                    if snap.metrics_only {
                        if let Ok(mut g) = data_out.lock() {
                            g.mem_used_mb = snap.mem_used_mb;
                            g.mem_total_mb = snap.mem_total_mb;
                            g.cpu_cores = snap.cpu_cores;
                            g.cpu_stat = snap.cpu_stat;
                            g.system_cpu_pct = snap.system_cpu_pct;
                            g.load_avg = snap.load_avg;
                            g.error = snap.error;
                            g.tdp_watts = snap.tdp_watts;
                            g.tdp_limit_watts = snap.tdp_limit_watts;
                            g.tdp_source = snap.tdp_source;
                            g.tdp_detail = snap.tdp_detail;
                            g.tdp_unavailable_reason = snap.tdp_unavailable_reason;
                            g.rapl_sample = snap.rapl_sample;
                            g.rapl_bundle = snap.rapl_bundle;
                        }
                    } else {
                        if let Ok(mut g) = data_out.lock() {
                            *g = snap;
                        }
                        ver_out.fetch_add(1, Ordering::Release);
                        manual_out.store(false, Ordering::Release);
                    }
                    ctx_cb.request_repaint();
                },
            )
        };

        let (tab, settings_section) = match start_tab.as_deref() {
            Some("tasks") => (MainTab::Tasks, SettingsSection::Appearance),
            Some("settings") | Some("settings-appearance") => {
                (MainTab::Settings, SettingsSection::Appearance)
            }
            Some("settings-connection") => (MainTab::Settings, SettingsSection::Connection),
            Some("settings-apps") => (MainTab::Settings, SettingsSection::AppsAndKvm),
            _ => (MainTab::Hub, SettingsSection::Appearance),
        };
        let audio_port_buf = cfg.connection.audio_port.to_string();
        let draft_cfg = cfg.clone();
        let app_icon_img = egui::ColorImage::from_rgba_unmultiplied(
            [APP_ICON_SIZE, APP_ICON_SIZE],
            APP_ICON_RGBA,
        );
        let app_icon_tex = cc.egui_ctx.load_texture(
            "deskkeep_app_icon",
            app_icon_img,
            egui::TextureOptions::LINEAR,
        );
        let kvm_shield = KvmShield::spawn();
        let mut app = Self {
            config_path,
            cfg,
            draft_cfg,
            conn_shared,
            telemetry_session,
            task_session,
            action_session,
            status_poller,
            task_poller,
            audio_target,
            audio_rx_connected,
            status,
            pending_vol,
            tab,
            settings_section,
            dwm_dirty: true,
            visuals_dirty: true,
            vol_ui: 100.0,
            vol_dragging: false,
            last_vol_push: Instant::now() - Duration::from_secs(5),
            last_poll: Instant::now() - Duration::from_secs(10),
            res_applied: ResConfig::default(),
            res_staged: None,
            res_confirm: None,
            res_last_sync: None,
            res_last_sig: (String::new(), String::new()),
            task_target: TaskTarget::Remote,
            task_sort: TaskSort::Cpu,
            task_apps_only: true,
            task_tree_view: true,
            task_cpu_mode: CpuDisplayMode::Relative,
            task_expanded: HashSet::new(),
            task_query: String::new(),
            task_scroll_gen: 0,
            tasks_data,
            tasks_version,
            tasks_history,
            tasks_prev_stat,
            tasks_prev_list_stat,
            tasks_prev_ticks,
            tasks_prev_rapl,
            show_tdp_flag,
            local_tracker,
            tasks_epoch,
            manual_task_refresh,
            last_task_poll,
            task_expanded_ver: 0,
            cached_task_snap: TaskSnapshot::default(),
            cached_task_snap_ver: 0,
            cached_task_rows: Vec::new(),
            cached_task_key: None,
            armed_kill: None,
            focus_armed_stop: false,
            focus_task_search: false,
            focus_main_tab: None,
            focus_settings_sec: None,
            audio_port_buf,
            app_icon_tex,
            kvm_shield,
        };
        app.trigger_poll(&cc.egui_ctx);
        if app.tab == MainTab::Tasks {
            app.trigger_task_poll(&cc.egui_ctx, false);
        }
        app
    }

    fn sync_runtime_targets(&self) {
        if let Ok(mut c) = self.conn_shared.lock() {
            *c = self.cfg.connection.clone();
        }
        if let Ok(mut a) = self.audio_target.lock() {
            a.enabled = self.cfg.lan_audio_enabled;
            a.addr = self.cfg.connection.audio_addr();
        }
    }

    fn save_config(&mut self, msg_on_ok: &str) {
        self.cfg.sanitize();
        self.sync_runtime_targets();
        let msg = match self.cfg.save(&self.config_path) {
            Ok(()) => msg_on_ok.to_string(),
            Err(e) => format!("Config save error: {e}"),
        };
        if let Ok(mut s) = self.status.lock() {
            s.last_message = msg;
            s.message_at = Some(Instant::now());
        }
    }

    fn apply_draft_and_save(&mut self, ctx: &egui::Context) {
        if let Ok(port) = self.audio_port_buf.trim().parse::<u16>()
            && port > 0
        {
            self.draft_cfg.connection.audio_port = port;
        }
        // Preserve live appearance settings when saving Connection/Apps sections
        self.draft_cfg.theme_dark = self.cfg.theme_dark;
        self.draft_cfg.backdrop = self.cfg.backdrop;
        self.draft_cfg.acrylic_blur = self.cfg.acrylic_blur;
        self.draft_cfg.tint_opacity = self.cfg.tint_opacity;
        self.draft_cfg.always_on_top = self.cfg.always_on_top;
        self.draft_cfg.lan_audio_enabled = self.cfg.lan_audio_enabled;
        self.draft_cfg.show_tdp_monitor = self.cfg.show_tdp_monitor;
        self.draft_cfg.poll_interval_secs = self.cfg.poll_interval_secs;
        self.draft_cfg.poll_interval_ms = self.cfg.poll_interval_ms;
        self.draft_cfg.kvm_edge = self.cfg.kvm_edge;
        self.draft_cfg.panel_mode = self.cfg.panel_mode;

        self.cfg = self.draft_cfg.clone();
        self.audio_port_buf = self.cfg.connection.audio_port.to_string();
        self.save_config("Settings saved");
        self.status_poller.invalidate();
        self.status_poller.set_base_interval_ms(self.cfg.poll_interval_ms);
        self.task_poller.invalidate();
        self.task_poller.set_base_interval_ms(self.cfg.poll_interval_ms);
        self.last_poll = Instant::now() - Duration::from_secs(10);
        self.trigger_poll(ctx);
    }

    fn trigger_poll(&self, _ctx: &egui::Context) {
        self.status_poller.request(
            StatusReq {
                cfg: self.cfg.clone(),
                audio_rx_ok: self.audio_rx_connected.load(Ordering::Relaxed),
            },
            false,
        );
    }

    fn reset_task_telemetry(&mut self) {
        // useEffect cleanup: discard any in-flight stale response from the previous target
        self.task_poller.invalidate();
        if let Ok(mut h) = self.tasks_history.lock() {
            h.clear();
        }
        if let Ok(mut p) = self.tasks_prev_stat.lock() {
            *p = None;
        }
        if let Ok(mut p) = self.tasks_prev_list_stat.lock() {
            *p = None;
        }
        if let Ok(mut t) = self.tasks_prev_ticks.lock() {
            *t = None;
        }
        if let Ok(mut r) = self.tasks_prev_rapl.lock() {
            *r = None;
        }
        self.task_expanded.clear();
        self.task_expanded_ver = self.task_expanded_ver.wrapping_add(1);
        self.cached_task_key = None;
        self.task_scroll_gen = self.task_scroll_gen.wrapping_add(1);
        self.armed_kill = None;
        if let Ok(mut t) = self.last_task_poll.lock() {
            *t = Instant::now() - Duration::from_secs(10);
        }
    }

    fn trigger_task_poll(&mut self, _ctx: &egui::Context, manual: bool) {
        if manual {
            self.manual_task_refresh.store(true, Ordering::Release);
        }
        self.task_poller.request(
            TaskReq {
                target: self.task_target,
                conn: self.cfg.connection.clone(),
                manual,
            },
            manual,
        );
    }

    fn run_action(
        &self,
        ctx: &egui::Context,
        msg: &str,
        f: impl FnOnce() -> String + Send + 'static,
    ) {
        let cfg = self.cfg.clone();
        let st = Arc::clone(&self.status);
        let rx = Arc::clone(&self.audio_rx_connected);
        let session = Arc::clone(&self.telemetry_session);
        let ctx_clone = ctx.clone();
        if let Ok(mut s) = st.lock() {
            if s.busy {
                return;
            }
            s.busy = true;
            s.last_message = msg.to_string();
            s.message_at = Some(Instant::now());
        }
        thread::spawn(move || {
            let result = f();
            let snap = poll_status(&cfg, rx.load(Ordering::Relaxed), &session);
            if let Ok(mut s) = st.lock() {
                apply_poll(&mut s, snap);
                s.last_message = result;
                s.message_at = Some(Instant::now());
                s.busy = false;
            }
            ctx_clone.request_repaint();
        });
    }

    fn set_message(&self, msg: impl Into<String>) {
        if let Ok(mut s) = self.status.lock() {
            s.last_message = msg.into();
            s.message_at = Some(Instant::now());
        }
    }

    fn render_hub_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, st: &LiveStatus, p: &Palette) {
        section_label(ui, "MODES", p);
        ui.add_space(3.0);

        let is_virtual = st.active_output.starts_with("Virtual");
        let is_hdmi = st.active_output == self.cfg.paths.hdmi_output;
        let panel_on = is_panel_physically_on(st.panel_xrandr_on, st.bl_power, st.bl_brightness);

        let edge = self.cfg.kvm_edge;
        let r_hdmi = mode_row(
            ui,
            IconKind::Monitor,
            "Control HDMI Only",
            "No video stream · Deskflow KVM + native HDMI",
            !st.moonlight_running && st.deskflow_running && !is_virtual,
            false,
            p,
        );
        if keyboard_activated(ui, &r_hdmi)
        {
            let cfg_c = self.cfg.clone();
            self.run_action(ctx, "Switching to HDMI + KVM…", move || {
                let _ = stop_video_stream(&cfg_c);
                let _ = start_deskflow_with_edge(&cfg_c, edge);
                "HDMI native + KVM active".into()
            });
        }
        ui.add_space(2.0);

        let r_dual = mode_row(
            ui,
            IconKind::Cast,
            "Stream High-Res + HDMI On",
            "Native monitor resolution · external HDMI kept on",
            st.moonlight_running && is_hdmi,
            false,
            p,
        );
        if keyboard_activated(ui, &r_dual)
        {
            let cfg_c = self.cfg.clone();
            let prof = cfg_c.modes.profile_hdmi_highres.clone();
            self.run_action(ctx, "Launching High-Res + HDMI On…", move || {
                launch_moonlight_profile(&cfg_c, &prof)
            });
        }
        ui.add_space(2.0);

        let r_virt = mode_row(
            ui,
            IconKind::Virtual,
            "Stream High-Res Only",
            "Virtual display stream · external HDMI blanked",
            st.moonlight_running && is_virtual,
            false,
            p,
        );
        if keyboard_activated(ui, &r_virt)
        {
            let cfg_c = self.cfg.clone();
            let prof = cfg_c.modes.profile_virtual_only.clone();
            self.run_action(ctx, "Launching High-Res Only…", move || {
                launch_moonlight_profile(&cfg_c, &prof)
            });
        }
        ui.add_space(2.0);

        let r_stop = mode_row(
            ui,
            IconKind::Stop,
            "Stop Video Stream",
            "Close Moonlight and restore native HDMI",
            false,
            true,
            p,
        );
        if keyboard_activated(ui, &r_stop)
        {
            let cfg_c = self.cfg.clone();
            self.run_action(ctx, "Stopping video stream…", move || {
                stop_video_stream(&cfg_c)
            });
        }

        ui.add_space(7.0);
        hairline(ui, p);
        ui.add_space(7.0);

        section_label(ui, "CONTROLS", p);
        ui.add_space(4.0);

        // Volume row (Stitch-inspired ringed thumb + speaker icon + arrow step ±2%)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let mute_lbl = if st.muted { "Muted" } else { "Vol" };
            let (mrect, mresp) = ui.allocate_exact_size(egui::vec2(54.0, 24.0), egui::Sense::click());
            let mfill = if st.muted {
                p.danger_bg
            } else if mresp.hovered() {
                p.control_hover
            } else {
                p.control_bg
            };
            let mbord = if st.muted { p.danger } else { p.hairline };
            let mfg = if st.muted { p.danger } else { p.text_muted };
            ui.painter().rect(mrect, 4.0_f32, mfill, egui::Stroke::new(1.0_f32, mbord), egui::StrokeKind::Inside);
            draw_icon(ui.painter(), IconKind::Speaker, egui::pos2(mrect.left() + 13.0, mrect.center().y), 11.0, mfg);
            ui.painter().text(
                egui::pos2(mrect.left() + 24.0, mrect.center().y),
                egui::Align2::LEFT_CENTER,
                mute_lbl,
                egui::FontId::proportional(11.0),
                mfg,
            );
            if mresp.has_focus() {
                draw_focus_ring(ui, mrect, 4.0, p);
            }
            let mresp = mresp.on_hover_cursor(egui::CursorIcon::PointingHand);
            if keyboard_activated(ui, &mresp) {
                let conn = self.cfg.connection.clone();
                let sess = Arc::clone(&self.action_session);
                self.run_action(ctx, "Toggling mute…", move || {
                    match sess.exec(
                        &conn,
                        r#"XDG_RUNTIME_DIR="/run/user/$(id -u)" pactl set-sink-mute @DEFAULT_SINK@ toggle"#,
                    ) {
                        Ok(_) => "Mute toggled".into(),
                        Err(e) => format!("Mute error: {e}"),
                    }
                });
            }

            let pct_w = 40.0;
            let slider_w = (ui.available_width() - pct_w - 8.0).max(100.0);
            ui.allocate_ui(egui::vec2(slider_w, 24.0), |ui| {
                let (sresp, key_changed) =
                    slim_slider(ui, &mut self.vol_ui, 0.0, 150.0, 2.0, st.muted, p);
                self.vol_dragging = sresp.dragged();
                let should_push = key_changed
                    || sresp.drag_stopped()
                    || sresp.clicked()
                    || (sresp.dragged()
                        && self.last_vol_push.elapsed() >= Duration::from_millis(120));
                if should_push {
                    self.last_vol_push = Instant::now();
                    self.pending_vol
                        .store(self.vol_ui.round() as i32, Ordering::Release);
                }
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!("{}%", self.vol_ui.round() as u32))
                        .size(11.2)
                        .color(p.text_muted),
                );
            });
        });

        ui.add_space(6.0);

        ui.columns(2, |cols| {
            let r_aud = flat_button_icon(&mut cols[0], IconKind::Speaker, "Switch Audio Output", 27.0, false, p);
            if keyboard_activated(&cols[0], &r_aud) {
                let conn = self.cfg.connection.clone();
                let script = self.cfg.paths.remote_toggle_audio_script.clone();
                let sess = Arc::clone(&self.action_session);
                self.run_action(ctx, "Switching audio output…", move || {
                    match sess.exec(&conn, &script) {
                        Ok(_) => "Audio output switched".into(),
                        Err(e) => format!("Audio error: {e}"),
                    }
                });
            }
            let kvm_lbl = if st.deskflow_running { "Pause Mouse Share" } else { "Start Mouse Share" };
            let r_kvm = flat_button_icon(&mut cols[1], IconKind::Mouse, kvm_lbl, 27.0, st.deskflow_running, p);
            if keyboard_activated(&cols[1], &r_kvm) {
                let running = st.deskflow_running;
                let cfg_c = self.cfg.clone();
                self.run_action(ctx, "Updating KVM…", move || {
                    if running {
                        stop_deskflow()
                    } else {
                        start_deskflow_with_edge(&cfg_c, cfg_c.kvm_edge)
                    }
                });
            }
        });

        ui.add_space(6.0);

        // KVM edge row (with mouse icon)
        ui.horizontal(|ui| {
            let (ir, _) = ui.allocate_exact_size(egui::vec2(14.0, 23.0), egui::Sense::hover());
            draw_icon(ui.painter(), IconKind::Mouse, ir.center(), 11.5, p.text_faint);
            ui.label(egui::RichText::new("KVM Edge").size(11.3).color(p.text_muted));
            ui.add_space(8.0);
            for e in KvmEdge::all() {
                let r_e = flat_button_sized(ui, e.label(), 48.0, 23.0, self.cfg.kvm_edge == e, false, p);
                if keyboard_activated(ui, &r_e) {
                    self.cfg.kvm_edge = e;
                    self.save_config(&format!("KVM edge set to {}", e.label()));
                    let cfg_c = self.cfg.clone();
                    self.run_action(ctx, "Updating KVM edge…", move || {
                        start_deskflow_with_edge(&cfg_c, e)
                    });
                }
            }
        });

        ui.add_space(6.0);

        // HDMI resolution selector: auto-syncs from live xrandr on startup, on change, and every 5min
        let native_mode = effective_native_mode(&self.cfg, st);
        let fallback_native = if !native_mode.is_empty() && parse_mode_dims(&native_mode).is_some() {
            native_mode.clone()
        } else {
            "1366x768".to_string()
        };
        let live_hdmi_mode = if !st.hdmi_active_mode.is_empty() {
            st.hdmi_active_mode.as_str()
        } else if is_hdmi {
            st.phys_mode.as_str()
        } else {
            ""
        };
        let live_hdmi_res = if !st.hdmi_active_res.is_empty() {
            st.hdmi_active_res.as_str()
        } else if is_hdmi {
            st.resolution.as_str()
        } else {
            ""
        };
        let live_sig = (live_hdmi_mode.to_string(), live_hdmi_res.to_string());
        let periodic_due = self
            .res_last_sync
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(RES_SYNC_INTERVAL_SECS));
        let changed_remotely = self.res_last_sig != live_sig;
        if st.ssh_online
            && !live_hdmi_mode.is_empty()
            && self.res_staged.is_none()
            && self.res_confirm.is_none()
            && (periodic_due || changed_remotely)
            && let Some((mode, scale_idx)) =
                infer_hdmi_res_state_with_presets(live_hdmi_mode, live_hdmi_res, &fallback_native)
        {
            self.res_applied = ResConfig { mode, scale_idx };
            self.res_last_sig = live_sig;
            self.res_last_sync = Some(Instant::now());
        }

        let active_cfg = self
            .res_staged
            .clone()
            .unwrap_or_else(|| self.res_applied.clone());
        let selected_base = if active_cfg.mode == "native" {
            fallback_native.clone()
        } else {
            active_cfg.mode.clone()
        };
        let presets = scale_presets_for_base(&selected_base);
        let cur_idx = active_cfg.scale_idx.min(presets.len() - 1);
        let mut scale_idx_f = cur_idx as f32;
        let cur_preset = &presets[cur_idx];
        let cur_scale_lbl = cur_preset.label;
        // Show exact live HDMI framebuffer when idle; preview target dimensions while staging
        let eff_txt = if self.res_staged.is_none() && parse_mode_dims(live_hdmi_res).is_some() {
            live_hdmi_res.replace('x', "×")
        } else {
            preset_effective_dims(&selected_base, cur_preset)
                .map(|(w, h)| format!("{w}×{h}"))
                .unwrap_or_else(|| selected_base.replace('x', "×"))
        };

        // Build dropdown options: (value, primary_label, secondary_dim)
        let mut mode_options: Vec<(String, String, String)> = vec![(
            "native".to_string(),
            "Native".to_string(),
            fallback_native.replace('x', "×"),
        )];
        let mut seen_modes: Vec<String> = vec![fallback_native.clone()];
        let alt_mode = self.cfg.paths.alt_mode.trim().to_string();
        if !alt_mode.is_empty()
            && !seen_modes.iter().any(|m| m == &alt_mode)
            && (!st.ssh_online || st.alt_supported)
        {
            mode_options.push((
                alt_mode.clone(),
                format_mode_label(&alt_mode),
                alt_mode.replace('x', "×"),
            ));
            seen_modes.push(alt_mode.clone());
        }
        if !st.hdmi_modes.is_empty() {
            for m in &st.hdmi_modes {
                if mode_options.len() >= 10 {
                    break;
                }
                if seen_modes.iter().any(|x| x == m) {
                    continue;
                }
                if let Some((w, _)) = parse_mode_dims(m)
                    && w >= 1024
                {
                    let lbl = format_mode_label(m);
                    let dim = m.replace('x', "×");
                    let (primary, detail) = if lbl == *m {
                        (dim, String::new())
                    } else {
                        (lbl, dim)
                    };
                    mode_options.push((m.clone(), primary, detail));
                    seen_modes.push(m.clone());
                }
            }
        } else {
            for m in ["1920x1080", "1600x900", "1280x720"] {
                if !seen_modes.iter().any(|x| x == m) {
                    mode_options.push((
                        m.to_string(),
                        format_mode_label(m),
                        m.replace('x', "×"),
                    ));
                    seen_modes.push(m.to_string());
                }
            }
        }
        let closed_lbl = if active_cfg.mode == "native" {
            "Native".to_string()
        } else {
            format_mode_label(&active_cfg.mode)
        };

        let mut new_staged: Option<ResConfig> = None;
        let mut do_apply = false;
        let mut do_keep = false;
        let mut do_revert = false;

        ui.horizontal(|ui| {
            let (ir, _) = ui.allocate_exact_size(egui::vec2(14.0, 23.0), egui::Sense::hover());
            draw_icon(ui.painter(), IconKind::Res, ir.center(), 11.5, p.text_faint);
            ui.label(egui::RichText::new("HDMI Res").size(11.3).color(p.text_muted));
            ui.add_space(6.0);

            // Fixed-width dynamic effective resolution readout (zero UI shift)
            let (lrect, lresp) =
                ui.allocate_exact_size(egui::vec2(66.0, 23.0), egui::Sense::hover());
            ui.painter().text(
                egui::pos2(lrect.right(), lrect.center().y),
                egui::Align2::RIGHT_CENTER,
                &eff_txt,
                egui::FontId::proportional(11.0),
                p.text,
            );
            lresp.on_hover_text(format!("Effective desktop: {eff_txt} ({cur_scale_lbl})"));

            ui.add_space(6.0);

            // Snapping scale slider (1×, 1.25×, [1080p on sub-1080p 16:9], 1.5×, 2×)
            let slider_w = (ui.available_width() - 96.0).clamp(110.0, 210.0);
            ui.allocate_ui(egui::vec2(slider_w, 22.0), |ui| {
                let (_r, _key_changed) = slim_slider(
                    ui,
                    &mut scale_idx_f,
                    0.0,
                    (presets.len() - 1) as f32,
                    1.0,
                    false,
                    p,
                );
            });
            let next_scale_idx = (scale_idx_f.round() as usize).min(presets.len() - 1);
            if next_scale_idx != cur_idx {
                let mut c = active_cfg.clone();
                c.scale_idx = next_scale_idx;
                new_staged = Some(c);
            }

            // Right-aligned base resolution dropdown
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(val) = styled_dropdown(
                    ui,
                    "hdmi_base_res_combo",
                    &active_cfg.mode,
                    &closed_lbl,
                    &mode_options,
                    84.0,
                    p,
                ) && active_cfg.mode != val
                {
                    new_staged = Some(ResConfig {
                        mode: val.clone(),
                        scale_idx: if val == "native" {
                            active_cfg.scale_idx
                        } else {
                            0
                        },
                    });
                }
            });
        });

        if let Some(c) = new_staged {
            if c == self.res_applied && self.res_confirm.is_none() {
                self.res_staged = None;
            } else {
                self.res_staged = Some(c);
            }
        }

        // Contextual Windows-style bar: Apply when staged; Keep / Revert only during 15s countdown
        if let Some((prev_cfg, applied_at)) = self.res_confirm.clone() {
            let elapsed = applied_at.elapsed().as_secs();
            if elapsed >= RES_CONFIRM_SECS {
                do_revert = true;
            } else {
                let rem = RES_CONFIRM_SECS - elapsed;
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    ui.label(
                        egui::RichText::new(format!("Keep these settings? Reverting in {rem}s"))
                            .size(10.8)
                            .color(p.dot_audio),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let r_rev = flat_button_sized(ui, "Revert", 52.0, 21.0, false, true, p);
                        if keyboard_activated(ui, &r_rev) {
                            do_revert = true;
                        }
                        let r_keep = flat_button_sized(ui, "Keep", 52.0, 21.0, true, false, p);
                        if keyboard_activated(ui, &r_keep) {
                            do_keep = true;
                        }
                    });
                });
            }
            if do_keep {
                self.res_confirm = None;
                self.res_last_sync = None;
                self.set_message("Display settings kept");
            } else if do_revert {
                self.res_confirm = None;
                self.res_staged = None;
                self.res_last_sync = None;
                let use_auto = prev_cfg.mode == "native";
                let prev_base = if use_auto {
                    fallback_native.as_str()
                } else {
                    prev_cfg.mode.as_str()
                };
                let prev_presets = scale_presets_for_base(prev_base);
                let prev_p = &prev_presets[prev_cfg.scale_idx.min(prev_presets.len() - 1)];
                let cmd = build_hdmi_res_target_cmd(
                    &self.cfg,
                    &prev_cfg.mode,
                    use_auto,
                    prev_p.ratio,
                    prev_p.exact_dims,
                    96,
                );
                let conn = self.cfg.connection.clone();
                let sess = Arc::clone(&self.action_session);
                self.res_applied = prev_cfg.clone();
                let lbl = if use_auto {
                    fallback_native.clone()
                } else {
                    prev_cfg.mode.clone()
                };
                self.run_action(ctx, "Reverting HDMI resolution…", move || {
                    match sess.exec(&conn, &cmd) {
                        Ok(_) => format!("Reverted HDMI to {lbl}"),
                        Err(e) => format!("Revert error: {e}"),
                    }
                });
            }
        } else if let Some(staged) = self.res_staged.clone() {
            let s_base = if staged.mode == "native" {
                fallback_native.as_str()
            } else {
                staged.mode.as_str()
            };
            let s_presets = scale_presets_for_base(s_base);
            let s_p = &s_presets[staged.scale_idx.min(s_presets.len() - 1)];
            let s_lbl = s_p.label;
            let s_eff = preset_effective_dims(s_base, s_p)
                .map(|(w, h)| format!("{w}×{h}"))
                .unwrap_or_else(|| s_base.replace('x', "×"));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(20.0);
                ui.label(
                    egui::RichText::new(format!("Pending: {s_eff} ({s_lbl})"))
                        .size(10.8)
                        .color(p.text_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let r_app = flat_button_sized(ui, "Apply", 52.0, 21.0, true, false, p);
                    if keyboard_activated(ui, &r_app) {
                        do_apply = true;
                    }
                });
            });
            if do_apply {
                let prev = self.res_applied.clone();
                let use_auto = staged.mode == "native";
                let cmd = build_hdmi_res_target_cmd(
                    &self.cfg,
                    &staged.mode,
                    use_auto,
                    s_p.ratio,
                    s_p.exact_dims,
                    96,
                );
                let conn = self.cfg.connection.clone();
                let sess = Arc::clone(&self.action_session);
                self.res_applied = staged;
                self.res_staged = None;
                self.res_confirm = Some((prev, Instant::now()));
                let msg = format!("HDMI set to {s_eff} ({s_lbl})");
                self.run_action(ctx, "Applying HDMI resolution…", move || {
                    match sess.exec(&conn, &cmd) {
                        Ok(_) => msg,
                        Err(e) => format!("Res error: {e}"),
                    }
                });
            }
        }

        ui.add_space(6.0);

        // Laptop Panel mode row: Auto (off when HDMI connected) / On / Off override + live status badge
        ui.horizontal(|ui| {
            let (ir, _) = ui.allocate_exact_size(egui::vec2(14.0, 23.0), egui::Sense::hover());
            draw_icon(
                ui.painter(),
                IconKind::Monitor,
                ir.center(),
                11.5,
                if panel_on { p.dot_ok } else { p.text_faint },
            );
            ui.label(egui::RichText::new("Panel").size(11.3).color(p.text_muted));
            ui.add_space(26.0);
            for pm in PanelMode::all() {
                let w = if pm == PanelMode::Auto { 48.0 } else { 42.0 };
                let tip = match pm {
                    PanelMode::Auto => "Blank laptop panel when HDMI is connected; turn on when unplugged",
                    PanelMode::On => "Keep laptop panel on across all screen modes",
                    PanelMode::Off => "Keep laptop panel blank/off across all screen modes",
                };
                let r_pm = flat_button_sized(ui, pm.label(), w, 23.0, self.cfg.panel_mode == pm, false, p)
                    .on_hover_text(tip);
                if keyboard_activated(ui, &r_pm) {
                    self.cfg.panel_mode = pm;
                    self.save_config(&format!("Laptop panel: {}", pm.label()));
                    let cmd = build_panel_apply_cmd(&self.cfg, pm);
                    let conn = self.cfg.connection.clone();
                    let sess = Arc::clone(&self.action_session);
                    let ok_msg = format!("Laptop panel set to {}", pm.label());
                    self.run_action(ctx, "Updating laptop panel…", move || {
                        match sess.exec(&conn, &cmd) {
                            Ok(_) => ok_msg,
                            Err(e) => format!("Panel error: {e}"),
                        }
                    });
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let badge = format_panel_badge(self.cfg.panel_mode, panel_on, st.ssh_online);
                ui.label(
                    egui::RichText::new(badge)
                        .size(10.6)
                        .color(if !st.ssh_online { p.text_faint } else if panel_on { p.text } else { p.text_muted }),
                );
                let (dr, _) = ui.allocate_exact_size(egui::vec2(6.0, 12.0), egui::Sense::hover());
                ui.painter().circle_filled(
                    dr.center(),
                    2.6,
                    if !st.ssh_online {
                        p.dot_idle
                    } else if panel_on {
                        p.dot_ok
                    } else {
                        p.dot_idle
                    },
                );
            });
        });

        ui.add_space(7.0);
        hairline(ui, p);
        ui.add_space(7.0);

        section_label(ui, "LAUNCH ON REMOTE", p);
        ui.add_space(4.0);

        let visible_launchers: Vec<_> = self
            .cfg
            .launchers
            .iter()
            .filter(|l| !l.name.trim().is_empty() && !l.command.trim().is_empty())
            .take(4)
            .cloned()
            .collect();

        if visible_launchers.is_empty() {
            ui.label(
                egui::RichText::new("No launchers configured — add them in Settings → Apps & KVM")
                    .size(11.0)
                    .color(p.text_faint),
            );
        } else {
            let env = self.cfg.connection.remote_env_prefix();
            for chunk in visible_launchers.chunks(2) {
                ui.columns(2, |cols| {
                    for (idx, item) in chunk.iter().enumerate() {
                        let icon = infer_launcher_icon(&item.name);
                        let r_l = flat_button_icon(
                            &mut cols[idx],
                            icon,
                            &truncate_chars(&item.name, 20),
                            29.0,
                            false,
                            p,
                        );
                        if keyboard_activated(&cols[idx], &r_l) {
                            let conn = self.cfg.connection.clone();
                            let sess = Arc::clone(&self.action_session);
                            let cmd_s = format!(
                                "{env}; nohup {} </dev/null >/dev/null 2>&1 &",
                                item.command
                            );
                            let name = item.name.clone();
                            self.run_action(ctx, &format!("Opening {name}…"), move || {
                                match sess.exec(&conn, &cmd_s) {
                                    Ok(_) => format!("{name} opened"),
                                    Err(e) => format!("{name} error: {e}"),
                                }
                            });
                        }
                    }
                });
                ui.add_space(4.0);
            }
        }
    }

    fn render_tasks_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
        if let Some((_, ts)) = self.armed_kill
            && ts.elapsed() >= Duration::from_secs(4)
        {
            self.armed_kill = None;
        }
        // Refresh the process list at most once per second, even in Realtime (`RT`) mode
        self.trigger_task_poll(ctx, false);

        let cur_snap_ver = self.tasks_version.load(Ordering::Acquire);
        if cur_snap_ver != self.cached_task_snap_ver {
            if let Ok(g) = self.tasks_data.lock() {
                self.cached_task_snap = g.clone();
                self.cached_task_snap_ver = cur_snap_ver;
            }
        }
        let now_secs = self.tasks_epoch.elapsed().as_secs_f64();
        let show_ram_pct = self.task_sort == TaskSort::Mem;
        let cores = self.cached_task_snap.cpu_cores.max(1);

        // Row 1: Remote/Local toggle + live RAM/Load + Refresh
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for tgt in [TaskTarget::Remote, TaskTarget::Local] {
                let r_t = flat_button_sized(ui, tgt.label(), 54.0, 23.0, self.task_target == tgt, false, p);
                if keyboard_activated(ui, &r_t) && self.task_target != tgt {
                    self.task_target = tgt;
                    self.reset_task_telemetry();
                    self.trigger_task_poll(ctx, false);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Only show "…" while a user-initiated Refresh click / F5 is in flight
                let manual_busy = self.manual_task_refresh.load(Ordering::Relaxed);
                let lbl = if manual_busy { "…" } else { "Refresh" };
                let r_ref = flat_button_sized(ui, lbl, 54.0, 23.0, false, false, p);
                if keyboard_activated(ui, &r_ref) {
                    self.trigger_task_poll(ctx, true);
                }
            });
        });

        ui.add_space(5.0);

        // 60-second CPU & RAM graph (+ optional dedicated TDP / Power row when enabled in Settings)
        let tdp_live = if self.cfg.show_tdp_monitor {
            self.tasks_data.lock().ok().map(|g| {
                (
                    g.tdp_source.clone(),
                    g.tdp_detail.clone(),
                    g.tdp_limit_watts,
                    g.tdp_unavailable_reason.clone(),
                )
            })
        } else {
            None
        };
        if let Ok(history) = self.tasks_history.lock() {
            let graph_now = history.latest().map(|s| s.time_secs).unwrap_or(now_secs);
            let meta = tdp_live.as_ref().map(|(src, detail, lim, reason)| TdpGraphMeta {
                source: src.as_str(),
                detail: detail.as_str(),
                limit_watts: *lim,
                unavailable_reason: reason.as_deref(),
            });
            usage_graph_with_tdp(ui, &history, graph_now, 80.0, meta, p);
        }

        ui.add_space(5.0);

        // Row 2: Search + Apps/All + Tree/Flat + CPU Rel/Abs + Sort (CPU|MEM|PID)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let resp = compact_input(ui, &mut self.task_query, 198.0, "Filter / PID…", false, p);
            if self.focus_task_search {
                resp.request_focus();
                self.focus_task_search = false;
            }
            if resp.has_focus()
                && !self.task_query.is_empty()
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                self.task_query.clear();
                self.task_scroll_gen = self.task_scroll_gen.wrapping_add(1);
            }
            if resp.changed() {
                self.task_scroll_gen = self.task_scroll_gen.wrapping_add(1);
            }
            let scope_lbl = if self.task_apps_only { "Apps" } else { "All" };
            let r_sc = flat_button_sized(ui, scope_lbl, 38.0, 23.0, self.task_apps_only, false, p)
                .on_hover_text("Toggle user apps vs all processes");
            if keyboard_activated(ui, &r_sc) {
                self.task_apps_only = !self.task_apps_only;
                self.task_scroll_gen = self.task_scroll_gen.wrapping_add(1);
            }
            let view_lbl = if self.task_tree_view { "Tree" } else { "Flat" };
            let r_vw = flat_button_sized(ui, view_lbl, 38.0, 23.0, self.task_tree_view, false, p)
                .on_hover_text("Group by parent process tree (PPID) or show flat list");
            if keyboard_activated(ui, &r_vw) {
                self.task_tree_view = !self.task_tree_view;
                self.task_scroll_gen = self.task_scroll_gen.wrapping_add(1);
            }
            let r_cm = flat_button_sized(
                ui,
                self.task_cpu_mode.label(),
                36.0,
                23.0,
                self.task_cpu_mode == CpuDisplayMode::Absolute,
                false,
                p,
            )
            .on_hover_text(self.task_cpu_mode.tooltip());
            if keyboard_activated(ui, &r_cm) {
                self.task_cpu_mode = self.task_cpu_mode.toggle();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for s in [TaskSort::Pid, TaskSort::Mem, TaskSort::Cpu] {
                    let r_s = flat_button_sized(ui, s.label(), 38.0, 23.0, self.task_sort == s, false, p);
                    if keyboard_activated(ui, &r_s) {
                        self.task_sort = s;
                        self.task_scroll_gen = self.task_scroll_gen.wrapping_add(1);
                    }
                }
            });
        });

        ui.add_space(5.0);

        // Column offsets right-anchor numeric columns so widening expands `PROCESS` names
        let cols = task_columns(ui.available_width(), show_ram_pct);
        let (x_pid, x_cpu, x_ram, x_rampct, name_chars) =
            (cols.x_pid, cols.x_cpu, cols.x_ram, cols.x_rampct, cols.name_chars);
        let cpu_hdr = if self.task_cpu_mode == CpuDisplayMode::Absolute {
            "CPU*"
        } else {
            "CPU%"
        };

        // Header row
        let (hrect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), egui::Sense::hover());
        let hp = ui.painter();
        let hy = hrect.center().y;
        hp.text(egui::pos2(hrect.left() + 4.0, hy), egui::Align2::LEFT_CENTER, "PROCESS", egui::FontId::proportional(9.4), p.text_faint);
        hp.text(egui::pos2(hrect.left() + x_pid, hy), egui::Align2::LEFT_CENTER, "PID", egui::FontId::proportional(9.4), p.text_faint);
        hp.text(egui::pos2(hrect.left() + x_cpu, hy), egui::Align2::LEFT_CENTER, cpu_hdr, egui::FontId::proportional(9.4), p.text_faint);
        hp.text(egui::pos2(hrect.left() + x_ram, hy), egui::Align2::LEFT_CENTER, "RAM", egui::FontId::proportional(9.4), p.text_faint);
        if let Some(xp) = x_rampct {
            hp.text(egui::pos2(hrect.left() + xp, hy), egui::Align2::LEFT_CENTER, "%RAM", egui::FontId::proportional(9.4), p.accent);
        }
        hp.text(egui::pos2(hrect.right() - 16.0, hy), egui::Align2::RIGHT_CENTER, "ACT", egui::FontId::proportional(9.4), p.text_faint);
        hairline(ui, p);

        if let Some(err) = &self.cached_task_snap.error {
            ui.add_space(20.0);
            ui.label(
                egui::RichText::new(truncate_chars(err, 90))
                    .size(11.3)
                    .color(p.danger),
            );
            return;
        }

        // Rebuild process tree/list only when snapshot or filter/view/expand state actually changed
        let cache_key = TaskCacheKey {
            snap_ver: self.cached_task_snap_ver,
            expanded_ver: self.task_expanded_ver,
            target: self.task_target,
            apps_only: self.task_apps_only,
            tree_view: self.task_tree_view,
            sort: self.task_sort,
            query: self.task_query.clone(),
            ssh_host: self.cfg.connection.ssh_host.clone(),
        };
        if self.cached_task_key.as_ref() != Some(&cache_key) {
            self.cached_task_rows = if self.task_tree_view {
                build_process_tree(
                    &self.cached_task_snap.entries,
                    self.task_target,
                    &self.cfg.connection.ssh_host,
                    self.task_apps_only,
                    &self.task_query,
                    self.task_sort,
                    &self.task_expanded,
                )
                .into_iter()
                .map(|r| CachedDispRow {
                    pid: r.pid,
                    name: r.name,
                    depth: r.depth,
                    has_children: r.has_children,
                    is_expanded: r.is_expanded,
                    child_count: r.child_count,
                    cpu_pct: r.cpu_pct,
                    mem_mb: r.mem_mb,
                    is_last_sibling: r.is_last_sibling,
                    ancestor_continuations: r.ancestor_continuations,
                })
                .collect()
            } else {
                filter_and_sort(
                    &self.cached_task_snap.entries,
                    self.task_target,
                    &self.cfg.connection.ssh_host,
                    self.task_apps_only,
                    &self.task_query,
                    self.task_sort,
                )
                .into_iter()
                .map(|e| CachedDispRow {
                    pid: e.pid,
                    name: e.name.clone(),
                    depth: 0,
                    has_children: false,
                    is_expanded: false,
                    child_count: 0,
                    cpu_pct: e.cpu_pct,
                    mem_mb: e.mem_mb,
                    is_last_sibling: false,
                    ancestor_continuations: Vec::new(),
                })
                .collect()
            };
            self.cached_task_key = Some(cache_key);
        }
        let rows = &self.cached_task_rows;
        let mem_total_mb = self.cached_task_snap.mem_total_mb;

        let row_h = 28.0_f32;
        let row_slot_h = row_h + 1.0; // row + 1px hairline
        let footer_reserve = 25.0_f32; // 4px pad + 1px hairline + 4px pad + 16px count row
        let list_h = (ui.available_height() - footer_reserve).max(112.0);
        let total = rows.len();

        let mut kill_request: Option<(u32, bool)> = None;
        let mut toggle_expand: Option<(u32, TreeAction)> = None;

        if total == 0 {
            let (empty_rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), list_h), egui::Sense::hover());
            ui.painter().text(
                empty_rect.center(),
                egui::Align2::CENTER_CENTER,
                "No matching processes",
                egui::FontId::proportional(11.0),
                p.text_faint,
            );
        } else {
            ui.scope(|ui| {
                apply_slim_scroll_style(ui, p);
                egui::ScrollArea::vertical()
                    .id_salt(("tasks_scroll", self.task_scroll_gen))
                    .auto_shrink([false, false])
                    .max_height(list_h)
                    .show_rows(ui, row_slot_h, total, |ui, row_range| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for idx in row_range {
                            let entry = &rows[idx];
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), row_h),
                                egui::Sense::hover(),
                            );
                            let hovered = ui.rect_contains_pointer(rect);
                            if hovered {
                                ui.painter().rect_filled(rect, 3.0_f32, p.row_hover);
                            }

                            let text_y = rect.center().y;
                            let visual_depth = entry.depth.min(4);
                            let indent = visual_depth as f32 * 11.0;

                            // Subtle hierarchical guide lines for expanded children
                            if self.task_tree_view && visual_depth > 0 {
                                let gp = ui.painter();
                                let guide_st = egui::Stroke::new(1.0_f32, p.hairline);
                                for lvl in 0..visual_depth.saturating_sub(1) {
                                    if entry.ancestor_continuations.get(lvl).copied().unwrap_or(false) {
                                        let gx = rect.left() + 8.0 + lvl as f32 * 11.0;
                                        gp.line_segment(
                                            [egui::pos2(gx, rect.top()), egui::pos2(gx, rect.bottom())],
                                            guide_st,
                                        );
                                    }
                                }
                                let bx = rect.left() + 8.0 + (visual_depth - 1) as f32 * 11.0;
                                let bot_y = if entry.is_last_sibling {
                                    text_y
                                } else {
                                    rect.bottom()
                                };
                                gp.line_segment(
                                    [egui::pos2(bx, rect.top()), egui::pos2(bx, bot_y)],
                                    guide_st,
                                );
                                gp.line_segment(
                                    [egui::pos2(bx, text_y), egui::pos2(bx + 7.0, text_y)],
                                    guide_st,
                                );
                            }

                            // Expand/collapse disclosure chevron (click, Enter/Space, Right/Left arrows)
                            let mut label_x = rect.left() + 4.0 + indent;
                            if self.task_tree_view && entry.has_children {
                                let chev_rect = egui::Rect::from_min_size(
                                    egui::pos2(rect.left() + 1.0 + indent, text_y - 10.0),
                                    egui::vec2(16.0, 20.0),
                                );
                                ui.allocate_new_ui(
                                    egui::UiBuilder::new().max_rect(chev_rect),
                                    |ui| {
                                        let (_, act) =
                                            tree_disclosure_btn(ui, entry.is_expanded, p);
                                        if act != TreeAction::None {
                                            toggle_expand = Some((entry.pid, act));
                                        }
                                    },
                                );
                                label_x = rect.left() + 19.0 + indent;
                            } else if self.task_tree_view && entry.depth == 0 {
                                label_x = rect.left() + 18.0;
                            }

                            let avail_name_chars = name_chars.saturating_sub(visual_depth * 2).max(6);
                            let display_name = if self.task_tree_view && entry.has_children {
                                let suffix = format!(" ({})", entry.child_count);
                                let base_max = avail_name_chars.saturating_sub(suffix.len()).max(5);
                                format!("{}{}", truncate_chars(&entry.name, base_max), suffix)
                            } else {
                                truncate_chars(&entry.name, avail_name_chars)
                            };

                            let painter = ui.painter();
                            painter.text(
                                egui::pos2(label_x, text_y),
                                egui::Align2::LEFT_CENTER,
                                display_name,
                                egui::FontId::proportional(11.1),
                                if entry.has_children { p.text } else { p.text_muted },
                            );
                            painter.text(
                                egui::pos2(rect.left() + x_pid, text_y),
                                egui::Align2::LEFT_CENTER,
                                entry.pid.to_string(),
                                egui::FontId::proportional(10.3),
                                p.text_faint,
                            );
                            let cpu_s = format_cpu_value(entry.cpu_pct, cores, self.task_cpu_mode);
                            let hot_cpu = match self.task_cpu_mode {
                                CpuDisplayMode::Relative => {
                                    entry.cpu_pct.unwrap_or(0.0) / cores as f32 >= 15.0
                                }
                                CpuDisplayMode::Absolute => entry.cpu_pct.unwrap_or(0.0) >= 50.0,
                            };
                            painter.text(
                                egui::pos2(rect.left() + x_cpu, text_y),
                                egui::Align2::LEFT_CENTER,
                                cpu_s,
                                egui::FontId::proportional(10.3),
                                if hot_cpu { p.danger } else { p.text_muted },
                            );
                            painter.text(
                                egui::pos2(rect.left() + x_ram, text_y),
                                egui::Align2::LEFT_CENTER,
                                format_mem_mb(entry.mem_mb),
                                egui::FontId::proportional(10.3),
                                p.text_muted,
                            );
                            let is_armed = self
                                .armed_kill
                                .map(|(pid, _)| pid == entry.pid)
                                .unwrap_or(false);
                            if let Some(xp) = x_rampct
                                && !is_armed
                            {
                                painter.text(
                                    egui::pos2(rect.left() + xp, text_y),
                                    egui::Align2::LEFT_CENTER,
                                    format_ram_pct(entry.mem_mb, mem_total_mb),
                                    egui::FontId::proportional(10.2),
                                    p.accent,
                                );
                            }

                            // Inline 2-click kill confirm (Kill -> Stop | Force), clear of overlay scrollbar
                            let btn_area = egui::Rect::from_min_max(
                                egui::pos2(rect.right() - 104.0, rect.top() + 3.5),
                                egui::pos2(rect.right() - 14.0, rect.bottom() - 3.5),
                            );
                            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(btn_area), |ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 3.0;
                                        if is_armed {
                                            let r_force = flat_button_sized(
                                                ui, "Force", 42.0, 20.0, false, true, p,
                                            );
                                            if keyboard_activated(ui, &r_force) {
                                                kill_request = Some((entry.pid, true));
                                                self.armed_kill = None;
                                            }
                                            let r_stop = flat_button_sized(
                                                ui, "Stop", 42.0, 20.0, true, false, p,
                                            );
                                            if self.focus_armed_stop {
                                                r_stop.request_focus();
                                                self.focus_armed_stop = false;
                                            }
                                            if keyboard_activated(ui, &r_stop) {
                                                kill_request = Some((entry.pid, false));
                                                self.armed_kill = None;
                                            }
                                        } else {
                                            let r_kill = flat_button_sized(
                                                ui, "Kill", 44.0, 20.0, false, true, p,
                                            );
                                            if keyboard_activated(ui, &r_kill) {
                                                self.armed_kill = Some((entry.pid, Instant::now()));
                                                self.focus_armed_stop = true;
                                            }
                                        }
                                    },
                                );
                            });
                            if idx + 1 < total {
                                hairline(ui, p);
                            }
                        }
                    });
            });
        }

        if let Some((pid, act)) = toggle_expand {
            let changed = match act {
                TreeAction::Toggle => {
                    if !self.task_expanded.remove(&pid) {
                        self.task_expanded.insert(pid);
                    }
                    true
                }
                TreeAction::Expand => self.task_expanded.insert(pid),
                TreeAction::Collapse => self.task_expanded.remove(&pid),
                TreeAction::None => false,
            };
            if changed {
                self.task_expanded_ver = self.task_expanded_ver.wrapping_add(1);
            }
        }

        if let Some((pid, force)) = kill_request {
            let target = self.task_target;
            let conn = self.cfg.connection.clone();
            let st = Arc::clone(&self.status);
            let data = Arc::clone(&self.tasks_data);
            let ver = Arc::clone(&self.tasks_version);
            let prev_stat_arc = Arc::clone(&self.tasks_prev_stat);
            let prev_list_stat_arc = Arc::clone(&self.tasks_prev_list_stat);
            let prev_ticks_arc = Arc::clone(&self.tasks_prev_ticks);
            let act_sess = Arc::clone(&self.action_session);
            let tel_sess = Arc::clone(&self.task_session);
            let local_tracker = Arc::clone(&self.local_tracker);
            let ctx_c = ctx.clone();
            self.set_message(format!("Killing PID {pid}…"));
            thread::spawn(move || {
                let res = kill_process_via(target, &conn, pid, force, Some(&act_sess));
                let msg = match res {
                    Ok(m) => m,
                    Err(e) => format!("Kill error: {e}"),
                };
                if let Ok(mut s) = st.lock() {
                    s.last_message = msg;
                    s.message_at = Some(Instant::now());
                }
                thread::sleep(Duration::from_millis(200));
                let snap = match target {
                    TaskTarget::Remote => {
                        let prev = prev_list_stat_arc.lock().ok().and_then(|g| *g);
                        let prev_t = prev_ticks_arc.lock().ok().and_then(|g| g.clone());
                        let s = fetch_remote_tasks_with_bundle(
                            &conn,
                            prev,
                            prev_t.as_ref(),
                            None,
                            false,
                            Some(&tel_sess),
                        );
                        if let Some(st) = s.cpu_stat {
                            if let Ok(mut g) = prev_stat_arc.lock() {
                                *g = Some(st);
                            }
                            if let Ok(mut g) = prev_list_stat_arc.lock() {
                                *g = Some(st);
                            }
                        }
                        if !s.proc_ticks.is_empty()
                            && let Ok(mut g) = prev_ticks_arc.lock()
                        {
                            *g = Some(s.proc_ticks.clone());
                        }
                        s
                    }
                    TaskTarget::Local => local_tracker
                        .lock()
                        .map(|mut t| t.sample_snapshot())
                        .unwrap_or_default(),
                };
                if let Ok(mut g) = data.lock() {
                    *g = snap;
                }
                ver.fetch_add(1, Ordering::Release);
                ctx_c.request_repaint();
            });
        }

        ui.add_space(4.0);
        hairline(ui, p);
        ui.add_space(4.0);

        // Minimal non-paginated count strip
        ui.horizontal(|ui| {
            let info = match total {
                0 => "No matching processes".to_string(),
                1 => "1 process".to_string(),
                n => format!("{n} processes"),
            };
            ui.label(egui::RichText::new(info).size(10.4).color(p.text_muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mode = if self.task_tree_view { "Tree" } else { "Flat" };
                ui.label(
                    egui::RichText::new(format!("{} · {mode}", self.task_target.label()))
                        .size(10.0)
                        .color(p.text_faint),
                );
            });
        });
    }

    fn render_settings_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
        // Sub-section segmented row (keyboard Enter/Space + Left/Right when focused)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let w = (ui.available_width() - 8.0) / 3.0;
            let sections = SettingsSection::all();
            for (idx, sec) in sections.iter().copied().enumerate() {
                let r_sec = flat_button_sized(
                    ui,
                    sec.label(),
                    w,
                    26.0,
                    self.settings_section == sec,
                    false,
                    p,
                );
                if self.focus_settings_sec == Some(sec) {
                    r_sec.request_focus();
                    self.focus_settings_sec = None;
                }
                if r_sec.gained_focus() {
                    ui.ctx().request_repaint();
                }
                if r_sec.has_focus() {
                    ui.memory_mut(|m| {
                        m.set_focus_lock_filter(
                            r_sec.id,
                            egui::EventFilter {
                                horizontal_arrows: true,
                                ..Default::default()
                            },
                        );
                    });
                    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)) {
                        let next = sections[(idx + 1) % sections.len()];
                        self.settings_section = next;
                        self.focus_settings_sec = Some(next);
                    } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)) {
                        let prev = sections[(idx + sections.len() - 1) % sections.len()];
                        self.settings_section = prev;
                        self.focus_settings_sec = Some(prev);
                    }
                }
                if keyboard_activated(ui, &r_sec) {
                    self.settings_section = sec;
                }
            }
        });

        ui.add_space(8.0);
        hairline(ui, p);

        match self.settings_section {
            SettingsSection::Appearance => {
                // Theme
                let mut dark = self.cfg.theme_dark;
                settings_list_row(ui, "Theme", "Dark or light interface palette", p, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let r_l = flat_button_sized(ui, "Light", 54.0, 24.0, !dark, false, p);
                    if keyboard_activated(ui, &r_l) {
                        dark = false;
                    }
                    let r_d = flat_button_sized(ui, "Dark", 54.0, 24.0, dark, false, p);
                    if keyboard_activated(ui, &r_d) {
                        dark = true;
                    }
                });
                if dark != self.cfg.theme_dark {
                    self.cfg.theme_dark = dark;
                    self.dwm_dirty = true;
                    self.visuals_dirty = true;
                    self.save_config(if dark { "Theme: Dark" } else { "Theme: Light" });
                }

                // Material / Backdrop
                let mut next_bd = self.cfg.backdrop;
                settings_list_row(
                    ui,
                    "Window Material",
                    "Mica, frosted Acrylic, or flat Solid",
                    p,
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for b in BackdropKind::all().into_iter().rev() {
                            let r_b = flat_button_sized(ui, b.label(), 54.0, 24.0, next_bd == b, false, p);
                            if keyboard_activated(ui, &r_b) {
                                next_bd = b;
                            }
                        }
                    },
                );
                if next_bd != self.cfg.backdrop {
                    self.cfg.backdrop = next_bd;
                    self.dwm_dirty = true;
                    self.save_config(&format!("Material: {}", next_bd.label()));
                }

                // Acrylic Blur level (Off = clear glass, Light = reduced BlurBehind, Full = heavy Acrylic)
                let mut next_blur = self.cfg.acrylic_blur;
                settings_list_row(
                    ui,
                    "Acrylic Blur",
                    "Applies when material is set to Acrylic",
                    p,
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for bl in BlurLevel::all().into_iter().rev() {
                            let r_bl = flat_button_sized(ui, bl.label(), 54.0, 24.0, next_blur == bl, false, p);
                            if keyboard_activated(ui, &r_bl) {
                                next_blur = bl;
                            }
                        }
                    },
                );
                if next_blur != self.cfg.acrylic_blur {
                    self.cfg.acrylic_blur = next_blur;
                    self.dwm_dirty = true;
                    self.save_config(&format!("Acrylic blur: {}", next_blur.label()));
                }

                // Transparency / Tint opacity (arrow step ±2%)
                let mut op = self.cfg.tint_opacity as f32;
                let mut save_op = false;
                settings_list_row(
                    ui,
                    "Tint Opacity",
                    "Acrylic glass opacity (lower = clearer)",
                    p,
                    |ui| {
                        ui.label(
                            egui::RichText::new(format!("{}%", op.round() as u32))
                                .size(11.0)
                                .color(p.text_muted),
                        );
                        ui.add_space(6.0);
                        ui.allocate_ui(egui::vec2(126.0, 22.0), |ui| {
                            let (r, key_changed) = slim_slider(ui, &mut op, 20.0, 96.0, 2.0, false, p);
                            if key_changed || r.drag_stopped() || r.clicked() {
                                save_op = true;
                            }
                        });
                    },
                );
                let clamped = op.round().clamp(20.0, 95.0) as u8;
                if clamped != self.cfg.tint_opacity {
                    self.cfg.tint_opacity = clamped;
                }
                if save_op {
                    self.save_config(&format!("Tint opacity: {}%", self.cfg.tint_opacity));
                }

                // Always on top
                let mut on_top = self.cfg.always_on_top;
                settings_list_row(
                    ui,
                    "Always on Top",
                    "Keep hub floating above other windows",
                    p,
                    |ui| {
                        toggle_switch(ui, &mut on_top, p);
                    },
                );
                if on_top != self.cfg.always_on_top {
                    self.cfg.always_on_top = on_top;
                    self.dwm_dirty = true;
                    self.save_config(if on_top {
                        "Always on top enabled"
                    } else {
                        "Always on top disabled"
                    });
                }

                // LAN Audio stream receiver
                let mut lan_audio = self.cfg.lan_audio_enabled;
                settings_list_row(
                    ui,
                    "LAN Audio Receiver",
                    "Stream remote PCM audio to Windows",
                    p,
                    |ui| {
                        toggle_switch(ui, &mut lan_audio, p);
                    },
                );
                if lan_audio != self.cfg.lan_audio_enabled {
                    self.cfg.lan_audio_enabled = lan_audio;
                    self.save_config(if lan_audio {
                        "LAN audio enabled"
                    } else {
                        "LAN audio disabled"
                    });
                }

                // Poll interval (persistent socket + adaptive latest-wins snapping slider)
                const POLL_PRESETS: &[(u64, &str, &str)] = &[
                    (100, "RT", "Realtime 0.1s (100ms) adaptive latest-wins polling"),
                    (1_000, "1s", "Every 1 second"),
                    (3_000, "3s", "Every 3 seconds"),
                    (5_000, "5s", "Every 5 seconds"),
                    (10_000, "10s", "Every 10 seconds"),
                    (30_000, "30s", "Every 30 seconds"),
                    (60_000, "1m", "Every 1 minute"),
                ];
                let cur_idx = POLL_PRESETS
                    .iter()
                    .position(|(ms, _, _)| *ms == self.cfg.poll_interval_ms)
                    .unwrap_or(2);
                let mut idx_f = cur_idx as f32;
                let mut save_poll = false;
                settings_list_row(
                    ui,
                    "Poll Interval",
                    "Adaptive latest-wins socket polling",
                    p,
                    |ui| {
                        let (_, lbl, tip) = POLL_PRESETS[cur_idx];
                        let (lrect, lresp) = ui.allocate_exact_size(
                            egui::vec2(28.0, 22.0),
                            egui::Sense::hover(),
                        );
                        ui.painter().text(
                            egui::pos2(lrect.right(), lrect.center().y),
                            egui::Align2::RIGHT_CENTER,
                            lbl,
                            egui::FontId::proportional(11.0),
                            p.text_muted,
                        );
                        lresp.on_hover_text(tip);
                        ui.add_space(6.0);
                        ui.allocate_ui(egui::vec2(126.0, 22.0), |ui| {
                            let (r, key_changed) = slim_slider(
                                ui,
                                &mut idx_f,
                                0.0,
                                (POLL_PRESETS.len() - 1) as f32,
                                1.0,
                                false,
                                p,
                            );
                            let r = r.on_hover_text("RT · 1s · 3s · 5s · 10s · 30s · 1m");
                            if key_changed || r.drag_stopped() || r.clicked() {
                                save_poll = true;
                            }
                        });
                    },
                );
                let new_idx = (idx_f.round() as usize).min(POLL_PRESETS.len() - 1);
                let (new_ms, new_lbl, _) = POLL_PRESETS[new_idx];
                if new_ms != self.cfg.poll_interval_ms {
                    self.cfg.poll_interval_ms = new_ms;
                    self.cfg.poll_interval_secs = (new_ms / 1000).max(1);
                }
                if save_poll {
                    self.status_poller.set_base_interval_ms(self.cfg.poll_interval_ms);
                    self.task_poller.set_base_interval_ms(self.cfg.poll_interval_ms);
                    let toast_lbl = if self.cfg.poll_interval_ms == 100 {
                        "Realtime (0.1s)"
                    } else {
                        new_lbl
                    };
                    self.save_config(&format!("Poll interval: {toast_lbl}"));
                }

                // Optional TDP / Power (W) graph row in Tasks (disabled by default)
                let mut show_tdp = self.cfg.show_tdp_monitor;
                settings_list_row(
                    ui,
                    "TDP Monitor",
                    "Show power draw (W) graph row in Tasks",
                    p,
                    |ui| {
                        toggle_switch(ui, &mut show_tdp, p);
                    },
                );
                if show_tdp != self.cfg.show_tdp_monitor {
                    self.cfg.show_tdp_monitor = show_tdp;
                    self.show_tdp_flag.store(show_tdp, Ordering::Relaxed);
                    if let Ok(mut r) = self.tasks_prev_rapl.lock() {
                        *r = None;
                    }
                    if show_tdp {
                        self.trigger_task_poll(ctx, false);
                    }
                    self.save_config(if show_tdp {
                        "TDP monitor enabled"
                    } else {
                        "TDP monitor disabled"
                    });
                }

                // Config file actions
                let path_hint = truncate_chars(&self.config_path.to_string_lossy(), 36);
                settings_list_row(ui, "Config File", &path_hint, p, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let r_rst = flat_button_sized(ui, "Reset", 50.0, 24.0, false, true, p);
                    if keyboard_activated(ui, &r_rst) {
                        let def = AppConfig::default();
                        self.cfg = def.clone();
                        self.draft_cfg = def;
                        self.show_tdp_flag.store(self.cfg.show_tdp_monitor, Ordering::Relaxed);
                        self.audio_port_buf = self.cfg.connection.audio_port.to_string();
                        self.dwm_dirty = true;
                        self.visuals_dirty = true;
                        self.save_config("Reset to generic defaults");
                    }
                    let r_opn = flat_button_sized(ui, "Open", 50.0, 24.0, false, false, p);
                    if keyboard_activated(ui, &r_opn) {
                        open_folder(&self.config_path);
                    }
                });
            }

            SettingsSection::Connection => {
                settings_list_row(ui, "Hub Title", "Displayed in the titlebar", p, |ui| {
                    compact_input(ui, &mut self.draft_cfg.app_title, 200.0, "DeskKeep", false, p);
                });
                settings_list_row(ui, "SSH Host", "Format: user@ip-or-hostname", p, |ui| {
                    compact_input(
                        ui,
                        &mut self.draft_cfg.connection.ssh_host,
                        200.0,
                        "user@192.168.1.100",
                        false,
                        p,
                    );
                });
                settings_list_row(ui, "SSH Key Path", "Optional (blank uses default key)", p, |ui| {
                    compact_input(
                        ui,
                        &mut self.draft_cfg.connection.ssh_key_path,
                        200.0,
                        "C:\\...\\id_ed25519",
                        false,
                        p,
                    );
                });
                settings_list_row(ui, "Display & Xauth", "X11 target for remote commands", p, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    compact_input(
                        ui,
                        &mut self.draft_cfg.connection.xauthority,
                        144.0,
                        "$HOME/.Xauthority",
                        false,
                        p,
                    );
                    compact_input(ui, &mut self.draft_cfg.connection.display, 52.0, ":0", false, p);
                });
                settings_list_row(ui, "Audio Port", "TCP PCM stream port on remote host", p, |ui| {
                    compact_input(ui, &mut self.audio_port_buf, 90.0, "24801", false, p);
                });
                settings_list_row(
                    ui,
                    "Sunshine API",
                    "Optional URL for closing streams",
                    p,
                    |ui| {
                        compact_input(
                            ui,
                            &mut self.draft_cfg.connection.sunshine_api_url,
                            200.0,
                            "https://localhost:47990",
                            false,
                            p,
                        );
                    },
                );
                settings_list_row(ui, "Sunshine Auth", "User / password for /api/apps/close", p, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    compact_input(
                        ui,
                        &mut self.draft_cfg.connection.sunshine_pass,
                        98.0,
                        "Password",
                        true,
                        p,
                    );
                    compact_input(
                        ui,
                        &mut self.draft_cfg.connection.sunshine_user,
                        98.0,
                        "User",
                        false,
                        p,
                    );
                });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let r_test = flat_button_sized(ui, "Test SSH", 84.0, 28.0, false, false, p);
                    if keyboard_activated(ui, &r_test) {
                        let conn = self.draft_cfg.connection.clone();
                        let st = Arc::clone(&self.status);
                        let ctx_c = ctx.clone();
                        self.set_message("Testing SSH connection…");
                        thread::spawn(move || {
                            let msg = match run_ssh(&conn, "hostname && uname -r") {
                                Ok(out) => format!("SSH OK · {}", out.replace('\n', " ")),
                                Err(e) => format!("SSH failed: {e}"),
                            };
                            if let Ok(mut s) = st.lock() {
                                s.last_message = msg;
                                s.message_at = Some(Instant::now());
                            }
                            ctx_c.request_repaint();
                        });
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let r_save = flat_button_sized(ui, "Save & Apply", 104.0, 28.0, true, false, p);
                        if keyboard_activated(ui, &r_save) {
                            self.apply_draft_and_save(ctx);
                        }
                    });
                });
            }

            SettingsSection::AppsAndKvm => {
                settings_list_row(ui, "Deskflow Exe", "Path to deskflow-core.exe", p, |ui| {
                    compact_input(
                        ui,
                        &mut self.draft_cfg.paths.deskflow_core_exe,
                        206.0,
                        "deskflow-core.exe",
                        false,
                        p,
                    );
                });
                settings_list_row(ui, "Deskflow Dir", "Folder with deskflow-server.conf", p, |ui| {
                    compact_input(
                        ui,
                        &mut self.draft_cfg.paths.deskflow_config_dir,
                        206.0,
                        ".deskflow",
                        false,
                        p,
                    );
                });
                settings_list_row(ui, "Screen Names", "Local / Remote KVM names", p, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    compact_input(
                        ui,
                        &mut self.draft_cfg.paths.deskflow_remote_name,
                        101.0,
                        "Remote",
                        false,
                        p,
                    );
                    compact_input(
                        ui,
                        &mut self.draft_cfg.paths.deskflow_local_name,
                        101.0,
                        "Local",
                        false,
                        p,
                    );
                });
                settings_list_row(ui, "Launch Script", "PowerShell script for Moonlight", p, |ui| {
                    compact_input(
                        ui,
                        &mut self.draft_cfg.paths.moonlight_launch_script,
                        206.0,
                        "Launch-Remote.ps1",
                        false,
                        p,
                    );
                });
                settings_list_row(ui, "HDMI Modes", "Native (blank = auto) / Alt", p, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    compact_input(
                        ui,
                        &mut self.draft_cfg.paths.alt_mode,
                        101.0,
                        "1920x1080",
                        false,
                        p,
                    );
                    compact_input(
                        ui,
                        &mut self.draft_cfg.paths.native_mode,
                        101.0,
                        "auto (EDID)",
                        false,
                        p,
                    );
                });
                for i in 0..2 {
                    let lbl = format!("Launcher {}", i + 1);
                    settings_list_row(ui, &lbl, "Button label & remote command", p, |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        compact_input(
                            ui,
                            &mut self.draft_cfg.launchers[i].command,
                            116.0,
                            "command",
                            false,
                            p,
                        );
                        compact_input(
                            ui,
                            &mut self.draft_cfg.launchers[i].name,
                            86.0,
                            "Name",
                            false,
                            p,
                        );
                    });
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let r_cfg = flat_button_sized(ui, "Open Config", 92.0, 28.0, false, false, p);
                    if keyboard_activated(ui, &r_cfg) {
                        open_folder(&self.config_path);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let r_save = flat_button_sized(ui, "Save & Apply", 104.0, 28.0, true, false, p);
                        if keyboard_activated(ui, &r_save) {
                            self.apply_draft_and_save(ctx);
                        }
                    });
                });
            }
        }
    }
}

impl eframe::App for RemoteHubApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        UI_SCALE_BITS.store(ctx.pixels_per_point().to_bits(), Ordering::Relaxed);
        if self.dwm_dirty {
            apply_window_style(
                frame,
                self.cfg.theme_dark,
                self.cfg.backdrop,
                self.cfg.acrylic_blur,
                self.cfg.always_on_top,
            );
            self.dwm_dirty = false;
        }
        if self.visuals_dirty {
            let mut visuals = if self.cfg.theme_dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            };
            visuals.panel_fill = egui::Color32::TRANSPARENT;
            visuals.window_fill = egui::Color32::TRANSPARENT;
            ctx.set_visuals(visuals);
            self.visuals_dirty = false;
        }

        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let poll_dur = Duration::from_millis(self.cfg.poll_interval_ms.max(100));
        if !minimized && self.last_poll.elapsed() >= poll_dur {
            self.last_poll = Instant::now();
            self.trigger_poll(ctx);
        }
        if !minimized {
            let wait = if self.res_confirm.is_some() {
                poll_dur.min(Duration::from_millis(250))
            } else {
                poll_dur
            };
            ctx.request_repaint_after(wait);
        }

        // --- Global keyboard shortcuts ---
        let mut switch_to_tab: Option<MainTab> = None;
        let typing = ctx.wants_keyboard_input();
        ctx.input_mut(|i| {
            let ctrl = egui::Modifiers::COMMAND;
            let ctrl_shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
            if i.consume_key(ctrl, egui::Key::Num1) {
                switch_to_tab = Some(MainTab::Hub);
            } else if i.consume_key(ctrl, egui::Key::Num2) {
                switch_to_tab = Some(MainTab::Tasks);
            } else if i.consume_key(ctrl, egui::Key::Num3) {
                switch_to_tab = Some(MainTab::Settings);
            } else if i.consume_key(ctrl_shift, egui::Key::Tab) {
                let all = MainTab::all();
                let pos = all.iter().position(|t| *t == self.tab).unwrap_or(0);
                switch_to_tab = Some(all[(pos + all.len() - 1) % all.len()]);
            } else if i.consume_key(ctrl, egui::Key::Tab) {
                let all = MainTab::all();
                let pos = all.iter().position(|t| *t == self.tab).unwrap_or(0);
                switch_to_tab = Some(all[(pos + 1) % all.len()]);
            } else if self.tab == MainTab::Tasks && i.consume_key(ctrl, egui::Key::F) {
                self.focus_task_search = true;
            } else if self.tab == MainTab::Settings
                && matches!(
                    self.settings_section,
                    SettingsSection::Connection | SettingsSection::AppsAndKvm
                )
                && i.consume_key(ctrl, egui::Key::S)
            {
                self.apply_draft_and_save(ctx);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::F5)
                || i.consume_key(ctrl, egui::Key::R)
            {
                if self.tab == MainTab::Tasks {
                    self.trigger_task_poll(ctx, true);
                } else {
                    self.last_poll = Instant::now();
                    self.trigger_poll(ctx);
                }
            } else if !typing
                && self.armed_kill.is_some()
                && i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
            {
                self.armed_kill = None;
                self.focus_armed_stop = false;
            }
        });
        if typing && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            if let Some(id) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
        }
        if let Some(t) = switch_to_tab
            && t != self.tab
        {
            self.tab = t;
            self.focus_main_tab = Some(t);
            self.armed_kill = None;
            if t == MainTab::Tasks {
                self.trigger_task_poll(ctx, false);
            } else if t == MainTab::Settings {
                self.draft_cfg = self.cfg.clone();
                self.audio_port_buf = self.cfg.connection.audio_port.to_string();
            }
        }

        let p = Palette::resolve(self.cfg.theme_dark, self.cfg.backdrop, self.cfg.tint_opacity);
        let st = self.status.lock().map(|g| g.clone()).unwrap_or_default();
        if !self.vol_dragging && self.last_vol_push.elapsed() >= Duration::from_millis(800) {
            self.vol_ui = st.volume_pct as f32;
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(p.window_bg)
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ctx, |ui| {
                // Zero implicit vertical spacing so every single pixel height is exact & scrollbar-free
                ui.spacing_mut().item_spacing.y = 0.0;

                // --- Clean static borderless titlebar (no Acrylic/Light clutter!) ---
                let titlebar_rect = egui::Rect::from_min_size(
                    ui.max_rect().min,
                    egui::vec2(ui.available_width(), TITLEBAR_LOGICAL_H),
                );
                let tp = ui.painter();
                let cy = titlebar_rect.center().y;
                let title_str = truncate_chars(&self.cfg.app_title, 22);
                let host_str = self.cfg.connection.host_only().to_string();
                let title_galley = tp.layout_no_wrap(
                    title_str,
                    egui::FontId::proportional(13.0),
                    p.text,
                );
                let icon_sz = 19.0;
                let icon_rect = egui::Rect::from_center_size(
                    egui::pos2(titlebar_rect.left() + 12.0 + icon_sz * 0.5, cy),
                    egui::vec2(icon_sz, icon_sz),
                );
                tp.image(
                    self.app_icon_tex.id(),
                    icon_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
                let title_x = icon_rect.right() + 7.0;
                let dot_x = title_x + title_galley.size().x + 10.0;
                let host_x = dot_x + 10.0;
                tp.galley(
                    egui::pos2(title_x, cy - title_galley.size().y * 0.5),
                    title_galley,
                    p.text,
                );
                tp.circle_filled(
                    egui::pos2(dot_x, cy),
                    2.8,
                    if st.ssh_online { p.dot_ok } else { p.dot_idle },
                );
                tp.text(
                    egui::pos2(host_x, cy + 0.5),
                    egui::Align2::LEFT_CENTER,
                    truncate_chars(&host_str, 24),
                    egui::FontId::proportional(10.8),
                    p.text_faint,
                );

                ui.allocate_new_ui(
                    egui::UiBuilder::new().max_rect(titlebar_rect.shrink2(egui::vec2(10.0, 7.0))),
                    |ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            let r_close = tiny_title_btn(ui, "×", "Close", true, &p);
                            if keyboard_activated(ui, &r_close) {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            let r_min = tiny_title_btn(ui, "−", "Minimize", false, &p);
                            if keyboard_activated(ui, &r_min) {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                            }
                        });
                    },
                );

                ui.advance_cursor_after_rect(titlebar_rect);
                hairline(ui, &p);

                // --- Stitch-inspired 2-line SYSTEM STATUS telemetry band ---
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(16, 7))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        // Line 1: Display state | SSH latency
                        ui.horizontal(|ui| {
                            let (ir, _) = ui.allocate_exact_size(egui::vec2(13.0, 14.0), egui::Sense::hover());
                            draw_icon(ui.painter(), IconKind::Monitor, ir.center(), 10.5, p.text_muted);
                            let is_virtual = st.active_output.starts_with("Virtual");
                            let is_hdmi = st.active_output == self.cfg.paths.hdmi_output;
                            let is_scaled = is_hdmi
                                && st.phys_mode != "—"
                                && st.resolution != "—"
                                && st.phys_mode != st.resolution;
                            let native_mode = effective_native_mode(&self.cfg, &st);
                            let (disp_txt, disp_col) = if !st.ssh_online || st.resolution == "—" {
                                ("Display Offline".to_string(), p.text_muted)
                            } else if st.screensaver_active {
                                let out_lbl = if is_virtual {
                                    "Virtual"
                                } else if is_hdmi {
                                    "HDMI"
                                } else {
                                    "Laptop"
                                };
                                (format!("{out_lbl} {} · Blanked", st.phys_mode), p.dot_audio)
                            } else if st.moonlight_running && is_virtual {
                                (format!("Virtual {} · HDMI Off", st.resolution), p.text)
                            } else if st.moonlight_running && is_scaled {
                                (format!("Stream {} → HDMI {}", st.resolution, st.phys_mode), p.text)
                            } else if is_hdmi && is_scaled {
                                (format!("HDMI {} ← {}", st.phys_mode, st.resolution), p.text)
                            } else if is_hdmi && !native_mode.is_empty() && st.phys_mode == native_mode {
                                (format!("HDMI {} · Native", st.phys_mode), p.text)
                            } else if is_hdmi {
                                (format!("HDMI {} · Alt", st.phys_mode), p.text)
                            } else if is_virtual {
                                (format!("Virtual {} · HDMI Off", st.resolution), p.text)
                            } else if st.active_output == self.cfg.paths.internal_output {
                                (format!("Laptop {} · Native", st.phys_mode), p.text)
                            } else {
                                (format!("Display {}", st.resolution), p.text)
                            };
                            ui.label(egui::RichText::new(disp_txt).size(10.9).color(disp_col));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                let pstats = self.status_poller.stats();
                                let tip = format!(
                                    "Effective: {}ms · EWMA: {:.0}ms · Run: {} · Coalesced: {} · Stale dropped: {}",
                                    pstats.effective_interval_ms,
                                    pstats.ewma_rtt_ms,
                                    pstats.executed,
                                    pstats.coalesced_discarded,
                                    pstats.stale_results_discarded
                                );
                                let (ssh_lbl, ssh_dot) = if st.ssh_online && st.ssh_socket_live {
                                    let tag = if self.cfg.poll_interval_ms == 100 { "RT" } else { "Live" };
                                    (format!("{tag} · {}ms", st.ssh_rtt_ms), p.dot_ok)
                                } else if st.ssh_online {
                                    (format!("SSH OK · {}ms", st.ssh_rtt_ms), p.dot_ok)
                                } else {
                                    ("SSH Offline".to_string(), p.danger)
                                };
                                ui.label(egui::RichText::new(ssh_lbl).size(10.6).color(p.text_muted))
                                    .on_hover_text(tip);
                                let (dr, _) = ui.allocate_exact_size(egui::vec2(6.0, 12.0), egui::Sense::hover());
                                ui.painter().circle_filled(dr.center(), 2.6, ssh_dot);
                            });
                        });
                        // Line 2: Audio output + volume | Panel status | KVM status
                        ui.horizontal(|ui| {
                            let (ir, _) = ui.allocate_exact_size(egui::vec2(13.0, 14.0), egui::Sense::hover());
                            let aud_col = if st.audio_label != "Offline" { p.dot_audio } else { p.dot_idle };
                            draw_icon(ui.painter(), IconKind::Speaker, ir.center(), 10.5, aud_col);
                            let aud_txt = if st.muted {
                                format!("{} · Muted", st.audio_label)
                            } else {
                                format!("{} · {}%", st.audio_label, st.volume_pct)
                            };
                            ui.label(egui::RichText::new(aud_txt).size(10.9).color(p.text_muted));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                let kvm_lbl = if st.deskflow_running {
                                    format!("KVM {}", self.cfg.kvm_edge.label())
                                } else {
                                    "KVM Off".to_string()
                                };
                                ui.label(egui::RichText::new(kvm_lbl).size(10.6).color(p.text_muted));
                                let (dr, _) = ui.allocate_exact_size(egui::vec2(6.0, 12.0), egui::Sense::hover());
                                ui.painter().circle_filled(
                                    dr.center(),
                                    2.6,
                                    if st.deskflow_running { p.dot_ok } else { p.dot_idle },
                                );
                                let (mr, _) = ui.allocate_exact_size(egui::vec2(12.0, 14.0), egui::Sense::hover());
                                draw_icon(ui.painter(), IconKind::Mouse, mr.center(), 10.0, p.text_faint);

                                ui.add_space(6.0);
                                let panel_on = is_panel_physically_on(st.panel_xrandr_on, st.bl_power, st.bl_brightness);
                                let pnl_lbl = format_panel_header(self.cfg.panel_mode, panel_on, st.ssh_online);
                                ui.label(egui::RichText::new(pnl_lbl).size(10.6).color(p.text_muted));
                                let (pr, _) = ui.allocate_exact_size(egui::vec2(6.0, 12.0), egui::Sense::hover());
                                ui.painter().circle_filled(
                                    pr.center(),
                                    2.6,
                                    if !st.ssh_online {
                                        p.dot_idle
                                    } else if panel_on {
                                        p.dot_ok
                                    } else {
                                        p.dot_idle
                                    },
                                );
                            });
                        });
                    });
                hairline(ui, &p);

                // --- Primary tab bar (Hub | Tasks | Settings; Enter/Space + Left/Right) ---
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let tw = ui.available_width() / 3.0;
                    let all_tabs = MainTab::all();
                    for (idx, t) in all_tabs.iter().copied().enumerate() {
                        let r_tab = nav_tab(ui, t, self.tab == t, tw, &p);
                        if self.focus_main_tab == Some(t) {
                            r_tab.request_focus();
                            self.focus_main_tab = None;
                        }
                        let mut activate = keyboard_activated(ui, &r_tab);
                        if r_tab.has_focus() {
                            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)) {
                                let next = all_tabs[(idx + 1) % all_tabs.len()];
                                self.tab = next;
                                self.focus_main_tab = Some(next);
                                activate = false;
                                if next == MainTab::Tasks {
                                    self.trigger_task_poll(ctx, false);
                                } else if next == MainTab::Settings {
                                    self.draft_cfg = self.cfg.clone();
                                    self.audio_port_buf = self.cfg.connection.audio_port.to_string();
                                }
                            } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)) {
                                let prev = all_tabs[(idx + all_tabs.len() - 1) % all_tabs.len()];
                                self.tab = prev;
                                self.focus_main_tab = Some(prev);
                                activate = false;
                                if prev == MainTab::Tasks {
                                    self.trigger_task_poll(ctx, false);
                                } else if prev == MainTab::Settings {
                                    self.draft_cfg = self.cfg.clone();
                                    self.audio_port_buf = self.cfg.connection.audio_port.to_string();
                                }
                            }
                        }
                        if activate && self.tab != t {
                            self.tab = t;
                            if t == MainTab::Tasks {
                                self.trigger_task_poll(ctx, false);
                            } else if t == MainTab::Settings {
                                self.draft_cfg = self.cfg.clone();
                                self.audio_port_buf = self.cfg.connection.audio_port.to_string();
                            }
                        }
                    }
                });
                hairline(ui, &p);

                // --- Static body (ZERO scrollbars!) ---
                let footer_total_h = 26.0; // 1px hairline + 25px minimal footer
                let body_h = (ui.available_height() - footer_total_h).max(200.0);
                let body_rect = egui::Rect::from_min_size(
                    ui.cursor().min,
                    egui::vec2(ui.available_width(), body_h),
                );
                ui.allocate_new_ui(
                    egui::UiBuilder::new().max_rect(body_rect),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(16, 10))
                            .show(ui, |ui| match self.tab {
                                MainTab::Hub => self.render_hub_tab(ui, ctx, &st, &p),
                                MainTab::Tasks => self.render_tasks_tab(ui, ctx, &p),
                                MainTab::Settings => self.render_settings_tab(ui, ctx, &p),
                            });
                    },
                );
                ui.advance_cursor_after_rect(body_rect);

                // --- Minimal pinned footer (quiet when idle; transient message only) ---
                hairline(ui, &p);
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(16, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let show_msg = st.busy
                                || st.last_message.contains("error")
                                || st.last_message.contains("failed")
                                || st
                                    .message_at
                                    .map(|t| t.elapsed() < Duration::from_secs(4))
                                    .unwrap_or(false);
                            if st.busy {
                                ui.spinner();
                            }
                            if show_msg && !st.last_message.is_empty() {
                                ui.label(
                                    egui::RichText::new(truncate_chars(&st.last_message, 42))
                                        .size(10.2)
                                        .color(if st.last_message.contains("error") || st.last_message.contains("failed") {
                                            p.danger
                                        } else {
                                            p.text_muted
                                        }),
                                );
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(egui::RichText::new("v0.1.0").size(10.0).color(p.text_faint));
                                if self.cfg.lan_audio_enabled {
                                    let ok = self.audio_rx_connected.load(Ordering::Relaxed);
                                    ui.label(
                                        egui::RichText::new("LAN")
                                            .size(10.0)
                                            .color(p.text_faint),
                                    );
                                    let (dr, _) = ui.allocate_exact_size(egui::vec2(6.0, 10.0), egui::Sense::hover());
                                    ui.painter().circle_filled(
                                        dr.center(),
                                        2.3,
                                        if ok { p.dot_ok } else { p.dot_idle },
                                    );
                                }
                            });
                        });
                    });
            });
    }
}

impl Drop for RemoteHubApp {
    fn drop(&mut self) {
        self.kvm_shield.shutdown();
        let _ = stop_deskflow();
        self.status_poller.shutdown();
        self.task_poller.shutdown();
        self.telemetry_session.close();
        self.task_session.close();
        self.action_session.close();
    }
}

fn main() -> eframe::Result<()> {
    let (config_path, init_only, start_tab) = resolve_cli_args();
    if init_only {
        let cfg = AppConfig::default();
        if let Err(e) = cfg.save(&config_path) {
            eprintln!("Failed to initialize config at {}: {e}", config_path.display());
            std::process::exit(1);
        }
        return Ok(());
    }

    let options = eframe::NativeOptions {
        // Disable OpenGL SwapInterval::Wait(1) because nvoglv64.dll busy-spins ~18-25ms/frame
        // in kernel mode on hybrid Windows 11 systems; DWM already composites tear-free.
        vsync: false,
        viewport: egui::ViewportBuilder::default()
            .with_title("DeskKeep")
            .with_icon(Arc::new(egui::IconData {
                rgba: APP_ICON_RGBA.to_vec(),
                width: APP_ICON_SIZE as u32,
                height: APP_ICON_SIZE as u32,
            }))
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(true)
            .with_inner_size([MIN_WINDOW_W, MIN_WINDOW_H])
            .with_min_inner_size([MIN_WINDOW_W, MIN_WINDOW_H]),
        ..Default::default()
    };
    eframe::run_native(
        "DeskKeep",
        options,
        Box::new(move |cc| Ok(Box::new(RemoteHubApp::new(cc, config_path, start_tab)))),
    )
}
