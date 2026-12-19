// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Original-caller admission shared by additive typed SDK traversals.

use super::{NativeJoinBudget, NativeJoinLocus};
use filament_exact::{Bounds, Stop, StorageBudget, StorageLease};
use ix_trace_rs::implements;

/// The original caller's value bounds, cancellation handle and live storage
/// owner, borrowed by a typed traversal. Every allocation the traversal makes
/// holds a lease from `storage`; size-dependent loops poll the bounds.
/// A borrowed adapter can be passed through the blanket `&mut B` implementation.
pub trait CheckedTraversalBudget {
    /// Original caller failure, returned unchanged by the SDK.
    type Error: From<Stop>;
    /// The caller's original value bounds and cancellation handle.
    fn bounds(&self) -> &Bounds;
    /// The caller's original owner of live allocated bytes.
    fn storage(&self) -> &StorageBudget;
}
impl<B: CheckedTraversalBudget + ?Sized> CheckedTraversalBudget for &mut B {
    type Error = B::Error;
    fn bounds(&self) -> &Bounds {
        (**self).bounds()
    }
    fn storage(&self) -> &StorageBudget {
        (**self).storage()
    }
}

/// Borrow the original caller's value bounds, cancellation handle and live
/// storage owner.
pub struct CheckedNativeTraversalBudget<'a> {
    bounds: &'a Bounds,
    storage: &'a StorageBudget,
}
impl<'a> CheckedNativeTraversalBudget<'a> {
    /// Borrow the original caller's bounds and live storage owner.
    pub fn new(bounds: &'a Bounds, storage: &'a StorageBudget) -> Self {
        Self { bounds, storage }
    }
}
impl CheckedTraversalBudget for CheckedNativeTraversalBudget<'_> {
    type Error = Stop;
    fn bounds(&self) -> &Bounds {
        self.bounds
    }
    fn storage(&self) -> &StorageBudget {
        self.storage
    }
}

impl CheckedTraversalBudget for NativeJoinBudget {
    type Error = Stop;
    fn bounds(&self) -> &Bounds {
        NativeJoinBudget::bounds(self)
    }
    fn storage(&self) -> &StorageBudget {
        NativeJoinBudget::storage(self)
    }
}

/// Poll the caller's cancellation handle.
#[implements("FR-038-AC-669")]
pub(super) fn poll<B: CheckedTraversalBudget + ?Sized>(budget: &B) -> Result<(), B::Error> {
    budget.bounds().poll().map_err(Into::into)
}

#[implements("FR-038-AC-669")]
pub(super) fn reserve<B: CheckedTraversalBudget + ?Sized>(
    budget: &mut B,
    bytes: usize,
    _locus: NativeJoinLocus,
) -> Result<StorageLease, B::Error> {
    budget.bounds().poll()?;
    budget.storage().reserve(bytes as u64).map_err(Into::into)
}

