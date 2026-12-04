// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! The observed-trace step-order check fails the owners it exists to catch.

use crate::support::funding_replay::assert_observed_step_order;
use filament_contract_model::{
    CheckedTraversalCharge, CheckedTraversalFootprint, NativeJoinLocus, NativeJoinLocusSource,
};
use filament_exact::funding_replay::Gate;
use ix_trace_rs::trace;
use std::hint::black_box;

fn locus() -> NativeJoinLocus {
    NativeJoinLocus {
        source: NativeJoinLocusSource::Package,
        form: "step_order_self_test",
    }
}
fn work() -> CheckedTraversalCharge {
    CheckedTraversalCharge::Work {
        units: 1,
        locus: locus(),
    }
}
fn retain() -> CheckedTraversalCharge {
    CheckedTraversalCharge::Storage {
        footprint: CheckedTraversalFootprint {
            logical_units: 1,
            owned_bytes: 8,
        },
        locus: locus(),
    }
}
fn capacity() -> CheckedTraversalCharge {
    CheckedTraversalCharge::AllocationReservation {
        bytes: 64,
        locus: locus(),
    }
}
fn allocate() {
    black_box(Vec::<u8>::with_capacity(64));
}

#[trace("FR-358-AC-22")]
#[test]
fn a_conforming_owner_passes() {
    assert_observed_step_order(|gate: &mut Gate<'_, CheckedTraversalCharge>| {
        gate(work())?;
        gate(retain())?;
        gate(capacity())?;
        allocate();
        Ok(())
    });
}

#[trace("FR-358-AC-22")]
#[test]
#[should_panic(expected = "step order violated")]
fn an_allocation_before_the_first_event_fails() {
    assert_observed_step_order(|gate: &mut Gate<'_, CheckedTraversalCharge>| {
        allocate();
        gate(work())?;
        gate(retain())?;
        gate(capacity())?;
        allocate();
        Ok(())
    });
}

#[trace("FR-358-AC-22")]
#[test]
#[should_panic(expected = "step order violated")]
fn two_allocations_for_one_capacity_event_fail() {
    assert_observed_step_order(|gate: &mut Gate<'_, CheckedTraversalCharge>| {
        gate(work())?;
        gate(retain())?;
        gate(capacity())?;
        allocate();
        allocate();
        Ok(())
    });
}

#[trace("FR-358-AC-22")]
#[test]
#[should_panic(expected = "step order violated")]
fn an_allocation_between_events_before_capacity_fails() {
    assert_observed_step_order(|gate: &mut Gate<'_, CheckedTraversalCharge>| {
        gate(work())?;
        allocate();
        gate(retain())?;
        gate(capacity())?;
        allocate();
        Ok(())
    });
}

#[trace("FR-358-AC-22")]
#[test]
#[should_panic(expected = "step order violated")]
fn a_retain_while_capacity_is_pending_fails() {
    assert_observed_step_order(|gate: &mut Gate<'_, CheckedTraversalCharge>| {
        gate(work())?;
        gate(capacity())?;
        gate(retain())?;
        allocate();
        Ok(())
    });
}
