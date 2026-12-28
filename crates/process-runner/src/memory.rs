//! Memory observations and process-group memory sampling for bounded child execution.

use std::{
    fmt::Debug,
    fs::{self, File},
    io::{self, Read, Write},
    num::NonZeroU64,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use ix_trace_rs::implements;
use rustix::fs::{openat, Mode, OFlags};
use serde::Serialize;

use crate::{
    proof::{ProofChild, ProofInterruption},
    scope_gate::{self, ScopeGate},
};

/// Samples the resident bytes of one owned process group for a caller-selected ceiling.
pub(super) trait ProcessGroupMemorySource: Debug + Send + Sync {
    /// Sum resident memory for every process in the owned cgroup scope.
    fn resident_bytes(&self, launcher: u32, scope: &Path) -> io::Result<u64>;
}

/// Resident-set sampler used when a caller selects a memory ceiling.
#[derive(Debug)]
pub(super) struct SystemProcessGroupMemory;

/// Host operations for the launch-time scope, separated so the public bounded-run path can be
/// exercised deterministically without inducing a real cgroup OOM.
pub(super) trait MemoryScopeControl: Debug + Send + Sync {
    fn require_support(&self, stop: ManagerStop<'_>) -> Result<(), PreflightError>;
    fn wrap(
        &self,
        command: Command,
        memory_limit_bytes: u64,
        clear_environment: bool,
    ) -> io::Result<ScopedCommand>;
    fn confirm(
        &self,
        unit: &str,
        limit: u64,
        waiter: u32,
        stop: ManagerStop<'_>,
    ) -> Result<MemoryScope, PreflightError>;
    fn settle(
        &self,
        scope: &MemoryScope,
        sample_during_teardown: &mut dyn FnMut(),
    ) -> MemoryScopeSettlement;
    fn cleanup_scope(&self, scope: &MemoryScope) -> io::Result<()>;
    fn cleanup_unconfirmed(&self, unit: &str) -> io::Result<()>;
}

#[derive(Debug)]
pub(super) struct SystemMemoryScopeControl;

pub(super) struct ScopedCommand {
    pub command: Command,
    pub unit: String,
    pub gate: ScopeGate,
}

/// Independent OOM evidence and terminal-scope cleanup status for a signaled launch.
#[derive(Debug)]
pub(super) struct MemoryScopeSettlement {
    /// Whether host evidence establishes memory exhaustion.
    pub memory_exceeded: io::Result<bool>,
    /// Cleanup uncertainty retained alongside the evidence result.
    pub cleanup_error: Option<io::Error>,
}

impl MemoryScopeControl for SystemMemoryScopeControl {
    fn require_support(&self, stop: ManagerStop<'_>) -> Result<(), PreflightError> {
        require_memory_support(stop)
    }

    fn wrap(
        &self,
        command: Command,
        memory_limit_bytes: u64,
        clear_environment: bool,
    ) -> io::Result<ScopedCommand> {
        memory_limited_command(command, memory_limit_bytes, clear_environment)
    }

    fn confirm(
        &self,
        unit: &str,
        limit: u64,
        waiter: u32,
        stop: ManagerStop<'_>,
    ) -> Result<MemoryScope, PreflightError> {
        confirm_memory_scope(unit, limit, waiter, stop)
    }

    fn settle(
        &self,
        scope: &MemoryScope,
        sample_during_teardown: &mut dyn FnMut(),
    ) -> MemoryScopeSettlement {
        memory_scope_oom_killed(scope, sample_during_teardown)
    }

    fn cleanup_scope(&self, scope: &MemoryScope) -> io::Result<()> {
        kill_memory_scope(scope)
    }

    fn cleanup_unconfirmed(&self, unit: &str) -> io::Result<()> {
        kill_memory_scope_by_unit(unit)
    }
}

/// Checks that systemd can create a cgroup with a hard memory ceiling and whole-unit OOM teardown.
pub fn require_process_group_memory_support() -> io::Result<()> {
    require_memory_support_before(&filament_exact::Cancel::new(), None).map_err(|error| match error
    {
        PreflightError::Host(source) => source,
        PreflightError::Stop(_) | PreflightError::StopWithCleanup { .. } => {
            io::Error::other("unexpected stopped memory preflight")
        }
    })
}

/// Caller stop that interrupted a manager operation before launch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PreflightStop {
    /// Caller cancellation, retained verbatim.
    Cancelled(filament_exact::CancelCause),
    /// Caller deadline elapsed.
    TimedOut,
    /// A sibling phase established a non-clock stop on the same proof.
    ProofStopped,
    /// The private worker supervisor refused to continue this candidate.
    WorkerAborted,
}

/// The original stop authority for a manager operation or scope gate.
#[derive(Clone, Copy)]
pub(super) struct ManagerStop<'a> {
    pub(super) cancel: &'a filament_exact::Cancel,
    pub(super) deadline: Option<Instant>,
    pub(super) proof: Option<&'a ProofChild<'a>>,
    pub(super) probe_deadline: Option<Instant>,
}

impl ManagerStop<'_> {
    #[implements("FSpec-FR-833-AC-28")]
    pub(super) fn check(self) -> Result<(), PreflightStop> {
        if let Some(proof) = self.proof {
            return match proof.interruption(self.deadline) {
                None if proof
                    .root_worker
                    .as_ref()
                    .is_some_and(|worker| worker.abort.requested()) =>
                {
                    Err(PreflightStop::WorkerAborted)
                }
                None => Ok(()),
                Some(ProofInterruption::TimedOut) => Err(PreflightStop::TimedOut),
                Some(ProofInterruption::Cancelled(source)) => Err(PreflightStop::Cancelled(source)),
                Some(ProofInterruption::Stopped) => Err(PreflightStop::ProofStopped),
            };
        }
        if let Some(source) = self.cancel.cause() {
            return Err(PreflightStop::Cancelled(source));
        }
        if self.deadline.is_some_and(|until| Instant::now() >= until) {
            return Err(PreflightStop::TimedOut);
        }
        Ok(())
    }

    pub(super) fn check_preflight(self) -> Result<(), PreflightError> {
        // The probe clock is host-local and must never latch a proof deadline.
        self.check().map_err(PreflightError::Stop)?;
        if self
            .probe_deadline
            .is_some_and(|until| Instant::now() >= until)
        {
            return Err(PreflightError::Host(io::Error::new(
                io::ErrorKind::TimedOut,
                "host memory scope probe exceeded its local five-second wait",
            )));
        }
        Ok(())
    }
}

