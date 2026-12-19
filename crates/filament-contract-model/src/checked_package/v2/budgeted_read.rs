// SPDX-License-Identifier: AGPL-3.0-or-later
//! The budget-charged strict V2 read: its entries, outcomes and the package
//! envelope's read and canonical comparison under the caller's budget.
//!
//! Implements: FR-038 "Budget-charged strict read", FR-358.

use super::checked_json::NoncanonicalValue;
use super::native_join_budget::{NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource};
use super::{
    CatalogReadError, CheckedPackageEvidence, CheckedPackageV2, CheckedPackageV2ReadResult,
    PackageReadStage, ValidationFailure,
};
use crate::checked_package::common::{
    exceeds, refuse_bytes_exceeded, Step, Trail, JSON_NESTING_LIMIT,
};
use crate::checked_package::shared::{
    CheckedPackageIncomplete, CheckedPackageLimit, CheckedPackageReadLimits, CheckedPackageRefusal,
    CheckedPackageRefusalCode, JsonPointer,
};
use filament_canonical::{Document, ReadError, Reservation, ReservationDenied};
use ix_trace_rs::{implements, trace};

/// Inputs to the test-only strict read against a pre-read catalog result.
#[cfg(test)]
pub(super) struct ReadWithBudgetAgainst<'a> {
    pub(super) catalog:
        &'static Result<super::operation_catalog::OperationCatalog, CatalogReadError>,
    pub(super) bytes: &'a [u8],
    pub(super) limits: CheckedPackageReadLimits,
    pub(super) evidence: &'a CheckedPackageEvidence,
    pub(super) budget: &'a mut NativeJoinBudget,
}

struct AdmitWithCatalogArgs<'a> {
    catalog: super::operation_catalog::CatalogRef,
    bytes: &'a [u8],
    limits: CheckedPackageReadLimits,
    evidence: &'a CheckedPackageEvidence,
    budget: &'a mut NativeJoinBudget,
    work_before: super::NativeJoinCharge,
    storage_before: u64,
    opaque_law_definitions: bool,
    allow_unselected_law_definitions: bool,
}

/// The budget counter a strict read ran out of.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PackageReadResource {
    /// Validation work units.
    Work,
    /// Bytes of heap requested by the read.
    ReadStorage,
}

/// A charge the budget could not admit: its resource and full attempted amount.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PackageReadDeniedCharge {
    /// The resource that ran out.
    pub resource: PackageReadResource,
    /// The full amount that was attempted.
    pub amount: u128,
}

/// A budgeted read that stopped at its first unpaid charge, with the owned
/// diagnostic affordable.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedPackageBudgetIncomplete {
    /// The first unpaid charge.
    pub denied: PackageReadDeniedCharge,
    /// The budget's configured limit for the denied resource.
    pub limit: u64,
    /// Cumulative admitted consumption of the resource plus the denied amount.
    pub consumed: u64,
    /// The RFC 6901 pointer of the value whose charge failed, when a package
    /// value was being decoded or validated.
    pub path: Option<JsonPointer>,
}

/// The fixed-size class of the outcome a read was building when its budget ran
/// out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedPackagePendingOutcome {
    /// A refusal with this code.
    Refused(CheckedPackageRefusalCode),
    /// A structural `incomplete` of this kind.
    Incomplete(CheckedPackageLimit),
}

/// A budgeted read whose budget could not pay for the diagnostic of its own
/// outcome. It owns no pointer, locus list or string.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CheckedPackageReadExhausted {
    /// The original first unpaid charge.
    pub denied: PackageReadDeniedCharge,
    /// The configured limit of the denied resource, including zero.
    pub configured_bound: u64,
    /// Where the denied charge was made.
    pub locus: NativeJoinLocus,
    /// The outcome being built, if any.
    pub pending: Option<CheckedPackagePendingOutcome>,
}

/// The closed result of a budgeted strict V2 read.
// The inline typed refusal makes this larger than its other cases; boxing it
// would change the unbudgeted result's shape this one mirrors.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckedPackageV2BudgetedReadResult {
    /// A complete V2 package is safe for lowering.
    Admitted(Box<CheckedPackageV2>),
    /// The input is invalid for V2.
    Refused(CheckedPackageRefusal),
    /// The input exceeded a structural cap or the byte limit.
    Incomplete(CheckedPackageIncomplete),
    /// The budget ran out; the diagnostic was affordable.
    BudgetIncomplete(CheckedPackageBudgetIncomplete),
    /// The budget ran out and could not pay for the diagnostic.
    Exhausted(CheckedPackageReadExhausted),
    /// The reader's operation catalog is unreadable; no input was judged.
    CatalogUnavailable(CatalogReadError),
    /// The host refused an allocation the budget had admitted; the input
    /// was not judged.
    HostAllocationFailed(CheckedPackageHostAllocationFailed),
    /// Bounded execution stopped without deciding validity.
    Stopped(filament_exact::Stop),
}

/// The closed result of dispatching bytes through the budgeted read.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckedPackageBudgetedDispatchResult {
    /// A `filament.checked-package/v2` package admitted by the V2 reader.
    AdmittedV2(Box<CheckedPackageV2>),
    /// The input is invalid for its selected version, or selects none.
    Refused(CheckedPackageRefusal),
    /// The input exceeded a structural cap or the byte limit.
    Incomplete(CheckedPackageIncomplete),
    /// The budget ran out; the diagnostic was affordable.
    BudgetIncomplete(CheckedPackageBudgetIncomplete),
    /// The budget ran out and could not pay for the diagnostic.
    Exhausted(CheckedPackageReadExhausted),
    /// The reader's operation catalog is unreadable; no input was judged.
    CatalogUnavailable(CatalogReadError),
    /// The host refused an allocation the budget had admitted; the input
    /// was not judged.
    HostAllocationFailed(CheckedPackageHostAllocationFailed),
    /// Bounded execution stopped without deciding validity.
    Stopped(filament_exact::Stop),
}

/// A budget denial inside the read, before its outcome is built.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::checked_package) struct BudgetStop {
    pub(in crate::checked_package) resource: PackageReadResource,
    pub(in crate::checked_package) amount: u128,
    /// The pointer of the value whose charge failed, when there is one.
    pub(in crate::checked_package) path: Option<JsonPointer>,
}

impl BudgetStop {
    /// The structural `incomplete` a reader that holds no caller budget (the
    /// FR-035 contract-package reader, lowering) reports for this stop. Those
    /// readers meter against their own `work` limit and never build one, so
    /// this only keeps their matches over the read outcomes closed.
    pub(in crate::checked_package) fn without_budget(self) -> CheckedPackageIncomplete {
        CheckedPackageIncomplete {
            limit_kind: CheckedPackageLimit::Work,
            limit: 0,
            consumed: u64::try_from(self.amount).unwrap_or(u64::MAX),
            path: self.path,
        }
    }
}

/// The locus form of an owned refusal or `incomplete` diagnostic.
const DIAGNOSTIC_FORM: &str = "diagnostic";

