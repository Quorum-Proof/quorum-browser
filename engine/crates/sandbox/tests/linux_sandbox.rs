#![cfg(target_os = "linux")]

use anvil_sandbox::{enter, Policy, DEFAULT_MEMORY_LIMIT_BYTES};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const CHILD_MODE_ENV: &str = "ANVIL_SANDBOX_CHILD_MODE";
const READ_DIR_ENV: &str = "ANVIL_SANDBOX_READ_DIR";
const WRITE_DIR_ENV: &str = "ANVIL_SANDBOX_WRITE_DIR";
const SECRET_FILE_ENV: &str = "ANVIL_SANDBOX_SECRET_FILE";
const FORBIDDEN_WRITE_ENV: &str = "ANVIL_SANDBOX_FORBIDDEN_WRITE";
const ADDR_ENV: &str = "ANVIL_SANDBOX_TCP_ADDR";

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "anvil-sandbox-test-{label}-{}-{nanos}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn spawn_child(mode: &str, envs: &[(&str, String)]) -> std::process::Output {
    let exe = std::env::current_exe().unwrap();
    let mut cmd = Command::new(exe);
    cmd.arg("--exact")
        .arg("sandbox_child_entry")
        .arg("--nocapture")
        .env(CHILD_MODE_ENV, mode);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("spawn test child")
}

fn assert_child_ok(mode: &str, envs: &[(&str, String)]) -> String {
    let out = spawn_child(mode, envs);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        out.status.success(),
        "child mode={mode} failed ({:?})\nstdout:\n{stdout}\nstderr:\n{stderr}",
        out.status
    );
    for line in stderr.lines() {
        if line.starts_with("ENFORCED:") {
            eprintln!("[{mode}] {line}");
        }
    }
    stdout
}

fn check_jit_exec() -> i32 {
    #[cfg(target_arch = "x86_64")]
    const CODE: &[u8] = &[0xb8, 0x2a, 0x00, 0x00, 0x00, 0xc3]; // mov eax, 42; ret
    #[cfg(target_arch = "aarch64")]
    const CODE: &[u8] = &[0x40, 0x05, 0x80, 0x52, 0xc0, 0x03, 0x5f, 0xd6]; // mov w0, #42; ret

    let page_size = 4096usize;
    unsafe {
        let ptr = libc::mmap(
            std::ptr::null_mut(),
            page_size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        );
        assert_ne!(ptr, libc::MAP_FAILED, "mmap RW failed: {}", std::io::Error::last_os_error());
        std::ptr::copy_nonoverlapping(CODE.as_ptr(), ptr.cast::<u8>(), CODE.len());
        let rc = libc::mprotect(ptr, page_size, libc::PROT_READ | libc::PROT_EXEC);
        assert_eq!(rc, 0, "mprotect RX failed: {}", std::io::Error::last_os_error());
        let f: extern "C" fn() -> i32 = std::mem::transmute(ptr);
        let result = f();
        let _ = libc::munmap(ptr, page_size);
        result
    }
}

fn assert_eperm(name: &str, rc: libc::c_long) {
    assert_eq!(rc, -1, "{name} unexpectedly succeeded (rc={rc})");
    let err = std::io::Error::last_os_error();
    assert_eq!(
        err.raw_os_error(),
        Some(libc::EPERM),
        "{name} expected EPERM, got {err}"
    );
}

