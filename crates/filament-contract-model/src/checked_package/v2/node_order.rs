// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Transient branded ranks in the original native CheckedNodeId order.

use super::traversal_budget::{self, CheckedNodeComparisonError, CheckedTraversalBudget};
use super::{CheckedNodeId, CheckedUseLocationLocus, NativeJoinLocus};
use ix_trace_rs::implements;
use std::{cmp::Ordering, marker::PhantomData, mem::size_of};

/// A scalar native-order rank valid only inside its order factory's closure.
/// It is neither a node identity nor a persistent graph coordinate.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct CheckedNodeOrderRank<'order> {
    rank: usize,
    brand: PhantomData<&'order mut &'order ()>,
}

/// One preparation's immutable borrowed IDs and funded scalar index.
/// Ranks cannot escape the factory closure or be mixed with another index.
pub struct CheckedNodeOrderIndex<'ids, 'order> {
    ids: &'ids [&'ids CheckedNodeId],
    order: Vec<usize>,
    ranks: Vec<usize>,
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
        traversal_budget::work(budget, 1, locus).map_err(CheckedNodeComparisonError::Budget)?;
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
        traversal_budget::work(budget, 1, locus).map_err(CheckedNodeComparisonError::Budget)?;
        let (mut low, mut high) = (0, self.order.len());
        while low < high {
            traversal_budget::work(budget, 2, locus).map_err(CheckedNodeComparisonError::Budget)?;
            let mid = low + (high - low) / 2;
            let position = self.order[mid];
            match traversal_budget::compare_ids(self.ids[position], id, budget, locus)? {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => return self.rank_at(position, budget, locus),
            }
        }
        Ok(None)
    }
}

struct Sorting<'a, B: CheckedTraversalBudget + ?Sized> {
    budget: &'a mut B,
    locus: NativeJoinLocus,
}
impl<B: CheckedTraversalBudget + ?Sized> super::use_location_walk::Charge for Sorting<'_, B> {
    type Error = CheckedNodeComparisonError<B::Error>;
    #[implements("FR-038-AC-666", "FR-038-AC-669")]
    fn work(&mut self, _: CheckedUseLocationLocus, amount: u64) -> Result<(), Self::Error> {
        traversal_budget::work(self.budget, u128::from(amount), self.locus)
            .map_err(CheckedNodeComparisonError::Budget)
    }
    #[implements("FR-038-AC-666", "FR-038-AC-669")]
    fn storage(&mut self, _: CheckedUseLocationLocus, bytes: usize) -> Result<(), Self::Error> {
        traversal_budget::reserve(self.budget, bytes, self.locus)
            .map_err(CheckedNodeComparisonError::Budget)
    }
    #[implements("FR-038-AC-666", "FR-038-AC-669")]
    fn store(
        &mut self,
        _: CheckedUseLocationLocus,
        entries: usize,
        bytes: usize,
    ) -> Result<(), Self::Error> {
        traversal_budget::own(self.budget, entries as u128, bytes as u128, self.locus)
            .map_err(CheckedNodeComparisonError::Budget)
    }
    #[implements("FR-038-AC-666", "FR-038-AC-669")]
    fn clear(&mut self, _: CheckedUseLocationLocus, entries: usize) -> Result<(), Self::Error> {
        traversal_budget::work(self.budget, entries as u128, self.locus)
            .map_err(CheckedNodeComparisonError::Budget)
    }
}

#[implements("FR-038-AC-666", "FR-038-AC-669")]
fn vector<B: CheckedTraversalBudget + ?Sized>(
    len: usize,
    budget: &mut B,
    locus: NativeJoinLocus,
) -> Result<Vec<usize>, CheckedNodeComparisonError<B::Error>> {
    let bytes = len.saturating_mul(size_of::<usize>());
    traversal_budget::reserve(budget, bytes, locus).map_err(CheckedNodeComparisonError::Budget)?;
    let mut values = Vec::new();
    values
        .try_reserve_exact(len)
        .map_err(|source| CheckedNodeComparisonError::Allocation {
            requested: bytes,
            source,
        })?;
    Ok(values)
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
    // The index owns two sequence headers and its borrowed-slice descriptor;
    // scratch owns one header. Buffer LENGTH is admitted per initialized store.
    traversal_budget::own(
        budget,
        3,
        size_of::<CheckedNodeOrderIndex<'_, '_>>() as u128,
        locus,
    )
    .map_err(CheckedNodeComparisonError::Budget)?;
    traversal_budget::own(budget, 1, size_of::<Vec<usize>>() as u128, locus)
        .map_err(CheckedNodeComparisonError::Budget)?;
    let mut order = vector(ids.len(), budget, locus)?;
    let buffer = vector(ids.len(), budget, locus)?;
    for position in 0..ids.len() {
        traversal_budget::work(budget, 1, locus).map_err(CheckedNodeComparisonError::Budget)?;
        traversal_budget::own(budget, 1, size_of::<usize>() as u128, locus)
            .map_err(CheckedNodeComparisonError::Budget)?;
        order.push(position);
    }
    let order = super::use_location_walk::sort_prepared_indices(
        order,
        buffer,
        &mut Sorting { budget, locus },
        |left, right, cost| {
            traversal_budget::work(cost.budget, 2, locus)
                .map_err(CheckedNodeComparisonError::Budget)?;
            traversal_budget::compare_ids(ids[left], ids[right], cost.budget, locus)
                .map(|order| order.then_with(|| left.cmp(&right)))
        },
    )?;
    let mut ranks = vector(ids.len(), budget, locus)?;
    traversal_budget::work(budget, ids.len() as u128, locus)
        .map_err(CheckedNodeComparisonError::Budget)?;
    traversal_budget::own(
        budget,
        ids.len() as u128,
        (ids.len() as u128) * size_of::<usize>() as u128,
        locus,
    )
    .map_err(CheckedNodeComparisonError::Budget)?;
    ranks.resize(ids.len(), 0);
    let (mut previous, mut rank) = (None, 0);
    for &position in &order {
        traversal_budget::work(budget, 2, locus).map_err(CheckedNodeComparisonError::Budget)?;
        if let Some(prior) = previous {
            if traversal_budget::compare_ids(ids[prior], ids[position], budget, locus)?.is_ne() {
                rank += 1;
            }
        }
        ranks[position] = rank;
        previous = Some(position);
    }
    use_index(
        CheckedNodeOrderIndex {
            ids,
            order,
            ranks,
            brand: PhantomData,
        },
        budget,
    )
}
