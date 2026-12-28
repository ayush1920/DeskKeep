use crate::config::{AppConfig, BackdropKind, BlurLevel, ConnectionConfig, KvmEdge};
use crate::panel::build_panel_apply_cmd;
use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::c_void;
use std::fs;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetClientRect, GetWindowLongPtrW, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION,
    HTCLIENT, HTLEFT, HWND_NOTOPMOST, HWND_TOPMOST, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT,
    MINMAXINFO, STYLESTRUCT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SetWindowLongPtrW, SetWindowPos, WM_GETMINMAXINFO, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCHITTEST,
    WM_NCLBUTTONDBLCLK, WM_NCPAINT, WM_STYLECHANGING, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
    WS_SYSMENU, WS_THICKFRAME,
};

pub const MIN_WINDOW_W: f32 = 568.0;
pub const MIN_WINDOW_H: f32 = 626.0;
pub const STATIC_WINDOW_W: f32 = MIN_WINDOW_W;
pub const STATIC_WINDOW_H: f32 = MIN_WINDOW_H;
pub const TITLEBAR_LOGICAL_H: f32 = 38.0;
const TITLEBAR_BUTTONS_LOGICAL_W: f32 = 76.0; // Minimize + Close only
const RESIZE_BORDER_LOGICAL: f32 = 6.0;

const WM_NCUAHDRAWCAPTION: u32 = 0x00AE;
const WM_NCUAHDRAWFRAME: u32 = 0x00AF;
// Strip caption/sysmenu/min/max so no default Windows icons ever appear; keep WS_THICKFRAME for native borderless resize
const BORDERLESS_STRIP: u32 = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;

const DWMSBT_NONE: i32 = 1;
const DWMSBT_MAINWINDOW: i32 = 2; // Mica
const WCA_ACCENT_POLICY: u32 = 19;
const ACCENT_DISABLED: i32 = 0;
const ACCENT_ENABLE_BLURBEHIND: i32 = 3;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: i32 = 4;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub static UI_SCALE_BITS: AtomicU32 = AtomicU32::new(0x3F80_0000); // 1.0f32
static SUBCLASS_INSTALLED: AtomicBool = AtomicBool::new(false);

#[repr(C)]
struct AccentPolicy {
    accent_state: i32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut c_void,
    cb_data: usize,
}

type SetWindowCompositionAttributeFn =
    unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

/// Computes Win32 `WM_NCHITTEST` zone for a resizable borderless window.
pub fn borderless_hit_test(x: i32, y: i32, width: i32, height: i32, scale: f32) -> i32 {
    let s = scale.max(1.0);
    let b = (RESIZE_BORDER_LOGICAL * s).round() as i32;
    let tb_h = (TITLEBAR_LOGICAL_H * s).round() as i32;
    let btn_w = (TITLEBAR_BUTTONS_LOGICAL_W * s).round() as i32;

    let on_left = x < b;
    let on_right = x >= width - b;
    let on_top = y < b;
    let on_bottom = y >= height - b;

    if on_top && on_left {
        return HTTOPLEFT as i32;
    }
    if on_top && on_right {
        return HTTOPRIGHT as i32;
    }
    if on_bottom && on_left {
        return HTBOTTOMLEFT as i32;
    }
    if on_bottom && on_right {
        return HTBOTTOMRIGHT as i32;
    }
    if on_left {
        return HTLEFT as i32;
    }
    if on_right {
        return HTRIGHT as i32;
    }
    if on_top {
        return HTTOP as i32;
    }
    if on_bottom {
        return HTBOTTOM as i32;
    }
    if y >= 0 && y < tb_h && x < width - btn_w {
        return HTCAPTION as i32;
    }
    HTCLIENT as i32
}

