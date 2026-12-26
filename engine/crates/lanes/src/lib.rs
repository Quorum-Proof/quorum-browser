//! Picks a browser engine per job, checks the result, and tries the next one when it falls short.
//! Engines are rows in a config file, so a better one next week is one new row.

use anvil_types::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub mod config;
pub mod history;
pub mod judge;
pub mod png_check;
pub mod rerank;
pub mod runner;
pub mod url_check;

pub use config::{load_lanes, parse_lanes};
pub use history::{History, HistoryPolicy, HostLaneStats};
pub use judge::{extract_visible_text, judge_output};
pub use rerank::{apply_ranks, compute_ranks, parse_race_jsonl, rerank_toml, LaneScore, RaceRow};

/// Default per-attempt output cap (16 MiB) for stdout and `{out}` files.
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
/// Default timeout when `Job::timeout_ms` is 0.
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Want { Html, Text, Markdown, Screenshot }

impl Want {
    pub fn as_str(self) -> &'static str {
        match self {
            Want::Html => "html",
            Want::Text => "text",
            Want::Markdown => "markdown",
            Want::Screenshot => "screenshot",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Want::Html => "html",
            Want::Text => "txt",
            Want::Markdown => "md",
            Want::Screenshot => "png",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job { pub url: String, pub want: Want, pub must_contain: Vec<String>, pub timeout_ms: u64 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Lane { pub name: String, /** argv; {url}, {out}, {want} are filled in, never through a shell */ pub command: Vec<String>, pub wants: Vec<Want>, pub enabled: bool, pub trusted_with_logins: bool, /** lower is tried first; learned from results */ pub rank: f64 }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum Verdict { Good, Thin(String), Blocked(String), Failed(String) }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attempt { pub lane: String, pub verdict: Verdict, pub ms: u64, pub peak_mb: f64 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Outcome { pub ok: bool, pub lane: Option<String>, pub attempts: Vec<Attempt>, #[serde(skip)] pub body: Vec<u8> }

/// Extra controls kept outside `Job` so the original public struct contract stays intact.
#[derive(Debug, Clone)]
pub struct RunOptions {
    /// When true, only lanes with `trusted_with_logins == true` may run.
    pub with_logins: bool,
    /// Local JSON file storing host+lane results. `None` uses the default path when available.
    pub history_path: Option<PathBuf>,
    /// Disable reading and writing the history file entirely.
    pub disable_history: bool,
    /// Policy controlling when failing lanes are skipped and retried.
    pub history_policy: HistoryPolicy,
    /// Maximum bytes accepted from stdout or `{out}` before killing the lane process group.
    pub max_output_bytes: usize,
    /// Override current Unix timestamp (seconds) for deterministic testing.
    pub now_unix_secs: Option<u64>,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            with_logins: false,
            history_path: None,
            disable_history: false,
            history_policy: HistoryPolicy::default(),
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
            now_unix_secs: None,
        }
    }
}

pub fn run(job: &Job, lanes: &[Lane]) -> Result<Outcome> {
    run_with_options(job, lanes, &RunOptions::default())
}

pub fn run_with_options(job: &Job, lanes: &[Lane], opts: &RunOptions) -> Result<Outcome> {
    let parsed_url = url_check::validate_url(&job.url)?;
    if job.want == Want::Screenshot && !job.must_contain.is_empty() {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "must_contain cannot be verified for screenshot jobs without OCR",
        ));
    }
    if opts.max_output_bytes == 0 {
        return Err(Error::new(ErrorKind::Other, "max_output_bytes must be > 0"));
    }

    let host_key = url_check::host_key(&parsed_url)?;
    let now = opts.now_unix_secs.unwrap_or_else(current_unix_secs);
    let timeout_ms = if job.timeout_ms == 0 { DEFAULT_TIMEOUT_MS } else { job.timeout_ms };

    let history_path = if opts.disable_history {
        None
    } else {
        opts.history_path.clone().or_else(history::default_history_path)
    };
    let (mut hist, history_writable) = match history_path.as_deref() {
        Some(path) => match history::load_history(path) {
            Ok(h) => (h, true),
            Err(e) => {
                eprintln!("anvil-lanes: failed to load history {}: {}", path.display(), e);
                (History::default(), false)
            }
        },
        None => (History::default(), false),
    };

    let mut eligible: Vec<&Lane> = lanes
        .iter()
        .filter(|lane| lane.enabled)
        .filter(|lane| lane.wants.contains(&job.want))
        .filter(|lane| !opts.with_logins || lane.trusted_with_logins)
        .collect();

    if eligible.is_empty() {
        let msg = if opts.with_logins {
            format!("no enabled login-trusted lane supports {}", job.want.as_str())
        } else {
            format!("no enabled lane supports {}", job.want.as_str())
        };
        return Err(Error::new(ErrorKind::NotFound, msg));
    }

    eligible.sort_by(|a, b| {
        rank_cmp(a.rank, b.rank).then_with(|| a.name.cmp(&b.name))
    });

    let mut attempts = Vec::new();
    let mut skipped_by_history = 0usize;

    for lane in eligible {
        if history_path.is_some()
            && hist.should_skip(&host_key, &lane.name, now, &opts.history_policy)
        {
            skipped_by_history += 1;
            continue;
        }

        let exec = runner::execute_lane(lane, &parsed_url, job.want, timeout_ms, opts.max_output_bytes);
        let verdict = match &exec.failure {
            Some(reason) => Verdict::Failed(reason.clone()),
            None => judge::judge_output(job, &exec.output),
        };

        let attempt = Attempt {
            lane: lane.name.clone(),
            verdict: verdict.clone(),
            ms: exec.ms,
            peak_mb: exec.peak_mb,
        };
        attempts.push(attempt);

        hist.record(&host_key, &lane.name, &verdict, now);
        if history_writable {
            if let Some(path) = history_path.as_deref() {
                if let Err(e) = history::save_history(path, &hist) {
                    eprintln!("anvil-lanes: failed to save history {}: {}", path.display(), e);
                }
            }
        }

        match verdict {
            Verdict::Good => {
                return Ok(Outcome {
                    ok: true,
                    lane: Some(lane.name.clone()),
                    attempts,
                    body: exec.output,
                });
            }
            Verdict::Blocked(_) => {
                // Stop immediately on bot walls or captchas; never try to get around them.
                return Ok(Outcome {
                    ok: false,
                    lane: None,
                    attempts,
                    body: exec.output,
                });
            }
            Verdict::Thin(_) | Verdict::Failed(_) => {}
        }
    }

    if attempts.is_empty() && skipped_by_history > 0 {
        return Err(Error::new(
            ErrorKind::Other,
            format!(
                "all {skipped_by_history} eligible lane(s) are in failure cooldown for host {host_key}"
            ),
        ));
    }

    Ok(Outcome {
        ok: false,
        lane: None,
        attempts,
        body: Vec::new(),
    })
}

fn rank_cmp(a: f64, b: f64) -> std::cmp::Ordering {
    match (a.is_finite(), b.is_finite()) {
        (true, true) => a.total_cmp(&b),
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (false, false) => std::cmp::Ordering::Equal,
    }
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
