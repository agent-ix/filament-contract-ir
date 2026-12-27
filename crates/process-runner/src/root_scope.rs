// SPDX-License-Identifier: AGPL-3.0-or-later
//! Cgroup telemetry for a candidate proof root. Worker confinement and result
//! authentication are separate from this observation.

use std::{
    fs::File,
    io::{self, Read},
    num::NonZeroUsize,
    os::unix::fs::MetadataExt,
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

use filament_exact::{StopRecord, StorageLease};
use ix_trace_rs::implements;
use rustix::fs::{openat, Mode, OFlags};

use crate::{
    launch::{BoundedLaunch, MemoryStop, ProofLaunchOptions, CAPTURE_SCRATCH_BYTES},
    memory::{scope_identity, MemoryScope, ProofMemoryCeiling},
    owners::LaunchOwners,
    proof::ProofBudget,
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
    /// A read, format, identity or consistency check failed.
    Observation(io::Error),
    /// The launcher did not establish authoritative terminal cleanup.
    UnconfirmedCleanup,
}

/// One candidate launch, with its capture lease and independent telemetry.
pub struct RootScopeLaunch {
    launch: BoundedLaunch,
    telemetry: Result<RootScopeTelemetry, RootScopeTelemetryError>,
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
}

/// A stop or launcher failure before a candidate result could be returned.
#[derive(Debug)]
pub enum RootScopeLaunchError<'a> {
    /// Original proof stop.
    Stopped(&'a StopRecord),
    /// Mechanism failure with the original operating-system diagnostic.
    Launch(io::Error),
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
        } else {
            probe.finish(self.started.elapsed())
        };
        Ok(RootScopeLaunch {
            launch,
            telemetry,
            _capture: capture,
        })
    }
}

#[derive(Debug, Default)]
pub(super) struct RootScopeProbe(Mutex<Observation>);

#[derive(Debug, Default)]
struct Observation {
    baseline: Option<Baseline>,
    terminal: Option<io::Result<Terminal>>,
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

impl RootScopeProbe {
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

    pub(super) fn observe_empty(&self, scope: &MemoryScope) {
        let mut observation = self.0.lock().unwrap();
        if observation.terminal.is_none() {
            if let Some(baseline) = &observation.baseline {
                observation.terminal = baseline.read_terminal(&scope.path).transpose();
            }
        }
    }

    fn finish(&self, elapsed: Duration) -> Result<RootScopeTelemetry, RootScopeTelemetryError> {
        let mut observation = self.0.lock().unwrap();
        let baseline = observation
            .baseline
            .take()
            .ok_or(RootScopeTelemetryError::MissingObservation)?;
        let terminal = observation
            .terminal
            .take()
            .ok_or(RootScopeTelemetryError::MissingObservation)?
            .map_err(RootScopeTelemetryError::Observation)?;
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

    fn read_terminal(&self, path: &Path) -> io::Result<Option<Terminal>> {
        self.check_scope(path)?;
        if self.populated()? {
            return Ok(None);
        }
        let peak = read_counter(&self.directory, "memory.peak")?;
        if peak == 0 || peak < self.current {
            return Err(invalid("root peak is below its pre-grant charge or absent"));
        }
        let events = read_events(&self.directory)?.delta(&self.events)?;
        self.check_scope(path)?;
        if self.populated()? {
            return Err(invalid(
                "confirmed cgroup was repopulated during terminal observation",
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
    const FINAL: &str = "low 0\nhigh 2\nmax 5\noom 1\noom_kill 1\noom_group_kill 1\n";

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
            fixture
        }

        fn write(&self, name: &str, content: impl AsRef<[u8]>) {
            fs::write(self.scope.path.join(name), content).unwrap();
        }

        fn complete(&self) {
            self.write("memory.peak", "98304\n");
            self.write("memory.events", FINAL);
            self.write("cgroup.events", "populated 0\nfrozen 0\n");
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
        probe.observe_empty(&fixture.scope);
        assert!(probe.0.lock().unwrap().terminal.is_none());
        fixture.complete();
        probe.observe_empty(&fixture.scope);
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
                oom: 1,
                oom_kill: 1,
                oom_group_kill: 1,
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
            probe.observe_empty(&fixture.scope);
            let Err(RootScopeTelemetryError::Observation(error)) = probe.finish(Duration::ZERO)
            else {
                panic!("{name}: terminal evidence must be unconfirmed");
            };
            if name == "missing" {
                assert_eq!(error.kind(), io::ErrorKind::NotFound);
            } else {
                assert!(error.to_string().contains(message), "{name}: {error}");
            }
        }
    }
}
