//! Runs a single lane in its own temp folder, process group, time limit and output limit.

use crate::url_check;
use crate::{Lane, Want};
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use url::Url;

const MAX_STDERR_BYTES: usize = 1024 * 1024;
const POLL_INTERVAL: Duration = Duration::from_millis(5);
const POST_KILL_JOIN_TIMEOUT: Duration = Duration::from_secs(2);

pub struct ExecResult {
    pub output: Vec<u8>,
    pub stderr_preview: String,
    pub ms: u64,
    pub peak_mb: f64,
    pub failure: Option<String>,
}

pub fn execute_lane(
    lane: &Lane,
    url: &Url,
    want: Want,
    timeout_ms: u64,
    max_output_bytes: usize,
) -> ExecResult {
    let start = Instant::now();
    #[cfg(not(unix))]
    {
        let _ = (lane, url, want, timeout_ms, max_output_bytes);
        return ExecResult {
            output: Vec::new(),
            stderr_preview: String::new(),
            ms: start.elapsed().as_millis() as u64,
            peak_mb: 0.0,
            failure: Some("process group execution requires unix".to_string()),
        };
    }

    #[cfg(unix)]
    execute_lane_unix(lane, url, want, timeout_ms, max_output_bytes, start)
}

#[cfg(unix)]
fn execute_lane_unix(
    lane: &Lane,
    url: &Url,
    want: Want,
    timeout_ms: u64,
    max_output_bytes: usize,
    start: Instant,
) -> ExecResult {
    use std::os::unix::process::CommandExt;

    let temp_dir = match TempDir::new() {
        Ok(d) => d,
        Err(e) => {
            return fail_result(start, 0.0, format!("create temp dir: {e}"));
        }
    };
    let tmp_path = temp_dir.path();
    let profile_dir = tmp_path.join("profile");
    let home_dir = tmp_path.join("home");
    let cache_dir = tmp_path.join("cache");
    let config_dir = tmp_path.join("config");
    let data_dir = tmp_path.join("data");
    for dir in [&profile_dir, &home_dir, &cache_dir, &config_dir, &data_dir] {
        if let Err(e) = fs::create_dir_all(dir) {
            return fail_result(start, 0.0, format!("create sandbox subdir: {e}"));
        }
    }
    let out_path = tmp_path.join(format!("out.{}", want.extension()));

    let expanded = match url_check::expand_command(
        &lane.command,
        url,
        &out_path,
        want,
        tmp_path,
        &profile_dir,
    ) {
        Ok(c) => c,
        Err(e) => return fail_result(start, 0.0, e.message),
    };

    let mut cmd = Command::new(&expanded.program);
    cmd.args(&expanded.args)
        .current_dir(tmp_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("TMPDIR", tmp_path)
        .env("HOME", &home_dir)
        .env("XDG_CACHE_HOME", &cache_dir)
        .env("XDG_CONFIG_HOME", &config_dir)
        .env("XDG_DATA_HOME", &data_dir)
        .process_group(0);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return fail_result(
                start,
                0.0,
                format!("spawn '{}' failed: {e}", expanded.program),
            );
        }
    };

    let pid = child.id() as libc::pid_t;
    let mut group_guard = ProcessGroupGuard {
        pgid: pid,
        active: true,
    };

    let stdout_overflow = Arc::new(AtomicBool::new(false));
    let stderr_overflow = Arc::new(AtomicBool::new(false));

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let (stdout_tx, stdout_rx) = mpsc::channel();
    let (stderr_tx, stderr_rx) = mpsc::channel();

    if let Some(pipe) = stdout_pipe {
        let flag = Arc::clone(&stdout_overflow);
        let limit = max_output_bytes;
        thread::spawn(move || {
            let res = read_bounded(pipe, limit, &flag);
            let _ = stdout_tx.send(res);
        });
    } else {
        let _ = stdout_tx.send(Ok(Vec::new()));
    }

    if let Some(pipe) = stderr_pipe {
        let flag = Arc::clone(&stderr_overflow);
        thread::spawn(move || {
            let res = read_bounded(pipe, MAX_STDERR_BYTES, &flag);
            let _ = stderr_tx.send(res);
        });
    } else {
        let _ = stderr_tx.send(Ok(Vec::new()));
    }

    let deadline = start + Duration::from_millis(timeout_ms);
    let mut abort_reason: Option<String> = None;
    let mut exit_info: Option<(libc::c_int, f64)> = None;

    loop {
        if stdout_overflow.load(Ordering::Acquire) {
            abort_reason = Some(format!("stdout exceeded limit of {max_output_bytes} bytes"));
            kill_group(pid, libc::SIGKILL);
            break;
        }
        if stderr_overflow.load(Ordering::Acquire) {
            abort_reason = Some(format!("stderr exceeded limit of {MAX_STDERR_BYTES} bytes"));
            kill_group(pid, libc::SIGKILL);
            break;
        }
        if expanded.uses_out_file && file_exceeds_limit(&out_path, max_output_bytes) {
            abort_reason = Some(format!(
                "output file exceeded limit of {max_output_bytes} bytes"
            ));
            kill_group(pid, libc::SIGKILL);
            break;
        }
        if Instant::now() >= deadline {
            abort_reason = Some(format!("timed out after {timeout_ms}ms"));
            kill_group(pid, libc::SIGKILL);
            break;
        }

        #[cfg(target_os = "linux")]
        if is_zombie_linux(pid) {
            // Kill any surviving children in the group before reaping pins the PGID.
            kill_group(pid, libc::SIGKILL);
            group_guard.active = false;
            if let Some((status, peak_mb)) = wait4_blocking(pid) {
                exit_info = Some((status, peak_mb));
            }
            break;
        }

        match wait4_nonblocking(pid) {
            WaitPoll::Running => thread::sleep(POLL_INTERVAL),
            WaitPoll::Exited(status, peak_mb) => {
                // Reap completed; kill remaining group members only if leader didn't exit cleanly via zombie check.
                kill_group(pid, libc::SIGKILL);
                group_guard.active = false;
                exit_info = Some((status, peak_mb));
                break;
            }
            WaitPoll::Error => {
                kill_group(pid, libc::SIGKILL);
                group_guard.active = false;
                abort_reason = Some("wait4 failed for lane process".to_string());
                break;
            }
        }
    }

    if group_guard.active {
        kill_group(pid, libc::SIGKILL);
        group_guard.active = false;
        if exit_info.is_none() {
            exit_info = wait4_blocking(pid);
        }
    }
    let _ = &mut child;

    let stdout_data = match stdout_rx.recv_timeout(POST_KILL_JOIN_TIMEOUT) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(e)) => {
            if abort_reason.is_none() {
                abort_reason = Some(format!("read stdout failed: {e}"));
            }
            Vec::new()
        }
        Err(_) => {
            if abort_reason.is_none() {
                abort_reason = Some("stdout reader did not close after group kill".to_string());
            }
            Vec::new()
        }
    };

    let stderr_data = stderr_rx
        .recv_timeout(Duration::from_millis(500))
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();
    let stderr_preview = String::from_utf8_lossy(&stderr_data)
        .chars()
        .take(512)
        .collect::<String>()
        .trim()
        .to_string();

    let (status, peak_mb) = exit_info.unwrap_or((-1, 0.0));
    let ms = start.elapsed().as_millis() as u64;

    // Re-check overflow flags after readers drain to catch fast-exiting flooders.
    if abort_reason.is_none() && stdout_overflow.load(Ordering::Acquire) {
        abort_reason = Some(format!("stdout exceeded limit of {max_output_bytes} bytes"));
    }
    if abort_reason.is_none() && stderr_overflow.load(Ordering::Acquire) {
        abort_reason = Some(format!("stderr exceeded limit of {MAX_STDERR_BYTES} bytes"));
    }

    if let Some(reason) = abort_reason {
        return ExecResult {
            output: Vec::new(),
            stderr_preview,
            ms,
            peak_mb,
            failure: Some(reason),
        };
    }

    if let Some(err) = interpret_wait_status(status, &stderr_preview) {
        return ExecResult {
            output: Vec::new(),
            stderr_preview,
            ms,
            peak_mb,
            failure: Some(err),
        };
    }

    let output = if expanded.uses_out_file {
        match read_file_bounded(&out_path, max_output_bytes) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => Vec::new(),
            Err(e) => {
                return ExecResult {
                    output: Vec::new(),
                    stderr_preview,
                    ms,
                    peak_mb,
                    failure: Some(e),
                };
            }
        }
    } else {
        stdout_data
    };

    ExecResult {
        output,
        stderr_preview,
        ms,
        peak_mb,
        failure: None,
    }
}

