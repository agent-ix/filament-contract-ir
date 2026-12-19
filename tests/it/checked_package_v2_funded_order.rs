// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Original native order, scoped scalar ranks and original caller stops.

use filament_contract_model::{
    with_checked_node_order, CheckedNativeTraversalBudget, CheckedNodeComparisonError,
    CheckedNodeId, CheckedNodeOrderRank, CheckedNodePathSegment as Segment, CheckedTraversalBudget,
    NativeJoinLocus, NativeJoinLocusSource,
};
use filament_exact::{Bounds, CancelCause, PhysicalStop, Stop, StorageBudget, StorageClass};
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

/// The caller's own error type: every stop reaches the caller wrapped in it.
#[derive(Debug, PartialEq)]
struct Original(Stop);
impl From<Stop> for Original {
    fn from(stop: Stop) -> Self {
        Self(stop)
    }
}

/// A caller budget with its own value bounds, cancellation and storage owner.
struct Ledger {
    bounds: Bounds,
    storage: StorageBudget,
}
impl Ledger {
    fn bounded(storage_bound: u64) -> Self {
        Self {
            bounds: filament_contract_model::exact_fixture::bounds(),
            storage: StorageBudget::new(StorageClass::Workspace, storage_bound),
        }
    }
    fn unlimited() -> Self {
        Self::bounded(1 << 30)
    }
}
impl CheckedTraversalBudget for Ledger {
    type Error = Original;
    fn bounds(&self) -> &Bounds {
        &self.bounds
    }
    fn storage(&self) -> &StorageBudget {
        &self.storage
    }
}

fn caller_stop<T: std::fmt::Debug>(
    result: Result<T, CheckedNodeComparisonError<Original>>,
) -> Stop {
    match result {
        Err(CheckedNodeComparisonError::Budget(Original(stop))) => stop,
        other => panic!("expected the caller's own stop, got {other:?}"),
    }
}