pub(super) fn check_node<B: CheckedTraversalBudget + ?Sized>(
    node: &super::CheckedNodeId,
    budget: &B,
) -> Result<(), B::Error> {
    use super::{CheckedNodePathSegment, LeasedVec};
    let bounds = budget.bounds();
    let mut nested = LeasedVec::<&super::CheckedNodeId>::with_capacity(budget.storage(), 0)?;
    let mut position = 0;
    let mut current = Some(node);
    loop {
        let key = if let Some(root) = current.take() {
            root
        } else if let Some(child) = nested.get(position).copied() {
            position += 1;
            child
        } else {
            break;
        };
        super::native_join_storage::check_text_bytes(bounds, key.package.len())?;
        for segment in &key.path {
            bounds.poll()?;
            match segment {
                CheckedNodePathSegment::Name(name) => {
                    super::native_join_storage::check_text_bytes(bounds, name.len())?
                }
                CheckedNodePathSegment::Dependency { package, .. } => {
                    super::native_join_storage::check_text_bytes(bounds, package.len())?
                }
                CheckedNodePathSegment::Node(child) => {
                    let mut seen = false;
                    for held in &nested {
                        bounds.poll()?;
                        if std::ptr::eq(*held, child.as_ref()) {
                            seen = true;
                            break;
                        }
                    }
                    if !seen {
                        nested.push(child)?;
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// Stable original-order comparison failure category.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedNodeComparisonErrorCode {
    /// Original caller denial or cancellation.
    Budget,
    /// Physical continuation storage could not be allocated after admission.
    Allocation,
}

/// Preserve original caller failure separately from a physical reserve failure.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum CheckedNodeComparisonError<E> {
    /// The original caller error, unchanged.
    #[error("node comparison caller admission failed")]
    Budget(E),
    /// The original continuation owner could not reserve its admitted block.
    #[error("node comparison allocation of {requested} bytes failed")]
    Allocation {
        /// Original whole-block reservation request, not retained bytes.
        requested: usize,
        /// Original allocator failure.
        source: std::collections::TryReserveError,
    },
}
impl<E> CheckedNodeComparisonError<E> {
    /// Stable category independent of diagnostic text.
    pub const fn code(&self) -> CheckedNodeComparisonErrorCode {
        match self {
            Self::Budget(_) => CheckedNodeComparisonErrorCode::Budget,
            Self::Allocation { .. } => CheckedNodeComparisonErrorCode::Allocation,
        }
    }
}

/// Original native ID order through its single owned comparison machine.
#[implements("FR-038-AC-666", "FR-038-AC-669")]
pub fn compare_ids<B: CheckedTraversalBudget + ?Sized>(
    left: &super::CheckedNodeId,
    right: &super::CheckedNodeId,
    budget: &mut B,
    locus: NativeJoinLocus,
) -> Result<std::cmp::Ordering, CheckedNodeComparisonError<B::Error>> {
    use crate::checked_package::shared::NodeComparisonProjection::Direct;
    compare_projected(left, right, (Direct, Direct), budget, locus)
}

fn comparison_failure<E: From<Stop>>(
    error: crate::checked_package::shared::NodeComparisonFailure<E>,
) -> CheckedNodeComparisonError<E> {
    use crate::checked_package::shared::NodeComparisonFailure;
    match error {
        NodeComparisonFailure::Caller(error) => CheckedNodeComparisonError::Budget(error),
        NodeComparisonFailure::Allocation { requested, .. } => CheckedNodeComparisonError::Budget(
            Stop::Physical(filament_exact::PhysicalStop::Allocation {
                requested_bytes: requested,
            })
            .into(),
        ),
    }
}

#[implements("FR-038-AC-666", "FR-038-AC-669")]
fn compare_projected<B: CheckedTraversalBudget + ?Sized>(
    left: &super::CheckedNodeId,
    right: &super::CheckedNodeId,
    projections: (
        crate::checked_package::shared::NodeComparisonProjection<'_>,
        crate::checked_package::shared::NodeComparisonProjection<'_>,
    ),
    budget: &mut B,
    locus: NativeJoinLocus,
) -> Result<std::cmp::Ordering, CheckedNodeComparisonError<B::Error>> {
    use crate::checked_package::shared::NodeComparisonEvent;
    check_node(left, budget).map_err(CheckedNodeComparisonError::Budget)?;
    check_node(right, budget).map_err(CheckedNodeComparisonError::Budget)?;
    let mut storage = reserve(budget, 0, locus).map_err(CheckedNodeComparisonError::Budget)?;
    let mut previous = None;
    left.cmp_projected_charged(right, projections, &mut |event| {
        // The next event occurs after any preceding successful reallocation.
        // Keep both reservations live until then.
        drop(previous.take());
        match event {
            NodeComparisonEvent::Step => budget.bounds().poll().map_err(Into::into),
            NodeComparisonEvent::Reserve(bytes) => {
                let incoming = reserve(budget, bytes, locus)?;
                previous = Some(std::mem::replace(&mut storage, incoming));
                Ok(())
            }
        }
    })
    .map_err(comparison_failure)
}

/// Same retained-index, foreign-coordinate and unique wire-slot lookup rules
/// as `position_of`, with no lazy whole-sidecar allocation. Canonical queries
/// use the already-reserved immutable index. A wire-slot query can use an existing
/// slot index; otherwise each inspected candidate is reserved by the caller.
#[implements("FR-038-AC-666", "FR-038-AC-669", "FR-038-AC-670")]
pub(super) fn node_position<B: CheckedTraversalBudget + ?Sized>(
    package: &super::CheckedPackageV2,
    id: &super::CheckedNodeId,
    budget: &mut B,
    locus: NativeJoinLocus,
) -> Result<Option<usize>, CheckedNodeComparisonError<B::Error>> {
    use super::CheckedNodePathSegment;
    use crate::checked_package::shared::NodeComparisonProjection as Projection;
    let mut slots = false;
    let mut foreign = false;
    for segment in &id.path {
        poll(&*budget).map_err(CheckedNodeComparisonError::Budget)?;
        match segment {
            CheckedNodePathSegment::Operand(_) => slots = true,
            CheckedNodePathSegment::Dependency { .. } => {
                poll(&*budget).map_err(CheckedNodeComparisonError::Budget)?;
                foreign = true;
            }
            _ => {}
        }
    }
    let graph = &package.wire.semantic_graph;
    if slots {
        let mut compare = |position: usize| {
            poll(&*budget).map_err(CheckedNodeComparisonError::Budget)?;
            compare_projected(
                &graph.nodes[position].node_id,
                id,
                (
                    Projection::Slots(&graph.operand_rows[position]),
                    Projection::Direct,
                ),
                budget,
                locus,
            )
        };
        if let Some(view) = package.slot_view.get() {
            let (mut low, mut high) = (0, view.positions.len());
            while low < high {
                let mid = low + (high - low) / 2;
                if compare(view.positions[mid])?.is_lt() {
                    low = mid + 1;
                } else {
                    high = mid;
                }
            }
            let Some(&found) = view.positions.get(low) else {
                return Ok(None);
            };
            if !compare(found)?.is_eq() {
                return Ok(None);
            }
            return match view.positions.get(low + 1) {
                Some(&next) if compare(next)?.is_eq() => Ok(None),
                _ => Ok(Some(found)),
            };
        }
        let mut found = None;
        for position in 0..graph.nodes.len() {
            if compare(position)?.is_eq() {
                if found.is_some() {
                    return Ok(None);
                }
                found = Some(position);
            }
        }
        return Ok(found);
    }
    if foreign {
        for segment in &id.path {
            poll(&*budget).map_err(CheckedNodeComparisonError::Budget)?;
            if let CheckedNodePathSegment::Dependency { package: name, .. } = segment {
                poll(&*budget).map_err(CheckedNodeComparisonError::Budget)?;
                if name.as_ref() != package.name() {
                    return Ok(None);
                }
            }
        }
        return package.node_index.find_using(|position| {
            poll(&*budget).map_err(CheckedNodeComparisonError::Budget)?;
            compare_projected(
                &graph.nodes[position].node_id,
                id,
                (Projection::Direct, Projection::Foreign(package.name())),
                budget,
                locus,
            )
        });
    }
    package.node_index.find_using(|position| {
        poll(&*budget).map_err(CheckedNodeComparisonError::Budget)?;
        compare_ids(&graph.nodes[position].node_id, id, budget, locus)
    })
}

impl super::CheckedPackageV2 {
    /// Inspect the original retained node kind under the caller's read context.
    /// Canonical, dependency and wire-slot probes preserve `node_kind` rules.
    #[implements("FR-038-AC-666", "FR-038-AC-669")]
    pub fn node_kind_with_budget<B: CheckedTraversalBudget + ?Sized>(
        &self,
        id: &super::CheckedNodeId,
        budget: &mut B,
        locus: NativeJoinLocus,
    ) -> Result<Option<super::CheckedNodeKind>, CheckedNodeComparisonError<B::Error>> {
        let position = node_position(self, id, budget, locus)?;
        poll(&*budget).map_err(CheckedNodeComparisonError::Budget)?;
        Ok(position.and_then(|position| self.kinds.get(position).copied()))
    }
    /// Borrow the original retained structural key without rebuilding its ID.
    #[implements("FR-038-AC-666", "FR-038-AC-669")]
    pub fn structural_key_with_budget<B: CheckedTraversalBudget + ?Sized>(
        &self,
        id: &super::CheckedNodeId,
        budget: &mut B,
        locus: NativeJoinLocus,
    ) -> Result<Option<&super::CheckedNodeId>, CheckedNodeComparisonError<B::Error>> {
        let position = node_position(self, id, budget, locus)?;
        poll(&*budget).map_err(CheckedNodeComparisonError::Budget)?;
        Ok(position.and_then(|position| self.structural_key_at(position)))
    }
}

#[cfg(test)]
mod traversal_admission_tests {
    use super::*;
    use filament_exact::{CancelCause, PhysicalStop, StorageClass};
    use ix_trace_rs::trace;

    fn locus() -> NativeJoinLocus {
        NativeJoinLocus {
            source: super::super::NativeJoinLocusSource::Package,
            form: "sdk",
        }
    }

    #[test]
    #[trace("FR-038-AC-669", "FR-358-AC-14")]
    fn sdk_reservations_lease_the_original_owner_and_stop_unchanged() {
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(StorageClass::Workspace, 16);
        let mut caller = CheckedNativeTraversalBudget::new(&bounds, &storage);
        let lease = reserve(&mut caller, 10, locus()).expect("room");
        assert_eq!(storage.live(), 10);
        assert!(matches!(
            reserve(&mut caller, 7, locus()),
            Err(Stop::Physical(PhysicalStop::WorkspaceLimit {
                bound: 16,
                ..
            }))
        ));
        assert_eq!(storage.live(), 10);
        drop(lease);
        assert_eq!(storage.live(), 0);
        bounds.cancel().cancel(CancelCause::Requested);
        assert!(matches!(
            reserve(&mut caller, 1, locus()),
            Err(Stop::Cancelled {
                cause: CancelCause::Requested
            })
        ));
        assert_eq!(
            poll(&caller),
            Err(Stop::Cancelled {
                cause: CancelCause::Requested
            })
        );
        assert_eq!(storage.live(), 0);
    }
}
