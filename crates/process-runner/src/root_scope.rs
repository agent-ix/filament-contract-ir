// SPDX-License-Identifier: AGPL-3.0-or-later
//! Cgroup telemetry for a candidate proof root. Worker confinement and result
//! authentication are separate from this observation.

use std::{
    fs::File,
    io::{self, Read},
    num::NonZeroUsize,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

use filament_exact::{StopRecord, StorageLease};
use ix_trace_rs::implements;
use rustix::fs::{openat, Mode, OFlags};

use crate::{
    launch::{BoundedLaunch, LaunchOutcome, MemoryStop, ProofLaunchOptions, CAPTURE_SCRATCH_BYTES},
    memory::{scope_identity, MemoryScope, ProofMemoryCeiling},
    owners::LaunchOwners,
    proof::ProofBudget,
    root_worker::{RootWorkerCommand, RootWorkerControl, RootWorkerHandoff},
    root_worker_output::ProofOutputRoot,
    scope_gate_wire::BootstrapFailure,
};

/// Deltas in the hierarchical cgroup `memory.events` counters.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RootMemoryEvents {
    /// Reclaims below the low boundary.
    pub low: u64,
    /// Throttles at the high boundary.
    pub high: u64,
    /// Attempts to cross the hard boundary.
    pub max: u64,
    /// Out-of-memory events.
    pub oom: u64,
    /// Processes killed by an OOM killer.
    pub oom_kill: u64,
    /// Group OOM kills.
    pub oom_group_kill: u64,
}

/// Memory evidence read from the same confirmed scope before grant and at teardown.
#[derive(Debug)]
pub struct RootScopeTelemetry {
    /// Requested and effective hard memory ceilings from the activation gate.
    pub ceiling: ProofMemoryCeiling,
    /// Hierarchical memory charge immediately before target grant.
    pub pre_grant_current_bytes: u64,
    /// Hierarchical cgroup peak at the terminal observation.
    pub peak_bytes: u64,
    /// Counter changes between pre-grant and terminal observations.
    pub events: RootMemoryEvents,
    /// From proof budget creation through confirmed cleanup and output collection.
    pub elapsed: Duration,
}

/// Why the launch did not produce root telemetry.
#[derive(Debug)]
pub enum RootScopeTelemetryError {
    /// The confirmed original cgroup was not observable at the required boundary.
    MissingObservation,
    /// The launcher did not establish authoritative terminal cleanup.
    UnconfirmedCleanup,
}

/// One candidate launch, with its capture lease and independent telemetry.
pub struct RootScopeLaunch {
    launch: BoundedLaunch,
    telemetry: Result<RootScopeTelemetry, RootScopeTelemetryError>,
    raw_target_status: Option<i32>,
    confined_ready: bool,
    cleanup_confirmed: bool,
    confinement_failure: Option<BootstrapFailure>,
    _capture: StorageLease,
}

impl RootScopeLaunch {
    /// The child completion, stop or refusal, including its whole output streams when present.
    pub const fn launch(&self) -> &BoundedLaunch {
        &self.launch
    }

    /// Independently observed cgroup telemetry. This alone provides no proof authority.
    pub fn telemetry(&self) -> Result<&RootScopeTelemetry, &RootScopeTelemetryError> {
        self.telemetry.as_ref()
    }

    /// Unix wait status reported by the authenticated waiter for the target itself.
    pub const fn raw_target_status(&self) -> Option<i32> {
        self.raw_target_status
    }

    /// The activated root cgroup was confirmed empty and terminal, and its launcher reaped.
    /// This can be available after a stop with no terminal telemetry or target status.
    pub const fn cleanup_confirmed(&self) -> bool {
        self.cleanup_confirmed
    }

    /// The trusted waiter observed a confined exec and verified root teardown.
    pub fn confinement_verified(&self) -> bool {
        self.confined_ready && self.cleanup_confirmed && self.telemetry.is_ok()
    }

    /// Kernel errno or typed facility refusal reported by the trusted bootstrap before exec.
    pub fn confinement_failure(&self) -> Option<io::Error> {
        self.confinement_failure.map(BootstrapFailure::error)
    }

    /// Stage and cause reported by the trusted bootstrap before a confined exec.
    pub fn confinement_diagnostic(&self) -> Option<io::Error> {
        self.confinement_failure.map(BootstrapFailure::diagnostic)
    }
}

/// Candidate worker launch and the original proof's disposition after cleanup.
pub struct RootWorkerCandidate<'a> {
    root: RootScopeLaunch,
    first_stop: Option<&'a StopRecord>,
    worker_aborted: bool,
}

impl<'a> RootWorkerCandidate<'a> {
    /// Root status and cleanup diagnostics, regardless of worker transport success.
    pub const fn root(&self) -> &RootScopeLaunch {
        &self.root
    }

    /// The first stop on the original budget takes precedence over protocol abort.
    pub const fn first_stop(&self) -> Option<&'a StopRecord> {
        self.first_stop
    }

    /// Whether the worker protocol requested explicit candidate teardown.
    pub const fn worker_aborted(&self) -> bool {
        self.worker_aborted
    }
}

