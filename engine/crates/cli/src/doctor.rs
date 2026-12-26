use crate::lanes_cfg;
use anvil_sandbox::Enforced;
use serde_json::{json, Value as JsonValue};
use std::path::{Path, PathBuf};

const MAX_FONT_SCAN_DIRS: usize = 256;
const MAX_FONT_SCAN_DEPTH: usize = 6;
const MAX_FONT_COUNT: usize = 50_000;

#[derive(Debug, Clone)]
pub struct DoctorReport {
    pub version: &'static str,
    pub font_dirs_checked: Vec<PathBuf>,
    pub font_files_found: usize,
    pub cert_paths_found: Vec<PathBuf>,
    pub engines_found: Vec<EngineStatus>,
    pub lanes_source: String,
    pub lanes_enabled: usize,
    pub lanes_total: usize,
    pub sandbox: SandboxStatus,
}

#[derive(Debug, Clone)]
pub struct EngineStatus {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub enum SandboxStatus {
    Enforced(Enforced),
    Error(String),
}

pub fn collect(sandbox_check: &dyn Fn() -> anvil_types::Result<Enforced>) -> DoctorReport {
    // Inspect fonts, certificates, and engines BEFORE entering the sandbox so
    // a strict file sandbox does not hide paths from the diagnostic check.
    let font_dirs = candidate_font_dirs();
    let mut font_dirs_checked = Vec::new();
    let mut font_files_found = 0usize;
    for dir in font_dirs {
        if dir.is_dir() {
            font_files_found = font_files_found.saturating_add(count_font_files(&dir));
            font_dirs_checked.push(dir);
        }
    }

    let cert_paths_found = find_cert_paths();
    let engines_found = find_engines();

    let (lanes_source, lanes_enabled, lanes_total) = match lanes_cfg::load_lanes(None) {
        Ok((lanes, src)) => {
            let enabled = lanes.iter().filter(|l| l.enabled).count();
            (src, enabled, lanes.len())
        }
        Err(err) => (format!("error: {}", err.message), 0, 0),
    };

    let sandbox = match sandbox_check() {
        Ok(e) => SandboxStatus::Enforced(e),
        Err(e) => SandboxStatus::Error(e.message),
    };

    DoctorReport {
        version: env!("CARGO_PKG_VERSION"),
        font_dirs_checked,
        font_files_found,
        cert_paths_found,
        engines_found,
        lanes_source,
        lanes_enabled,
        lanes_total,
        sandbox,
    }
}

pub fn format_plain(r: &DoctorReport) -> String {
    let mut lines = Vec::new();
    lines.push(format!("anvil {}", r.version));

    if r.font_files_found > 0 {
        lines.push(format!(
            "fonts: ok ({} files across {} dirs)",
            r.font_files_found,
            r.font_dirs_checked.len()
        ));
    } else {
        lines.push(
            "fonts: missing (no font files found in standard system directories)".to_string(),
        );
    }

    if !r.cert_paths_found.is_empty() {
        lines.push(format!(
            "certificates: ok ({})",
            r.cert_paths_found
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    } else {
        lines.push(
            "certificates: missing (no CA bundle found; set SSL_CERT_FILE or install ca-certificates)"
                .to_string(),
        );
    }

    match &r.sandbox {
        SandboxStatus::Enforced(e) => {
            let status = if e.files && e.syscalls { "ok" } else { "warn" };
            let detail = if e.detail.is_empty() {
                String::new()
            } else {
                format!(" - {}", e.detail)
            };
            lines.push(format!(
                "sandbox: {status} (files: {}, syscalls: {}){detail}",
                yes_no(e.files),
                yes_no(e.syscalls)
            ));
        }
        SandboxStatus::Error(msg) => {
            lines.push(format!("sandbox: warn (failed to enter: {msg})"));
        }
    }

    if r.engines_found.is_empty() {
        lines.push("engines: none found on PATH besides anvil".to_string());
    } else {
        lines.push(format!("engines: {} found", r.engines_found.len()));
        for eng in &r.engines_found {
            lines.push(format!("  - {} ({})", eng.name, eng.path.display()));
        }
    }

    lines.push(format!(
        "lanes: {}/{} enabled ({})",
        r.lanes_enabled, r.lanes_total, r.lanes_source
    ));
    lines.join("\n")
}

pub fn format_json(r: &DoctorReport) -> JsonValue {
    let sandbox = match &r.sandbox {
        SandboxStatus::Enforced(e) => json!({
            "ok": e.files && e.syscalls,
            "files": e.files,
            "syscalls": e.syscalls,
            "detail": e.detail,
        }),
        SandboxStatus::Error(msg) => json!({
            "ok": false,
            "files": false,
            "syscalls": false,
            "error": msg,
        }),
    };
    json!({
        "version": r.version,
        "fonts": {
            "ok": r.font_files_found > 0,
            "files_found": r.font_files_found,
            "dirs_checked": r.font_dirs_checked.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
        },
        "certificates": {
            "ok": !r.cert_paths_found.is_empty(),
            "paths": r.cert_paths_found.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
        },
        "sandbox": sandbox,
        "engines": r.engines_found.iter().map(|e| json!({
            "name": e.name,
            "path": e.path.to_string_lossy(),
        })).collect::<Vec<_>>(),
        "lanes": {
            "source": r.lanes_source,
            "enabled": r.lanes_enabled,
            "total": r.lanes_total,
        },
    })
}

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

fn candidate_font_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/usr/share/fonts"),
        PathBuf::from("/usr/local/share/fonts"),
        PathBuf::from("/System/Library/Fonts"),
        PathBuf::from("/Library/Fonts"),
    ];
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            let h = PathBuf::from(home);
            dirs.push(h.join(".local/share/fonts"));
            dirs.push(h.join(".fonts"));
            dirs.push(h.join("Library/Fonts"));
        }
    }
    dirs
}

