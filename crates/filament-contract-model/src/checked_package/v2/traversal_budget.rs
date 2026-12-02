// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Original-caller admission shared by additive typed SDK traversals.

use super::{
    NativeJoinBudget, NativeJoinCharge, NativeJoinChargeKind, NativeJoinDeniedCharge,
    NativeJoinLocus,
};
use filament_exact::{Cancel, CancelCause};
use ix_trace_rs::implements;

/// Two different ownership measures, never an allocator-capacity estimate.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CheckedTraversalFootprint {
    /// Native logical ownership units under FR-358.
    pub logical_units: u128,
    /// Owner-defined fixed overhead plus actual owned buffer LENGTH bytes.
    /// This excludes unused capacity and resident memory.
    pub owned_bytes: u128,
}

/// An original-owner operation, admitted before it is performed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedTraversalCharge {
    /// Actual inspection, traversal or copying work.
    Work {
        /// Full units of the indivisible operation.
        units: u128,
        /// Original non-owning input coordinate.
        locus: NativeJoinLocus,
    },
    /// New ownership before storing or copying the entry/payload.
    Storage {
        /// Separate native and owned-length footprints, produced by the owner.
        footprint: CheckedTraversalFootprint,
        /// Original non-owning input coordinate.
        locus: NativeJoinLocus,
    },
    /// The original allocator owner's pre-growth reservation request.
    /// These bytes are not a conversion to either ownership measure.
    AllocationReservation {
        /// Original requested bytes, including the owner's full block granularity.
        bytes: usize,
        /// Original non-owning input coordinate.
        locus: NativeJoinLocus,
    },
}

/// Original caller work/ownership/reservation admission and cancellation.
///
/// Implementations delegate to their existing meter and preserve its original
/// first error. They must not create replacement counters, estimate a finished
/// traversal, or relabel reservation capacity as retained bytes. A borrowed
/// adapter can be passed through the blanket `&mut B` implementation.
pub trait CheckedTraversalBudget {
    /// Original caller failure, returned unchanged by the SDK.
    type Error;
    /// Admit the complete owner event before its corresponding operation.
    fn charge(&mut self, event: CheckedTraversalCharge) -> Result<(), Self::Error>;
}
impl<B: CheckedTraversalBudget + ?Sized> CheckedTraversalBudget for &mut B {
    type Error = B::Error;
    fn charge(&mut self, event: CheckedTraversalCharge) -> Result<(), Self::Error> {
        (**self).charge(event)
    }
}

/// Stable native convenience-adapter failure category.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedTraversalBudgetErrorCode {
    /// Original work or logical-storage denial.
    Exhausted,
    /// Original cancellation, without an invented exhausted resource.
    Cancelled,
}

/// Exact native first denial/cancellation with cumulative paid counters.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum CheckedTraversalBudgetError {
    /// Original denied charge, excluded in full from the paid prefix.
    #[error("typed traversal exhausted {denied:?} at {locus:?}")]
    Exhausted {
        /// Original first denied charge.
        denied: NativeJoinDeniedCharge,
        /// Original configured resource bound.
        bound: u64,
        /// Original cumulative successfully paid counters.
        paid: NativeJoinCharge,
        /// Original non-owning input coordinate.
        locus: NativeJoinLocus,
    },
    /// Original strict-read storage denial on the same still-failed phase.
    #[error("typed traversal retains the original read-storage denial of {requested} bytes")]
    ReadStorageExhausted {
        /// Original whole denied request.
        requested: u128,
        /// Original configured read-storage bound.
        bound: u64,
        /// Original paid work and logical storage.
        paid: NativeJoinCharge,
        /// Original paid allocator bytes.
        read_storage_paid: u64,
        /// Original recorded input coordinate, if available.
        locus: Option<NativeJoinLocus>,
    },
    /// Original handle cancellation, never relabeled as a kernel denial.
    #[error("typed traversal cancelled: {cause:?}")]
    Cancelled {
        /// Original cause.
        cause: CancelCause,
        /// Original cumulative successfully paid counters.
        paid: NativeJoinCharge,
        /// Interrupted input coordinate.
        locus: NativeJoinLocus,
    },
}
impl CheckedTraversalBudgetError {
    /// Stable category independent of diagnostic wording.
    pub const fn code(&self) -> CheckedTraversalBudgetErrorCode {
        match self {
            Self::Exhausted { .. } | Self::ReadStorageExhausted { .. } => {
                CheckedTraversalBudgetErrorCode::Exhausted
            }
            Self::Cancelled { .. } => CheckedTraversalBudgetErrorCode::Cancelled,
        }
    }
}

