use crate::config::ConnectionConfig;
use crate::platform::{hidden_cmd, run_ssh};
use crate::ssh_session::SshSession;
use std::collections::{HashMap, HashSet, VecDeque};

pub const HISTORY_WINDOW_SECS: f64 = 60.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CpuDisplayMode {
    /// Percentage of total machine CPU capacity (`raw_cpu_pct / cpu_cores`), 0..=100%.
    Relative,
    /// Raw per-core CPU percentage (matches Linux `ps` / `htop`, 100% = 1 full core).
    Absolute,
}

impl CpuDisplayMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Relative => "Rel",
            Self::Absolute => "Abs",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Relative => Self::Absolute,
            Self::Absolute => Self::Relative,
        }
    }

    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Relative => "CPU shown as % of total system capacity (all cores = 100%). Click for per-core Abs.",
            Self::Absolute => "CPU shown as per-core % (1 core = 100%, matches ps/htop). Click for total Rel.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuStatSample {
    pub total: u64,
    pub idle: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsageSample {
    pub time_secs: f64,
    pub cpu_pct: f32,
    pub ram_pct: f32,
}

#[derive(Clone, Debug)]
pub struct UsageHistory {
    window_secs: f64,
    samples: VecDeque<UsageSample>,
}

impl Default for UsageHistory {
    fn default() -> Self {
        Self::new(HISTORY_WINDOW_SECS)
    }
}

impl UsageHistory {
    pub fn new(window_secs: f64) -> Self {
        Self {
            window_secs: window_secs.max(1.0),
            samples: VecDeque::with_capacity(96),
        }
    }

