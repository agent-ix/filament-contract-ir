// SPDX-License-Identifier: AGPL-3.0-or-later
//! The elapsed time and live memory shared by every phase of one proof.

use std::{
    num::NonZeroU64,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use filament_exact::{
    Bounds, Cancel, CancelCause, Needed, PhysicalStop, Stop, StopRecord, StorageBudget,
    StorageClass, StorageLease, ValueLimits,
};
use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};

/// The absolute product memory ceiling for a proof, in bytes.
pub const PROOF_MEMORY_BYTES: NonZeroU64 = NonZeroU64::new(16_000_000_000).unwrap();

/// The absolute product wall-clock ceiling for a proof.
pub const PROOF_WALL_CLOCK: Duration = Duration::from_secs(300);

/// Item limits recorded with generated proof artifacts (Codegen FR-028).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProofCeilings {
    /// Maximum live memory of the proof, including retained data and children.
    pub memory_bytes: NonZeroU64,
    /// Maximum elapsed time of the proof.
    pub wall_clock: Duration,
}

impl Default for ProofCeilings {
    fn default() -> Self {
        Self {
            memory_bytes: PROOF_MEMORY_BYTES,
            wall_clock: PROOF_WALL_CLOCK,
        }
    }
}

/// Whether the effective deadline is an item ceiling or an enclosing deadline.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProofDeadlineOwner {
    /// The item's selected or product wall-clock ceiling.
    Item,
    /// The earlier request or provider deadline.
    Enclosing,
}

/// The sole resource owner of one proof. Retained host allocations and hard child
/// scopes draw on the same live memory account.
#[derive(Debug)]
pub struct ProofBudget {
    pub(super) started: Instant,
    clock: Arc<Mutex<(Instant, ProofDeadlineOwner)>>,
    observed_deadline_owner: Arc<OnceLock<ProofDeadlineOwner>>,
    cancel: Cancel,
    work_cancel: Cancel,
    memory: StorageBudget,
    stopped: Arc<OnceLock<RecordedStop>>,
    unconfirmed: Mutex<Vec<StorageLease>>,
}

#[derive(Debug)]
struct RecordedStop {
    record: StopRecord,
    elapsed: bool,
}

#[cfg(feature = "unix-launch")]
pub(super) enum ProofInterruption {
    TimedOut,
    Cancelled(CancelCause),
    Stopped,
}