impl<'a> ManagerStop<'a> {
    pub(super) const fn outside_proof(
        cancel: &'a filament_exact::Cancel,
        deadline: Option<Instant>,
    ) -> Self {
        Self {
            cancel,
            deadline,
            proof: None,
            probe_deadline: None,
        }
    }
}

/// Checks host scope capability while bounding each manager process by the caller's stop.
pub fn require_memory_support_before(
    cancel: &filament_exact::Cancel,
    deadline: Option<Instant>,
) -> Result<(), PreflightError> {
    require_memory_support(ManagerStop::outside_proof(cancel, deadline))
}

fn require_memory_support(stop: ManagerStop<'_>) -> Result<(), PreflightError> {
    let manager = match bounded_status(
        Command::new("systemctl").args(["--user", "show-environment"]),
        Some(stop),
    ) {
        Ok(status) => status,
        Err(PreflightError::Host(error)) if error.kind() == io::ErrorKind::NotFound => {
            return Err(PreflightError::Host(io::Error::new(
                io::ErrorKind::Unsupported,
                "this host has no systemd user scope for hard process-group memory enforcement",
            )));
        }
        Err(error) => return Err(error),
    };
    if !manager.success() {
        return Err(PreflightError::Host(io::Error::new(
            io::ErrorKind::Unsupported,
            "host user service manager is unavailable for process-group memory enforcement",
        )));
    }
    let unit = fresh_memory_unit();
    let status = match probe_memory_scope(&unit, stop) {
        Ok(status) => status,
        Err(error) => {
            let cleanup = kill_memory_scope_by_unit(&unit);
            return Err(settle_preflight_cleanup(error, cleanup, "scope cleanup"));
        }
    };
    if status.success() {
        Ok(())
    } else {
        let cleanup = kill_memory_scope_by_unit(&unit);
        if let Err(cleanup) = cleanup {
            return Err(PreflightError::Host(io::Error::new(
                io::ErrorKind::Unsupported,
                format!(
                    "host could not create a memory-limited scope and cleanup was unconfirmed: {cleanup}"
                ),
            )));
        }
        Err(PreflightError::Host(io::Error::new(
            io::ErrorKind::Unsupported,
            "host could not create a hard memory-limited process group with whole-group OOM teardown",
        )))
    }
}

fn probe_memory_scope(unit: &str, stop: ManagerStop<'_>) -> Result<ExitStatus, PreflightError> {
    const LIMIT: u64 = 16 * 1024 * 1024 * 1024;
    let mut stop = stop;
    if stop.deadline.is_none() {
        stop.probe_deadline = Some(
            Instant::now()
                .checked_add(Duration::from_secs(5))
                .ok_or_else(|| {
                    PreflightError::Host(io::Error::other(
                        "host memory scope probe wait is unrepresentable",
                    ))
                })?,
        );
    }
    stop.check_preflight()?;
    let (mut command, gate) = scope_gate::prepare(
        Some(scope_command(unit, LIMIT)),
        &Command::new("/bin/true"),
        false,
    )
    .map_err(PreflightError::Host)?;
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = command.spawn().map_err(PreflightError::Host)?;
    if let Err(error) = gate.authorize(stop, |waiter| {
        confirm_memory_scope(unit, LIMIT, waiter, stop)
    }) {
        let cleanup = stop_manager(&mut child);
        return Err(settle_preflight_cleanup(
            error,
            cleanup,
            "scope probe process cleanup",
        ));
    }
    wait_manager(&mut child, stop, stop_manager)
}

#[derive(Debug)]
pub enum PreflightError {
    Stop(PreflightStop),
    /// The caller stop remains primary when manager or scope cleanup also fails.
    StopWithCleanup {
        stop: PreflightStop,
        cleanup: io::Error,
    },
    Host(io::Error),
}

fn bounded_status(
    command: &mut Command,
    stop: Option<ManagerStop<'_>>,
) -> Result<ExitStatus, PreflightError> {
    let fallback_cancel = filament_exact::Cancel::new();
    let fallback_deadline = Instant::now().checked_add(Duration::from_secs(5));
    let effective = stop.unwrap_or(ManagerStop::outside_proof(
        &fallback_cancel,
        fallback_deadline,
    ));
    effective.check_preflight()?;
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = command.spawn().map_err(PreflightError::Host)?;
    wait_manager(&mut child, effective, stop_manager)
}

fn bounded_output(
    command: &mut Command,
    stop: Option<ManagerStop<'_>>,
) -> Result<std::process::Output, PreflightError> {
    let fallback_cancel = filament_exact::Cancel::new();
    let fallback_deadline = Instant::now().checked_add(Duration::from_secs(5));
    let effective = stop.unwrap_or(ManagerStop::outside_proof(
        &fallback_cancel,
        fallback_deadline,
    ));
    effective.check_preflight()?;
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(PreflightError::Host)?;
    wait_manager(&mut child, effective, stop_manager)?;
    child.wait_with_output().map_err(PreflightError::Host)
}

