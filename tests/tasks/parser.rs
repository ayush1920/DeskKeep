use deskkeep::config::ConnectionConfig;
use deskkeep::tasks::{
    TaskSort, TaskTarget, filter_and_sort, kill_process, parse_local_tasks_csv,
    parse_remote_tasks_output,
};

#[test]
fn parses_remote_snapshot_with_sys_stat_cores_and_ppid() {
    let raw = r#"__SYS__|3120/7800|0.42|8
__STAT__|cpu  1000 10 500 3000 50 0 10 0 0 0
  95777       1 ayush     2.9  4.4 349336 chrome
  95794   95777 ayush     0.1  0.9  75672 Web Content
  76288       1 ayush    59.5  2.2 174344 ytm-rs
bad line skipped
"#;
    let snap = parse_remote_tasks_output(raw);
    assert_eq!(snap.mem_used_mb, 3120);
    assert_eq!(snap.mem_total_mb, 7800);
    assert_eq!(snap.load_avg, "0.42");
    assert_eq!(snap.cpu_cores, 8);
    assert!(snap.cpu_stat.is_some());
    assert_eq!(snap.entries.len(), 3);
    assert_eq!(snap.total_procs, 3);

    assert_eq!(snap.entries[0].pid, 95777);
    assert_eq!(snap.entries[0].ppid, 1);
    assert_eq!(snap.entries[1].name, "Web Content");
    assert_eq!(snap.entries[1].ppid, 95777);
    assert!((snap.entries[2].mem_mb - 170.25).abs() < 0.2);
}

#[test]
fn parses_local_tasklist_csv_and_skips_pid_zero() {
    let csv = r#""System Idle Process","0","Services","0","8 K"
"chrome.exe","4120","Console","1","256,000 K"
"deskkeep.exe","8800","Console","1","40,960 K""#;
    let snap = parse_local_tasks_csv(csv);
    assert_eq!(snap.entries.len(), 2);
    assert_eq!(snap.entries[0].pid, 4120);
    assert_eq!(snap.entries[0].name, "chrome.exe");
    assert!((snap.entries[0].mem_mb - 250.0).abs() < 0.01);
    assert_eq!(snap.mem_used_mb, 290);
}

#[test]
fn filter_and_sort_flat_list_handles_apps_search_and_sort_modes() {
    let raw = r#"__SYS__|2000/8000|0.10|4
    100       1 ayush    10.0  1.0 102400 alpha
    200       1 ayush     5.0  4.0 409600 beta
    300       1 root     50.0  8.0 819200 root_svc
    400       1 ayush     1.0  0.1  10240 bash"#;
    let snap = parse_remote_tasks_output(raw);

    let by_cpu = filter_and_sort(
        &snap.entries,
        TaskTarget::Remote,
        "ayush@host",
        true,
        "",
        TaskSort::Cpu,
    );
    assert_eq!(by_cpu.iter().map(|e| e.pid).collect::<Vec<_>>(), vec![100, 200]);

    let by_mem = filter_and_sort(
        &snap.entries,
        TaskTarget::Remote,
        "ayush@host",
        true,
        "",
        TaskSort::Mem,
    );
    assert_eq!(by_mem.iter().map(|e| e.pid).collect::<Vec<_>>(), vec![200, 100]);

    let all_pid = filter_and_sort(
        &snap.entries,
        TaskTarget::Remote,
        "ayush@host",
        false,
        "",
        TaskSort::Pid,
    );
    assert_eq!(all_pid.len(), 4);
    assert_eq!(all_pid[0].pid, 100);
}

#[test]
fn kill_process_refuses_protected_pids_zero_and_one() {
    let conn = ConnectionConfig::default();
    assert!(kill_process(TaskTarget::Remote, &conn, 0, false).is_err());
    assert!(kill_process(TaskTarget::Remote, &conn, 1, true).is_err());
    assert!(kill_process(TaskTarget::Local, &conn, 0, false).is_err());
    assert!(kill_process(TaskTarget::Local, &conn, 1, true).is_err());
}

