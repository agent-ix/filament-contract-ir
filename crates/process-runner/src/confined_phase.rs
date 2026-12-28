// SPDX-License-Identifier: AGPL-3.0-or-later
//! Installed tool execution inside a confined proof worker. The supervisor owns proof authority.

use std::{
    fs::File,
    io,
    net::Shutdown,
    num::{NonZeroU64, NonZeroUsize},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use filament_exact::{
    Bounds, Cancel, CancelCause, Needed, StopCause, StopNeeded, StopRecord, StopUnit,
    StorageBudget, StorageClass, StorageLease, ValueLimits,
};
use ix_trace_rs::implements;
use rustix::time::{clock_gettime, ClockId};

use crate::{
    launch::{InheritedStop, InheritedStopObserver, CAPTURE_SCRATCH_BYTES},
    process::{run_inherited_process, ProcessError, ProcessLimits, ProcessOutcome, ProcessRun},
    proof::{ProofBudget, PROOF_WALL_CLOCK},
    scope_gate_wire::WORKER_ABI,
};

/// One proof-clock deadline carried by the authenticated worker bootstrap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RootWorkerDeadline(u64);

/// The original supervisor proof intake on the authenticated monotonic clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RootWorkerIntake(u64);

impl RootWorkerIntake {
    /// Reconstruct the original intake from the authenticated bootstrap.
    pub const fn from_monotonic_nanos(nanos: u64) -> Self {
        Self(nanos)
    }

    /// Nanoseconds on the shared Linux monotonic clock.
    pub const fn monotonic_nanos(self) -> u64 {
        self.0
    }

    fn deadline(self, duration: Duration) -> io::Result<RootWorkerDeadline> {
        let nanos = u128::from(self.0) + duration.min(PROOF_WALL_CLOCK).as_nanos();
        u64::try_from(nanos)
            .map(RootWorkerDeadline)
            .map_err(|_| io::Error::other("worker intake deadline is not representable"))
    }
}

impl RootWorkerDeadline {
    /// Reconstruct a deadline from the authenticated supervisor's monotonic nanoseconds.
    pub const fn from_monotonic_nanos(nanos: u64) -> Self {
        Self(nanos)
    }

    /// Nanoseconds on the shared Linux monotonic clock.
    pub const fn monotonic_nanos(self) -> u64 {
        self.0
    }

    fn instant(self) -> io::Result<Instant> {
        // Sample the local Instant first so the conversion can only shorten the deadline.
        let anchor = Instant::now();
        let remaining = Duration::from_nanos(self.0.saturating_sub(monotonic_nanos()?));
        if remaining > PROOF_WALL_CLOCK {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "worker proof deadline exceeds the product clock",
            ));
        }
        anchor
            .checked_add(remaining)
            .ok_or_else(|| io::Error::other("worker proof deadline is not representable"))
    }
}

impl ProofBudget {
    /// Encode the original intake for the authenticated private worker bootstrap.
    /// Sampling the anchor before elapsed time can only move intake earlier.
    ///
    /// # Errors
    /// Returns an error if the intake cannot be represented on the shared clock.
    pub fn root_worker_intake(&self) -> io::Result<RootWorkerIntake> {
        let anchor = u128::from(monotonic_nanos()?);
        Instant::now()
            .checked_duration_since(self.started)
            .and_then(|age| anchor.checked_sub(age.as_nanos()))
            .and_then(|nanos| u64::try_from(nanos).ok())
            .map(RootWorkerIntake)
            .ok_or_else(|| io::Error::other("original proof intake is not representable"))
    }

    /// Encode the existing deadline without restarting its clock in the worker.
    ///
    /// # Errors
    /// The monotonic representation is unavailable or out of range.
    pub fn root_worker_deadline(&self) -> io::Result<RootWorkerDeadline> {
        let anchor = monotonic_nanos()?;
        let remaining = self.deadline().saturating_duration_since(Instant::now());
        let deadline = u128::from(anchor) + remaining.as_nanos();
        u64::try_from(deadline)
            .map(RootWorkerDeadline)
            .map_err(|_| io::Error::other("worker proof deadline is not representable"))
    }
}

