use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rustix::fs::{MemfdFlags, OFlags, fcntl_getfl, fcntl_setfl, memfd_create};

const OUTPUT_LIMIT: usize = 8192;
const TIMEOUT: Duration = Duration::from_secs(3);

// Classic BPF over seccomp_data. Reject other syscall ABIs before matching numbers.
// No socket, clone/fork, namespace changes, ptrace, IPC or io_uring.
#[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
fn filter() -> io::Result<File> {
    let mut file = File::from(memfd_create("kanade-plugin", MemfdFlags::CLOEXEC)?);
    let mut instruction = |op: u16, yes: u8, no: u8, operand: u32| -> io::Result<()> {
        file.write_all(&op.to_ne_bytes())?;
        file.write_all(&[yes, no])?;
        file.write_all(&operand.to_ne_bytes())
    };
    const LOAD: u16 = 0x20;
    const EQUAL: u16 = 0x15;
    const RETURN: u16 = 0x06;
    instruction(LOAD, 0, 0, 4)?;
    instruction(EQUAL, 1, 0, 0xc000_003e)?;
    instruction(RETURN, 0, 0, libc::SECCOMP_RET_KILL_PROCESS)?;
    instruction(LOAD, 0, 0, 0)?;
    for syscall in [
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_open,
        libc::SYS_close,
        libc::SYS_stat,
        libc::SYS_fstat,
        libc::SYS_lstat,
        libc::SYS_poll,
        libc::SYS_lseek,
        libc::SYS_mmap,
        libc::SYS_mprotect,
        libc::SYS_munmap,
        libc::SYS_brk,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_ioctl,
        libc::SYS_pread64,
        libc::SYS_access,
        libc::SYS_getpid,
        libc::SYS_getppid,
        libc::SYS_getuid,
        libc::SYS_geteuid,
        libc::SYS_getgid,
        libc::SYS_getegid,
        libc::SYS_getpgrp,
        libc::SYS_getpgid,
        libc::SYS_getcwd,
        libc::SYS_uname,
        libc::SYS_getrandom,
        libc::SYS_fcntl,
        libc::SYS_dup,
        libc::SYS_dup2,
        libc::SYS_dup3,
        libc::SYS_readlink,
        libc::SYS_getgroups,
        libc::SYS_getrlimit,
        libc::SYS_arch_prctl,
        libc::SYS_set_tid_address,
        libc::SYS_set_robust_list,
        libc::SYS_prlimit64,
        libc::SYS_rseq,
        libc::SYS_newfstatat,
        libc::SYS_openat,
        libc::SYS_readlinkat,
        libc::SYS_execve,
        libc::SYS_exit,
        libc::SYS_exit_group,
        libc::SYS_futex,
        libc::SYS_clock_gettime,
        libc::SYS_writev,
        libc::SYS_faccessat,
        libc::SYS_faccessat2,
        libc::SYS_getdents64,
        libc::SYS_mremap,
        libc::SYS_madvise,
        libc::SYS_statx,
    ] {
        instruction(EQUAL, 0, 1, syscall as u32)?;
        instruction(RETURN, 0, 0, libc::SECCOMP_RET_ALLOW)?;
    }
    instruction(RETURN, 0, 0, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32)?;
    file.rewind()?;
    Ok(file)
}

#[cfg(not(all(target_arch = "x86_64", target_pointer_width = "64")))]
fn filter() -> io::Result<File> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "plugin sandbox requires x86-64 Linux",
    ))
}

// This CLI path runs before any worker threads. bwrap can pass through inherited
// descriptors, so refuse even one extra descriptor that would survive exec.
fn check_descriptors() -> io::Result<()> {
    for entry in std::fs::read_dir("/proc/self/fdinfo")? {
        let entry = entry?;
        if matches!(entry.file_name().to_str(), Some("0" | "1" | "2")) {
            continue;
        }
        let info = std::fs::read_to_string(entry.path())?;
        let flags = info
            .lines()
            .find_map(|s| s.strip_prefix("flags:"))
            .and_then(|s| i32::from_str_radix(s.trim(), 8).ok());
        if !flags.is_some_and(|bits| bits & libc::O_CLOEXEC != 0) {
            return Err(io::Error::other("cannot isolate inherited file descriptor"));
        }
    }
    Ok(())
}