/// Borrow the original native logical ledger and cancellation handle.
///
/// The native policy funds logical ownership, not `owned_bytes` or allocator
/// capacity. Reservation events still check its original failure/cancellation;
/// ownership was admitted separately before allocation. No allowance is reset.
pub struct CheckedNativeTraversalBudget<'a> {
    budget: &'a mut NativeJoinBudget,
    cancel: &'a Cancel,
}
impl<'a> CheckedNativeTraversalBudget<'a> {
    /// Borrow the existing caller ledger and Cancel.
    pub fn new(budget: &'a mut NativeJoinBudget, cancel: &'a Cancel) -> Self {
        Self { budget, cancel }
    }
    /// Original cumulative paid work and logical storage.
    pub fn consumed(&self) -> NativeJoinCharge {
        self.budget.consumed()
    }
    fn exhausted(
        &self,
        denied: NativeJoinDeniedCharge,
        at: NativeJoinLocus,
    ) -> CheckedTraversalBudgetError {
        CheckedTraversalBudgetError::Exhausted {
            denied,
            bound: match denied.kind {
                NativeJoinChargeKind::Work => self.budget.work_limit(),
                NativeJoinChargeKind::Storage => self.budget.storage_limit(),
            },
            paid: self.budget.consumed(),
            locus: self.budget.first_unpaid_locus().unwrap_or(at),
        }
    }
}
impl CheckedTraversalBudget for CheckedNativeTraversalBudget<'_> {
    type Error = CheckedTraversalBudgetError;
    #[implements("FR-038-AC-669")]
    fn charge(&mut self, event: CheckedTraversalCharge) -> Result<(), Self::Error> {
        let (kind, amount, locus) = match event {
            CheckedTraversalCharge::Work { units, locus } => {
                (NativeJoinChargeKind::Work, units, locus)
            }
            CheckedTraversalCharge::Storage { footprint, locus } => (
                NativeJoinChargeKind::Storage,
                footprint.logical_units,
                locus,
            ),
            CheckedTraversalCharge::AllocationReservation { locus, .. } => {
                (NativeJoinChargeKind::Work, 0, locus)
            }
        };
        if let Some(requested) = self.budget.first_unpaid_read_storage() {
            return Err(CheckedTraversalBudgetError::ReadStorageExhausted {
                requested,
                bound: self.budget.read_storage_limit(),
                paid: self.budget.consumed(),
                read_storage_paid: self.budget.read_storage_consumed(),
                locus: self.budget.first_unpaid_locus(),
            });
        }
        if let Some(denied) = self.budget.first_unpaid() {
            return Err(self.exhausted(denied, locus));
        }
        if self.cancel.poll() {
            return Err(CheckedTraversalBudgetError::Cancelled {
                cause: self.cancel.cause().expect("poll preserves its cause"),
                paid: self.budget.consumed(),
                locus,
            });
        }
        self.budget
            .accounted_charge(kind, amount, locus)
            .map_err(|denied| self.exhausted(denied, locus))
    }
}

