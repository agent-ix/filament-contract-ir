// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! FR-352-AC-10: join producer-selected model operation members to admitted anchors.

use super::model_members::{DeclarationForm, member_name};
use super::structural::typed_anchor_body;
use super::{CheckedNodeId, CheckedNodeKind, CheckedPackageV2, ModelForm, StateForm};
use filament_exact::{Bounds, EffectiveId, Stop, StorageBudget, StorageLease};
use std::collections::BTreeMap;

/// The FSL checking stage's selected operation identity.
///
/// The declaring effective type and operation name together identify the
/// checked operation; an unqualified display name does not.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedOperationIdentity {
    /// Effective identity of the declaring model type.
    pub declaring: EffectiveId,
    /// Operation name in that effective declaration.
    pub operation: Box<str>,
}

impl SelectedOperationIdentity {
    /// Preserve the checking stage's existing declaring identity and name.
    pub fn new(declaring: EffectiveId, operation: impl Into<Box<str>>) -> Self {
        Self {
            declaring,
            operation: operation.into(),
        }
    }
}

/// One FSL-stage operation-member witness for an admitted model-owned anchor.
///
/// The selected operation identity is a producer fact. This type validates its
/// correspondence to the admitted selected model member, but cannot establish
/// the provenance of a caller-created identity by inspecting that identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedOperationMemberRow {
    /// Full structural identity of the admitted operation anchor.
    pub anchor: CheckedNodeId,
    /// Identity of the selected domain document that declares the operation.
    pub selected_document: Box<str>,
    /// Closed form of the selected model declaration.
    pub declaring_form: ModelForm,
    /// Original IR identity of the declaring model node.
    pub original_model_identity: Box<str>,
    /// Original IR identity of the model operation member.
    pub original_operation_identity: Box<str>,
    /// Operation identity issued by the FSL checking/model selection stage.
    pub selected_operation_identity: SelectedOperationIdentity,
}

/// Stable reason an operation-member witness or read was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SelectedOperationMemberErrorCode {
    /// The read names a different admitted package from the validated index.
    #[error("operation-member index belongs to another checked package")]
    ForeignPackage,
    /// The anchor key does not belong to this admitted package.
    #[error("unknown or foreign anchor")]
    UnknownAnchor,
    /// The node does not carry an admitted operation-anchor body.
    #[error("node is not an operation anchor")]
    WrongAnchorForm,
    /// The anchor context has no selected model operation member.
    #[error("anchor has no selected model operation member")]
    UnavailableModelMember,
    /// A row disagrees with an admitted selected model or operation identity.
    #[error("operation-member witness does not match admission")]
    MismatchedWitness,
    /// More than one row names the same admitted anchor.
    #[error("competing operation-member witnesses")]
    ConflictingWitness,
    /// No producer row was supplied for the requested admitted anchor.
    #[error("operation-member witness is unavailable")]
    UnavailableWitness,
}

/// A typed refusal at the first rejected anchor or work charge.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{code} at {anchor:?}")]
pub struct SelectedOperationMemberError {
    /// Stable refusal code.
    pub code: SelectedOperationMemberErrorCode,
    /// Anchor being joined or read.
    pub anchor: CheckedNodeId,
}

/// A bounded operation-member read refusal or kernel Stop.
#[derive(Debug, thiserror::Error)]
pub enum SelectedOperationMemberBoundedError {
    /// The requested witness was refused by semantic validation.
    #[error("operation-member witness refused: {0:?}")]
    Refused(SelectedOperationMemberError, StorageLease),
    /// Kernel cancellation or value bounds stopped the lookup.
    #[error("operation-member read stopped: {0:?}")]
    Stopped(Stop),
}

/// Complete bounded operation-member witnesses retaining their storage.
pub struct SelectedOperationMembersBounded<'a> {
    package: &'a CheckedPackageV2,
    rows: BTreeMap<CheckedNodeId, SelectedOperationMemberRow>,
    _storage: StorageLease,
}

/// Complete validated FSL-stage rows for one admitted checked package instance.
///
/// A missing row remains missing: this index never derives a selected
/// operation identity from the anchor's display name.
#[derive(Clone, Debug)]
pub struct SelectedOperationMembers<'a> {
    package: &'a CheckedPackageV2,
    rows: BTreeMap<CheckedNodeId, SelectedOperationMemberRow>,
}

