//! One JSON report per circuit variant, written to `circuits/docs/bench/<variant>.json`.
//!
//! Every number in a report is measured by the variant's own `report` binary on
//! the machine named in the report. A field a variant cannot measure yet is
//! `None` and renders as `n/a` with the reason in `notes`; nothing is estimated.

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};

/// Environment variable a report binary reads to run one phase in a child
/// process, so that phase's peak RSS is not mixed with keygen or other phases.
pub const PHASE_ENV: &str = "SEZS_BENCH_PHASE";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Report {
    /// Crate directory under `circuits/`.
    pub variant: String,
    /// `baseline`, `built`, `prototype` or `specced-only`.
    pub status: String,
    /// Proof system and library, with the pinned revision.
    pub system: String,
    /// What one proof (or one PCD step) proves.
    pub statement: String,
    /// Hash used for the tree and the nullifier.
    pub hash: String,
    /// Tree depth / capacity the measured proof opens.
    pub capacity: String,
    /// Circuit size in the system's own unit (rows, gates, rank).
    pub size: String,
    /// One-time setup: params + keys (Halo2) or application registry (Ragu).
    pub setup_ms: Option<f64>,
    /// Median prove time over `samples`, all threads.
    pub prove_ms: Option<f64>,
    /// Median prove time with one thread, where the library honours it.
    pub prove_1t_ms: Option<f64>,
    /// Median verify time over `samples`.
    pub verify_ms: Option<f64>,
    /// Serialized proof bytes as a verifier receives them.
    pub proof_bytes: Option<usize>,
    /// Peak resident set of a child process that only proves (after setup).
    pub prove_peak_rss_mb: Option<f64>,
    pub samples: usize,
    pub threads: usize,
    pub machine: String,
    pub measured_at: String,
    pub notes: Vec<String>,
    /// Variant-specific measured values (e.g. per-step PCD timings).
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Report {
    pub fn new(variant: &str, status: &str) -> Self {
        Self {
            variant: variant.into(),
            status: status.into(),
            threads: threads(),
            machine: machine(),
            measured_at: now_utc(),
            ..Default::default()
        }
    }

    pub fn extra(&mut self, k: &str, v: impl Serialize) {
        self.extra.insert(k.into(), serde_json::to_value(v).expect("json"));
    }

    /// Write `circuits/docs/bench/<variant>.json` and print it.
    pub fn write(&self) -> PathBuf {
        let path = bench_dir().join(format!("{}.json", self.variant));
        std::fs::create_dir_all(path.parent().unwrap()).expect("bench dir");
        let json = serde_json::to_string_pretty(self).expect("json");
        std::fs::write(&path, format!("{json}\n")).expect("write report");
        println!("{json}\nwrote {}", path.display());
        path
    }
}

/// `circuits/docs/bench`.
pub fn bench_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../docs/bench")
}

/// `circuits/docs`.
pub fn docs_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../docs")
}

pub fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 1e6).round() / 1e3
}

/// Run `f` `n` times and return the median wall time in milliseconds.
pub fn median_ms<T>(n: usize, mut f: impl FnMut() -> T) -> (f64, T) {
    assert!(n > 0);
    let mut times = Vec::with_capacity(n);
    let mut last = None;
    for _ in 0..n {
        let t = Instant::now();
        let out = f();
        times.push(t.elapsed());
        last = Some(out);
    }
    times.sort();
    (ms(times[n / 2]), last.unwrap())
}

/// Peak resident set size of this process, in MiB.
pub fn peak_rss_mb() -> f64 {
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    let raw = ru.ru_maxrss as f64;
    // macOS reports bytes, Linux reports KiB.
    let bytes = if cfg!(target_os = "macos") { raw } else { raw * 1024.0 };
    (bytes / (1024.0 * 1024.0) * 10.0).round() / 10.0
}

/// The phase this process was asked to run, if it is a child.
pub fn child_phase() -> Option<String> {
    std::env::var(PHASE_ENV).ok()
}

/// Print the line a parent reads back from [`run_child`].
pub fn child_done(value_ms: f64) {
    println!("SEZS_BENCH_CHILD rss_mb={} ms={}", peak_rss_mb(), value_ms);
}

/// Re-run the current binary with `PHASE_ENV=phase` (plus `envs`) and read
/// back `(peak_rss_mb, ms)` from its last line.
pub fn run_child(phase: &str, envs: &[(&str, &str)]) -> Option<(f64, f64)> {
    let exe = std::env::current_exe().ok()?;
    let mut cmd = Command::new(exe);
    cmd.env(PHASE_ENV, phase);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        eprintln!("child phase {phase} failed: {}", String::from_utf8_lossy(&out.stderr));
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().rev().find(|l| l.starts_with("SEZS_BENCH_CHILD"))?;
    let mut rss = None;
    let mut msv = None;
    for kv in line.split_whitespace().skip(1) {
        if let Some(v) = kv.strip_prefix("rss_mb=") {
            rss = v.parse().ok();
        }
        if let Some(v) = kv.strip_prefix("ms=") {
            msv = v.parse().ok();
        }
    }
    Some((rss?, msv?))
}

pub fn threads() -> usize {
    std::env::var("RAYON_NUM_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1))
}

fn sh(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn machine() -> String {
    let cpu = sh("sysctl", &["-n", "machdep.cpu.brand_string"])
        .or_else(|| {
            std::fs::read_to_string("/proc/cpuinfo").ok().and_then(|s| {
                s.lines().find(|l| l.starts_with("model name")).map(|l| l.split(':').nth(1).unwrap_or("").trim().to_string())
            })
        })
        .unwrap_or_else(|| "unknown cpu".into());
    let os = sh("uname", &["-sm"]).unwrap_or_default();
    format!("{cpu}, {} threads, {os}", std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1))
}

pub fn now_utc() -> String {
    sh("date", &["-u", "+%Y-%m-%dT%H:%M:%SZ"]).unwrap_or_default()
}

pub fn load_all() -> Vec<Report> {
    let mut v: Vec<Report> = std::fs::read_dir(bench_dir())
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok())
                .collect()
        })
        .unwrap_or_default();
    // Baseline first, then by name.
    v.sort_by_key(|r| (r.status != "baseline", r.variant.clone()));
    v
}