impl ProofBudget {
    /// Start one proof budget before preparation. `started` is the proof start,
    /// and the enclosing allowance is the capacity still available to this item.
    #[must_use]
    #[implements("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    pub fn new(
        started: Instant,
        item: ProofCeilings,
        enclosing_deadline: Option<Instant>,
        enclosing_memory_bytes: Option<u64>,
        cancel: &Cancel,
    ) -> Self {
        let wall_clock = item.wall_clock.min(PROOF_WALL_CLOCK);
        let item_deadline = started.checked_add(wall_clock).unwrap_or(started);
        let (deadline, deadline_owner) = match enclosing_deadline {
            Some(enclosing) if enclosing <= item_deadline => {
                (enclosing, ProofDeadlineOwner::Enclosing)
            }
            _ => (item_deadline, ProofDeadlineOwner::Item),
        };
        let memory_bytes = item
            .memory_bytes
            .min(PROOF_MEMORY_BYTES)
            .get()
            .min(enclosing_memory_bytes.unwrap_or(u64::MAX));
        let stopped = Arc::new(OnceLock::new());
        let clock = Arc::new(Mutex::new((deadline, deadline_owner)));
        let observed_deadline_owner = Arc::new(OnceLock::new());
        let work_cancel = cancel.with_deadline({
            let stopped = AssertUnwindSafe(Arc::clone(&stopped));
            let clock = Arc::clone(&clock);
            let observed_owner = Arc::clone(&observed_deadline_owner);
            move || {
                if stopped.get().is_some() {
                    return true;
                }
                let current = clock.lock().unwrap();
                if Instant::now() < current.0 {
                    return false;
                }
                observed_owner.get_or_init(|| current.1);
                true
            }
        });
        Self {
            started,
            clock,
            observed_deadline_owner,
            cancel: cancel.clone(),
            work_cancel,
            memory: StorageBudget::new(StorageClass::Workspace, memory_bytes),
            stopped,
            unconfirmed: Mutex::new(Vec::new()),
        }
    }

    /// The same absolute deadline used at each phase.
    pub fn deadline(&self) -> Instant {
        self.clock.lock().unwrap().0
    }

    /// Which ceiling supplied the deadline, for the terminal disposition.
    pub fn deadline_owner(&self) -> ProofDeadlineOwner {
        self.clock.lock().unwrap().1
    }

    /// Apply a newly discovered requested duration from the original proof intake.
    /// The enclosing limit and the product wall-clock maximum still apply.
    ///
    /// # Errors
    /// Returns the original stop or the stop reached by the tightened clock.
    #[implements("FSpec-FR-833-AC-28")]
    pub fn tighten_from_intake(&self, wall_clock: Duration) -> Result<(), &StopRecord> {
        self.poll()?;
        let requested = self
            .started
            .checked_add(wall_clock.min(PROOF_WALL_CLOCK))
            .unwrap_or(self.started);
        {
            let mut clock = self.clock.lock().unwrap();
            if requested < clock.0 {
                *clock = (requested, ProofDeadlineOwner::Item);
            }
        }
        self.poll()
    }

    /// The original caller cancellation handle, shared with the proof.
    pub const fn cancel(&self) -> &Cancel {
        &self.cancel
    }

    /// Apply the proof deadline and the admitted caller cancellation to these value limits.
    /// Construct the proof budget with the enclosing route's actual cancellation view.
    /// On denial, read or retain the canonical stop on this budget before settling the work.
    #[must_use]
    #[implements("FSpec-FR-833-AC-28")]
    pub fn scoped_bounds(&self, limits: ValueLimits) -> Bounds {
        Bounds::new(limits, self.work_cancel.clone())
    }

    /// The live account used by the retained evaluator and host allocations.
    pub const fn memory(&self) -> &StorageBudget {
        &self.memory
    }

    /// The original stop, if already observed. Late results cannot replace it.
    pub fn stopped(&self) -> Option<&StopRecord> {
        if let Some(stop) = self.stopped.get() {
            return Some(&stop.record);
        }
        self.scoped_stop()
            .map(|stop| &self.stopped.get_or_init(|| stop).record)
    }

    /// Whether the first stop came from an elapsed proof or phase clock.
    /// Poll the budget before reading this predicate at a phase boundary.
    #[implements("FSpec-FR-833-AC-28")]
    pub fn timed_out(&self) -> bool {
        self.stopped.get().is_some_and(|stop| stop.elapsed)
    }

    /// Retain the first authoritative stop recorded by any proof phase.
    pub fn stop(&self, record: StopRecord) -> &StopRecord {
        self.record_stop(record, false)
    }

    fn scoped_stop(&self) -> Option<RecordedStop> {
        let cause = self.work_cancel.tripped()?;
        Some(RecordedStop {
            record: StopRecord::interruption(cause),
            elapsed: self.work_cancel.local_deadline_tripped()
                && self.observed_deadline_owner.get() == Some(&ProofDeadlineOwner::Item),
        })
    }

    fn record_stop(&self, record: StopRecord, elapsed: bool) -> &StopRecord {
        &self
            .stopped
            .get_or_init(|| match self.scoped_stop() {
                Some(observed) if observed.record.cause == record.cause => RecordedStop {
                    record,
                    elapsed: observed.elapsed,
                },
                Some(observed) => observed,
                None => RecordedStop { record, elapsed },
            })
            .record
    }

    /// Stop before entering another phase if the caller cancelled or time ran out.
    ///
    /// # Errors
    /// Returns the first authoritative stop for the proof.
    pub fn poll(&self) -> Result<(), &StopRecord> {
        self.poll_at(Instant::now())
    }

    fn poll_at(&self, now: Instant) -> Result<(), &StopRecord> {
        self.poll_until(now, None)
    }

    fn earlier_deadline(&self, phase: Option<Instant>) -> (Instant, ProofDeadlineOwner) {
        let current = *self.clock.lock().unwrap();
        match phase {
            Some(phase) if phase < current.0 => (phase, ProofDeadlineOwner::Item),
            _ => current,
        }
    }

    pub(super) fn phase_deadline(&self, clock: Duration) -> Instant {
        let deadline = self.deadline();
        Instant::now()
            .checked_add(clock)
            .map_or(deadline, |phase| phase.min(deadline))
    }

    pub(super) fn poll_until(
        &self,
        now: Instant,
        phase: Option<Instant>,
    ) -> Result<(), &StopRecord> {
        if let Some(stop) = self.stopped() {
            return Err(stop);
        }
        self.cancel.poll();
        if let Some(cause) = self.cancel.cause() {
            return Err(self.stop(StopRecord::interruption(cause)));
        }
        let (deadline, owner) = self.earlier_deadline(phase);
        if now >= deadline {
            return Err(self.note_elapsed(owner));
        }
        Ok(())
    }

    fn note_elapsed(&self, owner: ProofDeadlineOwner) -> &StopRecord {
        self.record_stop(
            StopRecord::interruption(CancelCause::Deadline),
            owner == ProofDeadlineOwner::Item,
        )
    }

    /// Reserve host memory before retaining proof data. The lease follows the data.
    ///
    /// # Errors
    /// Returns the first stop, including the aggregate memory limit when exhausted.
    pub fn retain(&self, bytes: u64) -> Result<StorageLease, &StopRecord> {
        self.poll()?;
        self.memory.reserve(bytes).map_err(|error| {
            let Ok(record) = StopRecord::from_kernel(error, "storage.workspace_bytes") else {
                unreachable!("reserving live storage can only reach its byte limit")
            };
            self.stop(record)
        })
    }

    /// Reserve an enforceable portion of the aggregate memory budget for one
    /// child scope. Keep the permit until the entire scope is gone.
    ///
    /// # Errors
    /// Returns the first stop, or a memory stop if no capacity remains.
    #[implements("FSpec-FR-833-AC-27")]
    pub fn child(&self, ceiling: Option<NonZeroU64>) -> Result<ProofChild<'_>, &StopRecord> {
        self.poll()?;
        let available = self.memory.bound().saturating_sub(self.memory.live());
        let bytes = available.min(ceiling.map_or(u64::MAX, NonZeroU64::get));
        let Some(bytes) = NonZeroU64::new(bytes) else {
            let failure = Stop::Physical(PhysicalStop::WorkspaceLimit {
                class: StorageClass::Workspace,
                bound: self.memory.bound(),
                requested: Needed::from_size(u128::from(self.memory.bound()) + 1),
            });
            let Ok(record) = StopRecord::from_kernel(failure, "storage.workspace_bytes") else {
                unreachable!("a workspace byte limit is a common stop")
            };
            return Err(self.stop(record));
        };
        let memory = self.retain(bytes.get())?;
        Ok(ProofChild {
            budget: self,
            bytes,
            memory,
            complete_capture: false,
            root_scope: None,
            root_worker: None,
        })
    }
}

