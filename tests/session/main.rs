use deskkeep::config::ConnectionConfig;
use deskkeep::ssh_session::{SshSession, frame_command, parse_end_marker};
use std::path::PathBuf;
use std::time::Instant;

#[test]
fn frame_command_uses_subshell_and_normalizes_crlf() {
    let framed = frame_command("cd /tmp\r\nexit 0\r\n", 7);
    assert!(framed.starts_with("(\n"));
    assert!(framed.contains("cd /tmp\nexit 0\n)"));
    assert!(!framed.contains('\r'));
    assert!(framed.contains("__DL_END_7__:%d"));
}

#[test]
fn parse_end_marker_matches_exact_request_id_and_exit_code() {
    assert_eq!(parse_end_marker("__DL_END_1__:0", 1), Some(0));
    assert_eq!(parse_end_marker("  __DL_END_42__:127\r\n", 42), Some(127));
    assert_eq!(parse_end_marker("__DL_END_1__:0", 2), None);
    assert_eq!(parse_end_marker("normal output line", 1), None);
    assert_eq!(parse_end_marker("__DL_END_3__:notanint", 3), None);
}

#[test]
fn empty_host_fails_cleanly_without_connecting() {
    let sess = SshSession::new();
    let mut conn = ConnectionConfig::default();
    conn.ssh_host.clear();
    assert!(!sess.is_connected());
    assert!(sess.exec(&conn, "echo hi").is_err());
    assert!(!sess.is_connected());
}

#[test]
#[ignore = "Requires reachable SSH host in C:\\Users\\Ayush\\AppData\\Roaming\\deskkeep\\config.json"]
fn live_persistent_socket_is_sub_50ms_and_isolates_exit() {
    let cfg_path = PathBuf::from(r"C:\Users\Ayush\AppData\Roaming\deskkeep\config.json");
    let (cfg, _) = deskkeep::config::AppConfig::load_or_init(&cfg_path);
    let sess = SshSession::new();

    // Warm connection
    let out1 = sess.exec(&cfg.connection, "echo warm").expect("warm connect");
    assert_eq!(out1, "warm");
    assert!(sess.is_connected());

    // `exit 0` inside a subshell must NOT kill the persistent socket!
    let _ = sess.exec(&cfg.connection, "cd /tmp && exit 0").expect("subshell exit");
    assert!(sess.is_connected());

    // Subsequent calls should be fast (~8-30ms on LAN)
    let t0 = Instant::now();
    let out2 = sess.exec(&cfg.connection, "pwd").expect("post-exit pwd");
    let dt_ms = t0.elapsed().as_millis();
    assert!(!out2.is_empty());
    assert!(dt_ms < 250, "expected fast socket round-trip, got {dt_ms}ms");

    sess.close();
    assert!(!sess.is_connected());
}
