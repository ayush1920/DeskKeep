use deskkeep::tasks::{ProcEntry, TaskSort, TaskTarget, build_process_tree};
use std::collections::HashSet;

fn proc_e(pid: u32, ppid: u32, user: &str, name: &str, cpu: f32, mem_mb: f32) -> ProcEntry {
    ProcEntry {
        pid,
        ppid,
        user: user.to_string(),
        name: name.to_string(),
        cpu_pct: Some(cpu),
        mem_mb,
    }
}

fn sample_chrome_forest() -> Vec<ProcEntry> {
    vec![
        proc_e(1, 0, "root", "systemd", 0.5, 12.0),
        proc_e(1824, 1, "ayush", "xfce4-session", 0.2, 80.0),
        // Chrome tree #1 rooted at 95777
        proc_e(95777, 1824, "ayush", "chrome", 3.0, 340.0),
        proc_e(95793, 95777, "ayush", "chrome", 0.5, 75.0),
        proc_e(95874, 95793, "ayush", "chrome", 10.0, 240.0), // GPU
        proc_e(95794, 95777, "ayush", "chrome", 0.5, 75.0),
        proc_e(95796, 95794, "ayush", "chrome", 0.5, 20.0),
        proc_e(97005, 95796, "ayush", "chrome", 20.0, 500.0), // tab renderer
        proc_e(96243, 95796, "ayush", "chrome", 1.0, 160.0), // tab renderer
        // Unrelated separate process with the EXACT SAME name "chrome" (different PPID!)
        proc_e(55000, 1, "ayush", "chrome", 2.0, 100.0),
        // Music player
        proc_e(76288, 1, "ayush", "ytm-rs", 15.0, 170.0),
    ]
}

#[test]
fn groups_chrome_strictly_by_ppid_and_never_merges_same_name_unrelated_pids() {
    let entries = sample_chrome_forest();
    let expanded = HashSet::new();
    let rows = build_process_tree(
        &entries,
        TaskTarget::Remote,
        "ayush@host",
        true,
        "",
        TaskSort::Cpu,
        &expanded,
    );

    // Expect 3 independent roots: Chrome tree (95777), ytm-rs (76288), unrelated chrome (55000)
    // (systemd & xfce4-session are filtered out in Apps mode)
    assert_eq!(rows.len(), 3, "got rows: {rows:?}");
    assert_eq!(rows[0].pid, 95777);
    assert_eq!(rows[0].child_count, 6);
    assert!(rows[0].has_children && !rows[0].is_expanded);
    // Collapsed Chrome aggregates entire subtree: 3+0.5+10+0.5+0.5+20+1 = 35.5%, RAM = 1410 MB
    assert!((rows[0].cpu_pct.unwrap() - 35.5).abs() < 0.01);
    assert!((rows[0].mem_mb - 1410.0).abs() < 0.01);

    // Separate unrelated "chrome" (PID 55000) is NOT merged into PID 95777!
    let other_chrome = rows.iter().find(|r| r.pid == 55000).expect("separate chrome root");
    assert_eq!(other_chrome.child_count, 0);
    assert!(!other_chrome.has_children);
    assert!((other_chrome.mem_mb - 100.0).abs() < 0.01);
}

#[test]
fn expanding_parent_shows_own_values_and_nested_children_recursively() {
    let entries = sample_chrome_forest();
    let mut expanded = HashSet::new();
    expanded.insert(95777);
    let rows = build_process_tree(
        &entries,
        TaskTarget::Remote,
        "ayush@host",
        true,
        "",
        TaskSort::Mem,
        &expanded,
    );

    let root = rows.iter().find(|r| r.pid == 95777).unwrap();
    assert!(root.is_expanded);
    // Expanded parent reports OWN usage (340MB, 3%) rather than double-counting children
    assert!((root.mem_mb - 340.0).abs() < 0.01);
    assert!((root.cpu_pct.unwrap() - 3.0).abs() < 0.01);

    // Direct children of 95777 are 95793 (subtree 315M) and 95794 (subtree 755M)
    let d1: Vec<u32> = rows.iter().filter(|r| r.depth == 1).map(|r| r.pid).collect();
    assert_eq!(d1, vec![95794, 95793], "MEM sort puts heavier subtree 95794 first");

    // Expand 95794 -> 95796 -> tabs 97005 & 96243
    expanded.insert(95794);
    expanded.insert(95796);
    let deep = build_process_tree(
        &entries,
        TaskTarget::Remote,
        "ayush@host",
        true,
        "",
        TaskSort::Cpu,
        &expanded,
    );
    let tab = deep.iter().find(|r| r.pid == 97005).expect("nested renderer tab");
    assert_eq!(tab.depth, 3);
    assert_eq!(tab.ppid, 95796);
}

#[test]
fn search_keeps_ancestors_and_auto_expands_matching_branch() {
    let entries = sample_chrome_forest();
    let expanded = HashSet::new(); // nothing manually expanded
    let rows = build_process_tree(
        &entries,
        TaskTarget::Remote,
        "ayush@host",
        true,
        "97005",
        TaskSort::Cpu,
        &expanded,
    );

    let pids: Vec<u32> = rows.iter().map(|r| r.pid).collect();
    assert_eq!(pids, vec![95777, 95794, 95796, 97005]);
    assert!(rows[0].is_expanded && rows[1].is_expanded && rows[2].is_expanded);
    assert_eq!(rows[3].depth, 3);
}

#[test]
fn all_mode_preserves_systemd_root_and_handles_cycles_safely() {
    let mut entries = sample_chrome_forest();
    // Introduce a synthetic PPID cycle (900 -> 901 -> 900)
    entries.push(proc_e(900, 901, "ayush", "cycle_a", 1.0, 10.0));
    entries.push(proc_e(901, 900, "ayush", "cycle_b", 2.0, 20.0));

    let mut expanded = HashSet::new();
    expanded.insert(1);
    let rows = build_process_tree(
        &entries,
        TaskTarget::Remote,
        "ayush@host",
        false,
        "",
        TaskSort::Pid,
        &expanded,
    );

    assert!(rows.iter().any(|r| r.pid == 1 && r.depth == 0));
    assert!(rows.iter().any(|r| r.pid == 900));
}

#[test]
fn apps_mode_links_children_through_filtered_intermediate_wrapper() {
    let entries = vec![
        proc_e(100, 1, "ayush", "app_root", 1.0, 50.0),
        proc_e(101, 100, "ayush", "bash", 0.5, 5.0), // filtered out in Apps mode
        proc_e(102, 101, "ayush", "worker", 4.0, 60.0), // survives and links to 100!
    ];
    let mut expanded = HashSet::new();
    expanded.insert(100);
    let rows = build_process_tree(
        &entries,
        TaskTarget::Remote,
        "ayush@host",
        true,
        "",
        TaskSort::Pid,
        &expanded,
    );
    let pids: Vec<u32> = rows.iter().map(|r| r.pid).collect();
    assert_eq!(pids, vec![100, 102]);
    assert_eq!(rows[1].depth, 1);
}
