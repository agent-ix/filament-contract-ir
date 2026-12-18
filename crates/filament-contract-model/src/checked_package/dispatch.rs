//! Admission entry points for the sole checked-package wire format.

use super::definition_catalog::DefinitionCatalog;
use super::evidence::CheckedPackageEvidence;
use super::shared::{CheckedPackageIncomplete, CheckedPackageReadLimits, CheckedPackageRefusal};
use super::v2::{
    CheckedPackage, CheckedPackageBudgetedDispatchResult, CheckedPackageBudgetedReadResult,
    CheckedPackageReadResult, NativeJoinBudget,
};
use ix_trace_rs::implements;

/// The closed result of dispatching untrusted checked-package bytes.
// The required inline typed refusal makes this public result larger than its
// incomplete case; changing the variant to a box would change its API.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckedPackageDispatchResult {
    /// A complete `filament.checked-package/v3` package admitted by the strict reader.
    AdmittedV2(Box<CheckedPackage>),
    /// The input fails strict admission.
    Refused(CheckedPackageRefusal),
    /// The input exceeded a caller limit before a conclusion.
    Incomplete(CheckedPackageIncomplete),
    /// The reader's operation catalog is unreadable; no input was judged.
    CatalogUnavailable(super::v2::CatalogReadError),
    /// The host refused an allocation the read needed; no input was judged.
    HostAllocationFailed(super::v2::CheckedPackageHostAllocationFailed),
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
    to_dispatch(CheckedPackage::read(bytes, limits, evidence))
}

fn to_dispatch(result: CheckedPackageReadResult) -> CheckedPackageDispatchResult {
    match result {
        CheckedPackageReadResult::Admitted(package) => {
            CheckedPackageDispatchResult::AdmittedV2(package)
        }
        CheckedPackageReadResult::Refused(refusal) => {
            CheckedPackageDispatchResult::Refused(refusal)
        }
        CheckedPackageReadResult::Incomplete(incomplete) => {
            CheckedPackageDispatchResult::Incomplete(incomplete)
        }
        CheckedPackageReadResult::CatalogUnavailable(error) => {
            CheckedPackageDispatchResult::CatalogUnavailable(error)
        }
        CheckedPackageReadResult::HostAllocationFailed(failure) => {
            CheckedPackageDispatchResult::HostAllocationFailed(failure)
        }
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
    let mut budget = NativeJoinBudget::new(limits.work, u64::MAX).with_read_storage_limit(u64::MAX);
    let outcome =
        CheckedPackage::read_catalog_with_budget(bytes, limits, evidence, catalog, &mut budget);
    to_dispatch(CheckedPackage::unbudgeted_result(outcome, limits, &budget))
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
    to_budgeted_dispatch(CheckedPackage::read_catalog_with_budget(
        bytes, limits, evidence, catalog, budget,
    ))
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
    to_dispatch(CheckedPackage::read_structural(bytes, limits, evidence))
}

/// [`read_checked_package`] under the caller's budget.
pub fn read_checked_package_with_budget(
    bytes: &[u8],
    limits: CheckedPackageReadLimits,
    evidence: &CheckedPackageEvidence,
    budget: &mut NativeJoinBudget,
) -> CheckedPackageBudgetedDispatchResult {
    to_budgeted_dispatch(CheckedPackage::read_with_budget(
        bytes, limits, evidence, budget,
    ))
}

fn to_budgeted_dispatch(
    result: CheckedPackageBudgetedReadResult,
) -> CheckedPackageBudgetedDispatchResult {
    match result {
        CheckedPackageBudgetedReadResult::Admitted(package) => {
            CheckedPackageBudgetedDispatchResult::AdmittedV2(package)
        }
        CheckedPackageBudgetedReadResult::Refused(refusal) => {
            CheckedPackageBudgetedDispatchResult::Refused(refusal)
        }
        CheckedPackageBudgetedReadResult::Incomplete(incomplete) => {
            CheckedPackageBudgetedDispatchResult::Incomplete(incomplete)
        }
        CheckedPackageBudgetedReadResult::BudgetIncomplete(incomplete) => {
            CheckedPackageBudgetedDispatchResult::BudgetIncomplete(incomplete)
        }
        CheckedPackageBudgetedReadResult::Exhausted(exhausted) => {
            CheckedPackageBudgetedDispatchResult::Exhausted(exhausted)
        }
        CheckedPackageBudgetedReadResult::CatalogUnavailable(error) => {
            CheckedPackageBudgetedDispatchResult::CatalogUnavailable(error)
        }
        CheckedPackageBudgetedReadResult::HostAllocationFailed(failure) => {
            CheckedPackageBudgetedDispatchResult::HostAllocationFailed(failure)
        }
    }
}