unsafe extern "system" fn borderless_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    _ref_data: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_STYLECHANGING if wparam as i32 == GWL_STYLE => {
                let ss = &mut *(lparam as *mut STYLESTRUCT);
                ss.styleNew = (ss.styleNew & !BORDERLESS_STRIP) | WS_THICKFRAME;
            }
            WM_NCCALCSIZE if wparam != 0 => return 0,
            WM_GETMINMAXINFO => {
                let scale = f32::from_bits(UI_SCALE_BITS.load(Ordering::Relaxed)).max(1.0);
                let min_w = (MIN_WINDOW_W * scale).round() as i32;
                let min_h = (MIN_WINDOW_H * scale).round() as i32;
                let mmi = &mut *(lparam as *mut MINMAXINFO);
                mmi.ptMinTrackSize.x = min_w;
                mmi.ptMinTrackSize.y = min_h;
                return 0;
            }
            WM_NCACTIVATE => {
                DefSubclassProc(hwnd, msg, wparam, -1);
                return 1;
            }
            WM_NCPAINT | WM_NCUAHDRAWCAPTION | WM_NCUAHDRAWFRAME | WM_NCLBUTTONDBLCLK => {
                return 0;
            }
            // Resizable borderless window: outer edges resize, left titlebar drags, min/close stay clickable
            WM_NCHITTEST => {
                let scale = f32::from_bits(UI_SCALE_BITS.load(Ordering::Relaxed)).max(1.0);
                let mut pt = POINT {
                    x: (lparam as i16) as i32,
                    y: ((lparam >> 16) as i16) as i32,
                };
                if ScreenToClient(hwnd, &mut pt) != 0 {
                    let mut cr = RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    if GetClientRect(hwnd, &mut cr) != 0 {
                        return borderless_hit_test(pt.x, pt.y, cr.right, cr.bottom, scale)
                            as LRESULT;
                    }
                }
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

unsafe fn set_composition_accent(
    hwnd: HWND,
    accent_state: i32,
    accent_flags: u32,
    gradient_color: u32,
) {
    unsafe {
        let user32 = GetModuleHandleA(b"user32.dll\0".as_ptr());
        if user32.is_null() {
            return;
        }
        let Some(proc) = GetProcAddress(user32, b"SetWindowCompositionAttribute\0".as_ptr()) else {
            return;
        };
        let func: SetWindowCompositionAttributeFn = std::mem::transmute(proc);
        let mut policy = AccentPolicy {
            accent_state,
            accent_flags,
            gradient_color,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attrib: WCA_ACCENT_POLICY,
            pv_data: &mut policy as *mut AccentPolicy as *mut c_void,
            cb_data: std::mem::size_of::<AccentPolicy>(),
        };
        let _ = func(hwnd, &mut data);
    }
}

pub fn apply_window_style(
    frame: &eframe::Frame,
    dark: bool,
    backdrop: BackdropKind,
    blur_level: BlurLevel,
    always_on_top: bool,
) {
    if let Ok(handle) = frame.window_handle()
        && let RawWindowHandle::Win32(win32) = handle.as_raw()
    {
        let hwnd = win32.hwnd.get() as HWND;
        let dark_val: i32 = if dark { 1 } else { 0 };
        let corner_val: i32 = DWMWCP_ROUND;
        let backdrop_val: i32 = match backdrop {
            BackdropKind::Acrylic | BackdropKind::Solid => DWMSBT_NONE,
            BackdropKind::Mica => DWMSBT_MAINWINDOW,
        };
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        unsafe {
            if !SUBCLASS_INSTALLED.swap(true, Ordering::AcqRel) {
                let _ = SetWindowSubclass(hwnd, Some(borderless_subclass_proc), 1, 0);
            }
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let clean_style = (style & !(BORDERLESS_STRIP as isize)) | (WS_THICKFRAME as isize);
            if clean_style != style {
                SetWindowLongPtrW(hwnd, GWL_STYLE, clean_style);
            }
            let z_after = if always_on_top {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            SetWindowPos(
                hwnd,
                z_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                &dark_val as *const i32 as *const c_void,
                std::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                &corner_val as *const i32 as *const c_void,
                std::mem::size_of::<i32>() as u32,
            );
            // Reset legacy composition attribute before switching backdrop/blur level
            set_composition_accent(hwnd, ACCENT_DISABLED, 0, 0);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE as u32,
                &backdrop_val as *const i32 as *const c_void,
                std::mem::size_of::<i32>() as u32,
            );
            if backdrop == BackdropKind::Acrylic {
                match blur_level {
                    BlurLevel::Off => {
                        // Pure transparent tinted glass (0% blur)
                    }
                    BlurLevel::Light => {
                        // Reduced frosted blur without heavy Acrylic noise/luminosity overlay
                        set_composition_accent(hwnd, ACCENT_ENABLE_BLURBEHIND, 0, 0);
                    }
                    BlurLevel::Full => {
                        // Standard heavy Win11 Acrylic blur with very low internal tint so Tint Opacity controls transparency
                        let abgr = if dark { 0x0C1A_1816 } else { 0x0CFC_F9F9 };
                        set_composition_accent(hwnd, ACCENT_ENABLE_ACRYLICBLURBEHIND, 2, abgr);
                    }
                }
            }
        }
    }
}

pub fn load_system_font(ctx: &egui::Context) {
    let candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\SegUIVar.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = fs::read(path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "segoe_ui".to_owned(),
                egui::FontData::from_owned(bytes).into(),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "segoe_ui".to_owned());
            ctx.set_fonts(fonts);
            return;
        }
    }
}

