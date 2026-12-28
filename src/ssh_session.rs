use crate::config::ConnectionConfig;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MARKER_PREFIX: &str = "__DL_END_";
pub const DEFAULT_CMD_TIMEOUT: Duration = Duration::from_secs(6);

/// Wraps a shell command in a subshell with a unique completion marker so
/// `exit`, `cd`, or shell vars cannot break the persistent socket session.
pub fn frame_command(cmd: &str, req_id: u64) -> String {
    let clean = cmd.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = clean.trim_end_matches('\n');
    format!("(\n{trimmed}\n)\nprintf '\\n{MARKER_PREFIX}{req_id}__:%d\\n' \"$?\"\n")
}

/// Parses a completion marker emitted by `frame_command` and returns its exit code.
pub fn parse_end_marker(line: &str, req_id: u64) -> Option<i32> {
    let prefix = format!("{MARKER_PREFIX}{req_id}__:");
    let trimmed = line.trim();
    let rc_str = trimmed.strip_prefix(&prefix)?;
    rc_str.parse::<i32>().ok()
}

struct SessionInner {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    lines_rx: Option<Receiver<String>>,
    conn_key: (String, String),
    seq: u64,
}

impl SessionInner {
    fn new() -> Self {
        Self {
            child: None,
            stdin: None,
            lines_rx: None,
            conn_key: (String::new(), String::new()),
            seq: 0,
        }
    }

    fn reset(&mut self, connected: &AtomicBool) {
        self.stdin.take();
        self.lines_rx.take();
        if let Some(mut ch) = self.child.take() {
            let _ = ch.kill();
            let _ = ch.wait();
        }
        connected.store(false, Ordering::Relaxed);
    }

    fn is_alive(&mut self) -> bool {
        let Some(child) = self.child.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(None) => self.stdin.is_some() && self.lines_rx.is_some(),
            _ => false,
        }
    }

    fn spawn_ssh(&mut self, conn: &ConnectionConfig, connected: &AtomicBool) -> Result<(), String> {
        self.reset(connected);
        let host = conn.ssh_host.trim();
        if host.is_empty() {
            return Err("SSH host is empty (configure in Settings)".to_string());
        }
        let mut cmd = Command::new("ssh");
        cmd.creation_flags(CREATE_NO_WINDOW);
        let key = conn.ssh_key_path.trim();
        if !key.is_empty() {
            cmd.args(["-i", key]);
        }
        cmd.args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=3",
            "-o",
            "ServerAliveInterval=5",
            "-o",
            "ServerAliveCountMax=2",
            "-o",
            "TCPKeepAlive=yes",
            host,
            "sh",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

        let mut child = cmd.spawn().map_err(|e| format!("SSH socket spawn error: {e}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "SSH stdin unavailable".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "SSH stdout unavailable".to_string())?;

        let (tx, rx) = mpsc::channel::<String>();
        let connected_reader = Arc::new(AtomicBool::new(true));
        let flag_ref = Arc::clone(&connected_reader);
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                match line {
                    Ok(l) => {
                        if tx.send(l).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            flag_ref.store(false, Ordering::Relaxed);
        });

        self.child = Some(child);
        self.stdin = Some(stdin);
        self.lines_rx = Some(rx);
        self.conn_key = (host.to_string(), key.to_string());
        connected.store(true, Ordering::Relaxed);
        Ok(())
    }
}

/// Persistent encrypted SSH socket session with automatic reconnect,
/// subshell command isolation, and hard per-request read timeouts.
pub struct SshSession {
    inner: Mutex<SessionInner>,
    connected: AtomicBool,
}

impl Default for SshSession {
    fn default() -> Self {
        Self::new()
    }
}

impl SshSession {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(SessionInner::new()),
            connected: AtomicBool::new(false),
        }
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    pub fn close(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.reset(&self.connected);
        }
    }

    /// Executes `remote_cmd` over the persistent SSH socket, reconnecting automatically
    /// if the host/key changed or the socket dropped.
    pub fn exec(&self, conn: &ConnectionConfig, remote_cmd: &str) -> Result<String, String> {
        self.exec_timeout(conn, remote_cmd, DEFAULT_CMD_TIMEOUT)
    }

    pub fn exec_timeout(
        &self,
        conn: &ConnectionConfig,
        remote_cmd: &str,
        timeout: Duration,
    ) -> Result<String, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "SSH session lock poisoned".to_string())?;
        let desired_key = (
            conn.ssh_host.trim().to_string(),
            conn.ssh_key_path.trim().to_string(),
        );
        if inner.conn_key != desired_key || !inner.is_alive() {
            inner.spawn_ssh(conn, &self.connected)?;
        }

        match run_framed_once(&mut inner, remote_cmd, timeout) {
            Ok(out) => Ok(out),
            Err(ExecFailure::Transport(_)) => {
                // One automatic reconnect & retry when a stale socket drops mid-flight
                inner.spawn_ssh(conn, &self.connected)?;
                match run_framed_once(&mut inner, remote_cmd, timeout) {
                    Ok(out) => Ok(out),
                    Err(ExecFailure::Transport(e)) => {
                        inner.reset(&self.connected);
                        Err(e)
                    }
                    Err(ExecFailure::Exit(rc, out)) => Err(format_exit_err(rc, &out)),
                }
            }
            Err(ExecFailure::Exit(rc, out)) => Err(format_exit_err(rc, &out)),
        }
    }
}

impl Drop for SshSession {
    fn drop(&mut self) {
        self.close();
    }
}

enum ExecFailure {
    Transport(String),
    Exit(i32, String),
}

fn format_exit_err(rc: i32, out: &str) -> String {
    let trimmed = out.trim();
    if trimmed.is_empty() {
        format!("SSH exit {rc}")
    } else {
        format!("SSH exit {rc}: {trimmed}")
    }
}

fn run_framed_once(
    inner: &mut SessionInner,
    remote_cmd: &str,
    timeout: Duration,
) -> Result<String, ExecFailure> {
    inner.seq = inner.seq.wrapping_add(1);
    let req_id = inner.seq;
    let payload = frame_command(remote_cmd, req_id);

    let stdin = inner
        .stdin
        .as_mut()
        .ok_or_else(|| ExecFailure::Transport("SSH stdin missing".to_string()))?;
    stdin
        .write_all(payload.as_bytes())
        .and_then(|_| stdin.flush())
        .map_err(|e| ExecFailure::Transport(format!("SSH write error: {e}")))?;

    let rx = inner
        .lines_rx
        .as_ref()
        .ok_or_else(|| ExecFailure::Transport("SSH reader missing".to_string()))?;

    let mut lines = Vec::new();
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let rem = deadline.saturating_duration_since(std::time::Instant::now());
        if rem.is_zero() {
            return Err(ExecFailure::Transport("SSH socket timeout".to_string()));
        }
        match rx.recv_timeout(rem) {
            Ok(line) => {
                if let Some(rc) = parse_end_marker(&line, req_id) {
                    let body = lines.join("\n").trim().to_string();
                    if rc == 0 {
                        return Ok(body);
                    }
                    return Err(ExecFailure::Exit(rc, body));
                }
                lines.push(line);
            }
            Err(RecvTimeoutError::Timeout) => {
                return Err(ExecFailure::Transport("SSH socket timeout".to_string()));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(ExecFailure::Transport("SSH socket disconnected".to_string()));
            }
        }
    }
}
