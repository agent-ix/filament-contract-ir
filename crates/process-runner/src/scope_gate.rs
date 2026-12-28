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
    root_worker::{PendingWorkerActivation, RootWorkerControl},
    scope_gate_wire::{
        BootstrapFailure, CONFINED_READY, CONFINEMENT_FAILURE, GRANT, READY, READY_MESSAGE_LEN,
        RELEASE, ROOT_CONFINED_GRANT, ROOT_CONFINED_STDIO_GRANT, ROOT_GRANT, ROOT_WORKER_GRANT,
        TARGET_STATUS, TARGET_STATUS_LEN,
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
            .map(|(scope, waiter, socket)| (scope, RootGate::new(waiter, socket, false)))
    }

    pub(super) fn authorize_worker<T>(
        self,
        stop: ManagerStop<'_>,
        worker: &RootWorkerControl,
        confirm: impl FnOnce(u32) -> Result<T, PreflightError>,
    ) -> Result<(T, RootGate), PreflightError> {
        let grant = match (worker.confined, worker.stdio) {
            (false, false) => ROOT_WORKER_GRANT,
            (true, false) => ROOT_CONFINED_GRANT,
            (true, true) => ROOT_CONFINED_STDIO_GRANT,
            (false, true) => {
                return Err(PreflightError::Host(io::Error::other(
                    "proof worker stdio requires confinement",
                )))
            }
        };
        let (scope, waiter, socket) = self.grant(stop, grant, confirm)?;
        let activation = worker.grant(&socket, stop)?;
        let mut gate = RootGate::new(waiter, socket, worker.confined);
        gate.activation = activation;
        Ok((scope, gate))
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
    confined: bool,
    confined_ready: bool,
    confinement_failure: Option<BootstrapFailure>,
    activation: Option<PendingWorkerActivation>,
}

impl RootGate {
    fn new(waiter: u32, socket: UnixStream, confined: bool) -> Self {
        Self {
            waiter,
            socket,
            message: [0; TARGET_STATUS_LEN],
            received: 0,
            status: None,
            released: false,
            confined,
            confined_ready: false,
            confinement_failure: None,
            activation: None,
        }
    }

    pub(super) fn is_released(&self) -> bool {
        self.released
    }

    pub(super) fn confined_ready(&self) -> bool {
        self.confined_ready
    }

    pub(super) fn confinement_failure(&self) -> Option<BootstrapFailure> {
        self.confinement_failure
    }

    pub(super) fn discard_pending_activation(&mut self) {
        self.activation.take();
    }

    #[cfg(test)]
    fn poll_worker_status(&mut self, stop: ManagerStop<'_>) -> Result<bool, PreflightError> {
        self.poll_worker_status_with_ceiling(stop, None)
    }

    pub(super) fn poll_worker_status_with_ceiling(
        &mut self,
        stop: ManagerStop<'_>,
        ceiling: Option<crate::memory::ProofMemoryCeiling>,
    ) -> Result<bool, PreflightError> {
        let reported = self.poll_status().map_err(|error| {
            self.discard_pending_activation();
            PreflightError::Host(error)
        })?;
        if self.confined_ready {
            if let Some(activation) = self.activation.take() {
                activation.publish_confined(stop, ceiling)?;
            }
        }
        Ok(reported)
    }