pub fn hidden_cmd(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

pub fn run_ssh(conn: &ConnectionConfig, remote_cmd: &str) -> Result<String, String> {
    let host = conn.ssh_host.trim();
    if host.is_empty() {
        return Err("SSH host is empty (configure in Settings)".to_string());
    }
    let mut cmd = hidden_cmd("ssh");
    let key = conn.ssh_key_path.trim();
    if !key.is_empty() {
        cmd.args(["-i", key]);
    }
    cmd.args([
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=3",
        "-o",
        "ServerAliveInterval=3",
        "-o",
        "ServerAliveCountMax=2",
        host,
        remote_cmd,
    ]);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("SSH exit {}", out.status)
        } else {
            err
        })
    }
}

pub fn is_win_proc_running(image_name: &str) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    let target = image_name.to_ascii_lowercase();
    let handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if handle == INVALID_HANDLE_VALUE {
        return false;
    }

    let mut pe = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        cntUsage: 0,
        th32ProcessID: 0,
        th32DefaultHeapID: 0,
        th32ModuleID: 0,
        cntThreads: 0,
        th32ParentProcessID: 0,
        pcPriClassBase: 0,
        dwFlags: 0,
        szExeFile: [0; 260],
    };

    let mut found = false;
    let mut ok = unsafe { Process32FirstW(handle, &mut pe) };
    while ok != 0 {
        let len = pe
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(pe.szExeFile.len());
        let name = String::from_utf16_lossy(&pe.szExeFile[..len]);
        if name.eq_ignore_ascii_case(&target) {
            found = true;
            break;
        }
        ok = unsafe { Process32NextW(handle, &mut pe) };
    }
    unsafe { CloseHandle(handle) };
    found
}

pub fn open_folder(path: &Path) {
    let target = if path.is_file() {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    let _ = Command::new("explorer").arg(target).spawn();
}

/// Updates or inserts `key=value` inside `[section]` of a Qt/INI settings file,
/// preserving unrelated sections, comments, and line endings.
pub fn upsert_ini_key(content: &str, section: &str, key: &str, value: &str) -> String {
    let eol = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let target_header = format!("[{section}]");
    let key_prefix = format!("{key}=");
    let mut lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();

    let mut in_section = false;
    let mut section_found = false;
    let mut section_end = lines.len();
    let mut updated = false;

    for (i, line) in lines.iter_mut().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_section {
                section_end = i;
                in_section = false;
            }
            if trimmed == target_header {
                in_section = true;
                section_found = true;
            }
            continue;
        }
        if in_section && trimmed.starts_with(&key_prefix) {
            *line = format!("{key}={value}");
            updated = true;
            break;
        }
    }

    if !updated {
        if section_found {
            let mut insert_at = section_end;
            while insert_at > 0 && lines[insert_at - 1].trim().is_empty() {
                insert_at -= 1;
            }
            lines.insert(insert_at, format!("{key}={value}"));
        } else {
            if !lines.is_empty() && !lines.last().unwrap().trim().is_empty() {
                lines.push(String::new());
            }
            lines.push(target_header);
            lines.push(format!("{key}={value}"));
        }
    }

    let mut out = lines.join(eol);
    if content.ends_with('\n') || out.is_empty() {
        out.push_str(eol);
    }
    out
}

/// Returns a Windows Job Object handle configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
/// When closed (or when this process exits/crashes), the OS terminates every assigned child.
pub fn create_kill_on_close_job() -> Option<usize> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok == 0 {
            CloseHandle(job);
            return None;
        }
        Some(job as usize)
    }
}

/// Assigns a raw Win32 process handle to a Job Object handle returned by `create_kill_on_close_job`.
pub fn assign_process_handle_to_job(job: usize, process_handle: usize) -> bool {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;

    if job == 0 || process_handle == 0 {
        return false;
    }
    unsafe { AssignProcessToJobObject(job as HANDLE, process_handle as HANDLE) != 0 }
}

fn deskflow_job_handle() -> usize {
    static DESKFLOW_JOB: OnceLock<usize> = OnceLock::new();
    *DESKFLOW_JOB.get_or_init(|| create_kill_on_close_job().unwrap_or(0))
}

