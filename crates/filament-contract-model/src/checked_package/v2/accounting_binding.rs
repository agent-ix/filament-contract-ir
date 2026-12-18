// SPDX-License-Identifier: AGPL-3.0-or-later
//! The required accounting binding of the checked-package envelope.

use super::{
    stage_storage::{self, Path, Refusal, Site},
    CheckedArtifactRef, CheckedPackageLock, CheckedPackageRefusalCause as Cause,
    CheckedPackageRefusalCode as Code, CheckedSelection, CheckedSelectionRole, NativeJoinBudget,
    PackageReadStage, TermNode, ValidationFailure, WorkMeter,
};
use ix_trace_rs::implements;

/// The sole admitted checked-package wire version.
pub const CHECKED_PACKAGE: &str = "filament.checked-package/v3";
/// The accounting identity required by the admitted package format.
pub const ACCOUNTING_POLICY: &str = "filament.value.accounting/v2";

const ACCOUNTING_AUTHORITY: &str = "agent-ix";

/// Check the binding before any retained identity or graph authority is built.
#[implements("FR-038-AC-688")]
pub(super) fn check_wire_binding(
    root: TermNode<'_>,
    budget: &mut NativeJoinBudget,
) -> Result<(), ValidationFailure> {
    let at = Path::root().key("accounting_policy");
    let cause = match root.get("accounting_policy") {
        None => Cause::MissingMember,
        Some(value) => match value.as_str() {
            Some(ACCOUNTING_POLICY) => return Ok(()),
            Some(_) => Cause::InvalidValue,
            None => Cause::WrongValueKind,
        },
    };
    Err(refuse_binding(budget, at, Code::MalformedWire, cause))
}

#[implements("FR-038-AC-688")]
pub(super) fn check_lock(
    lock: &CheckedPackageLock,
    budget: &mut NativeJoinBudget,
) -> Result<(), ValidationFailure> {
    let lock_at = Path::root().key("lock");
    if lock.edition.role == CheckedSelectionRole::ExecutionAccounting {
        return Err(refuse_binding(
            budget,
            lock_at.key("edition").key("role"),
            Code::InvalidPackage,
            Cause::WrongSelectionRole,
        ));
    }
    let at = lock_at.key("profile_selections");
    let mut selected = false;
    for (index, definition) in accounting_selections(lock) {
        let row_at = at.index(index);
        if selected {
            return Err(refuse_binding(
                budget,
                row_at,
                Code::InvalidPackage,
                Cause::ConflictingDefinition,
            ));
        }
        selected = true;
        for (member, actual, required) in [
            (
                "authority",
                definition.authority.as_ref(),
                ACCOUNTING_AUTHORITY,
            ),
            ("identity", definition.identity.as_ref(), ACCOUNTING_POLICY),
        ] {
            if actual != required {
                return Err(refuse_binding(
                    budget,
                    row_at.key("definition").key(member),
                    Code::MalformedWire,
                    Cause::InvalidValue,
                ));
            }
        }
    }
    if !selected {
        return Err(refuse_binding(
            budget,
            at,
            Code::MalformedWire,
            Cause::MissingMember,
        ));
    }
    Ok(())
}

fn refuse_binding(
    budget: &mut NativeJoinBudget,
    at: Path<'_>,
    code: Code,
    cause: Cause,
) -> ValidationFailure {
    stage_storage::refuse(
        &mut WorkMeter::over(budget),
        &Site::new(PackageReadStage::WireDecode, 0, "wire", at),
        Refusal::new(code, at).because(cause),
    )
}

fn accounting_selections(
    lock: &CheckedPackageLock,
) -> impl Iterator<Item = (usize, &CheckedArtifactRef)> {
    lock.profile_selections
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.role == CheckedSelectionRole::ExecutionAccounting)
        .map(|(index, entry)| (index, &entry.definition))
}

/// Bind a producer-owned lock to the required accounting identity.
///
/// A matching existing selection is retained at its original position. A
/// missing selection is appended. Invalid or repeated selections are refused.
pub fn bind_checked_package_lock(
    lock: &mut CheckedPackageLock,
) -> Result<(), filament_canonical::Error> {
    if lock_needs_selection(lock)? {
        lock.profile_selections.push(CheckedSelection {
            role: CheckedSelectionRole::ExecutionAccounting,
            definition: CheckedArtifactRef {
                authority: ACCOUNTING_AUTHORITY.into(),
                identity: ACCOUNTING_POLICY.into(),
            },
        });
    }
    Ok(())
}

pub(super) fn lock_needs_selection(
    lock: &CheckedPackageLock,
) -> Result<bool, filament_canonical::Error> {
    let mut selections = accounting_selections(lock);
    let first = selections.next();
    if lock.edition.role == CheckedSelectionRole::ExecutionAccounting
        || first.is_some_and(|(_, definition)| {
            definition.authority.as_ref() != ACCOUNTING_AUTHORITY
                || definition.identity.as_ref() != ACCOUNTING_POLICY
        })
        || selections.next().is_some()
    {
        return Err(filament_canonical::Error::Internal {
            invariant: "checked-package requires one matching execution accounting selection",
        });
    }
    Ok(first.is_none())
}
