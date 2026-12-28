// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    ffi::OsStr,
    num::{NonZeroU64, NonZeroUsize},
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

use filament_exact::StopRecord;
use ix_trace_rs::implements;

use super::ToolVersionSet;
use crate::{
    launch::CAPTURE_SCRATCH_BYTES,
    owners::LaunchOwners,
    process::{ProcessError, ProcessLimits, ProcessOutcome, ProcessRequest, ProcessRun},
    proof::{ProofBudget, ProofChild},
};

/// A failed installed-tool observation under an existing proof budget.
#[derive(Debug)]
pub enum InstalledVersionError<'a, E> {
    /// The authoritative first stop recorded on the proof.
    Stopped(&'a StopRecord),
    /// The direct process mechanism failed.
    Process(ProcessError),
    /// The child did not start or did not exit successfully.
    Outcome(ProcessOutcome),
    /// The host did not confirm the required child memory ceiling.
    UnconfirmedMemory,
    /// The host could not confirm child scope cleanup.
    Cleanup(String),
    /// At least one stream was unavailable after successful completion.
    IncompleteOutput,
    /// The version parser rejected the complete observation.
    Parse(E),
}

/// Observe one installed tool in a hard child scope of the existing proof.
///
/// The parser receives the complete raw stdout and stderr while both remain
/// charged to the proof. The caller supplies the tool-specific parser and
/// uses the same proof budget at selection and final confirmation.
///
/// # Errors
/// Returns a typed stop, process or observation failure, or the parser's
/// rejection. The first proof stop takes precedence over any observation.
#[implements("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28", "FR-331-AC-93")]
pub fn probe_installed_version<'a, E>(
    budget: &'a ProofBudget,
    request: ProcessRequest,
    env_remove: &[&OsStr],
    parse: impl FnOnce(&[u8], &[u8]) -> Result<ToolVersionSet, E>,
) -> Result<ToolVersionSet, InstalledVersionError<'a, E>> {
    probe_installed_version_with_owners(budget, request, env_remove, LaunchOwners::real(), parse)
}

pub(crate) fn probe_installed_version_with_owners<'a, E>(
    budget: &'a ProofBudget,
    request: ProcessRequest,
    env_remove: &[&OsStr],
    owners: Arc<LaunchOwners>,
    parse: impl FnOnce(&[u8], &[u8]) -> Result<ToolVersionSet, E>,
) -> Result<ToolVersionSet, InstalledVersionError<'a, E>> {
    observe(
        budget,
        request.limits,
        |child, deadline| {
            child.run_process_with_owners_until(request, env_remove, owners, deadline)
        },
        parse,
    )
}

/// Finite per-invocation limits for a configured version command.
#[derive(Clone, Copy, Debug)]
pub struct InstalledCommandProbeLimits {
    /// May shorten the existing proof wall-clock deadline.
    pub wall_clock: Duration,
    /// Combined retained stdout and stderr bytes.
    pub output_bytes: NonZeroUsize,
    /// May further limit the child scope's share of the existing memory budget.
    pub memory_bytes: Option<NonZeroU64>,
}

/// Observe one configured, absolute-path version command under the existing proof budget.
/// Its arguments, working directory and explicit environment changes are retained. Its stdin
/// is empty and the runner owns and bounds both output streams.
///
/// # Errors
/// Returns the original proof stop, a process or observation failure, or the parser's rejection.
#[implements("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28", "FR-331-AC-93")]
pub fn probe_installed_command<'a, E>(
    budget: &'a ProofBudget,
    command: Command,
    limits: InstalledCommandProbeLimits,
    owners: &LaunchOwners,
    parse: impl FnOnce(&[u8], &[u8]) -> Result<ToolVersionSet, E>,
) -> Result<ToolVersionSet, InstalledVersionError<'a, E>> {
    let limits = ProcessLimits {
        input_bytes: NonZeroUsize::MIN,
        wall_clock: limits.wall_clock,
        output_bytes: limits.output_bytes,
        memory_bytes: limits.memory_bytes,
    };
    observe(
        budget,
        limits,
        |child, deadline| child.run_configured_process_until(command, limits, owners, deadline),
        parse,
    )
}

fn observe<'a, E>(
    budget: &'a ProofBudget,
    limits: ProcessLimits,
    run: impl FnOnce(ProofChild<'a>, Instant) -> Result<ProcessRun, ProcessError>,
    parse: impl FnOnce(&[u8], &[u8]) -> Result<ToolVersionSet, E>,
) -> Result<ToolVersionSet, InstalledVersionError<'a, E>> {
    let deadline = budget.phase_deadline(limits.wall_clock);
    let poll = || {
        budget
            .poll_until(Instant::now(), Some(deadline))
            .map_err(InstalledVersionError::Stopped)
    };
    poll()?;
    let _capture = budget
        .retain(limits.output_bytes.get() as u64)
        .map_err(InstalledVersionError::Stopped)?;
    let scratch = budget
        .retain(CAPTURE_SCRATCH_BYTES)
        .map_err(InstalledVersionError::Stopped)?;
    let child = budget
        .child(limits.memory_bytes)
        .map_err(InstalledVersionError::Stopped)?;
    let requested_ceiling = child.memory_bytes();
    let run = run(child.with_complete_capture(), deadline);
    drop(scratch);
    poll()?;
    let run = run.map_err(InstalledVersionError::Process)?;
    if let Some(detail) = run.memory_enforcement_error {
        return Err(InstalledVersionError::Cleanup(detail));
    }
    if !run.started || !matches!(run.outcome, ProcessOutcome::Completed { success: true, .. }) {
        return Err(InstalledVersionError::Outcome(run.outcome));
    }
    if !run.proof_memory_ceiling.is_some_and(|ceiling| {
        ceiling.requested_bytes() == requested_ceiling
            && Some(ceiling.effective_bytes()) == run.limits.memory_bytes
            && ceiling.effective_bytes() <= requested_ceiling
    }) {
        return Err(InstalledVersionError::UnconfirmedMemory);
    }
    let (Some(stdout), Some(stderr)) = (run.stdout, run.stderr) else {
        return Err(InstalledVersionError::IncompleteOutput);
    };
    poll()?;
    let observation = parse(&stdout, &stderr);
    poll()?;
    observation.map_err(InstalledVersionError::Parse)
}