#[cfg(unix)]
struct ProcessGroupGuard {
    pgid: libc::pid_t,
    active: bool,
}

#[cfg(unix)]
impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        if self.active {
            kill_group(self.pgid, libc::SIGKILL);
        }
    }
}

#[cfg(unix)]
fn kill_group(pgid: libc::pid_t, sig: libc::c_int) {
    if pgid > 0 {
        unsafe {
            let _ = libc::kill(-pgid, sig);
        }
    }
}

#[cfg(all(unix, target_os = "linux"))]
fn is_zombie_linux(pid: libc::pid_t) -> bool {
    let path = format!("/proc/{pid}/stat");
    let Ok(stat) = fs::read_to_string(path) else {
        return false;
    };
    let Some(close_paren) = stat.rfind(')') else {
        return false;
    };
    stat[close_paren + 1..]
        .trim_start()
        .starts_with('Z')
}

#[cfg(unix)]
enum WaitPoll {
    Running,
    Exited(libc::c_int, f64),
    Error,
}

#[cfg(unix)]
fn wait4_nonblocking(pid: libc::pid_t) -> WaitPoll {
    let mut status: libc::c_int = 0;
    let mut rusage: libc::rusage = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::wait4(pid, &mut status, libc::WNOHANG, &mut rusage) };
    if rc == 0 {
        WaitPoll::Running
    } else if rc == pid {
        WaitPoll::Exited(status, rusage_peak_mb(&rusage))
    } else {
        WaitPoll::Error
    }
}

