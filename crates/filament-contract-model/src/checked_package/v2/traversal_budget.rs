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
            Self::Exhausted { .. } => CheckedTraversalBudgetErrorCode::Exhausted,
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