fn wait_manager(
    child: &mut Child,
    stop: ManagerStop<'_>,
    cleanup: impl FnOnce(&mut Child) -> io::Result<()>,
) -> Result<ExitStatus, PreflightError> {
    loop {
        if let Err(observed) = stop.check_preflight() {
            return Err(settle_preflight_cleanup(
                observed,
                cleanup(child),
                "manager process cleanup",
            ));
        }
        if let Some(status) = child.try_wait().map_err(PreflightError::Host)? {
            return Ok(status);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn settle_preflight_cleanup(
    error: PreflightError,
    cleanup: io::Result<()>,
    action: &str,
) -> PreflightError {
    match (error, cleanup) {
        (error, Ok(())) => error,
        (PreflightError::Stop(stop), Err(cleanup)) => {
            PreflightError::StopWithCleanup { stop, cleanup }
        }
        (
            PreflightError::StopWithCleanup {
                stop,
                cleanup: prior,
            },
            Err(cleanup),
        ) => PreflightError::StopWithCleanup {
            stop,
            cleanup: io::Error::other(format!("{prior}; {action} failed: {cleanup}")),
        },
        (PreflightError::Host(error), Err(cleanup)) => PreflightError::Host(io::Error::new(
            error.kind(),
            format!("{error}; {action} failed: {cleanup}"),
        )),
    }
}

/// Validated per-run scope evidence, captured while the unit is live.
#[derive(Clone, Debug)]
pub(super) struct MemoryScope {
    /// systemd unit name.
    pub unit: String,
    /// cgroup-v2 directory containing every process in the unit.
    pub path: PathBuf,
    /// Latest counter observed while the cgroup was available.
    pub(super) observed_oom_kills: Arc<AtomicU64>,
    pub(super) proof_ceiling: Option<ProofMemoryCeiling>,
    pub(super) root_identity: Option<(u64, u64)>,
}

pub(super) fn scope_identity(path: &Path) -> io::Result<(u64, u64)> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() {
        return Err(io::Error::other("memory scope is not a cgroup directory"));
    }
    Ok((metadata.dev(), metadata.ino()))
}

impl MemoryScope {
    pub(super) fn observe_oom_kill_count(&self) {
        // An OOM kill alone need not come from the candidate's hard ceiling.
        // Root telemetry uses local event deltas, or the manager's terminal
        // OOM result if whole-group teardown ended the private exchange.
        if self.root_identity.is_some() {
            return;
        }
        if let Ok(count) = cgroup_counter(&self.path, "oom_kill") {
            self.observed_oom_kills.fetch_max(count, Ordering::Relaxed);
        }
    }
}

/// A confirmed proof child's requested and enforced memory ceilings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProofMemoryCeiling {
    requested: NonZeroU64,
    effective: NonZeroU64,
}

impl ProofMemoryCeiling {
    fn for_pages(requested: u64, page_size: NonZeroU64) -> Option<Self> {
        Some(Self {
            requested: NonZeroU64::new(requested)?,
            effective: NonZeroU64::new(requested - requested % page_size.get())?,
        })
    }

    /// The admitted request passed to the scope manager, in bytes.
    pub const fn requested_bytes(self) -> NonZeroU64 {
        self.requested
    }

    /// The confirmed controller ceiling after rounding down to system pages.
    pub const fn effective_bytes(self) -> NonZeroU64 {
        self.effective
    }
}

pub(super) fn proof_memory_ceiling(requested: u64) -> Result<ProofMemoryCeiling, PreflightError> {
    use nix::unistd::{sysconf, SysconfVar};

    let page_size = sysconf(SysconfVar::PAGE_SIZE)
        .map_err(|error| PreflightError::Host(error.into()))?
        .and_then(|bytes| u64::try_from(bytes).ok())
        .and_then(NonZeroU64::new)
        .ok_or_else(|| {
            PreflightError::Host(io::Error::other("host did not report its page size"))
        })?;
    ProofMemoryCeiling::for_pages(requested, page_size).ok_or_else(|| {
        PreflightError::Host(io::Error::other(
            "proof memory ceiling is smaller than one host page",
        ))
    })
}

/// Confirm the launched scope's controller ceiling and whole-unit policy.
fn confirm_memory_scope(
    unit: &str,
    limit: u64,
    waiter: u32,
    stop: ManagerStop<'_>,
) -> Result<MemoryScope, PreflightError> {
    let output = bounded_output(
        Command::new("systemctl").args([
            "--user",
            "show",
            "--property=LoadState,ControlGroup,MemoryMax,MemorySwapMax,ActiveState,Result",
            unit,
        ]),
        Some(stop),
    )?;
    let proof_ceiling = stop
        .proof
        .map(|_| proof_memory_ceiling(limit))
        .transpose()?;
    confirm_memory_scope_output(
        unit,
        limit,
        proof_ceiling,
        waiter,
        Path::new("/sys/fs/cgroup"),
        &output,
        stop.proof.is_some_and(|child| child.root_scope.is_some()),
    )
}

#[implements("FR-028-AC-21", "FR-045-AC-3")]
fn confirm_memory_scope_output(
    unit: &str,
    limit: u64,
    proof_ceiling: Option<ProofMemoryCeiling>,
    waiter: u32,
    cgroup_mount: &Path,
    output: &std::process::Output,
    root_candidate: bool,
) -> Result<MemoryScope, PreflightError> {
    let properties = String::from_utf8_lossy(&output.stdout);
    let property = |key: &str| {
        properties
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{key}=")))
    };
    if property("LoadState") == Some("not-found") {
        return Err(PreflightError::Host(io::Error::new(
            io::ErrorKind::NotFound,
            "launch memory scope was removed before confirmation",
        )));
    }
    if !output.status.success() {
        return Err(PreflightError::Host(io::Error::other(
            "host could not inspect the launched memory scope",
        )));
    }
    if property("LoadState") != Some("loaded") || property("ActiveState") != Some("active") {
        return Err(PreflightError::Host(io::Error::other(format!(
            "launch memory scope was not active (ActiveState={:?}, Result={:?})",
            property("ActiveState"),
            property("Result")
        ))));
    }
    let Some(cgroup) = property("ControlGroup").filter(|value| !value.is_empty()) else {
        return Err(PreflightError::Host(io::Error::other(
            "active launch memory scope did not report a cgroup",
        )));
    };
    let cgroup_path = Path::new(cgroup);
    let relative = cgroup_path.strip_prefix("/").ok().filter(|path| {
        path.file_name().is_some_and(|name| name == unit)
            && path
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
    });
    let Some(relative) = relative else {
        return Err(PreflightError::Host(io::Error::other(format!(
            "host returned an invalid cgroup path for the memory scope: {cgroup:?}"
        ))));
    };
    if property("MemoryMax").and_then(|value| value.parse::<u64>().ok()) != Some(limit)
        || property("MemorySwapMax") != Some("0")
    {
        return Err(PreflightError::Host(io::Error::other(
            "launched scope does not have the requested memory and swap policy",
        )));
    }
    let path = cgroup_mount.join(relative);
    let directory = open_scope_directory(cgroup_mount, relative).map_err(PreflightError::Host)?;
    let metadata = directory.metadata().map_err(PreflightError::Host)?;
    let identity = (metadata.dev(), metadata.ino());
    let read = |file: &str| -> Result<String, PreflightError> {
        let read = || -> io::Result<String> {
            let mut contents = String::new();
            open_scope_file(&directory, file, OFlags::RDONLY)?.read_to_string(&mut contents)?;
            Ok(contents)
        };
        read().map_err(|error| {
            PreflightError::Host(io::Error::new(error.kind(), format!("{file}: {error}")))
        })
    };
    let cgroup_max = read("memory.max")?;
    let cgroup_swap = read("memory.swap.max")?;
    let effective = proof_ceiling.map_or(limit, |ceiling| ceiling.effective_bytes().get());
    if cgroup_max.trim().parse::<u64>().ok() != Some(effective) || cgroup_swap.trim() != "0" {
        return Err(PreflightError::Host(io::Error::other(
            "launched cgroup does not enforce the exact memory and swap ceilings",
        )));
    }
    if !read("cgroup.procs")?
        .lines()
        .any(|line| line.trim().parse() == Ok(waiter))
        || !read("cgroup.events")?
            .lines()
            .any(|line| line.trim() == "populated 1")
    {
        return Err(PreflightError::Host(io::Error::other(
            "readiness waiter is not in the confirmed cgroup",
        )));
    }
    if scope_identity(&path).map_err(PreflightError::Host)? != identity {
        return Err(PreflightError::Host(io::Error::other(
            "cgroup identity changed during scope confirmation",
        )));
    }
    // The parked waiter has established membership. Only the trusted parent
    // writes the fixed controller file, through this already-verified directory.
    open_scope_file(&directory, "memory.oom.group", OFlags::WRONLY)
        .and_then(|mut control| control.write_all(b"1\n"))
        .map_err(|error| {
            PreflightError::Host(io::Error::new(
                error.kind(),
                format!("memory.oom.group: {error}"),
            ))
        })?;
    if read("memory.oom.group")?.trim() != "1" {
        return Err(PreflightError::Host(io::Error::other(
            "launched cgroup did not retain whole-group OOM killing",
        )));
    }
    if scope_identity(&path).map_err(PreflightError::Host)? != identity {
        return Err(PreflightError::Host(io::Error::other(
            "cgroup identity changed while setting whole-group OOM killing",
        )));
    }
    Ok(MemoryScope {
        unit: unit.to_owned(),
        path,
        observed_oom_kills: Arc::new(AtomicU64::new(0)),
        proof_ceiling,
        root_identity: root_candidate.then_some(identity),
    })
}

fn open_scope_directory(mount: &Path, relative: &Path) -> io::Result<File> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut directory = File::from(rustix::fs::open(mount, flags, Mode::empty())?);
    for component in relative.components() {
        directory = File::from(openat(
            &directory,
            component.as_os_str(),
            flags,
            Mode::empty(),
        )?);
    }
    Ok(directory)
}