#[test]
fn computes_instantaneous_proc_cpu_deltas_from_proc_ticks() {
    use deskkeep::tasks::{CpuStatSample, apply_proc_cpu_deltas};

    let raw1 = r#"__SYS__|2000/8000|0.50|8
__STAT__|cpu  1000 0 0 3000 0 0 0 0
__PT__|100|500
__PT__|200|1000
  100       1 ayush    12.0  1.0 102400 alpha
  200       1 ayush    25.0  2.0 204800 beta"#;
    let raw2 = r#"__SYS__|2000/8000|0.50|8
__STAT__|cpu  1400 0 0 3400 0 0 0 0
__PT__|100|550
__PT__|200|1000
__PT__|300|10
  100       1 ayush    12.0  1.0 102400 alpha
  200       1 ayush    25.0  2.0 204800 beta
  300       1 ayush     3.0  0.5  51200 brand_new"#;
    let s1 = parse_remote_tasks_output(raw1);
    let mut s2 = parse_remote_tasks_output(raw2);
    assert_eq!(s1.proc_ticks.get(&100), Some(&500));
    assert_eq!(s2.proc_ticks.get(&100), Some(&550));

    // d_total = (1400+3400) - (1000+3000) = 800 ticks across 8 cores (= 100 ticks/core)
    // PID 100: +50 ticks / 800 * 8 * 100 = 50.0% raw (1 full core = 100%)
    // PID 200: +0 ticks => 0.0% instantaneous (overrides ps lifetime 25.0%!)
    // PID 300: new process without previous sample keeps ps fallback (3.0%)
    let prev_stat = Some(CpuStatSample { total: 4000, idle: 3000 });
    apply_proc_cpu_deltas(&mut s2, prev_stat, Some(&s1.proc_ticks));
    let p100 = s2.entries.iter().find(|e| e.pid == 100).unwrap();
    let p200 = s2.entries.iter().find(|e| e.pid == 200).unwrap();
    let p300 = s2.entries.iter().find(|e| e.pid == 300).unwrap();
    assert!((p100.cpu_pct.unwrap() - 50.0).abs() < 0.01);
    assert!((p200.cpu_pct.unwrap() - 0.0).abs() < 0.01);
    assert!((p300.cpu_pct.unwrap() - 3.0).abs() < 0.01);
}

#[test]
fn proc_cpu_deltas_handle_counter_reset_stale_stat_clamp_and_bad_lines() {
    use deskkeep::tasks::{CpuStatSample, apply_proc_cpu_deltas};

    let raw1 = r#"__SYS__|2000/8000|0.50|4
__STAT__|cpu  1000 0 0 1000 0 0 0 0
__PT__|10|500
__PT__|20|100
__PT__|bad|xyz
__PT__|30|notanumber
  10       1 ayush    15.0  1.0 102400 reused_pid
  20       1 ayush     5.0  1.0 102400 spike"#;
    let raw2 = r#"__SYS__|2000/8000|0.50|4
__STAT__|cpu  1100 0 0 1000 0 0 0 0
__PT__|10|200
__PT__|20|99999
  10       1 ayush    15.0  1.0 102400 reused_pid
  20       1 ayush     5.0  1.0 102400 spike"#;

    let s1 = parse_remote_tasks_output(raw1);
    assert_eq!(s1.proc_ticks.len(), 2); // malformed __PT__ lines skipped

    // Stale/identical total ticks must be a safe no-op
    let mut stale = parse_remote_tasks_output(raw2);
    stale.cpu_stat = s1.cpu_stat;
    apply_proc_cpu_deltas(&mut stale, s1.cpu_stat, Some(&s1.proc_ticks));
    assert!((stale.entries[0].cpu_pct.unwrap() - 15.0).abs() < 0.01);
    assert!((stale.entries[1].cpu_pct.unwrap() - 5.0).abs() < 0.01);

    // PID reuse (cur < prev) preserves fallback; huge delta clamps to cores * 100% (400%)
    let mut s2 = parse_remote_tasks_output(raw2);
    apply_proc_cpu_deltas(
        &mut s2,
        Some(CpuStatSample { total: 2000, idle: 1000 }),
        Some(&s1.proc_ticks),
    );
    let p10 = s2.entries.iter().find(|e| e.pid == 10).unwrap();
    let p20 = s2.entries.iter().find(|e| e.pid == 20).unwrap();
    assert!((p10.cpu_pct.unwrap() - 15.0).abs() < 0.01);
    assert!((p20.cpu_pct.unwrap() - 400.0).abs() < 0.01);
}

#[test]
fn parses_remote_tdp_markers_across_rapl_hwmon_battery_and_blocked() {
    let rapl = parse_remote_tasks_output(
        "__SYS__|2000/8000|0.50|4\n__TDP__|rapl|123456789|262143328850|25000000|105.25",
    );
    assert_eq!(rapl.tdp_source, "RAPL");
    assert_eq!(rapl.tdp_limit_watts, Some(25.0));
    assert_eq!(rapl.rapl_sample.unwrap().energy_uj, 123_456_789);
    assert!(rapl.tdp_unavailable_reason.is_none());

    let hwmon = parse_remote_tasks_output("__SYS__|2000/8000|0.50|4\n__TDP__|hwmon|18500000|45000000");
    assert_eq!(hwmon.tdp_source, "hwmon");
    assert!((hwmon.tdp_watts.unwrap() - 18.5).abs() < 0.01);
    assert_eq!(hwmon.tdp_limit_watts, Some(45.0));

    let bat = parse_remote_tasks_output("__SYS__|2000/8000|0.50|4\n__TDP__|battery|9200000|0");
    assert_eq!(bat.tdp_source, "Battery");
    assert!((bat.tdp_watts.unwrap() - 9.2).abs() < 0.01);

    let blocked =
        parse_remote_tasks_output("__SYS__|2000/8000|0.50|4\n__TDP__|blocked|rapl-permission|25000000");
    assert_eq!(blocked.tdp_unavailable_reason.as_deref(), Some("rapl-permission"));
    assert_eq!(blocked.tdp_limit_watts, Some(25.0));
}
