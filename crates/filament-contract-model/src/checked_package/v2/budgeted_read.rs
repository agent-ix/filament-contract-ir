// SPDX-License-Identifier: AGPL-3.0-or-later
//! The bounded strict V2 read: its entries, outcomes and the package
//! envelope's read and canonical comparison under the caller's bounds and
//! live storage owner.
//!
//! Implements: FR-038 strict read under caller bounds, FR-358.

use super::checked_json::NoncanonicalValue;
use super::native_join_budget::{NativeJoinLocus, NativeJoinLocusSource};
use super::{
    CatalogReadError, CheckedPackageEvidence, CheckedPackageV2, CheckedPackageV2ReadResult,
    PackageReadStage, ValidationFailure,
};
use crate::checked_package::common::{
    exceeds, refuse_bytes_exceeded, Step, Trail, JSON_NESTING_LIMIT,
};
use crate::checked_package::shared::{
    CheckedPackageIncomplete, CheckedPackageReadLimits, CheckedPackageRefusal,
    CheckedPackageRefusalCode, JsonPointer,
};
use filament_canonical::{Document, ReadError, Reservation, ReservationDenied};
use filament_exact::{Bounds, StorageBudget};
use ix_trace_rs::{implements, trace};

/// Inputs to the test-only strict read against a pre-read catalog result.
#[cfg(test)]
pub(super) struct ReadWithBudgetAgainst<'a> {
    pub(super) catalog:
        &'static Result<super::operation_catalog::OperationCatalog, CatalogReadError>,
    pub(super) bytes: &'a [u8],
    pub(super) limits: CheckedPackageReadLimits,
    pub(super) evidence: &'a CheckedPackageEvidence,
    pub(super) budget: &'a mut super::ReadContext<'a>,
}

struct AdmitWithCatalogArgs<'data, 'borrow, 'ctx> {
    catalog: super::operation_catalog::CatalogRef,
    bytes: &'data [u8],
    limits: CheckedPackageReadLimits,
    evidence: &'data CheckedPackageEvidence,
    budget: &'borrow mut super::ReadContext<'ctx>,
    opaque_law_definitions: bool,
    allow_unselected_law_definitions: bool,
}

/// The closed result of a strict V2 read under the caller's context.
// The inline typed refusal makes this larger than its other cases; boxing it
// would change the unbudgeted result's shape this one mirrors.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckedPackageV2BudgetedReadResult {
    /// A complete V2 package is safe for lowering.
    Admitted(Box<CheckedPackageV2>),
    /// The input is invalid for V2.
    Refused(CheckedPackageRefusal),
    /// The input exceeded a structural cap, the byte limit or the visit limit.
    Incomplete(CheckedPackageIncomplete),
    /// The reader's operation catalog is unreadable; no input was judged.
    CatalogUnavailable(CatalogReadError),
    /// Bounded execution stopped without deciding validity: cancellation, a
    /// value limit, a live storage bound or an allocation failure.
    Stopped(filament_exact::Stop),
}

impl CheckedPackageV2 {
    /// Reads one canonical V2 value under the caller's context.
    ///
    /// This is the one read implementation: every validation visit counts
    /// against the context's visit limit, and every heap request reserves
    /// live storage from the context's owner before it is made. The read's
    /// leases move into the admitted package or its diagnostic, and are
    /// released when a read stops.
    #[trace("FR-038-AC-495", "FR-038-AC-496")]
    pub fn read_with_budget(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
        budget: &mut super::ReadContext<'_>,
    ) -> CheckedPackageV2BudgetedReadResult {
        Self::read_with_budget_mode(bytes, limits, evidence, budget, false, false)
    }

