//! Linux sandbox enforcement: resource limits, `no_new_privs`, Landlock, and seccomp-bpf.

use crate::{Enforced, Limits, Policy};
use anvil_types::Result;
use landlock::{
    Access, AccessFs, AccessNet, CompatLevel, Compatible, PathBeneath, PathFd, Ruleset,
    RulesetAttr, RulesetCreatedAttr, RulesetStatus, ABI,
};
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule, TargetArch,
};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

const LANDLOCK_TARGET_ABI: ABI = ABI::V5;
const SOCK_TYPE_MASK: u64 = 0x0f;
const SOCK_PACKET_TYPE: u64 = 10;

const SYSTEM_READ_ONLY_PATHS: &[&str] = &[
    // Fonts
    "/usr/share/fonts",
    "/usr/local/share/fonts",
    "/etc/fonts",
    // TLS certificates
    "/etc/ssl/certs",
    "/etc/ssl/cert.pem",
    "/usr/share/ca-certificates",
    "/etc/ca-certificates",
    "/etc/pki/tls/certs",
    "/etc/pki/ca-trust",
    // Resolver and lookup files
    "/etc/resolv.conf",
    "/etc/hosts",
    "/etc/nsswitch.conf",
    "/etc/host.conf",
    "/etc/gai.conf",
    "/etc/services",
    "/etc/protocols",
    "/etc/localtime",
    "/usr/share/zoneinfo",
    // Standard read-only character devices
    "/dev/zero",
    "/dev/urandom",
    "/dev/random",
];

const SYSTEM_READ_WRITE_PATHS: &[&str] = &["/dev/null"];

pub fn enter(p: &Policy, limits: &Limits) -> Result<Enforced> {
    let mut notes = Vec::new();

    if limits.disable_core_dumps {
        match disable_core_dumps() {
            Ok(msg) => notes.push(msg),
            Err(msg) => notes.push(msg),
        }
    } else {
        notes.push("core=unchanged".to_string());
    }

    if let Some(limit_bytes) = limits.memory_bytes {
        match set_memory_limit(limit_bytes) {
            Ok(msg) => notes.push(msg),
            Err(msg) => notes.push(msg),
        }
    } else {
        notes.push("mem_limit=none".to_string());
    }

    let nnp_ok = match set_no_new_privs() {
        Ok(()) => {
            notes.push("no_new_privs=1".to_string());
            true
        }
        Err(e) => {
            notes.push(format!("no_new_privs=failed({e})"));
            false
        }
    };

    if !nnp_ok {
        notes.push("landlock=skipped(no_new_privs failed)".to_string());
        notes.push("seccomp=skipped(no_new_privs failed)".to_string());
        return Ok(Enforced {
            files: false,
            syscalls: false,
            detail: notes.join("; "),
        });
    }

    let (files_enforced, landlock_note) = apply_landlock(p);
    notes.push(landlock_note);

    let (syscalls_enforced, seccomp_note) = apply_seccomp(p);
    notes.push(seccomp_note);

    Ok(Enforced {
        files: files_enforced,
        syscalls: syscalls_enforced,
        detail: notes.join("; "),
    })
}

fn disable_core_dumps() -> std::result::Result<String, String> {
    let zero = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    let core_rc = unsafe { libc::setrlimit(libc::RLIMIT_CORE, &zero) };
    let core_part = if core_rc == 0 {
        "core=0".to_string()
    } else {
        return Err(format!("core=failed({})", io::Error::last_os_error()));
    };
    let dump_rc = unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) };
    if dump_rc == 0 {
        Ok(format!("{core_part}; dumpable=0"))
    } else {
        Err(format!(
            "{core_part}; dumpable=failed({})",
            io::Error::last_os_error()
        ))
    }
}

fn set_memory_limit(requested: u64) -> std::result::Result<String, String> {
    let mut cur = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if unsafe { libc::getrlimit(libc::RLIMIT_DATA, &mut cur) } != 0 {
        return Err(format!("mem_limit=getrlimit_failed({})", io::Error::last_os_error()));
    }
    // Never attempt to raise an already lower limit.
    let target = requested.min(cur.rlim_cur).min(cur.rlim_max);
    let next = libc::rlimit {
        rlim_cur: target,
        rlim_max: cur.rlim_max.min(target),
    };
    if unsafe { libc::setrlimit(libc::RLIMIT_DATA, &next) } != 0 {
        return Err(format!("mem_limit=setrlimit_failed({})", io::Error::last_os_error()));
    }
    Ok(format!("mem_limit={target}"))
}