impl CheckedPackageV2 {
    /// Reads one canonical V2 value under the caller's budget.
    ///
    /// This is the one read implementation: every work step and every heap
    /// request is charged to `budget` before it is made, and `limits.work` is
    /// not consulted. A refused, incomplete or exhausted read keeps its
    /// admitted charges in the budget's cumulative consumption.
    #[trace("FR-038-AC-495", "FR-038-AC-496")]
    pub fn read_with_budget(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
        budget: &mut NativeJoinBudget,
    ) -> CheckedPackageV2BudgetedReadResult {
        Self::read_with_budget_mode(bytes, limits, evidence, budget, false, false)
    }

    /// Reads with law definitions treated as opaque values joined only to lock rows.
    pub fn read_structural_with_budget(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
        budget: &mut NativeJoinBudget,
    ) -> CheckedPackageV2BudgetedReadResult {
        Self::read_with_budget_mode(bytes, limits, evidence, budget, true, false)
    }

    /// Reads the catalog-only structural fallback under the caller's budget.
    /// The result is used only to classify an operation-law refusal and is
    /// never returned as admitted by the catalog-bound dispatcher.
    pub(in crate::checked_package) fn read_catalog_bound_structural_with_budget(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
        budget: &mut NativeJoinBudget,
    ) -> CheckedPackageV2BudgetedReadResult {
        Self::read_with_budget_mode(bytes, limits, evidence, budget, true, true)
    }

    fn read_with_budget_mode(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
        budget: &mut NativeJoinBudget,
        opaque_law_definitions: bool,
        allow_unselected_law_definitions: bool,
    ) -> CheckedPackageV2BudgetedReadResult {
        budget.begin_read_storage();
        let work_before = budget.consumed();
        let storage_before = budget.read_storage_mark();
        budget.resume();
        if let Err(stop) = budget.bounds().poll() {
            budget.abort();
            return CheckedPackageV2BudgetedReadResult::Stopped(stop);
        }
        if exceeds(bytes.len(), limits.bytes) {
            budget.abort();
            let outcome =
                budgeted_outcome(refuse_bytes_exceeded(limits.bytes, bytes.len()), budget);
            return Self::finish_storage(outcome, budget);
        }
        let catalog = match super::operation_catalog::read_catalog_budgeted(budget) {
            Ok(catalog) => catalog,
            Err(super::operation_catalog_index::CatalogStop::Unavailable(error)) => {
                budget.abort();
                budget.begin_read_storage();
                return CheckedPackageV2BudgetedReadResult::CatalogUnavailable(error);
            }
            Err(super::operation_catalog_index::CatalogStop::Budget(stop)) => {
                budget.abort();
                let outcome = budgeted_outcome(stop, budget);
                return Self::finish_storage(outcome, budget);
            }
        };
        let outcome = Self::admit_with_catalog(AdmitWithCatalogArgs {
            catalog,
            bytes,
            limits,
            evidence,
            budget,
            work_before,
            storage_before,
            opaque_law_definitions,
            allow_unselected_law_definitions,
        });
        Self::finish_storage(outcome, budget)
    }

    fn finish_storage(
        outcome: CheckedPackageV2BudgetedReadResult,
        budget: &mut NativeJoinBudget,
    ) -> CheckedPackageV2BudgetedReadResult {
        let outcome = if let Some(stop) = budget.read_stop() {
            CheckedPackageV2BudgetedReadResult::Stopped(stop.clone())
        } else {
            outcome
        };
        let retained = match outcome {
            CheckedPackageV2BudgetedReadResult::Admitted(package) => {
                package.retain_read_storage(budget.take_read_storage());
                Ok(CheckedPackageV2BudgetedReadResult::Admitted(package))
            }
            CheckedPackageV2BudgetedReadResult::Refused(mut refusal) => {
                let data = refusal.building_mut();
                data.loci.iter_mut().filter_map(|location| location.path.as_mut())
                    .chain(data.document_pointer.as_mut())
                    .try_for_each(|pointer| Self::retain_pointer(pointer, budget))
                    .and_then(|()| {
                        let shared = refusal.shared_bytes(budget.bounds(), budget.storage())?;
                        let bytes = refusal.owned_bytes().saturating_add(shared);
                        let lease = Self::retain_diagnostic_bytes(bytes, budget)?;
                        refusal.retain_storage(lease, budget.bounds(), budget.storage())
                    })
                    .map(CheckedPackageV2BudgetedReadResult::Refused)
            }
            CheckedPackageV2BudgetedReadResult::Incomplete(mut incomplete) => {
                incomplete.path.as_mut().map_or(Ok(()), |pointer| Self::retain_pointer(pointer, budget))
                    .map(|()| CheckedPackageV2BudgetedReadResult::Incomplete(incomplete))
            }
            CheckedPackageV2BudgetedReadResult::BudgetIncomplete(mut incomplete) => {
                incomplete.path.as_mut().map_or(Ok(()), |pointer| Self::retain_pointer(pointer, budget))
                    .map(|()| CheckedPackageV2BudgetedReadResult::BudgetIncomplete(incomplete))
            }
            _ => Ok(outcome),
        };
        budget.begin_read_storage();
        retained.unwrap_or_else(CheckedPackageV2BudgetedReadResult::Stopped)
    }

    fn retain_pointer(pointer: &mut JsonPointer, budget: &mut NativeJoinBudget) -> Result<(), filament_exact::Stop> {
        let lease = Self::retain_diagnostic_bytes(pointer.unowned_bytes(), budget)?;
        pointer.retain_storage(lease, budget.bounds(), budget.storage())
    }

    fn retain_diagnostic_bytes(bytes: u64, budget: &mut NativeJoinBudget) -> Result<filament_exact::StorageLease, filament_exact::Stop> {
        let already_admitted = bytes.min(budget.read_allocation_mark());
        let mut lease = budget.take_read_allocation(already_admitted);
        if bytes > already_admitted {
            lease.resize(bytes)?;
        }
        Ok(lease)
    }

    /// [`Self::read_with_budget`] against the given result of reading the
    /// operation catalog: an unreadable catalog returns before any charge.
    #[cfg(test)]
    pub(super) fn read_with_budget_against(
        args: ReadWithBudgetAgainst<'_>,
    ) -> CheckedPackageV2BudgetedReadResult {
        let ReadWithBudgetAgainst {
            catalog,
            bytes,
            limits,
            evidence,
            budget,
        } = args;
        let catalog = match super::operation_catalog::available(catalog) {
            Ok(catalog) => catalog,
            Err(error) => return CheckedPackageV2BudgetedReadResult::CatalogUnavailable(error),
        };
        budget.begin_read_storage();
        let work_before = budget.consumed();
        let storage_before = budget.read_storage_mark();
        budget.resume();
        let outcome = Self::admit_with_catalog(AdmitWithCatalogArgs {
            catalog,
            bytes,
            limits,
            evidence,
            budget,
            work_before,
            storage_before,
            opaque_law_definitions: false,
            allow_unselected_law_definitions: false,
        });
        Self::finish_storage(outcome, budget)
    }

