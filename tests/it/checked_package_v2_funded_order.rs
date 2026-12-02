// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Original native order, scoped scalar ranks and original caller denials.

use filament_contract_model::{
    with_checked_node_order, CheckedNativeTraversalBudget, CheckedNodeComparisonError,
    CheckedNodeId, CheckedNodeOrderRank, CheckedNodePathSegment as Segment, CheckedTraversalBudget,
    CheckedTraversalCharge, NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource,
};
use filament_exact::{Cancel, CancelCause};
use ix_trace_rs::trace;
use std::{mem::size_of, sync::Arc};

fn at() -> NativeJoinLocus {
    NativeJoinLocus {
        source: NativeJoinLocusSource::Package,
        form: "native_order_test",
    }
}
fn flat(name: &str, tail: Segment) -> CheckedNodeId {
    CheckedNodeId {
        package: "p".into(),
        path: vec![Segment::Name(name.into()), tail],
        ordinal: 0,
    }
}
fn deep(depth: usize, leaf: &str) -> CheckedNodeId {
    let mut id = flat(leaf, Segment::Index(0));
    for _ in 0..depth {
        id = CheckedNodeId {
            package: "p".into(),
            path: vec![
                Segment::Name("parent".into()),
                Segment::Node(Arc::new(id)),
                Segment::Index(7),
            ],
            ordinal: 0,
        };
    }
    id
}
#[derive(Debug)]
struct Original;
static ORIGINAL: Original = Original;
struct Ledger {
    paid: [u128; 3],
    limits: [u128; 3],
    events: Vec<CheckedTraversalCharge>,
    denied: Option<CheckedTraversalCharge>,
    deny_event: Option<usize>,
}
impl Ledger {
    fn new() -> Self {
        Self {
            paid: [0; 3],
            limits: [u128::MAX; 3],
            events: vec![],
            denied: None,
            deny_event: None,
        }
    }
}
impl CheckedTraversalBudget for Ledger {
    type Error = &'static Original;
    fn charge(&mut self, event: CheckedTraversalCharge) -> Result<(), Self::Error> {
        let units = match event {
            CheckedTraversalCharge::Work { units, locus } => {
                assert_eq!(locus, at());
                [units, 0, 0]
            }
            CheckedTraversalCharge::Storage { footprint, locus } => {
                assert_eq!(locus, at());
                [0, footprint.logical_units, footprint.owned_bytes]
            }
            CheckedTraversalCharge::AllocationReservation { locus, .. } => {
                assert_eq!(locus, at());
                [0; 3]
            }
        };
        if self.denied.is_some()
            || self.deny_event == Some(self.events.len())
            || (0..3).any(|i| units[i] > self.limits[i] - self.paid[i])
        {
            self.denied.get_or_insert(event);
            return Err(&ORIGINAL);
        }
        for (paid, units) in self.paid.iter_mut().zip(units) {
            *paid += units;
        }
        self.events.push(event);
        Ok(())
    }
}

