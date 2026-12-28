use deskkeep::config::{AppConfig, BackdropKind, ConnectionConfig};
use deskkeep::panel::PanelMode;
use deskkeep::tasks::{
    CpuDisplayMode, LocalSysTracker, TaskSort, TaskTarget, UsageHistory, build_process_tree,
    compute_cpu_usage_pct, fetch_remote_tasks, format_cpu_value, format_ram_pct,
    parse_remote_tasks_output,
};
use deskkeep::ui::{Palette, usage_graph};
use eframe::egui;
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn cli_init_config_creates_generic_valid_json() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let cfg_path: PathBuf = std::env::temp_dir().join(format!("deskkeep_it_{stamp}.json"));
    let _ = std::fs::remove_file(&cfg_path);

    let bin = env!("CARGO_BIN_EXE_deskkeep");
    let status = Command::new(bin)
        .args(["--init-config", "--config", cfg_path.to_str().unwrap()])
        .status()
        .expect("spawn deskkeep --init-config");
    assert!(status.success(), "expected exit 0, got {status}");
    assert!(cfg_path.exists());

    let (loaded, warn) = AppConfig::load_or_init(&cfg_path);
    assert!(warn.is_none(), "unexpected warning: {warn:?}");
    assert_eq!(loaded.app_title, "DeskKeep");
    assert_eq!(loaded.panel_mode, PanelMode::Auto);
    assert!(loaded.paths.native_mode.is_empty());

    let _ = std::fs::remove_file(&cfg_path);
}

#[test]
fn end_to_end_70s_telemetry_tree_cpu_ram_and_graph_pipeline() {
    let mut history = UsageHistory::default();
    let mut prev_stat = None;
    let mut last_snap = None;

    for t in 0..=70 {
        let busy = 1000 + t * 40;
        let idle = 2000 + t * 60;
        let raw = format!(
            "__SYS__|4096/8192|0.55|8\n\
             __STAT__|cpu  {busy} 0 0 {idle} 0 0 0 0 0 0\n\
             100       1 ayush    16.0  5.0 409600 chrome\n\
             101     100 ayush    24.0  7.5 614400 chrome\n\
             200       1 ayush     8.0  2.0 163840 ytm-rs\n"
        );
        let mut snap = parse_remote_tasks_output(&raw);
        if let (Some(prev), Some(cur)) = (prev_stat, snap.cpu_stat) {
            snap.system_cpu_pct = compute_cpu_usage_pct(prev, cur);
        }
        prev_stat = snap.cpu_stat;
        if let (Some(cpu), Some(ram)) = (snap.system_cpu_pct, snap.ram_usage_pct()) {
            history.push(t as f64, cpu, ram);
        }
        last_snap = Some(snap);
    }

    let snap = last_snap.unwrap();
    // 40 busy / 100 total = 40% CPU; 4096 / 8192 = 50% RAM
    assert!((history.latest().unwrap().cpu_pct - 40.0).abs() < 0.1);
    assert!((history.latest().unwrap().ram_pct - 50.0).abs() < 0.1);
    assert!(history.samples().next().unwrap().time_secs >= 9.0);

    // Collapsed Chrome aggregates 16+24 = 40% raw (5.0% Rel on 8 cores), 1000MB (12.2% of 8192MB RAM)
    let mut expanded = HashSet::new();
    let collapsed = build_process_tree(
        &snap.entries,
        TaskTarget::Remote,
        "ayush@host",
        true,
        "",
        TaskSort::Mem,
        &expanded,
    );
    assert_eq!(collapsed.len(), 2);
    assert_eq!(collapsed[0].pid, 100);
    assert_eq!(format_cpu_value(collapsed[0].cpu_pct, snap.cpu_cores, CpuDisplayMode::Relative), "5.0%");
    assert_eq!(format_cpu_value(collapsed[0].cpu_pct, snap.cpu_cores, CpuDisplayMode::Absolute), "40.0%");
    assert_eq!(format_ram_pct(collapsed[0].mem_mb, snap.mem_total_mb), "12.2%");

    expanded.insert(100);
    let open = build_process_tree(
        &snap.entries,
        TaskTarget::Remote,
        "ayush@host",
        true,
        "",
        TaskSort::Mem,
        &expanded,
    );
    assert_eq!(open.len(), 3);
    assert_eq!(open[1].pid, 101);
    assert_eq!(open[1].depth, 1);

    // Render graph into headless egui frame
    let ctx = egui::Context::default();
    let p = Palette::resolve(true, BackdropKind::Solid, 100);
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(448.0, 626.0),
        )),
        ..Default::default()
    };
    let _ = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            usage_graph(ui, &history, 70.0, 80.0, &p);
        });
    });
}