/// A stop or launcher failure before a candidate result could be returned.
#[derive(Debug)]
pub enum RootScopeLaunchError<'a> {
    /// Original proof stop.
    Stopped(&'a StopRecord),
    /// Mechanism failure with the original operating-system diagnostic.
    Launch(io::Error),
    /// The worker protocol aborted before launch.
    WorkerAborted,
}

/// The in-worker path for the freshly created, supervisor-owned output directory.
pub const ROOT_WORKER_OUTPUT_DIRECTORY: &str = crate::scope_gate_wire::OUTPUT_DIRECTORY;

/// Filesystem authority for one confined worker. Only its fresh output leaf is writable
/// on the host. The working directory and protected roots stay read-only.
pub struct RootWorkerConfinement {
    working_directory: PathBuf,
    pub(super) output: Arc<ProofOutputRoot>,
}

impl RootWorkerConfinement {
    /// Create an empty private output directory under a supervisor-controlled staging parent.
    /// Supply the read-only source and toolchain roots in addition to the working directory.
    /// The supervisor must exclusively control the staging entries. It owns the resulting
    /// artifact directory and its eventual cleanup. Each output directory admits one launch.
    ///
    /// # Errors
    /// Returns an error if staging overlaps protected inputs or its identity cannot be verified.
    pub fn prepare(
        working_directory: &Path,
        protected_roots: &[PathBuf],
        staging_parent: &Path,
    ) -> io::Result<Self> {
        let working_directory = std::fs::canonicalize(working_directory)?;
        let mut protected = vec![working_directory.clone()];
        for root in protected_roots {
            protected.push(std::fs::canonicalize(root)?);
        }
        let output = Arc::new(ProofOutputRoot::create(staging_parent, &protected)?);
        Ok(Self {
            working_directory,
            output,
        })
    }

    /// Recheck the output directory identity before returning its supervisor-side path.
    ///
    /// # Errors
    /// Returns an error if the path no longer selects the originally created directory.
    pub fn output_path(&self) -> io::Result<&Path> {
        self.output.verify()?;
        Ok(self.output.path())
    }
}

