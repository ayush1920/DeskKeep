use deskkeep::kvm_shield::{
    LINUX_SCROLL_SCALE, SHIELD_SIZE, SHIELD_TAG, cursor_outside_comfort_zone,
    is_deskflow_desk_class, scale_wheel_delta, shield_origin_for_cursor, should_relay_wheel,
};
use deskkeep::platform::{assign_process_handle_to_job, create_kill_on_close_job, upsert_ini_key};

#[test]
fn deskflow_desk_class_matches_exact() {
    assert!(is_deskflow_desk_class("DeskflowDesk"));
    assert!(!is_deskflow_desk_class("DeskflowDesk2"));
    assert!(!is_deskflow_desk_class("deskflowdesk"));
    assert!(!is_deskflow_desk_class("Chrome_WidgetWin_1"));
    assert!(!is_deskflow_desk_class(""));
}

#[test]
fn shield_origin_centers_on_cursor() {
    assert_eq!(shield_origin_for_cursor(960, 600, SHIELD_SIZE), (896, 536));
    assert_eq!(shield_origin_for_cursor(0, 0, 128), (-64, -64));
}

#[test]
fn cursor_comfort_zone_detects_leave_recenter() {
    let (ox, oy) = shield_origin_for_cursor(1919, 415, SHIELD_SIZE);
    assert!(!cursor_outside_comfort_zone(1919, 415, ox, oy, SHIELD_SIZE));
    assert!(!cursor_outside_comfort_zone(1919 + 30, 415 - 20, ox, oy, SHIELD_SIZE));
    assert!(cursor_outside_comfort_zone(960, 600, ox, oy, SHIELD_SIZE));
    assert!(cursor_outside_comfort_zone(1919 + 40, 415, ox, oy, SHIELD_SIZE));
}

#[test]
fn wheel_relay_guards_zero_and_self_tag() {
    assert!(should_relay_wheel(120, 0));
    assert!(should_relay_wheel(-30, 0x1234));
    assert!(!should_relay_wheel(0, 0));
    assert!(!should_relay_wheel(120, SHIELD_TAG));
    assert!(!should_relay_wheel(-120, SHIELD_TAG));
}

#[test]
fn scale_wheel_delta_halves_and_preserves_fractional_remainder() {
    assert_eq!(LINUX_SCROLL_SCALE, 0.5);
    let mut rem = 0.0;
    assert_eq!(scale_wheel_delta(120, &mut rem, LINUX_SCROLL_SCALE), 60);
    assert_eq!(rem, 0.0);
    assert_eq!(scale_wheel_delta(-120, &mut rem, LINUX_SCROLL_SCALE), -60);
    assert_eq!(rem, 0.0);
    // Odd small deltas accumulate cleanly without losing half-units
    assert_eq!(scale_wheel_delta(1, &mut rem, LINUX_SCROLL_SCALE), 0);
    assert_eq!(scale_wheel_delta(1, &mut rem, LINUX_SCROLL_SCALE), 1);
    assert_eq!(rem, 0.0);
    assert_eq!(scale_wheel_delta(-1, &mut rem, LINUX_SCROLL_SCALE), 0);
    assert_eq!(scale_wheel_delta(-1, &mut rem, LINUX_SCROLL_SCALE), -1);
    assert_eq!(rem, 0.0);
}

#[test]
fn upsert_ini_key_inserts_into_existing_section_without_clobber() {
    let src = "[core]\nport=24800\n\n[server]\nexternalConfig=true\nswitchDelay=50\n\n[log]\nlevel=Info\n";
    let out = upsert_ini_key(src, "server", "win32KeepForeground", "false");
    assert!(out.contains("[server]\nexternalConfig=true\nswitchDelay=50\nwin32KeepForeground=false\n\n[log]\nlevel=Info\n"));
    assert!(out.contains("[core]\nport=24800\n"));
}

#[test]
fn upsert_ini_key_updates_existing_value_and_preserves_crlf() {
    let src = "[server]\r\nwin32KeepForeground=true\r\nswitchDelay=50\r\n";
    let out = upsert_ini_key(src, "server", "win32KeepForeground", "false");
    assert_eq!(out, "[server]\r\nwin32KeepForeground=false\r\nswitchDelay=50\r\n");
}

#[test]
fn upsert_ini_key_appends_missing_section() {
    let src = "[core]\nport=24800\n";
    let out = upsert_ini_key(src, "server", "win32KeepForeground", "false");
    assert_eq!(out, "[core]\nport=24800\n\n[server]\nwin32KeepForeground=false\n");
}

#[test]
fn upsert_ini_key_ignores_matching_key_in_other_section() {
    let src = "[other]\nwin32KeepForeground=true\n\n[server]\nswitchDelay=50\n";
    let out = upsert_ini_key(src, "server", "win32KeepForeground", "false");
    assert!(out.contains("[other]\nwin32KeepForeground=true\n"));
    assert!(out.contains("[server]\nswitchDelay=50\nwin32KeepForeground=false\n"));
}

#[test]
#[cfg(target_os = "windows")]
fn kill_on_close_job_terminates_assigned_child() {
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::time::{Duration, Instant};

    let job = create_kill_on_close_job().expect("CreateJobObjectW should succeed");
    assert_ne!(job, 0);
    assert!(!assign_process_handle_to_job(0, 0));

    let mut child = Command::new("cmd.exe")
        .args(["/C", "ping -n 30 127.0.0.1 >nul"])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .expect("spawn dummy child");
    assert!(assign_process_handle_to_job(job, child.as_raw_handle() as usize));

    // Closing the job handle must terminate the assigned child automatically.
    unsafe {
        windows_sys::Win32::Foundation::CloseHandle(job as windows_sys::Win32::Foundation::HANDLE);
    }

    let deadline = Instant::now() + Duration::from_secs(3);
    let exited = loop {
        if let Ok(Some(_)) = child.try_wait() {
            break true;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            break false;
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    assert!(exited, "child assigned to kill-on-close job should exit when job closes");
}