fn monotonic_nanos() -> io::Result<u64> {
    if !WORKER_ABI {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "confined worker phase ABI is unavailable",
        ));
    }
    let elapsed = Duration::try_from(clock_gettime(ClockId::Monotonic))
        .map_err(|_| io::Error::other("invalid worker monotonic clock"))?;
    u64::try_from(elapsed.as_nanos())
        .map_err(|_| io::Error::other("worker monotonic clock exceeds its wire range"))
}

/// Limits on one installed phase inside the already bounded root.
#[derive(Clone, Copy, Debug)]
pub struct ConfinedPhaseLimits {
    /// Shortens the shared proof deadline when smaller.
    pub wall_clock: Duration,
    /// Maximum exact stdin bytes.
    pub input_bytes: NonZeroUsize,
    /// One retained allowance shared by stdout and stderr.
    pub output_bytes: NonZeroUsize,
}

/// A worker-local outcome with its retained capture reservation.
#[derive(Debug)]
pub struct ConfinedPhaseRun {
    process: ProcessRun,
    _capture: StorageLease,
}

/// One anonymous sealed source, retained under the worker's workspace budget.
pub struct ConfinedSealedSource {
    file: File,
    path: PathBuf,
    _lease: StorageLease,
}

impl ConfinedSealedSource {
    /// Exact compiler input path and diagnostic association for this phase descriptor.
    pub fn command_path(&self) -> &Path {
        &self.path
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn seals(&self) -> io::Result<rustix::fs::SealFlags> {
        rustix::fs::fcntl_get_seals(&self.file).map_err(Into::into)
    }
}

impl ConfinedPhaseRun {
    /// Read the typed phase result and complete output for successful completion.
    /// The phase did not establish a separate hard memory ceiling.
    pub const fn process(&self) -> &ProcessRun {
        &self.process
    }
}

/// Why a confined phase could not return an outcome.
#[derive(Debug)]
pub enum ConfinedPhaseError {
    /// The first cancellation, deadline, or byte denial observed inside the worker.
    Stopped(Arc<StopRecord>),
    /// The bounded child mechanism failed.
    Process(ProcessError),
    /// The supervisor's absolute deadline could not be represented in the worker.
    Deadline(io::Error),
    /// Further work is refused and the supervisor transport has been shut down.
    Cleanup {
        /// The reason descendant cleanup was unconfirmed.
        source: io::Error,
        /// An already observed stop remains primary if cleanup also failed.
        stop: Option<Arc<StopRecord>>,
    },
}

/// Borrowed private socket after a worker-side kernel boundary check.
pub struct ConfinedWorkerChannel<'a>(&'a UnixStream);

impl<'a> ConfinedWorkerChannel<'a> {
    /// Check the kernel boundary and live connected peer before reading bootstrap bytes.
    /// Proof acceptance still requires the supervisor's independently checked root receipt.
    ///
    /// # Errors
    /// The expected worker boundary or live private connection was unavailable.
    pub fn verify(stream: &'a UnixStream) -> io::Result<Self> {
        if !WORKER_ABI || std::process::id() != 1 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "installed phases require the private worker PID namespace",
            ));
        }
        verify_worker_fence(stream)?;
        Ok(Self(stream))
    }

    /// The original authenticated transport, with the descriptor still owned by the caller.
    pub const fn stream(&self) -> &'a UnixStream {
        self.0
    }
}

/// Sequential tool phases run by the trusted private entry of the confined worker.
pub struct ConfinedPhaseRunner<'a> {
    transport: &'a UnixStream,
    cancel: &'a Cancel,
    work_cancel: Cancel,
    deadline: Arc<Mutex<Instant>>,
    wire_deadline: RootWorkerDeadline,
    intake: Option<RootWorkerIntake>,
    hard_cap: Option<NonZeroU64>,
    memory: StorageBudget,
    stopped: Arc<OnceLock<Arc<StopRecord>>>,
    poisoned: bool,
}

