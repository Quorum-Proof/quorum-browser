use anvil_lanes::{Attempt, Lane, Outcome, Verdict, Want};
use anvil_types::{Error, ErrorKind};
use std::path::{Path, PathBuf};

pub const BUILT_IN: &str = include_str!("../../../lanes.toml");

pub fn default_config_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("ANVIL_LANES") {
        if !p.is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return Some(PathBuf::from(xdg).join("anvil").join("lanes.toml"));
        }
    }
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.is_empty())
        .map(|h| PathBuf::from(h).join(".config").join("anvil").join("lanes.toml"))
}

pub fn load_lanes(explicit: Option<&Path>) -> Result<(Vec<Lane>, String), Error> {
    if let Some(path) = explicit {
        let lanes = read_lanes_file(path)?;
        return Ok((lanes, path.display().to_string()));
    }
    if let Some(path) = default_config_path() {
        if path.exists() {
            let lanes = read_lanes_file(&path)?;
            return Ok((lanes, path.display().to_string()));
        }
    }
    Ok((default_lanes(), "built-in default".to_string()))
}

pub fn read_lanes_file(path: &Path) -> Result<Vec<Lane>, Error> {
    let raw = std::fs::read_to_string(path).map_err(|e| {
        Error::new(
            ErrorKind::Io,
            format!("Could not read lanes config {}: {e}", path.display()),
        )
    })?;
    parse_lanes(&raw, &path.display().to_string())
}

pub fn parse_lanes(raw: &str, label: &str) -> Result<Vec<Lane>, Error> {
    let lanes = anvil_lanes::config::parse_lanes(raw)
        .map_err(|e| Error::new(e.kind, format!("Invalid lanes config in {label}: {}", e.message)))?;
    if lanes.is_empty() {
        return Err(Error::new(
            ErrorKind::Parse,
            format!("Lanes config in {label} is empty. Add at least one lane entry."),
        ));
    }
    Ok(lanes)
}

/// The `lanes.toml` this program was built with, with `anvil` meaning this very program.
pub fn default_lanes() -> Vec<Lane> {
    let mut lanes = anvil_lanes::config::parse_lanes(BUILT_IN).expect("lanes.toml is checked by a test");
    if let Ok(exe) = std::env::current_exe() {
        for lane in lanes.iter_mut().filter(|l| l.command[0] == "anvil") {
            lane.command[0] = exe.to_string_lossy().into_owned();
        }
    }
    lanes
}

pub fn infer_want(explicit: Option<Want>, output: Option<&Path>) -> Want {
    if let Some(w) = explicit {
        return w;
    }
    if let Some(ext) = output.and_then(|p| p.extension()).and_then(|e| e.to_str()) {
        match ext.to_ascii_lowercase().as_str() {
            "png" => return Want::Screenshot,
            "html" | "htm" => return Want::Html,
            "txt" => return Want::Text,
            "md" | "markdown" => return Want::Markdown,
            _ => {}
        }
    }
    Want::Markdown
}

pub fn format_verdict(v: &Verdict) -> String {
    match v {
        Verdict::Good => "good".to_string(),
        Verdict::Thin(why) => format!("thin ({why})"),
        Verdict::Blocked(why) => format!("blocked ({why})"),
        Verdict::Failed(why) => format!("failed ({why})"),
    }
}

pub fn format_outcome_summary(outcome: &Outcome) -> String {
    let mut lines = Vec::new();
    match &outcome.lane {
        Some(name) => {
            let ms = outcome
                .attempts
                .iter()
                .rev()
                .find(|a| a.lane == *name)
                .map(|a| a.ms)
                .unwrap_or(0);
            lines.push(format!("Engine answered: {name} ({ms} ms)"));
        }
        None => {
            lines.push(format!(
                "Engine answered: none ({} {} tried)",
                outcome.attempts.len(),
                if outcome.attempts.len() == 1 { "lane" } else { "lanes" }
            ));
        }
    }
    if outcome.attempts.len() > 1 || !outcome.ok {
        for a in &outcome.attempts {
            lines.push(format_attempt(a));
        }
    }
    lines.join("\n")
}

fn format_attempt(a: &Attempt) -> String {
    format!(
        "  tried {}: {} ({} ms, {:.1} MB peak)",
        a.lane,
        format_verdict(&a.verdict),
        a.ms,
        a.peak_mb
    )
}