#[cfg(unix)]
fn wait4_blocking(pid: libc::pid_t) -> Option<(libc::c_int, f64)> {
    let mut status: libc::c_int = 0;
    let mut rusage: libc::rusage = unsafe { std::mem::zeroed() };
    loop {
        let rc = unsafe { libc::wait4(pid, &mut status, 0, &mut rusage) };
        if rc == pid {
            return Some((status, rusage_peak_mb(&rusage)));
        }
        if rc < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return None;
    }
}

#[cfg(unix)]
fn rusage_peak_mb(rusage: &libc::rusage) -> f64 {
    let raw = rusage.ru_maxrss.max(0) as f64;
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    {
        raw / (1024.0 * 1024.0)
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
    {
        raw / 1024.0
    }
}

#[cfg(unix)]
fn interpret_wait_status(status: libc::c_int, stderr_preview: &str) -> Option<String> {
    if libc::WIFEXITED(status) {
        let code = libc::WEXITSTATUS(status);
        if code == 0 {
            None
        } else if stderr_preview.is_empty() {
            Some(format!("exit code {code}"))
        } else {
            Some(format!("exit code {code}: {stderr_preview}"))
        }
    } else if libc::WIFSIGNALED(status) {
        let sig = libc::WTERMSIG(status);
        Some(format!("killed by signal {sig}"))
    } else {
        Some("abnormal termination".to_string())
    }
}

fn read_bounded<R: Read>(mut reader: R, limit: usize, overflow: &AtomicBool) -> io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => return Ok(buf),
            Ok(n) => {
                if buf.len().saturating_add(n) > limit {
                    overflow.store(true, Ordering::Release);
                    return Ok(buf);
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

fn file_exceeds_limit(path: &Path, limit: usize) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && m.len() > limit as u64)
        .unwrap_or(false)
}

fn read_file_bounded(path: &Path, limit: usize) -> std::result::Result<Option<Vec<u8>>, String> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("open output file: {e}")),
    };
    let mut data = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("read output file: {e}"))?;
    if data.len() > limit {
        return Err(format!("output file exceeded limit of {limit} bytes"));
    }
    Ok(Some(data))
}

fn fail_result(start: Instant, peak_mb: f64, msg: String) -> ExecResult {
    ExecResult {
        output: Vec::new(),
        stderr_preview: String::new(),
        ms: start.elapsed().as_millis() as u64,
        peak_mb,
        failure: Some(msg),
    }
}
