// SPDX-License-Identifier: AGPL-3.0-or-later
//! The two closed package envelopes over the shared checked graph.

use super::{
    stage_storage::{self, Path, Refusal, Site},
    CheckedArtifactRef, CheckedPackageLockV2, CheckedPackageRefusalCause as Cause,
    CheckedPackageRefusalCode as Code, CheckedSelection, CheckedSelectionRole, NativeJoinBudget,
    PackageReadStage, TermNode, ValidationFailure, WorkMeter, CHECKED_PACKAGE_V2,
};

/// The package wire version that binds execution to accounting V2.
pub const CHECKED_PACKAGE_V3: &str = "filament.checked-package/v3";
/// The accounting identity bound by the original package version.
pub const PACKAGE_ACCOUNTING_V1: &str = "filament.value.accounting/v1";
/// The accounting identity bound by the successor package version.
pub const PACKAGE_ACCOUNTING_V2: &str = "filament.value.accounting/v2";

const ACCOUNTING_AUTHORITY: &str = "agent-ix";
const ACCOUNTING_ROLE: &str = "execution_accounting";

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum PackageVersion {
    V2,
    V3,
}

impl PackageVersion {
    #[ix_trace_rs::string_edge]
    pub(super) fn from_wire(version: &str) -> Option<Self> {
        match version {
            CHECKED_PACKAGE_V2 => Some(Self::V2),
            CHECKED_PACKAGE_V3 => Some(Self::V3),
            _ => None,
        }
    }