fn command(script: &str) -> io::Result<Command> {
    let mut cmd = Command::new("/usr/bin/prlimit");
    cmd.env_clear()
        .current_dir("/")
        .stdin(filter()?)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .args([
            "--as=134217728",
            "--cpu=1",
            "--nofile=32",
            "--fsize=0",
            "--core=0",
            "--",
            "/usr/bin/bwrap",
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--new-session",
            "--die-with-parent",
            "--clearenv",
            "--cap-drop",
            "ALL",
            "--ro-bind",
            "/bin/sh",
            "/bin/sh",
            "--ro-bind",
            "/lib64/ld-linux-x86-64.so.2",
            "/lib64/ld-linux-x86-64.so.2",
        ]);
    // Bind individual runtime files only. Missing required libraries fail at exec.
    for dir in ["/usr/lib", "/lib/x86_64-linux-gnu", "/lib64"] {
        for name in [
            "libc.so.6",
            "libreadline.so.8",
            "libncursesw.so.6",
            "libtinfo.so.6",
        ] {
            let path = format!("{dir}/{name}");
            if std::path::Path::new(&path).is_file() {
                cmd.args(["--ro-bind", &path, &path]);
            }
        }
    }
    // bwrap consumes the filter on stdin. PID 1 cannot spawn descendants.
    cmd.args([
        "--remount-ro",
        "/",
        "--chdir",
        "/",
        "--as-pid-1",
        "--seccomp",
        "0",
        "--",
        "/bin/sh",
        "-c",
        "--",
        script,
    ]);
    crate::clock::die_with_parent(&mut cmd);
    Ok(cmd)
}

fn collect(child: &mut Child, deadline: Instant) -> io::Result<Vec<u8>> {
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("missing piped producer stdout"))?;
    fcntl_setfl(&stdout, fcntl_getfl(&stdout)? | OFlags::NONBLOCK)?;
    let mut data = Vec::new();
    let mut bytes = [0; 1024];
    while Instant::now() < deadline {
        match stdout.read(&mut bytes) {
            Ok(0) => {
                if let Some(status) = child.try_wait()? {
                    return if status.success() {
                        Ok(data)
                    } else {
                        Err(io::Error::other(format!(
                            "sandbox or producer failed ({status}); check /usr/bin/bwrap, user namespaces, seccomp, shell libraries and resource limits"
                        )))
                    };
                }
            }
            Ok(n) => {
                if data.len() + n > OUTPUT_LIMIT {
                    return Err(io::Error::other("plugin stdout exceeds 8 KiB"));
                }
                data.extend_from_slice(&bytes[..n]);
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
            Err(e) => return Err(e),
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "plugin exceeded 3 seconds",
    ))
}

pub(super) fn produce(script: &str) -> Result<Vec<u8>, String> {
    let mut child = check_descriptors()
        .and_then(|()| command(script))
        .and_then(|mut cmd| cmd.spawn())
        .map_err(|e| format!("cannot start plugin sandbox with /usr/bin/prlimit: {e}"))?;
    let result = collect(&mut child, Instant::now() + TIMEOUT);
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(all(target_arch = "x86_64", target_pointer_width = "64"))]
    fn sandbox_uses_only_fixed_mounts_and_literal_source() {
        let cmd = command("--share-net").unwrap();
        let args: Vec<_> = cmd.get_args().map(|s| s.to_str().unwrap()).collect();
        assert_eq!(cmd.get_program(), "/usr/bin/prlimit");
        assert!(args.ends_with(&["--seccomp", "0", "--", "/bin/sh", "-c", "--", "--share-net"]));
        for required in [
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--clearenv",
            "--remount-ro",
            "--cpu=1",
            "--as=134217728",
        ] {
            assert!(args.contains(&required));
        }
        for window in args.windows(3).filter(|w| w[0] == "--ro-bind") {
            assert_eq!(window[1], window[2]);
            assert!(matches!(
                window[1].rsplit('/').next().unwrap(),
                "sh" | "ld-linux-x86-64.so.2"
                    | "libc.so.6"
                    | "libreadline.so.8"
                    | "libncursesw.so.6"
                    | "libtinfo.so.6"
            ));
        }
    }

    #[test]
    #[ignore = "requires working bubblewrap, user namespaces and the x86-64 shell runtime"]
    fn sandbox_runs_example_and_refuses_failed_or_excessive_producers() {
        let output = produce(include_str!("../../../examples/plugins/focus.sh")).unwrap();
        let args = super::super::arguments("local.test", &output).unwrap();
        assert_eq!(args[9], "60%");
        let request = super::super::produce_request(
            include_str!("../../../examples/plugins/practice.sh"),
            None,
            produce,
        )
        .unwrap();
        assert_eq!(&request[7..], ["Piano practice", "3 of 5 pieces", "60%"]);
        let activity = r#"# kanade-sdk v1 island
kanade_island book 'Read "A\B"'"#;
        let request = super::super::produce_request(activity, None, produce).unwrap();
        assert_eq!(request[6], r#"Read "A\B""#);
        let isolation = r#"
            test -z "$HOME$WAYLAND_DISPLAY$DISPLAY$XDG_RUNTIME_DIR$DBUS_SESSION_BUS_ADDRESS" || exit 1
            for p in /proc /home /run /tmp /dev /etc /sys; do test ! -e "$p" || exit 1; done
            printf ok"#;
        assert_eq!(produce(isolation).unwrap(), b"ok");
        assert!(produce("printf ok; exit 9").is_err());
        assert!(produce("printf '%9000s' a").unwrap_err().contains("8 KiB"));
        assert!(produce("while :; do :; done").is_err());
    }
}
