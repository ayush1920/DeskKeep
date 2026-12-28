use deskkeep::poller::{LatestWinsPoller, MIN_POLL_INTERVAL_MS, adaptive_interval_ms};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[test]
fn adaptive_interval_scales_with_latency_and_clamps_bounds() {
    assert_eq!(adaptive_interval_ms(100, 0.0, 10_000), 100);
    assert_eq!(adaptive_interval_ms(100, 20.0, 10_000), 100); // fast link stays at 100ms RT
    assert_eq!(adaptive_interval_ms(100, 200.0, 10_000), 250); // 200 * 1.25 = 250ms
    assert_eq!(adaptive_interval_ms(100, 250.0, 10_000), 313); // ceil(312.5)
    assert_eq!(adaptive_interval_ms(3000, 100.0, 10_000), 3000); // never faster than base
    assert_eq!(adaptive_interval_ms(100, 50_000.0, 10_000), 10_000); // capped at max
    assert_eq!(adaptive_interval_ms(10, 0.0, 5_000), MIN_POLL_INTERVAL_MS);
    assert_eq!(adaptive_interval_ms(100, f64::NAN, 5_000), 100);
}

#[test]
fn coalesces_burst_requests_into_single_latest_with_zero_queue() {
    let executed = Arc::new(Mutex::new(Vec::<u32>::new()));
    let delivered = Arc::new(Mutex::new(Vec::<u32>::new()));
    let ex_w = Arc::clone(&executed);
    let del_w = Arc::clone(&delivered);

    let mut poller = LatestWinsPoller::new(
        100,
        move |n: u32| {
            ex_w.lock().unwrap().push(n);
            thread::sleep(Duration::from_millis(80));
            n
        },
        move |res, _stats| {
            del_w.lock().unwrap().push(res);
        },
    );

    // Trigger #1 starts immediately on the worker thread
    poller.request(1, true);
    thread::sleep(Duration::from_millis(15));
    // Flood 50 rapid requests while #1 is in flight: ONLY #50 may survive!
    for i in 2..=50 {
        poller.request(i, false);
    }

    // Wait long enough for #1 to finish + cooldown (~100ms) + #50 to finish
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if delivered.lock().unwrap().contains(&50) {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }

    let ex = executed.lock().unwrap().clone();
    let del = delivered.lock().unwrap().clone();
    let stats = poller.stats();
    poller.shutdown();

    assert_eq!(ex, vec![1, 50], "intermediate requests 2..=49 must be discarded, got {ex:?}");
    assert_eq!(del, vec![1, 50]);
    assert_eq!(stats.submitted, 50);
    assert_eq!(stats.executed, 2);
    assert_eq!(stats.coalesced_discarded, 48);
}

#[test]
fn invalidate_discards_stale_in_flight_result_like_use_effect_cleanup() {
    let delivered = Arc::new(Mutex::new(Vec::<&'static str>::new()));
    let del_w = Arc::clone(&delivered);
    let (started_tx, started_rx) = std::sync::mpsc::channel();

    let mut poller = LatestWinsPoller::new(
        100,
        move |label: &'static str| {
            if label == "old_target" {
                let _ = started_tx.send(());
                thread::sleep(Duration::from_millis(120));
            }
            label
        },
        move |res, _stats| {
            del_w.lock().unwrap().push(res);
        },
    );

    poller.request("old_target", true);
    started_rx.recv_timeout(Duration::from_secs(1)).unwrap();

    // User switches target -> cleanup invalidates in-flight response
    poller.invalidate();
    poller.request("new_target", true);

    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if delivered.lock().unwrap().contains(&"new_target") {
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }
    thread::sleep(Duration::from_millis(30));

    let del = delivered.lock().unwrap().clone();
    let stats = poller.stats();
    poller.shutdown();

    assert_eq!(del, vec!["new_target"], "stale old_target must never be delivered: {del:?}");
    assert_eq!(stats.stale_results_discarded, 1);
}

#[test]
fn latency_backoff_throttles_periodic_polls_automatically() {
    let executed = Arc::new(Mutex::new(0u64));
    let ex_w = Arc::clone(&executed);
    let mut poller = LatestWinsPoller::new(
        100,
        move |_: ()| {
            *ex_w.lock().unwrap() += 1;
            thread::sleep(Duration::from_millis(140));
        },
        move |_, _| {},
    );

    // Hammer periodic (non-urgent) polls every 20ms for 450ms against a 140ms server
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(450) {
        poller.request((), false);
        thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(200));

    let stats = poller.stats();
    poller.shutdown();

    // Without coalescing/backoff, 22 submissions would fire 22 requests.
    // With latency ~140ms -> effective interval ~175ms -> only 2-3 polls run!
    assert!(stats.executed <= 4, "expected adaptive throttling, executed={}", stats.executed);
    assert!(stats.coalesced_discarded >= 15, "expected coalescing, discarded={}", stats.coalesced_discarded);
    assert!(stats.effective_interval_ms >= 150, "expected latency-stretched interval, got {}", stats.effective_interval_ms);
}
