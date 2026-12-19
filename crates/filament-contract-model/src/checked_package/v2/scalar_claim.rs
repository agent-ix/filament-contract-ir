//! Lossless, occurrence-bound views of admitted scalar claim rows.

use super::{
    CheckedOperationRead, CheckedPackageV2, CheckedTerm, CheckedTraversalBudget, NativeJoinLocus,
    NativeJoinLocusSource, PathConditionView, RequirementItemRow, RequirementRecord,
    ValueValidityRecord,
};
use crate::checked_package::shared::{CheckedNodeId, CheckedOccurrence};
use ix_trace_rs::implements;
use thiserror::Error;

/// The caller's exact requirement-row selection for a scalar claim read.
///
/// The index is the package's original request position. Both identity fields
/// must equal that row; neither a graph node nor an occurrence is sufficient
/// on its own to select a claim.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedScalarClaimSelection<'a> {
    /// Original zero-based position in `CheckedPackageV2::requirement_items`.
    pub request_index: usize,
    /// Expected claim identity at that position.
    pub claim: &'a CheckedNodeId,
    /// Expected claim occurrence at that position.
    pub occurrence: &'a CheckedOccurrence,
}

/// Stable first refusal from selecting one admitted scalar claim row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedScalarClaimErrorCode {
    /// The exact request position is absent.
    MissingRequest,
    /// The requested row names a different claim node.
    ClaimMismatch,
    /// The requested row names a different occurrence.
    OccurrenceMismatch,
    /// The request is not a value-validity scalar claim.
    WrongCapability,
    /// The claim has no typed value-validity record.
    MissingRecord,
    /// The retained record's application identity does not match its request row.
    RecordMismatch,
    /// The selected application is not an admitted typed application.
    InvalidApplication,
    /// The selected operation has no complete reader-admitted operation view.
    InvalidOperation,
    /// A referenced result bound is absent from this admitted package.
    MissingResultBound,
}

/// A selection refusal, or the original caller budget's exact error.
#[derive(Debug, Error, Eq, PartialEq)]
pub enum CheckedScalarClaimError<E> {
    /// First typed selection or correspondence refusal.
    #[error("scalar claim selection refused at request {request_index}: {code:?}")]
    Selection {
        /// Original request position, even when absent.
        request_index: usize,
        /// First stable refusal.
        code: CheckedScalarClaimErrorCode,
    },
    /// The original storage, value-bound or cancellation stop from the caller.
    #[error("scalar claim read was stopped by the caller's bounds")]
    Budget(E),
}

/// Read-only lossless facts for one genuinely admitted scalar claim.
///
/// This view preserves the admitted package's original typed terms and
/// identities. It does not evaluate terms, choose a profile, interpret laws,
/// or decide whether an execution backend supports the claim.
#[derive(Clone, Debug)]
pub struct CheckedScalarClaimView<'a> {
    /// Original request position and complete admitted row.
    pub request_index: usize,
    /// Original claim item (including its occurrence, kind and extent).
    pub item: &'a RequirementItemRow,
    /// Admitted scalar record with owner, application and result context.
    pub record: &'a ValueValidityRecord,
    /// Exact admitted application term, including ordered typed arguments.
    pub application: &'a CheckedTerm,
    /// Reader-admitted operation identity, ordered laws and selected facts.
    pub operation: CheckedOperationRead<'a>,
    /// Exact declared result type node on the application.
    pub application_result_type: &'a CheckedNodeId,
    /// Exact record-selected result-bound node.
    pub result_bound: &'a CheckedNodeId,
    /// Typed result-bound term, preserving mathematical integer endpoints.
    pub result_bound_term: &'a CheckedTerm,
    /// Exact optional wrapping conversion identity and occurrence.
    pub conversion: Option<(&'a CheckedNodeId, u64)>,
    /// Admitted outermost-first path-condition guards for this record.
    pub guards: PathConditionView<'a>,
    /// Exact immutable dependency and definition selections from this package.
    pub lock: &'a super::CheckedPackageLockV2,
}

