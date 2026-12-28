use deskkeep::tasks::{
    CpuStatSample, HISTORY_WINDOW_SECS, UsageHistory, compute_cpu_usage_pct, parse_proc_stat,
};

#[test]
fn parses_linux_proc_stat_line_including_iowait_and_softirq() {
    let s = parse_proc_stat("cpu  1140702 12 740236 5253289 10430 0 12432 0 0 0")
        .expect("valid proc stat line");
    assert_eq!(s.total, 1140702 + 12 + 740236 + 5253289 + 10430 + 12432);
    assert_eq!(s.idle, 5253289 + 10430);

    assert!(parse_proc_stat("cpu0 10 20 30 40").is_none());
    assert!(parse_proc_stat("cpu 10 20").is_none());
    assert!(parse_proc_stat("intr 12345").is_none());
}

#[test]
fn computes_cpu_delta_accurately_and_handles_edge_cases() {
    let s0 = CpuStatSample { total: 1000, idle: 600 };
    let s1 = CpuStatSample { total: 1400, idle: 700 };
    // busy = 300 / 400 = 75%
    let pct = compute_cpu_usage_pct(s0, s1).expect("delta");
    assert!((pct - 75.0).abs() < 0.01, "expected 75%, got {pct}");

    // Real sample captured from IdeaPad 520
    let r0 = parse_proc_stat("cpu  1140702 12 740236 5253289 10430 0 12432 0 0 0").unwrap();
    let r1 = parse_proc_stat("cpu  1140884 12 740366 5253371 10430 0 12433 0 0 0").unwrap();
    let real_pct = compute_cpu_usage_pct(r0, r1).unwrap();
    assert!((real_pct - 79.24).abs() < 0.2, "got {real_pct}");

    // Zero or backwards delta safely returns None
    assert_eq!(compute_cpu_usage_pct(s1, s1), None);
    assert_eq!(compute_cpu_usage_pct(s1, s0), None);
    assert_eq!(
        compute_cpu_usage_pct(
            CpuStatSample { total: 100, idle: 80 },
            CpuStatSample { total: 200, idle: 70 }
        ),
        None
    );
}

#[test]
fn usage_history_scrolls_and_prunes_beyond_60_seconds() {
    let mut h = UsageHistory::default();
    assert_eq!(h.window_secs(), HISTORY_WINDOW_SECS);
    assert!(h.is_empty());

    for t in 0..=90 {
        h.push(t as f64, (t % 100) as f32, 40.0 + (t % 20) as f32);
    }

    // Should retain samples covering [30s..=90s] (plus at most one anchor before 30s)
    let first_t = h.samples().next().unwrap().time_secs;
    assert!(first_t >= 29.0 && first_t <= 30.0, "first_t={first_t}");
    assert_eq!(h.latest().unwrap().time_secs, 90.0);
    assert!(h.len() <= 62, "unexpected buffer growth: {}", h.len());

    let pts = h.normalized_points(90.0);
    assert!((pts.first().unwrap().0 - 0.0).abs() < 0.02);
    assert!((pts.last().unwrap().0 - 1.0).abs() < 0.001);
}

#[test]
fn usage_history_clamps_values_and_resets_on_clock_rewind() {
    let mut h = UsageHistory::new(60.0);
    h.push(10.0, -5.0, 140.0);
    let s = h.latest().unwrap();
    assert_eq!(s.cpu_pct, 0.0);
    assert_eq!(s.ram_pct, 100.0);

    // Near-duplicate timestamps overwrite in place
    h.push(10.02, 22.0, 55.0);
    assert_eq!(h.len(), 1);
    assert_eq!(h.latest().unwrap().cpu_pct, 22.0);

    // Rewinding clock (e.g. target reset) clears stale series cleanly
    h.push(1.0, 12.0, 33.0);
    assert_eq!(h.len(), 1);
    assert_eq!(h.latest().unwrap().time_secs, 1.0);

    h.clear();
    assert!(h.is_empty());
}