    /// Recheck the pre-readiness frame after waitid observes the waiter exit.
    /// The exited peer cannot write more bytes. A stalled read does not extend the deadline.
    pub(super) fn confinement_failure_after_exit(&mut self) -> Option<BootstrapFailure> {
        if !self.confined || self.confined_ready || self.released {
            return None;
        }
        while self.confinement_failure.is_none() {
            let received = self.received;
            if self.poll_status().is_err() || self.received <= received || self.confined_ready {
                break;
            }
        }
        self.confinement_failure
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
                if self.confined && !self.confined_ready && self.message[0] == CONFINEMENT_FAILURE {
                    let failure = BootstrapFailure::decode(
                        self.message[1..].try_into().expect("fixed status frame"),
                    )
                    .ok_or_else(|| io::Error::other("invalid confinement failure report"))?;
                    self.confinement_failure = Some(failure);
                    return Err(failure.diagnostic());
                }
                if self.confined && !self.confined_ready {
                    if self.message[0] != CONFINED_READY || raw != 0 {
                        return Err(io::Error::other(
                            "proof worker exited without trusted confinement readiness",
                        ));
                    }
                    self.confined_ready = true;
                    self.received = 0;
                    return Ok(false);
                }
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
        os::unix::{ffi::OsStrExt, fs::DirBuilderExt},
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
                confined: false,
                confined_ready: false,
                confinement_failure: None,
                activation: None,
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

    #[test]
    fn confined_gate_preserves_failure_written_after_last_poll() {
        use crate::scope_gate_wire::BootstrapStage;

        let (parent, mut peer) = UnixStream::pair().unwrap();
        parent.set_nonblocking(true).unwrap();
        let mut gate = RootGate {
            waiter: 42,
            socket: parent,
            message: [0; TARGET_STATUS_LEN],
            received: 0,
            status: None,
            released: false,
            confined: true,
            confined_ready: false,
            confinement_failure: None,
            activation: None,
        };
        assert!(!gate.poll_status().unwrap());
        peer.write_all(&[CONFINEMENT_FAILURE]).unwrap();
        assert!(!gate.poll_status().unwrap());
        let failure = BootstrapFailure::at(
            BootstrapStage::ChildSeccomp,
            &io::Error::from_raw_os_error(1),
        );
        peer.write_all(&failure.encode()).unwrap();
        drop(peer);
        assert_eq!(gate.confinement_failure_after_exit(), Some(failure));
        assert_eq!(failure.error().raw_os_error(), Some(1));
        assert!(!gate.confined_ready());
    }

    #[test]
    fn confined_gate_rejects_invalid_failure_frame_and_keeps_unsupported_typed() {
        use crate::scope_gate_wire::BootstrapStage;

        let facility = io::Error::new(io::ErrorKind::Unsupported, "Landlock ABI");
        let failure = BootstrapFailure::at(BootstrapStage::LandlockRules, &facility);
        let wire = failure.encode();
        let decoded = BootstrapFailure::decode(wire).unwrap();
        assert_eq!(decoded.stage, BootstrapStage::LandlockRules);
        assert_eq!(decoded.error().kind(), io::ErrorKind::Unsupported);
        assert_eq!(decoded.error().raw_os_error(), None);
        assert!(BootstrapFailure::decode([0, wire[1], 0, 0]).is_none());
        assert!(BootstrapFailure::decode([wire[0], wire[1], 1, 0]).is_none());
    }

    fn bootstrapping_worker_gate(
        mut handoff: crate::root_worker::RootWorkerHandoff<'_>,
        stop: ManagerStop<'_>,
    ) -> (RootGate, UnixStream, ConfinedFixture) {
        let fixture = ConfinedFixture::new();
        let confinement = fixture.confinement();
        handoff.control.confined = true;
        handoff.control.output = Some(confinement.output.claim().unwrap());
        let (supervisor, mut waiter) = UnixStream::pair().unwrap();
        let mut ready = [0; READY_MESSAGE_LEN];
        ready[0] = READY;
        ready[1..].copy_from_slice(&42_u32.to_le_bytes());
        waiter.write_all(&ready).unwrap();
        let (_, gate) = ScopeGate(supervisor)
            .authorize_worker(stop, &handoff.control, |_| Ok(()))
            .unwrap();
        (gate, waiter, fixture)
    }

    #[test]
    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    fn confined_worker_activation_waits_for_complete_trusted_readiness() {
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
        let stop = ManagerStop::outside_proof(&cancel, Some(budget.deadline()));
        let (mut gate, mut waiter, _fixture) = bootstrapping_worker_gate(handoff, stop);
        assert!(activation.is_waiting());
        assert!(!gate.poll_worker_status(stop).unwrap());
        waiter.write_all(&[CONFINED_READY, 0]).unwrap();
        assert!(!gate.poll_worker_status(stop).unwrap());
        assert!(activation.is_waiting());
        waiter.write_all(&[0; 3]).unwrap();
        let ceiling = crate::memory::proof_memory_ceiling(16 * 1024 * 1024 + 1).unwrap();
        assert!(!gate
            .poll_worker_status_with_ceiling(stop, Some(ceiling))
            .unwrap());
        assert!(gate.confined_ready());
        let peer = activation.wait().unwrap();
        assert_eq!(peer.confirmed_memory_ceiling(), Some(ceiling));
        assert!(!gate.poll_worker_status(stop).unwrap());
        drop(peer);
        assert_eq!(budget.memory().live(), 0);
    }

    #[test]
    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    fn confined_worker_activation_refuses_failed_stopped_and_abandoned_bootstraps() {
        use crate::{
            proof::{ProofBudget, ProofCeilings},
            root_worker::RootWorkerActivationError,
            scope_gate_wire::BootstrapStage,
        };
        use std::num::NonZeroU64;

        if !crate::scope_gate_wire::WORKER_ABI {
            return;
        }
        enum Case {
            Failure,
            Aborted,
            Cancelled,
            Abandoned,
        }
        for case in [
            Case::Failure,
            Case::Aborted,
            Case::Cancelled,
            Case::Abandoned,
        ] {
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
            let abort = activation.abort_handle();
            let stop = ManagerStop::outside_proof(&cancel, Some(budget.deadline()));
            let (mut gate, mut waiter, _fixture) = bootstrapping_worker_gate(handoff, stop);
            assert!(activation.is_waiting());
            if matches!(case, Case::Failure) {
                let failure = BootstrapFailure::at(
                    BootstrapStage::Namespaces,
                    &io::Error::from_raw_os_error(1),
                );
                let mut frame = [CONFINEMENT_FAILURE; TARGET_STATUS_LEN];
                frame[1..].copy_from_slice(&failure.encode());
                waiter.write_all(&frame).unwrap();
                assert!(matches!(
                    gate.poll_worker_status(stop),
                    Err(PreflightError::Host(_))
                ));
                assert!(matches!(
                    activation.wait(),
                    Err(RootWorkerActivationError::NotGranted)
                ));
            } else {
                waiter.write_all(&[CONFINED_READY, 0, 0, 0, 0]).unwrap();
                match case {
                    Case::Aborted => {
                        abort.request();
                        assert!(matches!(
                            gate.poll_worker_status(stop),
                            Err(PreflightError::Stop(PreflightStop::WorkerAborted))
                        ));
                        assert!(matches!(
                            activation.wait(),
                            Err(RootWorkerActivationError::Aborted)
                        ));
                    }
                    Case::Cancelled => {
                        abort.request();
                        cancel.cancel(CancelCause::Requested);
                        assert!(matches!(
                            gate.poll_worker_status(stop),
                            Err(PreflightError::Stop(PreflightStop::Cancelled(
                                CancelCause::Requested
                            )))
                        ));
                        assert!(
                            matches!(activation.wait(), Err(RootWorkerActivationError::Stopped(stop)) if std::ptr::eq(stop, budget.stopped().unwrap()))
                        );
                    }
                    Case::Abandoned => {
                        drop(activation);
                        assert!(matches!(
                            gate.poll_worker_status(stop),
                            Err(PreflightError::Stop(PreflightStop::WorkerAborted))
                        ));
                        assert!(abort.requested());
                    }
                    Case::Failure => unreachable!(),
                }
            }
            assert_eq!(budget.memory().live(), 0);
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

    struct ConfinedFixture {
        directory: std::path::PathBuf,
        listener: std::os::unix::net::UnixListener,
    }

    impl ConfinedFixture {
        fn new() -> Self {
            let directory = std::env::temp_dir().join(fresh_memory_unit());
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&directory)
                .unwrap();
            fs::create_dir(directory.join("work")).unwrap();
            fs::write(directory.join("work/source"), "read-only source").unwrap();
            let listener =
                std::os::unix::net::UnixListener::bind(directory.join("work/manager.sock"))
                    .unwrap();
            Self {
                directory,
                listener,
            }
        }

        fn command(&self) -> Command {
            let _client = UnixStream::connect(self.directory.join("work/manager.sock"))
                .expect("the supervisor can connect to the surrogate manager");
            let _server = self
                .listener
                .accept()
                .expect("the surrogate manager accepts the connection");
            let mut command = Command::new(std::env::current_exe().unwrap());
            command.args([
                "--ignored",
                "--exact",
                "scope_gate::tests::confined_root_worker_target",
            ]);
            command.current_dir(self.directory.join("work"));
            command
        }

        fn confinement(&self) -> crate::root_scope::RootWorkerConfinement {
            crate::root_scope::RootWorkerConfinement::prepare(
                &self.directory.join("work"),
                &[],
                &self.directory,
            )
            .unwrap()
        }
    }

    impl Drop for ConfinedFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    fn confined_fixture_response(
        peer: crate::root_worker::RootWorkerPeer,
    ) -> Option<crate::memory::ProofMemoryCeiling> {
        let ceiling = peer.confirmed_memory_ceiling();
        let (mut peer, _headroom) = peer.into_parts();
        peer.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut response = [0; 8];
        peer.read_exact(&mut response).unwrap();
        assert_eq!(&response, b"confined");
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        ceiling
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[trace("FSpec-FR-833-AC-28")]
    fn confined_worker_refuses_aliased_staging_and_replaced_output() {
        use crate::root_scope::RootWorkerConfinement;
        use std::os::unix::fs::symlink;

        let fixture = ConfinedFixture::new();
        let work = fixture.directory.join("work");
        let staging_alias = fixture.directory.join("alias");
        symlink(&work, &staging_alias).unwrap();
        assert_eq!(
            RootWorkerConfinement::prepare(&work, &[], &staging_alias)
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::InvalidInput,
        );
        let nonempty = fixture.confinement();
        let nonempty_path = nonempty.output_path().unwrap();
        assert!(fs::read_dir(nonempty_path).unwrap().next().is_none());
        fs::write(nonempty_path.join("unexpected"), b"nonempty").unwrap();
        assert_eq!(
            nonempty.output.claim().unwrap_err().kind(),
            io::ErrorKind::InvalidInput,
        );

        let confinement = fixture.confinement();
        let output = confinement.output_path().unwrap().to_owned();
        let renamed = fixture.directory.join("original-output");
        fs::rename(&output, &renamed).unwrap();
        fs::create_dir(&output).unwrap();
        assert!(confinement.output_path().is_err());
        assert_eq!(
            confinement.output.claim().unwrap_err().kind(),
            io::ErrorKind::InvalidInput,
        );
        assert!(renamed.is_dir());
    }

    #[test]
    #[trace("FSpec-FR-833-AC-28")]
    fn confined_worker_output_authority_is_consumed_once() {
        let fixture = ConfinedFixture::new();
        let confinement = fixture.confinement();
        thread::scope(|scope| {
            let first = scope.spawn(|| confinement.output.claim());
            let second = scope.spawn(|| confinement.output.claim());
            let results = [first.join().unwrap(), second.join().unwrap()];
            assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
            assert_eq!(
                results.into_iter().find_map(Result::err).unwrap().kind(),
                io::ErrorKind::AlreadyExists,
            );
        });
        assert!(confinement.output_path().unwrap().is_dir());
    }

    #[test]
    #[ignore = "requires Linux user, mount and PID namespaces, Landlock and seccomp"]
    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    fn confined_root_worker_namespace_live() {
        use crate::proof::{ProofBudget, ProofCeilings};
        use std::num::NonZeroU64;

        let fixture = ConfinedFixture::new();
        let cancel = Cancel::new();
        let until = Some(Instant::now() + Duration::from_secs(20));
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            until,
            None,
            &cancel,
        );
        let (mut handoff, activation) = budget
            .prepare_root_worker(NonZeroU64::new(4096).unwrap())
            .unwrap();
        handoff.control.confined = true;
        let confinement = fixture.confinement();
        handoff.control.output = Some(confinement.output.claim().unwrap());
        let target = fixture.command();
        let (mut command, gate) = prepare(None, &target, true).unwrap();
        let mut waiter = command.spawn().unwrap();
        drop(command);
        let stop = ManagerStop::outside_proof(&cancel, until);
        let (_, mut gate) = gate
            .authorize_worker(stop, &handoff.control, |_| Ok(()))
            .unwrap();
        assert!(activation.is_waiting());
        while !gate.poll_worker_status(stop).unwrap() {
            stop.check().unwrap();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(confined_fixture_response(activation.wait().unwrap()).is_none());
        assert!(gate.confined_ready());
        gate.release().unwrap();
        assert!(waiter.wait().unwrap().success());
        assert!(gate.completed_status().unwrap().success());
        assert_eq!(
            fs::read(fixture.directory.join("work/source")).unwrap(),
            b"read-only source"
        );
        assert!(confinement
            .output_path()
            .unwrap()
            .join("descendant")
            .is_file());
    }

    #[test]
    #[ignore = "requires Linux user, mount and PID namespaces, Landlock and seccomp"]
    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    fn confined_stdio_worker_namespace_live() {
        run_confined_stdio_worker_namespace(false);
    }

    #[test]
    #[ignore = "requires Linux user, mount and PID namespaces, Landlock and seccomp"]
    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    fn confined_phase_refuses_surviving_descendant_live() {
        run_confined_stdio_worker_namespace(true);
    }

    fn run_confined_stdio_worker_namespace(residual: bool) {
        use crate::proof::{ProofBudget, ProofCeilings};
        use std::num::NonZeroU64;

        let fixture = ConfinedFixture::new();
        let confinement = fixture.confinement();
        let cancel = Cancel::new();
        let until = Some(Instant::now() + Duration::from_secs(20));
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            until,
            None,
            &cancel,
        );
        let (mut handoff, activation) = budget
            .prepare_root_worker(NonZeroU64::new(4096).unwrap())
            .unwrap();
        handoff.control.confined = true;
        handoff.control.stdio = true;
        handoff.control.output = Some(confinement.output.claim().unwrap());
        let mut target = Command::new(std::env::current_exe().unwrap());
        target.args([
            "--ignored",
            "--exact",
            "scope_gate::tests::confined_stdio_worker_target",
            "--nocapture",
        ]);
        target.current_dir(fixture.directory.join("work"));
        let (mut command, gate) = prepare(None, &target, true).unwrap();
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let waiter = command.spawn().unwrap();
        drop(command);
        let stop = ManagerStop::outside_proof(&cancel, until);
        let (_, mut gate) = gate
            .authorize_worker(stop, &handoff.control, |_| Ok(()))
            .unwrap();
        assert!(activation.is_waiting());
        while !gate.confined_ready() {
            gate.poll_worker_status(stop).unwrap();
            stop.check().unwrap();
            thread::sleep(Duration::from_millis(10));
        }
        let (mut peer, _headroom) = activation.wait().unwrap().into_parts();
        peer.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        peer.write_all(b"ping").unwrap();
        peer.write_all(
            &budget
                .root_worker_deadline()
                .unwrap()
                .monotonic_nanos()
                .to_le_bytes(),
        )
        .unwrap();
        peer.write_all(&[u8::from(residual)]).unwrap();
        if !residual {
            let mut response = [0; 4];
            peer.read_exact(&mut response).unwrap();
            assert_eq!(&response, b"pong");
        }
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        while !gate.poll_worker_status(stop).unwrap() {
            stop.check().unwrap();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(gate.confined_ready());
        gate.release().unwrap();
        let output = waiter.wait_with_output().unwrap();
        assert!(output.status.success());
        assert!(gate.completed_status().unwrap().success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("worker stdout"));
        assert!(String::from_utf8_lossy(&output.stderr).contains("worker stderr"));
        let output_root = confinement.output_path().unwrap();
        assert!(output_root.join("cargo-helper").is_file());
        assert!(!fs::read(output_root.join("helper-cgroup"))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn confined_stdio_worker_refuses_unconfined_launch() {
        use crate::{
            owners::LaunchOwners,
            proof::{ProofBudget, ProofCeilings},
            root_scope::RootScopeLaunchError,
            root_worker::{RootWorkerActivationError, RootWorkerCommand},
        };
        use std::num::{NonZeroU64, NonZeroUsize};

        let cancel = Cancel::new();
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            Some(Instant::now() + Duration::from_secs(2)),
            None,
            &cancel,
        );
        let (handoff, activation) = budget
            .prepare_root_worker(NonZeroU64::new(4096).unwrap())
            .unwrap();
        let command = RootWorkerCommand::for_private_stdio_entry(Command::new(
            std::env::current_exe().unwrap(),
        ));
        let result = budget.launch_root_worker_candidate(
            command,
            NonZeroUsize::MIN,
            &LaunchOwners::real(),
            handoff,
        );
        assert!(matches!(result, Err(RootScopeLaunchError::Launch(error))
            if error.kind() == io::ErrorKind::InvalidInput));
        assert!(matches!(
            activation.wait(),
            Err(RootWorkerActivationError::NotGranted)
        ));
    }

    #[test]
    #[ignore = "private confined stdio worker target"]
    fn confined_stdio_worker_target() {
        use crate::{
            confined_phase::{
                ConfinedPhaseError, ConfinedPhaseLimits, ConfinedPhaseRunner,
                ConfinedWorkerChannel, RootWorkerDeadline,
            },
            process::ProcessOutcome,
        };
        use filament_exact::StopCause;
        use std::num::{NonZeroU64, NonZeroUsize};
        use std::{os::unix::fs::PermissionsExt, path::Path};

        let stream = crate::root_worker::adopt_root_worker_stdio().unwrap();
        let channel = ConfinedWorkerChannel::verify(&stream).unwrap();
        assert!(std::env::var_os(crate::root_worker::ROOT_WORKER_FD_ENV).is_none());
        assert_eq!(std::io::stdin().read(&mut [0]).unwrap(), 0);
        let mut request = [0; 13];
        channel.stream().read_exact(&mut request).unwrap();
        assert_eq!(&request[..4], b"ping");
        let deadline = RootWorkerDeadline::from_monotonic_nanos(u64::from_le_bytes(
            request[4..12].try_into().unwrap(),
        ));
        let cancel = Cancel::new();
        let denied = ConfinedPhaseRunner::from_authenticated_bootstrap_with_hard_cap(
            channel,
            deadline,
            &cancel,
            NonZeroU64::new(64 * 1024 * 1024).unwrap(),
            NonZeroU64::new(4 * 1024 * 1024).unwrap(),
        );
        assert!(matches!(denied, Err(error) if error.kind() == io::ErrorKind::InvalidInput));
        let channel = ConfinedWorkerChannel::verify(&stream).unwrap();
        let mut phases = ConfinedPhaseRunner::from_authenticated_bootstrap(
            channel,
            deadline,
            &cancel,
            NonZeroU64::new(256 * 1024).unwrap(),
        )
        .unwrap();
        assert!(phases.confirmed_hard_cap().is_none());
        assert!(matches!(
            phases.tighten_from_intake(Duration::from_secs(1)),
            Err(ConfinedPhaseError::Deadline(error)) if error.kind() == io::ErrorKind::InvalidInput
        ));
        let second = ConfinedPhaseRunner::from_authenticated_bootstrap(
            ConfinedWorkerChannel::verify(&stream).unwrap(),
            deadline,
            &cancel,
            NonZeroU64::new(256 * 1024).unwrap(),
        );
        assert!(matches!(second, Err(error) if error.kind() == io::ErrorKind::AlreadyExists));
        let original = phases.deadline();
        let shortened =
            RootWorkerDeadline::from_monotonic_nanos(deadline.monotonic_nanos() - 1_000_000_000);
        phases.tighten_deadline(shortened).unwrap();
        let tightened = phases.deadline();
        assert!(tightened < original);
        phases.tighten_deadline(deadline).unwrap();
        assert_eq!(phases.deadline(), tightened);
        let output = Path::new(crate::root_scope::ROOT_WORKER_OUTPUT_DIRECTORY);
        let helper = output.join("cargo-helper");
        fs::copy("/proc/self/exe", &helper).unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        let expected_membership = fs::read("/proc/self/cgroup").unwrap();
        assert!(Command::new(&helper)
            .args([
                "--ignored",
                "--exact",
                "scope_gate::tests::confined_stdio_worker_descendant"
            ])
            .status()
            .unwrap()
            .success());
        assert_eq!(
            fs::read(output.join("helper-cgroup")).unwrap(),
            expected_membership
        );
        let limits = ConfinedPhaseLimits {
            wall_clock: Duration::from_secs(5),
            input_bytes: NonZeroUsize::new(32).unwrap(),
            output_bytes: NonZeroUsize::new(64).unwrap(),
        };
        if request[12] == 1 {
            let mut tool = Command::new(&helper);
            tool.args([
                "--ignored",
                "--exact",
                "scope_gate::tests::confined_phase_detached_child",
            ]);
            tool.env("RUST_TEST_NOCAPTURE", "1");
            let larger = ConfinedPhaseLimits {
                output_bytes: NonZeroUsize::new(4096).unwrap(),
                ..limits
            };
            let result = phases.run(tool, Vec::new(), larger);
            assert!(matches!(
                result,
                Err(ConfinedPhaseError::Cleanup { stop: None, .. })
            ));
            assert!(matches!(
                phases.run(Command::new("/usr/bin/true"), Vec::new(), limits),
                Err(ConfinedPhaseError::Cleanup { .. })
            ));
        } else {
            let sealed = phases.seal_source(b"fn exact() {}\n").unwrap();
            use rustix::fs::SealFlags;
            assert!(sealed.seals().unwrap().contains(
                SealFlags::WRITE | SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL
            ));
            assert!(fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(sealed.command_path())
                .is_err());
            let copied = phases
                .run_with_source(&sealed, Vec::new(), limits, |path| {
                    let mut command = Command::new("/usr/bin/cat");
                    command.arg(path);
                    command
                })
                .unwrap();
            assert_eq!(
                copied.process().stdout.as_deref(),
                Some(b"fn exact() {}\n".as_slice())
            );
            drop(copied);
            drop(sealed);
            let mut tool = Command::new("/usr/bin/cat");
            tool.args(["source", "-"])
                .current_dir(std::env::current_dir().unwrap());
            let result = phases.run(tool, b" and stdin".to_vec(), limits).unwrap();
            assert!(matches!(
                result.process().outcome,
                ProcessOutcome::Completed { success: true, .. }
            ));
            assert_eq!(
                result.process().stdout.as_deref(),
                Some(b"read-only source and stdin".as_slice())
            );
            assert_eq!(result.process().stderr.as_deref(), Some(b"".as_slice()));
            assert!(result.process().proof_memory_ceiling.is_none());
            assert!(result.process().limits.memory_bytes.is_none());
            assert_eq!(phases.memory().live(), 64);
            drop(result);
            assert_eq!(phases.memory().live(), 0);

            let mut tool = Command::new("/usr/bin/printf");
            tool.arg("two");
            let short = ConfinedPhaseLimits {
                output_bytes: NonZeroUsize::new(2).unwrap(),
                ..limits
            };
            let Err(ConfinedPhaseError::Stopped(stop)) = phases.run(tool, Vec::new(), short) else {
                panic!("over-limit phase did not retain its typed stop");
            };
            assert_eq!(stop.cause, StopCause::StorageLimit);
            assert_eq!(stop.setting, Some("proof.output_bytes"));
            cancel.cancel(CancelCause::Requested);
            assert!(
                matches!(phases.tighten_deadline(shortened), Err(ConfinedPhaseError::Stopped(later))
                if std::sync::Arc::ptr_eq(&stop, &later))
            );
            (&stream).write_all(b"pong").unwrap();
        }
        println!("worker stdout");
        eprintln!("worker stderr");
    }

    #[test]
    #[ignore = "private helper creates a child outside its phase group for the cleanup control"]
    fn confined_phase_detached_child() {
        use std::os::unix::process::CommandExt;

        Command::new("/bin/sleep")
            .arg("30")
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
    }

    #[test]
    #[ignore = "private confined stdio worker descendant"]
    fn confined_stdio_worker_descendant() {
        use std::{os::unix::fs::MetadataExt, path::Path};

        let output = Path::new(crate::root_scope::ROOT_WORKER_OUTPUT_DIRECTORY);
        let copied_image = fs::metadata(output.join("cargo-helper")).unwrap();
        let loaded_image = fs::metadata("/proc/self/exe").unwrap();
        assert_eq!(
            (loaded_image.dev(), loaded_image.ino()),
            (copied_image.dev(), copied_image.ino()),
        );
        let status = fs::read_to_string("/proc/self/status").unwrap();
        for row in [
            "NoNewPrivs:\t1",
            "CapEff:\t0000000000000000",
            "CapPrm:\t0000000000000000",
            "CapInh:\t0000000000000000",
            "Seccomp:\t2",
        ] {
            assert!(status.lines().any(|line| line == row), "missing {row}");
        }
        assert_eq!(fs::read("source").unwrap(), b"read-only source");
        assert!(fs::write("source", "denied").is_err());
        assert!(UnixStream::connect("manager.sock").is_err());
        assert!(!Path::new("/sys/fs/cgroup/cgroup.procs").exists());
        assert_eq!(
            fs::read_link("/proc/self/fd/0").unwrap(),
            std::path::Path::new("/dev/null")
        );
        let descriptors = fs::read_dir("/proc/self/fd")
            .unwrap()
            .filter_map(|entry| fs::read_link(entry.ok()?.path()).ok());
        assert!(!descriptors
            .into_iter()
            .any(|target| target.to_string_lossy().starts_with("socket:")));
        fs::write(
            output.join("helper-cgroup"),
            fs::read("/proc/self/cgroup").unwrap(),
        )
        .unwrap();
    }

    #[test]
    #[ignore = "X8 combined delegated cgroup and Linux confinement bootstrap"]
    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    #[allow(unsafe_code)]
    fn confined_root_worker_x8_live() {
        use crate::{
            owners::LaunchOwners,
            proof::{ProofBudget, ProofCeilings},
            root_worker::RootWorkerCommand,
        };
        use std::num::{NonZeroU64, NonZeroUsize};

        let fixture = ConfinedFixture::new();
        let confinement = fixture.confinement();
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            Some(Instant::now() + Duration::from_secs(30)),
            Some(256 * 1024 * 1024),
            &Cancel::new(),
        );
        let (handoff, activation) = budget
            .prepare_root_worker(NonZeroU64::new(4096).unwrap())
            .unwrap();
        // SAFETY: the selected fixture adopts the worker endpoint before starting descendants.
        let command = unsafe { RootWorkerCommand::for_private_entry(fixture.command()) };
        let (result, peer) = thread::scope(|scope| {
            let peer = scope.spawn(|| activation.wait().map(confined_fixture_response));
            let result = budget.launch_confined_root_worker_candidate(
                command,
                &confinement,
                NonZeroUsize::new(4096).unwrap(),
                &LaunchOwners::real(),
                handoff,
            );
            (result, peer.join())
        });
        let result = result.expect("X8 launch did not return a candidate");
        let root = result.root();
        assert!(
            result.first_stop().is_none() && root.confinement_verified(),
            "X8 launch failed (outcome: {:?}, bootstrap: {:?}, stop: {:?}, telemetry: {:?})",
            root.launch().outcome,
            root.confinement_diagnostic(),
            result.first_stop(),
            root.telemetry()
        );
        assert_eq!(
            root.raw_target_status(),
            Some(0),
            "X8 target failed (outcome: {:?})",
            root.launch().outcome
        );
        let telemetry = root.telemetry().unwrap();
        let activation_ceiling = peer
            .expect("X8 activation fixture panicked")
            .expect("X8 worker activation failed");
        assert_eq!(activation_ceiling, Some(telemetry.ceiling));
        assert!(telemetry.peak_bytes >= telemetry.pre_grant_current_bytes);
        assert_eq!(telemetry.events.oom, 0);
        assert!(
            fs::read_to_string(confinement.output_path().unwrap().join("descendant"))
                .unwrap()
                .contains("/cgk-")
        );
    }

    #[test]
    #[ignore = "X8 requires a delegated cgroup and Linux confinement"]
    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    #[allow(unsafe_code)]
    fn confined_root_worker_x8_interrupt_cleans_up_descendants() {
        use crate::{
            launch::LaunchOutcome,
            owners::LaunchOwners,
            proof::{ProofBudget, ProofCeilings},
            root_worker::RootWorkerCommand,
        };
        use filament_exact::StopCause;
        use std::num::{NonZeroU64, NonZeroUsize};

        let fixture = ConfinedFixture::new();
        let confinement = fixture.confinement();
        let cancel = Cancel::new();
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            Some(Instant::now() + Duration::from_secs(30)),
            Some(256 * 1024 * 1024),
            &cancel,
        );
        let (handoff, activation) = budget
            .prepare_root_worker(NonZeroU64::new(4096).unwrap())
            .unwrap();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args([
            "--ignored",
            "--exact",
            "scope_gate::tests::confined_root_worker_waiting_target",
        ]);
        // SAFETY: this entry takes and secures its inherited descriptor before spawning the fixture descendant.
        let command = unsafe { RootWorkerCommand::for_private_entry(command) };
        let (result, peer) = thread::scope(|scope| {
            let peer = scope.spawn(|| {
                activation.wait().map(|peer| {
                    let (mut stream, _headroom) = peer.into_parts();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(10)))
                        .unwrap();
                    let mut started = [0; 5];
                    stream.read_exact(&mut started).unwrap();
                    assert_eq!(&started, b"armed");
                    cancel.cancel(CancelCause::Requested);
                    assert_eq!(stream.read(&mut [0]).unwrap(), 0);
                })
            });
            let result = budget.launch_confined_root_worker_candidate(
                command,
                &confinement,
                NonZeroUsize::new(4096).unwrap(),
                &LaunchOwners::real(),
                handoff,
            );
            (result, peer.join())
        });
        let result = result.expect("X8 cancellation launch did not return a candidate");
        let root = result.root();
        assert_eq!(
            result.first_stop().map(|stop| &stop.cause),
            Some(&StopCause::Cancelled),
            "X8 cancellation failed (outcome: {:?}, bootstrap: {:?})",
            root.launch().outcome,
            root.confinement_diagnostic()
        );
        let stop = result.first_stop().unwrap();
        assert!(std::ptr::eq(stop, budget.stopped().unwrap()));
        assert!(
            matches!(
                root.launch().outcome,
                LaunchOutcome::Cancelled {
                    source: CancelCause::Requested
                }
            ),
            "unexpected X8 cancellation outcome: {:?}",
            root.launch().outcome
        );
        assert!(root.launch().memory.enforcement_error.is_none());
        assert!(root.telemetry().is_err());
        assert!(root.cleanup_confirmed());
        assert!(!root.confinement_verified());
        peer.expect("X8 cancellation activation fixture panicked")
            .expect("X8 cancellation worker activation failed");
    }