impl CheckedPackageV2 {
    /// Select one scalar claim by its original request index and exact identity.
    ///
    /// Each inspection polls the supplied original caller's cancellation and
    /// value bounds before it occurs. The result borrows admitted storage, so
    /// this projection retains no allocation and cannot return a partial view.
    /// The caller's own error type carries every stop unchanged.
    #[implements("FR-380-AC-1", "FR-380-AC-2")]
    pub fn scalar_claim<'a, B>(
        &'a self,
        selection: CheckedScalarClaimSelection<'_>,
        budget: &mut B,
    ) -> Result<CheckedScalarClaimView<'a>, CheckedScalarClaimError<B::Error>>
    where
        B: CheckedTraversalBudget,
    {
        let fail = |code| CheckedScalarClaimError::Selection {
            request_index: selection.request_index,
            code,
        };
        let locus = NativeJoinLocus {
            source: NativeJoinLocusSource::ReachedRow(selection.request_index),
            form: "scalar_claim_selection",
        };
        budget
            .bounds()
            .poll()
            .map_err(|stop| CheckedScalarClaimError::Budget(stop.into()))?;
        let item = self
            .requirement_items()
            .get(selection.request_index)
            .ok_or_else(|| fail(CheckedScalarClaimErrorCode::MissingRequest))?;
        let comparison_error = |error| match error {
            super::traversal_budget::CheckedNodeComparisonError::Budget(error) => {
                CheckedScalarClaimError::Budget(error)
            }
            super::traversal_budget::CheckedNodeComparisonError::Allocation {
                requested, ..
            } => CheckedScalarClaimError::Budget(
                filament_exact::Stop::Physical(filament_exact::PhysicalStop::Allocation {
                    requested_bytes: requested,
                })
                .into(),
            ),
        };
        if super::traversal_budget::compare_ids(&item.claim, selection.claim, budget, locus)
            .map_err(comparison_error)?
            .is_ne()
        {
            return Err(fail(CheckedScalarClaimErrorCode::ClaimMismatch));
        }
        if &item.occurrence != selection.occurrence {
            return Err(fail(CheckedScalarClaimErrorCode::OccurrenceMismatch));
        }
        if item.kind != super::CapabilityKind::ValueValidity {
            return Err(fail(CheckedScalarClaimErrorCode::WrongCapability));
        }
        let record = match item.record.as_ref() {
            Some(RequirementRecord::ValueValidity(record)) => record,
            Some(RequirementRecord::OperationContract(_)) => {
                return Err(fail(CheckedScalarClaimErrorCode::WrongCapability));
            }
            None => return Err(fail(CheckedScalarClaimErrorCode::MissingRecord)),
        };
        if super::traversal_budget::compare_ids(&record.application, &item.claim, budget, locus)
            .map_err(comparison_error)?
            .is_ne()
        {
            return Err(fail(CheckedScalarClaimErrorCode::RecordMismatch));
        }
        let application =
            super::traversal_budget::node_position(self, &record.application, budget, locus)
                .map_err(comparison_error)?
                .and_then(|position| self.term_at(position))
                .ok_or_else(|| fail(CheckedScalarClaimErrorCode::InvalidApplication))?;
        let (operation, result_type) = match application {
            CheckedTerm::Application {
                operation,
                result_type,
                ..
            } => (operation, result_type),
            _ => return Err(fail(CheckedScalarClaimErrorCode::InvalidApplication)),
        };
        let operation = operation
            .read()
            .map_err(|_| fail(CheckedScalarClaimErrorCode::InvalidOperation))?;
        let result_bound_term =
            super::traversal_budget::node_position(self, &record.result_bound, budget, locus)
                .map_err(comparison_error)?
                .and_then(|position| self.term_at(position))
                .ok_or_else(|| fail(CheckedScalarClaimErrorCode::MissingResultBound))?;
        budget
            .bounds()
            .poll()
            .map_err(|stop| CheckedScalarClaimError::Budget(stop.into()))?;
        Ok(CheckedScalarClaimView {
            request_index: selection.request_index,
            item,
            record,
            application,
            operation,
            application_result_type: result_type,
            result_bound: &record.result_bound,
            result_bound_term,
            conversion: record
                .conversion
                .as_ref()
                .map(|(node, occurrence)| (node, *occurrence)),
            guards: self.path_condition(record),
            lock: self.lock(),
        })
    }
}