    pub(super) const fn as_wire(self) -> &'static str {
        match self {
            Self::V2 => CHECKED_PACKAGE_V2,
            Self::V3 => CHECKED_PACKAGE_V3,
        }
    }

    pub(super) const fn accounting_policy(self) -> &'static str {
        match self {
            Self::V2 => PACKAGE_ACCOUNTING_V1,
            Self::V3 => PACKAGE_ACCOUNTING_V2,
        }
    }

    /// Check the binding before any retained identity or graph authority is built.
    pub(super) fn check_wire_binding(
        self,
        root: TermNode<'_>,
        budget: &mut NativeJoinBudget,
    ) -> Result<(), ValidationFailure> {
        let policy_at = Path::root().key("accounting_policy");
        if self == Self::V3 {
            match root.get("accounting_policy") {
                None => {
                    return Err(refuse_binding(
                        budget,
                        policy_at,
                        Code::MalformedWire,
                        Cause::MissingMember,
                    ));
                }
                Some(value) => match value.as_str() {
                    Some(PACKAGE_ACCOUNTING_V2) => {}
                    Some(PACKAGE_ACCOUNTING_V1) => {
                        return Err(refuse_binding(
                            budget,
                            policy_at,
                            Code::InvalidPackage,
                            Cause::InvalidValue,
                        ));
                    }
                    Some(value) if !value.is_empty() => {
                        return Err(refuse_binding(
                            budget,
                            policy_at,
                            Code::InvalidPackage,
                            Cause::UnsupportedSelection,
                        ));
                    }
                    Some(_) => {
                        return Err(refuse_binding(
                            budget,
                            policy_at,
                            Code::MalformedWire,
                            Cause::InvalidValue,
                        ));
                    }
                    None => {
                        return Err(refuse_binding(
                            budget,
                            policy_at,
                            Code::MalformedWire,
                            Cause::WrongValueKind,
                        ));
                    }
                },
            }
        }

        // The role belongs to one row of the successor profile selections.
        // The independently typed lock is shared by both formats, so enforce
        // the selected format's role vocabulary before decoding that lock.
        let Some(lock) = root.get("lock") else {
            return Ok(());
        };
        let lock_at = Path::root().key("lock");
        let has_accounting_role = |selection: TermNode<'_>| {
            selection.get("role").and_then(TermNode::as_str) == Some(ACCOUNTING_ROLE)
        };
        if lock.get("edition").is_some_and(has_accounting_role) {
            let at = lock_at.key("edition").key("role");
            return Err(self.refuse_role(budget, at));
        }
        if self == Self::V2 {
            if let Some(rows) = lock.get("profile_selections").and_then(TermNode::items) {
                let at = lock_at.key("profile_selections");
                for (index, row) in rows.enumerate() {
                    if has_accounting_role(row) {
                        return Err(self.refuse_role(budget, at.index(index).key("role")));
                    }
                }
            }
        }
        Ok(())
    }

    fn refuse_role(self, budget: &mut NativeJoinBudget, at: Path<'_>) -> ValidationFailure {
        match self {
            // An unrecognized enum value in the legacy role is malformed wire.
            Self::V2 => stage_storage::refuse(
                &mut WorkMeter::over(budget),
                &Site::new(PackageReadStage::WireDecode, 0, "wire", at),
                Refusal::new(Code::MalformedWire, at),
            ),
            Self::V3 => refuse_binding(budget, at, Code::InvalidPackage, Cause::WrongSelectionRole),
        }
    }

    pub(super) fn check_lock(
        self,
        lock: &CheckedPackageLockV2,
        budget: &mut NativeJoinBudget,
    ) -> Result<(), ValidationFailure> {
        if self == Self::V2 {
            return Ok(());
        }
        let at = Path::root().key("lock").key("profile_selections");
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
            if definition.authority.as_ref() != ACCOUNTING_AUTHORITY {
                return Err(refuse_binding(
                    budget,
                    row_at.key("definition").key("authority"),
                    Code::InvalidPackage,
                    Cause::UnsupportedSelection,
                ));
            }
            match definition.identity.as_ref() {
                PACKAGE_ACCOUNTING_V2 => {}
                PACKAGE_ACCOUNTING_V1 => {
                    return Err(refuse_binding(
                        budget,
                        row_at.key("definition").key("identity"),
                        Code::InvalidPackage,
                        Cause::ConflictingDefinition,
                    ));
                }
                _ => {
                    return Err(refuse_binding(
                        budget,
                        row_at.key("definition").key("identity"),
                        Code::InvalidPackage,
                        Cause::UnsupportedSelection,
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
    lock: &CheckedPackageLockV2,
) -> impl Iterator<Item = (usize, &CheckedArtifactRef)> {
    lock.profile_selections
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.role == CheckedSelectionRole::ExecutionAccounting)
        .map(|(index, entry)| (index, &entry.definition))
}

pub(super) fn has_accounting_selection(lock: &CheckedPackageLockV2) -> bool {
    lock.edition.role == CheckedSelectionRole::ExecutionAccounting
        || accounting_selections(lock).next().is_some()
}

/// Binds a producer-owned lock to the V3 package codec.
///
/// A correct existing selection is retained at its original position. A
/// missing selection is appended. Conflicting selections leave the lock
/// unchanged and are refused.
pub fn bind_checked_package_v3_lock(
    lock: &mut CheckedPackageLockV2,
) -> Result<(), filament_canonical::Error> {
    if v3_lock_needs_selection(lock)? {
        lock.profile_selections.push(CheckedSelection {
            role: CheckedSelectionRole::ExecutionAccounting,
            definition: CheckedArtifactRef {
                authority: ACCOUNTING_AUTHORITY.into(),
                identity: PACKAGE_ACCOUNTING_V2.into(),
            },
        });
    }
    Ok(())
}

pub(super) fn v3_lock_needs_selection(
    lock: &CheckedPackageLockV2,
) -> Result<bool, filament_canonical::Error> {
    let mut selections = accounting_selections(lock);
    let first = selections.next();
    if lock.edition.role == CheckedSelectionRole::ExecutionAccounting
        || first.is_some_and(|(_, definition)| {
            definition.authority.as_ref() != ACCOUNTING_AUTHORITY
                || definition.identity.as_ref() != PACKAGE_ACCOUNTING_V2
        })
        || selections.next().is_some()
    {
        return Err(filament_canonical::Error::Internal {
            invariant: "checked-package V3 requires one matching execution accounting selection",
        });
    }
    Ok(first.is_none())
}