#[test]
fn sandbox_child_entry() {
    let Ok(mode) = std::env::var(CHILD_MODE_ENV) else {
        return;
    };

    let read_dir = PathBuf::from(std::env::var(READ_DIR_ENV).unwrap());
    let write_dir = PathBuf::from(std::env::var(WRITE_DIR_ENV).unwrap());
    let secret_file = PathBuf::from(std::env::var(SECRET_FILE_ENV).unwrap());
    let forbidden_write = PathBuf::from(std::env::var(FORBIDDEN_WRITE_ENV).unwrap());
    let addr = std::env::var(ADDR_ENV).unwrap();

    let network = mode == "net_on";
    let policy = Policy {
        read: vec![read_dir.clone()],
        write: vec![write_dir.clone()],
        network,
    };

    let enforced = enter(&policy).expect("enter() must not return Err");
    eprintln!("ENFORCED: {enforced:?}");
    assert!(enforced.files, "expected Landlock files=true, got {enforced:?}");
    assert!(enforced.syscalls, "expected seccomp syscalls=true, got {enforced:?}");

    // 1. no_new_privs, dumpable=0, core=0, memory limit set.
    let nnp = unsafe { libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) };
    assert_eq!(nnp, 1, "expected PR_GET_NO_NEW_PRIVS == 1");
    let dumpable = unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) };
    assert_eq!(dumpable, 0, "expected PR_GET_DUMPABLE == 0");
    let mut core_rl = libc::rlimit { rlim_cur: 99, rlim_max: 99 };
    assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut core_rl) }, 0);
    assert_eq!(core_rl.rlim_cur, 0);
    let mut data_rl = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_DATA, &mut data_rl) }, 0);
    assert!(
        data_rl.rlim_cur <= DEFAULT_MEMORY_LIMIT_BYTES,
        "expected RLIMIT_DATA <= {DEFAULT_MEMORY_LIMIT_BYTES}, got {}",
        data_rl.rlim_cur
    );

    // V8 reserves address space it never touches. A cap on that killed it at start, so reserving must work
    // while asking for more writable memory than the limit must not. Nothing here is touched.
    let map = |len: usize, prot: i32| unsafe {
        libc::mmap(std::ptr::null_mut(), len, prot, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE, -1, 0)
    };
    let reserved = map(64 << 30, libc::PROT_NONE);
    assert_ne!(reserved, libc::MAP_FAILED, "64 GiB reservation refused: V8 would abort");
    unsafe { libc::munmap(reserved, 64 << 30) };
    let too_much = map(DEFAULT_MEMORY_LIMIT_BYTES as usize + (1 << 30), libc::PROT_READ | libc::PROT_WRITE);
    assert_eq!(too_much, libc::MAP_FAILED, "writable memory above the limit was granted");

    // 2. Allowed read works.
    let allowed = fs::read_to_string(read_dir.join("allowed.txt")).expect("allowed read failed");
    assert_eq!(allowed, "hello-allowed");

    // 3. Allowed write + read back works.
    let out_file = write_dir.join("output.txt");
    fs::write(&out_file, "written-inside").expect("allowed write failed");
    assert_eq!(fs::read_to_string(&out_file).unwrap(), "written-inside");

    // 4. Write inside read-only dir fails.
    let ro_write_err = fs::write(read_dir.join("nope.txt"), "x").expect_err("write to ro dir must fail");
    assert_eq!(ro_write_err.kind(), ErrorKind::PermissionDenied, "ro write err={ro_write_err}");

    // 5. Read outside allowlist fails (both temp secret and /etc/passwd).
    let secret_err = fs::read(&secret_file).expect_err("reading secret file must fail");
    assert_eq!(secret_err.kind(), ErrorKind::PermissionDenied, "secret err={secret_err}");
    if Path::new("/etc/passwd").exists() {
        let passwd_err = fs::read("/etc/passwd").expect_err("reading /etc/passwd must fail");
        assert_eq!(passwd_err.kind(), ErrorKind::PermissionDenied, "passwd err={passwd_err}");
    }

    // 6. Write outside allowlist fails.
    let fw_err = fs::write(&forbidden_write, "escaped").expect_err("forbidden write must fail");
    assert_eq!(fw_err.kind(), ErrorKind::PermissionDenied, "forbidden write err={fw_err}");

    // 7. System resolver / cert / font files remain readable if present.
    for sys_file in ["/etc/hosts", "/etc/resolv.conf"] {
        if Path::new(sys_file).exists() {
            let data = fs::read(sys_file).unwrap_or_else(|e| panic!("{sys_file} must be readable: {e}"));
            assert!(!data.is_empty(), "{sys_file} should be non-empty");
        }
    }

    // 8. Starting a program fails with EPERM / PermissionDenied (and direct execve/execveat
    // on a nonexistent path proves seccomp specifically blocks it, not just Landlock).
    let exec_err = Command::new("/bin/true")
        .status()
        .expect_err("starting /bin/true must fail");
    assert_eq!(exec_err.kind(), ErrorKind::PermissionDenied, "exec err={exec_err}");
    unsafe {
        let missing = c"/nonexistent-anvil-exec";
        let argv = [std::ptr::null::<libc::c_char>()];
        assert_eperm(
            "execve(nonexistent)",
            libc::syscall(libc::SYS_execve, missing.as_ptr(), argv.as_ptr(), argv.as_ptr()),
        );
        assert_eperm(
            "execveat(nonexistent)",
            libc::syscall(
                libc::SYS_execveat,
                libc::AT_FDCWD,
                missing.as_ptr(),
                argv.as_ptr(),
                argv.as_ptr(),
                0,
            ),
        );
    }

    // 9. Dangerous syscalls return EPERM.
    unsafe {
        assert_eperm("ptrace", libc::syscall(libc::SYS_ptrace, 0, 0, 0, 0));
        assert_eperm("bpf", libc::syscall(libc::SYS_bpf, 0, std::ptr::null::<u8>(), 0));
        assert_eperm("keyctl", libc::syscall(libc::SYS_keyctl, 0, 0, 0, 0, 0));
        assert_eperm(
            "mount",
            libc::syscall(
                libc::SYS_mount,
                std::ptr::null::<u8>(),
                std::ptr::null::<u8>(),
                std::ptr::null::<u8>(),
                0,
                std::ptr::null::<u8>(),
            ),
        );
        assert_eperm("unshare", libc::syscall(libc::SYS_unshare, libc::CLONE_NEWUSER));
        assert_eperm("io_uring_setup", libc::syscall(libc::SYS_io_uring_setup, 8, std::ptr::null::<u8>()));
    }

    // 10. Raw sockets fail even when network is enabled.
    unsafe {
        assert_eperm(
            "socket(AF_INET, SOCK_RAW)",
            libc::syscall(libc::SYS_socket, libc::AF_INET, libc::SOCK_RAW, 1),
        );
        assert_eperm(
            "socket(AF_INET, SOCK_RAW|SOCK_CLOEXEC)",
            libc::syscall(
                libc::SYS_socket,
                libc::AF_INET,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC,
                1,
            ),
        );
        assert_eperm(
            "socket(AF_PACKET, SOCK_RAW)",
            libc::syscall(libc::SYS_socket, libc::AF_PACKET, libc::SOCK_RAW, 0),
        );
    }

    // 11. Threads keep working.
    let joined = std::thread::spawn(|| 21 * 2).join().expect("thread spawn failed");
    assert_eq!(joined, 42);

    // 12. Executable JIT memory (RW -> RX) keeps working.
    assert_eq!(check_jit_exec(), 42);

    // 13. Network behavior matches policy.
    if network {
        let mut stream = TcpStream::connect(&addr).expect("local TCP connect must work when network=true");
        stream.write_all(b"ping").unwrap();
        let mut buf = [0u8; 4];
        stream.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"pong");
    } else {
        let conn_err = TcpStream::connect(&addr).expect_err("TCP connect must fail when network=false");
        assert_eq!(conn_err.kind(), ErrorKind::PermissionDenied, "tcp err={conn_err}");
        let bind_err = TcpListener::bind("127.0.0.1:0").expect_err("TCP bind must fail when network=false");
        assert_eq!(bind_err.kind(), ErrorKind::PermissionDenied, "bind err={bind_err}");
    }
}