    /// Reads one canonical V2 value under caller value, cancellation, and
    /// live storage bounds, with no discrete work counter.
    pub fn read_with_budget_bounded(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> CheckedPackageV2BudgetedReadResult {
        let mut budget = super::ReadContext::bounded(bounds, storage);
        Self::read_with_budget(bytes, limits, evidence, &mut budget)
    }

    /// Reads with law definitions treated as opaque values joined only to lock rows.
    pub fn read_structural_with_budget(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
        budget: &mut super::ReadContext<'_>,
    ) -> CheckedPackageV2BudgetedReadResult {
        Self::read_with_budget_mode(bytes, limits, evidence, budget, true, false)
    }

    /// Reads structurally consistent V2 data under caller value,
    /// cancellation, and live storage bounds, with no work counter.
    pub fn read_structural_with_budget_bounded(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> CheckedPackageV2BudgetedReadResult {
        let mut budget = super::ReadContext::bounded(bounds, storage);
        Self::read_structural_with_budget(bytes, limits, evidence, &mut budget)
    }

    /// Reads the catalog-only structural fallback under the caller's budget.
    /// The result is used only to classify an operation-law refusal and is
    /// never returned as admitted by the catalog-bound dispatcher.
    pub(in crate::checked_package) fn read_catalog_bound_structural_with_budget(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
        budget: &mut super::ReadContext<'_>,
    ) -> CheckedPackageV2BudgetedReadResult {
        Self::read_with_budget_mode(bytes, limits, evidence, budget, true, true)
    }

    /// Reads the catalog-only structural fallback under kernel bounds and a
    /// live storage owner. The result is used only to classify an
    /// operation-law refusal and is never returned as admitted by dispatch.
    pub(in crate::checked_package) fn read_catalog_bound_structural_bounded(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> CheckedPackageV2BudgetedReadResult {
        let mut budget = super::ReadContext::bounded(bounds, storage);
        Self::read_with_budget_mode(bytes, limits, evidence, &mut budget, true, true)
    }

    fn read_with_budget_mode(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
        budget: &mut super::ReadContext<'_>,
        opaque_law_definitions: bool,
        allow_unselected_law_definitions: bool,
    ) -> CheckedPackageV2BudgetedReadResult {
        budget.begin_read_storage();
        budget.begin();
        if let Err(stop) = budget.bounds().poll() {
            return CheckedPackageV2BudgetedReadResult::Stopped(stop);
        }
        if exceeds(bytes.len(), limits.bytes) {
            let outcome =
                budgeted_outcome(refuse_bytes_exceeded(limits.bytes, bytes.len()), budget);
            return Self::finish_storage(outcome, budget);
        }
        let catalog =
            match super::operation_catalog::read_catalog_bounded(budget.bounds(), budget.storage())
            {
                Ok(catalog) => catalog,
                Err(super::operation_catalog_index::CatalogBoundedStop::Unavailable {
                    error,
                    ..
                }) => {
                    budget.begin_read_storage();
                    return CheckedPackageV2BudgetedReadResult::CatalogUnavailable(error);
                }
                Err(super::operation_catalog_index::CatalogBoundedStop::Stopped(stop)) => {
                    let outcome = budgeted_outcome(ValidationFailure::Stopped(stop), budget);
                    return Self::finish_storage(outcome, budget);
                }
            };
        let outcome = Self::admit_with_catalog(AdmitWithCatalogArgs {
            catalog,
            bytes,
            limits,
            evidence,
            budget,
            opaque_law_definitions,
            allow_unselected_law_definitions,
        });
        Self::finish_storage(outcome, budget)
    }

    fn finish_storage(
        outcome: CheckedPackageV2BudgetedReadResult,
        budget: &mut super::ReadContext<'_>,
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
                let credited_payload = refusal.credited_payload_bytes();
                let pending = refusal.pending_storage_bytes();
                if pending == 0 {
                    let data = refusal.building_mut();
                    data.loci
                        .iter_mut()
                        .filter_map(|location| location.path.as_mut())
                        .chain(data.document_pointer.as_mut())
                        .try_for_each(|pointer| Self::retain_pointer(pointer, budget))
                } else {
                    refusal.retain_building_pointer_storage(budget.bounds(), budget.storage())
                }
                .and_then(|()| {
                    let shared = refusal.shared_bytes(budget.bounds(), budget.storage())?;
                    let bytes = refusal.owned_bytes().saturating_add(shared);
                    // Only the payload portion of the building reservation
                    // overlaps this estimate. The reservation also owns Arc
                    // counters and construction bookkeeping, so subtracting
                    // its full size can silently erase newly retained shared
                    // diagnostic data from the final lease.
                    let additional = bytes.saturating_sub(credited_payload);
                    let lease = Self::retain_diagnostic_bytes(additional, budget)?;
                    refusal.retain_storage(lease, budget.bounds(), budget.storage())
                })
                .map(CheckedPackageV2BudgetedReadResult::Refused)
            }
            CheckedPackageV2BudgetedReadResult::Incomplete(mut incomplete) => incomplete
                .path
                .as_mut()
                .map_or(Ok(()), |pointer| Self::retain_pointer(pointer, budget))
                .map(|()| CheckedPackageV2BudgetedReadResult::Incomplete(incomplete)),
            _ => Ok(outcome),
        };
        let outcome = retained.unwrap_or_else(|stop| {
            // The outcome's own retention is the read's last reservation.
            at_stage(budget, PackageReadStage::Retained, "diagnostic");
            budget.record_stop(&stop);
            CheckedPackageV2BudgetedReadResult::Stopped(stop)
        });
        budget.begin_read_storage();
        outcome
    }

    fn retain_pointer(
        pointer: &mut JsonPointer,
        budget: &mut super::ReadContext<'_>,
    ) -> Result<(), filament_exact::Stop> {
        let lease = Self::retain_diagnostic_bytes(pointer.unowned_bytes(), budget)?;
        pointer.retain_storage(lease, budget.bounds(), budget.storage())
    }

    fn retain_diagnostic_bytes(
        bytes: u64,
        budget: &mut super::ReadContext<'_>,
    ) -> Result<filament_exact::StorageLease, filament_exact::Stop> {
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
        budget.begin();
        let outcome = Self::admit_with_catalog(AdmitWithCatalogArgs {
            catalog,
            bytes,
            limits,
            evidence,
            budget,
            opaque_law_definitions: false,
            allow_unselected_law_definitions: false,
        });
        Self::finish_storage(outcome, budget)
    }

    #[implements("FR-038-AC-496")]
    fn admit_with_catalog(
        args: AdmitWithCatalogArgs<'_, '_, '_>,
    ) -> CheckedPackageV2BudgetedReadResult {
        let AdmitWithCatalogArgs {
            catalog,
            bytes,
            limits,
            evidence,
            budget,
            opaque_law_definitions,
            allow_unselected_law_definitions,
        } = args;
        let document = match read_envelope(bytes, limits, budget) {
            Ok(document) => document,
            Err(stop) => return budgeted_outcome(stop, budget),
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
            Ok(package) => CheckedPackageV2BudgetedReadResult::Admitted(package),
            Err(stop) => budgeted_outcome(stop, budget),
        }
    }

    /// Charge and construct the strict reader's result in one step.
    #[implements("FR-358-AC-12", "FR-378-AC-4")]
    pub(super) fn box_result(
        self,
        budget: &mut super::ReadContext<'_>,
    ) -> Result<Box<Self>, ValidationFailure> {
        let site = super::read_charge::Site::new(PackageReadStage::Retained, 0, "result");
        let bytes = std::alloc::Layout::new::<CheckedPackageV2>()
            .pad_to_align()
            .size();
        super::read_charge::ReadStorage::reserve(budget, bytes as u128, site)
            .map_err(|_| super::read_charge::ReadStorage::denial(budget))?;
        Ok(Box::new(self))
    }

    /// Reads one canonical V2 value without exposing a partial package.
    ///
    /// Equivalent to [`Self::read_with_budget`] under a context of its own:
    /// value limits derived from `limits.bytes`, and a storage owner bounded at
    /// [`CheckedPackageReadLimits::storage_bound`].
    pub fn read(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
    ) -> CheckedPackageV2ReadResult {
        let mut budget = super::ReadContext::for_reader(limits);
        let outcome = Self::read_with_budget(bytes, limits, evidence, &mut budget);
        Self::unbudgeted_result(outcome)
    }

    /// Reads a structurally consistent V2 package while retaining opaque law
    /// definition pairs. Each value role's law must still match a lock row.
    pub fn read_structural(
        bytes: &[u8],
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
    ) -> CheckedPackageV2ReadResult {
        let mut budget = super::ReadContext::for_reader(limits);
        let outcome = Self::read_structural_with_budget(bytes, limits, evidence, &mut budget);
        Self::unbudgeted_result(outcome)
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
        let mut budget = super::ReadContext::for_reader(limits);
        let outcome = Self::read_with_budget_against(ReadWithBudgetAgainst {
            catalog,
            bytes,
            limits,
            evidence,
            budget: &mut budget,
        });
        Self::unbudgeted_result(outcome)
    }

    fn unbudgeted_result(
        outcome: CheckedPackageV2BudgetedReadResult,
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
            CheckedPackageV2BudgetedReadResult::Stopped(stop) => {
                CheckedPackageV2ReadResult::Stopped(stop)
            }
        }
    }
}