    #[test]
    #[ignore = "private confined worker cancellation target"]
    #[allow(unsafe_code)]
    fn confined_root_worker_waiting_target() {
        let fd = std::env::var(crate::root_worker::ROOT_WORKER_FD_ENV)
            .unwrap()
            .parse()
            .unwrap();
        // SAFETY: the private entry receives the unique endpoint from the trusted waiter.
        let mut stream = unsafe { crate::root_worker::adopt_root_worker_endpoint(fd) }.unwrap();
        let mut descendant = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        stream.write_all(b"armed").unwrap();
        let _ = descendant.wait().unwrap();
    }

    fn assert_cgroup_write_open_denied() {
        let error = fs::OpenOptions::new()
            .write(true)
            .open("/sys/fs/cgroup/cgroup.procs")
            .expect_err("confined code must be denied a writable cgroup descriptor");
        assert!(
            matches!(
                error.kind(),
                io::ErrorKind::NotFound
                    | io::ErrorKind::PermissionDenied
                    | io::ErrorKind::ReadOnlyFilesystem
            ),
            "expected a hidden or protected cgroup file, got {error}"
        );
    }

    #[test]
    #[ignore = "private confined worker target; invoked by the namespace and X8 fixtures"]
    #[allow(unsafe_code)]
    fn confined_root_worker_target() {
        let fd = std::env::var(crate::root_worker::ROOT_WORKER_FD_ENV)
            .unwrap()
            .parse()
            .unwrap();
        // SAFETY: the trusted waiter installed this unique inherited endpoint for this entry.
        let mut stream = unsafe { crate::root_worker::adopt_root_worker_endpoint(fd) }.unwrap();
        assert_eq!(std::process::id(), 1);
        let status = fs::read_to_string("/proc/self/status").unwrap();
        assert!(status.lines().any(|line| line == "NoNewPrivs:\t1"));
        assert!(status
            .lines()
            .any(|line| line == "CapEff:\t0000000000000000"));
        assert!(status
            .lines()
            .any(|line| line == "CapPrm:\t0000000000000000"));
        assert!(status
            .lines()
            .any(|line| line == "CapInh:\t0000000000000000"));
        assert!(!std::path::Path::new("/run/user").exists());
        assert!(!std::path::Path::new("/sys/fs/cgroup/cgroup.procs").exists());
        assert_cgroup_write_open_denied();
        assert_eq!(fs::read("source").unwrap(), b"read-only source");
        assert!(fs::write("source", "denied").is_err());
        assert!(UnixStream::connect("manager.sock").is_err());
        fs::write(std::env::temp_dir().join("private"), "scratch").unwrap();
        let membership = fs::read_to_string("/proc/self/cgroup").unwrap();
        assert!(Command::new("/proc/self/exe")
            .args([
                "--ignored",
                "--exact",
                "scope_gate::tests::confined_root_worker_descendant"
            ])
            .status()
            .unwrap()
            .success());
        let output = std::path::Path::new(crate::root_scope::ROOT_WORKER_OUTPUT_DIRECTORY);
        let measured = fs::read_to_string(output.join("descendant")).unwrap();
        std::os::unix::fs::symlink("descendant", output.join("result-link")).unwrap();
        assert_eq!(
            fs::read_to_string(output.join("result-link")).unwrap(),
            measured
        );
        assert_eq!(membership, measured);
        stream.write_all(b"confined").unwrap();
    }

    #[test]
    #[ignore = "private confined worker descendant"]
    fn confined_root_worker_descendant() {
        assert_cgroup_write_open_denied();
        assert!(fs::write("source", "denied").is_err());
        assert!(UnixStream::connect("manager.sock").is_err());
        let fd = std::env::var(crate::root_worker::ROOT_WORKER_FD_ENV).unwrap();
        assert!(fs::read_link(format!("/proc/self/fd/{fd}")).is_err());
        let output = std::path::Path::new(crate::root_scope::ROOT_WORKER_OUTPUT_DIRECTORY);
        fs::write(
            output.join("descendant"),
            fs::read("/proc/self/cgroup").unwrap(),
        )
        .unwrap();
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