impl<'a> ConfinedPhaseRunner<'a> {
    /// Initialize from the supervisor's authenticated private request. The worker must be
    /// PID 1 in its private PID namespace, own all its descendant launches, and supply the
    /// cancellation handle maintained by its supervisor protocol. The workspace allowance is
    /// the worker's part of the root ceiling, including temporary capture buffers.
    ///
    /// # Errors
    /// Returns an error outside the worker boundary or if initial child ownership is unclear.
    pub fn from_authenticated_bootstrap(
        channel: ConfinedWorkerChannel<'a>,
        deadline: RootWorkerDeadline,
        cancel: &'a Cancel,
        workspace_bytes: NonZeroU64,
    ) -> io::Result<Self> {
        Self::from_bootstrap(channel, deadline, cancel, workspace_bytes, None, None)
    }

    /// Initialize from the authenticated supervisor's confirmed effective cgroup cap.
    ///
    /// # Errors
    /// Refuses an invalid physical cap or workspace exceeding it before claiming the runner.
    pub fn from_authenticated_bootstrap_with_hard_cap(
        channel: ConfinedWorkerChannel<'a>,
        deadline: RootWorkerDeadline,
        cancel: &'a Cancel,
        workspace_bytes: NonZeroU64,
        hard_cap: NonZeroU64,
    ) -> io::Result<Self> {
        validate_worker_hard_cap(workspace_bytes, hard_cap)?;
        Self::from_bootstrap(
            channel,
            deadline,
            cancel,
            workspace_bytes,
            Some(hard_cap),
            None,
        )
    }