#[test]
#[trace("FR-038-AC-666", "FR-038-AC-669")]
fn funded_native_order_is_exact_for_mixed_segments_duplicates_and_input_permutation() {
    let names = [
        flat("a", Segment::Index(9)),
        flat("a", Segment::Operand(0)),
        flat("b", Segment::Index(0)),
        flat("a", Segment::Index(2)),
        flat(
            "a",
            Segment::Dependency {
                package: "dep".into(),
                node: 7,
            },
        ),
        flat(
            "a",
            Segment::Node(Arc::new(flat("child", Segment::Index(0)))),
        ),
    ];
    let ids = [
        &names[2], &names[0], &names[1], &names[3], &names[0], &names[4], &names[5],
    ];
    let mut budget = Ledger::new();
    with_checked_node_order(&ids, &mut budget, at(), |index, budget| {
        let ranks: Vec<_> = (0..ids.len())
            .map(|position| index.rank_at(position, budget, at()).unwrap().unwrap())
            .collect();
        assert!(
            ranks[3] < ranks[1]
                && ranks[1] < ranks[2]
                && ranks[2] < ranks[5]
                && ranks[5] < ranks[6]
                && ranks[6] < ranks[0]
        );
        assert_eq!(ranks[1], ranks[4]);
        let before = budget.paid;
        assert_eq!(ranks[0].cmp(&ranks[1]), std::cmp::Ordering::Greater);
        assert_eq!(
            budget.paid, before,
            "rank comparison is scalar and creates no caller events"
        );
        assert_eq!(size_of::<CheckedNodeOrderRank<'_>>(), size_of::<usize>());
        for (position, id) in ids.iter().enumerate() {
            assert_eq!(index.rank_of(id, budget, at())?, Some(ranks[position]));
        }
        assert!(index.rank_at(ids.len(), budget, at())?.is_none());
        assert!(index
            .rank_of(&flat("not-present", Segment::Index(0)), budget, at())?
            .is_none());
        Ok(())
    })
    .unwrap();
    let reversed: Vec<_> = ids.iter().rev().copied().collect();
    with_checked_node_order(&reversed, &mut budget, at(), |index, budget| {
        let a = index.rank_of(&names[3], budget, at())?.unwrap();
        let b = index.rank_of(&names[0], budget, at())?.unwrap();
        let c = index.rank_of(&names[1], budget, at())?.unwrap();
        let d = index.rank_of(&names[2], budget, at())?.unwrap();
        let dependency = index.rank_of(&names[4], budget, at())?.unwrap();
        let nested = index.rank_of(&names[5], budget, at())?.unwrap();
        assert!(a < b && b < c && c < dependency && dependency < nested && nested < d);
        Ok(())
    })
    .unwrap();
}

#[test]
#[trace("FR-038-AC-666", "FR-038-AC-669")]
fn original_comparison_funds_frame_lengths_separately_from_growth_reservations() {
    let (left, right) = (deep(12, "a"), deep(12, "b"));
    let ids = [&left, &right];
    let mut budget = Ledger::new();
    with_checked_node_order(&ids, &mut budget, at(), |index, budget| {
        assert!(
            index.rank_at(0, budget, at())?.unwrap() < index.rank_at(1, budget, at())?.unwrap()
        );
        Ok(())
    })
    .unwrap();
    let mut requests = budget
        .events
        .iter()
        .enumerate()
        .filter_map(|(i, event)| match event {
            CheckedTraversalCharge::AllocationReservation { bytes, .. }
                if *bytes > 4 * size_of::<usize>() =>
            {
                Some((i, *bytes))
            }
            _ => None,
        });
    // Two genuine 12-level comparisons: sorting and equality/rank assignment.
    let (first, bytes) = requests.next().unwrap();
    let frame_bytes = budget.events[first + 2..]
        .iter()
        .find_map(|event| match event {
            CheckedTraversalCharge::Storage { footprint, .. } => {
                Some(footprint.owned_bytes as usize)
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(
        bytes,
        4 * frame_bytes,
        "the reserve owner requests a block, not one frame"
    );
    let frames=budget.events.iter().filter(|event|matches!(event,CheckedTraversalCharge::Storage{footprint,..} if footprint.logical_units==1 && footprint.owned_bytes==frame_bytes as u128)).count();
    assert_eq!(
        frames, 24,
        "each actual pushed continuation owns one fixed frame, not reserved capacity"
    );
    let rest: Vec<_> = requests.map(|(_, bytes)| bytes).collect();
    assert_eq!(
        rest,
        [
            8 * frame_bytes,
            16 * frame_bytes,
            4 * frame_bytes,
            8 * frame_bytes,
            16 * frame_bytes
        ]
    );
}

#[test]
#[trace("FR-038-AC-666", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
fn funded_order_exact_short_and_reservation_denials_keep_original_paid_prefix() {
    let (left, right) = (deep(8, "a"), deep(8, "b"));
    let ids = [&right, &left];
    let mut measured = Ledger::new();
    measured.paid = [5, 7, 11];
    with_checked_node_order(&ids, &mut measured, at(), |_, _| Ok(())).unwrap();
    let mut exact = Ledger::new();
    exact.paid = [5, 7, 11];
    exact.limits = measured.paid;
    with_checked_node_order(&ids, &mut exact, at(), |_, _| Ok(())).unwrap();
    assert_eq!(exact.paid, measured.paid);
    for resource in 0..3 {
        let mut short = Ledger::new();
        short.paid = [5, 7, 11];
        short.limits = measured.paid;
        short.limits[resource] -= 1;
        let mut published = false;
        let error = with_checked_node_order(&ids, &mut short, at(), |_, _| {
            published = true;
            Ok(())
        })
        .unwrap_err();
        assert!(matches!(error,CheckedNodeComparisonError::Budget(e) if std::ptr::eq(e,&ORIGINAL)));
        assert!(!published);
        assert!(short.denied.is_some());
        assert!(short.paid[resource] <= short.limits[resource]);
        assert_eq!(short.events, &measured.events[..short.events.len()]);
    }
    let denied=measured.events.iter().position(|event|matches!(event,CheckedTraversalCharge::AllocationReservation{bytes,..} if *bytes>4*size_of::<usize>())).unwrap();
    let mut budget = Ledger::new();
    budget.paid = [5, 7, 11];
    budget.deny_event = Some(denied);
    assert!(
        matches!(with_checked_node_order(&ids,&mut budget,at(),|_,_|Ok(())),Err(CheckedNodeComparisonError::Budget(e)) if std::ptr::eq(e,&ORIGINAL))
    );
    assert_eq!(budget.events, &measured.events[..denied]);
}

#[test]
#[trace("FR-038-AC-666", "FR-038-AC-669")]
fn empty_order_and_original_native_cancel_do_not_publish_partial_indexes() {
    let mut budget = Ledger::new();
    with_checked_node_order(&[], &mut budget, at(), |index, budget| {
        assert!(index.rank_at(0, budget, at())?.is_none());
        Ok(())
    })
    .unwrap();
    let cancel = Cancel::new();
    cancel.cancel(CancelCause::Requested);
    let mut native = NativeJoinBudget::new(100, 100);
    let mut original = CheckedNativeTraversalBudget::new(&mut native, &cancel);
    let mut published = false;
    assert!(matches!(
        with_checked_node_order(&[], &mut original, at(), |_, _| {
            published = true;
            Ok(())
        }),
        Err(CheckedNodeComparisonError::Budget(
            filament_contract_model::CheckedTraversalBudgetError::Cancelled {
                cause: CancelCause::Requested,
                ..
            }
        ))
    ));
    assert!(!published);
    assert_eq!(original.consumed().work, 0);
    assert_eq!(original.consumed().storage, 0);
}

#[test]
#[trace("FR-038-AC-666", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
fn empty_rank_query_observes_post_construction_cancel_and_original_paid_prefix() {
    let cancel = Cancel::new();
    let mut native = NativeJoinBudget::new(100, 100);
    let mut original = CheckedNativeTraversalBudget::new(&mut native, &cancel);
    let query = flat("unknown", Segment::Index(0));
    let result: Result<(), _> =
        with_checked_node_order(&[], &mut original, at(), |index, budget| {
            assert!(index.rank_of(&query, budget, at())?.is_none());
            let before = budget.consumed();
            cancel.cancel(CancelCause::Requested);
            let error = index.rank_of(&query, budget, at()).unwrap_err();
            assert!(matches!(
                &error,
                CheckedNodeComparisonError::Budget(
                    filament_contract_model::CheckedTraversalBudgetError::Cancelled {
                        cause: CancelCause::Requested,
                        paid,
                        locus,
                    }
                ) if *paid == before && *locus == at()
            ));
            assert_eq!(budget.consumed(), before);
            Err(error)
        });
    assert!(matches!(
        result,
        Err(CheckedNodeComparisonError::Budget(
            filament_contract_model::CheckedTraversalBudgetError::Cancelled {
                cause: CancelCause::Requested,
                ..
            }
        ))
    ));
}

#[test]
#[trace("FR-038-AC-666", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
fn empty_rank_query_charges_exhaustion_and_retains_an_earlier_original_denial() {
    use filament_contract_model::{CheckedTraversalBudgetError, NativeJoinChargeKind};

    for prior_denial in [false, true] {
        let cancel = Cancel::new();
        let mut native = NativeJoinBudget::new(100, 100);
        let mut original = CheckedNativeTraversalBudget::new(&mut native, &cancel);
        let query = flat("unknown", Segment::Index(0));
        let result: Result<(), _> = with_checked_node_order(
            &[],
            &mut original,
            at(),
            |index, budget| {
                let remaining = 100 - budget.consumed().work;
                budget
                    .charge(CheckedTraversalCharge::Work {
                        units: u128::from(remaining),
                        locus: at(),
                    })
                    .unwrap();
                let paid = budget.consumed();
                let earlier = prior_denial.then(|| {
                    budget
                        .charge(CheckedTraversalCharge::Work {
                            units: 3,
                            locus: at(),
                        })
                        .unwrap_err()
                });
                let error = index.rank_of(&query, budget, at()).unwrap_err();
                let CheckedNodeComparisonError::Budget(original_error) = &error else {
                    panic!("the original native denial must survive");
                };
                if let Some(earlier) = earlier {
                    assert_eq!(*original_error, earlier);
                }
                assert!(matches!(
                    original_error,
                    CheckedTraversalBudgetError::Exhausted {
                        denied,
                        bound: 100,
                        paid: prefix,
                        locus,
                    } if denied.kind == NativeJoinChargeKind::Work
                        && denied.amount == if prior_denial { 3 } else { 1 }
                        && *prefix == paid && *locus == at()
                ));
                assert_eq!(budget.consumed(), paid);
                let again = index.rank_of(&query, budget, at()).unwrap_err();
                assert!(
                    matches!(again, CheckedNodeComparisonError::Budget(cause) if cause == *original_error)
                );
                assert_eq!(budget.consumed(), paid);
                Err(error)
            },
        );
        assert!(matches!(result, Err(CheckedNodeComparisonError::Budget(_))));
    }
}
