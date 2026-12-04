// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Exact FR-419 replay helpers applied to IR's traversal events (FR-358-AC-21).
//!
//! `Replay` lets a gate from `filament_exact::funding_replay` stand in for the
//! caller's `CheckedTraversalBudget`, so a traversal owner runs under
//! permit-all, deny-each and measured-limit replays without a hand-written
//! ledger. The event type is IR's own `CheckedTraversalCharge`.

use filament_contract_model::{CheckedTraversalBudget, CheckedTraversalCharge};
use filament_exact::funding_replay::{assert_step_order, record_all_permit, Gate, StepClass};

/// A replay gate presented as the caller's traversal budget.
pub struct Replay<'g, 'a>(pub &'g mut Gate<'a, CheckedTraversalCharge>);

impl CheckedTraversalBudget for Replay<'_, '_> {
    /// The index of the denied event, as `assert_deny_each` expects.
    type Error = usize;
    fn charge(&mut self, event: CheckedTraversalCharge) -> Result<(), usize> {
        (self.0)(event)
    }
}

/// FR-358-AC-21: Work is Work, Storage is Retain, AllocationReservation is Capacity.
pub fn class(event: &CheckedTraversalCharge) -> Option<StepClass> {
    Some(match event {
        CheckedTraversalCharge::Work { .. } => StepClass::Work,
        CheckedTraversalCharge::Storage { .. } => StepClass::Retain,
        CheckedTraversalCharge::AllocationReservation { .. } => StepClass::Capacity,
    })
}

/// One entry of an observed owner trace: a caller event or a real native allocation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Observed {
    /// A caller admission event.
    Event(CheckedTraversalCharge),
    /// At least one native allocation made between the neighbouring events.
    Allocate,
}

/// Classify an observed entry for `check_step_order`.
pub fn observed_class(entry: &Observed) -> Option<StepClass> {
    match entry {
        Observed::Event(event) => class(event),
        Observed::Allocate => Some(StepClass::Allocate),
    }
}

/// The owner's events interleaved with the allocations the allocator really saw.
///
/// IR's traversal events carry no allocation or write marker, so the markers
/// are measured: the owner reruns once per event with that event denied, and
/// the allocation count at each denial places allocations between events. The
/// owner must not allocate outside its own steps (no allocating callback).
pub fn observed_trace<T, Er>(
    mut owner: impl FnMut(&mut Gate<'_, CheckedTraversalCharge>) -> Result<T, Er>,
) -> Vec<Observed> {
    let events = record_all_permit(&mut owner).events;
    let mut counts = Vec::with_capacity(events.len() + 1);
    for deny in (0..events.len()).map(Some).chain([None]) {
        let mut seen = 0_usize;
        let info = allocation_counter::measure(|| {
            let mut gate = |_event: CheckedTraversalCharge| {
                let at = seen;
                seen += 1;
                if Some(at) == deny {
                    Err(at)
                } else {
                    Ok(())
                }
            };
            let _ = owner(&mut gate);
        });
        counts.push(info.count_total);
    }
    let mut trace = Vec::new();
    let mut previous = counts[0];
    for (index, event) in events.iter().enumerate() {
        if counts[index] > previous {
            trace.push(Observed::Allocate);
        }
        previous = counts[index];
        trace.push(Observed::Event(*event));
    }
    if counts[events.len()] > previous {
        trace.push(Observed::Allocate);
    }
    trace
}

/// Assert FR-419's step order over the owner's real events and allocations.
///
/// The trace must hold a Capacity event and an allocation, so a trace with no
/// growth cannot pass. Write markers are not observable here, so the rule's
/// write-after-Retain-and-Work check does not apply to this trace.
pub fn assert_observed_step_order<T, Er>(
    owner: impl FnMut(&mut Gate<'_, CheckedTraversalCharge>) -> Result<T, Er>,
) {
    let trace = observed_trace(owner);
    assert!(
        trace.iter().any(|entry| matches!(
            entry,
            Observed::Event(CheckedTraversalCharge::AllocationReservation { .. })
        )) && trace.contains(&Observed::Allocate),
        "the owner under test must reserve and allocate: {trace:?}"
    );
    assert_step_order(&trace, observed_class);
}