    /// Initialize from authenticated controller readback and original supervisor intake.
    ///
    /// # Errors
    /// Rejects an invalid physical cap, workspace or intake timestamp before claiming the runner.
    pub fn from_authenticated_bootstrap_with_intake(
        channel: ConfinedWorkerChannel<'a>,
        deadline: RootWorkerDeadline,
        intake: RootWorkerIntake,
        cancel: &'a Cancel,
        workspace_bytes: NonZeroU64,
        hard_cap: NonZeroU64,
    ) -> io::Result<Self> {
        validate_worker_hard_cap(workspace_bytes, hard_cap)?;
        if intake.0 > monotonic_nanos()? || intake.0 > deadline.0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "worker proof intake follows current time or deadline",
            ));
        }
        Self::from_bootstrap(
            channel,
            deadline,
            cancel,
            workspace_bytes,
            Some(hard_cap),
            Some(intake),
        )
    }

    fn from_bootstrap(
        channel: ConfinedWorkerChannel<'a>,
        deadline: RootWorkerDeadline,
        cancel: &'a Cancel,
        workspace_bytes: NonZeroU64,
        hard_cap: Option<NonZeroU64>,
        intake: Option<RootWorkerIntake>,
    ) -> io::Result<Self> {
        let wire_deadline = deadline;
        let deadline = Arc::new(Mutex::new(deadline.instant()?));
        static PHASE_OWNER_CLAIMED: AtomicBool = AtomicBool::new(false);
        PHASE_OWNER_CLAIMED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "the worker phase authority was already claimed",
                )
            })?;
        confirm_children_gone(Instant::now()).map_err(|error| {
            let _ = channel.0.shutdown(Shutdown::Both);
            error
        })?;
        let stopped = Arc::new(OnceLock::new());
        let work_cancel = cancel.with_deadline({
            let stopped = std::panic::AssertUnwindSafe(Arc::clone(&stopped));
            let deadline = Arc::clone(&deadline);
            move || stopped.get().is_some() || Instant::now() >= *deadline.lock().unwrap()
        });
        Ok(Self {
            transport: channel.0,
            cancel,
            work_cancel,
            deadline,
            wire_deadline,
            hard_cap,
            intake,
            memory: StorageBudget::new(StorageClass::Workspace, workspace_bytes.get()),
            stopped,
            poisoned: false,
        })
    }

    /// Effective physical root cap from the authenticated controller readback.
    pub const fn confirmed_hard_cap(&self) -> Option<NonZeroU64> {
        self.hard_cap
    }

    /// Tighten the effective tool duration measured from the authenticated original intake.
    ///
    /// # Errors
    /// Returns the first stop or refuses missing intake authority or an invalid clock.
    pub fn tighten_from_intake(&mut self, duration: Duration) -> Result<(), ConfinedPhaseError> {
        self.poll()?;
        let intake = self.intake.ok_or_else(|| {
            ConfinedPhaseError::Deadline(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the worker lacks authenticated proof intake",
            ))
        })?;
        let deadline = intake
            .deadline(duration)
            .map_err(ConfinedPhaseError::Deadline)?;
        self.tighten_deadline(deadline)
    }

    /// Seal exact generated source and retain its bytes in the worker workspace.
    ///
    /// # Errors
    /// Returns a typed stop or a source setup failure.
    pub fn seal_source(&self, bytes: &[u8]) -> Result<ConfinedSealedSource, ConfinedPhaseError> {
        self.poll()?;
        let lease = self.retain(bytes.len() as u64)?;
        let result = seal_source(bytes, lease);
        self.poll()?;
        result.map_err(source_error)
    }

    /// Run a configured command with only this phase inheriting the sealed source descriptor.
    ///
    /// # Errors
    /// Returns a typed stop, source setup error, or bounded phase failure.
    pub fn run_with_source(
        &mut self,
        source: &ConfinedSealedSource,
        stdin: Vec<u8>,
        limits: ConfinedPhaseLimits,
        configure: impl FnOnce(&Path) -> Command,
    ) -> Result<ConfinedPhaseRun, ConfinedPhaseError> {
        self.poll()?;
        let mut command = configure(source.command_path());
        inherit_source(&mut command, &source.file);
        self.run(command, stdin, limits)
    }

    /// The same absolute deadline used for framed I/O and all installed phases.
    pub fn deadline(&self) -> Instant {
        *self.deadline.lock().unwrap()
    }

    /// Apply a shorter authenticated supervisor deadline before the next worker operation.
    ///
    /// # Errors
    /// Returns the original stop, an invalid clock, or expiry after tightening.
    pub fn tighten_deadline(
        &mut self,
        deadline: RootWorkerDeadline,
    ) -> Result<(), ConfinedPhaseError> {
        self.poll()?;
        if deadline.0 < self.wire_deadline.0 {
            let earlier = deadline.instant().map_err(ConfinedPhaseError::Deadline)?;
            self.wire_deadline = deadline;
            let mut current = self.deadline.lock().unwrap();
            *current = (*current).min(earlier);
        }
        self.poll()
    }

    /// The worker's effective cancellation handle for bounded native work.
    pub const fn cancel(&self) -> &Cancel {
        &self.work_cancel
    }

    /// The shared worker-local account for retained native evaluation and phase capture.
    pub const fn memory(&self) -> &StorageBudget {
        &self.memory
    }

    /// Apply the shared clock, cancellation and prior stop to in-worker native evaluation.
    pub fn scoped_bounds(&self, limits: ValueLimits) -> Bounds {
        Bounds::new(limits, self.work_cancel.clone())
    }

    /// Retain an observed in-worker evaluation stop on the same local phase account.
    pub fn record_stop(&self, record: StopRecord) -> Arc<StopRecord> {
        let _ = self.poll();
        Arc::clone(self.stopped.get_or_init(|| Arc::new(record)))
    }

    /// Observe the first stop before accepting an authoritative consumer's next operation.
    ///
    /// # Errors
    /// Returns the retained stop or the earlier cleanup refusal.
    pub fn poll(&self) -> Result<(), ConfinedPhaseError> {
        self.poll_until(self.deadline())
    }

    /// Run one installed command with exact stdin under the existing worker root.
    ///
    /// # Errors
    /// Returns a stop, typed process error, or whole-root abort on ambiguous cleanup.
    #[implements("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    pub fn run(
        &mut self,
        command: Command,
        stdin: Vec<u8>,
        limits: ConfinedPhaseLimits,
    ) -> Result<ConfinedPhaseRun, ConfinedPhaseError> {
        let current = self.deadline();
        let deadline = Instant::now()
            .checked_add(limits.wall_clock)
            .map_or(current, |phase| phase.min(current));
        self.poll_until(deadline)?;
        if let Err(source) = confirm_children_gone(Instant::now()) {
            return Err(self.abort_root(source));
        }
        let input_bytes = stdin.len() as u64;
        if input_bytes > limits.input_bytes.get() as u64 {
            return Err(self.stop(byte_stop(
                StopCause::InputLimit,
                "proof.input_bytes",
                limits.input_bytes.get() as u64,
                input_bytes,
            )));
        }
        let capture = self.retain(limits.output_bytes.get() as u64)?;
        let scratch = self.retain(CAPTURE_SCRATCH_BYTES)?;
        let stopped = Arc::clone(&self.stopped);
        let output_bytes = limits.output_bytes;
        let observe: InheritedStopObserver = Arc::new(move |stop| {
            stopped.get_or_init(|| Arc::new(Self::monitor_stop(stop, output_bytes)));
        });
        let result = run_inherited_process(
            command,
            stdin,
            ProcessLimits {
                input_bytes: limits.input_bytes,
                wall_clock: limits.wall_clock,
                output_bytes: limits.output_bytes,
                memory_bytes: None,
            },
            deadline,
            self.cancel,
            &observe,
        );
        drop(scratch);

        // Prelaunch refusal has no running monitor. No cleanup could have delayed it.
        if let Ok(run) = &result {
            if !run.started {
                match run.outcome {
                    ProcessOutcome::Cancelled { source } => {
                        observe(InheritedStop::Interrupted(source));
                    }
                    ProcessOutcome::TimedOut => {
                        observe(InheritedStop::Interrupted(CancelCause::Deadline));
                    }
                    _ => {}
                }
            }
        }
        let _ = self.poll_until(deadline);
        let cleanup_until = Instant::now()
            .checked_add(Duration::from_millis(100))
            .map_or(deadline, |bound| bound.min(deadline));
        if let Err(source) = confirm_children_gone(cleanup_until) {
            let _ = self.poll_until(deadline);
            return Err(self.abort_root(source));
        }
        self.poll_until(deadline)?;
        let process = result.map_err(ConfinedPhaseError::Process)?;
        Ok(ConfinedPhaseRun {
            process,
            _capture: capture,
        })
    }

    fn monitor_stop(stop: InheritedStop, output_bytes: NonZeroUsize) -> StopRecord {
        match stop {
            InheritedStop::Interrupted(source) => StopRecord::interruption(source),
            InheritedStop::OutputLimit => {
                let bound = output_bytes.get() as u64;
                byte_stop(
                    StopCause::StorageLimit,
                    "proof.output_bytes",
                    bound,
                    bound.saturating_add(1),
                )
            }
        }
    }

    fn retain(&self, bytes: u64) -> Result<StorageLease, ConfinedPhaseError> {
        self.memory.reserve(bytes).map_err(|error| {
            let stop = StopRecord::from_kernel(error, "storage.workspace_bytes")
                .expect("worker storage reserve only denies its byte bound");
            self.stop(stop)
        })
    }

    fn poll_until(&self, deadline: Instant) -> Result<(), ConfinedPhaseError> {
        if let Some(stop) = self.stopped.get() {
            return Err(ConfinedPhaseError::Stopped(Arc::clone(stop)));
        }
        self.cancel.poll();
        if let Some(cause) = self.cancel.cause() {
            return Err(self.stop(StopRecord::interruption(cause)));
        }
        if Instant::now() >= deadline {
            return Err(self.stop(StopRecord::interruption(CancelCause::Deadline)));
        }
        if self.poisoned {
            return Err(ConfinedPhaseError::Cleanup {
                source: io::Error::other("the confined worker requires whole-root teardown"),
                stop: None,
            });
        }
        Ok(())
    }

    fn stop(&self, stop: StopRecord) -> ConfinedPhaseError {
        ConfinedPhaseError::Stopped(Arc::clone(self.stopped.get_or_init(|| Arc::new(stop))))
    }

    fn abort_root(&mut self, source: io::Error) -> ConfinedPhaseError {
        self.poisoned = true;
        let _ = self.transport.shutdown(Shutdown::Both);
        ConfinedPhaseError::Cleanup {
            source,
            stop: self.stopped.get().cloned(),
        }
    }
}

