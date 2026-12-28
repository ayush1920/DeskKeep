use deskkeep::config::{AppConfig, format_native_label, is_auto_setting, shell_quote};

#[test]
fn formats_native_labels_dynamically() {
    assert_eq!(format_native_label("1366x768"), "Native (768p)");
    assert_eq!(format_native_label("1920x1080"), "Native (1080p)");
    assert_eq!(format_native_label("2560x1440"), "Native (1440p)");
    assert_eq!(format_native_label("3840x2160"), "Native (4K)");
    assert_eq!(format_native_label("7680x4320"), "Native (8K)");
    assert_eq!(format_native_label("—"), "Native");
    assert_eq!(format_native_label(""), "Native");
}

#[test]
fn auto_setting_recognizes_empty_and_auto_case_insensitively() {
    assert!(is_auto_setting(""));
    assert!(is_auto_setting("   "));
    assert!(is_auto_setting("auto"));
    assert!(is_auto_setting(" AUTO "));
    assert!(!is_auto_setting("1920x1080"));
    assert!(!is_auto_setting("1366x768"));
}

#[test]
fn shell_quote_handles_home_and_single_quotes() {
    assert_eq!(shell_quote("$HOME/.Xauthority"), "\"$HOME/.Xauthority\"");
    assert_eq!(shell_quote("HDMI-1"), "'HDMI-1'");
    assert_eq!(shell_quote("it's"), "'it'\"'\"'s'");
}

#[test]
fn sanitize_clamps_values_and_fills_launchers() {
    let mut cfg = AppConfig::default();
    cfg.tint_opacity = 5;
    cfg.poll_interval_secs = 99;
    cfg.app_title = "   ".to_string();
    cfg.connection.audio_port = 0;
    cfg.launchers.clear();
    cfg.sanitize();

    assert_eq!(cfg.tint_opacity, 20);
    assert_eq!(cfg.poll_interval_secs, 3);
    assert_eq!(cfg.poll_interval_ms, 3000);
    cfg.poll_interval_secs = 1;
    cfg.poll_interval_ms = 0;
    cfg.sanitize();
    assert_eq!(cfg.poll_interval_secs, 1);
    assert_eq!(cfg.poll_interval_ms, 1000);
    cfg.poll_interval_ms = 100;
    cfg.sanitize();
    assert_eq!(cfg.poll_interval_ms, 100);
    assert_eq!(cfg.poll_interval_secs, 1);
    assert_eq!(cfg.app_title, "DeskKeep");
    assert_eq!(cfg.connection.audio_port, 24801);
    assert!(cfg.launchers.len() >= 2);
}

#[test]
fn default_config_uses_auto_native_resolution() {
    let cfg = AppConfig::default();
    assert!(is_auto_setting(&cfg.paths.native_mode));
    assert!(is_auto_setting(&cfg.paths.native_label));
    assert_eq!(cfg.paths.alt_mode, "1920x1080");
    assert!(!cfg.show_tdp_monitor, "TDP monitor must be disabled by default");
}

#[test]
fn tdp_monitor_setting_defaults_false_for_legacy_json_and_roundtrips() {
    let legacy: AppConfig = serde_json::from_str(r#"{"app_title":"Legacy"}"#).unwrap();
    assert!(!legacy.show_tdp_monitor);

    let mut cfg = AppConfig::default();
    cfg.show_tdp_monitor = true;
    let json = serde_json::to_string(&cfg).unwrap();
    let decoded: AppConfig = serde_json::from_str(&json).unwrap();
    assert!(decoded.show_tdp_monitor);
}