fn open_scope_file(directory: &File, name: &str, access: OFlags) -> io::Result<File> {
    let flags = access | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = File::from(openat(directory, name, flags, Mode::empty())?);
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("expected a cgroup controller file"));
    }
    Ok(file)
}

fn cgroup_counter(path: &Path, counter: &str) -> io::Result<u64> {
    let events = fs::read_to_string(path.join("memory.events"))?;
    events
        .lines()
        .find_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            (fields.next() == Some(counter))
                .then(|| fields.next()?.parse().ok())
                .flatten()
        })
        .ok_or_else(|| io::Error::other(format!("cgroup has no {counter} memory event counter")))
}

/// OOM is confirmed only by systemd's terminal OOM result or an observed positive counter.
pub(super) fn memory_scope_oom_killed(
    scope: &MemoryScope,
    mut sample_during_teardown: impl FnMut(),
) -> MemoryScopeSettlement {
    memory_scope_oom_killed_with(
        scope,
        &mut sample_during_teardown,
        |sample| kill_memory_scope_with(scope, sample),
        || terminal_memory_scope_result(&scope.unit),
    )
}

fn memory_scope_oom_killed_with(
    scope: &MemoryScope,
    sample_during_teardown: &mut dyn FnMut(),
    mut teardown: impl FnMut(&mut dyn FnMut()) -> io::Result<()>,
    terminal_result: impl FnOnce() -> io::Result<String>,
) -> MemoryScopeSettlement {
    let cleanup_error = teardown(sample_during_teardown).err();
    // The cgroup may disappear at teardown; only evidence sampled while it existed is retained.
    let current_oom_kills = scope.observed_oom_kills.load(Ordering::Relaxed);
    let result = terminal_result();
    let memory_exceeded = if result.as_ref().is_ok_and(|result| result == "oom-kill")
        || current_oom_kills > 0
    {
        Ok(true)
    } else {
        match result {
            Ok(result) if result == "success" || result == "signal" => {
                Err(io::Error::other(format!(
                    "signal termination lacked authoritative memory exhaustion evidence (Result={result})"
                )))
            }
            Ok(result) => Err(io::Error::other(format!(
                "host returned unsupported terminal memory-scope result {result:?}"
            ))),
            Err(error) => Err(io::Error::other(format!(
                "terminal memory-scope result was unavailable and no OOM counter was observed: {error}"
            ))),
        }
    };
    MemoryScopeSettlement {
        memory_exceeded,
        cleanup_error,
    }
}