fn validate_worker_hard_cap(workspace: NonZeroU64, hard_cap: NonZeroU64) -> io::Result<()> {
    let validated = crate::memory::proof_memory_ceiling(hard_cap.get())
        .map_err(|_| io::Error::other("worker physical cap cannot be validated"))?;
    if workspace > hard_cap
        || hard_cap > crate::proof::PROOF_MEMORY_BYTES
        || validated.effective_bytes() != hard_cap
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid confirmed worker cap or workspace",
        ));
    }
    Ok(())
}

fn source_error(source: io::Error) -> ConfinedPhaseError {
    ConfinedPhaseError::Process(ProcessError::Io {
        phase: crate::process::ProcessFailurePhase::Selection,
        source,
    })
}

#[cfg(target_os = "linux")]
fn seal_source(bytes: &[u8], lease: StorageLease) -> io::Result<ConfinedSealedSource> {
    use rustix::fs::{fcntl_add_seals, memfd_create, MemfdFlags, SealFlags};
    use std::{io::Write, os::fd::AsRawFd};

    let mut writable = File::from(memfd_create(
        c"filament-verus-source.rs",
        MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING | MemfdFlags::NOEXEC_SEAL,
    )?);
    writable.write_all(bytes)?;
    fcntl_add_seals(
        &writable,
        SealFlags::WRITE | SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL,
    )?;
    let file = File::open(format!("/proc/self/fd/{}", writable.as_raw_fd()))?;
    let path = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
    Ok(ConfinedSealedSource {
        file,
        path,
        _lease: lease,
    })
}