#[test]
fn local_win32_tracker_reads_real_ppids_memory_and_cpu_delta() {
    let mut tracker = LocalSysTracker::default();
    let s1 = tracker.sample_snapshot();
    assert!(s1.error.is_none());
    assert!(s1.mem_total_mb > 0 && s1.mem_used_mb > 0);
    assert!(s1.cpu_cores >= 1);
    assert!(!s1.entries.is_empty());
    assert!(s1.entries.iter().any(|e| e.ppid > 0), "expected real PPIDs from Win32 snapshot");

    std::thread::sleep(std::time::Duration::from_millis(120));
    let s2 = tracker.sample_snapshot();
    assert!(s2.system_cpu_pct.is_some(), "expected delta system CPU% on second sample");
    let cpu = s2.system_cpu_pct.unwrap();
    assert!((0.0..=100.0).contains(&cpu));
}

#[test]
#[ignore = "Requires reachable SSH host in %APPDATA%\\deskkeep\\config.json"]
fn live_remote_tasks_fetch_and_tree() {
    let cfg_path = deskkeep::config::default_config_path();
    let (cfg, _) = AppConfig::load_or_init(&cfg_path);
    let conn: ConnectionConfig = cfg.connection;
    let s1 = fetch_remote_tasks(&conn, None);
    assert!(s1.error.is_none(), "ssh error: {:?}", s1.error);
    assert!(s1.cpu_cores >= 1 && s1.mem_total_mb > 0);
    std::thread::sleep(std::time::Duration::from_millis(400));
    let s2 = fetch_remote_tasks(&conn, s1.cpu_stat);
    assert!(s2.system_cpu_pct.is_some());
    let tree = build_process_tree(
        &s2.entries,
        TaskTarget::Remote,
        &conn.ssh_host,
        true,
        "",
        TaskSort::Mem,
        &HashSet::new(),
    );
    assert!(!tree.is_empty());
}

#[test]
fn native_win32_is_win_proc_running_matches_self_and_rejects_missing() {
    use deskkeep::platform::is_win_proc_running;
    let exe_name = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .expect("current_exe filename");
    assert!(is_win_proc_running(&exe_name));
    assert!(!is_win_proc_running("__deskkeep_nonexistent_proc_xyz__.exe"));
}

#[test]
fn end_to_end_proc_stat_deltas_override_stale_ps_lifetime_average() {
    use deskkeep::tasks::apply_proc_cpu_deltas;

    // Simulate a process whose ps %cpu lifetime average is still 40% even after it went idle
    let s1 = parse_remote_tasks_output(
        "__SYS__|2048/8192|0.20|8\n\
         __STAT__|cpu  2000 0 0 6000 0 0 0 0 0 0\n\
         __PT__|500|10000\n\
         __PT__|501|2000\n\
         500       1 ayush    40.0  2.0 163840 former_spinner\n\
         501       1 ayush     2.0  1.0  81920 active_now\n",
    );
    let mut s2 = parse_remote_tasks_output(
        "__SYS__|2048/8192|0.20|8\n\
         __STAT__|cpu  2050 0 0 6750 0 0 0 0 0 0\n\
         __PT__|500|10000\n\
         __PT__|501|2050\n\
         500       1 ayush    40.0  2.0 163840 former_spinner\n\
         501       1 ayush     2.0  1.0  81920 active_now\n",
    );
    s2.system_cpu_pct = compute_cpu_usage_pct(s1.cpu_stat.unwrap(), s2.cpu_stat.unwrap());
    apply_proc_cpu_deltas(&mut s2, s1.cpu_stat, Some(&s1.proc_ticks));

    // d_total = 800 ticks across 8 cores, busy = 50 => system CPU = 6.25%
    assert!((s2.system_cpu_pct.unwrap() - 6.25).abs() < 0.01);
    let spinner = s2.entries.iter().find(|e| e.pid == 500).unwrap();
    let active = s2.entries.iter().find(|e| e.pid == 501).unwrap();
    assert_eq!(format_cpu_value(spinner.cpu_pct, s2.cpu_cores, CpuDisplayMode::Relative), "0.0%");
    assert_eq!(format_cpu_value(active.cpu_pct, s2.cpu_cores, CpuDisplayMode::Absolute), "50.0%");
    assert_eq!(format_cpu_value(active.cpu_pct, s2.cpu_cores, CpuDisplayMode::Relative), "6.2%");
}

#[test]
fn local_windows_tdp_pdh_tracker_runs_without_panic() {
    let mut tracker = LocalSysTracker::default();
    let _first = tracker.sample_metrics_only_with_tdp(true);
    std::thread::sleep(std::time::Duration::from_millis(120));
    let second = tracker.sample_metrics_only_with_tdp(true);
    assert!(second.metrics_only);
    println!(
        "LOCAL_TDP: watts={:?} source={:?} detail={:?} reason={:?}",
        second.tdp_watts, second.tdp_source, second.tdp_detail, second.tdp_unavailable_reason
    );
    if let Some(w) = second.tdp_watts {
        assert!(w >= 0.0 && w <= 500.0, "unexpected local TDP reading: {w}W");
        assert!(!second.tdp_source.is_empty());
    }
}
