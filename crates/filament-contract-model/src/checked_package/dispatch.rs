//! Exact I04 contract-version refusal on the direct V2 byte reader.

use super::definition_catalog::DefinitionCatalog;
use super::evidence::CheckedPackageEvidence;
use super::shared::{
    CheckedPackageIncomplete, CheckedPackageReadLimits, CheckedPackageRefusal,
    CheckedPackageRefusalCause, CheckedPackageRefusalCode, JsonPointer, RefusalFields,
};
use super::v2::{
    CheckedPackageBudgetedDispatchResult, CheckedPackageV2, CheckedPackageV2BudgetedReadResult,
    CheckedPackageV2ReadResult, NativeJoinBudget,
};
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
    /// The host refused an allocation the read needed; no input was judged.
    HostAllocationFailed(super::v2::CheckedPackageHostAllocationFailed),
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
        CheckedPackageV2ReadResult::HostAllocationFailed(failure) => {
            CheckedPackageDispatchResult::HostAllocationFailed(failure)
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
        CheckedPackageBudgetedDispatchResult::BudgetIncomplete(incomplete) => {
            match incomplete.denied.resource {
                super::v2::PackageReadResource::Work => {
                    CheckedPackageDispatchResult::Incomplete(CheckedPackageIncomplete {
                        limit_kind: super::shared::CheckedPackageLimit::Work,
                        limit: incomplete.limit,
                        consumed: incomplete.consumed,
                        path: incomplete.path,
                    })
                }
                super::v2::PackageReadResource::ReadStorage => {
                    CheckedPackageDispatchResult::Stopped(filament_exact::Stop::Physical(
                        filament_exact::PhysicalStop::WorkspaceLimit {
                            class: filament_exact::StorageClass::Workspace,
                            bound: incomplete.limit,
                            requested: filament_exact::Needed::Exact(incomplete.consumed),
                        },
                    ))
                }
            }
        }
        CheckedPackageBudgetedDispatchResult::Exhausted(exhausted) => {
            match exhausted.denied.resource {
                super::v2::PackageReadResource::Work => {
                    CheckedPackageDispatchResult::Incomplete(CheckedPackageIncomplete {
                        limit_kind: super::shared::CheckedPackageLimit::Work,
                        limit: exhausted.configured_bound,
                        consumed: budget.consumed().work.saturating_add(
                            u64::try_from(exhausted.denied.amount).unwrap_or(u64::MAX),
                        ),
                        path: None,
                    })
                }
                super::v2::PackageReadResource::ReadStorage => {
                    CheckedPackageDispatchResult::Stopped(filament_exact::Stop::Physical(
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
        CheckedPackageBudgetedDispatchResult::CatalogUnavailable(error) => {
            CheckedPackageDispatchResult::CatalogUnavailable(error)
        }
        CheckedPackageBudgetedDispatchResult::HostAllocationFailed(failure) => {
            CheckedPackageDispatchResult::HostAllocationFailed(failure)
        }
        CheckedPackageBudgetedDispatchResult::Stopped(stop) => {
            CheckedPackageDispatchResult::Stopped(stop)
        }
    }
}

/// Reads a strict checked package against the caller's definition catalog
/// while charging both the strict admission and any catalog-only structural
/// fallback to the same caller-owned budget.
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
            catalog_refusal(&package, catalog).map_or(
                CheckedPackageBudgetedDispatchResult::AdmittedV2(package),
                CheckedPackageBudgetedDispatchResult::Refused,
            )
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
                    catalog_refusal(&package, catalog).map_or(
                        CheckedPackageBudgetedDispatchResult::Refused(refusal),
                        CheckedPackageBudgetedDispatchResult::Refused,
                    )
                }
                CheckedPackageV2BudgetedReadResult::Refused(_) => {
                    CheckedPackageBudgetedDispatchResult::Refused(refusal)
                }
                CheckedPackageV2BudgetedReadResult::Incomplete(incomplete) => {
                    CheckedPackageBudgetedDispatchResult::Incomplete(incomplete)
                }
                CheckedPackageV2BudgetedReadResult::BudgetIncomplete(incomplete) => {
                    CheckedPackageBudgetedDispatchResult::BudgetIncomplete(incomplete)
                }
                CheckedPackageV2BudgetedReadResult::Exhausted(exhausted) => {
                    CheckedPackageBudgetedDispatchResult::Exhausted(exhausted)
                }
                CheckedPackageV2BudgetedReadResult::CatalogUnavailable(error) => {
                    CheckedPackageBudgetedDispatchResult::CatalogUnavailable(error)
                }
                CheckedPackageV2BudgetedReadResult::HostAllocationFailed(failure) => {
                    CheckedPackageBudgetedDispatchResult::HostAllocationFailed(failure)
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
) -> Option<CheckedPackageRefusal> {
    let operation_laws = package
        .graph()
        .nodes()
        .filter_map(|node| match node.resolved_body() {
            super::v2::CheckedTerm::Application { operation, .. } => {
                operation.law_definitions().ok()
            }
            _ => None,
        })
        .flatten()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    let mut seen = std::collections::BTreeSet::new();

    for (index, definition) in package.lock().definition_selections.iter().enumerate() {
        if catalog.is_selection(definition) && !seen.insert(definition.clone()) {
            return Some(definition_refusal(
                index,
                CheckedPackageRefusalCause::WrongSelectionRole,
            ));
        }
        let operation_law = operation_laws.contains(definition);
        if let Some(refusal) = catalog_selection_refusal(index, definition, operation_law, catalog)
        {
            return Some(refusal);
        }
    }
    None
}

fn catalog_selection_refusal(
    index: usize,
    definition: &super::shared::CheckedArtifactRef,
    operation_law: bool,
    catalog: &DefinitionCatalog,
) -> Option<CheckedPackageRefusal> {
    if catalog.is_selection(definition) {
        return None;
    }
    if catalog.is_profile(definition) || (operation_law && catalog.is_extension(definition)) {
        return Some(definition_refusal(
            index,
            CheckedPackageRefusalCause::WrongSelectionRole,
        ));
    }
    if operation_law || catalog.is_extension(definition) {
        return None;
    }
    Some(definition_refusal(
        index,
        CheckedPackageRefusalCause::UnsupportedSelection,
    ))
}

fn definition_refusal(index: usize, cause: CheckedPackageRefusalCause) -> CheckedPackageRefusal {
    CheckedPackageRefusal::new(RefusalFields {
        code: CheckedPackageRefusalCode::UnknownProfile,
        path: Some(
            JsonPointer::root()
                .key("lock")
                .key("definition_selections")
                .index(index),
        ),
        cause: Some(cause),
        locus: None,
        contract_version: None,
        document_pointer: None,
    })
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
        CheckedPackageV2ReadResult::HostAllocationFailed(failure) => {
            CheckedPackageDispatchResult::HostAllocationFailed(failure)
        }
        CheckedPackageV2ReadResult::Stopped(stop) => CheckedPackageDispatchResult::Stopped(stop),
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
        CheckedPackageV2BudgetedReadResult::BudgetIncomplete(incomplete) => {
            CheckedPackageBudgetedDispatchResult::BudgetIncomplete(incomplete)
        }
        CheckedPackageV2BudgetedReadResult::Exhausted(exhausted) => {
            CheckedPackageBudgetedDispatchResult::Exhausted(exhausted)
        }
        CheckedPackageV2BudgetedReadResult::CatalogUnavailable(error) => {
            CheckedPackageBudgetedDispatchResult::CatalogUnavailable(error)
        }
        CheckedPackageV2BudgetedReadResult::HostAllocationFailed(failure) => {
            CheckedPackageBudgetedDispatchResult::HostAllocationFailed(failure)
        }
        CheckedPackageV2BudgetedReadResult::Stopped(stop) => {
            CheckedPackageBudgetedDispatchResult::Stopped(stop)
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

        assert!(catalog_selection_refusal(0, &definition, false, &catalog).is_none());
        assert!(!catalog.is_profile(&definition));
        assert!(!catalog.is_extension(&definition));
    }
}
