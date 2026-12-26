//! Turns tools/race JSONL results into lane ranks (lower is tried first).

use crate::config;
use crate::Lane;
use anvil_types::{Error, ErrorKind, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RaceRow {
    pub lane: String,
    pub url: String,
    #[serde(default)]
    pub ms: Option<f64>,
    #[serde(default)]
    pub peak_mb: Option<f64>,
    #[serde(default)]
    pub text_recall: Option<f64>,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaneScore {
    pub lane: String,
    pub rank: f64,
    pub runs: usize,
    pub ok_rate: f64,
    pub median_ms: f64,
    pub median_peak_mb: f64,
    pub mean_text_recall: f64,
}

pub fn parse_race_jsonl(input: &str) -> Result<Vec<RaceRow>> {
    let mut rows = Vec::new();
    for (idx, line) in input.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let row: RaceRow = serde_json::from_str(trimmed).map_err(|e| {
            Error::new(
                ErrorKind::Parse,
                format!("race jsonl line {}: {e}", idx + 1),
            )
        })?;
        if row.lane.trim().is_empty() {
            return Err(Error::new(
                ErrorKind::Parse,
                format!("race jsonl line {}: empty lane name", idx + 1),
            ));
        }
        rows.push(row);
    }
    Ok(rows)
}

pub fn compute_ranks(rows: &[RaceRow]) -> Vec<LaneScore> {
    let mut grouped: BTreeMap<&str, Vec<&RaceRow>> = BTreeMap::new();
    for row in rows {
        grouped.entry(row.lane.as_str()).or_default().push(row);
    }

    let mut scores = Vec::with_capacity(grouped.len());
    for (lane, lane_rows) in grouped {
        let runs = lane_rows.len();
        let ok_rows: Vec<&&RaceRow> = lane_rows.iter().filter(|r| r.ok).collect();
        let ok_rate = ok_rows.len() as f64 / runs as f64;

        let metric_pool: Vec<&&RaceRow> = if ok_rows.is_empty() {
            lane_rows.iter().collect()
        } else {
            ok_rows.clone()
        };

        let mut ms_vals: Vec<f64> = metric_pool
            .iter()
            .filter_map(|r| r.ms.map(sanitize_nonneg))
            .collect();
        let mut mb_vals: Vec<f64> = metric_pool
            .iter()
            .filter_map(|r| r.peak_mb.map(sanitize_nonneg))
            .collect();
        let recall_vals: Vec<f64> = ok_rows
            .iter()
            .map(|r| r.text_recall.map(sanitize_unit).unwrap_or(0.0))
            .collect();

        let median_ms = median(&mut ms_vals);
        let median_peak_mb = median(&mut mb_vals);
        let mean_text_recall = if recall_vals.is_empty() {
            0.0
        } else {
            recall_vals.iter().sum::<f64>() / recall_vals.len() as f64
        };

        let fail_penalty = (1.0 - ok_rate) * 100.0;
        let recall_penalty = (1.0 - mean_text_recall) * 40.0;
        let speed_cost = (median_ms / 1000.0).min(30.0);
        let memory_cost = (median_peak_mb / 512.0).min(20.0);
        let raw_score = fail_penalty + recall_penalty + speed_cost + memory_cost;
        let rank = (raw_score * 100.0).round() / 100.0;

        scores.push(LaneScore {
            lane: lane.to_string(),
            rank,
            runs,
            ok_rate: round4(ok_rate),
            median_ms: round2(median_ms),
            median_peak_mb: round2(median_peak_mb),
            mean_text_recall: round4(mean_text_recall),
        });
    }

    scores.sort_by(|a, b| a.rank.total_cmp(&b.rank).then_with(|| a.lane.cmp(&b.lane)));
    scores
}

pub fn apply_ranks(lanes: &mut [Lane], scores: &[LaneScore]) {
    let map: BTreeMap<&str, f64> = scores.iter().map(|s| (s.lane.as_str(), s.rank)).collect();
    for lane in lanes {
        if let Some(&rank) = map.get(lane.name.as_str()) {
            lane.rank = rank;
        }
    }
}

/// Updates `rank = ...` lines inside matching `[[lane]]` sections while keeping comments intact.
pub fn rerank_toml(toml_str: &str, scores: &[LaneScore]) -> Result<String> {
    config::parse_lanes(toml_str)?;
    let rank_map: BTreeMap<&str, f64> = scores.iter().map(|s| (s.lane.as_str(), s.rank)).collect();

    let mut lines: Vec<String> = toml_str.lines().map(ToOwned::to_owned).collect();
    let trailing_newline = toml_str.ends_with('\n');

    let mut block_start: Option<usize> = None;
    let mut ranges = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed == "[[lane]]" {
            if let Some(start) = block_start {
                ranges.push((start, idx));
            }
            block_start = Some(idx);
        } else if trimmed.starts_with('[') && !trimmed.starts_with("[[lane]]") {
            if let Some(start) = block_start.take() {
                ranges.push((start, idx));
            }
        }
    }
    if let Some(start) = block_start {
        ranges.push((start, lines.len()));
    }

    for (start, end) in ranges {
        let mut name: Option<String> = None;
        let mut rank_idx: Option<usize> = None;
        for (offset, line) in lines[start + 1..end].iter().enumerate() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("name") {
                if let Some(val) = rest.trim_start().strip_prefix('=') {
                    if let Some(parsed_name) = parse_toml_string_value(val.trim()) {
                        name = Some(parsed_name);
                    }
                }
            } else if let Some(rest) = trimmed.strip_prefix("rank") {
                if rest.trim_start().starts_with('=') {
                    rank_idx = Some(start + 1 + offset);
                }
            }
        }
        if let (Some(n), Some(idx)) = (name, rank_idx) {
            if let Some(&new_rank) = rank_map.get(n.as_str()) {
                lines[idx] = format!("rank = {new_rank:.2}");
            }
        }
    }

    let mut out = lines.join("\n");
    if trailing_newline {
        out.push('\n');
    }
    config::parse_lanes(&out)?;
    Ok(out)
}

fn parse_toml_string_value(s: &str) -> Option<String> {
    let quote = s.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let rest = &s[quote.len_utf8()..];
    let end = rest.find(quote)?;
    Some(rest[..end].to_string())
}

fn sanitize_nonneg(v: f64) -> f64 {
    if v.is_finite() && v >= 0.0 {
        v
    } else {
        0.0
    }
}

fn sanitize_unit(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn median(vals: &mut [f64]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let mid = vals.len() / 2;
    if vals.len() % 2 == 1 {
        vals[mid]
    } else {
        (vals[mid - 1] + vals[mid]) / 2.0
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}
