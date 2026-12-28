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
pub struct RaplEnergySample {
    pub energy_uj: u64,
    pub max_energy_uj: u64,
    pub time_secs: f64,
}

/// Multi-domain Linux RAPL reading captured on a single monotonic timestamp.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RaplBundle {
    pub pkg: RaplEnergySample,
    pub dram: Option<RaplEnergySample>,
    pub psys: Option<RaplEnergySample>,
}

/// Computes the best real power reading from two Linux RAPL bundles.
/// - Uses `psys` (full platform rail) only when it is readable AND `>= package-0`
///   (guards against IdeaPad/Kaby Lake-R EC quirks where `psys < package-0`).
/// - Otherwise sums `package-0 + dram` when DRAM is readable, reporting `"CPU+DRAM"`.
/// - Otherwise reports `package-0` alone as `"RAPL"`.
/// Returns `(watts, source, detail_breakdown)`.
pub fn compute_rapl_bundle_power(
    prev: &RaplBundle,
    cur: &RaplBundle,
) -> Option<(f32, String, String)> {
    let pkg_w = compute_rapl_watts(prev.pkg, cur.pkg)?;
    let dram_w = match (prev.dram, cur.dram) {
        (Some(p), Some(c)) => compute_rapl_watts(p, c),
        _ => None,
    };
    let psys_w = match (prev.psys, cur.psys) {
        (Some(p), Some(c)) => compute_rapl_watts(p, c),
        _ => None,
    };

    if let Some(sw) = psys_w
        && sw >= pkg_w
        && sw > 0.1
    {
        let detail = if let Some(dw) = dram_w {
            format!("CPU {pkg_w:.1} · RAM {dw:.1}")
        } else {
            format!("CPU {pkg_w:.1}")
        };
        return Some((sw, "System".to_string(), detail));
    }

    if let Some(dw) = dram_w {
        let total = (pkg_w + dw).clamp(0.0, 500.0);
        return Some((
            total,
            "CPU+DRAM".to_string(),
            format!("CPU {pkg_w:.1} · RAM {dw:.1}"),
        ));
    }

    Some((pkg_w, "RAPL".to_string(), String::new()))
}

/// Computes package power in Watts from two Linux RAPL energy counter readings,
/// handling counter wraparound via `max_energy_uj`.
pub fn compute_rapl_watts(prev: RaplEnergySample, cur: RaplEnergySample) -> Option<f32> {
    let dt = cur.time_secs - prev.time_secs;
    if !dt.is_finite() || dt <= 0.005 {
        return None;
    }
    let delta_uj = if cur.energy_uj >= prev.energy_uj {
        cur.energy_uj - prev.energy_uj
    } else if prev.max_energy_uj > prev.energy_uj {
        (prev.max_energy_uj - prev.energy_uj).saturating_add(cur.energy_uj)
    } else {
        return None;
    };
    let watts = (delta_uj as f64 / 1_000_000.0) / dt;
    if !watts.is_finite() || !(0.0..=500.0).contains(&watts) {
        return None;
    }
    Some(watts as f32)
}

