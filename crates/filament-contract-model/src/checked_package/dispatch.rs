//! Exact I04 contract-version refusal on the direct V2 byte reader.

use super::definition_catalog::DefinitionCatalog;
use super::evidence::CheckedPackageEvidence;
use super::shared::{
    CheckedPackageIncomplete, CheckedPackageReadLimits, CheckedPackageRefusal,
    CheckedPackageRefusalCause, CheckedPackageRefusalCode, JsonPointer, RefusalFields,
};
use super::v2::{
    CheckedPackageBudgetedDispatchResult, CheckedPackageV2, CheckedPackageV2BudgetedReadResult,
    CheckedPackageV2ReadResult, LeasedVec, NativeJoinBudget,
};
use filament_exact::{Bounds, PhysicalStop, Stop, StorageBudget};
use ix_trace_rs::implements;

/// The closed result of dispatching untrusted checked-package bytes.
// The required inline typed refusal makes this public result larger than its
// incomplete case; changing the variant to a box would change its API.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckedPackageDispatchResult {
    /// A `filament.checked-package/v2` package admitted by the V2 reader.
    AdmittedV2(Box<CheckedPackageV2>),
    /// The input is invalid for its selected version, or selects none.
    Refused(CheckedPackageRefusal),
    /// The input exceeded a caller limit before a conclusion.
    Incomplete(CheckedPackageIncomplete),
    /// The reader's operation catalog is unreadable; no input was judged.
    CatalogUnavailable(super::v2::CatalogReadError),
    /// Bounded execution stopped without deciding validity.
    Stopped(filament_exact::Stop),
}

/// Reads `contract_version` from borrowed source bytes after strict syntax and
/// canonical checks, then either admits the current contract or refuses any
/// other version with a typed
/// [`super::shared::CheckedPackageRefusalCode::UnknownContractVersion`] code. This is a
/// refusal control, not a compatibility layer: it never relabels or widens
/// the admitted contract.
pub fn read_checked_package(
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    evidence: &CheckedPackageEvidence,
) -> CheckedPackageDispatchResult {
    match CheckedPackageV2::read(bytes, limits, evidence) {
        CheckedPackageV2ReadResult::Admitted(package) => {
            CheckedPackageDispatchResult::AdmittedV2(package)
        }
        CheckedPackageV2ReadResult::Refused(refusal) => {
            CheckedPackageDispatchResult::Refused(refusal)
        }
        CheckedPackageV2ReadResult::Incomplete(incomplete) => {
            CheckedPackageDispatchResult::Incomplete(incomplete)
        }
        CheckedPackageV2ReadResult::CatalogUnavailable(error) => {
            CheckedPackageDispatchResult::CatalogUnavailable(error)
        }
        CheckedPackageV2ReadResult::Stopped(stop) => CheckedPackageDispatchResult::Stopped(stop),
    }
}

/// Reads a strict checked package and binds its selected definitions to the
/// caller's catalog.
///
/// The operation catalog remains authoritative for operation-law roles. The
/// supplied catalog admits extension selections and distinguishes profile
/// identities from unsupported lock-only selections. If a paired operation
/// law is itself outside its operation role, that more specific mismatch is
/// retained at the operation-law definition. For an operation-law refusal, a
/// catalog-only structural pass skips the lock join internally so the caller's
/// catalog can classify the lock row; that structural package is never
/// returned as admitted.
pub fn read_checked_package_with_catalog(
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    evidence: &CheckedPackageEvidence,
    catalog: &DefinitionCatalog,
) -> CheckedPackageDispatchResult {
    let mut budget = NativeJoinBudget::for_reader(limits);
    match read_checked_package_with_catalog_and_budget(
        bytes,
        limits,
        evidence,
        catalog,
        &mut budget,
    ) {
        CheckedPackageBudgetedDispatchResult::AdmittedV2(package) => {
            CheckedPackageDispatchResult::AdmittedV2(package)
        }
        CheckedPackageBudgetedDispatchResult::Refused(refusal) => {
            CheckedPackageDispatchResult::Refused(refusal)
        }
        CheckedPackageBudgetedDispatchResult::Incomplete(incomplete) => {
            CheckedPackageDispatchResult::Incomplete(incomplete)
        }
        CheckedPackageBudgetedDispatchResult::CatalogUnavailable(error) => {
            CheckedPackageDispatchResult::CatalogUnavailable(error)
        }
        CheckedPackageBudgetedDispatchResult::Stopped(stop) => {
            CheckedPackageDispatchResult::Stopped(stop)
        }
    }
}