fn count_font_files(root: &Path) -> usize {
    let mut count = 0usize;
    let mut dirs_visited = 0usize;
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if dirs_visited >= MAX_FONT_SCAN_DIRS || count >= MAX_FONT_COUNT {
            break;
        }
        dirs_visited += 1;
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if count >= MAX_FONT_COUNT {
                break;
            }
            let path = entry.path();
            if path.is_dir() {
                if depth + 1 < MAX_FONT_SCAN_DEPTH {
                    stack.push((path, depth + 1));
                }
            } else if is_font_file(&path) {
                count += 1;
            }
        }
    }
    count
}

fn is_font_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "ttf" | "otf" | "ttc" | "otc" | "woff" | "woff2"
    )
}

fn find_cert_paths() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    for var in ["SSL_CERT_FILE", "SSL_CERT_DIR"] {
        if let Ok(val) = std::env::var(var) {
            if !val.is_empty() {
                candidates.push(PathBuf::from(val));
            }
        }
    }
    for p in [
        "/etc/ssl/certs/ca-certificates.crt",
        "/etc/pki/tls/certs/ca-bundle.crt",
        "/etc/ssl/cert.pem",
        "/etc/ssl/certs",
        "/opt/homebrew/etc/openssl@3/cert.pem",
        "/usr/local/etc/openssl@3/cert.pem",
    ] {
        candidates.push(PathBuf::from(p));
    }

    let mut found = Vec::new();
    for p in candidates {
        if found.contains(&p) {
            continue;
        }
        if let Ok(meta) = std::fs::metadata(&p) {
            if (meta.is_file() && meta.len() > 0) || meta.is_dir() {
                found.push(p);
            }
        }
    }
    found
}

fn find_engines() -> Vec<EngineStatus> {
    let mut found = Vec::new();
    let names = [
        "google-chrome",
        "chromium",
        "chromium-browser",
        "firefox",
        "lightpanda",
        "servo",
        "ladybird",
        "curl",
    ];
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            if found.iter().any(|e: &EngineStatus| e.name == name) {
                continue;
            }
            let cand = dir.join(name);
            if is_executable(&cand) {
                found.push(EngineStatus {
                    name: name.to_string(),
                    path: cand,
                });
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for (name, app_path) in [
            ("google-chrome", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"),
            ("chromium", "/Applications/Chromium.app/Contents/MacOS/Chromium"),
            ("firefox", "/Applications/Firefox.app/Contents/MacOS/firefox"),
        ] {
            if found.iter().any(|e| e.name == name) {
                continue;
            }
            let p = PathBuf::from(app_path);
            if is_executable(&p) {
                found.push(EngineStatus {
                    name: name.to_string(),
                    path: p,
                });
            }
        }
    }
    found
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}
