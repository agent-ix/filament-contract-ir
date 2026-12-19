// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Transient branded ranks in the original native CheckedNodeId order.

use super::traversal_budget::{self, CheckedNodeComparisonError, CheckedTraversalBudget};
use super::{CheckedNodeId, LeasedVec, NativeJoinLocus};
use filament_exact::NodeRankTable;
use ix_trace_rs::implements;
use std::marker::PhantomData;

/// A scalar native-order rank valid only inside its order factory's closure.
/// It is neither a node identity nor a persistent graph coordinate.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct CheckedNodeOrderRank<'order> {
    rank: usize,
    brand: PhantomData<&'order mut &'order ()>,
}

/// One preparation's immutable borrowed IDs and bounded scalar index.
/// Ranks cannot escape the factory closure or be mixed with another index.
pub struct CheckedNodeOrderIndex<'ids, 'order> {
    table: NodeRankTable<'ids, CheckedNodeId>,
    ranks: LeasedVec<usize>,
    root_ranks: LeasedVec<usize>,
    brand: PhantomData<&'order mut &'order ()>,
}

impl<'order> CheckedNodeOrderIndex<'_, 'order> {
    /// Return the rank of an original input position, or None out of range.
    #[implements("FR-038-AC-666", "FR-038-AC-669")]
    pub fn rank_at<B: CheckedTraversalBudget + ?Sized>(
        &self,
        position: usize,
        budget: &mut B,
        locus: NativeJoinLocus,
    ) -> Result<Option<CheckedNodeOrderRank<'order>>, CheckedNodeComparisonError<B::Error>> {
        let _ = locus;
        traversal_budget::poll(&*budget).map_err(CheckedNodeComparisonError::Budget)?;
        Ok(self.ranks.get(position).map(|&rank| CheckedNodeOrderRank {
            rank,
            brand: PhantomData,
        }))
    }

    /// Exact original-order lookup. A nonmember returns None; it never acquires
    /// a fabricated identity or an Unsupported result.
    #[implements("FR-038-AC-666", "FR-038-AC-669")]
    pub fn rank_of<B: CheckedTraversalBudget + ?Sized>(
        &self,
        id: &CheckedNodeId,
        budget: &mut B,
        locus: NativeJoinLocus,
    ) -> Result<Option<CheckedNodeOrderRank<'order>>, CheckedNodeComparisonError<B::Error>> {
        let _ = locus;
        traversal_budget::check_node(id, budget).map_err(CheckedNodeComparisonError::Budget)?;
        let rank = self
            .table
            .rank_probe_bounded(id, budget.bounds(), budget.storage())
            .map_err(|stop| CheckedNodeComparisonError::Budget(stop.into()))?;
        let Some(rank) = rank else {
            return Ok(None);
        };
        budget
            .bounds()
            .poll()
            .map_err(|stop| CheckedNodeComparisonError::Budget(stop.into()))?;
        Ok(self
            .root_ranks
            .binary_search(&rank)
            .ok()
            .map(|_| CheckedNodeOrderRank {
                rank,
                brand: PhantomData,
            }))
    }
}

/// Fund one native-order index from the original caller and lend its sealed
/// ranks to one preparation closure. No ranks or index can escape that scope.
/// All input identities remain borrowed; duplicates have equal scalar ranks.
///
/// A rank cannot escape the factory's fresh scope:
/// ```compile_fail
/// use filament_contract_model::*;
/// fn escape<'a, B: CheckedTraversalBudget>(
///     ids: &'a [&'a CheckedNodeId], budget: &mut B, locus: NativeJoinLocus,
/// ) -> Result<CheckedNodeOrderRank<'static>, CheckedNodeComparisonError<B::Error>> {
///     with_checked_node_order(ids, budget, locus, |index, budget| {
///         Ok(index.rank_at(0, budget, locus)?.unwrap())
///     })
/// }
/// ```
/// Nor can ranks from nested independent indexes be compared:
/// ```compile_fail
/// use filament_contract_model::*;
/// fn mix<'a, B: CheckedTraversalBudget>(
///     ids: &'a [&'a CheckedNodeId], budget: &mut B, locus: NativeJoinLocus,
/// ) -> Result<(), CheckedNodeComparisonError<B::Error>> {
///     with_checked_node_order(ids, budget, locus, |outer, budget| {
///         let x = outer.rank_at(0, budget, locus)?.unwrap();
///         with_checked_node_order(ids, budget, locus, |inner, budget| {
///             let y = inner.rank_at(0, budget, locus)?.unwrap();
///             let _ = x.cmp(&y);
///             Ok(())
///         })
///     })
/// }
/// ```
#[implements("FR-038-AC-666", "FR-038-AC-669")]
pub fn with_checked_node_order<'ids, B: CheckedTraversalBudget + ?Sized, R>(
    ids: &'ids [&'ids CheckedNodeId],
    budget: &mut B,
    locus: NativeJoinLocus,
    use_index: impl for<'order> FnOnce(
        CheckedNodeOrderIndex<'ids, 'order>,
        &mut B,
    ) -> Result<R, CheckedNodeComparisonError<B::Error>>,
) -> Result<R, CheckedNodeComparisonError<B::Error>> {
    let _ = locus;
    for id in ids {
        traversal_budget::check_node(id, budget).map_err(CheckedNodeComparisonError::Budget)?;
    }
    let table = NodeRankTable::build_bounded(
        ids.iter().copied(),
        ids.len(),
        budget.bounds(),
        budget.storage(),
    )
    .map_err(|stop| CheckedNodeComparisonError::Budget(stop.into()))?;
    let mut ranks = LeasedVec::with_capacity(budget.storage(), ids.len())
        .map_err(|stop| CheckedNodeComparisonError::Budget(stop.into()))?;
    let mut root_ranks = LeasedVec::with_capacity(budget.storage(), ids.len())
        .map_err(|stop| CheckedNodeComparisonError::Budget(stop.into()))?;
    for id in ids {
        budget
            .bounds()
            .poll()
            .map_err(|stop| CheckedNodeComparisonError::Budget(stop.into()))?;
        let rank = table
            .rank_index(id)
            .expect("input node belongs to rank table");
        ranks
            .push(rank)
            .map_err(|stop| CheckedNodeComparisonError::Budget(stop.into()))?;
        root_ranks
            .push(rank)
            .map_err(|stop| CheckedNodeComparisonError::Budget(stop.into()))?;
    }
    root_ranks.sort_by(usize::cmp);
    budget
        .bounds()
        .poll()
        .map_err(|stop| CheckedNodeComparisonError::Budget(stop.into()))?;
    use_index(
        CheckedNodeOrderIndex {
            table,
            ranks,
            root_ranks,
            brand: PhantomData,
        },
        budget,
    )
}