    #[implements("FR-038-AC-496")]
    fn admit_with_catalog(args: AdmitWithCatalogArgs<'_>) -> CheckedPackageV2BudgetedReadResult {
        let AdmitWithCatalogArgs {
            catalog,
            bytes,
            limits,
            evidence,
            budget,
            work_before,
            storage_before,
            opaque_law_definitions,
            allow_unselected_law_definitions,
        } = args;
        let document = match read_envelope(bytes, limits, budget) {
            Ok(document) => document,
            Err(EnvelopeStop::Failure(stop)) => {
                budget.abort();
                return budgeted_outcome(stop, budget);
            }
            // The host's failure is the outcome as it is: no diagnostic is
            // built and nothing more is charged.
            Err(EnvelopeStop::HostAllocation(failure)) => {
                budget.abort();
                return CheckedPackageV2BudgetedReadResult::HostAllocationFailed(failure);
            }
        };
        match Self::admit_document(
            catalog,
            document,
            limits,
            evidence,
            budget,
            opaque_law_definitions,
            allow_unselected_law_definitions,
        ) {
            Ok(package) => {
                budget.finish_read(work_before, storage_before);
                CheckedPackageV2BudgetedReadResult::Admitted(package)
            }
            Err(stop) => {
                budget.abort();
                budgeted_outcome(stop, budget)
            }
        }
    }

    /// Charge and construct the strict reader's result in one step.
    #[implements("FR-358-AC-12", "FR-378-AC-4")]
    pub(super) fn box_result(
        self,
        budget: &mut NativeJoinBudget,
    ) -> Result<Box<Self>, ValidationFailure> {
        let site = super::read_charge::Site::new(PackageReadStage::Retained, 0, "result");
        let bytes = std::alloc::Layout::new::<CheckedPackageV2>()
            .pad_to_align()
            .size();
        super::read_charge::charge(budget, site, bytes as u128)?;
        Ok(Box::new(self))
    }

    /// Reads one canonical V2 value without exposing a partial package.
    ///
    /// Equivalent to [`Self::read_with_budget`] under a budget whose work
    /// limit is `limits.work` and whose read storage is unbounded.
    pub fn read(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
    ) -> CheckedPackageV2ReadResult {
        let mut budget = NativeJoinBudget::for_reader(limits);
        let outcome = Self::read_with_budget(bytes, limits, evidence, &mut budget);
        Self::unbudgeted_result(outcome, limits, &budget)
    }

    /// Reads a structurally consistent V2 package while retaining opaque law
    /// definition pairs. Each value role's law must still match a lock row.
    pub fn read_structural(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
    ) -> CheckedPackageV2ReadResult {
        let mut budget = NativeJoinBudget::for_reader(limits);
        let outcome = Self::read_structural_with_budget(bytes, limits, evidence, &mut budget);
        Self::unbudgeted_result(outcome, limits, &budget)
    }

    /// [`Self::read`] against the given result of reading the operation
    /// catalog.
    #[cfg(test)]
    pub(super) fn read_against(
        catalog: &'static Result<super::operation_catalog::OperationCatalog, CatalogReadError>,
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
    ) -> CheckedPackageV2ReadResult {
        let mut budget = NativeJoinBudget::for_reader(limits);
        let outcome = Self::read_with_budget_against(ReadWithBudgetAgainst {
            catalog,
            bytes,
            limits,
            evidence,
            budget: &mut budget,
        });
        Self::unbudgeted_result(outcome, limits, &budget)
    }

    fn unbudgeted_result(
        outcome: CheckedPackageV2BudgetedReadResult,
        limits: CheckedPackageReadLimits,
        budget: &NativeJoinBudget,
    ) -> CheckedPackageV2ReadResult {
        match outcome {
            CheckedPackageV2BudgetedReadResult::Admitted(package) => {
                CheckedPackageV2ReadResult::Admitted(package)
            }
            CheckedPackageV2BudgetedReadResult::Refused(refusal) => {
                CheckedPackageV2ReadResult::Refused(refusal)
            }
            CheckedPackageV2BudgetedReadResult::Incomplete(incomplete) => {
                CheckedPackageV2ReadResult::Incomplete(incomplete)
            }
            CheckedPackageV2BudgetedReadResult::CatalogUnavailable(error) => {
                CheckedPackageV2ReadResult::CatalogUnavailable(error)
            }
            CheckedPackageV2BudgetedReadResult::BudgetIncomplete(incomplete) => {
                match incomplete.denied.resource {
                    PackageReadResource::Work => {
                        CheckedPackageV2ReadResult::Incomplete(CheckedPackageIncomplete {
                            limit_kind: CheckedPackageLimit::Work,
                            limit: limits.work,
                            consumed: incomplete.consumed,
                            path: incomplete.path,
                        })
                    }
                    PackageReadResource::ReadStorage => {
                        CheckedPackageV2ReadResult::Stopped(filament_exact::Stop::Physical(
                            filament_exact::PhysicalStop::WorkspaceLimit {
                                class: filament_exact::StorageClass::Workspace,
                                bound: incomplete.limit,
                                requested: filament_exact::Needed::Exact(incomplete.consumed),
                            },
                        ))
                    }
                }
            }
            CheckedPackageV2BudgetedReadResult::Exhausted(exhausted) => {
                match exhausted.denied.resource {
                    PackageReadResource::Work => {
                        CheckedPackageV2ReadResult::Incomplete(CheckedPackageIncomplete {
                            limit_kind: CheckedPackageLimit::Work,
                            limit: limits.work,
                            consumed: budget.consumed().work.saturating_add(
                                u64::try_from(exhausted.denied.amount).unwrap_or(u64::MAX),
                            ),
                            path: None,
                        })
                    }
                    PackageReadResource::ReadStorage => {
                        CheckedPackageV2ReadResult::Stopped(filament_exact::Stop::Physical(
                            filament_exact::PhysicalStop::WorkspaceLimit {
                                class: filament_exact::StorageClass::Workspace,
                                bound: exhausted.configured_bound,
                                requested: filament_exact::Needed::from_size(
                                    u128::from(budget.read_storage_consumed())
                                        .saturating_add(exhausted.denied.amount),
                                ),
                            },
                        ))
                    }
                }
            }
            CheckedPackageV2BudgetedReadResult::HostAllocationFailed(failure) => {
                CheckedPackageV2ReadResult::HostAllocationFailed(failure)
            }
            CheckedPackageV2BudgetedReadResult::Stopped(stop) => {
                CheckedPackageV2ReadResult::Stopped(stop)
            }
        }
    }
}