impl ProofBudget {
    /// Launch a candidate root with an admitted shared capture allowance and a hard memory scope.
    ///
    /// # Errors
    /// A resource denial keeps the original proof stop. A launch failure retains the underlying
    /// process error. Missing telemetry is returned alongside the existing launch outcome.
    #[implements("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    pub fn launch_root_candidate(
        &self,
        command: Command,
        output_bytes: NonZeroUsize,
        owners: &LaunchOwners,
    ) -> Result<RootScopeLaunch, RootScopeLaunchError<'_>> {
        self.launch_root(command, output_bytes, owners, None)
    }

    /// Launch a candidate root that grants a separate worker endpoint only after scope activation.
    /// The supplied handoff must originate from this proof budget and the command must select
    /// the running executable. This operation never waits for the supervisor's application
    /// protocol or joins a supervisor thread.
    ///
    /// # Errors
    /// Returns the original proof stop, an early worker abort or an underlying launcher failure.
    pub fn launch_root_worker_candidate(
        &self,
        command: RootWorkerCommand,
        output_bytes: NonZeroUsize,
        owners: &LaunchOwners,
        handoff: RootWorkerHandoff<'_>,
    ) -> Result<RootWorkerCandidate<'_>, RootScopeLaunchError<'_>> {
        self.launch_worker(command, output_bytes, owners, handoff, None)
    }

    /// Launch the worker with the Linux confinement bootstrap. The supervisor endpoint
    /// becomes available after the trusted waiter confirms confined exec. Accepting a
    /// result also requires verified root teardown.
    ///
    /// # Errors
    /// Returns an original stop or launch failure. An unavailable bootstrap cannot become
    /// a confined target result.
    pub fn launch_confined_root_worker_candidate(
        &self,
        command: RootWorkerCommand,
        confinement: &RootWorkerConfinement,
        output_bytes: NonZeroUsize,
        owners: &LaunchOwners,
        handoff: RootWorkerHandoff<'_>,
    ) -> Result<RootWorkerCandidate<'_>, RootScopeLaunchError<'_>> {
        self.launch_worker(command, output_bytes, owners, handoff, Some(confinement))
    }

    fn launch_worker(
        &self,
        command: RootWorkerCommand,
        output_bytes: NonZeroUsize,
        owners: &LaunchOwners,
        mut handoff: RootWorkerHandoff<'_>,
        confinement: Option<&RootWorkerConfinement>,
    ) -> Result<RootWorkerCandidate<'_>, RootScopeLaunchError<'_>> {
        self.poll().map_err(RootScopeLaunchError::Stopped)?;
        if !std::ptr::eq(self, handoff.budget) {
            return Err(RootScopeLaunchError::Launch(io::Error::new(
                io::ErrorKind::InvalidInput,
                "root worker handoff belongs to a different proof",
            )));
        }
        if handoff.control.abort.requested() {
            self.poll().map_err(RootScopeLaunchError::Stopped)?;
            return Err(RootScopeLaunchError::WorkerAborted);
        }
        handoff.control.confined = confinement.is_some();
        if command.stdio && confinement.is_none() {
            return Err(RootScopeLaunchError::Launch(io::Error::new(
                io::ErrorKind::InvalidInput,
                "proof worker stdio requires confinement",
            )));
        }
        handoff.control.stdio = command.stdio;
        let command = same_binary_worker_command(command.command)
            .and_then(|mut command| {
                if let Some(confinement) = confinement {
                    handoff.control.output = Some(confinement.output.claim()?);
                    command.current_dir(&confinement.working_directory);
                }
                Ok(command)
            })
            .map_err(|error| {
                self.stopped().map_or(
                    RootScopeLaunchError::Launch(error),
                    RootScopeLaunchError::Stopped,
                )
            })?;
        let abort = handoff.control.abort.clone();
        let mut root = self.launch_root(command, output_bytes, owners, Some(handoff.control))?;
        let first_stop = self.poll().err();
        let worker_aborted = abort.requested();
        if (first_stop.is_some() || worker_aborted) && root.telemetry.is_ok() {
            root.telemetry = Err(RootScopeTelemetryError::MissingObservation);
        }
        Ok(RootWorkerCandidate {
            root,
            first_stop,
            worker_aborted,
        })
    }

    fn launch_root(
        &self,
        command: Command,
        output_bytes: NonZeroUsize,
        owners: &LaunchOwners,
        worker: Option<RootWorkerControl>,
    ) -> Result<RootScopeLaunch, RootScopeLaunchError<'_>> {
        let capture = self
            .retain(output_bytes.get() as u64)
            .map_err(RootScopeLaunchError::Stopped)?;
        let scratch = self
            .retain(CAPTURE_SCRATCH_BYTES)
            .map_err(RootScopeLaunchError::Stopped)?;
        let mut child = self
            .child(None)
            .map_err(RootScopeLaunchError::Stopped)?
            .with_complete_capture();
        let probe = Arc::new(RootScopeProbe::default());
        child.root_scope = Some(Arc::clone(&probe));
        child.root_worker = worker;
        let launch = child
            .launch(
                command,
                self.deadline()
                    .saturating_duration_since(std::time::Instant::now()),
                NonZeroUsize::MIN,
                ProofLaunchOptions {
                    combined_output_bytes: Some(output_bytes),
                    clear_environment: true,
                    null_stdin: true,
                },
                owners,
            )
            .map_err(|error| {
                self.stopped().map_or(
                    RootScopeLaunchError::Launch(error),
                    RootScopeLaunchError::Stopped,
                )
            })?;
        drop(scratch);
        let telemetry = if launch.memory.enforcement_error.is_some()
            || matches!(
                launch.memory_stop,
                Some(
                    MemoryStop::ExceededTeardownUnconfirmed { .. }
                        | MemoryStop::ObservationFailed { .. }
                )
            ) {
            Err(RootScopeTelemetryError::UnconfirmedCleanup)
        } else if matches!(launch.outcome, LaunchOutcome::Completed { .. }) {
            probe.finish(self.started.elapsed())
        } else {
            Err(RootScopeTelemetryError::MissingObservation)
        };
        Ok(RootScopeLaunch {
            launch,
            telemetry,
            raw_target_status: probe.raw_target_status(),
            confined_ready: probe.confined_ready(),
            cleanup_confirmed: probe.cleanup_confirmed(),
            confinement_failure: probe.confinement_failure(),
            _capture: capture,
        })
    }
}

fn same_binary_worker_command(command: Command) -> io::Result<Command> {
    if command.get_program() != std::env::current_exe()?.as_os_str() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "root worker must select the running executable",
        ));
    }
    if command.get_envs().next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "root worker command must use the cleared environment",
        ));
    }
    // Resolve the live supervisor's executed inode, not a pathname that may
    // have been replaced since the supervisor started. This call keeps that
    // supervisor alive through the target exec and cleanup.
    let mut worker = Command::new(format!("/proc/{}/exe", std::process::id()));
    worker.args(command.get_args());
    if let Some(directory) = command.get_current_dir() {
        worker.current_dir(directory);
    }
    Ok(worker)
}

#[derive(Debug, Default)]
pub(super) struct RootScopeProbe(Mutex<Observation>);

#[derive(Debug, Default)]
struct Observation {
    baseline: Option<Baseline>,
    terminal: Option<Terminal>,
    raw_target_status: Option<i32>,
    confined_ready: bool,
    cleanup_confirmed: bool,
    confinement_failure: Option<BootstrapFailure>,
}

#[derive(Debug)]
struct Baseline {
    directory: File,
    ceiling: ProofMemoryCeiling,
    current: u64,
    events: RootMemoryEvents,
}

#[derive(Debug)]
struct Terminal {
    peak: u64,
    events: RootMemoryEvents,
}

pub(super) enum RootObservation {
    Pending,
    Complete,
    LocalOom { limit: u64, peak: u64 },
    UnattributedOom,
}

impl RootScopeProbe {
    pub(super) fn mark_confined_ready(&self) {
        self.0.lock().unwrap().confined_ready = true;
    }

