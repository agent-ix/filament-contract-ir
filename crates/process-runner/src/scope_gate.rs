//! Parent side of the private readiness gate for memory-scoped launches.

use std::{
    io::{self, Read, Write},
    os::unix::{net::UnixStream, process::ExitStatusExt},
    process::ExitStatus,
    thread,
    time::Duration,
};

use ix_trace_rs::implements;

use crate::{
    memory::{ManagerStop, PreflightError},
    root_worker::RootWorkerControl,
    scope_gate_wire::{
        GRANT, READY, READY_MESSAGE_LEN, RELEASE, ROOT_GRANT, ROOT_WORKER_GRANT, TARGET_STATUS,
        TARGET_STATUS_LEN,
    },
};

pub(super) struct ScopeGate(UnixStream);

impl ScopeGate {
    #[implements("FR-028-AC-21", "FR-045-AC-3")]
    pub(super) fn authorize<T>(
        self,
        stop: ManagerStop<'_>,
        confirm: impl FnOnce(u32) -> Result<T, PreflightError>,
    ) -> Result<T, PreflightError> {
        self.grant(stop, GRANT, confirm).map(|(scope, _, _)| scope)
    }

    pub(super) fn authorize_root<T>(
        self,
        stop: ManagerStop<'_>,
        confirm: impl FnOnce(u32) -> Result<T, PreflightError>,
    ) -> Result<(T, RootGate), PreflightError> {
        self.grant(stop, ROOT_GRANT, confirm)
            .map(|(scope, waiter, socket)| (scope, RootGate::new(waiter, socket)))
    }

    pub(super) fn authorize_worker<T>(
        self,
        stop: ManagerStop<'_>,
        worker: &RootWorkerControl,
        confirm: impl FnOnce(u32) -> Result<T, PreflightError>,
    ) -> Result<(T, RootGate), PreflightError> {
        let (scope, waiter, socket) = self.grant(stop, ROOT_WORKER_GRANT, confirm)?;
        worker.grant(&socket, stop)?;
        Ok((scope, RootGate::new(waiter, socket)))
    }

    fn grant<T>(
        mut self,
        stop: ManagerStop<'_>,
        grant: u8,
        confirm: impl FnOnce(u32) -> Result<T, PreflightError>,
    ) -> Result<(T, u32, UnixStream), PreflightError> {
        self.0.set_nonblocking(true).map_err(PreflightError::Host)?;
        let mut message = [0; READY_MESSAGE_LEN];
        let mut received = 0;
        loop {
            stop.check().map_err(PreflightError::Stop)?;
            match self.0.read(&mut message[received..]) {
                Ok(count) if count > 0 => {
                    received += count;
                    if received == message.len() {
                        if message[0] != READY {
                            return Err(PreflightError::Host(io::Error::other(
                                "memory scope waiter sent an invalid readiness message",
                            )));
                        }
                        let waiter = u32::from_le_bytes(message[1..].try_into().map_err(|_| {
                            PreflightError::Host(io::Error::other(
                                "memory scope waiter sent an invalid process identity",
                            ))
                        })?);
                        if waiter == 0 {
                            return Err(PreflightError::Host(io::Error::other(
                                "memory scope waiter sent an invalid process identity",
                            )));
                        }
                        let scope = confirm(waiter)?;
                        stop.check().map_err(PreflightError::Stop)?;
                        self.0.write_all(&[grant]).map_err(PreflightError::Host)?;
                        return Ok((scope, waiter, self.0));
                    }
                }
                Ok(_) => {
                    return Err(PreflightError::Host(io::Error::other(
                        "memory scope waiter exited or did not send readiness",
                    )));
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(20));
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(PreflightError::Host(error)),
            }
        }
    }
}

pub(super) struct RootGate {
    pub(super) waiter: u32,
    socket: UnixStream,
    message: [u8; TARGET_STATUS_LEN],
    received: usize,
    status: Option<ExitStatus>,
    released: bool,
}

impl RootGate {
    fn new(waiter: u32, socket: UnixStream) -> Self {
        Self {
            waiter,
            socket,
            message: [0; TARGET_STATUS_LEN],
            received: 0,
            status: None,
            released: false,
        }
    }

    pub(super) fn is_released(&self) -> bool {
        self.released
    }

