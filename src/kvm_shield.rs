//! Transparent hit-testable cursor shield for Deskflow on Windows.
//!
//! Deskflow 1.27.0's foreground capture window (`DeskflowDesk`, 1x1 px) carries
//! `WS_EX_TRANSPARENT`, so Windows hit-testing (`WindowFromPoint`) falls through
//! to the underlying app (leaving the parked cursor visible and delivering
//! Precision Touchpad scroll events to that app instead of Deskflow).
//!
//! Whenever `DeskflowDesk` is the foreground window, this helper shows a
//! `128x128` `alpha=1` layered window (no `WS_EX_TRANSPARENT`, `WS_EX_NOACTIVATE`)
//! centered on the cursor to:
//! 1. Hide the parked cursor via `WM_SETCURSOR` -> `SetCursor(null)`.
//! 2. Relay `WM_MOUSEWHEEL` / `WM_MOUSEHWHEEL` into Deskflow's `WH_MOUSE_LL`
//!    hook via `SendInput` (Deskflow accepts injected input when primary).

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

pub const SHIELD_SIZE: i32 = 128;
pub const SHIELD_TAG: usize = 0x4453_4B50; // "DSKP" loop-guard extra info
/// Multiplier applied to relayed wheel deltas sent to Linux (`0.5` = half scroll speed).
pub const LINUX_SCROLL_SCALE: f32 = 0.5;

/// Returns `true` when `class_name` matches Deskflow's foreground capture window.
pub fn is_deskflow_desk_class(class_name: &str) -> bool {
    class_name == "DeskflowDesk"
}

/// Top-left `(x, y)` that centers a square shield of `size` on `(cx, cy)`.
pub fn shield_origin_for_cursor(cx: i32, cy: i32, size: i32) -> (i32, i32) {
    let half = size / 2;
    (cx - half, cy - half)
}

/// Returns `true` if `(cx, cy)` moved out of the inner half of the shield rect
/// starting at `(ox, oy)` (e.g. from the screen edge to center on leave).
pub fn cursor_outside_comfort_zone(cx: i32, cy: i32, ox: i32, oy: i32, size: i32) -> bool {
    let pad = size / 4;
    cx < ox + pad || cx > ox + size - pad || cy < oy + pad || cy > oy + size - pad
}

/// Returns `true` when a wheel message should be re-injected for Deskflow.
pub fn should_relay_wheel(delta: i16, extra_info: usize) -> bool {
    delta != 0 && extra_info != SHIELD_TAG
}

/// Scales a wheel delta by `scale`, carrying any fractional remainder across events
/// so small precision-touchpad deltas are never silently dropped.
pub fn scale_wheel_delta(delta: i16, remainder: &mut f32, scale: f32) -> i16 {
    let total = (delta as f32) * scale + *remainder;
    let out = total.trunc();
    *remainder = total - out;
    out.clamp(i16::MIN as f32, i16::MAX as f32) as i16
}

pub struct KvmShield {
    stop: Arc<AtomicBool>,
    hwnd: Arc<AtomicIsize>,
    handle: Option<JoinHandle<()>>,
}

