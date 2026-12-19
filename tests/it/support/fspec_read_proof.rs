// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Lease properties of the strict read at the original driver's public read
//! boundary. The driver retains its input construction, limits, result type
//! and semantic oracle; the proof runs after the driver's own read, outside
//! any allocation measurement the driver has armed.
//!
//! Every property is one the bounded read guarantees:
//! - at the bound the plain read uses, the result is the plain read's result;
//! - an admitted package or a refusal diagnostic holds its lease while any
//!   handle lives, and dropping every handle returns the owner to zero;
//! - a bound below the lease the read leaves behind stops with a workspace
//!   limit, never a refusal or an incomplete, and leaves nothing live;
//! - cancellation before the read stops with the cancellation cause;
//! - a visit limit below the read's need is an incomplete for `work`.

// Shared with the allocation-counter binary, which uses a different subset.
#[allow(dead_code)]
#[path = "read_equivalence.rs"]
pub(crate) mod equivalence;
#[path = "read_observation.rs"]
pub(crate) mod observation;
pub(crate) use equivalence::{
    assert_admitted_views_equal, assert_budgeted_results_equal, ReadViewScope,
};
use filament_contract_model::{
    CheckedPackageEvidence, CheckedPackageLimit, CheckedPackageReadLimits, CheckedPackageV2,
    CheckedPackageV2BudgetedReadResult as Budgeted, CheckedPackageV2ReadResult as Plain,
    NativeJoinBudget,
};
use filament_exact::{
    Bounds, Cancel, CancelCause, PhysicalStop, Stop, StorageBudget, StorageClass, ValueLimits,
};
#[allow(unused_imports)]
pub(crate) use observation::{measure_at, Counter, Observation};

#[allow(dead_code)]
pub(crate) struct DriverCounter;
impl Counter for DriverCounter {
    fn measure(read: impl FnOnce()) -> u64 {
        crate::measure_fspec_read_requests(read)
    }
}

/// The caller context of one read: value limits with their cancellation
/// handle, and the live storage owner every lease of the read comes from.
pub(crate) struct Execution {
    pub(crate) bounds: Bounds,
    pub(crate) storage: StorageBudget,
}

impl Execution {
    /// The context the unbudgeted read builds for `limits`.
    pub(crate) fn for_reader(limits: CheckedPackageReadLimits) -> Self {
        Self::with_storage_bound(limits, limits.bytes.saturating_mul(32))
    }

    /// The unbudgeted read's value limits over a storage owner bounded at
    /// `storage_bound` live bytes.
    pub(crate) fn with_storage_bound(limits: CheckedPackageReadLimits, storage_bound: u64) -> Self {
        let values = ValueLimits {
            integer_bits: limits.bytes.saturating_mul(4),
            decimal_digits: limits.bytes,
            scale_expansion: limits.bytes,
            text_input_bytes: limits.bytes,
            text_scalars: limits.bytes,
            normalized_scalars: limits.bytes,
            unit_edges: limits.edges,
            value_occurrences: limits.occurrences,
        };
        Self {
            bounds: Bounds::new(values, Cancel::new()),
            storage: StorageBudget::new(StorageClass::Workspace, storage_bound),
        }
    }

    /// One strict read with `visit_limit` discrete visits. The read's context
    /// is returned so the caller can inspect it; it holds no lease once the
    /// read has returned.
    pub(crate) fn read(
        &self,
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
        visit_limit: u64,
    ) -> (Budgeted, NativeJoinBudget) {
        let mut budget = NativeJoinBudget::new(visit_limit, self.storage.bound())
            .with_execution(&self.bounds, &self.storage);
        let result = CheckedPackageV2::read_with_budget(bytes, limits, evidence, &mut budget);
        (result, budget)
    }
}

/// What a read left behind at the plain read's bounds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LeaseReport {
    /// Live bytes held by the result of the read.
    pub(crate) live: u64,
    /// Discrete visits the read made.
    #[allow(dead_code)]
    pub(crate) visits: u64,
}

pub(crate) fn is_workspace_stop(result: &Budgeted) -> bool {
    matches!(
        result,
        Budgeted::Stopped(Stop::Physical(PhysicalStop::WorkspaceLimit { .. }))
    )
}