    pub fn window_secs(&self) -> f64 {
        self.window_secs
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn latest(&self) -> Option<&UsageSample> {
        self.samples.back()
    }

    pub fn samples(&self) -> impl Iterator<Item = &UsageSample> {
        self.samples.iter()
    }

    pub fn push(&mut self, time_secs: f64, cpu_pct: f32, ram_pct: f32) {
        if let Some(last) = self.samples.back()
            && time_secs + 0.0001 < last.time_secs
        {
            self.samples.clear();
        }
        let sample = UsageSample {
            time_secs,
            cpu_pct: cpu_pct.clamp(0.0, 100.0),
            ram_pct: ram_pct.clamp(0.0, 100.0),
        };
        if let Some(last) = self.samples.back_mut()
            && (time_secs - last.time_secs).abs() < 0.05
        {
            *last = sample;
        } else {
            self.samples.push_back(sample);
        }
        self.prune(time_secs);
    }

    pub fn prune(&mut self, now_secs: f64) {
        let cutoff = now_secs - self.window_secs;
        while self.samples.len() >= 2 {
            // Keep one sample just before the cutoff so lines enter cleanly from the left edge
            let second_time = self.samples[1].time_secs;
            if second_time < cutoff {
                self.samples.pop_front();
            } else {
                break;
            }
        }
        while let Some(front) = self.samples.front() {
            if front.time_secs < cutoff - self.window_secs * 0.25 {
                self.samples.pop_front();
            } else {
                break;
            }
        }
    }

    /// Returns `(x_norm, cpu_pct, ram_pct)` where `x_norm = 0.0` is `now - window_secs` and `1.0` is `now`.
    pub fn normalized_points(&self, now_secs: f64) -> Vec<(f32, f32, f32)> {
        let start = now_secs - self.window_secs;
        self.samples
            .iter()
            .map(|s| {
                let x = ((s.time_secs - start) / self.window_secs).clamp(0.0, 1.0) as f32;
                (x, s.cpu_pct, s.ram_pct)
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProcEntry {
    pub pid: u32,
    pub ppid: u32,
    pub user: String,
    pub name: String,
    /// Raw per-core CPU percentage (`100.0` = 1 full core).
    pub cpu_pct: Option<f32>,
    pub mem_mb: f32,
}

#[derive(Clone, Debug, Default)]
pub struct TaskSnapshot {
    pub entries: Vec<ProcEntry>,
    pub total_procs: usize,
    pub mem_used_mb: u32,
    pub mem_total_mb: u32,
    pub cpu_cores: u32,
    pub cpu_stat: Option<CpuStatSample>,
    pub proc_ticks: HashMap<u32, u64>,
    pub system_cpu_pct: Option<f32>,
    pub load_avg: String,
    pub error: Option<String>,
    pub metrics_only: bool,
}

impl TaskSnapshot {
    pub fn ram_usage_pct(&self) -> Option<f32> {
        ram_pct_of_total(self.mem_used_mb as f32, self.mem_total_mb)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TreeRow {
    pub pid: u32,
    pub ppid: u32,
    pub user: String,
    pub name: String,
    pub depth: usize,
    pub has_children: bool,
    pub is_expanded: bool,
    /// Total descendants inside the visible subtree (0 for leaves).
    pub child_count: usize,
    pub own_cpu_pct: Option<f32>,
    /// Displayed CPU (subtree sum when collapsed parent, own value when expanded or leaf).
    pub cpu_pct: Option<f32>,
    pub own_mem_mb: f32,
    /// Displayed RAM in MB (subtree sum when collapsed parent, own value when expanded or leaf).
    pub mem_mb: f32,
    pub is_last_sibling: bool,
    pub ancestor_continuations: Vec<bool>,
}

pub fn parse_proc_stat(line: &str) -> Option<CpuStatSample> {
    let mut toks = line.split_whitespace();
    if toks.next()? != "cpu" {
        return None;
    }
    let vals: Vec<u64> = toks.filter_map(|t| t.parse::<u64>().ok()).collect();
    if vals.len() < 4 {
        return None;
    }
    let total: u64 = vals.iter().take(8).copied().sum();
    let idle = vals[3].saturating_add(vals.get(4).copied().unwrap_or(0));
    Some(CpuStatSample { total, idle })
}

pub fn compute_cpu_usage_pct(prev: CpuStatSample, cur: CpuStatSample) -> Option<f32> {
    if cur.total <= prev.total || cur.idle < prev.idle {
        return None;
    }
    let d_total = cur.total - prev.total;
    let d_idle = (cur.idle - prev.idle).min(d_total);
    let busy = d_total - d_idle;
    Some(((busy as f64 / d_total as f64) * 100.0).clamp(0.0, 100.0) as f32)
}

pub fn display_cpu_pct(raw_cpu_pct: Option<f32>, cpu_cores: u32, mode: CpuDisplayMode) -> Option<f32> {
    let raw = raw_cpu_pct?;
    let cores = cpu_cores.max(1) as f32;
    match mode {
        CpuDisplayMode::Relative => Some((raw / cores).clamp(0.0, 100.0)),
        CpuDisplayMode::Absolute => Some(raw.max(0.0)),
    }
}

pub fn format_cpu_value(raw_cpu_pct: Option<f32>, cpu_cores: u32, mode: CpuDisplayMode) -> String {
    match display_cpu_pct(raw_cpu_pct, cpu_cores, mode) {
        Some(v) if v >= 100.0 => format!("{v:.0}%"),
        Some(v) => format!("{v:.1}%"),
        None => "—".to_string(),
    }
}

pub fn ram_pct_of_total(mem_mb: f32, mem_total_mb: u32) -> Option<f32> {
    if mem_total_mb == 0 {
        return None;
    }
    Some(((mem_mb / mem_total_mb as f32) * 100.0).clamp(0.0, 100.0))
}

pub fn format_ram_pct(mem_mb: f32, mem_total_mb: u32) -> String {
    match ram_pct_of_total(mem_mb, mem_total_mb) {
        Some(v) if v >= 10.0 => format!("{v:.1}%"),
        Some(v) => format!("{v:.1}%"),
        None => "—".to_string(),
    }
}

pub fn format_mem_mb(mem_mb: f32) -> String {
    if mem_mb >= 1024.0 {
        format!("{:.1}G", mem_mb / 1024.0)
    } else {
        format!("{:.0}M", mem_mb)
    }
}

/// Fetches remote Linux or local Windows tasks and live CPU/RAM metrics.
/// `prev_stat` is used to compute instantaneous remote total CPU% across polls.
pub fn fetch_tasks(
    target: TaskTarget,
    conn: &ConnectionConfig,
    prev_stat: Option<CpuStatSample>,
) -> TaskSnapshot {
    match target {
        TaskTarget::Remote => fetch_remote_tasks(conn, prev_stat),
        TaskTarget::Local => fetch_local_tasks(),
    }
}

pub fn fetch_remote_tasks(conn: &ConnectionConfig, prev_stat: Option<CpuStatSample>) -> TaskSnapshot {
    fetch_remote_tasks_via(conn, prev_stat, None)
}

/// Applies instantaneous per-process CPU% deltas from `/proc/<pid>/stat` ticks
/// scaled to per-core percent (`100%` = 1 full core, matching Linux `top`).
pub fn apply_proc_cpu_deltas(
    snap: &mut TaskSnapshot,
    prev_stat: Option<CpuStatSample>,
    prev_ticks: Option<&HashMap<u32, u64>>,
) {
    let (Some(prev_s), Some(cur_s), Some(prev_map)) = (prev_stat, snap.cpu_stat, prev_ticks) else {
        return;
    };
    if cur_s.total <= prev_s.total {
        return;
    }
    let d_total = (cur_s.total - prev_s.total) as f64;
    let cores = snap.cpu_cores.max(1) as f64;
    for entry in &mut snap.entries {
        if let (Some(&cur_t), Some(&prev_t)) =
            (snap.proc_ticks.get(&entry.pid), prev_map.get(&entry.pid))
            && cur_t >= prev_t
        {
            let raw_pct = ((cur_t - prev_t) as f64 / d_total) * cores * 100.0;
            entry.cpu_pct = Some(raw_pct.clamp(0.0, cores * 100.0) as f32);
        }
    }
}

pub fn fetch_remote_tasks_via(
    conn: &ConnectionConfig,
    prev_stat: Option<CpuStatSample>,
    session: Option<&SshSession>,
) -> TaskSnapshot {
    fetch_remote_tasks_with_deltas(conn, prev_stat, None, session)
}

pub fn fetch_remote_metrics_via(
    conn: &ConnectionConfig,
    prev_stat: Option<CpuStatSample>,
    session: Option<&SshSession>,
) -> TaskSnapshot {
    let script = r#"MEM=$(free -m 2>/dev/null | awk '/^Mem:/{print $3 "/" $2}')
LOAD=$(awk '{print $1}' /proc/loadavg 2>/dev/null || echo "-")
CORES=$(nproc 2>/dev/null || echo "1")
echo "__SYS__|${MEM:-0/0}|${LOAD}|${CORES:-1}"
head -n 1 /proc/stat 2>/dev/null | sed 's/^/__STAT__|/'"#;

    let res = match session {
        Some(s) => s.exec(conn, script),
        None => run_ssh(conn, script),
    };
    let out = match res {
        Ok(s) => s,
        Err(e) => {
            return TaskSnapshot {
                error: Some(e),
                metrics_only: true,
                ..Default::default()
            };
        }
    };

    let mut snap = parse_remote_tasks_output(&out);
    snap.metrics_only = true;
    if let (Some(prev), Some(cur)) = (prev_stat, snap.cpu_stat) {
        snap.system_cpu_pct = compute_cpu_usage_pct(prev, cur);
    }
    snap
}

pub fn fetch_remote_tasks_with_deltas(
    conn: &ConnectionConfig,
    prev_stat: Option<CpuStatSample>,
    prev_ticks: Option<&HashMap<u32, u64>>,
    session: Option<&SshSession>,
) -> TaskSnapshot {
    let script = r#"MEM=$(free -m 2>/dev/null | awk '/^Mem:/{print $3 "/" $2}')
LOAD=$(awk '{print $1}' /proc/loadavg 2>/dev/null || echo "-")
CORES=$(nproc 2>/dev/null || echo "1")
echo "__SYS__|${MEM:-0/0}|${LOAD}|${CORES:-1}"
head -n 1 /proc/stat 2>/dev/null | sed 's/^/__STAT__|/'
awk '{p=$0; off=0; while((i=index(p,") "))>0){off+=i+1; p=substr(p,i+2)}; split($0,hd," "); split(substr($0,off+1),b," "); if(hd[1]+0>0) print "__PT__|"hd[1]"|"b[12]+b[13]}' /proc/[0-9]*/stat 2>/dev/null
ps -eo pid,ppid,user,%cpu,%mem,rss,comm --no-headers"#;

    let res = match session {
        Some(s) => s.exec(conn, script),
        None => run_ssh(conn, script),
    };
    let out = match res {
        Ok(s) => s,
        Err(e) => {
            return TaskSnapshot {
                error: Some(e),
                ..Default::default()
            };
        }
    };

    let mut snap = parse_remote_tasks_output(&out);
    if let (Some(prev), Some(cur)) = (prev_stat, snap.cpu_stat) {
        snap.system_cpu_pct = compute_cpu_usage_pct(prev, cur);
    }
    apply_proc_cpu_deltas(&mut snap, prev_stat, prev_ticks);
    snap
}

pub fn parse_remote_tasks_output(out: &str) -> TaskSnapshot {
    let mut snap = TaskSnapshot {
        cpu_cores: 1,
        ..Default::default()
    };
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
            snap.cpu_cores = parts
                .next()
                .and_then(|v| v.trim().parse::<u32>().ok())
                .filter(|c| *c >= 1)
                .unwrap_or(1);
            continue;
        }
        if let Some(stat_line) = trimmed.strip_prefix("__STAT__|") {
            snap.cpu_stat = parse_proc_stat(stat_line);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("__PT__|") {
            let mut parts = rest.split('|');
            if let (Some(pid_s), Some(ticks_s)) = (parts.next(), parts.next())
                && let (Ok(pid), Ok(ticks)) = (pid_s.parse::<u32>(), ticks_s.parse::<u64>())
            {
                snap.proc_ticks.insert(pid, ticks);
            }
            continue;
        }
        let toks: Vec<&str> = trimmed.split_whitespace().collect();
        if toks.len() < 7 {
            continue;
        }
        let Ok(pid) = toks[0].parse::<u32>() else {
            continue;
        };
        let ppid = toks[1].parse::<u32>().unwrap_or(0);
        let user = toks[2].to_string();
        let cpu_pct = toks[3].parse::<f32>().ok();
        let rss_kb = toks[5].parse::<f32>().unwrap_or(0.0);
        let name = toks[6..].join(" ");
        snap.entries.push(ProcEntry {
            pid,
            ppid,
            user,
            name,
            cpu_pct,
            mem_mb: rss_kb / 1024.0,
        });
    }
    snap.total_procs = snap.entries.len();
    snap
}

#[derive(Default)]
pub struct LocalSysTracker {
    prev_sys: Option<(u64, u64)>, // (total_100ns, idle_100ns)
    prev_procs: HashMap<u32, u64>, // pid -> (kernel+user)_100ns
    prev_wall: Option<std::time::Instant>,
}

impl LocalSysTracker {
    pub fn sample_metrics_only(&mut self) -> TaskSnapshot {
        let (total_mb, used_mb) = query_local_memory_mb();
        let cpu_cores = std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(1);

        let cur_sys = query_local_sys_times();
        let sys_cpu_pct = match (self.prev_sys, cur_sys) {
            (Some((pt, pi)), Some((ct, ci))) => {
                compute_cpu_usage_pct(CpuStatSample { total: pt, idle: pi }, CpuStatSample { total: ct, idle: ci })
            }
            _ => None,
        };
        if cur_sys.is_some() {
            self.prev_sys = cur_sys;
        }

        TaskSnapshot {
            mem_total_mb: total_mb,
            mem_used_mb: used_mb,
            cpu_cores,
            cpu_stat: cur_sys.map(|(total, idle)| CpuStatSample { total, idle }),
            system_cpu_pct: sys_cpu_pct,
            load_avg: format!("{cpu_cores}c"),
            metrics_only: true,
            ..Default::default()
        }
    }

    pub fn sample_snapshot(&mut self) -> TaskSnapshot {
        let now = std::time::Instant::now();
        let wall_100ns = self
            .prev_wall
            .map(|t| now.saturating_duration_since(t).as_nanos() as u64 / 100)
            .unwrap_or(0);
        self.prev_wall = Some(now);

        let (total_mb, used_mb) = query_local_memory_mb();
        let cpu_cores = std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(1);

        let cur_sys = query_local_sys_times();
        let sys_cpu_pct = match (self.prev_sys, cur_sys) {
            (Some((pt, pi)), Some((ct, ci))) => {
                compute_cpu_usage_pct(CpuStatSample { total: pt, idle: pi }, CpuStatSample { total: ct, idle: ci })
            }
            _ => None,
        };
        if cur_sys.is_some() {
            self.prev_sys = cur_sys;
        }

        let mut snap = query_local_processes_win32(wall_100ns, &mut self.prev_procs);
        if snap.entries.is_empty() && snap.error.is_none() {
            snap = fetch_local_tasks_csv_fallback();
        }
        snap.mem_total_mb = total_mb;
        if used_mb > 0 {
            snap.mem_used_mb = used_mb;
        }
        snap.cpu_cores = cpu_cores;
        snap.system_cpu_pct = sys_cpu_pct;
        snap.cpu_stat = cur_sys.map(|(total, idle)| CpuStatSample { total, idle });
        snap.load_avg = format!("{cpu_cores}c");
        snap
    }
}

fn fetch_local_tasks() -> TaskSnapshot {
    let mut tracker = LocalSysTracker::default();
    tracker.sample_snapshot()
}

fn filetime_to_u64(ft: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn query_local_sys_times() -> Option<(u64, u64)> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetSystemTimes;
    let mut idle = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let mut kernel = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let mut user = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
    if ok == 0 {
        return None;
    }
    let idle_v = filetime_to_u64(idle);
    let total_v = filetime_to_u64(kernel).saturating_add(filetime_to_u64(user));
    Some((total_v, idle_v))
}

fn query_local_memory_mb() -> (u32, u32) {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut ms = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        dwMemoryLoad: 0,
        ullTotalPhys: 0,
        ullAvailPhys: 0,
        ullTotalPageFile: 0,
        ullAvailPageFile: 0,
        ullTotalVirtual: 0,
        ullAvailVirtual: 0,
        ullAvailExtendedVirtual: 0,
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut ms) };
    if ok == 0 {
        return (0, 0);
    }
    let total = (ms.ullTotalPhys / (1024 * 1024)) as u32;
    let avail = (ms.ullAvailPhys / (1024 * 1024)) as u32;
    (total, total.saturating_sub(avail))
}

fn utf16_cstr_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn query_local_processes_win32(wall_100ns: u64, prev_procs: &mut HashMap<u32, u64>) -> TaskSnapshot {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let mut snap = TaskSnapshot::default();
    let mut next_prev = HashMap::with_capacity(256);

    let handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if handle == INVALID_HANDLE_VALUE {
        return TaskSnapshot {
            error: Some("CreateToolhelp32Snapshot failed".to_string()),
            ..Default::default()
        };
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

    let mut ok = unsafe { Process32FirstW(handle, &mut pe) };
    let mut sum_mem_mb = 0.0_f32;
    while ok != 0 {
        let pid = pe.th32ProcessID;
        let ppid = pe.th32ParentProcessID;
        if pid != 0 {
            let name = utf16_cstr_to_string(&pe.szExeFile);
            let mut mem_mb = 0.0_f32;
            let mut cpu_pct = None;
            let ph = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if !ph.is_null() {
                let mut pmc = PROCESS_MEMORY_COUNTERS {
                    cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                    PageFaultCount: 0,
                    PeakWorkingSetSize: 0,
                    WorkingSetSize: 0,
                    QuotaPeakPagedPoolUsage: 0,
                    QuotaPagedPoolUsage: 0,
                    QuotaPeakNonPagedPoolUsage: 0,
                    QuotaNonPagedPoolUsage: 0,
                    PagefileUsage: 0,
                    PeakPagefileUsage: 0,
                };
                if unsafe { K32GetProcessMemoryInfo(ph, &mut pmc, pmc.cb) } != 0 {
                    mem_mb = pmc.WorkingSetSize as f32 / (1024.0 * 1024.0);
                }
                let mut ct = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
                let mut et = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
                let mut kt = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
                let mut ut = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
                if unsafe { GetProcessTimes(ph, &mut ct, &mut et, &mut kt, &mut ut) } != 0 {
                    let proc_time = filetime_to_u64(kt).saturating_add(filetime_to_u64(ut));
                    if wall_100ns > 0
                        && let Some(&prev_time) = prev_procs.get(&pid)
                        && proc_time >= prev_time
                    {
                        cpu_pct = Some(((proc_time - prev_time) as f64 / wall_100ns as f64 * 100.0) as f32);
                    }
                    next_prev.insert(pid, proc_time);
                }
                unsafe { CloseHandle(ph) };
            }
            sum_mem_mb += mem_mb;
            snap.entries.push(ProcEntry {
                pid,
                ppid,
                user: "local".to_string(),
                name,
                cpu_pct,
                mem_mb,
            });
        }
        ok = unsafe { Process32NextW(handle, &mut pe) };
    }
    unsafe { CloseHandle(handle) };
    *prev_procs = next_prev;
    snap.total_procs = snap.entries.len();
    snap.mem_used_mb = sum_mem_mb.round() as u32;
    snap
}

fn fetch_local_tasks_csv_fallback() -> TaskSnapshot {
    let out = match hidden_cmd("tasklist").args(["/FO", "CSV", "/NH"]).output() {
        Ok(o) => o,
        Err(e) => {
            return TaskSnapshot {
                error: Some(format!("tasklist error: {e}")),
                ..Default::default()
            };
        }
    };
    parse_local_tasks_csv(&String::from_utf8_lossy(&out.stdout))
}

pub fn parse_local_tasks_csv(text: &str) -> TaskSnapshot {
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
            ppid: 0,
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
    kill_process_via(target, conn, pid, force, None)
}

pub fn kill_process_via(
    target: TaskTarget,
    conn: &ConnectionConfig,
    pid: u32,
    force: bool,
    session: Option<&SshSession>,
) -> Result<String, String> {
    if pid <= 1 {
        return Err(format!("Refusing to kill protected PID {pid}"));
    }
    match target {
        TaskTarget::Remote => {
            let sig = if force { "-9" } else { "-TERM" };
            let cmd = format!("kill {sig} {pid}");
            match session {
                Some(s) => s.exec(conn, &cmd)?,
                None => run_ssh(conn, &cmd)?,
            };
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

fn is_visible_in_apps_mode(e: &ProcEntry, target: TaskTarget, remote_user: &str, ssh_host: &str) -> bool {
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
                "ps" | "bash"
                    | "sh"
                    | "sshd"
                    | "sshd-session"
                    | "systemd"
                    | "(sd-pam)"
                    | "xfce4-session"
                    | "dbus-daemon"
                    | "init"
            );
            is_user && !noisy
        }
        TaskTarget::Local => {
            let noisy = matches!(
                e.name.to_lowercase().as_str(),
                "svchost.exe"
                    | "conhost.exe"
                    | "csrss.exe"
                    | "smss.exe"
                    | "system"
                    | "wininit.exe"
                    | "services.exe"
            );
            !noisy
        }
    }
}

fn matches_query(e: &ProcEntry, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    e.name.to_lowercase().contains(q)
        || e.user.to_lowercase().contains(q)
        || e.pid.to_string().contains(q)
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
            if apps_only && !is_visible_in_apps_mode(e, target, &remote_user, ssh_host) {
                return false;
            }
            matches_query(e, &q)
        })
        .collect();

    list.sort_by(|a, b| match sort {
        TaskSort::Cpu => b
            .cpu_pct
            .unwrap_or(-1.0)
            .partial_cmp(&a.cpu_pct.unwrap_or(-1.0))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.mem_mb.partial_cmp(&a.mem_mb).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.pid.cmp(&b.pid)),
        TaskSort::Mem => b
            .mem_mb
            .partial_cmp(&a.mem_mb)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.pid.cmp(&b.pid)),
        TaskSort::Pid => a.pid.cmp(&b.pid),
    });
    list
}

/// Builds a strict **PPID-based** hierarchical process tree (never merges by process name!).
/// - Skips infrastructure wrappers in `Apps` mode while linking surviving descendants to their
///   nearest surviving ancestor along the real `ppid` chain.
/// - Aggregates subtree CPU/RAM when a parent node is collapsed, and displays own CPU/RAM when
///   expanded (so parent + visible children never double-count).
/// - When `query` is non-empty, keeps matching nodes and their ancestors, auto-expanding ancestors
///   so matches are immediately visible.
pub fn build_process_tree(
    entries: &[ProcEntry],
    target: TaskTarget,
    ssh_host: &str,
    apps_only: bool,
    query: &str,
    sort: TaskSort,
    expanded: &HashSet<u32>,
) -> Vec<TreeRow> {
    if entries.is_empty() {
        return Vec::new();
    }
    let q = query.trim().to_lowercase();
    let remote_user = ssh_host.split('@').next().unwrap_or("").trim().to_lowercase();

    let by_pid: HashMap<u32, &ProcEntry> = entries.iter().map(|e| (e.pid, e)).collect();

    // Base visible set (Apps filter applied; query applied afterward so ancestors stay intact)
    let mut base_visible: HashSet<u32> = HashSet::new();
    for e in entries {
        if !apps_only || is_visible_in_apps_mode(e, target, &remote_user, ssh_host) {
            base_visible.insert(e.pid);
        }
    }

    // Nearest surviving ancestor along real PPID chain (with cycle guard)
    let find_parent = |pid: u32, set: &HashSet<u32>| -> Option<u32> {
        let mut seen = HashSet::new();
        seen.insert(pid);
        let mut cur = by_pid.get(&pid)?.ppid;
        while cur != 0 && !seen.contains(&cur) {
            if set.contains(&cur) {
                return Some(cur);
            }
            seen.insert(cur);
            cur = by_pid.get(&cur)?.ppid;
        }
        None
    };

    let visible: HashSet<u32>;
    let mut auto_expand: HashSet<u32> = HashSet::new();
    if q.is_empty() {
        visible = base_visible;
    } else {
        let mut keep = HashSet::new();
        for &pid in &base_visible {
            let e = by_pid[&pid];
            if matches_query(e, &q) {
                keep.insert(pid);
                // Keep all base-visible ancestors and auto-expand them so matches show immediately
                let mut seen = HashSet::new();
                seen.insert(pid);
                let mut cur = e.ppid;
                while cur != 0 && !seen.contains(&cur) {
                    if base_visible.contains(&cur) {
                        keep.insert(cur);
                        auto_expand.insert(cur);
                    }
                    seen.insert(cur);
                    match by_pid.get(&cur) {
                        Some(p) => cur = p.ppid,
                        None => break,
                    }
                }
            }
        }
        visible = keep;
    }

    if visible.is_empty() {
        return Vec::new();
    }

    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut roots: Vec<u32> = Vec::new();
    for &pid in &visible {
        match find_parent(pid, &visible) {
            Some(parent_pid) => children.entry(parent_pid).or_default().push(pid),
            None => roots.push(pid),
        }
    }

    // Handle pure cycles (if every node in a cycle had a visible parent inside the cycle)
    let mut reachable = HashSet::new();
    let mut stack: Vec<u32> = roots.clone();
    while let Some(pid) = stack.pop() {
        if reachable.insert(pid)
            && let Some(ch) = children.get(&pid)
        {
            stack.extend(ch.iter().copied());
        }
    }
    let mut orphans: Vec<u32> = visible.iter().copied().filter(|p| !reachable.contains(p)).collect();
    orphans.sort_unstable();
    for pid in orphans {
        if !reachable.contains(&pid) {
            roots.push(pid);
            let mut s = vec![pid];
            while let Some(cur) = s.pop() {
                if reachable.insert(cur)
                    && let Some(ch) = children.get(&cur)
                {
                    s.extend(ch.iter().copied());
                }
            }
        }
    }

    // Compute subtree totals with memoization & cycle safety
    #[derive(Clone, Copy)]
    struct SubAgg {
        cpu_sum: Option<f32>,
        mem_sum: f32,
        desc_count: usize,
    }
    fn compute_agg(
        pid: u32,
        by_pid: &HashMap<u32, &ProcEntry>,
        children: &HashMap<u32, Vec<u32>>,
        memo: &mut HashMap<u32, SubAgg>,
        visiting: &mut HashSet<u32>,
    ) -> SubAgg {
        if let Some(&cached) = memo.get(&pid) {
            return cached;
        }
        if !visiting.insert(pid) {
            return SubAgg { cpu_sum: None, mem_sum: 0.0, desc_count: 0 };
        }
        let e = by_pid[&pid];
        let mut cpu_has = e.cpu_pct.is_some();
        let mut cpu_val = e.cpu_pct.unwrap_or(0.0);
        let mut mem_val = e.mem_mb;
        let mut desc = 0usize;
        if let Some(ch) = children.get(&pid) {
            for &cpid in ch {
                let c = compute_agg(cpid, by_pid, children, memo, visiting);
                if let Some(cv) = c.cpu_sum {
                    cpu_has = true;
                    cpu_val += cv;
                }
                mem_val += c.mem_sum;
                desc += 1 + c.desc_count;
            }
        }
        visiting.remove(&pid);
        let agg = SubAgg {
            cpu_sum: if cpu_has { Some(cpu_val) } else { None },
            mem_sum: mem_val,
            desc_count: desc,
        };
        memo.insert(pid, agg);
        agg
    }

    let mut memo: HashMap<u32, SubAgg> = HashMap::with_capacity(visible.len());
    let mut visiting: HashSet<u32> = HashSet::new();
    for &pid in &visible {
        let _ = compute_agg(pid, &by_pid, &children, &mut memo, &mut visiting);
    }

    let sort_pids = |list: &mut Vec<u32>| {
        list.sort_by(|&a, &b| {
            let aa = memo[&a];
            let ab = memo[&b];
            match sort {
                TaskSort::Cpu => ab
                    .cpu_sum
                    .unwrap_or(-1.0)
                    .partial_cmp(&aa.cpu_sum.unwrap_or(-1.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| ab.mem_sum.partial_cmp(&aa.mem_sum).unwrap_or(std::cmp::Ordering::Equal))
                    .then_with(|| a.cmp(&b)),
                TaskSort::Mem => ab
                    .mem_sum
                    .partial_cmp(&aa.mem_sum)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.cmp(&b)),
                TaskSort::Pid => a.cmp(&b),
            }
        });
    };

    sort_pids(&mut roots);
    for ch in children.values_mut() {
        sort_pids(ch);
    }

    let mut out = Vec::with_capacity(visible.len());
    let mut emitted = HashSet::new();

    #[allow(clippy::too_many_arguments)]
    fn flatten(
        pid: u32,
        depth: usize,
        is_last: bool,
        continuations: &mut Vec<bool>,
        by_pid: &HashMap<u32, &ProcEntry>,
        children: &HashMap<u32, Vec<u32>>,
        memo: &HashMap<u32, SubAgg>,
        expanded: &HashSet<u32>,
        auto_expand: &HashSet<u32>,
        emitted: &mut HashSet<u32>,
        out: &mut Vec<TreeRow>,
    ) {
        if !emitted.insert(pid) {
            return;
        }
        let e = by_pid[&pid];
        let agg = memo[&pid];
        let kids: Vec<u32> = children
            .get(&pid)
            .map(|k| k.iter().copied().filter(|cp| !emitted.contains(cp)).collect())
            .unwrap_or_default();
        let has_children = !kids.is_empty();
        let is_expanded = has_children && (expanded.contains(&pid) || auto_expand.contains(&pid));

        let (disp_cpu, disp_mem) = if has_children && !is_expanded {
            (agg.cpu_sum, agg.mem_sum)
        } else {
            (e.cpu_pct, e.mem_mb)
        };

        out.push(TreeRow {
            pid: e.pid,
            ppid: e.ppid,
            user: e.user.clone(),
            name: e.name.clone(),
            depth,
            has_children,
            is_expanded,
            child_count: agg.desc_count,
            own_cpu_pct: e.cpu_pct,
            cpu_pct: disp_cpu,
            own_mem_mb: e.mem_mb,
            mem_mb: disp_mem,
            is_last_sibling: is_last,
            ancestor_continuations: continuations.clone(),
        });

        if is_expanded {
            if depth > 0 {
                continuations.push(!is_last);
            }
            for (i, &cpid) in kids.iter().enumerate() {
                flatten(
                    cpid,
                    depth + 1,
                    i + 1 == kids.len(),
                    continuations,
                    by_pid,
                    children,
                    memo,
                    expanded,
                    auto_expand,
                    emitted,
                    out,
                );
            }
            if depth > 0 {
                continuations.pop();
            }
        }
    }

    let mut continuations = Vec::new();
    for (i, &rpid) in roots.iter().enumerate() {
        flatten(
            rpid,
            0,
            i + 1 == roots.len(),
            &mut continuations,
            &by_pid,
            &children,
            &memo,
            expanded,
            &auto_expand,
            &mut emitted,
            &mut out,
        );
    }
    out
}
