//! Saving downloads where the client said, and nowhere else.
use anvil_types::{safe_file_name, Download, MAX_DOWNLOAD_BYTES};
use std::io::Write;
use std::path::{Path, PathBuf};

/// From `Browser.setDownloadBehavior` with `allow` or `allowAndName`.
#[derive(Clone, Debug)]
pub struct Policy {
    /// Absolute; the only folder downloads are written to.
    pub dir: PathBuf,
    /// `allowAndName`: the file is named by its guid, as Playwright expects.
    pub by_guid: bool,
    /// The connection that asked for `Browser.download*` events.
    pub events_conn: Option<u64>,
}

/// Writes the download into `policy.dir` and returns the file's path.
pub fn save(policy: &Policy, guid: &str, d: &Download) -> Result<PathBuf, String> {
    if d.body.len() > MAX_DOWNLOAD_BYTES {
        return Err(format!("{} bytes is over the {MAX_DOWNLOAD_BYTES}-byte download limit", d.body.len()));
    }
    std::fs::create_dir_all(&policy.dir).map_err(|e| format!("cannot make {}: {e}", policy.dir.display()))?;
    let name = if policy.by_guid { safe_file_name(guid) } else { safe_file_name(&d.suggested_name) };
    let path = free_path(&policy.dir, &name)?;
    // `create_new` never follows or replaces an existing file or link.
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)
        .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    f.write_all(&d.body).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path)
}

/// Whether `path` (which may not exist yet) is `root` or inside it, after resolving links in the
/// part that exists. Any `..` is refused outright.
pub fn within(root: &Path, path: &Path) -> bool {
    use std::path::Component;
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) { return false; }
    let Ok(root) = std::fs::canonicalize(root) else { return false };
    let mut existing = path.to_path_buf();
    let mut rest = Vec::new();
    while std::fs::symlink_metadata(&existing).is_err() {
        match (existing.file_name().map(|n| n.to_os_string()), existing.parent()) {
            (Some(n), Some(p)) => { rest.push(n); existing = p.to_path_buf(); }
            _ => return false,
        }
    }
    let Ok(mut full) = std::fs::canonicalize(&existing) else { return false };
    for n in rest.into_iter().rev() { full.push(n); }
    full.starts_with(&root)
}

/// `name`, or `name (1)`, `name (2)`... if taken. The result is always directly inside `dir`.
fn free_path(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let (stem, ext) = match name.rsplit_once('.') { Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")), _ => (name.to_string(), String::new()) };
    for i in 0..1000 {
        let candidate = if i == 0 { name.to_string() } else { format!("{stem} ({i}){ext}") };
        let p = dir.join(&candidate);
        if p.parent() != Some(dir) { return Err(format!("unsafe download name {candidate:?}")); }
        if std::fs::symlink_metadata(&p).is_err() { return Ok(p); }
    }
    Err(format!("too many files named like {name:?} in {}", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("anvil-dl-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }
    fn dl(name: &str, body: &[u8]) -> Download {
        Download { url: "http://x/".into(), suggested_name: name.into(), mime: "text/plain".into(), body: Arc::new(body.to_vec()) }
    }

    #[test]
    fn saves_only_inside_the_folder_with_safe_unique_names() {
        let dir = tmp("names");
        let p = Policy { dir: dir.clone(), by_guid: false, events_conn: None };
        let a = save(&p, "g1", &dl("../../escape.txt", b"one")).unwrap();
        let b = save(&p, "g2", &dl("../../escape.txt", b"two")).unwrap();
        assert_eq!(a.parent(), Some(dir.as_path()));
        assert_eq!(b.parent(), Some(dir.as_path()));
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"one");
        assert_eq!(std::fs::read(&b).unwrap(), b"two");
        assert!(!dir.parent().unwrap().join("escape.txt").exists());
        let g = save(&Policy { by_guid: true, ..p.clone() }, "ABC123", &dl("report.txt", b"x")).unwrap();
        assert_eq!(g, dir.join("ABC123"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_folders_must_stay_inside_the_root() {
        let root = tmp("root");
        std::fs::create_dir_all(root.join("a")).unwrap();
        assert!(within(&root, &root));
        assert!(within(&root, &root.join("a")));
        assert!(within(&root, &root.join("not/yet/made")));
        assert!(!within(&root, &root.join("a/../../x")));
        assert!(!within(&root, Path::new("relative")));
        assert!(!within(&root, &std::env::temp_dir().join("anvil-elsewhere")));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/", root.join("out")).unwrap();
            assert!(!within(&root, &root.join("out/etc")), "a link out of the root");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refuses_oversized_downloads() {
        let dir = tmp("size");
        let p = Policy { dir: dir.clone(), by_guid: true, events_conn: None };
        let big = Download { body: Arc::new(vec![0u8; MAX_DOWNLOAD_BYTES + 1]), ..dl("big.bin", b"") };
        assert!(save(&p, "g", &big).unwrap_err().contains("limit"));
        assert!(!dir.join("g").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