#[implements("FR-038-AC-669")]
pub(super) fn work<B: CheckedTraversalBudget + ?Sized>(
    budget: &mut B,
    units: u128,
    locus: NativeJoinLocus,
) -> Result<(), B::Error> {
    budget.charge(CheckedTraversalCharge::Work { units, locus })
}
#[implements("FR-038-AC-669")]
pub(super) fn own<B: CheckedTraversalBudget + ?Sized>(
    budget: &mut B,
    logical_units: u128,
    owned_bytes: u128,
    locus: NativeJoinLocus,
) -> Result<(), B::Error> {
    budget.charge(CheckedTraversalCharge::Storage {
        footprint: CheckedTraversalFootprint {
            logical_units,
            owned_bytes,
        },
        locus,
    })
}
#[implements("FR-038-AC-669")]
pub(super) fn reserve<B: CheckedTraversalBudget + ?Sized>(
    budget: &mut B,
    bytes: usize,
    locus: NativeJoinLocus,
) -> Result<(), B::Error> {
    budget.charge(CheckedTraversalCharge::AllocationReservation { bytes, locus })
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
pub(super) fn compare_ids<B: CheckedTraversalBudget + ?Sized>(
    left: &super::CheckedNodeId,
    right: &super::CheckedNodeId,
    budget: &mut B,
    locus: NativeJoinLocus,
) -> Result<std::cmp::Ordering, CheckedNodeComparisonError<B::Error>> {
    use crate::checked_package::shared::{NodeComparisonEvent, NodeComparisonFailure};
    left.cmp_charged(right, &mut |event| match event {
        NodeComparisonEvent::Work(units) => work(budget, units, locus),
        NodeComparisonEvent::Store(bytes) => own(budget, 1, bytes as u128, locus),
        NodeComparisonEvent::Reserve(bytes) => reserve(budget, bytes, locus),
    })
    .map_err(|error| match error {
        NodeComparisonFailure::Caller(error) => CheckedNodeComparisonError::Budget(error),
        NodeComparisonFailure::Allocation { requested, source } => {
            CheckedNodeComparisonError::Allocation { requested, source }
        }
    })
}

fn comparison_failure<E>(
    error: crate::checked_package::shared::NodeComparisonFailure<E>,
) -> CheckedNodeComparisonError<E> {
    use crate::checked_package::shared::NodeComparisonFailure;
    match error {
        NodeComparisonFailure::Caller(error) => CheckedNodeComparisonError::Budget(error),
        NodeComparisonFailure::Allocation { requested, source } => {
            CheckedNodeComparisonError::Allocation { requested, source }
        }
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
    left.cmp_projected_charged(right, projections, &mut |event| match event {
        NodeComparisonEvent::Work(units) => work(budget, units, locus),
        NodeComparisonEvent::Store(bytes) => own(budget, 1, bytes as u128, locus),
        NodeComparisonEvent::Reserve(bytes) => reserve(budget, bytes, locus),
    })
    .map_err(comparison_failure)
}

/// Same retained-index, foreign-coordinate and unique wire-slot lookup rules
/// as `position_of`, with no lazy whole-sidecar allocation. Canonical queries
/// use the already-paid immutable index. A wire-slot query can use an existing
/// slot index; otherwise each inspected candidate is paid by the caller.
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
        work(budget, 1, locus).map_err(CheckedNodeComparisonError::Budget)?;
        match segment {
            CheckedNodePathSegment::Operand(_) => slots = true,
            CheckedNodePathSegment::Dependency { package: name, .. } => {
                work(
                    budget,
                    name.len() as u128 + package.name().len() as u128,
                    locus,
                )
                .map_err(CheckedNodeComparisonError::Budget)?;
                foreign = true;
            }
            _ => {}
        }
    }
    let graph = &package.wire.semantic_graph;
    if slots {
        let mut compare = |position: usize| {
            work(budget, 1, locus).map_err(CheckedNodeComparisonError::Budget)?;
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
            work(budget, 1, locus).map_err(CheckedNodeComparisonError::Budget)?;
            if let CheckedNodePathSegment::Dependency { package: name, .. } = segment {
                work(
                    budget,
                    name.len() as u128 + package.name().len() as u128,
                    locus,
                )
                .map_err(CheckedNodeComparisonError::Budget)?;
                if name.as_ref() != package.name() {
                    return Ok(None);
                }
            }
        }
        return package.node_index.find_using(|position| {
            work(budget, 1, locus).map_err(CheckedNodeComparisonError::Budget)?;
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
        work(budget, 1, locus).map_err(CheckedNodeComparisonError::Budget)?;
        compare_ids(&graph.nodes[position].node_id, id, budget, locus)
    })
}

impl super::CheckedPackageV2 {
    /// Inspect the original retained node kind under the caller's meter.
    /// Canonical, dependency and wire-slot probes preserve `node_kind` rules.
    #[implements("FR-038-AC-666", "FR-038-AC-669")]
    pub fn node_kind_with_budget<B: CheckedTraversalBudget + ?Sized>(
        &self,
        id: &super::CheckedNodeId,
        budget: &mut B,
        locus: NativeJoinLocus,
    ) -> Result<Option<super::CheckedNodeKind>, CheckedNodeComparisonError<B::Error>> {
        let position = node_position(self, id, budget, locus)?;
        work(budget, 1, locus).map_err(CheckedNodeComparisonError::Budget)?;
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
        work(budget, 1, locus).map_err(CheckedNodeComparisonError::Budget)?;
        Ok(position.and_then(|position| self.structural_key_at(position)))
    }
}

#[cfg(test)]
mod native_first_denial_tests {
    use super::*;
    use ix_trace_rs::trace;

    #[test]
    #[trace("FR-038-AC-669", "FR-358-AC-14")]
    fn original_read_storage_denial_precedes_later_cancel_and_sdk_work() {
        let mut budget = NativeJoinBudget::new(100, 100).with_read_storage_limit(8);
        let original = NativeJoinLocus {
            source: super::super::NativeJoinLocusSource::PackageRead(
                super::super::PackageReadStage::Graph,
                3,
            ),
            form: "original_read",
        };
        budget.set_active_locus(Some(original));
        assert!(!budget.charge_read_storage(9));
        let paid = budget.consumed();
        let cancel = Cancel::new();
        cancel.cancel(CancelCause::Requested);
        let later = NativeJoinLocus {
            source: super::super::NativeJoinLocusSource::Package,
            form: "later_sdk",
        };
        let mut caller = CheckedNativeTraversalBudget::new(&mut budget, &cancel);
        for event in [
            CheckedTraversalCharge::Work {
                units: 1,
                locus: later,
            },
            CheckedTraversalCharge::AllocationReservation {
                bytes: 64,
                locus: later,
            },
        ] {
            assert_eq!(
                caller.charge(event),
                Err(CheckedTraversalBudgetError::ReadStorageExhausted {
                    requested: 9,
                    bound: 8,
                    paid,
                    read_storage_paid: 0,
                    locus: Some(original)
                })
            );
        }
        assert_eq!(caller.consumed(), paid);
        assert_eq!(budget.first_unpaid(), None);
        assert_eq!(budget.first_unpaid_read_storage(), Some(9));
    }
}