/// Reads a strict checked package against the caller's definition catalog.
/// The strict admission and any catalog-only structural fallback share the
/// caller's bounds, cancellation and live storage owner.
#[implements("FR-038-AC-495")]
pub fn read_checked_package_with_catalog_and_budget(
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    evidence: &CheckedPackageEvidence,
    catalog: &DefinitionCatalog,
    budget: &mut NativeJoinBudget,
) -> CheckedPackageBudgetedDispatchResult {
    let strict = read_checked_package_with_budget(bytes, limits, evidence, budget);
    match strict {
        CheckedPackageBudgetedDispatchResult::AdmittedV2(package) => {
            match catalog_refusal(&package, catalog, budget.bounds(), budget.storage()) {
                Ok(None) => CheckedPackageBudgetedDispatchResult::AdmittedV2(package),
                Ok(Some(refusal)) => CheckedPackageBudgetedDispatchResult::Refused(refusal),
                Err(stop) => CheckedPackageBudgetedDispatchResult::Stopped(stop),
            }
        }
        CheckedPackageBudgetedDispatchResult::Refused(refusal)
            if matches!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::OperationLawUnselected)
            ) =>
        {
            match CheckedPackageV2::read_catalog_bound_structural_with_budget(
                bytes, limits, evidence, budget,
            ) {
                CheckedPackageV2BudgetedReadResult::Admitted(package) => {
                    match catalog_refusal(&package, catalog, budget.bounds(), budget.storage()) {
                        Ok(None) => CheckedPackageBudgetedDispatchResult::Refused(refusal),
                        Ok(Some(found)) => CheckedPackageBudgetedDispatchResult::Refused(found),
                        Err(stop) => CheckedPackageBudgetedDispatchResult::Stopped(stop),
                    }
                }
                // The fallback only classifies the strict refusal. A
                // fallback that refuses or reaches a cap leaves the strict
                // verdict in place; only a stop ends the read without one.
                CheckedPackageV2BudgetedReadResult::Refused(_)
                | CheckedPackageV2BudgetedReadResult::Incomplete(_)
                | CheckedPackageV2BudgetedReadResult::CatalogUnavailable(_) => {
                    CheckedPackageBudgetedDispatchResult::Refused(refusal)
                }
                CheckedPackageV2BudgetedReadResult::Stopped(stop) => {
                    CheckedPackageBudgetedDispatchResult::Stopped(stop)
                }
            }
        }
        other => other,
    }
}

fn catalog_refusal(
    package: &CheckedPackageV2,
    catalog: &DefinitionCatalog,
    bounds: &Bounds,
    storage: &StorageBudget,
) -> Result<Option<CheckedPackageRefusal>, Stop> {
    let mut operation_laws = LeasedVec::with_capacity(storage, 0)?;
    for node in package.graph().nodes() {
        bounds.poll()?;
        if let super::v2::CheckedTerm::Application { operation, .. } = node.resolved_body() {
            if let Ok(definitions) = operation.law_definitions() {
                for definition in definitions {
                    bounds.poll()?;
                    operation_laws.push(definition)?;
                }
            }
        }
    }
    operation_laws.sort_by(|left, right| left.cmp(right));
    let mut seen = LeasedVec::with_capacity(storage, 0)?;

    for (index, definition) in package.lock().definition_selections.iter().enumerate() {
        bounds.poll()?;
        if catalog.is_selection(definition) {
            if seen.contains(&definition) {
                return definition_refusal(
                    index,
                    CheckedPackageRefusalCause::WrongSelectionRole,
                    bounds,
                    storage,
                )
                .map(Some);
            }
            seen.push(definition)?;
        }
        let operation_law = operation_laws.binary_search(&definition).is_ok();
        if let Some(cause) = catalog_selection_cause(definition, operation_law, catalog) {
            return definition_refusal(index, cause, bounds, storage).map(Some);
        }
    }
    Ok(None)
}