#[cfg(not(target_os = "linux"))]
fn seal_source(_: &[u8], _: StorageLease) -> io::Result<ConfinedSealedSource> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "sealed source requires Linux memfd",
    ))
}

#[allow(unsafe_code)] // Only the spawned child clears close-on-exec for the borrowed sealed descriptor.
fn inherit_source(command: &mut Command, source: &File) {
    use rustix::io::{fcntl_setfd, FdFlags};
    use std::os::unix::process::CommandExt;

    // The caller holds the original descriptor through spawn. The closure needs its exact
    // number because the command's source argument already refers to that descriptor.
    use std::os::fd::AsRawFd;
    let fd = source.as_raw_fd();
    // SAFETY: the descriptor is live through this synchronous launch and fcntl is async-signal-safe.
    unsafe {
        command.pre_exec(move || {
            use std::os::fd::BorrowedFd;
            fcntl_setfd(BorrowedFd::borrow_raw(fd), FdFlags::empty())?;
            Ok(())
        });
    }
}

fn byte_stop(cause: StopCause, setting: &'static str, limit: u64, needed: u64) -> StopRecord {
    StopRecord::limit(
        cause,
        setting,
        limit,
        StopNeeded {
            amount: Needed::AtLeast(needed),
            unit: StopUnit::Bytes,
        },
    )
    .expect("installed phase byte bounds use exact stop settings")
}

