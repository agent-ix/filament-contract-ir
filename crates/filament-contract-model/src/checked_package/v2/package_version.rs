// SPDX-License-Identifier: AGPL-3.0-or-later
//! The two closed package envelopes over the shared checked graph.

use super::{
    stage_storage::{self, Path, Refusal, Site},
    CheckedArtifactRef, CheckedPackageLockV2, CheckedPackageRefusalCause as Cause,
    CheckedPackageRefusalCode as Code, CheckedSelection, CheckedSelectionRole, NativeJoinBudget,
    PackageReadStage, TermNode, ValidationFailure, WorkMeter, CHECKED_PACKAGE_V2,
};
use serde::{Deserialize, Deserializer};

/// The package wire version that binds execution to accounting V2.
pub const CHECKED_PACKAGE_V3: &str = "filament.checked-package/v3";
/// The accounting identity bound by the original package version.
pub const PACKAGE_ACCOUNTING_V1: &str = "filament.value.accounting/v1";
/// The accounting identity bound by the successor package version.
pub const PACKAGE_ACCOUNTING_V2: &str = "filament.value.accounting/v2";

const ACCOUNTING_AUTHORITY: &str = "agent-ix";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacySelection {
    #[serde(deserialize_with = "legacy_role")]
    role: CheckedSelectionRole,
    definition: CheckedArtifactRef,
}

impl From<LegacySelection> for CheckedSelection {
    fn from(selection: LegacySelection) -> Self {
        Self {
            role: selection.role,
            definition: selection.definition,
        }
    }
}

fn legacy_role<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<CheckedSelectionRole, D::Error> {
    let role = CheckedSelectionRole::deserialize(deserializer)?;
    if role == CheckedSelectionRole::ExecutionAccounting {
        return Err(serde::de::Error::custom(
            "execution accounting is a V3 selection role",
        ));
    }
    Ok(role)
}

pub(super) fn legacy_edition<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<CheckedSelection, D::Error> {
    LegacySelection::deserialize(deserializer).map(Into::into)
}

pub(super) fn legacy_profile_selections<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<CheckedSelection>, D::Error> {
    super::document_de::exact_vec_from::<D, CheckedSelection, LegacySelection>(deserializer)
}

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

        Ok(())
    }

    pub(super) fn check_lock(
        self,
        lock: &CheckedPackageLockV2,
        budget: &mut NativeJoinBudget,
    ) -> Result<(), ValidationFailure> {
        if self == Self::V2 {
            return Ok(());
        }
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
            for (member, value) in [
                ("authority", definition.authority.as_ref()),
                ("identity", definition.identity.as_ref()),
            ] {
                if value.is_empty() {
                    return Err(refuse_binding(
                        budget,
                        row_at.key("definition").key(member),
                        Code::MalformedWire,
                        Cause::InvalidValue,
                    ));
                }
            }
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
