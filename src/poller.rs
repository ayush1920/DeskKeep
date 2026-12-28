use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const MIN_POLL_INTERVAL_MS: u64 = 100; // 0.1s Realtime
pub const MAX_ADAPTIVE_INTERVAL_MS: u64 = 10_000;
const LATENCY_HEADROOM: f64 = 1.25;
const EWMA_ALPHA: f64 = 0.35;

/// Computes the adaptive polling interval based on smoothed request latency.
/// Guarantees requests never pile up faster than the link/host can respond.
pub fn adaptive_interval_ms(base_ms: u64, ewma_rtt_ms: f64, max_ms: u64) -> u64 {
    let base = base_ms.max(MIN_POLL_INTERVAL_MS);
    let cap = max_ms.max(base);
    if ewma_rtt_ms <= 0.0 || !ewma_rtt_ms.is_finite() {
        return base;
    }
    let latency_paced = (ewma_rtt_ms * LATENCY_HEADROOM).ceil() as u64;
    base.max(latency_paced).min(cap)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PollerStats {
    pub submitted: u64,
    pub coalesced_discarded: u64,
    pub stale_results_discarded: u64,
    pub executed: u64,
    pub last_rtt_ms: u32,
    pub ewma_rtt_ms: f32,
    pub effective_interval_ms: u64,
}

struct Pending<Req> {
    req: Req,
    epoch: u64,
    urgent: bool,
}

struct SharedState<Req> {
    pending: Option<Pending<Req>>,
    epoch: u64,
    base_interval_ms: u64,
    next_allowed_at: Option<Instant>,
    shutdown: bool,
    stats: PollerStats,
}

/// React `useEffect`-style latest-wins async poller (zero queue!).
/// - At most one request executes at a time on a single dedicated worker thread.
/// - While busy or waiting on cooldown, new requests **overwrite** the single pending slot,
///   discarding all superseded intermediate requests (`coalesced_discarded`).
/// - Calling `invalidate()` bumps the epoch so any in-flight response is **discarded on arrival**
///   (`stale_results_discarded`), preventing old-target data from flashing into newer UI state.
/// - Automatically stretches the polling interval when latency rises (`ewma_rtt_ms * 1.25`).
pub struct LatestWinsPoller<Req: Send + 'static> {
    state: Arc<(Mutex<SharedState<Req>>, Condvar)>,
    in_flight: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl<Req: Send + 'static> LatestWinsPoller<Req> {
    pub fn new<Res: Send + 'static>(
        base_interval_ms: u64,
        mut work: impl FnMut(Req) -> Res + Send + 'static,
        mut on_result: impl FnMut(Res, PollerStats) + Send + 'static,
    ) -> Self {
        let base = base_interval_ms.max(MIN_POLL_INTERVAL_MS);
        let shared = Arc::new((
            Mutex::new(SharedState {
                pending: None,
                epoch: 0,
                base_interval_ms: base,
                next_allowed_at: None,
                shutdown: false,
                stats: PollerStats {
                    effective_interval_ms: base,
                    ..Default::default()
                },
            }),
            Condvar::new(),
        ));
        let in_flight = Arc::new(AtomicBool::new(false));

        let shared_w = Arc::clone(&shared);
        let in_flight_w = Arc::clone(&in_flight);
        let worker = thread::spawn(move || {
            let (lock, cv) = &*shared_w;
            loop {
                let task: Pending<Req> = {
                    let mut st = match lock.lock() {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                    loop {
                        if st.shutdown {
                            return;
                        }
                        match st.pending.take() {
                            Some(p) => {
                                if !p.urgent
                                    && let Some(allowed) = st.next_allowed_at
                                {
                                    let now = Instant::now();
                                    if now < allowed {
                                        // Put back and sleep until cooldown expires (new request wakes early)
                                        let wait = allowed - now;
                                        st.pending = Some(p);
                                        let (next_st, _) = match cv.wait_timeout(st, wait) {
                                            Ok(r) => r,
                                            Err(_) => return,
                                        };
                                        st = next_st;
                                        continue;
                                    }
                                }
                                break p;
                            }
                            None => {
                                st = match cv.wait(st) {
                                    Ok(g) => g,
                                    Err(_) => return,
                                };
                            }
                        }
                    }
                };

                in_flight_w.store(true, Ordering::Release);
                let t0 = Instant::now();
                let res = work(task.req);
                let rtt_ms = t0.elapsed().as_secs_f64() * 1000.0;
                in_flight_w.store(false, Ordering::Release);

                let maybe_emit = {
                    let mut st = match lock.lock() {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                    if st.shutdown {
                        return;
                    }
                    st.stats.executed += 1;
                    st.stats.last_rtt_ms = rtt_ms.round().min(9999.0) as u32;
                    let ewma = if st.stats.ewma_rtt_ms <= 0.0 {
                        rtt_ms
                    } else {
                        st.stats.ewma_rtt_ms as f64 * (1.0 - EWMA_ALPHA) + rtt_ms * EWMA_ALPHA
                    };
                    st.stats.ewma_rtt_ms = ewma as f32;
                    let eff_ms = adaptive_interval_ms(
                        st.base_interval_ms,
                        ewma,
                        MAX_ADAPTIVE_INTERVAL_MS,
                    );
                    st.stats.effective_interval_ms = eff_ms;
                    st.next_allowed_at = Some(Instant::now() + Duration::from_millis(eff_ms));

                    if task.epoch != st.epoch {
                        st.stats.stale_results_discarded += 1;
                        None
                    } else {
                        Some(st.stats.clone())
                    }
                };

                if let Some(stats) = maybe_emit {
                    on_result(res, stats);
                }
            }
        });

        Self {
            state: shared,
            in_flight,
            worker: Some(worker),
        }
    }

    /// Submits a request. Never queues: replaces any unstarted pending request.
    /// Set `urgent = true` for explicit user actions/clicks so they bypass adaptive cooldown.
    pub fn request(&self, req: Req, urgent: bool) {
        let (lock, cv) = &*self.state;
        if let Ok(mut st) = lock.lock() {
            if st.shutdown {
                return;
            }
            st.stats.submitted += 1;
            if st.pending.is_some() {
                st.stats.coalesced_discarded += 1;
            }
            let epoch = st.epoch;
            st.pending = Some(Pending { req, epoch, urgent });
            cv.notify_all();
        }
    }

    /// Cancels pending requests and marks any currently executing response as stale
    /// so it is discarded on arrival (`useEffect` cleanup semantics).
    pub fn invalidate(&self) {
        let (lock, cv) = &*self.state;
        if let Ok(mut st) = lock.lock() {
            st.epoch = st.epoch.wrapping_add(1);
            if st.pending.take().is_some() {
                st.stats.coalesced_discarded += 1;
            }
            st.next_allowed_at = None;
            cv.notify_all();
        }
    }

    pub fn set_base_interval_ms(&self, ms: u64) {
        let base = ms.max(MIN_POLL_INTERVAL_MS);
        let (lock, cv) = &*self.state;
        if let Ok(mut st) = lock.lock() {
            st.base_interval_ms = base;
            let eff = adaptive_interval_ms(base, st.stats.ewma_rtt_ms as f64, MAX_ADAPTIVE_INTERVAL_MS);
            st.stats.effective_interval_ms = eff;
            cv.notify_all();
        }
    }

    pub fn stats(&self) -> PollerStats {
        self.state
            .0
            .lock()
            .map(|g| g.stats.clone())
            .unwrap_or_default()
    }

    pub fn is_in_flight(&self) -> bool {
        self.in_flight.load(Ordering::Relaxed)
    }

    pub fn shutdown(&mut self) {
        let (lock, cv) = &*self.state;
        if let Ok(mut st) = lock.lock() {
            st.shutdown = true;
            st.pending = None;
            cv.notify_all();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl<Req: Send + 'static> Drop for LatestWinsPoller<Req> {
    fn drop(&mut self) {
        self.shutdown();
    }
}
