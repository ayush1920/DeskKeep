use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::io::Read;
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone)]
pub struct AudioTarget {
    pub enabled: bool,
    pub addr: String,
}

/// Native Rust WASAPI LAN audio receiver with live-reconfigurable target & enable flag.
pub fn spawn_lan_audio_receiver(
    target: Arc<Mutex<AudioTarget>>,
    connected_flag: Arc<AtomicBool>,
) {
    let ring: Arc<Mutex<VecDeque<(f32, f32)>>> = Arc::new(Mutex::new(VecDeque::with_capacity(8192)));
    let ring_net = Arc::clone(&ring);

    thread::spawn(move || {
        let mut buf = [0u8; 3840];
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
                    let _ = stream.set_nodelay(true);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    connected_flag.store(true, Ordering::Relaxed);

                    let mut rem = [0u8; 4];
                    let mut rem_len = 0usize;
                    let mut consecutive_timeouts = 0u8;

                    loop {
                        let still_same = target
                            .lock()
                            .map(|g| g.enabled && g.addr == cur.addr)
                            .unwrap_or(false);
                        if !still_same {
                            break;
                        }
                        match stream.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                consecutive_timeouts = 0;
                                let total = rem_len + n;
                                let mut frames = Vec::with_capacity(total / 4);
                                let mut combined = Vec::with_capacity(total);
                                combined.extend_from_slice(&rem[..rem_len]);
                                combined.extend_from_slice(&buf[..n]);

                                let full_bytes = (combined.len() / 4) * 4;
                                for chunk in combined[..full_bytes].chunks_exact(4) {
                                    let l =
                                        i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0;
                                    let r =
                                        i16::from_le_bytes([chunk[2], chunk[3]]) as f32 / 32768.0;
                                    frames.push((l, r));
                                }
                                rem_len = combined.len() - full_bytes;
                                if rem_len > 0 {
                                    rem[..rem_len].copy_from_slice(&combined[full_bytes..]);
                                }

                                if let Ok(mut q) = ring_net.lock() {
                                    if q.len() > 4080 {
                                        let drop_n = q.len() - 1920;
                                        q.drain(..drop_n);
                                    }
                                    q.extend(frames);
                                }
                            }
                            Err(ref e)
                                if e.kind() == std::io::ErrorKind::WouldBlock
                                    || e.kind() == std::io::ErrorKind::TimedOut =>
                            {
                                consecutive_timeouts += 1;
                                if consecutive_timeouts >= 4 {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }

                    connected_flag.store(false, Ordering::Relaxed);
                    if let Ok(mut q) = ring_net.lock() {
                        q.clear();
                    }
                    thread::sleep(Duration::from_millis(400));
                }
                Err(_) => {
                    connected_flag.store(false, Ordering::Relaxed);
                    thread::sleep(Duration::from_secs(2));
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
