use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::io::Read;
use std::net::{SocketAddr, TcpStream};
use std::os::windows::io::AsRawSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioTarget {
    pub enabled: bool,
    pub addr: String,
}

/// Decodes interleaved little-endian S16LE stereo PCM bytes into normalized `(l, r)` floats,
/// preserving any trailing partial frame bytes (`0..3`) in `rem` for the next TCP read.
pub fn decode_pcm_s16le_stereo(
    chunk: &[u8],
    rem: &mut [u8; 4],
    rem_len: &mut usize,
    scratch: &mut Vec<u8>,
    out_frames: &mut Vec<(f32, f32)>,
) {
    scratch.clear();
    scratch.extend_from_slice(&rem[..*rem_len]);
    scratch.extend_from_slice(chunk);

    let full_bytes = (scratch.len() / 4) * 4;
    out_frames.clear();
    out_frames.reserve(full_bytes / 4);
    for frame in scratch[..full_bytes].chunks_exact(4) {
        let l = i16::from_le_bytes([frame[0], frame[1]]) as f32 / 32768.0;
        let r = i16::from_le_bytes([frame[2], frame[3]]) as f32 / 32768.0;
        out_frames.push((l, r));
    }

    *rem_len = scratch.len() - full_bytes;
    if *rem_len > 0 {
        rem[..*rem_len].copy_from_slice(&scratch[full_bytes..]);
    }
}

