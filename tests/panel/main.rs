use deskkeep::config::AppConfig;
use deskkeep::panel::{
    PanelMode, ScreenTarget, build_hdmi_res_cmd, build_panel_apply_cmd, format_panel_badge,
    format_panel_header, is_panel_physically_on, parse_poll_line, resolve_panel_plan,
};

#[test]
fn full_panel_matrix_auto_on_off_across_all_screens() {
    let targets = [
        ScreenTarget::HdmiNative,
        ScreenTarget::HdmiAlt,
        ScreenTarget::StreamHdmiOn,
        ScreenTarget::StreamVirtualOnly,
        ScreenTarget::LaptopOnly,
    ];

    for mode in PanelMode::all() {
        for hdmi_connected in [true, false] {
            for target in targets {
                let plan =
                    resolve_panel_plan(mode, hdmi_connected, target, "HDMI-1", "Virtual-2-1");
                let expected_lit = match mode {
                    PanelMode::Auto => !hdmi_connected,
                    PanelMode::On => true,
                    PanelMode::Off => false,
                };
                assert_eq!(
                    plan.want_lit, expected_lit,
                    "mode={mode:?} hdmi={hdmi_connected} target={target:?}"
                );

                if target == ScreenTarget::LaptopOnly {
                    assert!(
                        plan.want_xrandr_on,
                        "LaptopOnly must keep sole CRTC attached"
                    );
                    assert_eq!(plan.keep_primary_when_off, !expected_lit);
                    assert_eq!(plan.right_of_output, None);
                } else if expected_lit {
                    assert!(plan.want_xrandr_on);
                    assert!(!plan.keep_primary_when_off);
                    let expected_anchor = if target == ScreenTarget::StreamVirtualOnly {
                        "Virtual-2-1"
                    } else {
                        "HDMI-1"
                    };
                    assert_eq!(plan.right_of_output.as_deref(), Some(expected_anchor));
                } else {
                    assert!(!plan.want_xrandr_on);
                    assert!(!plan.keep_primary_when_off);
                    assert_eq!(plan.right_of_output, None);
                }
            }
        }
    }
}

#[test]
fn auto_panel_blanks_when_hdmi_connected_and_lights_when_disconnected() {
    let p_conn = resolve_panel_plan(
        PanelMode::Auto,
        true,
        ScreenTarget::HdmiNative,
        "HDMI-1",
        "Virtual-2-1",
    );
    assert!(!p_conn.want_lit && !p_conn.want_xrandr_on);

    let p_virt = resolve_panel_plan(
        PanelMode::Auto,
        true,
        ScreenTarget::StreamVirtualOnly,
        "HDMI-1",
        "Virtual-2-1",
    );
    assert!(!p_virt.want_lit && !p_virt.want_xrandr_on);

    let p_disc = resolve_panel_plan(
        PanelMode::Auto,
        false,
        ScreenTarget::LaptopOnly,
        "HDMI-1",
        "Virtual-2-1",
    );
    assert!(p_disc.want_lit && p_disc.want_xrandr_on && !p_disc.keep_primary_when_off);
}

#[test]
fn override_on_and_off_work_across_every_mode() {
    for target in [
        ScreenTarget::HdmiNative,
        ScreenTarget::HdmiAlt,
        ScreenTarget::StreamHdmiOn,
    ] {
        let on = resolve_panel_plan(PanelMode::On, true, target, "HDMI-1", "Virtual-2-1");
        assert!(on.want_lit && on.want_xrandr_on);
        assert_eq!(on.right_of_output.as_deref(), Some("HDMI-1"));

        let off = resolve_panel_plan(PanelMode::Off, false, target, "HDMI-1", "Virtual-2-1");
        assert!(!off.want_lit && !off.want_xrandr_on);
    }

    let v_on = resolve_panel_plan(
        PanelMode::On,
        true,
        ScreenTarget::StreamVirtualOnly,
        "HDMI-1",
        "Virtual-2-1",
    );
    assert!(v_on.want_lit && v_on.right_of_output.as_deref() == Some("Virtual-2-1"));

    let l_off = resolve_panel_plan(
        PanelMode::Off,
        false,
        ScreenTarget::LaptopOnly,
        "HDMI-1",
        "Virtual-2-1",
    );
    assert!(!l_off.want_lit && l_off.want_xrandr_on && l_off.keep_primary_when_off);
}

#[test]
fn physical_panel_on_requires_crtc_and_backlight() {
    assert!(!is_panel_physically_on(false, 0, 6000));
    assert!(!is_panel_physically_on(false, 4, 0));
    assert!(!is_panel_physically_on(true, 4, 6000));
    assert!(!is_panel_physically_on(true, 0, 0));
    assert!(is_panel_physically_on(true, 0, 6000));
    assert!(is_panel_physically_on(true, -1, -1));
}

