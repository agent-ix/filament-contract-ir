// SPDX-License-Identifier: AGPL-3.0-or-later
//! The required accounting binding of the checked-package envelope.

use super::{
    stage_storage::{self, Path, Refusal, Site},
    CheckedPackageRefusalCause as Cause, CheckedPackageRefusalCode as Code, NativeJoinBudget,
    PackageReadStage, TermNode, ValidationFailure, WorkMeter,
};
use ix_trace_rs::implements;

/// The sole admitted checked-package wire version.
pub const CHECKED_PACKAGE: &str = "filament.checked-package/v3";
/// The accounting identity required by the admitted package format.
pub const ACCOUNTING_IDENTITY: &str = "filament.value.accounting/v2";

/// Check the binding before any retained identity or graph authority is built.
#[implements("FR-038-AC-688")]
pub(super) fn check_wire_binding(
    root: TermNode<'_>,
    budget: &mut NativeJoinBudget,
) -> Result<(), ValidationFailure> {
    let at = Path::root().key("accounting_identity");
    let cause = match root.get("accounting_identity") {
        None => Cause::MissingMember,
        Some(value) => match value.as_str() {
            Some(ACCOUNTING_IDENTITY) => {
                if root.get("accounting_policy").is_some() {
                    return Err(refuse_binding(
                        budget,
                        Path::root().key("accounting_policy"),
                        Code::MalformedWire,
                        Cause::InvalidValue,
                    ));
                }
                return Ok(());
            }
            Some(_) => Cause::InvalidValue,
            None => Cause::WrongValueKind,
        },
    };
    Err(refuse_binding(budget, at, Code::MalformedWire, cause))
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