    fn confined_ready(&self) -> bool {
        self.0.lock().unwrap().confined_ready
    }

    pub(super) fn mark_confinement_failure(&self, failure: BootstrapFailure) {
        self.0.lock().unwrap().confinement_failure = Some(failure);
    }

    fn confinement_failure(&self) -> Option<BootstrapFailure> {
        self.0.lock().unwrap().confinement_failure
    }
    pub(super) fn complete_status(&self, status: i32) {
        self.0.lock().unwrap().raw_target_status = Some(status);
    }

    fn raw_target_status(&self) -> Option<i32> {
        self.0.lock().unwrap().raw_target_status
    }

    /// Called after the activated scope's final teardown and successful launcher reap.
    pub(super) fn confirm_cleanup(&self, scope: &MemoryScope) {
        let mut observation = self.0.lock().unwrap();
        if let Some(baseline) = &observation.baseline {
            observation.cleanup_confirmed = baseline.cleaned_scope(scope).unwrap_or(false);
        }
    }

    fn cleanup_confirmed(&self) -> bool {
        self.0.lock().unwrap().cleanup_confirmed
    }

    pub(super) fn activated_cleanup_unconfirmed(&self) -> bool {
        let observation = self.0.lock().unwrap();
        observation.baseline.is_some() && !observation.cleanup_confirmed
    }

    pub(super) fn confirmed_memory_ceiling(&self) -> Option<ProofMemoryCeiling> {
        self.0
            .lock()
            .unwrap()
            .baseline
            .as_ref()
            .map(|baseline| baseline.ceiling)
    }

    pub(super) fn begin(&self, scope: &MemoryScope) -> io::Result<()> {
        let ceiling = scope
            .proof_ceiling
            .ok_or_else(|| invalid("proof root ceiling was not confirmed"))?;
        let directory = File::open(&scope.path)?;
        let metadata = directory.metadata()?;
        if scope.root_identity != Some((metadata.dev(), metadata.ino())) {
            return Err(invalid("confirmed cgroup identity changed before grant"));
        }
        let baseline = Baseline {
            current: read_counter(&directory, "memory.current")?,
            events: read_events(&directory)?,
            directory,
            ceiling,
        };
        baseline.check_scope(&scope.path)?;
        if !baseline.populated()? {
            return Err(invalid("confirmed cgroup is empty before grant"));
        }
        self.0.lock().unwrap().baseline = Some(baseline);
        Ok(())
    }

    pub(super) fn observe_sentinel(
        &self,
        scope: &MemoryScope,
        waiter: u32,
    ) -> io::Result<RootObservation> {
        let mut observation = self.0.lock().unwrap();
        let baseline = observation
            .baseline
            .as_ref()
            .ok_or_else(|| invalid("missing proof root baseline"))?;
        let Some(terminal) = baseline.read_terminal(&scope.path, waiter)? else {
            return Ok(RootObservation::Pending);
        };
        let outcome = if terminal.events.oom > 0 || terminal.events.oom_group_kill > 0 {
            RootObservation::LocalOom {
                limit: baseline.ceiling.effective_bytes().get(),
                peak: terminal.peak,
            }
        } else if terminal.events.oom_kill > 0 {
            RootObservation::UnattributedOom
        } else {
            RootObservation::Complete
        };
        observation.terminal = Some(terminal);
        Ok(outcome)
    }

    fn finish(&self, elapsed: Duration) -> Result<RootScopeTelemetry, RootScopeTelemetryError> {
        let mut observation = self.0.lock().unwrap();
        if observation.raw_target_status.is_none() {
            return Err(RootScopeTelemetryError::MissingObservation);
        }
        let baseline = observation
            .baseline
            .take()
            .ok_or(RootScopeTelemetryError::MissingObservation)?;
        let terminal = observation
            .terminal
            .take()
            .ok_or(RootScopeTelemetryError::MissingObservation)?;
        Ok(RootScopeTelemetry {
            ceiling: baseline.ceiling,
            pre_grant_current_bytes: baseline.current,
            peak_bytes: terminal.peak,
            events: terminal.events,
            elapsed,
        })
    }
}

