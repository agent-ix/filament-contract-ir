// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The allocation observation shared by original-driver proofs: one complete
//! public read under a caller context, with the bytes the allocator was asked
//! for while it ran. The requested total is an observation only; the read
//! guarantees its live storage is leased, not how many bytes it requests.

#![allow(dead_code)]

use filament_contract_model::{
    CheckedPackageEvidence, CheckedPackageReadLimits, CheckedPackageV2,
    CheckedPackageV2BudgetedReadResult, NativeJoinBudget,
};

pub(crate) trait Counter {
    fn measure(read: impl FnOnce()) -> u64;
}
/// One complete public read. Fixtures, budget construction and comparison
/// live outside the counter; the returned outcome remains owned by the caller.
pub(crate) struct Observation {
    pub(crate) result: CheckedPackageV2BudgetedReadResult,
    pub(crate) budget: NativeJoinBudget,
    pub(crate) requested: u64,
}

/// Reads under a context of its own with `visit_limit` discrete visits and a
/// live storage owner bounded at `storage_bound` bytes.
pub(crate) fn measure_at<C: Counter>(
    bytes: &[u8],
    evidence: &CheckedPackageEvidence,
    limits: CheckedPackageReadLimits,
    visit_limit: u64,
    storage_bound: u64,
) -> Observation {
    let mut budget = NativeJoinBudget::new(visit_limit, storage_bound);

    let mut result = None;
    let requested = C::measure(|| {
        result = Some(CheckedPackageV2::read_with_budget(
            bytes,
            limits,
            evidence,
            &mut budget,
        ))
    });
    Observation {
        result: result.expect("read ran"),
        budget,
        requested,
    }
}

/// Destruction is measured separately from the read. A destructor must not
/// request heap after the read returns.
pub(crate) fn drop_without_request<C: Counter>(observation: Observation) {
    let requested = C::measure(|| drop(observation.result));
    assert_eq!(
        requested, 0,
        "dropping the returned outcome allocates nothing"
    );
}
