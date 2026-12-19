// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The wire-check and node-index stages of the bounded strict read reserve
//! their live storage before growth, at the loci FR-038's stage table names
//! (TC-472).

use crate::support::checked_package::{evidence_for, v2_all_families, v2_reference_chain};
use filament_contract_model::{
    CheckedPackageReadLimits, CheckedPackageV2, CheckedPackageV2BudgetedReadResult,
    NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource, PackageReadStage,
};
use filament_exact::{Needed, PhysicalStop, Stop};
use ix_trace_rs::trace;

/// Where a request falls in the read's runtime order, by the stage and form
/// of its locus. The stage enum is not that order: the interval-bound checks
/// of `WireChecks` run after the node-index stage.
fn phase(stage: PackageReadStage, form: &str) -> u8 {
    match (stage, form) {
        (PackageReadStage::Envelope, _) => 0,
        (PackageReadStage::Canonical, _) => 1,
        (PackageReadStage::WireDecode, _) => 2,
        (PackageReadStage::WireChecks, "owner_schema") => 3,
        (PackageReadStage::WireChecks, "interval_bounds") => 6,
        (PackageReadStage::WireChecks, _) => 4,
        (PackageReadStage::NodeIndex, _) => 5,
        _ => 7,
    }
}

const OWNER_SCHEMA: u8 = 3;
const FLAT_WIRE: u8 = 4;
const NODE_INDEX: u8 = 5;
const DECODE: u8 = 2;

/// Nodes in the read fixture: large enough that the wire-check and node-index
/// reservations raise the live peak above the retained operation catalog, and
/// within the default input byte limit.
const CHAIN: usize = 1000;

/// What one read under a read-storage limit ended at.
struct Outcome {
    /// The read admitted the package.
    admitted: bool,
    /// The locus of the reservation that stopped on the storage bound, and
    /// the total live bytes it needed.
    denial: Option<(NativeJoinLocus, u64)>,
}

fn read_under(limit: u64) -> Outcome {
    let (bytes, _) = v2_reference_chain(CHAIN);
    let value = v2_all_families();
    let mut budget = NativeJoinBudget::new(u64::MAX, limit);
    let result = CheckedPackageV2::read_with_budget(
        &bytes,
        CheckedPackageReadLimits::bounded(),
        &evidence_for(&value),
        &mut budget,
    );
    Outcome {
        admitted: matches!(result, CheckedPackageV2BudgetedReadResult::Admitted(_)),
        denial: match result {
            CheckedPackageV2BudgetedReadResult::Stopped(Stop::Physical(
                PhysicalStop::WorkspaceLimit {
                    requested: Needed::Exact(needed),
                    ..
                },
            )) => budget.denial_locus().map(|locus| (locus, needed)),
            _ => None,
        },
    }
}

fn stage_of(locus: NativeJoinLocus) -> Option<PackageReadStage> {
    match locus.source {
        NativeJoinLocusSource::PackageRead(stage, _) => Some(stage),
        _ => None,
    }
}

/// The least storage bound at which the read is past runtime phase `done`:
/// it is admitted, or the reservation that stops it falls in a later phase.
/// Phases run in order and a larger bound reads at least as far, so
/// bisection finds it.
fn limit_past(done: u8) -> u64 {
    let past = |stage: PackageReadStage, form: &str| phase(stage, form) > done;
    let reached = |limit: u64| {
        let outcome = read_under(limit);
        outcome.admitted
            || outcome
                .denial
                .and_then(|(locus, _)| stage_of(locus).map(|stage| past(stage, locus.form)))
                .unwrap_or(false)
    };
    let (mut low, mut high) = (0, u64::from(u32::MAX));
    assert!(reached(high), "the whole requirement reaches every stage");
    while low < high {
        let middle = low + (high - low) / 2;
        if reached(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}

fn denial_after(limit: u64) -> (NativeJoinLocus, u64) {
    read_under(limit)
        .denial
        .expect("a read one request short is denied")
}

/// The wire checks open with the owner-schema stage's worklist at graph node 0
/// and `"owner_schema"`; past the owner schema, the next reservation to raise
/// the live peak is the decoded kind table at graph node 0 and `"flat_wire"`.
#[trace("TC-472", "FR-038-AC-499")]
#[test]
fn the_wire_checks_open_with_the_owner_schema_then_the_kind_table() {
    let before = limit_past(DECODE);
    let (opening, _) = denial_after(before);
    assert_eq!(
        opening,
        NativeJoinLocus {
            source: NativeJoinLocusSource::PackageRead(PackageReadStage::WireChecks, 0),
            form: "owner_schema",
        }
    );
    let owner_paid = limit_past(OWNER_SCHEMA);
    let (locus, needed) = denial_after(owner_paid);
    assert_eq!(
        locus,
        NativeJoinLocus {
            source: NativeJoinLocusSource::PackageRead(PackageReadStage::WireChecks, 0),
            form: "flat_wire",
        }
    );
    assert!(
        needed > owner_paid,
        "the stop names the need past the bound"
    );
    // Its exact need gets past the table to a later reservation of the stage.
    let after_table = denial_after(needed);
    assert_eq!(stage_of(after_table.0), Some(PackageReadStage::WireChecks));
    assert_ne!(after_table, (locus, needed));
    assert_ne!(after_table.0.form, "owner_schema");
}

/// Past the wire checks, the node-index stage's first peak-raising
/// reservation is the next one stopped, at `"node_index"`; its last is a
/// node-index reservation too, and its exact need gets past the stage while
/// one byte less stops exactly there. The stage's per-node scratch is released
/// as each node is done, so that last peak may fall at any node.
#[trace("TC-472", "FR-038-AC-500", "FR-038-AC-501")]
#[test]
fn the_node_index_stage_reserves_before_growth_and_its_need_gets_past_it() {
    let before = limit_past(FLAT_WIRE);
    let (first, _) = denial_after(before);
    assert_eq!(stage_of(first), Some(PackageReadStage::NodeIndex));
    assert_eq!(first.form, "node_index");

    let end = limit_past(NODE_INDEX);
    let (last, needed) = denial_after(end - 1);
    assert_eq!(stage_of(last), Some(PackageReadStage::NodeIndex));
    assert_eq!(last.form, "node_index");
    assert_eq!(
        needed, end,
        "one byte less than the stage's need stops at it"
    );
    let past = read_under(end);
    assert!(
        past.admitted
            || past
                .denial
                .and_then(|(locus, _)| stage_of(locus).map(|stage| phase(stage, locus.form)))
                .is_some_and(|denied| denied > NODE_INDEX)
    );
}