impl Baseline {
    fn cleaned_scope(&self, scope: &MemoryScope) -> io::Result<bool> {
        let opened = self.directory.metadata()?;
        let identity = (opened.dev(), opened.ino());
        if scope.root_identity != Some(identity) || scope.proof_ceiling != Some(self.ceiling) {
            return Ok(false);
        }
        match scope_identity(&scope.path) {
            Ok(current) => Ok(current == identity && !self.populated()?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if opened.nlink() == 0 {
                    return Ok(true);
                }
                // Older kernfs reports a synthesized link count for an unlinked directory.
                // Require the kernel's deleted descriptor path and the loss of its control file.
                #[cfg(target_os = "linux")]
                {
                    use std::os::fd::AsRawFd;

                    let current = std::fs::read_link(format!(
                        "/proc/self/fd/{}",
                        self.directory.as_raw_fd()
                    ))?;
                    let mut removed = scope.path.as_os_str().to_owned();
                    removed.push(" (deleted)");
                    return Ok(current == Path::new(&removed)
                        && matches!(self.populated(), Err(error) if error.kind() == io::ErrorKind::NotFound));
                }
                #[cfg(not(target_os = "linux"))]
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    fn check_scope(&self, path: &Path) -> io::Result<()> {
        let opened = self.directory.metadata()?;
        if (opened.dev(), opened.ino()) != scope_identity(path)? {
            return Err(invalid("confirmed cgroup identity changed"));
        }
        if read_counter(&self.directory, "memory.max")? != self.ceiling.effective_bytes().get()
            || read_counter(&self.directory, "memory.swap.max")? != 0
            || read_counter(&self.directory, "memory.oom.group")? != 1
        {
            return Err(invalid("confirmed cgroup settings changed"));
        }
        Ok(())
    }

    fn populated(&self) -> io::Result<bool> {
        match read_named(&self.directory, "cgroup.events", ["populated"])? {
            [0] => Ok(false),
            [1] => Ok(true),
            _ => Err(invalid("invalid cgroup population")),
        }
    }

    fn sole_sentinel(&self, waiter: u32) -> io::Result<bool> {
        let alone = |name| -> io::Result<bool> {
            let text = read_file(&self.directory, name)?;
            let mut pids = text.lines().map(decimal_counter);
            let Some(pid) = pids.next().transpose()? else {
                return Ok(false);
            };
            Ok(pid == u64::from(waiter) && pids.next().is_none())
        };
        Ok(alone("cgroup.procs")?
            && alone("cgroup.threads")?
            && read_named(
                &self.directory,
                "cgroup.stat",
                ["nr_descendants", "nr_dying_descendants"],
            )? == [0, 0]
            && self.populated()?)
    }

    fn read_terminal(&self, path: &Path, waiter: u32) -> io::Result<Option<Terminal>> {
        self.check_scope(path)?;
        if !self.sole_sentinel(waiter)? {
            return Ok(None);
        }
        let peak = read_counter(&self.directory, "memory.peak")?;
        if peak == 0 || peak < self.current {
            return Err(invalid("root peak is below its pre-grant charge or absent"));
        }
        let events = read_events(&self.directory)?.delta(&self.events)?;
        self.check_scope(path)?;
        if !self.sole_sentinel(waiter)? {
            return Err(invalid(
                "confirmed cgroup membership changed during terminal observation",
            ));
        }
        Ok(Some(Terminal { peak, events }))
    }
}

impl RootMemoryEvents {
    fn delta(self, baseline: &Self) -> io::Result<Self> {
        let delta = |after: u64, before| {
            after
                .checked_sub(before)
                .ok_or_else(|| invalid("cgroup event counter regressed"))
        };
        Ok(Self {
            low: delta(self.low, baseline.low)?,
            high: delta(self.high, baseline.high)?,
            max: delta(self.max, baseline.max)?,
            oom: delta(self.oom, baseline.oom)?,
            oom_kill: delta(self.oom_kill, baseline.oom_kill)?,
            oom_group_kill: delta(self.oom_group_kill, baseline.oom_group_kill)?,
        })
    }
}

fn read_events(directory: &File) -> io::Result<RootMemoryEvents> {
    let [low, high, max, oom, oom_kill, oom_group_kill] = read_named(
        directory,
        "memory.events",
        ["low", "high", "max", "oom", "oom_kill", "oom_group_kill"],
    )?;
    Ok(RootMemoryEvents {
        low,
        high,
        max,
        oom,
        oom_kill,
        oom_group_kill,
    })
}

fn read_named<const N: usize>(
    directory: &File,
    file: &str,
    names: [&str; N],
) -> io::Result<[u64; N]> {
    let mut values = [None; N];
    for line in read_file(directory, file)?.lines() {
        let mut fields = line.split_ascii_whitespace();
        let (Some(name), Some(value), None) = (fields.next(), fields.next(), fields.next()) else {
            return Err(invalid("malformed cgroup counter row"));
        };
        let value = decimal_counter(value)?;
        if let Some(index) = names.iter().position(|expected| *expected == name) {
            if values[index].replace(value).is_some() {
                return Err(invalid("duplicate cgroup counter"));
            }
        }
    }
    let mut result = [0; N];
    for (target, value) in result.iter_mut().zip(values) {
        *target = value.ok_or_else(|| invalid("missing cgroup counter"))?;
    }
    Ok(result)
}

fn read_counter(directory: &File, file: &str) -> io::Result<u64> {
    decimal_counter(read_file(directory, file)?.trim())
}

fn decimal_counter(text: &str) -> io::Result<u64> {
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        if let Ok(counter) = text.parse() {
            return Ok(counter);
        }
    }
    Err(invalid("invalid cgroup counter value"))
}

fn read_file(directory: &File, name: &str) -> io::Result<String> {
    const LIMIT: u64 = 4096;
    let descriptor = openat(
        directory,
        name,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )?;
    let mut text = String::new();
    File::from(descriptor)
        .take(LIMIT + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > LIMIT {
        return Err(invalid("cgroup telemetry file exceeds its read limit"));
    }
    Ok(text)
}

fn invalid(detail: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, detail)
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf, sync::atomic::AtomicU64};

    use ix_trace_rs::trace;

    use super::*;
    use crate::memory::{fresh_memory_unit, proof_memory_ceiling};

    const INITIAL: &str = "low 0\nhigh 1\nmax 2\noom 0\noom_kill 0\noom_group_kill 0\n";
    const FINAL: &str = "low 0\nhigh 2\nmax 5\noom 0\noom_kill 0\noom_group_kill 0\n";
    const WAITER: u32 = 42;

    struct Fixture {
        directory: PathBuf,
        scope: MemoryScope,
    }

    impl Fixture {
        fn new() -> Self {
            let unit = fresh_memory_unit();
            let directory = std::env::temp_dir().join(&unit);
            let path = directory.join("original");
            fs::create_dir_all(&path).unwrap();
            let ceiling = proof_memory_ceiling(64 * 1024 * 1024 + 1).unwrap();
            let fixture = Self {
                directory,
                scope: MemoryScope {
                    unit,
                    root_identity: Some(scope_identity(&path).unwrap()),
                    path,
                    observed_oom_kills: Arc::new(AtomicU64::new(0)),
                    proof_ceiling: Some(ceiling),
                },
            };
            fixture.write("memory.max", ceiling.effective_bytes().get().to_string());
            fixture.write("memory.swap.max", "0\n");
            fixture.write("memory.oom.group", "1\n");
            fixture.write("memory.current", "4096\n");
            fixture.write("memory.events", INITIAL);
            fixture.write("cgroup.events", "populated 1\nfrozen 0\n");
            fixture.write("cgroup.procs", "42\n");
            fixture.write("cgroup.threads", "42\n");
            fixture.write("cgroup.stat", "nr_descendants 0\nnr_dying_descendants 0\n");
            fixture
        }

        fn write(&self, name: &str, content: impl AsRef<[u8]>) {
            fs::write(self.scope.path.join(name), content).unwrap();
        }

        fn complete(&self) {
            self.write("memory.peak", "98304\n");
            self.write("memory.events", FINAL);
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.directory).unwrap();
        }
    }