/// The outcome of a stopped read. A stop the context recorded (cancellation,
/// a live storage bound, an allocation failure) ends the read before any
/// diagnostic of the value it was checking.
#[implements("FR-358-AC-12")]
fn budgeted_outcome(
    stop: ValidationFailure,
    budget: &mut super::ReadContext<'_>,
) -> CheckedPackageV2BudgetedReadResult {
    if let Some(stop) = budget.read_stop() {
        return CheckedPackageV2BudgetedReadResult::Stopped(stop.clone());
    }
    match stop {
        ValidationFailure::Refused(refusal) => {
            CheckedPackageV2BudgetedReadResult::Refused(*refusal)
        }
        ValidationFailure::Incomplete(incomplete) => {
            CheckedPackageV2BudgetedReadResult::Incomplete(incomplete)
        }
        ValidationFailure::Stopped(stop) => {
            budget.record_stop(&stop);
            CheckedPackageV2BudgetedReadResult::Stopped(stop)
        }
    }
}

/// The shared reader's and writer's reservation: charges read storage on the
/// caller's budget at its active locus.
pub(super) struct ReadStorageReservation<'b, 'ctx>(pub(super) &'b mut super::ReadContext<'ctx>);

impl Reservation for ReadStorageReservation<'_, '_> {
    fn reserve(&mut self, bytes: usize) -> Result<(), ReservationDenied> {
        if self.0.reserve_read(bytes as u128) {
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

/// The stop the bounded context recorded when a storage or kernel request failed.
pub(in crate::checked_package) fn denial(budget: &super::ReadContext<'_>) -> ValidationFailure {
    ValidationFailure::Stopped(budget.read_stop().unwrap_or_else(|| {
        budget
            .bounds()
            .poll()
            .expect_err("bounded read denial must have a recorded kernel or storage stop")
    }))
}

pub(super) fn at_stage(
    budget: &mut super::ReadContext<'_>,
    stage: PackageReadStage,
    form: &'static str,
) {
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
    AllocationFailed(usize),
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
        Err(Error::Allocation { requested }) => CanonicalVerdict::AllocationFailed(requested),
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

/// The allocator refused `requested` bytes the live storage owner had admitted.
fn allocation_failed(requested: usize) -> ValidationFailure {
    ValidationFailure::Stopped(filament_exact::Stop::Physical(
        filament_exact::PhysicalStop::Allocation {
            requested_bytes: requested,
        },
    ))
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
    budget: &mut super::ReadContext<'_>,
) -> Result<std::sync::Arc<Document>, ValidationFailure> {
    at_stage(budget, PackageReadStage::WireDecode, "package");
    if !budget.reserve_read(arc_bytes::<Document>() as u128) {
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
    budget: &mut super::ReadContext<'_>,
) -> ValidationFailure {
    match error {
        ReadError::Limit(_) => refuse_bytes_exceeded(limits.bytes, length),
        ReadError::DuplicateName { pointer, .. } => super::stage_storage::refuse_held_pointer(
            budget,
            &super::stage_storage::Site::new(
                PackageReadStage::Envelope,
                0,
                "package_bytes",
                super::stage_storage::Path::root(),
            ),
            CheckedPackageRefusalCode::DuplicateMember,
            pointer,
        ),
        ReadError::ReservationDenied { .. } => denial(budget),
        // The allocator refused a block the budget had admitted: a property
        // of the host, never of the package or of the budget.
        ReadError::Allocation { requested } => allocation_failed(requested),
        ReadError::Malformed { .. } | ReadError::NumberOutOfRange { .. } => reserved_bytes_refusal(
            budget,
            PackageReadStage::Envelope,
            CheckedPackageRefusalCode::MalformedWire,
        ),
        // `ReadError` is `#[non_exhaustive]`, and the read has no
        // internal-fault outcome. Every variant of the pinned version is
        // matched above, so this arm is reached only by a variant a later
        // version adds, which must be classified here when the dependency
        // moves; until then it is a byte-stream fault, `malformed_wire`.
        _ => reserved_bytes_refusal(
            budget,
            PackageReadStage::Envelope,
            CheckedPackageRefusalCode::MalformedWire,
        ),
    }
}

#[implements("FR-038-AC-648")]
pub(in crate::checked_package) fn read_envelope(
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    budget: &mut super::ReadContext<'_>,
) -> Result<Document, ValidationFailure> {
    if exceeds(bytes.len(), limits.bytes) {
        return Err(refuse_bytes_exceeded(limits.bytes, bytes.len()));
    }
    at_stage(budget, PackageReadStage::Envelope, "package_bytes");
    let before = budget.read_allocation_mark();
    let mut reservation = ReadStorageReservation(budget);
    let read =
        filament_canonical::read_exact_with_reservation(bytes, limits.bytes, &mut reservation);
    let document = match read {
        Ok(document) => document,
        Err(error) => {
            return Err(envelope_failure(error, limits, bytes.len(), budget));
        }
    };
    let document_bytes = filament_exact::length_amount(document.retained_bytes());
    budget.release_read_scratch(before.saturating_add(document_bytes));
    // The reservation-backed reader has already checked syntax and duplicate
    // members. Walk its arena with fixed stack storage to locate the cap value.
    if let Some(failure) = nesting_cap_refusal(&document, budget) {
        return Err(failure);
    }
    at_stage(budget, PackageReadStage::Canonical, "canonical_bytes");
    let before = budget.read_allocation_mark();
    let mut sink = ComparingSink {
        original: bytes,
        at: 0,
        agrees: true,
    };
    let found = std::cell::Cell::new(None);
    let mut reservation = ReadStorageReservation(budget);
    let encoded = filament_canonical::encode_in_order_with_reservation(
        &mut sink,
        &PackageDocument {
            document: &document,
            found: &found,
        },
        filament_canonical::Limits::new(limits.bytes),
        &mut reservation,
    );
    budget.release_read_scratch(before);
    let sink_matched = sink.agrees && sink.at == bytes.len();
    match canonical_verdict(encoded, found.get(), sink_matched) {
        CanonicalVerdict::Canonical => {
            budget.set_active_locus(None);
            Ok(document)
        }
        CanonicalVerdict::Denied => Err(denial(budget)),
        CanonicalVerdict::AllocationFailed(requested) => Err(allocation_failed(requested)),
        CanonicalVerdict::Noncanonical => Err(reserved_bytes_refusal(
            budget,
            PackageReadStage::Canonical,
            CheckedPackageRefusalCode::NoncanonicalWire,
        )),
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
    budget: &mut super::ReadContext<'_>,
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
            let site = super::stage_storage::Site::new(
                PackageReadStage::Envelope,
                0,
                "package_bytes",
                super::stage_storage::Path::root(),
            );
            return Some(super::stage_storage::refuse(budget, &site, refusal));
        }
        let frame = frames.get_mut(frame_len)?;
        *frame = Some(child);
        frame_len += 1;
    }
    None
}

fn reserved_bytes_refusal(
    budget: &mut super::ReadContext<'_>,
    stage: PackageReadStage,
    code: CheckedPackageRefusalCode,
) -> ValidationFailure {
    super::stage_storage::refuse_bytes(
        budget,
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
            for found in [
                None,
                Some(NoncanonicalValue::WholeNumberPastMaximum),
                Some(NoncanonicalValue::SerdeJsonNumberToken),
            ] {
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
                    CanonicalVerdict::AllocationFailed(64)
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
        for found in [NoncanonicalValue::WholeNumberPastMaximum] {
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

    /// The shared reader's allocation failure is the typed physical stop with
    /// the refused block; byte-stream faults still refuse `malformed_wire`.
    #[trace("TC-472", "FR-038-AC-614")]
    #[test]
    fn an_envelope_allocation_failure_is_a_physical_stop() {
        let limits = CheckedPackageReadLimits::bounded();
        let bounds = crate::exact_fixture::bounds();
        let storage = crate::exact_fixture::storage();
        let mut budget = super::super::ReadContext::bounded(&bounds, &storage);
        at_stage(&mut budget, PackageReadStage::Envelope, "package_bytes");
        assert_eq!(
            envelope_failure(
                ReadError::Allocation { requested: 256 },
                limits,
                16,
                &mut budget
            ),
            ValidationFailure::Stopped(filament_exact::Stop::Physical(
                filament_exact::PhysicalStop::Allocation {
                    requested_bytes: 256
                }
            ))
        );
        let malformed = filament_canonical::read(b"{", 16).expect_err("malformed");
        let refused = envelope_failure(malformed, limits, 1, &mut budget);
        assert!(
            matches!(&refused, ValidationFailure::Refused(refusal)
                if refusal.code == CheckedPackageRefusalCode::MalformedWire),
            "{refused:?}"
        );
    }

    /// A stop the context recorded ends the read before the diagnostic of the
    /// value being checked, and is returned unchanged.
    #[trace("TC-472", "FR-358-AC-12")]
    #[test]
    fn a_recorded_stop_replaces_the_pending_diagnostic() {
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, 64);
        let mut budget = super::super::ReadContext::bounded(&bounds, &storage);
        budget.begin_read_storage();
        assert!(budget.reserve_read(48));
        assert!(!budget.reserve_read(32));
        let outcome = budgeted_outcome(
            ValidationFailure::refused(
                CheckedPackageRefusalCode::MalformedWire,
                JsonPointer::root(),
            ),
            &mut budget,
        );
        assert!(matches!(
            outcome,
            CheckedPackageV2BudgetedReadResult::Stopped(filament_exact::Stop::Physical(
                filament_exact::PhysicalStop::WorkspaceLimit { bound: 64, .. }
            ))
        ));
    }
}

#[cfg(test)]
mod early_refusal_allocation_tests {
    use super::*;
    use ix_trace_rs::trace;

    fn owner(bound: u64) -> (Bounds, StorageBudget) {
        (
            crate::exact_fixture::bounds(),
            StorageBudget::new(filament_exact::StorageClass::Workspace, bound),
        )
    }

    /// An early refusal holds exactly the storage of its own diagnostic, which
    /// it releases when dropped; a bound below the read's live peak stops
    /// the read with the typed storage stop and leaves nothing live.
    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn early_refusals_hold_their_diagnostic_lease_and_short_storage_stops() {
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
            let limits = CheckedPackageReadLimits::bounded();
            let (bounds, storage) = owner(u64::MAX);
            let mut budget = super::super::ReadContext::bounded(&bounds, &storage);
            let result = CheckedPackageV2::read_with_budget(bytes, limits, &evidence, &mut budget);
            drop(budget);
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
                CheckedPackageV2::read(bytes, limits, &evidence)
            else {
                panic!("plain read refuses");
            };
            assert_eq!(&plain, refusal);
            let held = storage.live();
            drop(result);
            assert_eq!(storage.live(), 0, "{bytes:?}");

            let (bounds, short) = owner(held.saturating_sub(1));
            let mut budget = super::super::ReadContext::bounded(&bounds, &short);
            let stopped = CheckedPackageV2::read_with_budget(bytes, limits, &evidence, &mut budget);
            drop(budget);
            if held > 0 {
                assert!(
                    matches!(
                        stopped,
                        CheckedPackageV2BudgetedReadResult::Stopped(
                            filament_exact::Stop::Physical(
                                filament_exact::PhysicalStop::WorkspaceLimit { .. }
                            )
                        )
                    ),
                    "{bytes:?}: {stopped:?}"
                );
            }
            drop(stopped);
            assert_eq!(short.live(), 0, "{bytes:?}");
        }
    }

    /// A held canonical-reader pointer moves into the refusal without a second
    /// copy; a bound too small for the refusal stops with nothing live.
    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn held_pointer_refusals_release_their_storage_on_drop() {
        for (capacity, text) in [(0, ""), (64, ""), (5, "/same"), (64, "/")] {
            let run = |bound| {
                let mut pointer = String::with_capacity(capacity);
                pointer.push_str(text);
                let (bounds, storage) = owner(bound);
                let mut budget = super::super::ReadContext::bounded(&bounds, &storage);
                budget.begin_read_storage();
                let result = {
                    super::super::stage_storage::refuse_held_pointer(
                        &mut budget,
                        &super::super::stage_storage::Site::new(
                            PackageReadStage::Envelope,
                            0,
                            "package_bytes",
                            super::super::stage_storage::Path::root(),
                        ),
                        CheckedPackageRefusalCode::DuplicateMember,
                        pointer,
                    )
                };
                let outcome = budgeted_outcome(result, &mut budget);
                let held = budget.read_allocation_mark();
                drop(budget);
                (outcome, held, storage)
            };
            let (result, held, storage) = run(u64::MAX);
            assert!(
                matches!(&result, CheckedPackageV2BudgetedReadResult::Refused(refusal)
                if refusal.code == CheckedPackageRefusalCode::DuplicateMember
                    && refusal.primary_path().is_some_and(|path| path.as_str() == text))
            );
            assert_eq!(storage.live(), 0, "capacity {capacity}");
            if held > 0 {
                let (short, _, storage) = run(held - 1);
                assert!(matches!(
                    short,
                    CheckedPackageV2BudgetedReadResult::Stopped(_)
                ));
                assert_eq!(storage.live(), 0);
            }
        }
    }
}

#[cfg(test)]
mod bounded_budgeted_entry_tests {
    use super::*;
    use filament_exact::{CancelCause, StorageClass};

    #[test]
    fn bounded_strict_and_structural_reads_keep_refusal_and_stop_distinct() {
        let evidence = CheckedPackageEvidence::new();
        let limits = CheckedPackageReadLimits::bounded();
        let storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
        let bounds = crate::exact_fixture::bounds();
        let strict =
            CheckedPackageV2::read_with_budget_bounded(b"{}", limits, &evidence, &bounds, &storage);
        let structural = CheckedPackageV2::read_structural_with_budget_bounded(
            b"{}", limits, &evidence, &bounds, &storage,
        );
        let catalog_bound = CheckedPackageV2::read_catalog_bound_structural_bounded(
            b"{}", limits, &evidence, &bounds, &storage,
        );
        for result in [strict, structural, catalog_bound] {
            assert!(matches!(
                result,
                CheckedPackageV2BudgetedReadResult::Refused(refusal)
                    if refusal.code == CheckedPackageRefusalCode::MalformedWire
            ));
        }

        bounds.cancel().cancel(CancelCause::Requested);
        assert!(matches!(
            CheckedPackageV2::read_with_budget_bounded(b"{}", limits, &evidence, &bounds, &storage),
            CheckedPackageV2BudgetedReadResult::Stopped(filament_exact::Stop::Cancelled { .. })
        ));
        assert!(matches!(
            CheckedPackageV2::read_structural_with_budget_bounded(
                b"{}", limits, &evidence, &bounds, &storage
            ),
            CheckedPackageV2BudgetedReadResult::Stopped(filament_exact::Stop::Cancelled { .. })
        ));
        assert!(matches!(
            CheckedPackageV2::read_catalog_bound_structural_bounded(
                b"{}", limits, &evidence, &bounds, &storage
            ),
            CheckedPackageV2BudgetedReadResult::Stopped(filament_exact::Stop::Cancelled { .. })
        ));
    }
}

#[cfg(test)]
mod edge_ceiling_entry_tests {
    use super::*;

    #[trace("FR-038-AC-495", "FR-038-AC-496")]
    #[test]
    fn strict_reader_routes_agree_at_edge_ceiling_and_report_first_omitted_edge() {
        let package = super::super::composite_operands::tests::package();
        let document = serde_json::to_value(package.wire.as_ref()).expect("fixture document");
        let nodes = document["semantic_graph"]["nodes"]
            .as_array()
            .expect("semantic graph nodes");
        let mut edge_count = 0_u64;
        let mut last_edge = None;
        for (node_index, node) in nodes.iter().enumerate() {
            let dependencies = node["dependencies"].as_array().expect("node dependencies");
            for dependency_index in 0..dependencies.len() {
                edge_count += 1;
                last_edge = Some((node_index, dependency_index));
            }
        }
        assert!(edge_count > 0, "fixture exercises graph edge limits");
        let bytes = super::super::test_support::canonical(&document);
        let evidence = CheckedPackageEvidence::new();
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let mut exact_limits = CheckedPackageReadLimits::bounded();
        exact_limits.edges = edge_count;
        assert!(matches!(
            CheckedPackageV2::read(&bytes, exact_limits, &evidence),
            CheckedPackageV2ReadResult::Admitted(_)
        ));
        assert!(matches!(
            CheckedPackageV2::read_with_budget_bounded(
                &bytes,
                exact_limits,
                &evidence,
                &bounds,
                &storage,
            ),
            CheckedPackageV2BudgetedReadResult::Admitted(_)
        ));

        let (node_index, dependency_index) = last_edge.expect("the fixture has an edge");
        let expected_path =
            format!("/semantic_graph/nodes/{node_index}/dependencies/{dependency_index}");
        let mut short_limits = exact_limits;
        short_limits.edges = edge_count - 1;
        let CheckedPackageV2ReadResult::Incomplete(plain) =
            CheckedPackageV2::read(&bytes, short_limits, &evidence)
        else {
            panic!("plain read stops at the first omitted edge");
        };
        assert_eq!(plain.limit_kind, super::super::CheckedPackageLimit::Edges);
        assert_eq!(plain.limit, edge_count - 1);
        assert_eq!(plain.consumed, edge_count);
        assert_eq!(
            plain.path.as_ref().map(JsonPointer::as_str),
            Some(expected_path.as_str())
        );

        let CheckedPackageV2BudgetedReadResult::Incomplete(bounded) =
            CheckedPackageV2::read_with_budget_bounded(
                &bytes,
                short_limits,
                &evidence,
                &bounds,
                &storage,
            )
        else {
            panic!("bounded read stops at the first omitted edge");
        };
        assert_eq!(bounded, plain);
        drop(bounded);
        assert_eq!(storage.live(), 0);
    }
}
