// SPDX-License-Identifier: AGPL-3.0-or-later
//! Shared bounded-execution assertion for the admitted native join families.

use filament_contract_model::{
    CheckedNodeId, ExactTypeProjectionError, ExactTypeProjectionErrorCode, NativeJoinBudget,
    SelectedExactIdentities,
};
use filament_exact::{CancelCause, PhysicalStop, Stop, StorageBudget, StorageClass};
use ix_trace_rs::trace;

#[trace("TC-467", "FR-358-AC-9", "FR-357-AC-15")]
#[test]
fn public_call_sites_share_the_caller_bounds_and_storage_owner() {
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = StorageBudget::new(StorageClass::Workspace, 64);
    let budget = NativeJoinBudget::new(8, 64).with_execution(&bounds, &storage);
    assert_eq!(budget.visit_limit(), 8);
    assert_eq!(budget.visits(), 0);
    assert_eq!(budget.visit_denial(), None);
    assert_eq!(budget.denial_locus(), None);
    assert_eq!(budget.storage().bound(), 64);

    // A live adapter allocation consumes the owner's room seen by the join.
    let adapter = storage.reserve(40).expect("adapter room");
    assert_eq!(budget.storage().live(), 40);
    assert!(matches!(
        budget.storage().reserve(25),
        Err(Stop::Physical(PhysicalStop::WorkspaceLimit {
            bound: 64,
            ..
        }))
    ));
    assert_eq!(
        storage.live(),
        40,
        "a refused reservation adds nothing live"
    );
    // Dropping it restores the room without touching the visit count.
    drop(adapter);
    assert_eq!(storage.live(), 0);
    let join = budget.storage().reserve(64).expect("restored room");
    assert_eq!(storage.live(), 64);
    drop(join);
    assert_eq!(budget.visits(), 0);

    // Cancellation through the caller's handle is observed by the context.
    bounds.cancel().cancel(CancelCause::Requested);
    assert_eq!(
        budget.bounds().poll(),
        Err(Stop::Cancelled {
            cause: CancelCause::Requested
        })
    );

    let unlimited = NativeJoinBudget::unlimited();
    assert_eq!(unlimited.visit_limit(), u64::MAX);
    assert_eq!(unlimited.storage().bound(), u64::MAX);
}

fn workspace_stop(denied: &ExactTypeProjectionError, bound: u64) -> bool {
    denied.code == ExactTypeProjectionErrorCode::Stopped
        && denied.requested.is_none()
        && matches!(
            denied.stop,
            Some(Stop::Physical(PhysicalStop::WorkspaceLimit { bound: denied_bound, .. }))
                if denied_bound == bound
        )
}

/// The smallest bound `admits` accepts, for a monotone `admits` that accepts
/// some finite bound. The search starts its doubling at `hint`.
pub(crate) fn least_admitting_bound(hint: u64, mut admits: impl FnMut(u64) -> bool) -> u64 {
    if admits(0) {
        return 0;
    }
    let (mut low, mut high) = (0_u64, hint.max(1));
    while !admits(high) {
        low = high;
        high = high.checked_mul(2).expect("a finite bound admits");
    }
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if admits(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    high
}

pub(crate) fn with_storage(visit_limit: u64, storage: &StorageBudget) -> NativeJoinBudget {
    NativeJoinBudget::new(visit_limit, storage.bound())
        .with_execution(&filament_contract_model::exact_fixture::bounds(), storage)
}

/// Asserts the bounded-execution contract of one native join and returns its
/// admitted result with the visits it needs.
///
/// At an unlimited budget the result holds live storage until dropped. The
/// measured visit count admits the same result and one visit fewer refuses
/// with `ExhaustedWork` at the join's locus. The smallest admitting storage
/// bound is measured; one byte less, a zero bound, or the same bound shared
/// with a live adapter allocation stops with `WorkspaceLimit` and leaves
/// nothing live. Cancellation stops with nothing live.
pub(crate) fn assert_exact_join(
    locus: &CheckedNodeId,
    work_locus: &CheckedNodeId,
    mut run: impl FnMut(
        &mut NativeJoinBudget,
    ) -> Result<SelectedExactIdentities, ExactTypeProjectionError>,
) -> (SelectedExactIdentities, u64) {
    let mut ample = NativeJoinBudget::unlimited();
    let expected = run(&mut ample).expect("admitted native join succeeds");
    let needed = ample.visits();
    assert!(needed > 0, "join must visit its rows");
    assert_eq!(ample.visit_denial(), None);
    assert!(
        ample.storage().live() > 0,
        "the retained result holds storage"
    );

    let mut exact = NativeJoinBudget::new(needed, u64::MAX);
    let admitted = run(&mut exact);
    assert_eq!(admitted, Ok(expected.clone()));
    assert_eq!(exact.visits(), needed);
    assert_eq!(exact.visit_denial(), None);
    drop(admitted);
    assert_eq!(exact.storage().live(), 0, "dropping the result releases it");

    let mut short = NativeJoinBudget::new(needed - 1, u64::MAX);
    let denied = run(&mut short).expect_err("one visit below the need refuses");
    assert_eq!(denied.code, ExactTypeProjectionErrorCode::ExhaustedWork);
    assert!(denied.requested.is_some(), "ample storage admits the locus");
    assert_eq!(denied.requested.as_deref(), Some(locus));
    assert_eq!(denied.at.as_deref(), Some(work_locus));
    assert!(denied.form.is_some());
    assert!(short.visit_denial().is_some());
    assert!(short.visits() <= short.visit_limit());
    drop(denied);
    assert_eq!(
        short.storage().live(),
        0,
        "a refusal publishes no partial result"
    );

    let storage_needed = least_admitting_bound(ample.storage().live(), |bound| {
        let storage = StorageBudget::new(StorageClass::Workspace, bound);
        run(&mut with_storage(u64::MAX, &storage)).is_ok()
    });
    assert!(storage_needed > 0);
    for bound in [0, storage_needed - 1] {
        let storage = StorageBudget::new(StorageClass::Workspace, bound);
        let denied = run(&mut with_storage(u64::MAX, &storage))
            .expect_err("a storage bound below the need stops");
        assert!(workspace_stop(&denied, bound), "{denied:?}");
        drop(denied);
        assert_eq!(storage.live(), 0);
    }

    // A still-live adapter allocation consumes the same owner's room; dropping
    // it restores the room without resetting the join's visit count.
    let storage = StorageBudget::new(StorageClass::Workspace, storage_needed);
    let mut shared = with_storage(u64::MAX, &storage);
    let adapter = storage.reserve(1).expect("adapter room");
    let denied = run(&mut shared).expect_err("the adapter lease leaves too little room");
    assert!(workspace_stop(&denied, storage_needed), "{denied:?}");
    drop(denied);
    assert_eq!(storage.live(), 1);
    let visits_before = shared.visits();
    drop(adapter);
    let admitted = run(&mut shared).expect("the restored room admits the join");
    assert_eq!(admitted, expected);
    assert!(shared.visits() >= visits_before);
    drop(admitted);
    assert_eq!(storage.live(), 0);

    let mut cancelled = NativeJoinBudget::unlimited();
    cancelled.bounds().cancel().cancel(CancelCause::Deadline);
    let denied = run(&mut cancelled).expect_err("a cancelled caller stops");
    assert_eq!(denied.code, ExactTypeProjectionErrorCode::Stopped);
    assert_eq!(
        denied.stop,
        Some(Stop::Cancelled {
            cause: CancelCause::Deadline
        })
    );
    drop(denied);
    assert_eq!(cancelled.storage().live(), 0);

    (expected, needed)
}