/// A reservation for one hard child scope within the shared proof budget.
#[derive(Debug)]
pub struct ProofChild<'a> {
    budget: &'a ProofBudget,
    bytes: NonZeroU64,
    memory: StorageLease,
    complete_capture: bool,
    pub(super) root_scope: Option<Arc<crate::root_scope::RootScopeProbe>>,
    pub(super) root_worker: Option<crate::root_worker::RootWorkerControl>,
}

impl ProofChild<'_> {
    /// The required hard memory cap of the entire child process scope.
    pub const fn memory_bytes(&self) -> NonZeroU64 {
        self.bytes
    }

    /// The original proof controlling this child, including its deadline and cancellation.
    pub const fn budget(&self) -> &ProofBudget {
        self.budget
    }

    pub(super) fn with_complete_capture(mut self) -> Self {
        self.complete_capture = true;
        self
    }

    pub(super) const fn requires_complete_capture(&self) -> bool {
        self.complete_capture
    }

    #[cfg(feature = "unix-launch")]
    pub(super) fn phase_deadline(&self, clock: Duration) -> Instant {
        self.budget.phase_deadline(clock)
    }

    #[cfg(feature = "unix-launch")]
    pub(super) fn interruption(&self, deadline: Option<Instant>) -> Option<ProofInterruption> {
        let _ = self.budget.poll_until(Instant::now(), deadline);
        self.recorded_interruption()
    }

    pub(super) fn recorded_interruption(&self) -> Option<ProofInterruption> {
        use filament_exact::StopCause;

        self.budget.stopped().map(|stop| match stop.cause {
            StopCause::Deadline if self.budget.timed_out() => ProofInterruption::TimedOut,
            StopCause::Deadline => ProofInterruption::Cancelled(CancelCause::Deadline),
            StopCause::Cancelled => ProofInterruption::Cancelled(CancelCause::Requested),
            StopCause::StorageLimit
            | StopCause::ValueLimit
            | StopCause::SearchLimit
            | StopCause::LiveFrames
            | StopCause::InputLimit => ProofInterruption::Stopped,
        })
    }

    #[cfg(feature = "unix-launch")]
    pub(super) fn note_interruption(
        &self,
        interruption: ProofInterruption,
        deadline: Option<Instant>,
    ) {
        match interruption {
            ProofInterruption::TimedOut => {
                let (_, owner) = self.budget.earlier_deadline(deadline);
                self.budget.note_elapsed(owner);
            }
            ProofInterruption::Cancelled(source) => {
                self.budget.stop(StopRecord::interruption(source));
            }
            ProofInterruption::Stopped => {}
        }
    }

    #[cfg(feature = "unix-launch")]
    pub(super) fn note_limit(&self, setting: &'static str, limit: u64, observed: u64) {
        let Ok(stop) = StopRecord::limit(
            filament_exact::StopCause::StorageLimit,
            setting,
            limit,
            filament_exact::StopNeeded {
                amount: Needed::AtLeast(observed.max(limit.saturating_add(1))),
                unit: filament_exact::StopUnit::Bytes,
            },
        ) else {
            unreachable!("a named byte ceiling is a common stop")
        };
        self.budget.stop(stop);
    }

    #[cfg(feature = "unix-launch")]
    pub(super) fn retain_unconfirmed(self) {
        self.budget
            .unconfirmed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(self.memory);
    }
}