#[cfg(target_os = "linux")]
fn verify_worker_fence(stream: &UnixStream) -> io::Result<()> {
    use rustix::{
        event::{poll, PollFd, PollFlags},
        fs::{statfs, statvfs, StatVfsMountFlags, PROC_SUPER_MAGIC},
        io::Errno,
        net::{getpeername, socket, sockopt::socket_type, AddressFamily, SocketType},
        process::{getegid, geteuid, getppid},
        time::Timespec,
    };
    use std::{fs, os::unix::fs::MetadataExt, path::Path};
    let denied = |detail| io::Error::new(io::ErrorKind::PermissionDenied, detail);
    let uid = geteuid().as_raw();
    let gid = getegid().as_raw();
    if uid == 0
        || getppid().is_some()
        || statfs("/proc")?.f_type != PROC_SUPER_MAGIC
        || fs::read_link("/proc/self")? != Path::new("1")
    {
        return Err(denied("the worker lacks its private process view"));
    }
    let status = fs::read_to_string("/proc/self/status")?;
    for expected in [
        "NoNewPrivs:\t1",
        "CapEff:\t0000000000000000",
        "CapPrm:\t0000000000000000",
        "CapInh:\t0000000000000000",
        "Seccomp:\t2",
    ] {
        if !status.lines().any(|line| line == expected) {
            return Err(denied(
                "the worker lacks its expected privilege restrictions",
            ));
        }
    }
    for (path, id) in [("/proc/self/uid_map", uid), ("/proc/self/gid_map", gid)] {
        let value = id.to_string();
        if !fs::read_to_string(path)?.split_ascii_whitespace().eq([
            value.as_str(),
            value.as_str(),
            "1",
        ]) {
            return Err(denied("the worker lacks its isolated identity map"));
        }
    }
    let readonly = StatVfsMountFlags::RDONLY | StatVfsMountFlags::NOSUID | StatVfsMountFlags::NODEV;
    let output = crate::root_scope::ROOT_WORKER_OUTPUT_DIRECTORY;
    if !statvfs("/")?.f_flag.contains(readonly)
        || !statvfs("/proc")?
            .f_flag
            .contains(readonly | StatVfsMountFlags::NOEXEC)
        || Path::new("/run/user").try_exists()?
        || fs::metadata("/sys")?.mode() & 0o777 != 0
        || !statvfs("/sys")?.f_flag.contains(readonly)
        || !statvfs(output)?
            .f_flag
            .contains(StatVfsMountFlags::NOSUID | StatVfsMountFlags::NODEV)
    {
        return Err(denied("the worker lacks its protected mount layout"));
    }
    if !matches!(
        socket(AddressFamily::UNIX, SocketType::STREAM, None),
        Err(Errno::PERM)
    ) {
        return Err(denied("the worker lacks its socket creation fence"));
    }
    if socket_type(stream)? != SocketType::STREAM
        || !getpeername(stream)?.is_some_and(|peer| peer.address_family() == AddressFamily::UNIX)
        || !private_supervisor_peer(stream, uid, gid)?
    {
        return Err(denied("the worker lacks its private supervisor peer"));
    }
    let closed = PollFlags::RDHUP | PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL;
    let mut socket = [PollFd::new(stream, PollFlags::RDHUP)];
    poll(&mut socket, Some(&Timespec::default()))?;
    if socket[0].revents().intersects(closed) {
        return Err(denied("the private supervisor peer has closed"));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)] // SO_PEERCRED may legitimately report PID zero across the PID namespace.
fn private_supervisor_peer(stream: &UnixStream, uid: u32, gid: u32) -> io::Result<bool> {
    use nix::libc;
    use std::{mem::size_of, os::fd::AsRawFd};

    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: both writable buffers are live at their declared sizes. A C pid_t accepts zero.
    let code = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut length,
        )
    };
    if code != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(length as usize == size_of::<libc::ucred>()
        && cred.pid == 0
        && cred.uid == uid
        && cred.gid == gid)
}

#[cfg(not(target_os = "linux"))]
fn verify_worker_fence(_: &UnixStream) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "confined worker admission requires Linux",
    ))
}