fn catalog_selection_cause(
    definition: &super::shared::CheckedArtifactRef,
    operation_law: bool,
    catalog: &DefinitionCatalog,
) -> Option<CheckedPackageRefusalCause> {
    if catalog.is_selection(definition) {
        return None;
    }
    if catalog.is_profile(definition) || (operation_law && catalog.is_extension(definition)) {
        return Some(CheckedPackageRefusalCause::WrongSelectionRole);
    }
    if operation_law || catalog.is_extension(definition) {
        return None;
    }
    Some(CheckedPackageRefusalCause::UnsupportedSelection)
}

fn definition_refusal(
    index: usize,
    cause: CheckedPackageRefusalCause,
    bounds: &Bounds,
    owner: &StorageBudget,
) -> Result<CheckedPackageRefusal, Stop> {
    const PREFIX: &str = "/lock/definition_selections/";
    let digits = if index == 0 {
        1
    } else {
        index.ilog10() as usize + 1
    };
    let bytes = PREFIX.len() + digits;
    bounds.poll()?;
    let pointer_storage = owner.reserve(bytes as u64)?;
    let mut pointer = String::new();
    pointer.try_reserve_exact(bytes).map_err(|_| {
        Stop::Physical(PhysicalStop::Allocation {
            requested_bytes: bytes,
        })
    })?;
    use std::fmt::Write;
    pointer.push_str(PREFIX);
    write!(&mut pointer, "{index}").expect("String formatting cannot fail");
    let pointer = JsonPointer::from_admitted_escaped(pointer, pointer_storage, bounds, owner)?;
    let storage = owner
        .reserve(std::mem::size_of::<super::shared::CheckedPackageRefusalLocation>() as u64)?;
    CheckedPackageRefusal::try_new(RefusalFields {
        code: CheckedPackageRefusalCode::UnknownProfile,
        path: Some(pointer),
        cause: Some(cause),
        locus: None,
        contract_version: None,
        document_pointer: None,
    })?
    .retain_storage(storage, bounds, owner)
}

/// Reads a strict package with opaque value-law definitions.
///
/// Operation and law roles remain catalog checked. For value-law roles this
/// entry admits an otherwise unknown `{authority, identity}` pair only when
/// the exact pair is present in `lock.definition_selections`; the pair is
/// retained unchanged in the admitted package. Use [`read_checked_package`]
/// when the caller requires the catalogued law definition.
pub fn read_checked_package_structural(
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    evidence: &CheckedPackageEvidence,
) -> CheckedPackageDispatchResult {
    match CheckedPackageV2::read_structural(bytes, limits, evidence) {
        CheckedPackageV2ReadResult::Admitted(package) => {
            CheckedPackageDispatchResult::AdmittedV2(package)
        }
        CheckedPackageV2ReadResult::Refused(refusal) => {
            CheckedPackageDispatchResult::Refused(refusal)
        }
        CheckedPackageV2ReadResult::Incomplete(incomplete) => {
            CheckedPackageDispatchResult::Incomplete(incomplete)
        }
        CheckedPackageV2ReadResult::CatalogUnavailable(error) => {
            CheckedPackageDispatchResult::CatalogUnavailable(error)
        }
        CheckedPackageV2ReadResult::Stopped(stop) => CheckedPackageDispatchResult::Stopped(stop),
    }
}