    #[test]
    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    fn root_scope_telemetry_uses_hierarchical_peak_and_counter_deltas() {
        let fixture = Fixture::new();
        let probe = RootScopeProbe::default();
        probe.begin(&fixture.scope).unwrap();
        fixture.complete();
        for (file, changed, original) in [
            ("cgroup.procs", "42\n99\n", "42\n"),
            ("cgroup.threads", "42\n99\n", "42\n"),
            (
                "cgroup.stat",
                "nr_descendants 1\nnr_dying_descendants 0\n",
                "nr_descendants 0\nnr_dying_descendants 0\n",
            ),
            (
                "cgroup.stat",
                "nr_descendants 0\nnr_dying_descendants 1\n",
                "nr_descendants 0\nnr_dying_descendants 0\n",
            ),
        ] {
            fixture.write(file, changed);
            assert!(matches!(
                probe.observe_sentinel(&fixture.scope, WAITER).unwrap(),
                RootObservation::Pending
            ));
            fixture.write(file, original);
        }
        assert!(matches!(
            probe.observe_sentinel(&fixture.scope, WAITER).unwrap(),
            RootObservation::Complete
        ));
        assert!(matches!(
            probe.finish(Duration::ZERO),
            Err(RootScopeTelemetryError::MissingObservation)
        ));
        probe.complete_status(0);
        fs::rename(&fixture.scope.path, fixture.directory.join("removed")).unwrap();
        let elapsed = Duration::from_millis(250);
        let evidence = probe.finish(elapsed).unwrap();
        assert_eq!(evidence.ceiling, fixture.scope.proof_ceiling.unwrap());
        assert_eq!(evidence.pre_grant_current_bytes, 4096);
        assert_eq!(evidence.peak_bytes, 98304);
        assert_eq!(evidence.elapsed, elapsed);
        assert_eq!(
            evidence.events,
            RootMemoryEvents {
                low: 0,
                high: 1,
                max: 3,
                oom: 0,
                oom_kill: 0,
                oom_group_kill: 0,
            }
        );
    }

    #[test]
    #[trace("FSpec-FR-833-AC-27")]
    fn root_scope_telemetry_refuses_missing_malformed_or_replaced_evidence() {
        for (name, file, content, message) in [
            ("missing", "memory.peak", "", "No such file"),
            (
                "invalid peak",
                "memory.peak",
                "unknown\n",
                "invalid cgroup counter value",
            ),
            (
                "duplicate",
                "memory.events",
                "oom 1\noom 2\n",
                "duplicate cgroup counter",
            ),
            (
                "regression",
                "memory.events",
                "low 0\nhigh 0\nmax 2\noom 0\noom_kill 0\noom_group_kill 0\n",
                "counter regressed",
            ),
            ("changed limit", "memory.max", "16\n", "settings changed"),
            ("replaced", "", "", "identity changed"),
        ] {
            let fixture = Fixture::new();
            let probe = RootScopeProbe::default();
            probe.begin(&fixture.scope).unwrap();
            fixture.complete();
            match name {
                "missing" => fs::remove_file(fixture.scope.path.join(file)).unwrap(),
                "replaced" => {
                    fs::rename(&fixture.scope.path, fixture.directory.join("old")).unwrap();
                    fs::create_dir(&fixture.scope.path).unwrap();
                }
                _ => fixture.write(file, content),
            }
            let Err(error) = probe.observe_sentinel(&fixture.scope, WAITER) else {
                panic!("{name}: terminal evidence must be unconfirmed");
            };
            if name == "missing" {
                assert_eq!(error.kind(), io::ErrorKind::NotFound);
            } else {
                assert!(error.to_string().contains(message), "{name}: {error}");
            }
        }
    }