#[cfg(target_os = "linux")]
fn confirm_children_gone(until: Instant) -> io::Result<()> {
    use rustix::{
        io::Errno,
        process::{waitid, WaitId, WaitIdOptions},
    };

    // Linux __WALL includes children created with a non-SIGCHLD exit signal.
    const WAIT_ALL_CHILDREN: WaitIdOptions = WaitIdOptions::from_bits_retain(0x4000_0000);
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WAIT_ALL_CHILDREN;
    loop {
        match waitid(WaitId::All, options) {
            Err(Errno::CHILD) => return Ok(()),
            Ok(Some(_)) | Err(Errno::INTR) => {}
            Ok(None) => {
                std::thread::sleep(
                    until
                        .saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(2)),
                );
            }
            Err(error) => return Err(error.into()),
        }
        if Instant::now() >= until {
            return Err(io::Error::other(
                "the confined worker still has unconfirmed descendants",
            ));
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn confirm_children_gone(_: Instant) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "confined worker phase cleanup requires Linux",
    ))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::*;
    use crate::proof::ProofCeilings;

    #[test]
    fn authenticated_root_cap_admits_only_aligned_bounded_workspace() {
        let cap = crate::memory::proof_memory_ceiling(8 * 1024 * 1024)
            .unwrap()
            .effective_bytes();
        assert!(validate_worker_hard_cap(cap, cap).is_ok());
        assert!(validate_worker_hard_cap(NonZeroU64::new(cap.get() + 1).unwrap(), cap).is_err());
        assert!(validate_worker_hard_cap(cap, NonZeroU64::new(cap.get() + 1).unwrap()).is_err());
    }

    #[test]
    fn authenticated_worker_intake_counts_early_work_and_refuses_next_phase() {
        if !WORKER_ABI {
            return;
        }
        let started = Instant::now() - Duration::from_secs(5);
        let cancel = Cancel::new();
        let budget = ProofBudget::new(started, ProofCeilings::default(), None, None, &cancel);
        let intake = budget.root_worker_intake().unwrap();
        let wire_deadline = budget.root_worker_deadline().unwrap();
        let (transport, _peer) = UnixStream::pair().unwrap();
        // Exercise just the clock policy without minting a real phase authority in this process.
        let mut worker = ConfinedPhaseRunner {
            transport: &transport,
            cancel: &cancel,
            work_cancel: cancel.clone(),
            deadline: Arc::new(Mutex::new(wire_deadline.instant().unwrap())),
            wire_deadline,
            intake: Some(intake),
            hard_cap: None,
            memory: StorageBudget::new(StorageClass::Workspace, 0),
            stopped: Arc::new(OnceLock::new()),
            poisoned: false,
        };
        worker.tighten_from_intake(Duration::from_secs(30)).unwrap();
        assert!(worker.deadline() <= started + Duration::from_secs(30));
        let shortened = worker.deadline();
        worker
            .tighten_from_intake(Duration::from_secs(999))
            .unwrap();
        assert_eq!(worker.deadline(), shortened);
        let Err(ConfinedPhaseError::Stopped(stop)) =
            worker.tighten_from_intake(Duration::from_secs(4))
        else {
            panic!("early work must exhaust the shortened tool deadline");
        };
        let Err(ConfinedPhaseError::Stopped(later)) = worker.run(
            Command::new("/unreachable-tool"),
            Vec::new(),
            ConfinedPhaseLimits {
                wall_clock: Duration::from_secs(100),
                input_bytes: NonZeroUsize::MIN,
                output_bytes: NonZeroUsize::MIN,
            },
        ) else {
            panic!("a stopped worker must reject the next phase before command selection");
        };
        assert_eq!(stop.cause, StopCause::Deadline);
        assert!(Arc::ptr_eq(&stop, &later));
    }

    #[test]
    fn confined_phase_deadline_crosses_worker_boundary_without_restarting() {
        if !WORKER_ABI {
            return;
        }
        let cancel = Cancel::new();
        let started = Instant::now();
        let budget = ProofBudget::new(
            started,
            ProofCeilings::default(),
            started.checked_add(Duration::from_secs(5)),
            None,
            &cancel,
        );
        let wire = budget.root_worker_deadline().unwrap().monotonic_nanos();
        let worker = RootWorkerDeadline::from_monotonic_nanos(wire)
            .instant()
            .unwrap();
        assert!(worker <= budget.deadline());
        assert!(worker > started);
        let expired = RootWorkerDeadline::from_monotonic_nanos(0)
            .instant()
            .unwrap();
        assert!(expired <= Instant::now());
        assert!(RootWorkerDeadline::from_monotonic_nanos(u64::MAX)
            .instant()
            .is_err());
    }

    #[test]
    fn confined_phase_rejects_ordinary_socket_before_consuming_input() {
        let (mut candidate, mut supervisor) = UnixStream::pair().unwrap();
        supervisor.write_all(b"private request").unwrap();
        assert!(ConfinedWorkerChannel::verify(&candidate).is_err());
        let mut request = [0; 15];
        candidate.read_exact(&mut request).unwrap();
        assert_eq!(&request, b"private request");
    }
}