fn same_public_result(label: &str, plain: &Plain, measured: &Budgeted, views: ReadViewScope) {
    match (plain, measured) {
        (Plain::Admitted(a), Budgeted::Admitted(b)) => {
            views.admitted(a, b, &format!("{label}: plain and leased admitted views"));
        }
        (Plain::Refused(a), Budgeted::Refused(b)) => assert_eq!(a, b, "{label}"),
        (Plain::Incomplete(a), Budgeted::Incomplete(b)) => assert_eq!(a, b, "{label}"),
        (Plain::CatalogUnavailable(a), Budgeted::CatalogUnavailable(b)) => {
            assert_eq!(a, b, "{label}");
        }
        (Plain::Stopped(a), Budgeted::Stopped(b)) => assert_eq!(a, b, "{label}"),
        (a, b) => panic!("{label}: plain and leased public reads differ: {a:?} / {b:?}"),
    }
}

/// A storage bound of `live - 1`, and of zero, stops the read with a workspace
/// limit and leaves nothing live, where `live` is what the read holds when it
/// succeeds in publishing its outcome.
pub(crate) fn assert_bounds_below_stop(
    label: &str,
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    evidence: &CheckedPackageEvidence,
    visit_limit: u64,
    live: u64,
) {
    for bound in [live - 1, 0] {
        let denied = Execution::with_storage_bound(limits, bound);
        let (result, budget) = denied.read(bytes, limits, evidence, visit_limit);
        assert!(
            is_workspace_stop(&result),
            "{label}: a storage bound of {bound} below the {live} live bytes of the read \
             stops with a workspace limit: {result:?}"
        );
        drop((result, budget));
        assert_eq!(
            denied.storage.live(),
            0,
            "{label}: a denied read leaves nothing live at bound {bound}"
        );
    }
}

/// Reads `bytes` under the plain read's own context and checks every lease
/// property of the outcome against `plain`, the result of the plain read.
pub(crate) fn assert_lease_properties(
    label: &str,
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    evidence: &CheckedPackageEvidence,
    plain: &Plain,
    views: ReadViewScope,
) -> LeaseReport {
    let execution = Execution::for_reader(limits);
    let (result, budget) = execution.read(bytes, limits, evidence, limits.work);
    same_public_result(label, plain, &result, views);
    let visits = budget.visits();
    drop(budget);
    let live = execution.storage.live();
    let stopped = matches!(result, Budgeted::Stopped(_));
    if stopped || matches!(result, Budgeted::CatalogUnavailable(_)) {
        assert_eq!(live, 0, "{label}: a stopped read holds no storage");
    }
    let held = match result {
        Budgeted::Admitted(package) => {
            assert!(live > 0, "{label}: an admitted package holds its storage");
            let copy = package.clone();
            drop(package);
            assert_eq!(
                execution.storage.live(),
                live,
                "{label}: a clone keeps the package's lease"
            );
            Budgeted::Admitted(copy)
        }
        Budgeted::Refused(refusal) => {
            let copy = refusal.clone();
            drop(refusal);
            assert_eq!(
                execution.storage.live(),
                live,
                "{label}: a clone keeps the diagnostic's lease"
            );
            Budgeted::Refused(copy)
        }
        other => other,
    };
    drop(held);
    assert_eq!(
        execution.storage.live(),
        0,
        "{label}: dropping every handle releases the lease"
    );

    if live > 0 && !stopped {
        assert_bounds_below_stop(label, bytes, limits, evidence, limits.work, live);
    }

    let cancelled = Execution::for_reader(limits);
    cancelled.bounds.cancel().cancel(CancelCause::Deadline);
    let (result, budget) = cancelled.read(bytes, limits, evidence, limits.work);
    assert!(
        matches!(
            result,
            Budgeted::Stopped(Stop::Cancelled {
                cause: CancelCause::Deadline
            })
        ),
        "{label}: cancellation before the read stops it: {result:?}"
    );
    drop((result, budget));
    assert_eq!(
        cancelled.storage.live(),
        0,
        "{label}: a cancelled read leaves nothing live"
    );

    if visits > 0 && !stopped {
        let short = Execution::for_reader(limits);
        let (result, budget) = short.read(bytes, limits, evidence, visits - 1);
        let Budgeted::Incomplete(incomplete) = &result else {
            panic!("{label}: a visit limit below the read's need is incomplete: {result:?}");
        };
        assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work, "{label}");
        assert_eq!(incomplete.limit, visits - 1, "{label}");
        drop((result, budget));
        assert_eq!(
            short.storage.live(),
            0,
            "{label}: a visit-limited read leaves nothing live"
        );
    }
    LeaseReport { live, visits }
}

