#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod config;
mod platform;
mod tasks;
mod ui;

use audio::{AudioTarget, spawn_lan_audio_receiver};
use config::{AppConfig, BackdropKind, BlurLevel, KvmEdge, resolve_cli_args};
use eframe::egui;
use platform::{
    STATIC_WINDOW_H, STATIC_WINDOW_W, TITLEBAR_LOGICAL_H, UI_SCALE_BITS, apply_window_style,
    is_win_proc_running, launch_moonlight_profile, load_system_font, open_folder, run_ssh,
    start_deskflow_with_edge, stop_deskflow, stop_video_stream,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tasks::{TaskSnapshot, TaskSort, TaskTarget, fetch_tasks, filter_and_sort, kill_process};
use ui::{
    IconKind, MainTab, Palette, SettingsSection, TASKS_PER_PAGE, compact_input, dot_pill_button,
    draw_icon, flat_button_icon, flat_button_sized, hairline, infer_launcher_icon, mode_row,
    nav_tab, section_label, settings_list_row, slim_slider, tiny_title_btn, toggle_switch,
    truncate_chars,
};

#[derive(Clone, Default)]
struct LiveStatus {
    ssh_online: bool,
    ssh_rtt_ms: u32,
    moonlight_running: bool,
    deskflow_running: bool,
    audio_rx_connected: bool,
    audio_label: String,
    resolution: String,
    volume_pct: u32,
    muted: bool,
    last_message: String,
    message_at: Option<Instant>,
    busy: bool,
}

fn poll_status(
    cfg: &AppConfig,
    audio_rx_connected: bool,
) -> (bool, u32, bool, bool, bool, String, String, u32, bool) {
    let moonlight = is_win_proc_running("Moonlight.exe");
    let deskflow = is_win_proc_running("deskflow-core.exe");

    let env = cfg.connection.remote_env_prefix();
    let script = format!(
        r#"{env}
SINK=$(pactl get-default-sink 2>/dev/null || echo "unknown")
RES=$(xrandr 2>/dev/null | awk '/current/{{print $8 "x" $10}}' | tr -d ',')
VOL=$(pactl get-sink-volume @DEFAULT_SINK@ 2>/dev/null | grep -oE '[0-9]+%' | head -n1 | tr -d '%')
MUTE=$(pactl get-sink-mute @DEFAULT_SINK@ 2>/dev/null | awk '{{print $2}}')
echo "${{SINK}}|${{RES}}|${{VOL:-100}}|${{MUTE:-no}}""#
    );

    let t0 = Instant::now();
    let ssh_res = run_ssh(&cfg.connection, &script);
    let rtt_ms = t0.elapsed().as_millis().min(9999) as u32;

    let (online, audio, res, vol, muted) = match ssh_res {
        Ok(line) => {
            let mut parts = line.split('|');
            let sink = parts.next().unwrap_or("");
            let r = parts.next().unwrap_or("—").to_string();
            let v: u32 = parts.next().unwrap_or("100").parse().unwrap_or(100);
            let m = parts.next().unwrap_or("no") == "yes";
            let a = if sink.contains("sunshine") {
                "Moonlight".to_string()
            } else if sink.contains("windows_lan_audio") {
                "Win LAN".to_string()
            } else if sink.contains("hdmi") {
                "HDMI".to_string()
            } else if sink.contains("analog") {
                "Speaker".to_string()
            } else if sink.is_empty() || sink == "unknown" {
                "Offline".to_string()
            } else {
                "Other".to_string()
            };
            (true, a, if r.is_empty() { "—".to_string() } else { r }, v.min(150), m)
        }
        Err(_) => (false, "Offline".to_string(), "—".to_string(), 100, false),
    };

    (online, rtt_ms, moonlight, deskflow, audio_rx_connected, audio, res, vol, muted)
}

fn spawn_volume_worker(
    pending_vol: Arc<AtomicI32>,
    conn_shared: Arc<Mutex<config::ConnectionConfig>>,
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
            match run_ssh(&conn, &cmd) {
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

struct RemoteHubApp {
    config_path: PathBuf,
    cfg: AppConfig,
    draft_cfg: AppConfig,
    conn_shared: Arc<Mutex<config::ConnectionConfig>>,
    audio_target: Arc<Mutex<AudioTarget>>,
    audio_rx_connected: Arc<AtomicBool>,
    status: Arc<Mutex<LiveStatus>>,
    poll_in_flight: Arc<AtomicBool>,
    pending_vol: Arc<AtomicI32>,

    tab: MainTab,
    settings_section: SettingsSection,
    dwm_dirty: bool,
    visuals_dirty: bool,
    vol_ui: f32,
    vol_dragging: bool,
    last_vol_push: Instant,
    last_poll: Instant,

    // Task manager state
    task_target: TaskTarget,
    task_sort: TaskSort,
    task_apps_only: bool,
    task_query: String,
    task_page: usize,
    tasks_data: Arc<Mutex<TaskSnapshot>>,
    tasks_in_flight: Arc<AtomicBool>,
    last_task_poll: Instant,
    armed_kill: Option<(u32, Instant)>,

    // Editable numeric input buffer for Settings -> Connection
    audio_port_buf: String,
}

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
        spawn_volume_worker(
            Arc::clone(&pending_vol),
            Arc::clone(&conn_shared),
            Arc::clone(&status),
        );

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
        let app = Self {
            config_path,
            cfg,
            draft_cfg,
            conn_shared,
            audio_target,
            audio_rx_connected,
            status,
            poll_in_flight: Arc::new(AtomicBool::new(false)),
            pending_vol,
            tab,
            settings_section,
            dwm_dirty: true,
            visuals_dirty: true,
            vol_ui: 100.0,
            vol_dragging: false,
            last_vol_push: Instant::now() - Duration::from_secs(5),
            last_poll: Instant::now() - Duration::from_secs(10),
            task_target: TaskTarget::Remote,
            task_sort: TaskSort::Cpu,
            task_apps_only: true,
            task_query: String::new(),
            task_page: 0,
            tasks_data: Arc::new(Mutex::new(TaskSnapshot::default())),
            tasks_in_flight: Arc::new(AtomicBool::new(false)),
            last_task_poll: Instant::now() - Duration::from_secs(10),
            armed_kill: None,
            audio_port_buf,
        };
        app.trigger_poll(&cc.egui_ctx);
        if app.tab == MainTab::Tasks {
            app.trigger_task_poll(&cc.egui_ctx);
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
        self.draft_cfg.poll_interval_secs = self.cfg.poll_interval_secs;
        self.draft_cfg.kvm_edge = self.cfg.kvm_edge;

        self.cfg = self.draft_cfg.clone();
        self.audio_port_buf = self.cfg.connection.audio_port.to_string();
        self.save_config("Settings saved");
        self.last_poll = Instant::now() - Duration::from_secs(10);
        self.trigger_poll(ctx);
    }

    fn trigger_poll(&self, ctx: &egui::Context) {
        if self.poll_in_flight.swap(true, Ordering::AcqRel) {
            return;
        }
        let cfg = self.cfg.clone();
        let st = Arc::clone(&self.status);
        let rx = Arc::clone(&self.audio_rx_connected);
        let in_flight = Arc::clone(&self.poll_in_flight);
        let ctx_clone = ctx.clone();
        thread::spawn(move || {
            let (online, rtt, ml, df, rx_ok, audio, res, vol, muted) =
                poll_status(&cfg, rx.load(Ordering::Relaxed));
            if let Ok(mut s) = st.lock() {
                s.ssh_online = online;
                s.ssh_rtt_ms = rtt;
                s.moonlight_running = ml;
                s.deskflow_running = df;
                s.audio_rx_connected = rx_ok;
                s.audio_label = audio;
                s.resolution = res;
                s.volume_pct = vol;
                s.muted = muted;
            }
            in_flight.store(false, Ordering::Release);
            ctx_clone.request_repaint();
        });
    }

    fn trigger_task_poll(&self, ctx: &egui::Context) {
        if self.tasks_in_flight.swap(true, Ordering::AcqRel) {
            return;
        }
        let target = self.task_target;
        let conn = self.cfg.connection.clone();
        let data = Arc::clone(&self.tasks_data);
        let in_flight = Arc::clone(&self.tasks_in_flight);
        let ctx_clone = ctx.clone();
        thread::spawn(move || {
            let snap = fetch_tasks(target, &conn);
            if let Ok(mut g) = data.lock() {
                *g = snap;
            }
            in_flight.store(false, Ordering::Release);
            ctx_clone.request_repaint();
        });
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
            let (online, rtt, ml, df, rx_ok, audio, res, vol, muted) =
                poll_status(&cfg, rx.load(Ordering::Relaxed));
            if let Ok(mut s) = st.lock() {
                s.ssh_online = online;
                s.ssh_rtt_ms = rtt;
                s.moonlight_running = ml;
                s.deskflow_running = df;
                s.audio_rx_connected = rx_ok;
                s.audio_label = audio;
                s.resolution = res;
                s.volume_pct = vol;
                s.muted = muted;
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
        ui.add_space(4.0);

        let edge = self.cfg.kvm_edge;
        if mode_row(
            ui,
            IconKind::Monitor,
            "Control HDMI Only",
            "No video stream · Deskflow KVM + native HDMI",
            !st.moonlight_running && st.deskflow_running,
            false,
            p,
        )
        .clicked()
        {
            let cfg_c = self.cfg.clone();
            self.run_action(ctx, "Switching to HDMI + KVM…", move || {
                let _ = stop_video_stream(&cfg_c);
                let _ = start_deskflow_with_edge(&cfg_c, edge);
                "HDMI native + KVM active".into()
            });
        }
        ui.add_space(3.0);

        if mode_row(
            ui,
            IconKind::Cast,
            "Stream High-Res + HDMI On",
            "Native monitor resolution · external HDMI kept on",
            false,
            false,
            p,
        )
        .clicked()
        {
            let cfg_c = self.cfg.clone();
            let prof = cfg_c.modes.profile_hdmi_highres.clone();
            self.run_action(ctx, "Launching High-Res + HDMI On…", move || {
                launch_moonlight_profile(&cfg_c, &prof)
            });
        }
        ui.add_space(3.0);

        if mode_row(
            ui,
            IconKind::Virtual,
            "Stream High-Res Only",
            "Virtual display stream · external HDMI blanked",
            false,
            false,
            p,
        )
        .clicked()
        {
            let cfg_c = self.cfg.clone();
            let prof = cfg_c.modes.profile_virtual_only.clone();
            self.run_action(ctx, "Launching High-Res Only…", move || {
                launch_moonlight_profile(&cfg_c, &prof)
            });
        }
        ui.add_space(3.0);

        if mode_row(
            ui,
            IconKind::Stop,
            "Stop Video Stream",
            "Close Moonlight and restore native HDMI",
            false,
            true,
            p,
        )
        .clicked()
        {
            let cfg_c = self.cfg.clone();
            self.run_action(ctx, "Stopping video stream…", move || {
                stop_video_stream(&cfg_c)
            });
        }

        ui.add_space(10.0);
        hairline(ui, p);
        ui.add_space(10.0);

        section_label(ui, "CONTROLS", p);
        ui.add_space(6.0);

        // Volume row (Stitch-inspired ringed thumb + speaker icon)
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
            if mresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                let conn = self.cfg.connection.clone();
                self.run_action(ctx, "Toggling mute…", move || {
                    match run_ssh(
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
                let sresp = slim_slider(ui, &mut self.vol_ui, 0.0, 150.0, st.muted, p);
                self.vol_dragging = sresp.dragged();
                let should_push = sresp.drag_stopped()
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

        ui.add_space(8.0);

        ui.columns(2, |cols| {
            if flat_button_icon(&mut cols[0], IconKind::Speaker, "Switch Audio Output", 28.0, false, p).clicked() {
                let conn = self.cfg.connection.clone();
                let script = self.cfg.paths.remote_toggle_audio_script.clone();
                self.run_action(ctx, "Switching audio output…", move || {
                    match run_ssh(&conn, &script) {
                        Ok(_) => "Audio output switched".into(),
                        Err(e) => format!("Audio error: {e}"),
                    }
                });
            }
            let kvm_lbl = if st.deskflow_running { "Pause Mouse Share" } else { "Start Mouse Share" };
            if flat_button_icon(&mut cols[1], IconKind::Mouse, kvm_lbl, 28.0, st.deskflow_running, p).clicked() {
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

        ui.add_space(8.0);

        // KVM edge row (with mouse icon)
        ui.horizontal(|ui| {
            let (ir, _) = ui.allocate_exact_size(egui::vec2(14.0, 24.0), egui::Sense::hover());
            draw_icon(ui.painter(), IconKind::Mouse, ir.center(), 11.5, p.text_faint);
            ui.label(egui::RichText::new("KVM Edge").size(11.3).color(p.text_muted));
            ui.add_space(8.0);
            for e in KvmEdge::all() {
                if flat_button_sized(ui, e.label(), 48.0, 24.0, self.cfg.kvm_edge == e, false, p)
                    .clicked()
                {
                    self.cfg.kvm_edge = e;
                    self.save_config(&format!("KVM edge set to {}", e.label()));
                    let cfg_c = self.cfg.clone();
                    self.run_action(ctx, "Updating KVM edge…", move || {
                        start_deskflow_with_edge(&cfg_c, e)
                    });
                }
            }
        });

        ui.add_space(8.0);

        // HDMI resolution + Screen toggle pill row (matching Stitch layout!)
        ui.horizontal(|ui| {
            let (ir, _) = ui.allocate_exact_size(egui::vec2(14.0, 24.0), egui::Sense::hover());
            draw_icon(ui.painter(), IconKind::Res, ir.center(), 11.5, p.text_faint);
            ui.label(egui::RichText::new("HDMI Res").size(11.3).color(p.text_muted));
            ui.add_space(8.0);
            let native_mode = self.cfg.paths.native_mode.clone();
            let alt_mode = self.cfg.paths.alt_mode.clone();
            let is_native = st.resolution == native_mode;
            let is_alt = st.resolution == alt_mode;
            let env = self.cfg.connection.remote_env_prefix();
            let out_hdmi = self.cfg.paths.hdmi_output.clone();
            let out_int = self.cfg.paths.internal_output.clone();
            let dpi_script = self.cfg.paths.remote_set_dpi_script.clone();

            if flat_button_sized(
                ui,
                &truncate_chars(&self.cfg.paths.native_label, 16),
                98.0,
                24.0,
                is_native,
                false,
                p,
            )
            .clicked()
            {
                let conn = self.cfg.connection.clone();
                let dpi_tail = if dpi_script.trim().is_empty() {
                    String::new()
                } else {
                    format!("; {dpi_script} 96")
                };
                let cmd = format!(
                    "{env}; xrandr --output {out_hdmi} --auto --transform none --scale 1x1 --primary --output {out_int} --off && xrandr --output {out_hdmi} --set audio on{dpi_tail}"
                );
                let msg = format!("HDMI set to {native_mode}");
                self.run_action(ctx, "Switching HDMI resolution…", move || {
                    match run_ssh(&conn, &cmd) {
                        Ok(_) => msg,
                        Err(e) => format!("Res error: {e}"),
                    }
                });
            }
            if flat_button_sized(
                ui,
                &truncate_chars(&self.cfg.paths.alt_label, 10),
                58.0,
                24.0,
                is_alt,
                false,
                p,
            )
            .clicked()
            {
                let conn = self.cfg.connection.clone();
                let dpi_tail = if dpi_script.trim().is_empty() {
                    String::new()
                } else {
                    format!("; {dpi_script} 120")
                };
                let cmd = format!(
                    "{env}; xrandr --output {out_hdmi} --mode {alt_mode} --rate 60.00 --transform none --scale 1x1 --primary --output {out_int} --off && xrandr --output {out_hdmi} --set audio on{dpi_tail}"
                );
                let msg = format!("HDMI set to {alt_mode}");
                self.run_action(ctx, "Switching HDMI resolution…", move || {
                    match run_ssh(&conn, &cmd) {
                        Ok(_) => msg,
                        Err(e) => format!("Res error: {e}"),
                    }
                });
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if dot_pill_button(ui, p.dot_ok, "Screen Toggle", 104.0, 24.0, p).clicked() {
                    let conn = self.cfg.connection.clone();
                    let cmd = self.cfg.paths.remote_toggle_screen_cmd.clone();
                    self.run_action(ctx, "Toggling remote screen…", move || {
                        match run_ssh(&conn, &cmd) {
                            Ok(_) => "Screen backlight toggled".into(),
                            Err(e) => format!("Screen error: {e}"),
                        }
                    });
                }
            });
        });

        ui.add_space(10.0);
        hairline(ui, p);
        ui.add_space(10.0);

        section_label(ui, "LAUNCH ON REMOTE", p);
        ui.add_space(6.0);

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
                        if flat_button_icon(
                            &mut cols[idx],
                            icon,
                            &truncate_chars(&item.name, 20),
                            29.0,
                            false,
                            p,
                        )
                        .clicked()
                        {
                            let conn = self.cfg.connection.clone();
                            let cmd_s = format!(
                                "{env}; nohup {} </dev/null >/dev/null 2>&1 &",
                                item.command
                            );
                            let name = item.name.clone();
                            self.run_action(ctx, &format!("Opening {name}…"), move || {
                                match run_ssh(&conn, &cmd_s) {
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
        let poll_wait = Duration::from_secs(self.cfg.poll_interval_secs.max(3));
        if self.last_task_poll.elapsed() >= poll_wait {
            self.last_task_poll = Instant::now();
            self.trigger_task_poll(ctx);
        }

        let snap = self.tasks_data.lock().map(|g| g.clone()).unwrap_or_default();

        // Row 1: Remote/Local toggle + live RAM/Load + Refresh
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for tgt in [TaskTarget::Remote, TaskTarget::Local] {
                if flat_button_sized(ui, tgt.label(), 58.0, 24.0, self.task_target == tgt, false, p)
                    .clicked()
                    && self.task_target != tgt
                {
                    self.task_target = tgt;
                    self.task_page = 0;
                    self.armed_kill = None;
                    self.last_task_poll = Instant::now();
                    self.trigger_task_poll(ctx);
                }
            }
            ui.add_space(6.0);
            let mem_txt = if snap.mem_total_mb > 0 {
                format!(
                    "RAM {:.1}/{:.1}G · load {}",
                    snap.mem_used_mb as f32 / 1024.0,
                    snap.mem_total_mb as f32 / 1024.0,
                    snap.load_avg
                )
            } else {
                format!("RAM {:.1}G", snap.mem_used_mb as f32 / 1024.0)
            };
            ui.label(egui::RichText::new(mem_txt).size(10.8).color(p.text_muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let busy = self.tasks_in_flight.load(Ordering::Relaxed);
                let lbl = if busy { "…" } else { "Refresh" };
                if flat_button_sized(ui, lbl, 56.0, 24.0, false, false, p).clicked() {
                    self.last_task_poll = Instant::now();
                    self.trigger_task_poll(ctx);
                }
            });
        });

        ui.add_space(6.0);

        // Row 2: Search + Apps/All + Sort
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let resp = compact_input(ui, &mut self.task_query, 152.0, "Filter name or PID…", false, p);
            if resp.changed() {
                self.task_page = 0;
            }
            let scope_lbl = if self.task_apps_only { "Apps" } else { "All" };
            if flat_button_sized(ui, scope_lbl, 46.0, 24.0, self.task_apps_only, false, p).clicked()
            {
                self.task_apps_only = !self.task_apps_only;
                self.task_page = 0;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for s in [TaskSort::Pid, TaskSort::Mem, TaskSort::Cpu] {
                    if flat_button_sized(ui, s.label(), 40.0, 24.0, self.task_sort == s, false, p)
                        .clicked()
                    {
                        self.task_sort = s;
                        self.task_page = 0;
                    }
                }
            });
        });

        ui.add_space(8.0);

        // Header row (pixel-aligned to exact row column offsets)
        let (hrect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), egui::Sense::hover());
        let hp = ui.painter();
        let hy = hrect.center().y;
        hp.text(egui::pos2(hrect.left() + 4.0, hy), egui::Align2::LEFT_CENTER, "PROCESS", egui::FontId::proportional(9.8), p.text_faint);
        hp.text(egui::pos2(hrect.left() + 160.0, hy), egui::Align2::LEFT_CENTER, "PID", egui::FontId::proportional(9.8), p.text_faint);
        hp.text(egui::pos2(hrect.left() + 210.0, hy), egui::Align2::LEFT_CENTER, "CPU", egui::FontId::proportional(9.8), p.text_faint);
        hp.text(egui::pos2(hrect.left() + 256.0, hy), egui::Align2::LEFT_CENTER, "RAM", egui::FontId::proportional(9.8), p.text_faint);
        hp.text(egui::pos2(hrect.right() - 4.0, hy), egui::Align2::RIGHT_CENTER, "ACTION", egui::FontId::proportional(9.8), p.text_faint);
        hairline(ui, p);

        if let Some(err) = &snap.error {
            ui.add_space(20.0);
            ui.label(
                egui::RichText::new(truncate_chars(err, 90))
                    .size(11.3)
                    .color(p.danger),
            );
            return;
        }

        let filtered = filter_and_sort(
            &snap.entries,
            self.task_target,
            &self.cfg.connection.ssh_host,
            self.task_apps_only,
            &self.task_query,
            self.task_sort,
        );
        let total = filtered.len();
        let total_pages = total.div_ceil(TASKS_PER_PAGE).max(1);
        if self.task_page >= total_pages {
            self.task_page = total_pages - 1;
        }
        let start = self.task_page * TASKS_PER_PAGE;
        let end = (start + TASKS_PER_PAGE).min(total);

        let mut kill_request: Option<(u32, bool)> = None;

        for idx in 0..TASKS_PER_PAGE {
            let row_h = 31.0;
            if let Some(entry) = filtered.get(start + idx) {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), egui::Sense::hover());
                let hovered = ui.rect_contains_pointer(rect);
                if hovered {
                    ui.painter().rect_filled(rect, 3.0_f32, p.row_hover);
                }

                let text_y = rect.center().y;
                let painter = ui.painter();
                painter.text(
                    egui::pos2(rect.left() + 4.0, text_y),
                    egui::Align2::LEFT_CENTER,
                    truncate_chars(&entry.name, 20),
                    egui::FontId::proportional(11.5),
                    p.text,
                );
                painter.text(
                    egui::pos2(rect.left() + 160.0, text_y),
                    egui::Align2::LEFT_CENTER,
                    entry.pid.to_string(),
                    egui::FontId::proportional(10.8),
                    p.text_muted,
                );
                let cpu_s = entry
                    .cpu_pct
                    .map(|v| format!("{v:.1}%"))
                    .unwrap_or_else(|| "—".to_string());
                painter.text(
                    egui::pos2(rect.left() + 210.0, text_y),
                    egui::Align2::LEFT_CENTER,
                    cpu_s,
                    egui::FontId::proportional(10.8),
                    if entry.cpu_pct.unwrap_or(0.0) >= 25.0 {
                        p.danger
                    } else {
                        p.text_muted
                    },
                );
                let ram_s = if entry.mem_mb >= 1024.0 {
                    format!("{:.1}G", entry.mem_mb / 1024.0)
                } else {
                    format!("{:.0}M", entry.mem_mb)
                };
                painter.text(
                    egui::pos2(rect.left() + 256.0, text_y),
                    egui::Align2::LEFT_CENTER,
                    ram_s,
                    egui::FontId::proportional(10.8),
                    p.text_muted,
                );

                // Inline 2-click kill confirm (Kill -> Stop | Force)
                let btn_area = egui::Rect::from_min_max(
                    egui::pos2(rect.right() - 104.0, rect.top() + 4.0),
                    egui::pos2(rect.right() - 2.0, rect.bottom() - 4.0),
                );
                let is_armed = self
                    .armed_kill
                    .map(|(pid, _)| pid == entry.pid)
                    .unwrap_or(false);
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(btn_area), |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if is_armed {
                            if flat_button_sized(ui, "Force", 46.0, 22.0, false, true, p).clicked() {
                                kill_request = Some((entry.pid, true));
                                self.armed_kill = None;
                            }
                            if flat_button_sized(ui, "Stop", 46.0, 22.0, true, false, p).clicked() {
                                kill_request = Some((entry.pid, false));
                                self.armed_kill = None;
                            }
                        } else if flat_button_sized(ui, "Kill", 48.0, 22.0, false, true, p).clicked()
                        {
                            self.armed_kill = Some((entry.pid, Instant::now()));
                        }
                    });
                });
            } else {
                ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), egui::Sense::hover());
            }
            if idx + 1 < TASKS_PER_PAGE {
                hairline(ui, p);
            }
        }

        if let Some((pid, force)) = kill_request {
            let target = self.task_target;
            let conn = self.cfg.connection.clone();
            let st = Arc::clone(&self.status);
            let data = Arc::clone(&self.tasks_data);
            let in_flight = Arc::clone(&self.tasks_in_flight);
            let ctx_c = ctx.clone();
            self.set_message(format!("Killing PID {pid}…"));
            thread::spawn(move || {
                let res = kill_process(target, &conn, pid, force);
                let msg = match res {
                    Ok(m) => m,
                    Err(e) => format!("Kill error: {e}"),
                };
                if let Ok(mut s) = st.lock() {
                    s.last_message = msg;
                    s.message_at = Some(Instant::now());
                }
                thread::sleep(Duration::from_millis(250));
                if !in_flight.swap(true, Ordering::AcqRel) {
                    let snap = fetch_tasks(target, &conn);
                    if let Ok(mut g) = data.lock() {
                        *g = snap;
                    }
                    in_flight.store(false, Ordering::Release);
                }
                ctx_c.request_repaint();
            });
        }

        ui.add_space(6.0);
        hairline(ui, p);
        ui.add_space(6.0);

        // Static pager footer
        ui.horizontal(|ui| {
            let can_prev = self.task_page > 0;
            let can_next = self.task_page + 1 < total_pages;
            if flat_button_sized(ui, "Prev", 54.0, 24.0, false, false, p).clicked() && can_prev {
                self.task_page -= 1;
            }
            ui.add_space(8.0);
            let info = if total == 0 {
                "No matching processes".to_string()
            } else {
                format!(
                    "Page {} / {}  ·  {}–{} of {}",
                    self.task_page + 1,
                    total_pages,
                    start + 1,
                    end,
                    total
                )
            };
            ui.label(egui::RichText::new(info).size(10.8).color(p.text_muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if flat_button_sized(ui, "Next", 54.0, 24.0, false, false, p).clicked() && can_next {
                    self.task_page += 1;
                }
            });
        });
    }

    fn render_settings_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
        // Sub-section segmented row
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let w = (ui.available_width() - 8.0) / 3.0;
            for sec in SettingsSection::all() {
                if flat_button_sized(
                    ui,
                    sec.label(),
                    w,
                    26.0,
                    self.settings_section == sec,
                    false,
                    p,
                )
                .clicked()
                {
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
                    if flat_button_sized(ui, "Light", 54.0, 24.0, !dark, false, p).clicked() {
                        dark = false;
                    }
                    if flat_button_sized(ui, "Dark", 54.0, 24.0, dark, false, p).clicked() {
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
                            if flat_button_sized(ui, b.label(), 54.0, 24.0, next_bd == b, false, p)
                                .clicked()
                            {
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
                            if flat_button_sized(ui, bl.label(), 54.0, 24.0, next_blur == bl, false, p)
                                .clicked()
                            {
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

                // Transparency / Tint opacity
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
                            let r = slim_slider(ui, &mut op, 20.0, 95.0, false, p);
                            if r.drag_stopped() || r.clicked() {
                                save_op = true;
                            }
                        });
                    },
                );
                if op.round() as u8 != self.cfg.tint_opacity {
                    self.cfg.tint_opacity = op.round() as u8;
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

                // Poll interval
                let mut poll_s = self.cfg.poll_interval_secs;
                settings_list_row(
                    ui,
                    "Poll Interval",
                    "How often remote status refreshes",
                    p,
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for secs in [10u64, 5, 3, 2] {
                            let lbl = format!("{secs}s");
                            if flat_button_sized(ui, &lbl, 36.0, 24.0, poll_s == secs, false, p)
                                .clicked()
                            {
                                poll_s = secs;
                            }
                        }
                    },
                );
                if poll_s != self.cfg.poll_interval_secs {
                    self.cfg.poll_interval_secs = poll_s;
                    self.save_config(&format!("Poll interval: {poll_s}s"));
                }

                // Config file actions
                let path_hint = truncate_chars(&self.config_path.to_string_lossy(), 36);
                settings_list_row(ui, "Config File", &path_hint, p, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if flat_button_sized(ui, "Reset", 50.0, 24.0, false, true, p).clicked() {
                        let def = AppConfig::default();
                        self.cfg = def.clone();
                        self.draft_cfg = def;
                        self.audio_port_buf = self.cfg.connection.audio_port.to_string();
                        self.dwm_dirty = true;
                        self.visuals_dirty = true;
                        self.save_config("Reset to generic defaults");
                    }
                    if flat_button_sized(ui, "Open", 50.0, 24.0, false, false, p).clicked() {
                        open_folder(&self.config_path);
                    }
                });
            }

            SettingsSection::Connection => {
                settings_list_row(ui, "Hub Title", "Displayed in the titlebar", p, |ui| {
                    compact_input(ui, &mut self.draft_cfg.app_title, 200.0, "DeskLink", false, p);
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
                    if flat_button_sized(ui, "Test SSH", 84.0, 28.0, false, false, p).clicked() {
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
                        if flat_button_sized(ui, "Save & Apply", 104.0, 28.0, true, false, p)
                            .clicked()
                        {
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
                settings_list_row(ui, "HDMI Modes", "Native / Alt xrandr modes", p, |ui| {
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
                        "1366x768",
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
                    if flat_button_sized(ui, "Open Config", 92.0, 28.0, false, false, p).clicked() {
                        open_folder(&self.config_path);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if flat_button_sized(ui, "Save & Apply", 104.0, 28.0, true, false, p)
                            .clicked()
                        {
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
        let poll_dur = Duration::from_secs(self.cfg.poll_interval_secs.max(2));
        if !minimized && self.last_poll.elapsed() >= poll_dur {
            self.last_poll = Instant::now();
            self.trigger_poll(ctx);
        }
        if !minimized {
            ctx.request_repaint_after(poll_dur);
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
                let dot_x = titlebar_rect.left() + 14.0 + title_galley.size().x + 10.0;
                let host_x = dot_x + 10.0;
                tp.galley(
                    egui::pos2(titlebar_rect.left() + 14.0, cy - title_galley.size().y * 0.5),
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
                            if tiny_title_btn(ui, "×", "Close", true, &p).clicked() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            if tiny_title_btn(ui, "−", "Minimize", false, &p).clicked() {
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
                            let disp_txt = if st.moonlight_running {
                                format!("Stream {} · Active", st.resolution)
                            } else if st.resolution != "—" {
                                format!("HDMI {} · Native", st.resolution)
                            } else {
                                "Display Offline".to_string()
                            };
                            ui.label(egui::RichText::new(disp_txt).size(10.9).color(p.text));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                let (ssh_lbl, ssh_dot) = if st.ssh_online {
                                    (format!("SSH OK · {}ms", st.ssh_rtt_ms), p.dot_ok)
                                } else {
                                    ("SSH Offline".to_string(), p.danger)
                                };
                                ui.label(egui::RichText::new(ssh_lbl).size(10.6).color(p.text_muted));
                                let (dr, _) = ui.allocate_exact_size(egui::vec2(6.0, 12.0), egui::Sense::hover());
                                ui.painter().circle_filled(dr.center(), 2.6, ssh_dot);
                            });
                        });
                        // Line 2: Audio output + volume | KVM status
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
                            });
                        });
                    });
                hairline(ui, &p);

                // --- Primary tab bar (Hub | Tasks | Settings) ---
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let tw = ui.available_width() / 3.0;
                    for t in MainTab::all() {
                        if nav_tab(ui, t, self.tab == t, tw, &p).clicked()
                            && self.tab != t
                        {
                            self.tab = t;
                            if t == MainTab::Tasks {
                                self.last_task_poll = Instant::now();
                                self.trigger_task_poll(ctx);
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
        viewport: egui::ViewportBuilder::default()
            .with_title("DeskLink")
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_inner_size([STATIC_WINDOW_W, STATIC_WINDOW_H])
            .with_min_inner_size([STATIC_WINDOW_W, STATIC_WINDOW_H])
            .with_max_inner_size([STATIC_WINDOW_W, STATIC_WINDOW_H]),
        ..Default::default()
    };
    eframe::run_native(
        "DeskLink",
        options,
        Box::new(move |cc| Ok(Box::new(RemoteHubApp::new(cc, config_path, start_tab)))),
    )
}