#[test]
fn panel_status_formatting_handles_all_modes_and_offline() {
    assert_eq!(format_panel_badge(PanelMode::Auto, false, true), "Auto · Off");
    assert_eq!(format_panel_badge(PanelMode::Auto, true, true), "Auto · On");
    assert_eq!(format_panel_badge(PanelMode::On, true, true), "On");
    assert_eq!(format_panel_badge(PanelMode::Off, false, true), "Off");
    assert_eq!(format_panel_badge(PanelMode::Auto, false, false), "Auto · —");

    assert_eq!(
        format_panel_header(PanelMode::Auto, false, true),
        "Panel Auto · Off"
    );
    assert_eq!(
        format_panel_header(PanelMode::Auto, true, true),
        "Panel Auto · On"
    );
    assert_eq!(format_panel_header(PanelMode::On, true, true), "Panel On");
    assert_eq!(format_panel_header(PanelMode::Off, false, true), "Panel Off");
    assert_eq!(format_panel_header(PanelMode::On, true, false), "Panel —");
}

#[test]
fn parse_poll_line_covers_hdmi_dual_virtual_and_laptop_only() {
    let p = parse_poll_line(
        "windows_lan_audio|HDMI-1|1366x768|1366x768|1366x768|1|64|no|0|1|0|4|0",
    );
    assert_eq!(p.audio_label, "Win LAN");
    assert_eq!(p.active_output, "HDMI-1");
    assert_eq!(p.phys_mode, "1366x768");
    assert_eq!(p.preferred_mode, "1366x768");
    assert!(p.alt_supported && p.hdmi_connected);
    assert!(!p.panel_physically_on());

    let p = parse_poll_line(
        "alsa_output.hdmi-stereo|HDMI-1|1920x1080|1920x1080|1366x768|1|92|no|0|1|1|0|6000",
    );
    assert_eq!(p.audio_label, "HDMI");
    assert_eq!(p.phys_mode, "1920x1080");
    assert!(p.panel_physically_on());

    let p = parse_poll_line(
        "sink-sunshine-stereo|Virtual-2-1|2560x1440|2560x1440|1366x768|1|100|yes|1|1|0|4|0",
    );
    assert_eq!(p.audio_label, "Moonlight");
    assert!(p.muted && p.screensaver_active && p.hdmi_connected);
    assert!(!p.panel_physically_on());

    let p = parse_poll_line(
        "alsa_output.analog-stereo|eDP-1|1920x1080|1920x1080|1920x1080|0|50|no|0|0|1|0|0",
    );
    assert_eq!(p.audio_label, "Speaker");
    assert!(!p.hdmi_connected && p.panel_xrandr_on);
    assert!(!p.panel_physically_on());
}

#[test]
fn generated_commands_persist_panel_mode_and_respect_config() {
    let mut cfg = AppConfig::default();
    cfg.panel_mode = PanelMode::On;
    cfg.paths.hdmi_output = "HDMI-1".to_string();
    cfg.paths.internal_output = "eDP-1".to_string();

    let apply = build_panel_apply_cmd(&cfg, PanelMode::On);
    assert!(apply.contains("panel-mode"));
    assert!(apply.contains("'on'"));
    assert!(apply.contains("deskkeep-apply-panel.sh"));
    assert!(apply.contains("--right-of \"$PRIMARY\""));
    assert!(apply.contains("toggle-screen"));

    let res_alt = build_hdmi_res_cmd(&cfg, true, "1920x1080", 120);
    assert!(res_alt.contains("--mode '1920x1080'"));
    assert!(res_alt.contains("set-dpi.sh 120"));
    assert!(res_alt.contains("xfce4-screensaver-command -d"));
    assert!(res_alt.contains("xset dpms force on"));
    assert!(res_alt.contains("'on'"));

    cfg.panel_mode = PanelMode::Off;
    cfg.paths.remote_toggle_screen_cmd.clear();
    cfg.paths.remote_set_dpi_script.clear();
    let res_nat = build_hdmi_res_cmd(&cfg, false, "", 96);
    assert!(res_nat.contains("--auto"));
    assert!(res_nat.contains("'off'"));
    assert!(!res_nat.contains("set-dpi.sh"));
}

#[test]
fn panel_mode_config_roundtrip_and_legacy_default() {
    let legacy = r#"{"app_title": "Test", "theme_dark": true}"#;
    let parsed: AppConfig = serde_json::from_str(legacy).expect("legacy config must deserialize");
    assert_eq!(parsed.panel_mode, PanelMode::Auto);

    let mut cfg = AppConfig::default();
    cfg.panel_mode = PanelMode::On;
    let json = serde_json::to_string(&cfg).expect("serialize");
    let back: AppConfig = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back.panel_mode, PanelMode::On);
}