/// Builds the budgeted outcome of a stopped read, charging an owned
/// diagnostic first. A host allocation failure carries no diagnostic.
#[implements("FR-358-AC-12")]
fn budgeted_outcome(
    stop: ValidationFailure,
    budget: &mut NativeJoinBudget,
) -> CheckedPackageV2BudgetedReadResult {
    if let Some(stop) = budget.read_stop() {
        return CheckedPackageV2BudgetedReadResult::Stopped(stop.clone());
    }
    match stop {
        ValidationFailure::Refused(refusal) => {
            // A stage that built the refusal paid its diagnostic first.
            let pending = CheckedPackagePendingOutcome::Refused(refusal.code);
            if budget.take_paid() == Some(pending) {
                return CheckedPackageV2BudgetedReadResult::Refused(*refusal);
            }
            let bytes = refusal
                .loci
                .iter()
                .filter_map(|location| location.path.as_ref())
                .chain(refusal.document_pointer.as_ref())
                .map(|pointer| pointer.as_str().len() as u128)
                .sum();
            match charge_outcome_diagnostic(
                bytes,
                CheckedPackagePendingOutcome::Refused(refusal.code),
                budget,
            ) {
                None => CheckedPackageV2BudgetedReadResult::Refused(*refusal),
                Some(exhausted) => exhausted,
            }
        }
        ValidationFailure::Incomplete(incomplete) => {
            let pending = CheckedPackagePendingOutcome::Incomplete(incomplete.limit_kind);
            if budget.take_paid() == Some(pending) {
                return CheckedPackageV2BudgetedReadResult::Incomplete(incomplete);
            }
            let bytes = incomplete
                .path
                .as_ref()
                .map_or(0, |pointer| pointer.as_str().len() as u128);
            match charge_outcome_diagnostic(
                bytes,
                CheckedPackagePendingOutcome::Incomplete(incomplete.limit_kind),
                budget,
            ) {
                None => CheckedPackageV2BudgetedReadResult::Incomplete(incomplete),
                Some(exhausted) => exhausted,
            }
        }
        ValidationFailure::Budget(stop) => budget_denial(stop, budget),
        ValidationFailure::HostAllocation(failure) => {
            CheckedPackageV2BudgetedReadResult::HostAllocationFailed(failure)
        }
        ValidationFailure::Stopped(stop) => CheckedPackageV2BudgetedReadResult::Stopped(stop),
    }
}

/// Charges the owned diagnostic of a refusal or `incomplete` outcome before it
/// is returned; `Some` is the `Exhausted` outcome when the budget cannot pay.
fn charge_outcome_diagnostic(
    bytes: u128,
    pending: CheckedPackagePendingOutcome,
    budget: &mut NativeJoinBudget,
) -> Option<CheckedPackageV2BudgetedReadResult> {
    // The diagnostic is charged at the stage the read stopped in.
    let source = match budget.active_locus() {
        Some(NativeJoinLocus {
            source: source @ NativeJoinLocusSource::PackageRead(..),
            ..
        }) => source,
        _ => NativeJoinLocusSource::PackageRead(PackageReadStage::WireDecode, 0),
    };
    let locus = NativeJoinLocus {
        source,
        form: DIAGNOSTIC_FORM,
    };
    budget.set_active_locus(Some(locus));
    let paid = budget.charge_read_storage(bytes);
    budget.set_active_locus(None);
    if paid {
        return None;
    }
    Some(CheckedPackageV2BudgetedReadResult::Exhausted(
        CheckedPackageReadExhausted {
            denied: PackageReadDeniedCharge {
                resource: PackageReadResource::ReadStorage,
                amount: bytes,
            },
            configured_bound: budget.read_storage_limit(),
            locus: budget.first_unpaid_locus().unwrap_or(locus),
            pending: Some(pending),
        },
    ))
}

fn budget_denial(
    stop: BudgetStop,
    budget: &mut NativeJoinBudget,
) -> CheckedPackageV2BudgetedReadResult {
    let denied = PackageReadDeniedCharge {
        resource: stop.resource,
        amount: stop.amount,
    };
    let (limit, consumed) = match stop.resource {
        PackageReadResource::Work => (budget.work_limit(), budget.consumed().work),
        PackageReadResource::ReadStorage => {
            (budget.read_storage_limit(), budget.read_storage_consumed())
        }
    };
    let original_locus = budget.first_unpaid_locus();
    // A pointer a stage paid for before building it is already charged; a
    // diagnostic its stage could not pay for makes this outcome `exhausted`.
    let pending = budget.take_pending();
    let diagnostic_bytes = match (pending, budget.take_prepaid_diagnostic()) {
        (Some(_), _) | (None, Some(false)) => u128::MAX,
        (None, Some(true)) => 0,
        (None, None) => stop
            .path
            .as_ref()
            .map_or(0, |path| path.as_str().len() as u128),
    };
    if let Some(locus) = original_locus {
        budget.set_active_locus(Some(NativeJoinLocus {
            source: locus.source,
            form: DIAGNOSTIC_FORM,
        }));
    }
    let affordable = budget.charge_read_storage(diagnostic_bytes);
    budget.set_active_locus(None);
    match (affordable, original_locus) {
        (true, _) => {
            let consumed =
                u64::try_from(u128::from(consumed).saturating_add(stop.amount)).unwrap_or(u64::MAX);
            CheckedPackageV2BudgetedReadResult::BudgetIncomplete(CheckedPackageBudgetIncomplete {
                denied,
                limit,
                consumed,
                path: stop.path,
            })
        }
        (false, Some(locus)) => {
            CheckedPackageV2BudgetedReadResult::Exhausted(CheckedPackageReadExhausted {
                denied,
                configured_bound: limit,
                locus,
                pending,
            })
        }
        // A budget denial always records its locus; with none recorded the
        // denial still reports its fixed-size facts at the package level.
        (false, None) => {
            CheckedPackageV2BudgetedReadResult::Exhausted(CheckedPackageReadExhausted {
                denied,
                configured_bound: limit,
                locus: NativeJoinLocus {
                    source: NativeJoinLocusSource::Package,
                    form: DIAGNOSTIC_FORM,
                },
                pending,
            })
        }
    }
}

/// The shared reader's and writer's reservation: charges read storage on the
/// caller's budget at its active locus.
pub(super) struct ReadStorageReservation<'b>(pub(super) &'b mut NativeJoinBudget);

impl Reservation for ReadStorageReservation<'_> {
    fn reserve(&mut self, bytes: usize) -> Result<(), ReservationDenied> {
        if self.0.charge_read_storage(bytes as u128) {
            Ok(())
        } else {
            Err(ReservationDenied)
        }
    }

    fn request(
        &mut self,
        request: filament_canonical::ReservationRequest,
    ) -> Result<(), ReservationDenied> {
        match request {
            filament_canonical::ReservationRequest::Capacity { bytes } => self.reserve(bytes),
            _ if self.0.poll_read() => Ok(()),
            _ => Err(ReservationDenied),
        }
    }
}

/// The denial the budget just recorded, as the stop that ends the read.
pub(in crate::checked_package) fn denial(budget: &NativeJoinBudget) -> ValidationFailure {
    if let Some(stop) = budget.read_stop() {
        return ValidationFailure::Stopped(stop.clone());
    }
    let (resource, amount) = budget
        .first_unpaid_resource()
        .unwrap_or((PackageReadResource::ReadStorage, 0));
    ValidationFailure::Budget(BudgetStop {
        resource,
        amount,
        path: None,
    })
}

pub(super) fn at_stage(budget: &mut NativeJoinBudget, stage: PackageReadStage, form: &'static str) {
    budget.set_active_locus(Some(NativeJoinLocus {
        source: NativeJoinLocusSource::PackageRead(stage, 0),
        form,
    }));
}

/// A sink comparing the canonical encoding with the package bytes as it is
/// written; it asks the writer for no memory of its own.
struct ComparingSink<'a> {
    original: &'a [u8],
    at: usize,
    agrees: bool,
}