pub fn start_deskflow_with_edge(cfg: &AppConfig, edge: KvmEdge) -> String {
    let dir = cfg.paths.deskflow_config_dir.trim();
    let exe = cfg.paths.deskflow_core_exe.trim();
    if dir.is_empty() || exe.is_empty() {
        return "Deskflow path not configured".to_string();
    }
    let layout_path = PathBuf::from(dir).join("server-layout.conf");
    let settings_path = PathBuf::from(dir).join("deskflow-server.conf");
    let local = cfg.paths.deskflow_local_name.trim();
    let remote = cfg.paths.deskflow_remote_name.trim();

    // Deskflow 1.27 reads win32KeepForeground from [server] in deskflow-server.conf (inverted:
    // false = grab foreground window on leave).
    if settings_path.exists()
        && let Ok(existing) = fs::read_to_string(&settings_path)
    {
        let patched = upsert_ini_key(&existing, "server", "win32KeepForeground", "false");
        if patched != existing {
            let _ = fs::write(&settings_path, patched);
        }
    }

    let layout = format!(
        "section: links\n\
         \t{local}:\n\
         \t\t{} = {remote}\n\
         \t{remote}:\n\
         \t\t{} = {local}\n\
         end\n\n\
         section: options\n\
         \tclipboardSharing = true\n\
         \trelativeMouseMoves = false\n\
         \tscreenSaverSync = false\n\
         \tswitchDelay = 50\n\
         \tkeystroke(Control+Alt+Right) = switchToScreen({remote})\n\
         \tkeystroke(Control+Alt+Left) = switchToScreen({local})\n\
         end\n",
        edge.win_dir(),
        edge.linux_dir()
    );
    if let Err(e) = fs::write(&layout_path, layout) {
        return format!("KVM config error: {e}");
    }

    let _ = hidden_cmd("taskkill")
        .args(["/F", "/IM", "deskflow-core.exe"])
        .output();

    match hidden_cmd(exe)
        .args(["server", "--settings", &settings_path.to_string_lossy()])
        .spawn()
    {
        Ok(child) => {
            let job = deskflow_job_handle();
            let _ = assign_process_handle_to_job(job, child.as_raw_handle() as usize);
            format!("KVM active · edge {}", edge.label())
        }
        Err(e) => format!("KVM start error: {e}"),
    }
}

pub fn stop_deskflow() -> String {
    let _ = hidden_cmd("taskkill")
        .args(["/F", "/IM", "deskflow-core.exe"])
        .output();
    "KVM stopped".to_string()
}

pub fn stop_video_stream(cfg: &AppConfig) -> String {
    let _ = hidden_cmd("taskkill")
        .args(["/F", "/IM", "Moonlight.exe"])
        .output();
    let url = cfg.connection.sunshine_api_url.trim().trim_end_matches('/');
    let user = cfg.connection.sunshine_user.trim();
    let pass = cfg.connection.sunshine_pass.trim();
    let close_cmd = if !url.is_empty() && !user.is_empty() {
        format!(
            "curl -sk -u '{}:{}' -X POST '{}/api/apps/close' >/dev/null 2>&1 || true\n",
            user.replace('\'', ""),
            pass.replace('\'', ""),
            url
        )
    } else {
        String::new()
    };
    let stop_script = cfg.paths.remote_stop_script.trim();
    let env = cfg.connection.remote_env_prefix();
    let panel_apply = build_panel_apply_cmd(cfg, cfg.panel_mode);
    let wake_cmd = format!(
        "\n{panel_apply}\n{env}; export DBUS_SESSION_BUS_ADDRESS=\"unix:path=/run/user/$(id -u)/bus\"\nxfce4-screensaver-command -d 2>/dev/null || true\nxset s reset 2>/dev/null || true\nxset dpms force on 2>/dev/null || true"
    );
    let remote = if stop_script.is_empty() {
        format!("{close_cmd}{wake_cmd}")
    } else {
        format!("{close_cmd}{stop_script}{wake_cmd}")
    };
    if remote.trim().is_empty() {
        return "Moonlight stopped".to_string();
    }
    match run_ssh(&cfg.connection, &remote) {
        Ok(_) => "Stream stopped · native display restored".to_string(),
        Err(e) => format!("Stop error: {e}"),
    }
}

pub fn launch_moonlight_profile(cfg: &AppConfig, profile: &str) -> String {
    let script = cfg.paths.moonlight_launch_script.trim();
    if script.is_empty() {
        return "Moonlight launch script not configured".to_string();
    }
    let _ = hidden_cmd("taskkill")
        .args(["/F", "/IM", "Moonlight.exe"])
        .output();
    let sync_cmd = build_panel_apply_cmd(cfg, cfg.panel_mode);
    // Persist panel-mode before Moonlight triggers Sunshine's prep-cmd
    let _ = run_ssh(&cfg.connection, &sync_cmd);
    match hidden_cmd("powershell.exe")
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            script,
            profile,
        ])
        .spawn()
    {
        Ok(_) => {
            thread::sleep(Duration::from_millis(1200));
            let _ = run_ssh(&cfg.connection, &sync_cmd);
            format!("Launched {profile}")
        }
        Err(e) => format!("Launch error: {e}"),
    }
}