impl<'a> SelectedOperationMembers<'a> {
    /// Validate producer rows under kernel bounds and retain the validated
    /// index's live storage. No visit counter is used.
    pub fn from_stage_rows_bounded(
        package: &'a CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedOperationMemberRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<SelectedOperationMembersBounded<'a>, SelectedOperationMemberBoundedError> {
        bounds
            .poll()
            .map_err(SelectedOperationMemberBoundedError::Stopped)?;
        let mut selected_rows = BTreeMap::new();
        let mut held = storage
            .reserve(0)
            .map_err(SelectedOperationMemberBoundedError::Stopped)?;
        for row in rows {
            bounds
                .poll()
                .map_err(SelectedOperationMemberBoundedError::Stopped)?;
            let anchor = &row.anchor;
            let bytes = super::native_join_storage::node_owned_bytes(anchor).saturating_add(
                std::mem::size_of::<(CheckedNodeId, SelectedOperationMemberRow)>() as u64,
            );
            let incoming = storage
                .reserve(bytes)
                .map_err(SelectedOperationMemberBoundedError::Stopped)?;
            held.merge(incoming)
                .expect("bounded witness leases share an owner");
            if selected_rows.contains_key(anchor) {
                return Err(bounded_refusal(
                    SelectedOperationMemberErrorCode::ConflictingWitness,
                    anchor,
                    held,
                ));
            }
            if package.node(anchor).is_none() {
                return Err(bounded_refusal(
                    SelectedOperationMemberErrorCode::UnknownAnchor,
                    anchor,
                    held,
                ));
            }
            if package.node_kind(anchor) != Some(CheckedNodeKind::State(StateForm::OperationAnchor))
            {
                return Err(bounded_refusal(
                    SelectedOperationMemberErrorCode::WrongAnchorForm,
                    anchor,
                    held,
                ));
            }
            let Some(body) = package.term(anchor).and_then(typed_anchor_body) else {
                return Err(bounded_refusal(
                    SelectedOperationMemberErrorCode::WrongAnchorForm,
                    anchor,
                    held,
                ));
            };
            let Some(owner) = package.models.owner_by_key(body.context) else {
                return Err(bounded_refusal(
                    SelectedOperationMemberErrorCode::UnavailableWitness,
                    anchor,
                    held,
                ));
            };
            let form = match owner.form {
                DeclarationForm::ObjectType => ModelForm::ObjectType,
                DeclarationForm::StateMachine => ModelForm::StateMachine,
                DeclarationForm::Process => ModelForm::Process,
                DeclarationForm::SystemsInterface => ModelForm::SystemsInterface,
                _ => {
                    return Err(bounded_refusal(
                        SelectedOperationMemberErrorCode::UnavailableModelMember,
                        anchor,
                        held,
                    ));
                }
            };
            if package.node_kind(body.context) != Some(CheckedNodeKind::Model(form))
                || row.selected_document.as_ref() != owner.package.identity.as_ref()
                || row.declaring_form != form
                || row.original_model_identity.as_ref() != owner.node
                || row
                    .selected_operation_identity
                    .declaring
                    .original()
                    .package()
                    != owner.package.identity.as_ref()
                || row.selected_operation_identity.declaring.original().node() != owner.node
                || row.selected_operation_identity.operation.as_ref() != body.operation
            {
                return Err(bounded_refusal(
                    SelectedOperationMemberErrorCode::MismatchedWitness,
                    anchor,
                    held,
                ));
            }
            let Some(declaration) = owner.object_type() else {
                return Err(bounded_refusal(
                    SelectedOperationMemberErrorCode::UnavailableModelMember,
                    anchor,
                    held,
                ));
            };
            let mut matched = false;
            for operation in &declaration.operations {
                bounds
                    .poll()
                    .map_err(SelectedOperationMemberBoundedError::Stopped)?;
                if operation.identity == row.original_operation_identity
                    && member_name(&operation.identity) == body.operation
                {
                    matched = true;
                    break;
                }
            }
            if !matched {
                return Err(bounded_refusal(
                    SelectedOperationMemberErrorCode::MismatchedWitness,
                    anchor,
                    held,
                ));
            }
            selected_rows.insert(anchor.clone(), row);
        }
        Ok(SelectedOperationMembersBounded {
            package,
            rows: selected_rows,
            _storage: held,
        })
    }
}

fn bounded_refusal(
    code: SelectedOperationMemberErrorCode,
    anchor: &CheckedNodeId,
    storage: StorageLease,
) -> SelectedOperationMemberBoundedError {
    SelectedOperationMemberBoundedError::Refused(
        SelectedOperationMemberError {
            code,
            anchor: anchor.clone(),
        },
        storage,
    )
}

impl SelectedOperationMembersBounded<'_> {
    /// Read one validated producer row under kernel bounds.
    pub fn read_bounded(
        &self,
        package: &CheckedPackageV2,
        anchor: &CheckedNodeId,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<&SelectedOperationMemberRow, SelectedOperationMemberBoundedError> {
        bounds
            .poll()
            .map_err(SelectedOperationMemberBoundedError::Stopped)?;
        if !std::ptr::eq(self.package, package) {
            let lease = storage
                .reserve(super::native_join_storage::node_owned_bytes(anchor))
                .map_err(SelectedOperationMemberBoundedError::Stopped)?;
            return Err(SelectedOperationMemberBoundedError::Refused(
                SelectedOperationMemberError {
                    code: SelectedOperationMemberErrorCode::ForeignPackage,
                    anchor: anchor.clone(),
                },
                lease,
            ));
        }
        if self.package.node(anchor).is_none() {
            let lease = storage
                .reserve(super::native_join_storage::node_owned_bytes(anchor))
                .map_err(SelectedOperationMemberBoundedError::Stopped)?;
            return Err(SelectedOperationMemberBoundedError::Refused(
                SelectedOperationMemberError {
                    code: SelectedOperationMemberErrorCode::UnknownAnchor,
                    anchor: anchor.clone(),
                },
                lease,
            ));
        }
        self.rows.get(anchor).ok_or_else(|| {
            storage
                .reserve(super::native_join_storage::node_owned_bytes(anchor))
                .map(|lease| {
                    SelectedOperationMemberBoundedError::Refused(
                        SelectedOperationMemberError {
                            code: SelectedOperationMemberErrorCode::UnavailableWitness,
                            anchor: anchor.clone(),
                        },
                        lease,
                    )
                })
                .unwrap_or_else(SelectedOperationMemberBoundedError::Stopped)
        })
    }
}