fn workspace_limit(stop: &Stop, bound: u64) -> bool {
    matches!(stop, Stop::Physical(PhysicalStop::WorkspaceLimit { bound: limit, .. }) if *limit == bound)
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
    let mut budget = Ledger::unlimited();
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
        let before = budget.storage.live();
        assert_eq!(ranks[0].cmp(&ranks[1]), std::cmp::Ordering::Greater);
        assert_eq!(
            budget.storage.live(),
            before,
            "rank comparison is scalar and takes no storage"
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
fn deep_original_comparison_ranks_and_releases_its_continuation_storage() {
    let (left, right) = (deep(12, "a"), deep(12, "b"));
    let ids = [&left, &right];
    let mut budget = Ledger::unlimited();
    with_checked_node_order(&ids, &mut budget, at(), |index, budget| {
        assert!(
            index.rank_at(0, budget, at())?.unwrap() < index.rank_at(1, budget, at())?.unwrap()
        );
        assert!(
            budget.storage.live() > 0,
            "the index holds its rank storage while the closure runs"
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(
        budget.storage.live(),
        0,
        "no continuation or index storage outlives the factory"
    );
}

#[test]
#[trace("FR-038-AC-666", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
fn funded_order_stops_on_every_storage_bound_below_the_need_and_on_cancellation() {
    let (left, right) = (deep(8, "a"), deep(8, "b"));
    let ids = [&right, &left];
    let mut measured = Ledger::unlimited();
    let mut expected = Vec::new();
    with_checked_node_order(&ids, &mut measured, at(), |index, budget| {
        for position in 0..ids.len() {
            expected.push(
                index.rank_at(position, budget, at())?.unwrap()
                    < index.rank_at(0, budget, at())?.unwrap(),
            );
        }
        Ok(())
    })
    .unwrap();
    let mut sufficient = None;
    for bound in 0..=(1u64 << 16) {
        let mut ledger = Ledger::bounded(bound);
        let mut published = false;
        let result = with_checked_node_order(&ids, &mut ledger, at(), |index, budget| {
            published = true;
            let mut seen = Vec::new();
            for position in 0..ids.len() {
                seen.push(
                    index.rank_at(position, budget, at())?.unwrap()
                        < index.rank_at(0, budget, at())?.unwrap(),
                );
            }
            Ok(seen)
        });
        assert_eq!(
            ledger.storage.live(),
            0,
            "nothing stays live after the call"
        );
        match result {
            Ok(seen) => {
                assert_eq!(seen, expected);
                sufficient = Some(bound);
                break;
            }
            Err(error) => {
                assert!(!published, "a stop publishes no partial index");
                let stop = caller_stop::<()>(Err(error));
                assert!(workspace_limit(&stop, bound), "{stop:?}");
            }
        }
    }
    assert!(sufficient.is_some_and(|bound| bound > 0));

    let mut cancelled = Ledger::unlimited();
    cancelled.bounds.cancel().cancel(CancelCause::Deadline);
    let mut published = false;
    let result = with_checked_node_order(&ids, &mut cancelled, at(), |_, _| {
        published = true;
        Ok(())
    });
    assert_eq!(
        caller_stop(result),
        Stop::Cancelled {
            cause: CancelCause::Deadline
        }
    );
    assert!(!published);
    assert_eq!(cancelled.storage.live(), 0);
}

#[test]
#[trace("FR-038-AC-666", "FR-038-AC-669")]
fn empty_order_and_original_native_cancel_do_not_publish_partial_indexes() {
    let mut budget = Ledger::unlimited();
    with_checked_node_order(&[], &mut budget, at(), |index, budget| {
        assert!(index.rank_at(0, budget, at())?.is_none());
        Ok(())
    })
    .unwrap();
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = StorageBudget::new(StorageClass::Workspace, 100);
    bounds.cancel().cancel(CancelCause::Requested);
    let mut original = CheckedNativeTraversalBudget::new(&bounds, &storage);
    let mut published = false;
    assert!(matches!(
        with_checked_node_order(&[], &mut original, at(), |_, _| {
            published = true;
            Ok(())
        }),
        Err(CheckedNodeComparisonError::Budget(Stop::Cancelled {
            cause: CancelCause::Requested
        }))
    ));
    assert!(!published);
    assert_eq!(storage.live(), 0);
}

#[test]
#[trace("FR-038-AC-666", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
fn empty_rank_query_observes_post_construction_cancel() {
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = StorageBudget::new(StorageClass::Workspace, 100);
    let mut original = CheckedNativeTraversalBudget::new(&bounds, &storage);
    let query = flat("unknown", Segment::Index(0));
    let result: Result<(), _> =
        with_checked_node_order(&[], &mut original, at(), |index, budget| {
            assert!(index.rank_of(&query, budget, at())?.is_none());
            bounds.cancel().cancel(CancelCause::Requested);
            let error = index.rank_of(&query, budget, at()).unwrap_err();
            assert!(matches!(
                &error,
                CheckedNodeComparisonError::Budget(Stop::Cancelled {
                    cause: CancelCause::Requested
                })
            ));
            Err(error)
        });
    assert!(matches!(
        result,
        Err(CheckedNodeComparisonError::Budget(Stop::Cancelled {
            cause: CancelCause::Requested
        }))
    ));
    assert_eq!(storage.live(), 0);
}

#[test]
#[trace("FR-038-AC-666", "FR-038-AC-669", "FR-358-AC-2", "FR-358-AC-3")]
fn empty_rank_query_stops_on_a_storage_bound_for_nested_keys_and_repeats_the_same_stop() {
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = StorageBudget::new(StorageClass::Workspace, 0);
    let mut original = CheckedNativeTraversalBudget::new(&bounds, &storage);
    let nested_query = deep(1, "unknown");
    let result: Result<(), _> =
        with_checked_node_order(&[], &mut original, at(), |index, budget| {
            let error = index.rank_of(&nested_query, budget, at()).unwrap_err();
            let CheckedNodeComparisonError::Budget(stop) = &error else {
                panic!("the original caller stop must survive");
            };
            assert!(workspace_limit(stop, 0), "{stop:?}");
            assert_eq!(storage.live(), 0);
            let again = index.rank_of(&nested_query, budget, at()).unwrap_err();
            assert!(
                matches!(again, CheckedNodeComparisonError::Budget(ref again) if again == stop)
            );
            Err(error)
        });
    assert!(matches!(result, Err(CheckedNodeComparisonError::Budget(_))));
    assert_eq!(storage.live(), 0);
}