impl filament_canonical::Sink for ComparingSink<'_> {
    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), filament_canonical::Error> {
        let end = self.at.checked_add(bytes.len());
        if end.and_then(|end| self.original.get(self.at..end)) != Some(bytes) {
            self.agrees = false;
        }
        self.at = end.unwrap_or(usize::MAX);
        Ok(())
    }
}

/// The package document as the canonical writer encodes it, with the
/// encoder's refusal of an integer past 2^53 (see [`super::checked_json`]).
/// `found` records a value the encoding refused for having no canonical
/// spelling.
struct PackageDocument<'d> {
    document: &'d Document,
    found: &'d std::cell::Cell<Option<NoncanonicalValue>>,
}

impl filament_canonical::Encode for PackageDocument<'_> {
    fn encode_into<S: filament_canonical::Sink + ?Sized>(
        &self,
        writer: &mut filament_canonical::Writer<'_, S>,
    ) -> Result<(), filament_canonical::Error> {
        let mut found = None;
        let encoded =
            super::checked_json::encode_node_noting(self.document.root(), writer, &mut found);
        self.found.set(found);
        encoded
    }
}

/// What the canonical comparison decided about the package bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CanonicalVerdict {
    /// The bytes are their own canonical encoding.
    Canonical,
    /// The bytes are not the canonical encoding of the value read, or the
    /// value has none: `noncanonical_wire`.
    Noncanonical,
    /// The budget denied a growth of the writer: the typed budget stop.
    Denied,
    /// The allocator refused a block the budget had admitted: the host's
    /// failure, never a refusal of the package or a budget stop.
    AllocationFailed,
}

/// Decides the comparison from the encoder's result, the value the encoding
/// recorded as having no canonical spelling, and whether the comparing sink
/// received exactly the input. A resource failure of the encoder is never a
/// statement about the package's bytes.
fn canonical_verdict(
    encoded: Result<u64, filament_canonical::Error>,
    found: Option<NoncanonicalValue>,
    sink_matched: bool,
) -> CanonicalVerdict {
    use filament_canonical::{Error, LimitKind};
    match encoded {
        Ok(_) if sink_matched => CanonicalVerdict::Canonical,
        // A byte differs, or the canonical text is shorter or longer.
        Ok(_) => CanonicalVerdict::Noncanonical,
        Err(Error::ReservationDenied { .. }) => CanonicalVerdict::Denied,
        Err(Error::Allocation { .. }) => CanonicalVerdict::AllocationFailed,
        // The input is within the byte limit, so canonical text past it is
        // longer than the input.
        Err(Error::Limit(limit)) if limit.kind == LimitKind::CanonicalBytes => {
            CanonicalVerdict::Noncanonical
        }
        // FR-038: a document `filament-canonical` refuses to encode refuses
        // `noncanonical_wire`. These are values with no RFC 8785 spelling.
        Err(
            Error::IntegerMagnitudeAboveMaximum(_)
            | Error::UnsignedIntegerMagnitudeAboveMaximum(_)
            | Error::WideIntegerMagnitudeAboveMaximum(_)
            | Error::NonFiniteNumber(_),
        ) => CanonicalVerdict::Noncanonical,
        // The in-order writer refuses a member that would need sorting; the
        // input is valid JSON but is not its own canonical encoding.
        Err(Error::MemberOrder { .. }) => CanonicalVerdict::Noncanonical,
        Err(Error::Internal { .. }) if found.is_some() => CanonicalVerdict::Noncanonical,
        // FR-038's other encoder refusals of the document: the fixed object
        // buffer bound, and the encoder's own faults (the comparing sink
        // never fails; the reader already refused duplicate names; the
        // walk emits balanced events and no serde values). None of them is a
        // resource of the caller's budget or of the allocator.
        Err(
            Error::Limit(_)
            | Error::DuplicateMemberName { .. }
            | Error::NonStringMemberName { .. }
            | Error::SerdeJsonPrivateToken(_)
            | Error::Sink(_)
            | Error::Protocol(_)
            | Error::Internal { .. }
            | Error::Serialize(_),
        ) => CanonicalVerdict::Noncanonical,
        // `filament_canonical::Error` is `#[non_exhaustive]`, and the read has no
        // internal-fault outcome. Every variant of the pinned version is
        // matched above, so this arm is reached only by a variant a later
        // version adds, which must be classified here when the dependency
        // moves; until then it is FR-038's "a document filament-canonical
        // refuses to encode refuses noncanonical_wire".
        Err(_) => CanonicalVerdict::Noncanonical,
    }
}

/// A read the host could not finish: the allocator refused a block that the
/// read's budget had already admitted and charged. It says nothing about the
/// package. It is not a refusal, not a structural `incomplete` and not a
/// budget stop, so a larger budget would not change it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CheckedPackageHostAllocationFailed {
    /// The read stage whose allocation failed.
    pub stage: PackageReadStage,
    /// Where the failed block was charged.
    pub locus: NativeJoinLocus,
    /// The bytes of the block the allocator could not provide, as the budget
    /// charged them.
    pub requested: u64,
    /// The read storage charged when the allocation failed, that block
    /// included; nothing is added for the failure.
    pub consumed: u64,
}

/// How reading and comparing the package bytes can stop: a failure the read
/// turns into its outcome, or the host's allocation failure.
#[derive(Debug)]
pub(in crate::checked_package) enum EnvelopeStop {
    Failure(ValidationFailure),
    HostAllocation(CheckedPackageHostAllocationFailed),
}

impl From<ValidationFailure> for EnvelopeStop {
    fn from(failure: ValidationFailure) -> Self {
        Self::Failure(failure)
    }
}

/// [`ReadStorageReservation`], remembering the last block it admitted. The
/// shared reader and writer charge a block and then allocate it at once, so
/// when the allocation fails that block is the one the host refused.
struct RecordingReservation<'b> {
    budget: &'b mut NativeJoinBudget,
    last_admitted: usize,
}

impl<'b> RecordingReservation<'b> {
    fn new(budget: &'b mut NativeJoinBudget) -> Self {
        Self {
            budget,
            last_admitted: 0,
        }
    }
}

impl Reservation for RecordingReservation<'_> {
    fn reserve(&mut self, bytes: usize) -> Result<(), ReservationDenied> {
        ReadStorageReservation(&mut *self.budget).reserve(bytes)?;
        self.last_admitted = bytes;
        Ok(())
    }

    fn request(
        &mut self,
        request: filament_canonical::ReservationRequest,
    ) -> Result<(), ReservationDenied> {
        match request {
            filament_canonical::ReservationRequest::Capacity { bytes } => self.reserve(bytes),
            other => ReadStorageReservation(&mut *self.budget).request(other),
        }
    }
}

/// The host's refusal of the block `admitted` at `stage`'s package locus.
fn host_allocation_failed(
    stage: PackageReadStage,
    form: &'static str,
    admitted: usize,
    budget: &NativeJoinBudget,
) -> EnvelopeStop {
    EnvelopeStop::HostAllocation(CheckedPackageHostAllocationFailed {
        stage,
        locus: NativeJoinLocus {
            source: NativeJoinLocusSource::PackageRead(stage, 0),
            form,
        },
        requested: u64::try_from(admitted).unwrap_or(u64::MAX),
        consumed: budget.read_storage_consumed(),
    })
}

