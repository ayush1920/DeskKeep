use deskkeep::audio::{configure_persistent_audio_socket, decode_pcm_s16le_stereo};
use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

#[test]
fn pcm_decoder_preserves_partial_frames_across_tcp_chunks() {
    let f1 = [16384i16, -16384i16];
    let f2 = [0i16, 32767i16];
    let mut raw = Vec::new();
    for s in f1.into_iter().chain(f2) {
        raw.extend_from_slice(&s.to_le_bytes());
    }

    let mut rem = [0u8; 4];
    let mut rem_len = 0usize;
    let mut scratch = Vec::new();
    let mut frames = Vec::new();
    let mut collected = Vec::new();

    // Split mid-frame: 3 bytes, then 3 bytes, then remaining 2 bytes
    for chunk in [&raw[..3], &raw[3..6], &raw[6..]] {
        decode_pcm_s16le_stereo(chunk, &mut rem, &mut rem_len, &mut scratch, &mut frames);
        collected.extend_from_slice(&frames);
    }

    assert_eq!(rem_len, 0);
    assert_eq!(collected.len(), 2);
    assert!((collected[0].0 - 0.5).abs() < 0.001);
    assert!((collected[0].1 + 0.5).abs() < 0.001);
    assert!((collected[1].0 - 0.0).abs() < 0.001);
    assert!(collected[1].1 > 0.99);
}

#[test]
fn persistent_audio_socket_enables_tcp_keepalive_and_survives_silence() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().unwrap();

    let server = thread::spawn(move || {
        let (conn, _) = listener.accept().expect("accept");
        // Stay silent longer than client's read timeout — connection must remain open!
        thread::sleep(Duration::from_millis(650));
        drop(conn);
    });

    let mut client = TcpStream::connect(addr).expect("connect");
    client.set_nodelay(true).unwrap();
    client
        .set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    assert!(configure_persistent_audio_socket(&client, 5_000, 2_000).is_ok());

    let mut buf = [0u8; 64];
    // Must hit TimedOut (silence) without disconnecting, then cleanly read EOF when server drops
    let r1 = client.read(&mut buf);
    assert!(
        matches!(r1, Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock),
        "expected timeout during silence, got {r1:?}"
    );
    let mut saw_eof = false;
    for _ in 0..8 {
        match client.read(&mut buf) {
            Ok(0) => {
                saw_eof = true;
                break;
            }
            Err(ref e)
                if e.kind() == std::io::ErrorKind::TimedOut
                    || e.kind() == std::io::ErrorKind::WouldBlock =>
            {
                continue;
            }
            Err(e) => panic!("unexpected socket error: {e}"),
            Ok(_) => {}
        }
    }
    assert!(saw_eof, "expected clean EOF only after server closed socket");
    server.join().unwrap();
}
