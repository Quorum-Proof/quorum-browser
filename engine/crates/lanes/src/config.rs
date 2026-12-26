//! Loads and validates lane definitions from TOML.

use crate::Lane;
use anvil_types::{Error, ErrorKind, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanesFile {
    pub lane: Vec<Lane>,
}

pub fn load_lanes(path: &Path) -> Result<Vec<Lane>> {
    let text = fs::read_to_string(path)
        .map_err(|e| Error::new(ErrorKind::Io, format!("read {}: {e}", path.display())))?;
    parse_lanes(&text)
}

pub fn parse_lanes(toml_str: &str) -> Result<Vec<Lane>> {
    let parsed: LanesFile = toml::from_str(toml_str)
        .map_err(|e| Error::new(ErrorKind::Parse, format!("parse lanes toml: {e}")))?;
    validate_lanes(&parsed.lane)?;
    Ok(parsed.lane)
}

pub fn validate_lanes(lanes: &[Lane]) -> Result<()> {
    let mut seen = HashSet::new();
    for lane in lanes {
        if lane.name.trim().is_empty() {
            return Err(Error::new(ErrorKind::Parse, "lane name cannot be empty"));
        }
        if !seen.insert(lane.name.as_str()) {
            return Err(Error::new(
                ErrorKind::Parse,
                format!("duplicate lane name: {}", lane.name),
            ));
        }
        if lane.command.is_empty() || lane.command[0].trim().is_empty() {
            return Err(Error::new(
                ErrorKind::Parse,
                format!("lane '{}' must have a non-empty argv command", lane.name),
            ));
        }
        if lane.wants.is_empty() {
            return Err(Error::new(
                ErrorKind::Parse,
                format!("lane '{}' must declare at least one want", lane.name),
            ));
        }
        if !lane.rank.is_finite() {
            return Err(Error::new(
                ErrorKind::Parse,
                format!("lane '{}' has non-finite rank", lane.name),
            ));
        }
    }
    Ok(())
}