/// Reads the package bytes with the shared reader and requires them to be
/// their own canonical encoding, charging every reservation of both to the
/// budget's read storage. The byte limit is checked before any request.
///
/// A byte-stream fault refuses before `noncanonical_wire`, as FR-038-AC-509
/// orders them.
/// The size of the allocation `Arc::new` makes for a `T`: its two counts,
/// then the value, padded to the value's alignment.
pub(super) fn arc_bytes<T>() -> usize {
    std::alloc::Layout::new::<[usize; 2]>()
        .extend(std::alloc::Layout::new::<T>())
        .map_or(usize::MAX, |(layout, _)| layout.pad_to_align().size())
}

/// Shares the package document with the handles the decode hands out,
/// charging the shared allocation at the decode locus first.
pub(super) fn share_document(
    document: Document,
    budget: &mut NativeJoinBudget,
) -> Result<std::sync::Arc<Document>, ValidationFailure> {
    at_stage(budget, PackageReadStage::WireDecode, "package");
    if !budget.charge_read_storage(arc_bytes::<Document>() as u128) {
        return Err(denial(budget));
    }
    budget.set_active_locus(None);
    Ok(std::sync::Arc::new(document))
}

/// The outcome of a refused read of the package bytes. A resource failure of
/// the reader is the typed stop it is; only a fault of the bytes refuses.
fn envelope_failure(
    error: ReadError,
    limits: CheckedPackageReadLimits,
    length: usize,
    admitted: usize,
    budget: &mut NativeJoinBudget,
) -> EnvelopeStop {
    let failure = match error {
        ReadError::Limit(_) => refuse_bytes_exceeded(limits.bytes, length),
        ReadError::DuplicateName { pointer, .. } => {
            let mut meter = super::WorkMeter::over(budget);
            super::stage_storage::refuse_held_pointer(
                &mut meter,
                &super::stage_storage::Site::new(
                    PackageReadStage::Envelope,
                    0,
                    "package_bytes",
                    super::stage_storage::Path::root(),
                ),
                CheckedPackageRefusalCode::DuplicateMember,
                pointer,
            )
        }
        ReadError::ReservationDenied { .. } => denial(budget),
        // The allocator refused a block the budget had admitted: a property
        // of the host, never of the package or of the budget.
        ReadError::Allocation { .. } => {
            return host_allocation_failed(
                PackageReadStage::Envelope,
                "package_bytes",
                admitted,
                budget,
            );
        }
        ReadError::Malformed { .. } | ReadError::NumberOutOfRange { .. } => prepaid_bytes_refusal(
            budget,
            PackageReadStage::Envelope,
            CheckedPackageRefusalCode::MalformedWire,
        ),
        // `ReadError` is `#[non_exhaustive]`, and the read has no
        // internal-fault outcome. Every variant of the pinned version is
        // matched above, so this arm is reached only by a variant a later
        // version adds, which must be classified here when the dependency
        // moves; until then it is a byte-stream fault, `malformed_wire`.
        _ => prepaid_bytes_refusal(
            budget,
            PackageReadStage::Envelope,
            CheckedPackageRefusalCode::MalformedWire,
        ),
    };
    EnvelopeStop::Failure(failure)
}

#[implements("FR-038-AC-648")]
pub(in crate::checked_package) fn read_envelope(
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    budget: &mut NativeJoinBudget,
) -> Result<Document, EnvelopeStop> {
    if exceeds(bytes.len(), limits.bytes) {
        return Err(refuse_bytes_exceeded(limits.bytes, bytes.len()).into());
    }
    at_stage(budget, PackageReadStage::Envelope, "package_bytes");
    let before = budget.read_allocation_mark();
    let mut reservation = RecordingReservation::new(budget);
    let read =
        filament_canonical::read_exact_with_reservation(bytes, limits.bytes, &mut reservation);
    let admitted = reservation.last_admitted;
    let document = match read {
        Ok(document) => document,
        Err(error) => {
            return Err(envelope_failure(
                error,
                limits,
                bytes.len(),
                admitted,
                budget,
            ));
        }
    };
    let document_bytes = filament_exact::length_amount(document.retained_bytes());
    budget.release_read_scratch(before.saturating_add(document_bytes));
    // The reservation-backed reader has already checked syntax and duplicate
    // members. Walk its arena with fixed stack storage to locate the cap value.
    if let Some(failure) = nesting_cap_refusal(&document, budget) {
        return Err(failure.into());
    }
    at_stage(budget, PackageReadStage::Canonical, "canonical_bytes");
    let before = budget.read_allocation_mark();
    let mut sink = ComparingSink {
        original: bytes,
        at: 0,
        agrees: true,
    };
    let found = std::cell::Cell::new(None);
    let mut reservation = RecordingReservation::new(budget);
    let encoded = filament_canonical::encode_in_order_with_reservation(
        &mut sink,
        &PackageDocument {
            document: &document,
            found: &found,
        },
        filament_canonical::Limits::new(limits.bytes),
        &mut reservation,
    );
    let admitted = reservation.last_admitted;
    budget.release_read_scratch(before);
    let sink_matched = sink.agrees && sink.at == bytes.len();
    match canonical_verdict(encoded, found.get(), sink_matched) {
        CanonicalVerdict::Canonical => {
            budget.set_active_locus(None);
            Ok(document)
        }
        CanonicalVerdict::Denied => Err(denial(budget).into()),
        CanonicalVerdict::AllocationFailed => Err(host_allocation_failed(
            PackageReadStage::Canonical,
            "canonical_bytes",
            admitted,
            budget,
        )),
        CanonicalVerdict::Noncanonical => Err(prepaid_bytes_refusal(
            budget,
            PackageReadStage::Canonical,
            CheckedPackageRefusalCode::NoncanonicalWire,
        )
        .into()),
    }
}

/// One fixed-stack frame over the charged document's existing child iterators.
enum ShapeChildren<'d> {
    Array {
        items: filament_canonical::Items<'d>,
        next_index: usize,
    },
    Object(filament_canonical::Members<'d>),
}

impl<'d> ShapeChildren<'d> {
    fn for_node(node: filament_canonical::NodeRef<'d>) -> Option<Self> {
        match node.node() {
            filament_canonical::Node::Array(items) => Some(Self::Array {
                items,
                next_index: 0,
            }),
            filament_canonical::Node::Object(members) => Some(Self::Object(members)),
            _ => None,
        }
    }

    fn next(&mut self) -> Option<(filament_canonical::NodeRef<'d>, Step<'d>)> {
        match self {
            Self::Array { items, next_index } => {
                let child = items.next()?;
                let index = *next_index;
                *next_index = next_index.saturating_add(1);
                Some((child, Step::Index(index)))
            }
            Self::Object(members) => members.next().map(|(name, child)| (child, Step::Key(name))),
        }
    }
}