#[cfg(test)]
mod tests {
    use filament_exact::StopCause;
    use ix_trace_rs::trace;

    use super::*;

    fn value_limits() -> ValueLimits {
        ValueLimits {
            integer_bits: 64,
            decimal_digits: 64,
            scale_expansion: 64,
            text_input_bytes: 64,
            text_scalars: 64,
            normalized_scalars: 64,
            unit_edges: 64,
            value_occurrences: 64,
        }
    }

    #[test]
    #[trace("FSpec-FR-833-AC-28")]
    fn cooperative_item_deadline_is_first_and_does_not_cancel_the_caller() {
        let cancel = Cancel::new();
        let caller = Bounds::new(value_limits(), cancel.clone());
        let item = ProofCeilings {
            wall_clock: Duration::ZERO,
            ..ProofCeilings::default()
        };
        let budget = ProofBudget::new(Instant::now(), item, None, None, &cancel);
        let bounds = budget.scoped_bounds(*caller.limits());
        assert_eq!(bounds.limits(), caller.limits());
        assert_eq!(
            bounds.poll(),
            Err(Stop::Cancelled {
                cause: CancelCause::Deadline
            })
        );
        assert_eq!(caller.poll(), Ok(()));

        cancel.cancel(CancelCause::Requested);
        assert_eq!(
            budget
                .stop(StopRecord::interruption(CancelCause::Requested))
                .cause,
            StopCause::Deadline
        );
        assert!(budget.timed_out());
    }