    pub(super) fn poll_status(&mut self) -> io::Result<bool> {
        if self.status.is_some() {
            return Ok(true);
        }
        match self.socket.read(&mut self.message[self.received..]) {
            Ok(0) => Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "proof root waiter did not report target status",
            )),
            Ok(count) => {
                self.received += count;
                if self.received < self.message.len() {
                    return Ok(false);
                }
                let raw =
                    i32::from_le_bytes(self.message[1..].try_into().expect("fixed status frame"));
                let status = ExitStatus::from_raw(raw);
                let signalled = raw & 0xff00 == 0
                    && status
                        .signal()
                        .is_some_and(|signal| (1..=64).contains(&signal));
                if self.message[0] != TARGET_STATUS
                    || raw & !0xffff != 0
                    || !(raw & 0xff == 0 || signalled)
                {
                    return Err(io::Error::other("invalid proof root target status"));
                }
                self.status = Some(status);
                Ok(true)
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn release(&mut self) -> io::Result<()> {
        self.socket.write_all(&[RELEASE])?;
        self.released = true;
        Ok(())
    }

    pub(super) fn completed_status(&mut self) -> io::Result<ExitStatus> {
        let Some(status) = self.status.filter(|_| self.released) else {
            return Err(io::Error::other(
                "proof root waiter did not complete its exchange",
            ));
        };
        match self.socket.read(&mut [0_u8; 1]) {
            Ok(0) => Ok(status),
            Ok(_) => Err(io::Error::other(
                "proof root waiter sent trailing status data",
            )),
            Err(error) => Err(error),
        }
    }
}

#[cfg(target_os = "linux")]
pub(super) use linux::prepare;

#[cfg(target_os = "linux")]
#[allow(unsafe_code)] // Passing inherited descriptors requires a pre-exec hook.
mod linux {
    use std::{
        ffi::CStr,
        fs::File,
        io::{self, Seek, Write},
        os::{
            fd::AsRawFd,
            unix::{ffi::OsStrExt, net::UnixStream, process::CommandExt},
        },
        process::Command,
    };

    use rustix::{
        fs::{fcntl_add_seals, memfd_create, MemfdFlags, SealFlags},
        io::{fcntl_setfd, Errno, FdFlags},
    };

    use super::ScopeGate;

    pub(crate) fn prepare(
        scope: Option<Command>,
        target: &Command,
        clear_environment: bool,
    ) -> io::Result<(Command, ScopeGate)> {
        let mut image = memfd(c"scope-waiter", true)?;
        image.write_all(include_bytes!(concat!(env!("OUT_DIR"), "/scope-waiter")))?;
        seal(&image)?;
        // exec rejects an inode while any descriptor still has it open for writing.
        let executable = File::open(format!("/proc/self/fd/{}", image.as_raw_fd()))?;
        drop(image);

        // Keep raw argv and environment changes out of systemd-run's argument expansion.
        let mut arguments = memfd(c"scope-arguments", false)?;
        let mut field = |bytes: &[u8]| {
            if bytes.contains(&0) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "memory scope target contains an interior nul byte",
                ));
            }
            arguments.write_all(bytes)?;
            arguments.write_all(&[0])
        };
        field(target.get_program().as_bytes())?;
        let argument_count = target.get_args().len();
        for argument in target.get_args() {
            field(argument.as_bytes())?;
        }
        for (key, value) in target.get_envs() {
            let mut environment = key.as_bytes().to_vec();
            if key.as_bytes().contains(&b'=') || environment.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "memory scope target has an invalid environment key",
                ));
            }
            if let Some(value) = value {
                environment.push(b'=');
                environment.extend_from_slice(value.as_bytes());
            }
            field(&environment)?;
        }
        arguments.rewind()?;
        seal(&arguments)?;

        let (parent, child) = UnixStream::pair()?;
        let path = format!("/proc/self/fd/{}", executable.as_raw_fd());
        let mut command = match scope {
            Some(mut command) => {
                command.arg(path);
                command
            }
            None => Command::new(path),
        };
        command.args([
            executable.as_raw_fd().to_string(),
            arguments.as_raw_fd().to_string(),
            child.as_raw_fd().to_string(),
            argument_count.to_string(),
            clear_environment.to_string(),
        ]);
        if let Some(directory) = target.get_current_dir() {
            command.current_dir(directory);
        }
        // SAFETY: Only the forked child runs these async-signal-safe fcntl operations.
        // The closure owns the descriptors through spawn. The parent endpoint remains
        // CLOEXEC, so the waiter cannot hold open its own source of grants.
        unsafe {
            command.pre_exec(move || {
                fcntl_setfd(&executable, FdFlags::empty())?;
                fcntl_setfd(&arguments, FdFlags::empty())?;
                fcntl_setfd(&child, FdFlags::empty())?;
                Ok(())
            });
        }
        Ok((command, ScopeGate(parent)))
    }

    fn memfd(name: &CStr, executable: bool) -> io::Result<File> {
        let flags = MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING;
        let fd = if executable {
            memfd_create(name, flags | MemfdFlags::EXEC).or_else(|error| match error {
                // Linux before 6.3 has executable memfds without the explicit flag.
                Errno::INVAL => memfd_create(name, flags),
                error => Err(error),
            })?
        } else {
            memfd_create(name, flags)?
        };
        Ok(File::from(fd))
    }

    fn seal(file: &File) -> io::Result<()> {
        fcntl_add_seals(
            file,
            SealFlags::WRITE | SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL,
        )?;
        Ok(())
    }
}