    #[test]
    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    fn root_scope_cleanup_receipt_requires_original_empty_or_removed_scope() {
        let fixture = Fixture::new();
        let probe = RootScopeProbe::default();
        probe.confirm_cleanup(&fixture.scope);
        assert!(!probe.cleanup_confirmed());
        probe.begin(&fixture.scope).unwrap();
        probe.confirm_cleanup(&fixture.scope);
        assert!(!probe.cleanup_confirmed());

        let mut renamed = fixture.scope.path.as_os_str().to_owned();
        renamed.push(" (deleted)");
        fs::rename(&fixture.scope.path, Path::new(&renamed)).unwrap();
        probe.confirm_cleanup(&fixture.scope);
        assert!(!probe.cleanup_confirmed());
        fs::create_dir(&fixture.scope.path).unwrap();
        probe.confirm_cleanup(&fixture.scope);
        assert!(!probe.cleanup_confirmed());
        fs::remove_dir(&fixture.scope.path).unwrap();
        fs::rename(Path::new(&renamed), &fixture.scope.path).unwrap();

        fixture.write("cgroup.events", "populated 0\nfrozen 0\n");
        probe.confirm_cleanup(&fixture.scope);
        assert!(probe.cleanup_confirmed());
        assert!(probe.raw_target_status().is_none());
        assert!(matches!(
            probe.finish(Duration::ZERO),
            Err(RootScopeTelemetryError::MissingObservation)
        ));
        fs::remove_dir_all(&fixture.scope.path).unwrap();
        probe.confirm_cleanup(&fixture.scope);
        assert!(probe.cleanup_confirmed());
    }

    #[test]
    fn activated_root_retains_original_share_without_exact_cleanup() {
        use crate::proof::ProofCeilings;
        use filament_exact::{Cancel, CancelCause, StopRecord};
        use std::num::NonZeroU64;
        use std::time::Instant;

        for (activated, cleaned, retained) in [
            (false, false, false),
            (true, false, true),
            (true, true, false),
        ] {
            let fixture = Fixture::new();
            let budget = ProofBudget::new(
                Instant::now(),
                ProofCeilings::default(),
                None,
                None,
                &Cancel::new(),
            );
            let mut child = budget.child(NonZeroU64::new(64)).unwrap();
            let probe = Arc::new(RootScopeProbe::default());
            child.root_scope = Some(Arc::clone(&probe));
            if activated {
                probe.begin(&fixture.scope).unwrap();
            }
            if cleaned {
                fixture.write("cgroup.events", "populated 0\n");
                probe.confirm_cleanup(&fixture.scope);
            }
            let stop = budget.stop(StopRecord::interruption(CancelCause::Requested));
            child.finish_launch_reservation(false);
            assert_eq!(budget.memory().live(), if retained { 64 } else { 0 });
            assert!(std::ptr::eq(stop, budget.stopped().unwrap()));
        }
    }

    #[test]
    #[trace("FSpec-FR-833-AC-27")]
    fn root_scope_telemetry_distinguishes_local_oom_from_unattributed_kill() {
        for local in [false, true] {
            let fixture = Fixture::new();
            let probe = RootScopeProbe::default();
            probe.begin(&fixture.scope).unwrap();
            fixture.complete();
            fixture.write(
                "memory.events",
                format!(
                    "low 0\nhigh 1\nmax 3\noom {}\noom_kill 1\noom_group_kill 0\n",
                    u8::from(local)
                ),
            );
            let result = probe.observe_sentinel(&fixture.scope, WAITER).unwrap();
            assert!(matches!(
                (local, result),
                (true, RootObservation::LocalOom { peak: 98304, .. })
                    | (false, RootObservation::UnattributedOom)
            ));
        }
    }