/// Picks a clean, stable Y-axis ceiling in Watts covering both the observed peak and optional PL1 limit.
pub fn tdp_y_axis_max(peak_watts: f32, limit_watts: Option<f32>) -> f32 {
    let mut target = peak_watts.max(0.0) * 1.15;
    if let Some(lim) = limit_watts
        && lim.is_finite()
        && lim > 0.0
    {
        target = target.max(lim * 1.1);
    }
    for cap in [
        15.0_f32, 25.0, 35.0, 45.0, 65.0, 85.0, 100.0, 125.0, 150.0, 200.0, 250.0, 300.0, 400.0,
        500.0,
    ] {
        if target <= cap {
            return cap;
        }
    }
    500.0
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsageSample {
    pub time_secs: f64,
    pub cpu_pct: f32,
    pub ram_pct: f32,
    pub tdp_watts: Option<f32>,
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
        self.push_with_tdp(time_secs, cpu_pct, ram_pct, None);
    }

    pub fn push_with_tdp(
        &mut self,
        time_secs: f64,
        cpu_pct: f32,
        ram_pct: f32,
        tdp_watts: Option<f32>,
    ) {
        if let Some(last) = self.samples.back()
            && time_secs + 0.0001 < last.time_secs
        {
            self.samples.clear();
        }
        let sample = UsageSample {
            time_secs,
            cpu_pct: cpu_pct.clamp(0.0, 100.0),
            ram_pct: ram_pct.clamp(0.0, 100.0),
            tdp_watts: tdp_watts.filter(|w| w.is_finite() && *w >= 0.0).map(|w| w.min(500.0)),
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

    /// Returns `(x_norm, tdp_watts)` for samples with a power reading inside the rolling window.
    pub fn tdp_points(&self, now_secs: f64) -> Vec<(f32, f32)> {
        let start = now_secs - self.window_secs;
        self.samples
            .iter()
            .filter_map(|s| {
                let w = s.tdp_watts?;
                let x = ((s.time_secs - start) / self.window_secs).clamp(0.0, 1.0) as f32;
                Some((x, w))
            })
            .collect()
    }

    pub fn latest_tdp(&self) -> Option<f32> {
        self.samples.iter().rev().find_map(|s| s.tdp_watts)
    }

    pub fn peak_tdp(&self) -> f32 {
        self.samples
            .iter()
            .filter_map(|s| s.tdp_watts)
            .fold(0.0_f32, f32::max)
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
    pub tdp_watts: Option<f32>,
    pub tdp_limit_watts: Option<f32>,
    pub tdp_source: String,
    pub tdp_detail: String,
    pub tdp_unavailable_reason: Option<String>,
    pub rapl_sample: Option<RaplEnergySample>,
    pub rapl_bundle: Option<RaplBundle>,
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

/// Shell snippet appended to remote telemetry calls only when TDP Monitor is enabled.
/// Priority: readable Intel/AMD RAPL (package-0 + optional dram & psys) -> hwmon -> battery.
const REMOTE_TDP_SNIPPET: &str = r#"
PL1=""
for f in /sys/class/powercap/intel-rapl:0/constraint_0_power_limit_uw /sys/class/powercap/intel-rapl/intel-rapl:0/constraint_0_power_limit_uw; do
  if [ -r "$f" ]; then PL1=$(cat "$f" 2>/dev/null); break; fi
done
TDP_DONE=0
for d in /sys/class/powercap/intel-rapl:0 /sys/class/powercap/intel-rapl/intel-rapl:0 /sys/class/powercap/*; do
  if [ -e "$d/energy_uj" ] && [ -r "$d/energy_uj" ]; then
    EUJ=$(cat "$d/energy_uj" 2>/dev/null)
    MUJ=$(cat "$d/max_energy_range_uj" 2>/dev/null || echo 0)
    TS=$(awk '{print $1}' /proc/uptime 2>/dev/null || echo 0)
    DEUJ=""; DMUJ=""; PEUJ=""; PMUJ=""
    for dd in /sys/class/powercap/intel-rapl:0:*; do
      if [ -r "$dd/name" ] && [ "$(cat "$dd/name" 2>/dev/null)" = "dram" ] && [ -r "$dd/energy_uj" ]; then
        DEUJ=$(cat "$dd/energy_uj" 2>/dev/null)
        DMUJ=$(cat "$dd/max_energy_range_uj" 2>/dev/null || echo 0)
        break
      fi
    done
    for pd in /sys/class/powercap/intel-rapl:*; do
      if [ -r "$pd/name" ] && [ "$(cat "$pd/name" 2>/dev/null)" = "psys" ] && [ -r "$pd/energy_uj" ]; then
        PEUJ=$(cat "$pd/energy_uj" 2>/dev/null)
        PMUJ=$(cat "$pd/max_energy_range_uj" 2>/dev/null || echo 0)
        break
      fi
    done
    if [ -n "$EUJ" ]; then echo "__TDP__|rapl|${EUJ}|${MUJ:-0}|${PL1:-0}|${TS:-0}|${DEUJ}|${DMUJ:-0}|${PEUJ}|${PMUJ:-0}"; TDP_DONE=1; break; fi
  fi
done
if [ "$TDP_DONE" -eq 0 ]; then
  for p in /sys/class/hwmon/hwmon*/power1_input; do
    if [ -r "$p" ]; then
      PW=$(cat "$p" 2>/dev/null)
      if [ -n "$PW" ] && [ "$PW" -gt 0 ] 2>/dev/null; then echo "__TDP__|hwmon|${PW}|${PL1:-0}"; TDP_DONE=1; break; fi
    fi
  done
fi
if [ "$TDP_DONE" -eq 0 ]; then
  for b in /sys/class/power_supply/BAT*; do
    if [ -r "$b/power_now" ]; then
      PW=$(cat "$b/power_now" 2>/dev/null)
      if [ -n "$PW" ] && [ "$PW" -gt 0 ] 2>/dev/null; then echo "__TDP__|battery|${PW}|${PL1:-0}"; TDP_DONE=1; break; fi
    elif [ -r "$b/current_now" ] && [ -r "$b/voltage_now" ]; then
      CN=$(cat "$b/current_now" 2>/dev/null)
      VN=$(cat "$b/voltage_now" 2>/dev/null)
      if [ -n "$CN" ] && [ -n "$VN" ] && [ "$CN" -gt 0 ] 2>/dev/null; then
        PW=$(awk -v c="$CN" -v v="$VN" 'BEGIN{printf "%.0f", (c*v)/1000000}')
        echo "__TDP__|battery|${PW}|${PL1:-0}"; TDP_DONE=1; break
      fi
    fi
  done
fi
if [ "$TDP_DONE" -eq 0 ]; then
  if [ -e /sys/class/powercap/intel-rapl:0/energy_uj ] || [ -e /sys/class/powercap/intel-rapl/intel-rapl:0/energy_uj ]; then
    echo "__TDP__|blocked|rapl-permission|${PL1:-0}"
  else
    echo "__TDP__|none||${PL1:-0}"
  fi
fi"#;

pub fn fetch_remote_metrics_via(
    conn: &ConnectionConfig,
    prev_stat: Option<CpuStatSample>,
    session: Option<&SshSession>,
) -> TaskSnapshot {
    fetch_remote_metrics_with_options(conn, prev_stat, None, false, session)
}

pub fn fetch_remote_metrics_with_options(
    conn: &ConnectionConfig,
    prev_stat: Option<CpuStatSample>,
    prev_rapl: Option<RaplEnergySample>,
    include_tdp: bool,
    session: Option<&SshSession>,
) -> TaskSnapshot {
    let base = r#"MEM=$(free -m 2>/dev/null | awk '/^Mem:/{print $3 "/" $2}')
LOAD=$(awk '{print $1}' /proc/loadavg 2>/dev/null || echo "-")
CORES=$(nproc 2>/dev/null || echo "1")
echo "__SYS__|${MEM:-0/0}|${LOAD}|${CORES:-1}"
head -n 1 /proc/stat 2>/dev/null | sed 's/^/__STAT__|/'"#;
    let script = if include_tdp {
        format!("{base}{REMOTE_TDP_SNIPPET}")
    } else {
        base.to_string()
    };

    let res = match session {
        Some(s) => s.exec(conn, &script),
        None => run_ssh(conn, &script),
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
    if let (Some(prev_r), Some(cur_r)) = (prev_rapl, snap.rapl_sample) {
        snap.tdp_watts = compute_rapl_watts(prev_r, cur_r);
    }
    snap
}

pub fn fetch_remote_metrics_with_bundle(
    conn: &ConnectionConfig,
    prev_stat: Option<CpuStatSample>,
    prev_bundle: Option<&RaplBundle>,
    include_tdp: bool,
    session: Option<&SshSession>,
) -> TaskSnapshot {
    let mut snap = fetch_remote_metrics_with_options(
        conn,
        prev_stat,
        prev_bundle.map(|b| b.pkg),
        include_tdp,
        session,
    );
    if let (Some(pb), Some(cb)) = (prev_bundle, snap.rapl_bundle.as_ref())
        && let Some((w, src, detail)) = compute_rapl_bundle_power(pb, cb)
    {
        snap.tdp_watts = Some(w);
        snap.tdp_source = src;
        snap.tdp_detail = detail;
    }
    snap
}

pub fn fetch_remote_tasks_with_deltas(
    conn: &ConnectionConfig,
    prev_stat: Option<CpuStatSample>,
    prev_ticks: Option<&HashMap<u32, u64>>,
    session: Option<&SshSession>,
) -> TaskSnapshot {
    fetch_remote_tasks_with_options(conn, prev_stat, prev_ticks, None, false, session)
}

pub fn fetch_remote_tasks_with_options(
    conn: &ConnectionConfig,
    prev_stat: Option<CpuStatSample>,
    prev_ticks: Option<&HashMap<u32, u64>>,
    prev_rapl: Option<RaplEnergySample>,
    include_tdp: bool,
    session: Option<&SshSession>,
) -> TaskSnapshot {
    let base = r#"MEM=$(free -m 2>/dev/null | awk '/^Mem:/{print $3 "/" $2}')
LOAD=$(awk '{print $1}' /proc/loadavg 2>/dev/null || echo "-")
CORES=$(nproc 2>/dev/null || echo "1")
echo "__SYS__|${MEM:-0/0}|${LOAD}|${CORES:-1}"
head -n 1 /proc/stat 2>/dev/null | sed 's/^/__STAT__|/'
awk '{p=$0; off=0; while((i=index(p,") "))>0){off+=i+1; p=substr(p,i+2)}; split($0,hd," "); split(substr($0,off+1),b," "); if(hd[1]+0>0) print "__PT__|"hd[1]"|"b[12]+b[13]}' /proc/[0-9]*/stat 2>/dev/null
ps -eo pid,ppid,user,%cpu,%mem,rss,comm --no-headers"#;
    let script = if include_tdp {
        format!("{base}{REMOTE_TDP_SNIPPET}")
    } else {
        base.to_string()
    };

    let res = match session {
        Some(s) => s.exec(conn, &script),
        None => run_ssh(conn, &script),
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
    if let (Some(prev_r), Some(cur_r)) = (prev_rapl, snap.rapl_sample) {
        snap.tdp_watts = compute_rapl_watts(prev_r, cur_r);
    }
    apply_proc_cpu_deltas(&mut snap, prev_stat, prev_ticks);
    snap
}

pub fn fetch_remote_tasks_with_bundle(
    conn: &ConnectionConfig,
    prev_stat: Option<CpuStatSample>,
    prev_ticks: Option<&HashMap<u32, u64>>,
    prev_bundle: Option<&RaplBundle>,
    include_tdp: bool,
    session: Option<&SshSession>,
) -> TaskSnapshot {
    let mut snap = fetch_remote_tasks_with_options(
        conn,
        prev_stat,
        prev_ticks,
        prev_bundle.map(|b| b.pkg),
        include_tdp,
        session,
    );
    if let (Some(pb), Some(cb)) = (prev_bundle, snap.rapl_bundle.as_ref())
        && let Some((w, src, detail)) = compute_rapl_bundle_power(pb, cb)
    {
        snap.tdp_watts = Some(w);
        snap.tdp_source = src;
        snap.tdp_detail = detail;
    }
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
        if let Some(rest) = trimmed.strip_prefix("__TDP__|") {
            let mut parts = rest.split('|');
            let kind = parts.next().unwrap_or("");
            match kind {
                "rapl" => {
                    let energy_uj = parts.next().and_then(|v| v.parse::<u64>().ok());
                    let max_energy_uj = parts.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                    let pl1_uw = parts.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                    let ts = parts.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
                    let dram_e = parts.next().and_then(|v| v.parse::<u64>().ok());
                    let dram_max = parts.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                    let psys_e = parts.next().and_then(|v| v.parse::<u64>().ok());
                    let psys_max = parts.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                    if pl1_uw > 0 {
                        snap.tdp_limit_watts = Some(pl1_uw as f32 / 1_000_000.0);
                    }
                    if let Some(euj) = energy_uj
                        && ts > 0.0
                    {
                        let pkg = RaplEnergySample {
                            energy_uj: euj,
                            max_energy_uj,
                            time_secs: ts,
                        };
                        let dram = dram_e.map(|e| RaplEnergySample {
                            energy_uj: e,
                            max_energy_uj: dram_max,
                            time_secs: ts,
                        });
                        let psys = psys_e.map(|e| RaplEnergySample {
                            energy_uj: e,
                            max_energy_uj: psys_max,
                            time_secs: ts,
                        });
                        snap.rapl_sample = Some(pkg);
                        snap.rapl_bundle = Some(RaplBundle { pkg, dram, psys });
                        snap.tdp_source = "RAPL".to_string();
                        snap.tdp_unavailable_reason = None;
                    }
                }
                "hwmon" | "battery" => {
                    let power_uw = parts.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                    let pl1_uw = parts.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                    if pl1_uw > 0 {
                        snap.tdp_limit_watts = Some(pl1_uw as f32 / 1_000_000.0);
                    }
                    if power_uw > 0 {
                        let w = (power_uw as f32 / 1_000_000.0).clamp(0.0, 500.0);
                        snap.tdp_watts = Some(w);
                        snap.tdp_source = if kind == "hwmon" { "hwmon" } else { "Battery" }.to_string();
                        snap.tdp_unavailable_reason = None;
                    }
                }
                "blocked" => {
                    let reason = parts.next().unwrap_or("rapl-permission");
                    let pl1_uw = parts.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                    if pl1_uw > 0 {
                        snap.tdp_limit_watts = Some(pl1_uw as f32 / 1_000_000.0);
                    }
                    snap.tdp_source = "RAPL".to_string();
                    snap.tdp_unavailable_reason = Some(reason.to_string());
                }
                _ => {
                    let _ = parts.next();
                    let pl1_uw = parts.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                    if pl1_uw > 0 {
                        snap.tdp_limit_watts = Some(pl1_uw as f32 / 1_000_000.0);
                    }
                    snap.tdp_unavailable_reason = Some("no-sensor".to_string());
                }
            }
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

/// Zero-dependency native Windows PDH reader for `\Energy Meter(RAPL_Package0_PKG)\Power`
/// (with fallbacks to `\Energy Meter(_Total)\Power` and `\Power Meter(_Total)\Power`).
#[cfg(windows)]
struct WinPdhPowerMeter {
    query: isize,
    counter: isize,
    source: &'static str,
    primed: bool,
}

#[cfg(windows)]
#[repr(C)]
struct PdhFmtCounterValue {
    status: u32,
    _pad: u32,
    double_value: f64,
}

#[cfg(windows)]
#[link(name = "pdh")]
unsafe extern "system" {
    fn PdhOpenQueryW(data_source: *const u16, user_data: usize, query: *mut isize) -> u32;
    fn PdhAddEnglishCounterW(
        query: isize,
        counter_path: *const u16,
        user_data: usize,
        counter: *mut isize,
    ) -> u32;
    fn PdhCollectQueryData(query: isize) -> u32;
    fn PdhGetFormattedCounterValue(
        counter: isize,
        format: u32,
        counter_type: *mut u32,
        value: *mut PdhFmtCounterValue,
    ) -> u32;
    fn PdhCloseQuery(query: isize) -> u32;
}

#[cfg(windows)]
impl WinPdhPowerMeter {
    fn open() -> Option<Self> {
        let mut query: isize = 0;
        if unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut query) } != 0 || query == 0 {
            return None;
        }
        for (path, source) in [
            ("\\Energy Meter(RAPL_Package0_PKG)\\Power", "RAPL"),
            ("\\Energy Meter(_Total)\\Power", "Energy Meter"),
            ("\\Power Meter(_Total)\\Power", "Power Meter"),
        ] {
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            let mut counter: isize = 0;
            if unsafe { PdhAddEnglishCounterW(query, wide.as_ptr(), 0, &mut counter) } == 0
                && counter != 0
            {
                let mut meter = Self {
                    query,
                    counter,
                    source,
                    primed: false,
                };
                // Prime baseline sample so the next call returns a live wattage immediately
                let _ = meter.sample_watts();
                return Some(meter);
            }
        }
        unsafe {
            let _ = PdhCloseQuery(query);
        }
        None
    }

    fn sample_watts(&mut self) -> Option<f32> {
        const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        let mut val = PdhFmtCounterValue {
            status: 0,
            _pad: 0,
            double_value: 0.0,
        };
        let mut ctype: u32 = 0;
        let rc = unsafe {
            PdhGetFormattedCounterValue(self.counter, PDH_FMT_DOUBLE, &mut ctype, &mut val)
        };
        let was_primed = self.primed;
        self.primed = true;
        if !was_primed || rc != 0 || (val.status != 0 && val.status != 1) {
            return None;
        }
        // Windows Energy/Power Meter counters report milliwatts
        let watts = val.double_value / 1000.0;
        if !watts.is_finite() || !(0.0..=500.0).contains(&watts) {
            return None;
        }
        Some(watts as f32)
    }
}

#[cfg(windows)]
impl Drop for WinPdhPowerMeter {
    fn drop(&mut self) {
        if self.query != 0 {
            unsafe {
                let _ = PdhCloseQuery(self.query);
            }
        }
    }
}

#[cfg(windows)]
#[repr(C)]
struct SystemBatteryState {
    ac_on_line: u8,
    battery_present: u8,
    charging: u8,
    discharging: u8,
    spare1: [u8; 3],
    tag: u8,
    max_capacity: u32,
    remaining_capacity: u32,
    rate: i32,
    estimated_time: u32,
    default_alert1: u32,
    default_alert2: u32,
}

#[cfg(windows)]
#[link(name = "powrprof")]
unsafe extern "system" {
    fn CallNtPowerInformation(
        information_level: u32,
        input_buffer: *const std::ffi::c_void,
        input_buffer_length: u32,
        output_buffer: *mut std::ffi::c_void,
        output_buffer_length: u32,
    ) -> i32;
}

/// Returns true whole-system discharge power in Watts when unplugged on battery.
#[cfg(windows)]
fn query_local_battery_discharge_watts() -> Option<f32> {
    const SYSTEM_BATTERY_STATE_LEVEL: u32 = 5;
    let mut st = SystemBatteryState {
        ac_on_line: 1,
        battery_present: 0,
        charging: 0,
        discharging: 0,
        spare1: [0; 3],
        tag: 0,
        max_capacity: 0,
        remaining_capacity: 0,
        rate: 0,
        estimated_time: 0,
        default_alert1: 0,
        default_alert2: 0,
    };
    let status = unsafe {
        CallNtPowerInformation(
            SYSTEM_BATTERY_STATE_LEVEL,
            std::ptr::null(),
            0,
            (&mut st as *mut SystemBatteryState).cast(),
            std::mem::size_of::<SystemBatteryState>() as u32,
        )
    };
    if status != 0 || st.ac_on_line != 0 || st.battery_present == 0 || st.discharging == 0 {
        return None;
    }
    if st.rate == i32::MIN {
        return None;
    }
    let mw = (st.rate as i64).abs() as f64;
    let w = mw / 1000.0;
    if !w.is_finite() || !(0.5..=500.0).contains(&w) {
        return None;
    }
    Some(w as f32)
}

#[derive(Default)]
pub struct LocalSysTracker {
    prev_sys: Option<(u64, u64)>, // (total_100ns, idle_100ns)
    prev_procs: HashMap<u32, u64>, // pid -> (kernel+user)_100ns
    prev_wall: Option<std::time::Instant>,
    #[cfg(windows)]
    power_meter: Option<WinPdhPowerMeter>,
    #[cfg(windows)]
    power_probe_done: bool,
    #[cfg(windows)]
    has_nvidia_smi: Option<bool>,
    #[cfg(windows)]
    last_gpu_poll: Option<std::time::Instant>,
    #[cfg(windows)]
    cached_gpu_watts: Option<f32>,
}

impl LocalSysTracker {
    #[cfg(windows)]
    fn read_nvidia_gpu_watts(&mut self) -> Option<f32> {
        if self.has_nvidia_smi == Some(false) {
            return None;
        }
        let due = self
            .last_gpu_poll
            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(1));
        if !due {
            return self.cached_gpu_watts;
        }
        self.last_gpu_poll = Some(std::time::Instant::now());
        let out = hidden_cmd("nvidia-smi")
            .args(["--query-gpu=power.draw", "--format=csv,noheader,nounits"])
            .output();
        match out {
            Ok(o) if o.status.success() => {
                self.has_nvidia_smi = Some(true);
                let txt = String::from_utf8_lossy(&o.stdout);
                let sum: f32 = txt
                    .lines()
                    .filter_map(|l| l.trim().parse::<f32>().ok())
                    .filter(|w| w.is_finite() && (0.0..=500.0).contains(w))
                    .sum();
                let res = if sum > 0.0 || txt.lines().any(|l| l.trim().parse::<f32>().is_ok()) {
                    Some(sum)
                } else {
                    None
                };
                self.cached_gpu_watts = res;
                res
            }
            _ => {
                self.has_nvidia_smi = Some(false);
                self.cached_gpu_watts = None;
                None
            }
        }
    }

    fn read_local_tdp(
        &mut self,
        include_tdp: bool,
    ) -> (Option<f32>, String, String, Option<String>) {
        if !include_tdp {
            return (None, String::new(), String::new(), None);
        }
        #[cfg(windows)]
        {
            // When unplugged on battery, report true whole-system discharge power
            if let Some(bat_w) = query_local_battery_discharge_watts() {
                return (Some(bat_w), "Battery".to_string(), "Full system".to_string(), None);
            }
            if !self.power_probe_done {
                self.power_meter = WinPdhPowerMeter::open();
                self.power_probe_done = true;
            }
            let cpu_w = self.power_meter.as_mut().and_then(|m| m.sample_watts());
            let cpu_src = self
                .power_meter
                .as_ref()
                .map(|m| m.source)
                .unwrap_or("RAPL");
            let gpu_w = self.read_nvidia_gpu_watts();

            match (cpu_w, gpu_w) {
                (Some(c), Some(g)) => (
                    Some((c + g).clamp(0.0, 500.0)),
                    "CPU+GPU".to_string(),
                    format!("CPU {c:.1} · GPU {g:.1}"),
                    None,
                ),
                (Some(c), None) => (Some(c), cpu_src.to_string(), String::new(), None),
                (None, Some(g)) => (Some(g), "GPU".to_string(), String::new(), None),
                (None, None) => {
                    let reason = if self.power_meter.as_ref().is_some_and(|m| !m.primed) {
                        "sampling"
                    } else {
                        "no-sensor"
                    };
                    (None, String::new(), String::new(), Some(reason.to_string()))
                }
            }
        }
        #[cfg(not(windows))]
        {
            (None, String::new(), String::new(), Some("no-sensor".to_string()))
        }
    }

    pub fn sample_metrics_only(&mut self) -> TaskSnapshot {
        self.sample_metrics_only_with_tdp(false)
    }

    pub fn sample_metrics_only_with_tdp(&mut self, include_tdp: bool) -> TaskSnapshot {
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
        let (tdp_watts, tdp_source, tdp_detail, tdp_unavailable_reason) =
            self.read_local_tdp(include_tdp);

        TaskSnapshot {
            mem_total_mb: total_mb,
            mem_used_mb: used_mb,
            cpu_cores,
            cpu_stat: cur_sys.map(|(total, idle)| CpuStatSample { total, idle }),
            system_cpu_pct: sys_cpu_pct,
            load_avg: format!("{cpu_cores}c"),
            metrics_only: true,
            tdp_watts,
            tdp_source,
            tdp_detail,
            tdp_unavailable_reason,
            ..Default::default()
        }
    }

    pub fn sample_snapshot(&mut self) -> TaskSnapshot {
        self.sample_snapshot_with_tdp(false)
    }

    pub fn sample_snapshot_with_tdp(&mut self, include_tdp: bool) -> TaskSnapshot {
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
        let (tdp_watts, tdp_source, tdp_detail, tdp_unavailable_reason) =
            self.read_local_tdp(include_tdp);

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
        snap.tdp_watts = tdp_watts;
        snap.tdp_source = tdp_source;
        snap.tdp_detail = tdp_detail;
        snap.tdp_unavailable_reason = tdp_unavailable_reason;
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
