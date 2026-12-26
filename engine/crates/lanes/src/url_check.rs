//! Validates URLs and expands argv placeholders without invoking a shell.

use crate::Want;
use anvil_types::{Error, ErrorKind, Result};
use std::path::Path;
use url::Url;

pub fn validate_url(raw: &str) -> Result<Url> {
    if raw.is_empty() {
        return Err(Error::new(ErrorKind::Parse, "url is empty"));
    }
    if raw.starts_with('-') {
        return Err(Error::new(ErrorKind::Parse, "url cannot start with '-'"));
    }
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(Error::new(ErrorKind::Parse, "url contains control characters"));
    }
    if raw != raw.trim() {
        return Err(Error::new(
            ErrorKind::Parse,
            "url cannot have leading or trailing whitespace",
        ));
    }

    let parsed = Url::parse(raw)
        .map_err(|e| Error::new(ErrorKind::Parse, format!("invalid url: {e}")))?;

    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(Error::new(
                ErrorKind::Parse,
                format!("unsupported url scheme '{other}': only http and https are allowed"),
            ));
        }
    }

    if parsed.host_str().map(str::is_empty).unwrap_or(true) {
        return Err(Error::new(ErrorKind::Parse, "url is missing a host"));
    }

    let normalized = parsed.as_str();
    if normalized.starts_with('-') {
        return Err(Error::new(ErrorKind::Parse, "normalized url cannot start with '-'"));
    }
    Ok(parsed)
}

pub fn host_key(url: &Url) -> Result<String> {
    let host = url
        .host_str()
        .ok_or_else(|| Error::new(ErrorKind::Parse, "url is missing a host"))?
        .to_ascii_lowercase();
    Ok(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    })
}

pub struct ExpandedCommand {
    pub program: String,
    pub args: Vec<String>,
    pub uses_out_file: bool,
}

pub fn expand_command(
    template: &[String],
    url: &Url,
    out_path: &Path,
    want: Want,
    tmp_dir: &Path,
    profile_dir: &Path,
) -> Result<ExpandedCommand> {
    if template.is_empty() || template[0].trim().is_empty() {
        return Err(Error::new(ErrorKind::Parse, "lane command argv is empty"));
    }
    let url_str = url.as_str();
    let out_str = out_path.to_string_lossy();
    let tmp_str = tmp_dir.to_string_lossy();
    let profile_str = profile_dir.to_string_lossy();
    let want_str = want.as_str();

    let mut uses_out_file = false;
    let mut expanded = Vec::with_capacity(template.len());

    for (idx, part) in template.iter().enumerate() {
        if idx > 0 && part.contains("{out}") {
            uses_out_file = true;
        }
        let val = part
            .replace("{url}", url_str)
            .replace("{out}", &out_str)
            .replace("{want}", want_str)
            .replace("{tmp}", &tmp_str)
            .replace("{profile}", &profile_str);
        // Double-check the URL placeholder can never stand alone as an option.
        if idx > 0 && part == "{url}" && val.starts_with('-') {
            return Err(Error::new(ErrorKind::Parse, "expanded {url} cannot start with '-'"));
        }
        expanded.push(val);
    }

    let program = expanded.remove(0);
    Ok(ExpandedCommand {
        program,
        args: expanded,
        uses_out_file,
    })
}