    #[test]
    #[ignore = "requires a delegated user systemd cgroup with hierarchical memory.peak"]
    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    fn root_scope_telemetry_live_delegated_cgroup() {
        use crate::proof::ProofCeilings;
        use filament_exact::Cancel;

        let budget = ProofBudget::new(
            std::time::Instant::now(),
            ProofCeilings::default(),
            None,
            Some(128 * 1024 * 1024),
            &Cancel::new(),
        );
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "printf 'root telemetry'; exit 23"]);
        let launch = budget
            .launch_root_candidate(
                command,
                NonZeroUsize::new(64).unwrap(),
                &LaunchOwners::real(),
            )
            .unwrap();
        let LaunchOutcome::Completed {
            exit_code: Some(23),
            streams,
            ..
        } = &launch.launch().outcome
        else {
            panic!(
                "delegated candidate did not complete: {:?}",
                launch.launch().outcome
            );
        };
        assert_eq!(streams.stdout, b"root telemetry");
        assert_eq!(launch.raw_target_status(), Some(23 << 8));
        assert!(launch.cleanup_confirmed());
        let telemetry = launch.telemetry().unwrap();
        assert!(telemetry.peak_bytes >= telemetry.pre_grant_current_bytes);
        assert_eq!(telemetry.events.oom, 0);
        assert_eq!(telemetry.events.oom_kill, 0);
        assert_eq!(telemetry.events.oom_group_kill, 0);
    }

    #[test]
    #[ignore = "requires a delegated Linux GNU systemd cgroup with hierarchical memory.peak"]
    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    #[allow(unsafe_code)]
    fn root_worker_live_delegated_cgroup() {
        use crate::{launch::CAPTURE_SCRATCH_BYTES, proof::ProofCeilings};
        use filament_exact::Cancel;
        use std::{io::Write, num::NonZeroU64, time::Instant};

        let enclosing = 128 * 1024 * 1024;
        let host = NonZeroU64::new(16 * 1024).unwrap();
        let output = NonZeroUsize::new(4096).unwrap();
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            None,
            Some(enclosing),
            &Cancel::new(),
        );
        let (handoff, activation) = budget.prepare_root_worker(host).unwrap();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args([
            "--ignored",
            "--exact",
            "scope_gate::tests::root_worker_target_fixture",
        ]);
        // SAFETY: this private fixture adopts the worker FD before reading or spawning.
        let command = unsafe { RootWorkerCommand::for_private_entry(command) };
        let result = std::thread::scope(|scope| {
            let transport = scope.spawn(move || {
                let (mut peer, headroom) = activation.wait().unwrap().into_parts();
                let _test_buffer = headroom.reserve(64).unwrap();
                peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                peer.set_write_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                peer.write_all(b"private endpoint\n").unwrap();
                peer.shutdown(std::net::Shutdown::Write).unwrap();
                let mut received = [0; 16];
                peer.read_exact(&mut received).unwrap();
                assert_eq!(&received, b"private endpoint");
                assert_eq!(peer.read(&mut [0u8; 1]).unwrap(), 0);
            });
            let result = budget.launch_root_worker_candidate(
                command,
                output,
                &LaunchOwners::real(),
                handoff,
            );
            transport.join().unwrap();
            result.unwrap()
        });
        assert!(result.first_stop().is_none());
        assert!(!result.worker_aborted());
        assert_eq!(result.root().raw_target_status(), Some(0));
        let telemetry = result.root().telemetry().unwrap();
        assert_eq!(
            telemetry.ceiling.requested_bytes().get(),
            enclosing - host.get() - output.get() as u64 - CAPTURE_SCRATCH_BYTES
        );
    }

    #[test]
    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    #[allow(unsafe_code)]
    fn root_worker_early_abort_preserves_the_original_stop_and_releases_headroom() {
        use crate::{proof::ProofCeilings, root_worker::RootWorkerActivationError};
        use filament_exact::{Cancel, CancelCause, StopCause};
        use std::{num::NonZeroU64, time::Instant};

        if !crate::scope_gate_wire::WORKER_ABI {
            return;
        }
        for cancelled in [false, true] {
            let cancel = Cancel::new();
            let budget = ProofBudget::new(
                Instant::now(),
                ProofCeilings::default(),
                None,
                None,
                &cancel,
            );
            let (handoff, activation) = budget
                .prepare_root_worker(NonZeroU64::new(4096).unwrap())
                .unwrap();
            activation.abort_handle().request();
            if cancelled {
                cancel.cancel(CancelCause::Requested);
            }
            let mut command = Command::new(std::env::current_exe().unwrap());
            command.args([
                "--ignored",
                "--exact",
                "scope_gate::tests::root_worker_target_fixture",
            ]);
            // SAFETY: the selected worker fixture takes the FD before any child or I/O.
            let command = unsafe { RootWorkerCommand::for_private_entry(command) };
            let result = budget.launch_root_worker_candidate(
                command,
                NonZeroUsize::MIN,
                &LaunchOwners::real(),
                handoff,
            );
            if cancelled {
                assert!(matches!(result, Err(RootScopeLaunchError::Stopped(stop))
                    if stop.cause == StopCause::Cancelled && std::ptr::eq(stop, budget.stopped().unwrap())));
                assert!(matches!(
                    activation.wait(),
                    Err(RootWorkerActivationError::Stopped(_))
                ));
            } else {
                assert!(matches!(result, Err(RootScopeLaunchError::WorkerAborted)));
                assert!(matches!(
                    activation.wait(),
                    Err(RootWorkerActivationError::Aborted)
                ));
                assert!(budget.stopped().is_none());
            }
            assert_eq!(budget.memory().live(), 0);
        }
    }
}