/// Finds and refuses the first container reaching the fixed nesting cap.
/// Traversal and path scratch use fixed stack arrays; the only heap request is
/// the located refusal, charged from borrowed path steps before it is built.
fn nesting_cap_refusal(
    document: &Document,
    budget: &mut NativeJoinBudget,
) -> Option<ValidationFailure> {
    let mut frames: [Option<ShapeChildren<'_>>; JSON_NESTING_LIMIT] = std::array::from_fn(|_| None);
    let mut path = [Step::Index(0); JSON_NESTING_LIMIT];
    let root = ShapeChildren::for_node(document.root())?;
    frames[0] = Some(root);
    let mut frame_len = 1;

    while frame_len > 0 {
        let parent_index = frame_len - 1;
        let children = frames.get_mut(parent_index).and_then(Option::as_mut)?;
        let Some((child, edge)) = children.next() else {
            frames[parent_index] = None;
            frame_len -= 1;
            continue;
        };
        let Some(child) = ShapeChildren::for_node(child) else {
            continue;
        };
        let slot = path.get_mut(parent_index)?;
        *slot = edge;
        if frame_len + 1 == JSON_NESTING_LIMIT {
            let steps = path.get(..frame_len)?;
            let at = Trail::Base(steps);
            let refusal =
                super::stage_storage::Refusal::new(CheckedPackageRefusalCode::MalformedWire, at);
            let mut meter = super::WorkMeter::over(budget);
            let site = super::stage_storage::Site::new(
                PackageReadStage::Envelope,
                0,
                "package_bytes",
                super::stage_storage::Path::root(),
            );
            return Some(super::stage_storage::refuse(&mut meter, &site, refusal));
        }
        let frame = frames.get_mut(frame_len)?;
        *frame = Some(child);
        frame_len += 1;
    }
    None
}

fn prepaid_bytes_refusal(
    budget: &mut NativeJoinBudget,
    stage: PackageReadStage,
    code: CheckedPackageRefusalCode,
) -> ValidationFailure {
    let mut meter = super::WorkMeter::over(budget);
    super::stage_storage::refuse_bytes(
        &mut meter,
        &super::stage_storage::Site::new(
            stage,
            0,
            "package_bytes",
            super::stage_storage::Path::root(),
        ),
        code,
    )
}

#[cfg(test)]
mod canonical_verdict_tests {
    use super::*;
    use filament_canonical::{Error, LimitExceeded, LimitKind, ProtocolViolation};

    fn limit(kind: LimitKind) -> Error {
        Error::Limit(LimitExceeded {
            kind,
            bound: 10,
            required: 11,
        })
    }

    /// IR-1590: a resource failure of the re-encode is the typed stop it is,
    /// whatever the sink saw; only a refusal of the document is
    /// `noncanonical_wire`.
    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn encoder_resource_failures_are_typed_stops_never_noncanonical_wire() {
        for matched in [true, false] {
            for found in [None, Some(NoncanonicalValue::WholeNumberPastMaximum)] {
                assert_eq!(
                    canonical_verdict(
                        Err(Error::ReservationDenied { requested: 64 }),
                        found,
                        matched
                    ),
                    CanonicalVerdict::Denied
                );
                assert_eq!(
                    canonical_verdict(Err(Error::Allocation { requested: 64 }), found, matched),
                    CanonicalVerdict::AllocationFailed
                );
            }
        }
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn only_a_mismatch_or_a_refused_value_is_noncanonical() {
        assert_eq!(
            canonical_verdict(Ok(4), None, true),
            CanonicalVerdict::Canonical
        );
        assert_eq!(
            canonical_verdict(Ok(4), None, false),
            CanonicalVerdict::Noncanonical
        );
        for refused in [
            limit(LimitKind::CanonicalBytes),
            Error::IntegerMagnitudeAboveMaximum(1 << 60),
            Error::UnsignedIntegerMagnitudeAboveMaximum(1 << 60),
            Error::WideIntegerMagnitudeAboveMaximum(String::from("1")),
            Error::NonFiniteNumber(f64::INFINITY),
        ] {
            assert_eq!(
                canonical_verdict(Err(refused), None, false),
                CanonicalVerdict::Noncanonical
            );
        }
        for found in [
            NoncanonicalValue::WholeNumberPastMaximum,
            NoncanonicalValue::SerdeJsonNumberToken,
        ] {
            assert_eq!(
                canonical_verdict(
                    Err(Error::Internal { invariant: "value" }),
                    Some(found),
                    false
                ),
                CanonicalVerdict::Noncanonical
            );
        }
        for fault in [
            limit(LimitKind::ObjectBytes),
            Error::Protocol(ProtocolViolation::Incomplete),
            Error::Internal { invariant: "fault" },
        ] {
            assert_eq!(
                canonical_verdict(Err(fault), None, false),
                CanonicalVerdict::Noncanonical
            );
        }
    }

    /// A whole number past 2^53 in exponent form is recorded as the value the
    /// encoding refused, so the read can tell it from an encoder fault.
    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn the_encoding_records_the_value_it_refused() {
        for (bytes, expected) in [
            (
                b"[1e16]".as_slice(),
                Some(NoncanonicalValue::WholeNumberPastMaximum),
            ),
            (
                br#"{"$serde_json::private::Number":"1"}"#.as_slice(),
                Some(NoncanonicalValue::SerdeJsonNumberToken),
            ),
            (br#"{"a":1}"#.as_slice(), None),
        ] {
            let document = filament_canonical::read(bytes, 64).expect("read");
            let found = std::cell::Cell::new(None);
            let mut sink = ComparingSink {
                original: bytes,
                at: 0,
                agrees: true,
            };
            let _ = filament_canonical::encode(
                &mut sink,
                &PackageDocument {
                    document: &document,
                    found: &found,
                },
                filament_canonical::Limits::new(64),
            );
            assert_eq!(found.get(), expected, "{bytes:?}");
        }
    }

    /// The block a reservation admitted last is the one the host refused, and
    /// it is charged exactly once.
    #[trace("TC-472", "FR-038-AC-614")]
    #[test]
    fn the_recording_reservation_charges_once_and_keeps_the_last_block() {
        let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(1_000);
        let mut reservation = RecordingReservation::new(&mut budget);
        assert!(reservation.reserve(100).is_ok());
        assert!(reservation.reserve(300).is_ok());
        assert!(reservation.reserve(700).is_err());
        assert_eq!(reservation.last_admitted, 300);
        assert_eq!(budget.read_storage_consumed(), 400);
    }

    /// The shared reader's allocation failure (it was
    /// `malformed_wire`) is the host's failure at the envelope locus, with
    /// the refused block and exactly the storage charged; the byte-stream
    /// faults still refuse `malformed_wire`.
    #[trace("TC-472", "FR-038-AC-614")]
    #[test]
    fn an_envelope_allocation_failure_is_the_host_outcome() {
        let limits = CheckedPackageReadLimits::bounded();
        let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(u64::MAX);
        at_stage(&mut budget, PackageReadStage::Envelope, "package_bytes");
        assert!(budget.charge_read_storage(96));
        assert!(budget.charge_read_storage(512));
        let stop = envelope_failure(
            ReadError::Allocation { requested: 256 },
            limits,
            16,
            512,
            &mut budget,
        );
        let EnvelopeStop::HostAllocation(failure) = stop else {
            panic!("host outcome: {stop:?}");
        };
        assert_eq!(
            failure,
            CheckedPackageHostAllocationFailed {
                stage: PackageReadStage::Envelope,
                locus: NativeJoinLocus {
                    source: NativeJoinLocusSource::PackageRead(PackageReadStage::Envelope, 0),
                    form: "package_bytes",
                },
                requested: 512,
                consumed: 608,
            }
        );
        let malformed = filament_canonical::read(b"{", 16).expect_err("malformed");
        let refused = envelope_failure(malformed, limits, 1, 0, &mut budget);
        assert!(
            matches!(&refused, EnvelopeStop::Failure(ValidationFailure::Refused(refusal))
                if refusal.code == CheckedPackageRefusalCode::MalformedWire),
            "{refused:?}"
        );
    }

    #[trace("TC-472", "FR-358-AC-12")]
    #[test]
    fn a_validator_host_failure_keeps_its_admitted_block_without_a_diagnostic() {
        let mut budget = NativeJoinBudget::new(1024, 0).with_read_storage_limit(1024);
        assert!(budget.charge_read_storage(96));
        assert!(budget.charge_read_storage(512));
        let locus = NativeJoinLocus {
            source: NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, 7),
            form: "model_correspondence_node_ref_order",
        };
        let mut outcome = None;
        let allocations = allocation_counter::measure(|| {
            outcome = Some(budgeted_outcome(
                ValidationFailure::HostAllocation(CheckedPackageHostAllocationFailed {
                    stage: PackageReadStage::Graph,
                    locus,
                    requested: 512,
                    consumed: budget.read_storage_consumed(),
                }),
                &mut budget,
            ));
        });
        let Some(CheckedPackageV2BudgetedReadResult::HostAllocationFailed(failure)) = outcome
        else {
            panic!("expected host allocation failure");
        };
        assert_eq!(
            failure,
            CheckedPackageHostAllocationFailed {
                stage: PackageReadStage::Graph,
                locus,
                requested: 512,
                consumed: 608,
            }
        );
        assert_eq!(allocations.bytes_total, 0);
        assert_eq!(budget.read_storage_consumed(), 608);
        assert_eq!(budget.first_unpaid_read_storage(), None);
    }
}

#[cfg(test)]
mod early_refusal_allocation_tests {
    use super::*;
    use ix_trace_rs::trace;

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn minimal_early_refusals_are_paid_for_unlimited_exact_and_short_reads() {
        let evidence = CheckedPackageEvidence::new();
        for (bytes, code, path, version) in [
            (
                b"null".as_slice(),
                CheckedPackageRefusalCode::MalformedWire,
                "",
                None,
            ),
            (
                br#""text""#.as_slice(),
                CheckedPackageRefusalCode::MalformedWire,
                "",
                None,
            ),
            (
                b"[]".as_slice(),
                CheckedPackageRefusalCode::MalformedWire,
                "",
                None,
            ),
            (
                b"[null]".as_slice(),
                CheckedPackageRefusalCode::MalformedWire,
                "",
                None,
            ),
            (
                br#"{"contract_version":"future"}"#.as_slice(),
                CheckedPackageRefusalCode::UnknownContractVersion,
                "/contract_version",
                Some("future"),
            ),
            (
                br#"{"contract_version":"filament.checked-package/v2"}"#.as_slice(),
                CheckedPackageRefusalCode::MalformedWire,
                "",
                None,
            ),
            (
                br#"{"":null,"":null}"#.as_slice(),
                CheckedPackageRefusalCode::DuplicateMember,
                "/",
                None,
            ),
        ] {
            let run = |mut budget| {
                let mut result = None;
                let measured = allocation_counter::measure(|| {
                    result = Some(CheckedPackageV2::read_with_budget(
                        bytes,
                        CheckedPackageReadLimits::bounded(),
                        &evidence,
                        &mut budget,
                    ));
                });
                (result.expect("ran"), measured.bytes_total, budget)
            };
            // The first measured public read precedes the plain reference.
            let (result, requested, budget) = run(NativeJoinBudget::unlimited());
            let total = budget.read_storage_consumed();
            assert_eq!(requested, total, "{bytes:?}");
            let CheckedPackageV2BudgetedReadResult::Refused(refusal) = &result else {
                panic!("typed refusal: {result:?}");
            };
            assert_eq!(refusal.code, code);
            assert_eq!(
                refusal.loci[0].path.as_ref().map(JsonPointer::as_str),
                Some(path)
            );
            assert_eq!(refusal.contract_version.as_deref(), version);
            let CheckedPackageV2ReadResult::Refused(plain) =
                CheckedPackageV2::read(bytes, CheckedPackageReadLimits::bounded(), &evidence)
            else {
                panic!("plain read refuses");
            };
            assert_eq!(&plain, refusal);
            let (exact, requested, budget) =
                run(NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(total));
            assert_eq!(exact, result);
            assert_eq!(requested, budget.read_storage_consumed());
            let (short, requested, budget) =
                run(NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(total - 1));
            assert!(
                matches!(short, CheckedPackageV2BudgetedReadResult::Exhausted(exhausted)
                if exhausted.pending == Some(CheckedPackagePendingOutcome::Refused(code)))
            );
            assert_eq!(requested, budget.read_storage_consumed());
            assert_eq!(budget.consumed().storage, 0);
        }
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn held_pointer_empty_exact_and_shrinking_buffers_charge_only_new_requests() {
        for (capacity, text) in [(0, ""), (64, ""), (5, "/same"), (64, "/")] {
            let run = |limit| {
                // This models the already-paid canonical-reader buffer.
                let mut pointer = String::with_capacity(capacity);
                pointer.push_str(text);
                let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
                let mut result = None;
                let measured = allocation_counter::measure(|| {
                    let mut meter = super::super::WorkMeter::over(&mut budget);
                    result = Some(super::super::stage_storage::refuse_held_pointer(
                        &mut meter,
                        &super::super::stage_storage::Site::new(
                            PackageReadStage::Envelope,
                            0,
                            "package_bytes",
                            super::super::stage_storage::Path::root(),
                        ),
                        CheckedPackageRefusalCode::DuplicateMember,
                        pointer,
                    ));
                });
                (
                    result.expect("ran"),
                    measured.bytes_total,
                    budget.read_storage_consumed(),
                )
            };
            let (result, requested, charged) = run(u64::MAX);
            assert_eq!(requested, charged, "capacity {capacity}");
            assert!(matches!(&result, ValidationFailure::Refused(refusal)
                if refusal.code == CheckedPackageRefusalCode::DuplicateMember
                    && refusal.primary_path().is_some_and(|path| path.as_str() == text)));
            let (exact, requested, consumed) = run(charged);
            assert_eq!(exact, result);
            assert_eq!(requested, consumed);
            let (short, requested, consumed) = run(charged - 1);
            assert!(matches!(short, ValidationFailure::Budget(_)));
            assert_eq!((requested, consumed), (0, 0));
        }
    }
}