    #[test]
    #[trace("FSpec-FR-833-AC-28")]
    fn cooperative_caller_and_enclosing_deadlines_keep_cancellation_origin() {
        for caller_sets_deadline in [true, false] {
            let cancel = Cancel::new();
            let enclosing = (!caller_sets_deadline).then(Instant::now);
            let budget = ProofBudget::new(
                Instant::now(),
                ProofCeilings::default(),
                enclosing,
                None,
                &cancel,
            );
            if caller_sets_deadline {
                cancel.cancel(CancelCause::Deadline);
            }
            assert_eq!(
                budget.scoped_bounds(value_limits()).poll(),
                Err(Stop::Cancelled {
                    cause: CancelCause::Deadline
                })
            );
            assert_eq!(budget.poll().unwrap_err().cause, StopCause::Deadline);
            assert!(!budget.timed_out());
            assert_eq!(
                cancel.cause(),
                caller_sets_deadline.then_some(CancelCause::Deadline)
            );
        }
    }

    #[test]
    #[trace("FSpec-FR-833-AC-28")]
    fn cooperative_proof_preserves_the_enclosing_bounds_view() {
        let caller = Cancel::new();
        let enclosing = Bounds::new(value_limits(), caller.with_deadline(|| true));
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            None,
            None,
            enclosing.cancel(),
        );
        assert_eq!(
            budget.scoped_bounds(*enclosing.limits()).poll(),
            Err(Stop::Cancelled {
                cause: CancelCause::Deadline
            }),
        );
        assert_eq!(budget.poll().unwrap_err().cause, StopCause::Deadline);
        assert!(!budget.timed_out());
        assert_eq!(caller.cause(), None);
    }

    #[test]
    #[trace("FSpec-FR-833-AC-28")]
    fn a_stopped_sibling_ends_cooperative_work_with_the_original_bound() {
        let caller = Cancel::new();
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            None,
            None,
            &caller,
        );
        let bounds = budget.scoped_bounds(value_limits());
        assert_eq!(bounds.poll(), Ok(()));
        let first = StopRecord::search_limit("solver.max_work", 12, 13);
        budget.stop(first.clone());

        assert!(bounds.poll().is_err());
        assert_eq!(budget.poll(), Err(&first));
        assert_eq!(
            budget.stop(StopRecord::interruption(CancelCause::Deadline)),
            &first
        );
        assert!(!budget.timed_out());
        assert_eq!(caller.cause(), None);
    }

    #[test]
    #[trace("FSpec-FR-833-AC-27")]
    fn the_product_ceilings_apply_before_preparation() {
        let started = Instant::now();
        let cancel = Cancel::new();
        let item = ProofCeilings {
            memory_bytes: NonZeroU64::new(17_179_869_184).unwrap(),
            wall_clock: Duration::from_secs(1800),
        };
        for item in [item, ProofCeilings::default()] {
            let budget = ProofBudget::new(started, item, None, None, &cancel);
            assert_eq!(budget.deadline(), started + Duration::from_secs(300));
            assert_eq!(budget.memory().bound(), 16_000_000_000);
            assert_eq!(budget.cancel(), &cancel);
        }
    }

    #[test]
    #[trace("FSpec-FR-833-AC-28")]
    fn tightened_deadline_counts_intake_work_in_running_child_and_existing_bounds() {
        let cancel = Cancel::new();
        let started = Instant::now() - Duration::from_secs(5);
        let budget = ProofBudget::new(started, ProofCeilings::default(), None, None, &cancel);
        let admitted_deadline = budget.deadline();
        let child = budget.child(NonZeroU64::new(64)).unwrap();
        let bounds = budget.scoped_bounds(value_limits());
        assert_eq!(bounds.poll(), Ok(()));
        let stop = budget
            .tighten_from_intake(Duration::from_secs(4))
            .unwrap_err();
        assert_eq!(budget.deadline(), started + Duration::from_secs(4));
        assert!(bounds.poll().is_err());
        assert!(matches!(
            child.interruption(Some(admitted_deadline)),
            Some(ProofInterruption::TimedOut)
        ));
        assert!(std::ptr::eq(stop, budget.stopped().unwrap()));
    }

    #[test]
    #[trace("FSpec-FR-833-AC-28")]
    fn concurrent_intake_tightening_keeps_the_minimum_and_preserves_prior_cancel() {
        let cancel = Cancel::new();
        let started = Instant::now();
        let enclosing = started + Duration::from_secs(90);
        let budget = ProofBudget::new(
            started,
            ProofCeilings::default(),
            Some(enclosing),
            None,
            &cancel,
        );
        budget
            .tighten_from_intake(Duration::from_secs(999))
            .unwrap();
        assert_eq!(budget.deadline(), enclosing);
        assert_eq!(budget.deadline_owner(), ProofDeadlineOwner::Enclosing);
        std::thread::scope(|scope| {
            let first = scope.spawn(|| budget.tighten_from_intake(Duration::from_secs(30)));
            let second = scope.spawn(|| budget.tighten_from_intake(Duration::from_secs(60)));
            first.join().unwrap().unwrap();
            second.join().unwrap().unwrap();
        });
        assert_eq!(budget.deadline(), started + Duration::from_secs(30));
        assert_eq!(budget.deadline_owner(), ProofDeadlineOwner::Item);
        cancel.cancel(CancelCause::Requested);
        let first = budget.poll().unwrap_err();
        let tightened = budget.tighten_from_intake(Duration::ZERO).unwrap_err();
        assert!(std::ptr::eq(first, tightened));
        assert_eq!(first.cause, StopCause::Cancelled);
        assert!(!budget.timed_out());
    }

    #[test]
    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    fn a_lower_item_or_enclosing_ceiling_applies_for_all_members() {
        let started = Instant::now();
        let cancel = Cancel::new();
        let item = ProofCeilings {
            memory_bytes: NonZeroU64::new(700).unwrap(),
            wall_clock: Duration::from_secs(4),
        };
        let enclosing = started + Duration::from_secs(3);
        let budget = ProofBudget::new(started, item, Some(enclosing), Some(500), &cancel);
        assert_eq!(budget.deadline(), enclosing);
        assert_eq!(budget.deadline_owner(), ProofDeadlineOwner::Enclosing);
        assert_eq!(budget.memory().bound(), 500);
        budget.poll_at(started).unwrap();
        let stop = budget.poll_at(enclosing).unwrap_err();
        assert_eq!(budget.poll_at(started).unwrap_err(), stop);
        assert_eq!(stop.cause, StopCause::Deadline);
        assert!(!budget.timed_out());

        let budget = ProofBudget::new(started, item, None, None, &cancel);
        assert_eq!(budget.deadline(), started + Duration::from_secs(4));
        assert_eq!(budget.deadline_owner(), ProofDeadlineOwner::Item);
        assert_eq!(budget.memory().bound(), 700);
    }

    #[test]
    #[trace("FSpec-FR-833-AC-28")]
    fn an_earlier_proof_phase_remains_timed_out_after_the_enclosing_deadline() {
        let now = Instant::now();
        let enclosing = now + Duration::from_secs(2);
        let phase = now + Duration::from_secs(1);
        let cancel = Cancel::new();
        let budget = ProofBudget::new(
            now,
            ProofCeilings::default(),
            Some(enclosing),
            None,
            &cancel,
        );
        let child = budget.child(None).unwrap();
        budget
            .poll_until(enclosing + Duration::from_secs(1), Some(phase))
            .unwrap_err();
        cancel.cancel(CancelCause::Deadline);
        assert!(budget.timed_out());
        assert!(matches!(
            child.recorded_interruption(),
            Some(ProofInterruption::TimedOut)
        ));
    }

    #[test]
    #[trace("FSpec-FR-833-AC-28")]
    fn a_caller_deadline_remains_cancelled_after_the_item_clock_expires() {
        let started = Instant::now();
        let cancel = Cancel::new();
        let budget = ProofBudget::new(started, ProofCeilings::default(), None, None, &cancel);
        let child = budget.child(None).unwrap();
        assert!(!budget.timed_out());
        cancel.cancel(CancelCause::Deadline);
        let stop = budget.poll_at(started).unwrap_err();
        assert_eq!(stop.cause, StopCause::Deadline);
        assert_eq!(budget.poll_at(budget.deadline()).unwrap_err(), stop);
        assert!(!budget.timed_out());
        assert!(matches!(
            child.recorded_interruption(),
            Some(ProofInterruption::Cancelled(CancelCause::Deadline))
        ));
    }

    #[test]
    #[trace("FSpec-FR-833-AC-27", "FSpec-FR-833-AC-28")]
    fn retained_memory_and_competing_scopes_use_the_same_allowance() {
        let cancel = Cancel::new();
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            None,
            Some(100),
            &cancel,
        );
        let retained = budget.retain(20).unwrap();
        let first = budget.child(NonZeroU64::new(50)).unwrap();
        let second = budget.child(NonZeroU64::new(50)).unwrap();
        assert_eq!(first.memory_bytes().get(), 50);
        assert_eq!(second.memory_bytes().get(), 30);
        let stop = budget.child(None).unwrap_err();
        assert_eq!(stop.cause, StopCause::StorageLimit);
        assert_eq!(stop.bound, Some(100));
        drop((retained, first, second));
        cancel.cancel(CancelCause::Requested);
        assert_eq!(budget.poll().unwrap_err(), stop);
    }

    #[test]
    #[trace("FSpec-FR-833-AC-27")]
    fn an_exhausted_enclosing_allowance_cannot_admit_a_child() {
        let cancel = Cancel::new();
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            None,
            Some(0),
            &cancel,
        );
        assert_eq!(budget.child(None).unwrap_err().bound, Some(0));
    }

    #[cfg(feature = "unix-launch")]
    #[test]
    #[trace("FSpec-FR-833-AC-28")]
    fn the_real_process_entry_observes_the_original_cancellation() {
        use std::num::NonZeroUsize;

        use crate::process::{ProcessLimits, ProcessOutcome, ProcessRequest};

        let cancel = Cancel::new();
        let budget = ProofBudget::new(
            Instant::now(),
            ProofCeilings::default(),
            None,
            None,
            &cancel,
        );
        let child = budget.child(None).unwrap();
        cancel.cancel(CancelCause::Requested);
        let request = ProcessRequest {
            executable: std::env::current_exe().unwrap(),
            arguments: Vec::new(),
            stdin: Vec::new(),
            limits: ProcessLimits {
                input_bytes: NonZeroUsize::MIN,
                wall_clock: Duration::from_secs(1),
                output_bytes: NonZeroUsize::MIN,
                memory_bytes: None,
            },
            cancel: Cancel::new(),
        };
        let run = child.run_process(request, &[]).unwrap();
        assert!(!run.started);
        assert!(matches!(
            run.outcome,
            ProcessOutcome::Cancelled {
                source: CancelCause::Requested
            }
        ));
        assert_eq!(budget.poll().unwrap_err().cause, StopCause::Cancelled);
    }
}