fn set_no_new_privs() -> io::Result<()> {
    let rc = unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn resolve_existing_paths<'a>(paths: impl IntoIterator<Item = &'a Path>) -> (Vec<PathBuf>, usize) {
    let mut seen = BTreeSet::new();
    let mut resolved = Vec::new();
    let mut skipped = 0usize;
    for path in paths {
        // Canonicalize resolves symlinks (e.g. /etc/resolv.conf -> /mnt/wsl/resolv.conf) so Landlock targets the real inode.
        match std::fs::canonicalize(path) {
            Ok(canon) => {
                if seen.insert(canon.clone()) {
                    resolved.push(canon);
                }
            }
            Err(_) => {
                skipped += 1;
            }
        }
    }
    (resolved, skipped)
}

fn kernel_landlock_abi() -> i64 {
    const LANDLOCK_CREATE_RULESET_VERSION: libc::c_uint = 1;
    unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<libc::c_void>(),
            0usize,
            LANDLOCK_CREATE_RULESET_VERSION,
        )
    }
}

fn apply_landlock(p: &Policy) -> (bool, String) {
    let kernel_abi = kernel_landlock_abi();
    let kernel_abi_label = if kernel_abi >= 0 {
        format!("v{kernel_abi}")
    } else {
        "unsupported".to_string()
    };
    let fs_all = AccessFs::from_all(LANDLOCK_TARGET_ABI);
    let fs_file_mask = AccessFs::from_file(LANDLOCK_TARGET_ABI);
    let ro_rights = AccessFs::from_read(LANDLOCK_TARGET_ABI) & !AccessFs::Execute;
    let rw_rights = (AccessFs::from_read(LANDLOCK_TARGET_ABI)
        | AccessFs::from_write(LANDLOCK_TARGET_ABI))
        & !AccessFs::Execute;

    let mut ruleset = Ruleset::default().set_compatibility(CompatLevel::BestEffort);
    ruleset = match ruleset.handle_access(fs_all) {
        Ok(rs) => rs,
        Err(e) => return (false, format!("landlock=handle_fs_failed({e})")),
    };

    if !p.network {
        ruleset = match ruleset.handle_access(AccessNet::BindTcp | AccessNet::ConnectTcp) {
            Ok(rs) => rs,
            Err(e) => return (false, format!("landlock=handle_net_failed({e})")),
        };
    }

    let mut created = match ruleset.create() {
        Ok(c) => c,
        Err(e) => return (false, format!("landlock=create_failed({e})")),
    };

    let mut skipped_user = 0usize;
    let mut rule_errors = 0usize;

    let (sys_ro, _) = resolve_existing_paths(SYSTEM_READ_ONLY_PATHS.iter().map(Path::new));
    let (sys_rw, _) = resolve_existing_paths(SYSTEM_READ_WRITE_PATHS.iter().map(Path::new));
    let (user_ro, s_ro) = resolve_existing_paths(p.read.iter().map(PathBuf::as_path));
    let (user_rw, s_rw) = resolve_existing_paths(p.write.iter().map(PathBuf::as_path));
    skipped_user += s_ro + s_rw;

    let groups: &[(&[PathBuf], landlock::BitFlags<AccessFs>)] = &[
        (&sys_ro, ro_rights),
        (&sys_rw, rw_rights),
        (&user_ro, ro_rights),
        (&user_rw, rw_rights),
    ];

    for (paths, rights) in groups {
        for path in *paths {
            let meta = match std::fs::metadata(path) {
                Ok(m) => m,
                Err(_) => {
                    rule_errors += 1;
                    continue;
                }
            };
            let effective = if meta.is_dir() {
                *rights
            } else {
                *rights & fs_file_mask
            };
            if effective.is_empty() {
                continue;
            }
            let fd = match PathFd::new(path) {
                Ok(fd) => fd,
                Err(_) => {
                    rule_errors += 1;
                    continue;
                }
            };
            created = match created.add_rule(PathBeneath::new(fd, effective)) {
                Ok(next) => next,
                Err(e) => {
                    return (
                        false,
                        format!("landlock=add_rule_failed({}: {e})", path.display()),
                    );
                }
            };
        }
    }

    match created.restrict_self() {
        Ok(status) => {
            let (enforced, label) = match status.ruleset {
                RulesetStatus::FullyEnforced => (rule_errors == 0, "fully_enforced"),
                RulesetStatus::PartiallyEnforced => (false, "partially_enforced"),
                RulesetStatus::NotEnforced => (false, "not_enforced"),
            };
            (
                enforced,
                format!(
                    "landlock={label}(kernel_abi={kernel_abi_label}, target_abi=v5, nnp={}, skipped_missing_user_paths={skipped_user}, rule_errors={rule_errors}, tcp_net_denied={})",
                    status.no_new_privs, !p.network
                ),
            )
        }
        Err(e) => (false, format!("landlock=restrict_failed({e})")),
    }
}

