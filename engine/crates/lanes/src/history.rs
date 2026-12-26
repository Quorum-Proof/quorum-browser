//! Local JSON learning file tracking lane results per host.

use crate::Verdict;
use anvil_types::{Error, ErrorKind, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

const HISTORY_VERSION: u32 = 1;
const DEFAULT_FAIL_THRESHOLD: u32 = 3;
const DEFAULT_RETRY_AFTER_SECS: u64 = 7 * 24 * 60 * 60;

#[derive(Debug, Clone)]
pub struct HistoryPolicy {
    pub fail_threshold: u32,
    pub retry_after_secs: u64,
}

impl Default for HistoryPolicy {
    fn default() -> Self {
        Self {
            fail_threshold: DEFAULT_FAIL_THRESHOLD,
            retry_after_secs: DEFAULT_RETRY_AFTER_SECS,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HostLaneStats {
    pub successes: u64,
    pub failures: u64,
    pub consecutive_failures: u32,
    pub last_ok_unix: Option<u64>,
    pub last_fail_unix: Option<u64>,
    pub last_verdict: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct History {
    pub version: u32,
    pub entries: BTreeMap<String, BTreeMap<String, HostLaneStats>>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            version: HISTORY_VERSION,
            entries: BTreeMap::new(),
        }
    }
}

impl History {
    pub fn should_skip(&self, host: &str, lane: &str, now_unix: u64, policy: &HistoryPolicy) -> bool {
        if policy.fail_threshold == 0 {
            return false;
        }
        let Some(stats) = self.entries.get(host).and_then(|m| m.get(lane)) else {
            return false;
        };
        if stats.consecutive_failures < policy.fail_threshold {
            return false;
        }
        let Some(last_fail) = stats.last_fail_unix else {
            return false;
        };
        now_unix.saturating_sub(last_fail) < policy.retry_after_secs
    }

    pub fn record(&mut self, host: &str, lane: &str, verdict: &Verdict, now_unix: u64) {
        let stats = self
            .entries
            .entry(host.to_string())
            .or_default()
            .entry(lane.to_string())
            .or_default();
        match verdict {
            Verdict::Good => {
                stats.successes = stats.successes.saturating_add(1);
                stats.consecutive_failures = 0;
                stats.last_ok_unix = Some(now_unix);
                stats.last_verdict = "good".to_string();
            }
            Verdict::Thin(_) => {
                stats.failures = stats.failures.saturating_add(1);
                stats.consecutive_failures = stats.consecutive_failures.saturating_add(1);
                stats.last_fail_unix = Some(now_unix);
                stats.last_verdict = "thin".to_string();
            }
            Verdict::Failed(_) => {
                stats.failures = stats.failures.saturating_add(1);
                stats.consecutive_failures = stats.consecutive_failures.saturating_add(1);
                stats.last_fail_unix = Some(now_unix);
                stats.last_verdict = "failed".to_string();
            }
            Verdict::Blocked(_) => {
                // Bot walls reflect the site, not a broken engine, so don't penalize the lane.
                stats.last_verdict = "blocked".to_string();
            }
        }
    }
}

pub fn default_history_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("ANVIL_LANE_HISTORY") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    if let Ok(xdg) = std::env::var("XDG_STATE_HOME") {
        if !xdg.trim().is_empty() {
            return Some(PathBuf::from(xdg).join("anvil").join("lane-history.json"));
        }
    }
    let home = std::env::var("HOME").ok()?;
    if home.trim().is_empty() {
        return None;
    }
    Some(
        PathBuf::from(home)
            .join(".local")
            .join("state")
            .join("anvil")
            .join("lane-history.json"),
    )
}

pub fn load_history(path: &Path) -> Result<History> {
    match fs::read_to_string(path) {
        Ok(text) => {
            if text.trim().is_empty() {
                return Ok(History::default());
            }
            let h: History = serde_json::from_str(&text)
                .map_err(|e| Error::new(ErrorKind::Parse, format!("parse history json: {e}")))?;
            Ok(h)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(History::default()),
        Err(e) => Err(Error::new(
            ErrorKind::Io,
            format!("read history {}: {e}", path.display()),
        )),
    }
}

pub fn save_history(path: &Path, history: &History) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|e| Error::new(ErrorKind::Io, format!("create dir {}: {e}", parent.display())))?;

    let json = serde_json::to_vec_pretty(history)
        .map_err(|e| Error::new(ErrorKind::Other, format!("serialize history: {e}")))?;

    let mut tmp = NamedTempFile::new_in(parent)
        .map_err(|e| Error::new(ErrorKind::Io, format!("create temp history file: {e}")))?;
    tmp.write_all(&json)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| Error::new(ErrorKind::Io, format!("write temp history file: {e}")))?;
    tmp.persist(path)
        .map_err(|e| Error::new(ErrorKind::Io, format!("persist history file: {}", e.error)))?;
    Ok(())
}
