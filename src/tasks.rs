use crate::config::ConnectionConfig;
use crate::platform::{hidden_cmd, run_ssh};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TaskTarget {
    Remote,
    Local,
}

impl TaskTarget {
    pub fn label(self) -> &'static str {
        match self {
            Self::Remote => "Remote",
            Self::Local => "Local",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TaskSort {
    Cpu,
    Mem,
    Pid,
}

impl TaskSort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Mem => "MEM",
            Self::Pid => "PID",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProcEntry {
    pub pid: u32,
    pub user: String,
    pub name: String,
    pub cpu_pct: Option<f32>,
    pub mem_mb: f32,
}

#[derive(Clone, Default)]
pub struct TaskSnapshot {
    pub entries: Vec<ProcEntry>,
    pub total_procs: usize,
    pub mem_used_mb: u32,
    pub mem_total_mb: u32,
    pub load_avg: String,
    pub error: Option<String>,
}

pub fn fetch_tasks(target: TaskTarget, conn: &ConnectionConfig) -> TaskSnapshot {
    match target {
        TaskTarget::Remote => fetch_remote_tasks(conn),
        TaskTarget::Local => fetch_local_tasks(),
    }
}

fn fetch_remote_tasks(conn: &ConnectionConfig) -> TaskSnapshot {
    let script = r#"MEM=$(free -m 2>/dev/null | awk '/^Mem:/{print $3 "/" $2}')
LOAD=$(awk '{print $1}' /proc/loadavg 2>/dev/null || echo "-")
echo "__SYS__|${MEM:-0/0}|${LOAD}"
ps -eo pid,user,%cpu,%mem,rss,comm --no-headers"#;

    let out = match run_ssh(conn, script) {
        Ok(s) => s,
        Err(e) => {
            return TaskSnapshot {
                error: Some(e),
                ..Default::default()
            };
        }
    };

    let mut snap = TaskSnapshot::default();
    for line in out.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("__SYS__|") {
            let mut parts = rest.split('|');
            if let Some(mem) = parts.next() {
                let mut m = mem.split('/');
                snap.mem_used_mb = m.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                snap.mem_total_mb = m.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            snap.load_avg = parts.next().unwrap_or("-").to_string();
            continue;
        }
        let toks: Vec<&str> = trimmed.split_whitespace().collect();
        if toks.len() < 6 {
            continue;
        }
        let Ok(pid) = toks[0].parse::<u32>() else {
            continue;
        };
        let user = toks[1].to_string();
        let cpu_pct = toks[2].parse::<f32>().ok();
        let rss_kb = toks[4].parse::<f32>().unwrap_or(0.0);
        let name = toks[5..].join(" ");
        snap.entries.push(ProcEntry {
            pid,
            user,
            name,
            cpu_pct,
            mem_mb: rss_kb / 1024.0,
        });
    }
    snap.total_procs = snap.entries.len();
    snap
}

fn fetch_local_tasks() -> TaskSnapshot {
    let out = match hidden_cmd("tasklist").args(["/FO", "CSV", "/NH"]).output() {
        Ok(o) => o,
        Err(e) => {
            return TaskSnapshot {
                error: Some(format!("tasklist error: {e}")),
                ..Default::default()
            };
        }
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut snap = TaskSnapshot::default();
    let mut total_mb = 0.0_f32;
    for line in text.lines() {
        let fields = parse_csv_line(line.trim());
        if fields.len() < 5 {
            continue;
        }
        let Ok(pid) = fields[1].parse::<u32>() else {
            continue;
        };
        if pid == 0 {
            continue;
        }
        let kb: f32 = fields[4]
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(0.0);
        let mem_mb = kb / 1024.0;
        total_mb += mem_mb;
        snap.entries.push(ProcEntry {
            pid,
            user: fields[2].clone(),
            name: fields[0].clone(),
            cpu_pct: None,
            mem_mb,
        });
    }
    snap.total_procs = snap.entries.len();
    snap.mem_used_mb = total_mb.round() as u32;
    snap.load_avg = "local".to_string();
    snap
}

fn parse_csv_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in line.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => {
                out.push(std::mem::take(&mut cur));
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() || !out.is_empty() {
        out.push(cur);
    }
    out
}

pub fn kill_process(
    target: TaskTarget,
    conn: &ConnectionConfig,
    pid: u32,
    force: bool,
) -> Result<String, String> {
    if pid <= 1 {
        return Err(format!("Refusing to kill protected PID {pid}"));
    }
    match target {
        TaskTarget::Remote => {
            let sig = if force { "-9" } else { "-TERM" };
            run_ssh(conn, &format!("kill {sig} {pid}"))?;
            Ok(format!(
                "Sent {} to remote PID {pid}",
                if force { "SIGKILL" } else { "SIGTERM" }
            ))
        }
        TaskTarget::Local => {
            let mut cmd = hidden_cmd("taskkill");
            if force {
                cmd.arg("/F");
            }
            cmd.args(["/PID", &pid.to_string()]);
            let out = cmd.output().map_err(|e| e.to_string())?;
            if out.status.success() {
                Ok(format!(
                    "{} local PID {pid}",
                    if force { "Force-killed" } else { "Stopped" }
                ))
            } else {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                Err(if err.is_empty() {
                    format!("taskkill exit {}", out.status)
                } else {
                    err
                })
            }
        }
    }
}

pub fn filter_and_sort<'a>(
    entries: &'a [ProcEntry],
    target: TaskTarget,
    ssh_host: &str,
    apps_only: bool,
    query: &str,
    sort: TaskSort,
) -> Vec<&'a ProcEntry> {
    let q = query.trim().to_lowercase();
    let remote_user = ssh_host.split('@').next().unwrap_or("").trim().to_lowercase();

    let mut list: Vec<&ProcEntry> = entries
        .iter()
        .filter(|e| {
            if apps_only {
                match target {
                    TaskTarget::Remote => {
                        let u = e.user.to_lowercase();
                        let is_user = if !remote_user.is_empty() && ssh_host.contains('@') {
                            u == remote_user
                        } else {
                            u != "root"
                        };
                        let noisy = matches!(
                            e.name.as_str(),
                            "ps" | "bash" | "sh" | "sshd" | "sshd-session" | "systemd" | "(sd-pam)"
                        );
                        if !is_user || noisy {
                            return false;
                        }
                    }
                    TaskTarget::Local => {
                        let noisy = matches!(
                            e.name.to_lowercase().as_str(),
                            "svchost.exe" | "conhost.exe" | "csrss.exe" | "smss.exe" | "system"
                        );
                        if noisy {
                            return false;
                        }
                    }
                }
            }
            if !q.is_empty() {
                let pid_str = e.pid.to_string();
                return e.name.to_lowercase().contains(&q)
                    || e.user.to_lowercase().contains(&q)
                    || pid_str.contains(&q);
            }
            true
        })
        .collect();

    list.sort_by(|a, b| match sort {
        TaskSort::Cpu => b
            .cpu_pct
            .unwrap_or(-1.0)
            .partial_cmp(&a.cpu_pct.unwrap_or(-1.0))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.mem_mb.partial_cmp(&a.mem_mb).unwrap_or(std::cmp::Ordering::Equal)),
        TaskSort::Mem => b
            .mem_mb
            .partial_cmp(&a.mem_mb)
            .unwrap_or(std::cmp::Ordering::Equal),
        TaskSort::Pid => a.pid.cmp(&b.pid),
    });
    list
}