fn test_name() -> String {
    crate::without_fspec_instrumentation(|| {
        std::env::var("IR1404_ORIGINAL_TEST_NAME").unwrap_or_else(|_| {
            std::thread::current()
                .name()
                .unwrap_or("unnamed")
                .to_owned()
        })
    })
}

/// The plain public read, followed by its lease properties. The properties
/// are read outside any allocation measurement the caller has armed, so an
/// enclosing counter observes only the plain read.
#[track_caller]
pub(crate) fn read_and_account(
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    evidence: &CheckedPackageEvidence,
) -> Plain {
    let location = std::panic::Location::caller();
    let plain = CheckedPackageV2::read(bytes, limits, evidence);
    crate::without_fspec_instrumentation(|| {
        let label = format!("{}:{} / {}", location.file(), location.line(), test_name());
        assert_lease_properties(
            &label,
            bytes,
            limits,
            evidence,
            &plain,
            ReadViewScope::Core,
        );
    });
    plain
}

/// One read under the caller's own context, whose bounds, storage owner and
/// visit limit the caller keeps.
pub(crate) fn read_budget_and_account(
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    evidence: &CheckedPackageEvidence,
    budget: &mut NativeJoinBudget,
) -> Budgeted {
    CheckedPackageV2::read_with_budget(bytes, limits, evidence, budget)
}

#[cfg(test)]
mod tests {
    use super::{
        assert_lease_properties, read_and_account, read_budget_and_account, Budgeted, Execution,
        Plain, ReadViewScope,
    };
    use filament_contract_model::{
        CheckedPackageEvidence, CheckedPackageReadLimits, CheckedPackageRefusalCode,
        CheckedPackageV2, NativeJoinBudget,
    };

    /// A malformed byte stream refuses through every entry, and the refusal's
    /// diagnostic is released with its last handle.
    #[ix_trace_rs::trace("TC-472", "FR-038-AC-496", "FR-358-AC-14")]
    #[test]
    fn a_refusal_diagnostic_holds_its_lease_until_dropped() {
        filament_contract_model::initialize_operation_catalog().expect("catalogue reads");
        let evidence = CheckedPackageEvidence::new();
        let limits = CheckedPackageReadLimits::bounded();
        let Plain::Refused(plain) = read_and_account(b"not json", limits, &evidence) else {
            panic!("a malformed byte stream must refuse");
        };
        assert_eq!(plain.code, CheckedPackageRefusalCode::MalformedWire);
        let execution = Execution::for_reader(limits);
        let (result, budget) = execution.read(b"not json", limits, &evidence, limits.work);
        drop(budget);
        let Budgeted::Refused(refusal) = result else {
            panic!("a malformed byte stream must refuse under a lease");
        };
        assert_eq!(refusal, plain);
        let held = execution.storage.live();
        assert!(held > 0, "the refusal holds its diagnostic");
        drop(refusal);
        assert_eq!(execution.storage.live(), 0);
    }

    /// The caller's own context sees the same outcome as the plain read.
    #[ix_trace_rs::trace("TC-472", "FR-038-AC-495", "FR-038-AC-512")]
    #[test]
    fn the_caller_context_entry_returns_the_plain_outcome() {
        filament_contract_model::initialize_operation_catalog().expect("catalogue reads");
        let evidence = CheckedPackageEvidence::new();
        let limits = CheckedPackageReadLimits::bounded();
        let plain = CheckedPackageV2::read(b"not json", limits, &evidence);
        let mut budget = NativeJoinBudget::unlimited();
        let budgeted = read_budget_and_account(b"not json", limits, &evidence, &mut budget);
        assert_lease_properties(
            "caller entry",
            b"not json",
            limits,
            &evidence,
            &plain,
            ReadViewScope::Core,
        );
        let (Plain::Refused(plain), Budgeted::Refused(budgeted)) = (plain, budgeted) else {
            panic!("a malformed byte stream refuses through both entries");
        };
        assert_eq!(plain, budgeted);
    }
}