#[cfg(not(target_os = "linux"))]
pub(super) fn prepare(
    _scope: Option<std::process::Command>,
    _target: &std::process::Command,
    _clear_environment: bool,
) -> io::Result<(std::process::Command, ScopeGate)> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "memory scope launch requires Linux",
    ))
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use std::{
        ffi::OsStr,
        fs,
        os::unix::ffi::OsStrExt,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    use filament_exact::{Cancel, CancelCause};
    use ix_trace_rs::trace;

    use super::*;
    use crate::memory::{fresh_memory_unit, PreflightStop};

    fn deadline() -> Option<Instant> {
        Some(Instant::now() + Duration::from_secs(5))
    }

    #[trace("FR-028-AC-21", "FR-045-AC-3", "TC-039", "TC-059")]
    #[test]
    fn scope_gate_cancelled_before_readiness_never_grants() {
        let (parent, mut waiter) = UnixStream::pair().unwrap();
        let cancel = Cancel::new();
        cancel.cancel(CancelCause::Requested);
        let result = ScopeGate(parent)
            .authorize(ManagerStop::outside_proof(&cancel, deadline()), |_| {
                panic!("cancellation before READY must prevent policy confirmation")
            });
        assert!(matches!(
            result,
            Err::<(), _>(PreflightError::Stop(PreflightStop::Cancelled(
                CancelCause::Requested
            )))
        ));
        assert_eq!(waiter.read(&mut [0]).unwrap(), 0, "waiter receives EOF");
    }

    #[trace("FR-028-AC-21", "FR-045-AC-3", "TC-039", "TC-059")]
    #[test]
    fn scope_gate_cancelled_after_readiness_never_execs_the_target() {
        let marker = std::env::temp_dir().join(fresh_memory_unit());
        let mut target = Command::new("/usr/bin/touch");
        target.arg(&marker);
        let (mut command, gate) = prepare(None, &target, false).unwrap();
        let mut launcher = command.spawn().unwrap();
        let expected_waiter_pid = launcher.id();
        let cancel = Cancel::new();
        let result = gate.authorize(
            ManagerStop::outside_proof(&cancel, deadline()),
            |waiter_pid| {
                // This closure runs only after the real waiter sends READY.
                assert_eq!(waiter_pid, expected_waiter_pid);
                cancel.cancel(CancelCause::Requested);
                Ok(())
            },
        );
        assert!(matches!(
            result,
            Err(PreflightError::Stop(PreflightStop::Cancelled(
                CancelCause::Requested
            )))
        ));
        assert!(!launcher.wait().unwrap().success());
        assert!(!marker.exists());
    }

    #[trace("FR-028-AC-21", "FR-045-AC-3", "TC-039", "TC-059")]
    #[test]
    fn scope_gate_disconnection_never_execs_the_target() {
        let marker = std::env::temp_dir().join(fresh_memory_unit());
        let mut target = Command::new("/usr/bin/touch");
        target.arg(&marker);
        let (mut command, mut gate) = prepare(None, &target, false).unwrap();
        let mut waiter = command.spawn().unwrap();
        gate.0
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut message = [0; READY_MESSAGE_LEN];
        gate.0.read_exact(&mut message).unwrap();
        assert_eq!(message[0], READY);
        drop(gate);
        assert!(!waiter.wait().unwrap().success());
        assert!(!marker.exists());
    }

    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    #[test]
    fn root_scope_gate_holds_the_sentinel_and_does_not_inherit_the_channel() {
        for (script, code, signal) in [
            (
                r#"for fd in /proc/self/fd/*; do
                       case "$fd" in */0|*/1|*/2) ;; *) test ! -e "$fd" || exit 90 ;; esac
                   done
                   exit 23"#,
                Some(23),
                None,
            ),
            ("kill -TERM $$", None, Some(15)),
        ] {
            let mut target = Command::new("/bin/sh");
            target.args(["-c", script]);
            let (mut command, gate) = prepare(None, &target, true).unwrap();
            let mut waiter = command.spawn().unwrap();
            drop(command);
            let cancel = Cancel::new();
            let clock = ManagerStop::outside_proof(&cancel, deadline());
            let expected_pid = waiter.id();
            let (_, mut gate) = gate
                .authorize_root(clock, |pid| {
                    assert_eq!(pid, expected_pid);
                    Ok(())
                })
                .unwrap();
            while !gate.poll_status().unwrap() {
                clock.check().unwrap();
                thread::sleep(Duration::from_millis(10));
            }
            assert!(waiter.try_wait().unwrap().is_none());
            assert!(gate.completed_status().is_err());
            gate.release().unwrap();
            assert!(waiter.wait().unwrap().success());
            let status = gate.completed_status().unwrap();
            assert_eq!(status.code(), code);
            assert_eq!(status.signal(), signal);
        }
    }

    #[trace("FSpec-FR-833-AC-27")]
    #[test]
    fn root_scope_gate_refuses_malformed_or_trailing_status_frames() {
        for (tag, trailing) in [(0, false), (TARGET_STATUS, true)] {
            let (parent, mut peer) = UnixStream::pair().unwrap();
            let mut gate = RootGate {
                waiter: 42,
                socket: parent,
                message: [0; TARGET_STATUS_LEN],
                received: 0,
                status: None,
                released: false,
            };
            peer.write_all(&[tag, 0, 0, 0, 0]).unwrap();
            if trailing {
                peer.write_all(&[0]).unwrap();
                assert!(gate.poll_status().unwrap());
                gate.release().unwrap();
                assert!(gate.completed_status().is_err());
            } else {
                assert!(gate.poll_status().is_err());
            }
        }
    }

    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    #[test]
    fn root_worker_gate_transfers_a_real_socket_and_waiter_does_not_hold_it_open() {
        use crate::proof::{ProofBudget, ProofCeilings};
        use std::num::NonZeroU64;

        if !crate::scope_gate_wire::WORKER_ABI {
            return;
        }
        let cancel = Cancel::new();
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            deadline(),
            None,
            &cancel,
        );
        let (handoff, activation) = budget
            .prepare_root_worker(NonZeroU64::new(4096).unwrap())
            .unwrap();
        let mut target = Command::new(std::env::current_exe().unwrap());
        target.args([
            "--ignored",
            "--exact",
            "scope_gate::tests::root_worker_target_fixture",
        ]);
        let (mut command, gate) = prepare(None, &target, true).unwrap();
        let mut waiter = command.stdout(Stdio::null()).spawn().unwrap();
        drop(command);
        let stop = ManagerStop::outside_proof(&cancel, Some(budget.deadline()));
        let expected = waiter.id();
        let (_, mut gate) = gate
            .authorize_worker(stop, &handoff.control, |pid| {
                assert_eq!(pid, expected);
                assert_eq!(budget.memory().live(), 4096);
                Ok(())
            })
            .unwrap();
        let (mut peer, headroom) = activation.wait().unwrap().into_parts();
        assert_eq!(headroom.bound(), 4096);
        let packet = headroom.reserve(4096).unwrap();
        assert!(headroom.reserve(1).is_err());
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        peer.set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        peer.write_all(b"private endpoint\n").unwrap();
        peer.shutdown(std::net::Shutdown::Write).unwrap();
        let mut received = [0; 16];
        peer.read_exact(&mut received).unwrap();
        assert_eq!(&received, b"private endpoint");
        assert_eq!(peer.read(&mut [0u8; 1]).unwrap(), 0);
        while !gate.poll_status().unwrap() {
            stop.check().unwrap();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(waiter.try_wait().unwrap().is_none());
        gate.release().unwrap();
        assert!(waiter.wait().unwrap().success());
        assert_eq!(gate.completed_status().unwrap().code(), Some(0));
        drop(headroom);
        drop(peer);
        assert_eq!(budget.memory().live(), 4096);
        drop(packet);
        assert_eq!(budget.memory().live(), 0);
    }

    #[test]
    #[ignore = "private exec fixture invoked by root worker gate tests"]
    #[allow(unsafe_code)]
    fn root_worker_target_fixture() {
        let fd = std::env::var(crate::root_worker::ROOT_WORKER_FD_ENV)
            .unwrap()
            .parse()
            .unwrap();
        // SAFETY: the test invokes this fixture only as the gated worker, before it spawns a child.
        let mut stream = unsafe { crate::root_worker::adopt_root_worker_endpoint(fd) }.unwrap();
        let path = format!("/proc/self/fd/{fd}");
        let endpoint = fs::read_link(&path).unwrap();
        let descendant = Command::new("/usr/bin/readlink")
            .arg(&path)
            .output()
            .unwrap();
        if descendant.status.success() {
            assert_ne!(
                descendant.stdout.strip_suffix(b"\n").unwrap(),
                endpoint.as_os_str().as_bytes()
            );
        }
        let mut request = [0; 17];
        stream.read_exact(&mut request).unwrap();
        assert_eq!(&request, b"private endpoint\n");
        stream.write_all(&request[..16]).unwrap();
    }

    #[trace("FSpec-FR-833-AC-27")]
    #[test]
    fn root_worker_gate_closes_both_peers_when_scope_confirmation_is_refused() {
        use crate::{
            proof::{ProofBudget, ProofCeilings},
            root_worker::RootWorkerActivationError,
        };
        use std::num::NonZeroU64;

        if !crate::scope_gate_wire::WORKER_ABI {
            return;
        }
        let cancel = Cancel::new();
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            deadline(),
            None,
            &cancel,
        );
        let (handoff, activation) = budget
            .prepare_root_worker(NonZeroU64::new(4096).unwrap())
            .unwrap();
        let marker = std::env::temp_dir().join(fresh_memory_unit());
        let mut target = Command::new("/usr/bin/touch");
        target.arg(&marker);
        let (mut command, gate) = prepare(None, &target, true).unwrap();
        let mut waiter = command.spawn().unwrap();
        drop(command);
        let stop = ManagerStop::outside_proof(&cancel, Some(budget.deadline()));
        let denied = gate.authorize_worker(stop, &handoff.control, |_| {
            Err::<(), _>(PreflightError::Host(io::Error::other("scope refused")))
        });
        assert!(
            matches!(denied, Err(PreflightError::Host(error)) if error.to_string() == "scope refused")
        );
        drop(handoff);
        assert!(matches!(
            activation.wait(),
            Err(RootWorkerActivationError::NotGranted)
        ));
        assert!(!waiter.wait().unwrap().success());
        assert!(!marker.exists());
        assert_eq!(budget.memory().live(), 0);
    }

    #[trace("FR-028-AC-21", "FR-045-AC-3", "TC-039", "TC-059")]
    #[test]
    fn scope_gate_exec_preserves_target_arguments_environment_and_stdio() {
        let raw = b"${HOME} \t\xff";
        let mut target = Command::new("/usr/bin/printf");
        target.args([
            OsStr::new("<%s><%s>"),
            OsStr::from_bytes(raw),
            OsStr::new(""),
        ]);
        let (mut command, gate) = prepare(None, &target, false).unwrap();
        let child = command.stdout(Stdio::piped()).spawn().unwrap();
        gate.authorize(
            ManagerStop::outside_proof(&Cancel::new(), deadline()),
            |_| Ok(()),
        )
        .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, [b"<", raw as &[u8], b"><>"].concat());

        let mut target = Command::new("/usr/bin/env");
        target
            .env("SCOPE_GATE_VALUE", OsStr::from_bytes(raw))
            .env_remove("PATH");
        let (mut command, gate) = prepare(None, &target, false).unwrap();
        let child = command.stdout(Stdio::piped()).spawn().unwrap();
        gate.authorize(
            ManagerStop::outside_proof(&Cancel::new(), deadline()),
            |_| Ok(()),
        )
        .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let mut lines = output.stdout.split(|&byte| byte == b'\n');
        assert!(!lines.clone().any(|line| line.starts_with(b"PATH=")));
        assert!(lines.any(|line| line == [b"SCOPE_GATE_VALUE=", raw as &[u8]].concat()));

        let dir = std::env::temp_dir().join(fresh_memory_unit());
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("relative"), b"cwd ").unwrap();
        let mut target = Command::new("/bin/cat");
        target.args(["relative", "-"]).current_dir(&dir);
        let (mut command, gate) = prepare(None, &target, false).unwrap();
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        gate.authorize(
            ManagerStop::outside_proof(&Cancel::new(), deadline()),
            |_| Ok(()),
        )
        .unwrap();
        child.stdin.take().unwrap().write_all(b"stdin").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"cwd stdin");
        fs::remove_dir_all(dir).unwrap();
    }
}