/// Enables TCP keepalive (`SO_KEEPALIVE` + `SIO_KEEPALIVE_VALS`) on a persistent Windows `TcpStream`
/// so a single open socket stays alive indefinitely during silence while still detecting dead peers.
pub fn configure_persistent_audio_socket(
    stream: &TcpStream,
    idle_ms: u32,
    interval_ms: u32,
) -> Result<(), i32> {
    use windows_sys::Win32::Networking::WinSock::{
        SIO_KEEPALIVE_VALS, SO_KEEPALIVE, SOCKET, SOL_SOCKET, setsockopt, tcp_keepalive,
    };
    #[link(name = "ws2_32")]
    unsafe extern "system" {
        fn WSAIoctl(
            s: SOCKET,
            dw_io_control_code: u32,
            lpv_in_buffer: *const std::ffi::c_void,
            cb_in_buffer: u32,
            lpv_out_buffer: *mut std::ffi::c_void,
            cb_out_buffer: u32,
            lpcb_bytes_returned: *mut u32,
            lp_overlapped: *mut std::ffi::c_void,
            lp_completion_routine: *const std::ffi::c_void,
        ) -> i32;
    }
    let sock = stream.as_raw_socket() as SOCKET;
    let on: i32 = 1;
    let rc_opt = unsafe {
        setsockopt(
            sock,
            SOL_SOCKET,
            SO_KEEPALIVE,
            &on as *const i32 as *const u8,
            std::mem::size_of::<i32>() as i32,
        )
    };
    if rc_opt != 0 {
        return Err(rc_opt);
    }

    let mut ka = tcp_keepalive {
        onoff: 1,
        keepalivetime: idle_ms.max(1000),
        keepaliveinterval: interval_ms.max(500),
    };
    let mut bytes_returned: u32 = 0;
    let rc_ioctl = unsafe {
        WSAIoctl(
            sock,
            SIO_KEEPALIVE_VALS,
            &mut ka as *mut tcp_keepalive as *const std::ffi::c_void,
            std::mem::size_of::<tcp_keepalive>() as u32,
            std::ptr::null_mut(),
            0,
            &mut bytes_returned,
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if rc_ioctl != 0 {
        return Err(rc_ioctl);
    }
    Ok(())
}

/// Native Rust WASAPI LAN audio receiver using a single **persistent** open TCP socket
/// (kernel `SO_KEEPALIVE` detects dead peers; silence/read timeouts never tear down the socket).
pub fn spawn_lan_audio_receiver(
    target: Arc<Mutex<AudioTarget>>,
    connected_flag: Arc<AtomicBool>,
) {
    let ring: Arc<Mutex<VecDeque<(f32, f32)>>> = Arc::new(Mutex::new(VecDeque::with_capacity(8192)));
    let ring_net = Arc::clone(&ring);

    thread::spawn(move || {
        let mut buf = [0u8; 3840];
        let mut scratch = Vec::with_capacity(3848);
        let mut frames = Vec::with_capacity(962);
        let mut retry_ms: u64 = 400;

        loop {
            let cur = target
                .lock()
                .map(|g| g.clone())
                .unwrap_or(AudioTarget {
                    enabled: false,
                    addr: String::new(),
                });
            if !cur.enabled {
                connected_flag.store(false, Ordering::Relaxed);
                if let Ok(mut q) = ring_net.lock() {
                    q.clear();
                }
                retry_ms = 400;
                thread::sleep(Duration::from_millis(500));
                continue;
            }
            let Ok(addr) = cur.addr.parse::<SocketAddr>() else {
                connected_flag.store(false, Ordering::Relaxed);
                thread::sleep(Duration::from_secs(2));
                continue;
            };

            match TcpStream::connect_timeout(&addr, Duration::from_secs(3)) {
                Ok(mut stream) => {
                    retry_ms = 400;
                    let _ = stream.set_nodelay(true);
                    // Short read timeout only lets the loop re-check target.enabled/addr changes;
                    // timeouts NEVER close the persistent socket during silence!
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                    let _ = configure_persistent_audio_socket(&stream, 5_000, 2_000);
                    connected_flag.store(true, Ordering::Relaxed);

                    let mut rem = [0u8; 4];
                    let mut rem_len = 0usize;

                    loop {
                        let still_same = target
                            .lock()
                            .map(|g| g.enabled && g.addr == cur.addr)
                            .unwrap_or(false);
                        if !still_same {
                            break;
                        }
                        match stream.read(&mut buf) {
                            Ok(0) => break, // True peer EOF
                            Ok(n) => {
                                decode_pcm_s16le_stereo(
                                    &buf[..n],
                                    &mut rem,
                                    &mut rem_len,
                                    &mut scratch,
                                    &mut frames,
                                );
                                if !frames.is_empty()
                                    && let Ok(mut q) = ring_net.lock()
                                {
                                    if q.len() > 4080 {
                                        let drop_n = q.len() - 1920;
                                        q.drain(..drop_n);
                                    }
                                    q.extend(frames.iter().copied());
                                }
                            }
                            Err(ref e)
                                if e.kind() == std::io::ErrorKind::WouldBlock
                                    || e.kind() == std::io::ErrorKind::TimedOut =>
                            {
                                // Keep the exact persistent socket open across silent/idle periods
                                continue;
                            }
                            Err(_) => break,
                        }
                    }

                    connected_flag.store(false, Ordering::Relaxed);
                    if let Ok(mut q) = ring_net.lock() {
                        q.clear();
                    }
                    thread::sleep(Duration::from_millis(300));
                }
                Err(_) => {
                    connected_flag.store(false, Ordering::Relaxed);
                    thread::sleep(Duration::from_millis(retry_ms));
                    retry_ms = (retry_ms * 2).min(2_000);
                }
            }
        }
    });

    thread::spawn(move || {
        let host = cpal::default_host();
        loop {
            let Some(device) = host.default_output_device() else {
                thread::sleep(Duration::from_secs(2));
                continue;
            };
            let current_name = device.name().unwrap_or_default();
            let Ok(default_cfg) = device.default_output_config() else {
                thread::sleep(Duration::from_secs(2));
                continue;
            };

            let channels = default_cfg.channels() as usize;
            let out_rate = default_cfg.sample_rate().0;
            let in_rate = 48_000u32;
            let cfg = cpal::StreamConfig {
                channels: default_cfg.channels(),
                sample_rate: default_cfg.sample_rate(),
                buffer_size: cpal::BufferSize::Default,
            };

            let err_flag = Arc::new(AtomicBool::new(false));
            let err_flag_cb = Arc::clone(&err_flag);
            let ring_cb = Arc::clone(&ring);

            let mut frac = 0.0_f64;
            let step = in_rate as f64 / out_rate as f64;
            let mut cur_frame = (0.0_f32, 0.0_f32);
            let mut next_frame = (0.0_f32, 0.0_f32);

            let stream_res = device.build_output_stream(
                &cfg,
                move |data: &mut [f32], _| {
                    if let Ok(mut q) = ring_cb.try_lock() {
                        for out in data.chunks_mut(channels) {
                            let (l, r) = if out_rate == in_rate {
                                q.pop_front().unwrap_or((0.0, 0.0))
                            } else {
                                while frac >= 1.0 {
                                    cur_frame = next_frame;
                                    next_frame = q.pop_front().unwrap_or((0.0, 0.0));
                                    frac -= 1.0;
                                }
                                let f = frac as f32;
                                let l = cur_frame.0 + (next_frame.0 - cur_frame.0) * f;
                                let r = cur_frame.1 + (next_frame.1 - cur_frame.1) * f;
                                frac += step;
                                (l, r)
                            };
                            if channels >= 2 {
                                out[0] = l;
                                out[1] = r;
                                for ch in out.iter_mut().skip(2) {
                                    *ch = 0.0;
                                }
                            } else if channels == 1 {
                                out[0] = (l + r) * 0.5;
                            }
                        }
                    } else {
                        for s in data.iter_mut() {
                            *s = 0.0;
                        }
                    }
                },
                move |_err| {
                    err_flag_cb.store(true, Ordering::Relaxed);
                },
                None,
            );

            if let Ok(stream) = stream_res
                && stream.play().is_ok()
            {
                loop {
                    thread::sleep(Duration::from_secs(2));
                    if err_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    let latest_name = host
                        .default_output_device()
                        .and_then(|d| d.name().ok())
                        .unwrap_or_default();
                    if latest_name != current_name {
                        break;
                    }
                }
            }
            thread::sleep(Duration::from_millis(500));
        }
    });
}