impl KvmShield {
    pub fn spawn() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let hwnd = Arc::new(AtomicIsize::new(0));
        #[cfg(target_os = "windows")]
        let handle = {
            let stop_w = Arc::clone(&stop);
            let hwnd_w = Arc::clone(&hwnd);
            Some(
                thread::Builder::new()
                    .name("deskkeep-kvm-shield".to_string())
                    .spawn(move || win::run_shield_loop(stop_w, hwnd_w))
                    .expect("spawn kvm shield thread"),
            )
        };
        #[cfg(not(target_os = "windows"))]
        let handle = None;
        Self { stop, hwnd, handle }
    }

    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        #[cfg(target_os = "windows")]
        {
            let h = self.hwnd.load(Ordering::Acquire);
            if h != 0 {
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                        h as windows_sys::Win32::Foundation::HWND,
                        windows_sys::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                        0,
                        0,
                    );
                }
            }
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for KvmShield {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(target_os = "windows")]
mod win {
    use super::{
        LINUX_SCROLL_SCALE, SHIELD_SIZE, SHIELD_TAG, cursor_outside_comfort_zone,
        is_deskflow_desk_class, scale_wheel_delta, shield_origin_for_cursor, should_relay_wheel,
    };
    use std::cell::Cell;
    use std::mem::size_of;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::Arc;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClassNameW,
        GetCursorPos, GetForegroundWindow, GetMessageExtraInfo, GetMessageW, HWND_TOPMOST,
        KillTimer, LWA_ALPHA, MA_NOACTIVATE, MSG, PostQuitMessage, RegisterClassExW, SetCursor,
        SetLayeredWindowAttributes, SetTimer, SetWindowPos, ShowWindow, SWP_NOACTIVATE,
        SWP_SHOWWINDOW, SW_HIDE, TranslateMessage, WM_CLOSE, WM_DESTROY, WM_MOUSEACTIVATE,
        WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };

    const TIMER_ID: usize = 1;
    const POLL_MS: u32 = 25;

    thread_local! {
        static STATE: Cell<ShieldState> = const { Cell::new(ShieldState::new()) };
        static STOP_PTR: Cell<*const AtomicBool> = const { Cell::new(null()) };
    }

    #[derive(Clone, Copy)]
    struct ShieldState {
        shown: bool,
        ox: i32,
        oy: i32,
        rem_y: f32,
        rem_x: f32,
    }

    impl ShieldState {
        const fn new() -> Self {
            Self {
                shown: false,
                ox: 0,
                oy: 0,
                rem_y: 0.0,
                rem_x: 0.0,
            }
        }
    }

    fn wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn is_deskflow_foreground() -> bool {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() {
                return false;
            }
            let mut buf = [0u16; 64];
            let n = GetClassNameW(fg, buf.as_mut_ptr(), buf.len() as i32);
            if n <= 0 {
                return false;
            }
            let name = String::from_utf16_lossy(&buf[..n as usize]);
            is_deskflow_desk_class(&name)
        }
    }

    fn send_wheel(flag: u32, delta: i16) {
        let inp = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: (delta as i32) as u32,
                    dwFlags: flag,
                    time: 0,
                    dwExtraInfo: SHIELD_TAG,
                },
            },
        };
        unsafe {
            SendInput(1, &inp, size_of::<INPUT>() as i32);
        }
    }

    fn handle_timer(hwnd: HWND) {
        let should_stop = STOP_PTR.with(|p| {
            let ptr = p.get();
            if ptr.is_null() {
                false
            } else {
                unsafe { (*ptr).load(Ordering::Acquire) }
            }
        });
        if should_stop {
            unsafe {
                DestroyWindow(hwnd);
            }
            return;
        }

        let on_linux = is_deskflow_foreground();
        let mut st = STATE.with(Cell::get);

        if on_linux {
            let mut pt = POINT { x: 0, y: 0 };
            let got = unsafe { GetCursorPos(&mut pt) } != 0;
            if got && (!st.shown || cursor_outside_comfort_zone(pt.x, pt.y, st.ox, st.oy, SHIELD_SIZE)) {
                let (ox, oy) = shield_origin_for_cursor(pt.x, pt.y, SHIELD_SIZE);
                unsafe {
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        ox,
                        oy,
                        SHIELD_SIZE,
                        SHIELD_SIZE,
                        SWP_NOACTIVATE | if st.shown { 0 } else { SWP_SHOWWINDOW },
                    );
                }
                st.shown = true;
                st.ox = ox;
                st.oy = oy;
                STATE.with(|s| s.set(st));
            }
        } else if st.shown {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
            st.shown = false;
            st.rem_y = 0.0;
            st.rem_x = 0.0;
            STATE.with(|s| s.set(st));
        }
    }

    unsafe extern "system" fn shield_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_TIMER => {
                handle_timer(hwnd);
                0
            }
            WM_SETCURSOR => {
                unsafe { SetCursor(null_mut()) };
                1
            }
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) & 0xFFFF) as u16 as i16;
                let extra = unsafe { GetMessageExtraInfo() } as usize;
                if should_relay_wheel(delta, extra) {
                    let mut st = STATE.with(Cell::get);
                    let scaled = scale_wheel_delta(delta, &mut st.rem_y, LINUX_SCROLL_SCALE);
                    STATE.with(|s| s.set(st));
                    if scaled != 0 {
                        send_wheel(MOUSEEVENTF_WHEEL, scaled);
                    }
                }
                0
            }
            WM_MOUSEHWHEEL => {
                let delta = ((wparam >> 16) & 0xFFFF) as u16 as i16;
                let extra = unsafe { GetMessageExtraInfo() } as usize;
                if should_relay_wheel(delta, extra) {
                    let mut st = STATE.with(Cell::get);
                    let scaled = scale_wheel_delta(delta, &mut st.rem_x, LINUX_SCROLL_SCALE);
                    STATE.with(|s| s.set(st));
                    if scaled != 0 {
                        send_wheel(MOUSEEVENTF_HWHEEL, scaled);
                    }
                }
                0
            }
            WM_CLOSE => {
                unsafe { DestroyWindow(hwnd) };
                0
            }
            WM_DESTROY => {
                unsafe {
                    KillTimer(hwnd, TIMER_ID);
                    PostQuitMessage(0);
                }
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    pub fn run_shield_loop(stop: Arc<AtomicBool>, hwnd_out: Arc<AtomicIsize>) {
        STOP_PTR.with(|p| p.set(Arc::as_ptr(&stop)));
        let class_name = wide_null("DeskKeepKvmShield");
        let title = wide_null("DeskKeep KVM Shield");

        unsafe {
            let hinst = GetModuleHandleW(null());
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(shield_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: null_mut(),
                hCursor: null_mut(),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: null_mut(),
            };
            RegisterClassExW(&wc);

            let (ox, oy) = shield_origin_for_cursor(0, 0, SHIELD_SIZE);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                ox,
                oy,
                SHIELD_SIZE,
                SHIELD_SIZE,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            );
            if hwnd.is_null() {
                STOP_PTR.with(|p| p.set(null()));
                return;
            }
            hwnd_out.store(hwnd as isize, Ordering::Release);
            SetLayeredWindowAttributes(hwnd, 0, 1, LWA_ALPHA);
            SetTimer(hwnd, TIMER_ID, POLL_MS, None);

            if stop.load(Ordering::Acquire) {
                DestroyWindow(hwnd);
            } else {
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            hwnd_out.store(0, Ordering::Release);
        }
        STOP_PTR.with(|p| p.set(null()));
    }
}