fn block_all(rules: &mut BTreeMap<i64, Vec<SeccompRule>>, syscall: i64) {
    rules.entry(syscall).or_default();
}

fn add_rule(rules: &mut BTreeMap<i64, Vec<SeccompRule>>, syscall: i64, conds: Vec<SeccompCondition>) {
    if let Ok(rule) = SeccompRule::new(conds) {
        rules.entry(syscall).or_default().push(rule);
    }
}

fn build_seccomp_filter(p: &Policy) -> std::result::Result<BpfProgram, String> {
    let arch = TargetArch::try_from(std::env::consts::ARCH)
        .map_err(|e| format!("unsupported arch {}: {e}", std::env::consts::ARCH))?;

    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();

    // Process execution / spawning (threads via clone/clone3 remain allowed for V8 & std::thread).
    block_all(&mut rules, libc::SYS_execve);
    block_all(&mut rules, libc::SYS_execveat);
    #[cfg(target_arch = "x86_64")]
    {
        block_all(&mut rules, libc::SYS_fork);
        block_all(&mut rules, libc::SYS_vfork);
    }

    // Debugging, process memory injection, fd theft, fault injection.
    block_all(&mut rules, libc::SYS_ptrace);
    block_all(&mut rules, libc::SYS_process_vm_readv);
    block_all(&mut rules, libc::SYS_process_vm_writev);
    block_all(&mut rules, libc::SYS_pidfd_getfd);
    block_all(&mut rules, libc::SYS_kcmp);
    block_all(&mut rules, libc::SYS_personality);
    block_all(&mut rules, libc::SYS_userfaultfd);

    // Mounts, namespaces, filesystem escape primitives.
    block_all(&mut rules, libc::SYS_mount);
    block_all(&mut rules, libc::SYS_umount2);
    block_all(&mut rules, libc::SYS_pivot_root);
    block_all(&mut rules, libc::SYS_chroot);
    block_all(&mut rules, libc::SYS_unshare);
    block_all(&mut rules, libc::SYS_setns);
    block_all(&mut rules, libc::SYS_swapon);
    block_all(&mut rules, libc::SYS_swapoff);
    block_all(&mut rules, libc::SYS_quotactl);
    block_all(&mut rules, libc::SYS_quotactl_fd);
    block_all(&mut rules, libc::SYS_acct);
    block_all(&mut rules, libc::SYS_open_by_handle_at);
    block_all(&mut rules, libc::SYS_name_to_handle_at);
    block_all(&mut rules, libc::SYS_open_tree);
    block_all(&mut rules, libc::SYS_move_mount);
    block_all(&mut rules, libc::SYS_fsopen);
    block_all(&mut rules, libc::SYS_fsconfig);
    block_all(&mut rules, libc::SYS_fsmount);
    block_all(&mut rules, libc::SYS_fspick);
    block_all(&mut rules, libc::SYS_mount_setattr);

    // Kernel modules, kexec, reboot, hardware I/O, system clock / identity.
    block_all(&mut rules, libc::SYS_init_module);
    block_all(&mut rules, libc::SYS_finit_module);
    block_all(&mut rules, libc::SYS_delete_module);
    block_all(&mut rules, libc::SYS_kexec_load);
    block_all(&mut rules, libc::SYS_kexec_file_load);
    block_all(&mut rules, libc::SYS_reboot);
    block_all(&mut rules, libc::SYS_syslog);
    block_all(&mut rules, libc::SYS_settimeofday);
    block_all(&mut rules, libc::SYS_clock_settime);
    block_all(&mut rules, libc::SYS_adjtimex);
    block_all(&mut rules, libc::SYS_clock_adjtime);
    block_all(&mut rules, libc::SYS_sethostname);
    block_all(&mut rules, libc::SYS_setdomainname);
    block_all(&mut rules, libc::SYS_vhangup);
    #[cfg(target_arch = "x86_64")]
    {
        block_all(&mut rules, libc::SYS_iopl);
        block_all(&mut rules, libc::SYS_ioperm);
        block_all(&mut rules, libc::SYS_modify_ldt);
        block_all(&mut rules, libc::SYS_uselib);
        block_all(&mut rules, libc::SYS_lookup_dcookie);
    }

    // eBPF, perf, kernel keyring, io_uring.
    block_all(&mut rules, libc::SYS_bpf);
    block_all(&mut rules, libc::SYS_perf_event_open);
    block_all(&mut rules, libc::SYS_add_key);
    block_all(&mut rules, libc::SYS_request_key);
    block_all(&mut rules, libc::SYS_keyctl);
    block_all(&mut rules, libc::SYS_io_uring_setup);
    block_all(&mut rules, libc::SYS_io_uring_enter);
    block_all(&mut rules, libc::SYS_io_uring_register);

    if p.network {
        // Always deny raw and packet sockets even when normal networking is enabled.
        for sock_type in [libc::SOCK_RAW as u64, SOCK_PACKET_TYPE] {
            if let Ok(cond) = SeccompCondition::new(
                1,
                SeccompCmpArgLen::Dword,
                SeccompCmpOp::MaskedEq(SOCK_TYPE_MASK),
                sock_type,
            ) {
                add_rule(&mut rules, libc::SYS_socket, vec![cond.clone()]);
                add_rule(&mut rules, libc::SYS_socketpair, vec![cond]);
            }
        }
        if let Ok(cond) = SeccompCondition::new(
            0,
            SeccompCmpArgLen::Dword,
            SeccompCmpOp::Eq,
            libc::AF_PACKET as u64,
        ) {
            add_rule(&mut rules, libc::SYS_socket, vec![cond]);
        }
    } else {
        // Deny socket creation and network syscalls completely when network is off.
        block_all(&mut rules, libc::SYS_socket);
        block_all(&mut rules, libc::SYS_socketpair);
        block_all(&mut rules, libc::SYS_connect);
        block_all(&mut rules, libc::SYS_bind);
        block_all(&mut rules, libc::SYS_listen);
        block_all(&mut rules, libc::SYS_accept);
        block_all(&mut rules, libc::SYS_accept4);
        block_all(&mut rules, libc::SYS_sendto);
        block_all(&mut rules, libc::SYS_sendmsg);
        block_all(&mut rules, libc::SYS_sendmmsg);
        block_all(&mut rules, libc::SYS_recvfrom);
        block_all(&mut rules, libc::SYS_recvmsg);
        block_all(&mut rules, libc::SYS_recvmmsg);
    }

    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EPERM as u32),
        arch,
    )
    .map_err(|e| format!("seccomp filter build failed: {e}"))?;

    filter
        .try_into()
        .map_err(|e| format!("seccomp BPF compile failed: {e}"))
}

fn apply_seccomp(p: &Policy) -> (bool, String) {
    let bpf = match build_seccomp_filter(p) {
        Ok(b) => b,
        Err(e) => return (false, format!("seccomp=build_failed({e})")),
    };
    match seccompiler::apply_filter_all_threads(&bpf) {
        Ok(()) => (
            true,
            format!(
                "seccomp=enforced(tsync, arch={}, deny=exec/ptrace/mount/ns/modules/bpf/perf/keyctl/io_uring/raw_sock{})",
                std::env::consts::ARCH,
                if p.network { "" } else { "/network" }
            ),
        ),
        Err(e) => (false, format!("seccomp=apply_failed({e})")),
    }
}