fn run_sandbox_scenario(mode: &str) {
    let ro = TempDir::new("ro");
    let rw = TempDir::new("rw");
    let secret = TempDir::new("secret");

    fs::write(ro.path().join("allowed.txt"), "hello-allowed").unwrap();
    let secret_file = secret.path().join("secret.txt");
    fs::write(&secret_file, "top-secret").unwrap();
    let forbidden_write = secret.path().join("escape.txt");

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    let server_handle = if mode == "net_on" {
        Some(std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4];
            sock.read_exact(&mut buf).unwrap();
            assert_eq!(&buf, b"ping");
            sock.write_all(b"pong").unwrap();
        }))
    } else {
        None
    };

    let envs = [
        (READ_DIR_ENV, ro.path().display().to_string()),
        (WRITE_DIR_ENV, rw.path().display().to_string()),
        (SECRET_FILE_ENV, secret_file.display().to_string()),
        (FORBIDDEN_WRITE_ENV, forbidden_write.display().to_string()),
        (ADDR_ENV, addr.to_string()),
    ];

    assert_child_ok(mode, &envs);
    if let Some(h) = server_handle {
        h.join().unwrap();
    }
    assert!(!forbidden_write.exists(), "sandboxed child must not create file outside write list");
}

#[test]
fn linux_sandbox_network_off_blocks_files_exec_syscalls_and_network() {
    run_sandbox_scenario("net_off");
}

#[test]
fn linux_sandbox_network_on_allows_local_tcp_while_blocking_raw_sockets() {
    run_sandbox_scenario("net_on");
}

#[test]
fn empty_and_missing_paths_do_not_panic() {
    let exe = std::env::current_exe().unwrap();
    let out = Command::new(exe)
        .arg("--exact")
        .arg("empty_policy_child_entry")
        .arg("--nocapture")
        .env("ANVIL_EMPTY_POLICY_CHILD", "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "empty policy child failed:\n{stderr}");
}

#[test]
fn empty_policy_child_entry() {
    if std::env::var_os("ANVIL_EMPTY_POLICY_CHILD").is_none() {
        return;
    }
    let policy = Policy {
        read: vec![PathBuf::from("/nonexistent-anvil-path-12345")],
        write: vec![PathBuf::from("/nonexistent-anvil-write-12345")],
        network: false,
    };
    let enforced = enter(&policy).unwrap();
    assert!(enforced.files, "{enforced:?}");
    assert!(enforced.syscalls, "{enforced:?}");
    assert!(enforced.detail.contains("skipped_missing_user_paths=2"), "{enforced:?}");
}