/// Reads a strict checked package against the caller's definition catalog
/// under kernel value, cancellation, and live storage bounds, without a work
/// counter. A stop remains distinct from a validation refusal.
pub fn read_checked_package_with_catalog_bounded(
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    evidence: &CheckedPackageEvidence,
    catalog: &DefinitionCatalog,
    bounds: &filament_exact::Bounds,
    storage: &filament_exact::StorageBudget,
) -> CheckedPackageDispatchResult {
    match read_checked_package_bounded(bytes, limits, evidence, bounds, storage) {
        CheckedPackageDispatchResult::AdmittedV2(package) => {
            match catalog_refusal(&package, catalog, bounds, storage) {
                Ok(None) => CheckedPackageDispatchResult::AdmittedV2(package),
                Ok(Some(refusal)) => CheckedPackageDispatchResult::Refused(refusal),
                Err(stop) => CheckedPackageDispatchResult::Stopped(stop),
            }
        }
        CheckedPackageDispatchResult::Refused(refusal)
            if matches!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::OperationLawUnselected)
            ) =>
        {
            match CheckedPackageV2::read_catalog_bound_structural_bounded(
                bytes, limits, evidence, bounds, storage,
            ) {
                CheckedPackageV2BudgetedReadResult::Admitted(package) => {
                    match catalog_refusal(&package, catalog, bounds, storage) {
                        Ok(None) => CheckedPackageDispatchResult::Refused(refusal),
                        Ok(Some(found)) => CheckedPackageDispatchResult::Refused(found),
                        Err(stop) => CheckedPackageDispatchResult::Stopped(stop),
                    }
                }
                CheckedPackageV2BudgetedReadResult::Refused(_)
                | CheckedPackageV2BudgetedReadResult::Incomplete(_)
                | CheckedPackageV2BudgetedReadResult::CatalogUnavailable(_) => {
                    CheckedPackageDispatchResult::Refused(refusal)
                }
                CheckedPackageV2BudgetedReadResult::Stopped(stop) => {
                    CheckedPackageDispatchResult::Stopped(stop)
                }
            }
        }
        other => other,
    }
}

/// [`read_checked_package`] under the caller's budget: the budgeted V2 read,
/// with each variant mapped one to one. There is no V1 branch.
pub fn read_checked_package_with_budget(
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    evidence: &CheckedPackageEvidence,
    budget: &mut NativeJoinBudget,
) -> CheckedPackageBudgetedDispatchResult {
    match CheckedPackageV2::read_with_budget(bytes, limits, evidence, budget) {
        CheckedPackageV2BudgetedReadResult::Admitted(package) => {
            CheckedPackageBudgetedDispatchResult::AdmittedV2(package)
        }
        CheckedPackageV2BudgetedReadResult::Refused(refusal) => {
            CheckedPackageBudgetedDispatchResult::Refused(refusal)
        }
        CheckedPackageV2BudgetedReadResult::Incomplete(incomplete) => {
            CheckedPackageBudgetedDispatchResult::Incomplete(incomplete)
        }
        CheckedPackageV2BudgetedReadResult::CatalogUnavailable(error) => {
            CheckedPackageBudgetedDispatchResult::CatalogUnavailable(error)
        }
        CheckedPackageV2BudgetedReadResult::Stopped(stop) => {
            CheckedPackageBudgetedDispatchResult::Stopped(stop)
        }
    }
}