fn terminal_memory_scope_result(unit: &str) -> io::Result<String> {
    let output = systemctl_show(unit, "Result")?;
    if !output.status.success() {
        return Err(io::Error::other(
            "host did not retain the terminal memory-scope result",
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Kill every unit member and confirm that the cgroup has become empty or been removed.
pub(super) fn kill_memory_scope(scope: &MemoryScope) -> io::Result<()> {
    kill_memory_scope_with(scope, || {})
}

fn kill_memory_scope_with(
    scope: &MemoryScope,
    mut sample_during_teardown: impl FnMut(),
) -> io::Result<()> {
    if !cgroup_empty(&scope.path)? {
        sample_during_teardown();
        let result = bounded_output(
            Command::new("systemctl").args([
                "--user",
                "kill",
                "--kill-who=all",
                "--signal=SIGKILL",
                &scope.unit,
            ]),
            None,
        )
        .map_err(preflight_io)?;
        if !result.status.success() && scope.path.exists() {
            return Err(io::Error::other(
                String::from_utf8_lossy(&result.stderr).trim().to_owned(),
            ));
        }
    }
    let until = Instant::now() + Duration::from_secs(5);
    let mut terminal_error = None;
    loop {
        let empty = cgroup_empty(&scope.path)?;
        if empty {
            sample_during_teardown();
            match confirm_terminal_memory_scope(scope) {
                Ok(()) => return Ok(()),
                Err(error) => terminal_error = Some(error),
            }
        }
        if Instant::now() >= until {
            return Err(terminal_error.unwrap_or_else(|| {
                io::Error::other("memory scope did not become empty after teardown")
            }));
        }
        if !empty {
            sample_during_teardown();
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn cgroup_empty(path: &Path) -> io::Result<bool> {
    match fs::read_to_string(path.join("cgroup.events")) {
        Ok(events) => Ok(events.lines().any(|line| line.trim() == "populated 0")),
        Err(error) if error.kind() == io::ErrorKind::NotFound && !path.try_exists()? => Ok(true),
        Err(error) => Err(error),
    }
}

pub(super) fn confirm_terminal_memory_scope(scope: &MemoryScope) -> io::Result<()> {
    let output = bounded_output(
        Command::new("systemctl").args([
            "--user",
            "show",
            "--property=LoadState,ActiveState",
            &scope.unit,
        ]),
        None,
    )
    .map_err(preflight_io)?;
    let properties = String::from_utf8_lossy(&output.stdout);
    let property = |key: &str| {
        properties
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{key}=")))
    };
    if property("LoadState") == Some("not-found") && !scope.path.try_exists()? {
        return Ok(());
    }
    if !output.status.success() || !matches!(property("ActiveState"), Some("inactive" | "failed")) {
        return Err(io::Error::other(
            "host did not confirm terminal memory-scope state",
        ));
    }
    Ok(())
}

/// Tear down a scope whose controller evidence was unavailable.
pub(super) fn kill_memory_scope_by_unit(unit: &str) -> io::Result<()> {
    let output = bounded_output(
        Command::new("systemctl").args([
            "--user",
            "show",
            "--property=LoadState,ControlGroup,ActiveState,Result",
            unit,
        ]),
        None,
    )
    .map_err(preflight_io)?;
    let properties = String::from_utf8_lossy(&output.stdout);
    let property = |key: &str| {
        properties
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{key}=")))
    };
    if property("LoadState") == Some("not-found") {
        return Ok(());
    }
    if !output.status.success() {
        return Err(io::Error::other(
            "could not locate unconfirmed memory scope for teardown",
        ));
    }
    let cgroup = property("ControlGroup").unwrap_or_default();
    if cgroup.is_empty()
        && matches!(property("ActiveState"), Some("inactive" | "failed"))
        && matches!(property("Result"), Some("success" | "oom-kill"))
    {
        return Ok(());
    }
    if cgroup.is_empty() {
        return Err(io::Error::other(
            "unconfirmed memory scope has no cgroup path",
        ));
    }
    let path = Path::new("/sys/fs/cgroup").join(cgroup.trim_start_matches('/'));
    let deadline = Instant::now().checked_add(Duration::from_secs(5));
    if !cgroup_empty(&path)? {
        let cleanup_cancel = filament_exact::Cancel::new();
        let killed = bounded_output(
            Command::new("systemctl").args([
                "--user",
                "kill",
                "--kill-who=all",
                "--signal=SIGKILL",
                unit,
            ]),
            Some(ManagerStop::outside_proof(&cleanup_cancel, deadline)),
        )
        .map_err(preflight_io)?;
        if !killed.status.success() && path.exists() {
            return Err(io::Error::other("could not kill unconfirmed memory scope"));
        }
    }
    loop {
        if cgroup_empty(&path)? {
            let scope = MemoryScope {
                unit: unit.to_owned(),
                path: path.clone(),
                observed_oom_kills: Arc::new(AtomicU64::new(0)),
                proof_ceiling: None,
                root_identity: None,
            };
            if confirm_terminal_memory_scope(&scope).is_ok() {
                return Ok(());
            }
        }
        if deadline.is_some_and(|until| Instant::now() >= until) {
            return Err(io::Error::other(
                "unconfirmed memory scope did not become empty",
            ));
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn preflight_io(error: PreflightError) -> io::Error {
    match error {
        PreflightError::Host(error) => error,
        PreflightError::Stop(_) | PreflightError::StopWithCleanup { .. } => {
            io::Error::other("unexpected stop while cleaning up memory scope")
        }
    }
}

fn stop_manager(child: &mut Child) -> io::Result<()> {
    match child.kill() {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => {}
        Err(error) => return Err(error),
    }
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if child.try_wait()?.is_some() {
            return Ok(());
        }
        if Instant::now() >= until {
            return Err(io::Error::other(
                "manager process did not stop within the cleanup bound",
            ));
        }
        thread::sleep(Duration::from_millis(20));
    }
}

static MEMORY_UNIT_SEQUENCE: AtomicU64 = AtomicU64::new(1);

pub(super) fn fresh_memory_unit() -> String {
    format!(
        "cgk-{}-{}.scope",
        std::process::id(),
        MEMORY_UNIT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )
}

/// Wrap a command in a host scope whose memory limit is active before its first instruction.
pub(super) fn memory_limited_command(
    command: Command,
    memory_limit_bytes: u64,
    clear_environment: bool,
) -> io::Result<ScopedCommand> {
    let unit = fresh_memory_unit();
    let wrapper = scope_command(&unit, memory_limit_bytes);
    let (command, gate) = scope_gate::prepare(Some(wrapper), &command, clear_environment)?;
    Ok(ScopedCommand {
        command,
        unit,
        gate,
    })
}

pub(super) fn scope_command(unit: &str, memory_limit_bytes: u64) -> Command {
    let mut scoped = Command::new("systemd-run");
    scoped.args([
        "--user",
        "--scope",
        "--quiet",
        "--unit",
        unit,
        &format!("--property=MemoryMax={memory_limit_bytes}"),
        "--property=MemorySwapMax=0",
        "--",
    ]);
    scoped
}

fn systemctl_show(unit: &str, property: &str) -> io::Result<std::process::Output> {
    bounded_output(
        Command::new("systemctl").args([
            "--user",
            "show",
            &format!("--property={property}"),
            "--value",
            unit,
        ]),
        None,
    )
    .map_err(preflight_io)
}

impl ProcessGroupMemorySource for SystemProcessGroupMemory {
    // `memory.stat` is flushed lazily and reads zero for a small, short-lived group, so each
    // member's resident set is read and summed.
    #[implements("FR-028-AC-21", "FR-045-AC-3")]
    fn resident_bytes(&self, _launcher: u32, scope: &Path) -> io::Result<u64> {
        fs::read_to_string(scope.join("cgroup.procs"))?
            .lines()
            .try_fold(0_u64, |total, member| {
                total
                    .checked_add(member_resident_bytes(member)?)
                    .ok_or_else(|| io::Error::other("cgroup resident-memory sum overflowed"))
            })
    }
}

/// The resident set of one scope member; zero for one that has exited.
fn member_resident_bytes(member: &str) -> io::Result<u64> {
    let status = match fs::read_to_string(Path::new("/proc").join(member).join("status")) {
        Ok(status) => status,
        // The member left between the two reads.
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                || error.raw_os_error() == Some(rustix::io::Errno::SRCH.raw_os_error()) =>
        {
            return Ok(0)
        }
        Err(error) => return Err(error),
    };
    // An exited, unreaped member reports no `VmRSS` line.
    let Some(line) = status.lines().find_map(|line| line.strip_prefix("VmRSS:")) else {
        return Ok(0);
    };
    line.split_ascii_whitespace()
        .next()
        .and_then(|kibibytes| kibibytes.parse::<u64>().ok())
        .and_then(|kibibytes| kibibytes.checked_mul(1024))
        .ok_or_else(|| io::Error::other("process status has an unreadable VmRSS"))
}

/// The unit a [`PeakMemorySource`] reports in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemoryUnit {
    /// Bytes, as `ru_maxrss` is on macOS.
    Bytes,
    /// Kibibytes, as `ru_maxrss` is on Linux.
    Kibibytes,
}

/// One peak figure in the unit its source reports.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PeakReading {
    /// The figure, in `unit`.
    pub value: u64,
    /// The unit of `value`.
    pub unit: MemoryUnit,
}

impl PeakReading {
    /// The figure in bytes, or none when it does not fit a `u64`.
    fn bytes(self) -> Option<u64> {
        match self.unit {
            MemoryUnit::Bytes => Some(self.value),
            MemoryUnit::Kibibytes => self.value.checked_mul(1024),
        }
    }
}

/// A named source of the peak resident memory of a finished run.
pub trait PeakMemorySource: Debug + Send + Sync {
    /// The name the evidence records beside the peak.
    fn name(&self) -> &str;

    /// The largest resident set of any one process in the run whose launcher had process id
    /// `launcher`, or none when the environment provides none.
    fn peak(&self, launcher: u32) -> Option<PeakReading>;
}

/// The source of an environment that provides no peak: runs record none.
#[derive(Debug)]
pub(super) struct NoPeakMemory;

impl PeakMemorySource for NoPeakMemory {
    fn name(&self) -> &str {
        "none"
    }

    fn peak(&self, _launcher: u32) -> Option<PeakReading> {
        None
    }
}

/// The peak memory recorded by one launch, with the name of the source that provided it.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryObservation {
    /// The name of the source that provided the peak. Absent when none provided one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Largest resident set of any one process of the run, in bytes. Absent when the environment
    /// provided none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peak_resident_bytes: Option<u64>,
    /// Host cleanup uncertainty retained alongside a caller cancellation or deadline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enforcement_error: Option<String>,
    /// The confirmed proof ceiling's requested and effective byte counts.
    #[serde(skip)]
    pub proof_ceiling: Option<ProofMemoryCeiling>,
}

impl MemoryObservation {
    /// The observation of `source` for the run led by `launcher`, normalised to bytes.
    pub(super) fn observe(source: &dyn PeakMemorySource, launcher: u32) -> Self {
        match source.peak(launcher).and_then(PeakReading::bytes) {
            Some(bytes) => Self {
                source: Some(source.name().to_owned()),
                peak_resident_bytes: Some(bytes),
                enforcement_error: None,
                proof_ceiling: None,
            },
            None => Self::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use ix_trace_rs::trace;
    #[cfg(target_os = "linux")]
    use std::os::unix::process::ExitStatusExt;

    #[trace("FR-028-AC-21", "TC-039")]
    #[test]
    fn launch_scope_carries_exact_limit_and_swap_policy() {
        let unit = fresh_memory_unit();
        let command = scope_command(&unit, 67_108_864);
        let args: Vec<String> = command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();
        assert!(unit.ends_with(".scope"));
        assert!(args
            .iter()
            .any(|arg| arg == "--property=MemoryMax=67108864"));
        assert!(args.iter().any(|arg| arg == "--property=MemorySwapMax=0"));
        assert!(!args
            .iter()
            .any(|arg| arg.starts_with("--property=OOMPolicy=")));
    }

    #[cfg(target_os = "linux")]
    #[trace("FR-028-AC-21", "FR-045-AC-3", "TC-039", "TC-059")]
    #[test]
    fn scope_gate_refuses_unconfirmed_memory_controls_before_target_exec() {
        let root = std::env::temp_dir().join(fresh_memory_unit());
        let scope = root.join("wrong.scope");
        fs::create_dir_all(&scope).unwrap();
        let marker = root.join("target-ran");
        let oom_group = scope.join("memory.oom.group");
        let limit = 64 * 1024 * 1024;
        for (manager_limit, controller_limit, member_is_waiter, has_oom_group, expected) in [
            (
                limit + 4096,
                limit,
                true,
                true,
                "requested memory and swap policy",
            ),
            (
                limit,
                limit + 4096,
                true,
                true,
                "exact memory and swap ceilings",
            ),
            (
                limit,
                limit,
                false,
                true,
                "waiter is not in the confirmed cgroup",
            ),
            (limit, limit, true, false, "memory.oom.group"),
        ] {
            let mut target = Command::new("/usr/bin/touch");
            target.arg(&marker);
            let (mut command, gate) = scope_gate::prepare(None, &target, false).unwrap();
            let mut child = command.spawn().unwrap();
            fs::write(scope.join("memory.max"), controller_limit.to_string()).unwrap();
            fs::write(scope.join("memory.swap.max"), "0\n").unwrap();
            if has_oom_group {
                fs::write(&oom_group, "0\n").unwrap();
            } else {
                fs::remove_file(&oom_group).unwrap();
            }
            fs::write(scope.join("cgroup.events"), "populated 1\n").unwrap();
            let member = if member_is_waiter {
                child.id()
            } else {
                child.id() + 1
            };
            fs::write(scope.join("cgroup.procs"), member.to_string()).unwrap();

            let cancel = filament_exact::Cancel::new();
            let deadline = Some(Instant::now() + Duration::from_secs(5));
            let result = gate.authorize(ManagerStop::outside_proof(&cancel, deadline), |waiter| {
                confirm_memory_scope_output(
                    "wrong.scope", limit, None, waiter, &root,
                        &std::process::Output {
                            status: ExitStatus::from_raw(0),
                            stdout: format!(
                                "LoadState=loaded\nActiveState=active\nControlGroup=/wrong.scope\nMemoryMax={manager_limit}\nMemorySwapMax=0\n"
                            ).into_bytes(),
                            stderr: Vec::new(),
                        },
                        false,
                )
            });
            assert!(matches!(
                result, Err(PreflightError::Host(error)) if error.to_string().contains(expected)
            ));
            assert!(!child.wait().unwrap().success());
            if has_oom_group {
                assert_eq!(fs::read_to_string(&oom_group).unwrap(), "0\n");
            } else {
                assert!(!oom_group.exists());
            }
            assert!(
                !marker.exists(),
                "target executed despite refused scope: {expected}"
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[trace("FSpec-FR-833-AC-27", "FR-045-AC-3")]
    #[test]
    fn proof_scope_confirms_only_the_exact_page_floor() {
        let requested = 5_000_000_000;
        let effective = 4_999_999_488;
        let ceiling = ProofMemoryCeiling::for_pages(requested, NonZeroU64::new(4096).unwrap())
            .expect("a usable page-rounded proof ceiling");
        assert_eq!(ceiling.requested_bytes().get(), requested);
        assert_eq!(ceiling.effective_bytes().get(), effective);

        let root = std::env::temp_dir().join(fresh_memory_unit());
        let scope = root.join("proof.scope");
        fs::create_dir_all(&scope).unwrap();
        let oom_group = scope.join("memory.oom.group");
        fs::write(scope.join("memory.swap.max"), "0\n").unwrap();
        fs::write(scope.join("cgroup.events"), "populated 1\n").unwrap();
        fs::write(scope.join("cgroup.procs"), "42\n").unwrap();
        let output = std::process::Output {
            status: ExitStatus::from_raw(0),
            stdout: format!(
                "LoadState=loaded\nActiveState=active\nControlGroup=/proof.scope\nMemoryMax={requested}\nMemorySwapMax=0\n"
            ).into_bytes(),
            stderr: Vec::new(),
        };

        for controller_limit in [effective - 4096, effective, requested, effective + 4096] {
            fs::write(scope.join("memory.max"), controller_limit.to_string()).unwrap();
            fs::write(&oom_group, "0\n").unwrap();
            let observed = confirm_memory_scope_output(
                "proof.scope",
                requested,
                Some(ceiling),
                42,
                &root,
                &output,
                true,
            );
            if controller_limit == effective {
                let confirmed = observed.unwrap();
                assert_eq!(confirmed.proof_ceiling, Some(ceiling));
                assert_eq!(
                    confirmed.root_identity,
                    Some(scope_identity(&scope).unwrap())
                );
                assert_eq!(fs::read_to_string(&oom_group).unwrap(), "1\n");
            } else {
                assert!(
                    matches!(observed, Err(PreflightError::Host(error)) if error.to_string().contains("exact memory and swap ceilings"))
                );
                assert_eq!(fs::read_to_string(&oom_group).unwrap(), "0\n");
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[trace("FR-028-AC-21", "FR-045-AC-3", "TC-039", "TC-059")]
    #[test]
    fn scope_gate_refuses_a_removed_unit_on_the_first_manager_read() {
        let marker = std::env::temp_dir().join(fresh_memory_unit());
        for status in [ExitStatus::from_raw(0), ExitStatus::from_raw(1 << 8)] {
            let mut target = Command::new("/usr/bin/touch");
            target.arg(&marker);
            let (mut command, gate) = scope_gate::prepare(None, &target, false).unwrap();
            let mut child = command.spawn().unwrap();
            let cancel = filament_exact::Cancel::new();
            let deadline = Instant::now() + Duration::from_secs(5);
            let result = gate.authorize(
                ManagerStop::outside_proof(&cancel, Some(deadline)),
                |waiter| {
                    confirm_memory_scope_output(
                        "removed.scope",
                        64 * 1024 * 1024,
                        None,
                        waiter,
                        Path::new("/sys/fs/cgroup"),
                        &std::process::Output {
                            status,
                            stdout: b"LoadState=not-found\nActiveState=inactive\nControlGroup=\n"
                                .to_vec(),
                            stderr: Vec::new(),
                        },
                        false,
                    )
                },
            );
            assert!(matches!(
                result,
                Err(PreflightError::Host(error)) if error.kind() == io::ErrorKind::NotFound
            ));
            assert!(
                Instant::now() < deadline,
                "removed scope reached the launch deadline"
            );
            assert!(!child.wait().unwrap().success());
            assert!(
                !marker.exists(),
                "target executed after the scope was removed"
            );
        }
    }

    #[test]
    fn terminal_oom_result_is_authoritative_without_a_counter_read() {
        let scope = MemoryScope {
            unit: "fresh.scope".to_owned(),
            path: PathBuf::new(),
            observed_oom_kills: Arc::new(AtomicU64::new(0)),
            proof_ceiling: None,
            root_identity: None,
        };
        let settlement = memory_scope_oom_killed_with(
            &scope,
            &mut || {},
            |_| Ok(()),
            || Ok("oom-kill".to_owned()),
        );
        assert!(settlement.memory_exceeded.unwrap());
        assert!(settlement.cleanup_error.is_none());
    }

    #[test]
    fn observed_oom_counter_confirms_signal_when_result_is_unavailable() {
        let scope = MemoryScope {
            unit: "fresh.scope".to_owned(),
            path: PathBuf::new(),
            observed_oom_kills: Arc::new(AtomicU64::new(1)),
            proof_ceiling: None,
            root_identity: None,
        };
        let settlement = memory_scope_oom_killed_with(
            &scope,
            &mut || {},
            |_| Err(io::Error::other("scope teardown unavailable")),
            || Err(io::Error::other("systemd Result unavailable")),
        );
        assert!(settlement.memory_exceeded.unwrap());
        assert!(settlement
            .cleanup_error
            .unwrap()
            .to_string()
            .contains("scope teardown unavailable"));
    }

    #[test]
    fn signal_without_oom_evidence_or_result_is_refused() {
        let scope = MemoryScope {
            unit: "fresh.scope".to_owned(),
            path: PathBuf::new(),
            observed_oom_kills: Arc::new(AtomicU64::new(0)),
            proof_ceiling: None,
            root_identity: None,
        };
        let settlement = memory_scope_oom_killed_with(
            &scope,
            &mut || {},
            |_| Ok(()),
            || Err(io::Error::other("systemd Result unavailable")),
        );
        let error = settlement.memory_exceeded.unwrap_err();
        assert!(error.to_string().contains("systemd Result unavailable"));
        assert!(settlement.cleanup_error.is_none());
    }

    #[test]
    fn manager_preflight_preserves_cancellation_while_command_is_running() {
        let cancel = Arc::new(filament_exact::Cancel::new());
        let requested = Arc::clone(&cancel);
        let canceller = thread::spawn(move || {
            thread::sleep(Duration::from_millis(40));
            requested.cancel(filament_exact::CancelCause::Requested);
        });
        let mut manager = Command::new("sleep");
        manager.arg("10");
        let result = bounded_status(
            &mut manager,
            Some(ManagerStop::outside_proof(
                &cancel,
                Instant::now().checked_add(Duration::from_secs(2)),
            )),
        );
        canceller.join().unwrap();
        assert!(matches!(
            result,
            Err(PreflightError::Stop(PreflightStop::Cancelled(
                filament_exact::CancelCause::Requested
            )))
        ));
    }

    #[test]
    #[trace("FSpec-FR-833-AC-28")]
    fn proof_manager_latches_the_phase_deadline_before_cleanup() {
        use crate::proof::{ProofBudget, ProofCeilings};
        use filament_exact::{Cancel, CancelCause, StopCause, StopRecord};

        let cancel = Cancel::new();
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            None,
            None,
            &cancel,
        );
        let proof = budget.child(None).unwrap();
        let mut process = Command::new("/bin/sleep").arg("10").spawn().unwrap();
        let watch = ManagerStop {
            cancel: &cancel,
            deadline: Some(Instant::now()),
            proof: Some(&proof),
            probe_deadline: None,
        };
        let result = wait_manager(&mut process, watch, |process| {
            let first = budget
                .stopped()
                .expect("the manager observed the stop before cleanup");
            cancel.cancel(CancelCause::Requested);
            let later = budget.stop(StopRecord::interruption(CancelCause::Requested));
            assert_eq!(first, later);
            assert_eq!(first.cause, StopCause::Deadline);
            stop_manager(process)?;
            Err(io::Error::other("scope terminal state unavailable"))
        });
        assert!(matches!(
            result,
            Err(PreflightError::StopWithCleanup {
                stop: PreflightStop::TimedOut,
                ..
            })
        ));
    }

    #[test]
    #[trace("FSpec-FR-833-AC-28")]
    fn scope_probe_timeout_is_host_failure_without_latching_the_proof() {
        use crate::proof::{ProofBudget, ProofCeilings};

        let cancel = filament_exact::Cancel::new();
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            None,
            None,
            &cancel,
        );
        let proof = budget.child(None).unwrap();
        let mut process = Command::new("/bin/sleep").arg("10").spawn().unwrap();
        let watch = ManagerStop {
            cancel: &cancel,
            deadline: None,
            proof: Some(&proof),
            probe_deadline: Some(Instant::now()),
        };
        let result = wait_manager(&mut process, watch, |process| {
            stop_manager(process)?;
            Err(io::Error::other("probe cleanup evidence unavailable"))
        });
        assert!(matches!(result, Err(PreflightError::Host(error))
            if error.kind() == io::ErrorKind::TimedOut
                && error.to_string().contains("host memory scope probe exceeded its local five-second wait")
                && error.to_string().contains("probe cleanup evidence unavailable")
        ));
        assert!(process.try_wait().unwrap().is_some());
        assert!(budget.stopped().is_none());
    }

    #[test]
    #[trace("FSpec-FR-833-AC-28")]
    fn scope_probe_keeps_earlier_caller_deadline_or_cancellation() {
        use crate::proof::{ProofBudget, ProofCeilings};
        use filament_exact::{Cancel, CancelCause, StopCause};

        for (cancelled, expected, cause) in [
            (false, PreflightStop::TimedOut, StopCause::Deadline),
            (
                true,
                PreflightStop::Cancelled(CancelCause::Requested),
                StopCause::Cancelled,
            ),
        ] {
            let cancel = Cancel::new();
            let now = Instant::now();
            let budget = ProofBudget::new(now, ProofCeilings::default(), None, None, &cancel);
            let proof = budget.child(None).unwrap();
            if cancelled {
                cancel.cancel(CancelCause::Requested);
            }
            let watch = ManagerStop {
                cancel: &cancel,
                deadline: (!cancelled).then_some(now),
                proof: Some(&proof),
                probe_deadline: Some(now),
            };
            assert!(
                matches!(watch.check_preflight(), Err(PreflightError::Stop(stop)) if stop == expected)
            );
            assert_eq!(budget.stopped().unwrap().cause, cause);
        }
    }

    #[test]
    fn preflight_settlement_retains_requested_and_deadline_when_cleanup_fails() {
        for stop in [
            PreflightStop::Cancelled(filament_exact::CancelCause::Requested),
            PreflightStop::TimedOut,
            PreflightStop::WorkerAborted,
        ] {
            let error = settle_preflight_cleanup(
                PreflightError::Stop(stop.clone()),
                Err(io::Error::other("scope terminal state unavailable")),
                "scope cleanup",
            );
            assert!(matches!(
                error,
                PreflightError::StopWithCleanup {
                    stop: retained,
                    cleanup,
                } if retained == stop && cleanup.to_string().contains("scope terminal state unavailable")
            ));
        }
    }
}
