//! Locks the process down before it touches a page: Landlock and seccomp on Linux, Seatbelt on macOS.
use anvil_types::*;

mod env;
pub mod seatbelt;

#[cfg(target_os = "linux")]
mod linux;

pub use env::{is_secret_env_name, scrub_env};

/// Default limit on private writable memory (`RLIMIT_DATA` on Linux).
/// Not `RLIMIT_AS`: V8 reserves far more address space than it uses and aborts at start under a 16 GiB
/// address-space cap. Each tab's code range counts for about 512 MiB here, so 16 GiB leaves room for 24 tabs.
pub const DEFAULT_MEMORY_LIMIT_BYTES: u64 = 16 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub struct Policy {
    pub read: Vec<std::path::PathBuf>,
    pub write: Vec<std::path::PathBuf>,
    pub network: bool,
}

/// What is really in force afterwards, so callers can refuse to go on.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Enforced {
    pub files: bool,
    pub syscalls: bool,
    pub detail: String,
}

/// Resource limits applied alongside filesystem and syscall isolation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub memory_bytes: Option<u64>,
    pub disable_core_dumps: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory_bytes: Some(DEFAULT_MEMORY_LIMIT_BYTES),
            disable_core_dumps: true,
        }
    }
}

/// Enters the sandbox using default resource limits (no core dumps, 16 GiB of writable memory).
pub fn enter(p: &Policy) -> Result<Enforced> {
    enter_with_limits(p, &Limits::default())
}

/// Enters the sandbox with explicit resource limits.
pub fn enter_with_limits(p: &Policy, limits: &Limits) -> Result<Enforced> {
    #[cfg(target_os = "linux")]
    {
        linux::enter(p, limits)
    }
    #[cfg(target_os = "macos")]
    {
        seatbelt::enter(p, limits)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (p, limits);
        Ok(Enforced {
            files: false,
            syscalls: false,
            detail: format!("sandbox unsupported on {}", std::env::consts::OS),
        })
    }
}
