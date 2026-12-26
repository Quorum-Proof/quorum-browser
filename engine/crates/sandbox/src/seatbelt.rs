//! macOS Seatbelt (SBPL) profile builder and `sandbox_init` entry point.
//!
//! NOTE: `#[cfg(target_os = "macos")]` execution paths cannot be compiled or tested
//! on the Linux build host; treat runtime Seatbelt behavior as NOT TESTED until run on macOS.

use crate::Policy;
use std::path::Path;

const SYSTEM_READ_PATHS: &[&str] = &[
    "/System/Library",
    "/Library/Fonts",
    "/System/Library/Fonts",
    "/usr/lib",
    "/usr/share/zoneinfo",
    "/private/etc/resolv.conf",
    "/private/etc/hosts",
    "/private/etc/nsswitch.conf",
    "/private/etc/services",
    "/private/etc/protocols",
    "/private/etc/localtime",
    "/private/etc/ssl",
    "/private/var/run/mDNSResponder",
    "/dev/random",
    "/dev/urandom",
    "/dev/zero",
    "/dev/null",
];

fn escape_sbpl_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\0' => {}
            c => out.push(c),
        }
    }
    out
}

fn path_rule(op: &str, path: &Path, is_dir: bool) -> String {
    let raw = path.to_string_lossy();
    let escaped = escape_sbpl_string(&raw);
    let kind = if is_dir { "subpath" } else { "literal" };
    format!("(allow {op} ({kind} \"{escaped}\"))\n")
}

/// Generates a deny-by-default SBPL profile matching `Policy`.
pub fn build_profile(p: &Policy) -> String {
    let mut sb = String::new();
    sb.push_str("(version 1)\n");
    sb.push_str("(deny default)\n");
    sb.push_str("(allow process-info* (target self))\n");
    sb.push_str("(allow sysctl-read)\n");
    sb.push_str("(allow signal (target self))\n");
    // V8 and similar runtimes require executable JIT mappings.
    sb.push_str("(allow dynamic-code-generation)\n");
    sb.push_str("(allow file-map-executable (subpath \"/System/Library\") (subpath \"/usr/lib\"))\n");
    sb.push_str("(allow mach-lookup (global-name \"com.apple.system.logger\") (global-name \"com.apple.system.opendirectoryd.libinfo\"))\n");
    sb.push_str("(deny process-exec)\n");
    sb.push_str("(deny process-fork)\n");

    for sys in SYSTEM_READ_PATHS {
        let path = Path::new(sys);
        let is_dir = matches!(
            *sys,
            "/System/Library" | "/Library/Fonts" | "/System/Library/Fonts" | "/usr/lib" | "/usr/share/zoneinfo" | "/private/etc/ssl"
        );
        if *sys == "/private/var/run/mDNSResponder" && !p.network {
            continue;
        }
        sb.push_str(&path_rule("file-read*", path, is_dir));
    }
    sb.push_str("(allow file-write-data (literal \"/dev/null\"))\n");

    for path in &p.read {
        let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        let is_dir = target.is_dir();
        sb.push_str(&path_rule("file-read*", &target, is_dir));
        // Allow directory traversal metadata along explicit file paths without exposing siblings.
        if is_dir {
            sb.push_str(&path_rule("file-read-metadata", &target, false));
        }
    }
    for path in &p.write {
        let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        let is_dir = target.is_dir();
        sb.push_str(&path_rule("file-read*", &target, is_dir));
        sb.push_str(&path_rule("file-write*", &target, is_dir));
    }

    if p.network {
        sb.push_str("(allow network-outbound (remote ip))\n");
        sb.push_str("(allow network-inbound (local ip))\n");
        sb.push_str("(allow network-bind (local ip))\n");
        sb.push_str("(allow network-outbound (literal \"/private/var/run/mDNSResponder\"))\n");
    } else {
        sb.push_str("(deny network*)\n");
    }

    sb
}

#[cfg(target_os = "macos")]
pub fn enter(p: &Policy, limits: &crate::Limits) -> anvil_types::Result<crate::Enforced> {
    use std::ffi::{CStr, CString};

    extern "C" {
        fn sandbox_init(
            profile: *const std::ffi::c_char,
            flags: u64,
            errorbuf: *mut *mut std::ffi::c_char,
        ) -> std::ffi::c_int;
        fn sandbox_free_error(errorbuf: *mut std::ffi::c_char);
    }

    let mut notes = Vec::new();
    if limits.disable_core_dumps {
        let rl = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        let rc = unsafe { libc::setrlimit(libc::RLIMIT_CORE, &rl) };
        if rc == 0 {
            notes.push("core=0".to_string());
        } else {
            notes.push(format!("core=err({})", std::io::Error::last_os_error()));
        }
    }
    if limits.memory_bytes.is_some() {
        // macOS doesn't enforce RLIMIT_DATA for mmap, and an address-space cap would stop V8.
        notes.push("mem_limit=unsupported".to_string());
    }

    let profile = build_profile(p);
    let c_profile = CString::new(profile).map_err(|e| {
        anvil_types::Error::new(anvil_types::ErrorKind::Other, format!("invalid SBPL profile: {e}"))
    })?;
    let mut err_ptr: *mut std::ffi::c_char = std::ptr::null_mut();
    let rc = unsafe { sandbox_init(c_profile.as_ptr(), 0, &mut err_ptr) };
    if rc == 0 {
        notes.push(format!(
            "seatbelt=enforced(sandbox_init; network={}; macos_note=process/file/network policy, not syscall-number filter)",
            p.network
        ));
        Ok(crate::Enforced {
            files: true,
            syscalls: true,
            detail: notes.join("; "),
        })
    } else {
        let msg = if err_ptr.is_null() {
            std::io::Error::last_os_error().to_string()
        } else {
            let s = unsafe { CStr::from_ptr(err_ptr) }.to_string_lossy().into_owned();
            unsafe { sandbox_free_error(err_ptr) };
            s
        };
        notes.push(format!("seatbelt=failed({msg})"));
        Ok(crate::Enforced {
            files: false,
            syscalls: false,
            detail: notes.join("; "),
        })
    }
}