/// Reads a strict checked package under the caller's value, cancellation, and
/// live storage bounds. Validation refusals and bounded execution stops remain
/// separate variants in [`CheckedPackageDispatchResult`].
#[implements("FR-038-AC-495")]
pub fn read_checked_package_bounded(
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    evidence: &CheckedPackageEvidence,
    bounds: &filament_exact::Bounds,
    storage: &filament_exact::StorageBudget,
) -> CheckedPackageDispatchResult {
    match CheckedPackageV2::read_with_budget_bounded(bytes, limits, evidence, bounds, storage) {
        CheckedPackageV2BudgetedReadResult::Admitted(package) => {
            CheckedPackageDispatchResult::AdmittedV2(package)
        }
        CheckedPackageV2BudgetedReadResult::Refused(refusal) => {
            CheckedPackageDispatchResult::Refused(refusal)
        }
        CheckedPackageV2BudgetedReadResult::Incomplete(incomplete) => {
            CheckedPackageDispatchResult::Incomplete(incomplete)
        }
        CheckedPackageV2BudgetedReadResult::CatalogUnavailable(error) => {
            CheckedPackageDispatchResult::CatalogUnavailable(error)
        }
        CheckedPackageV2BudgetedReadResult::Stopped(stop) => {
            CheckedPackageDispatchResult::Stopped(stop)
        }
    }
}

#[cfg(test)]
mod catalog_selection_tests {
    use super::*;
    use ix_trace_rs::trace;

    #[test]
    #[trace("FR-038-AC-495")]
    fn known_selection_is_admitted_without_becoming_a_profile_or_extension() {
        let definition = super::super::shared::CheckedArtifactRef {
            authority: "agent-ix".into(),
            identity: "filament.value.complete/v1".into(),
        };
        let mut catalog = DefinitionCatalog::new();
        catalog.insert_selection(definition.clone());

        assert!(catalog_selection_cause(&definition, false, &catalog).is_none());
        assert!(!catalog.is_profile(&definition));
        assert!(!catalog.is_extension(&definition));
    }
}

#[cfg(test)]
mod bounded_reader_tests {
    use super::*;
    use filament_exact::{Bounds, Cancel, CancelCause, StorageBudget, StorageClass, ValueLimits};
    use ix_trace_rs::trace;

    fn bounds(cancel: Cancel) -> Bounds {
        Bounds::new(
            ValueLimits {
                integer_bits: 1024,
                decimal_digits: 1024,
                scale_expansion: 1024,
                text_input_bytes: 1024,
                text_scalars: 1024,
                normalized_scalars: 1024,
                unit_edges: 1024,
                value_occurrences: 1024,
            },
            cancel,
        )
    }

    #[test]
    #[trace("FR-038-AC-495")]
    fn bounded_reader_keeps_validation_refusal_distinct_from_stop() {
        let evidence = CheckedPackageEvidence::new();
        let limits = CheckedPackageReadLimits::bounded();
        let bytes = b"{}";
        let storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
        let uncancelled = bounds(Cancel::new());
        let refused =
            read_checked_package_bounded(bytes, limits, &evidence, &uncancelled, &storage);
        assert!(matches!(refused, CheckedPackageDispatchResult::Refused(_)));

        let cancel = Cancel::new();
        cancel.cancel(CancelCause::Requested);
        let stopped =
            read_checked_package_bounded(bytes, limits, &evidence, &bounds(cancel), &storage);
        assert!(matches!(
            stopped,
            CheckedPackageDispatchResult::Stopped(Stop::Cancelled { .. })
        ));

        let catalog = DefinitionCatalog::new();
        let catalog_refused = read_checked_package_with_catalog_bounded(
            bytes,
            limits,
            &evidence,
            &catalog,
            &uncancelled,
            &storage,
        );
        assert!(matches!(
            catalog_refused,
            CheckedPackageDispatchResult::Refused(_)
        ));
        let catalog_cancel = Cancel::new();
        catalog_cancel.cancel(CancelCause::Requested);
        let catalog_stopped = read_checked_package_with_catalog_bounded(
            bytes,
            limits,
            &evidence,
            &catalog,
            &bounds(catalog_cancel),
            &storage,
        );
        assert!(matches!(
            catalog_stopped,
            CheckedPackageDispatchResult::Stopped(Stop::Cancelled { .. })
        ));
    }
}
