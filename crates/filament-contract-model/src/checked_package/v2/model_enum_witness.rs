// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! FR-354: join FSL's model-owned enum identities to admitted selected cases.

use super::model_members::DeclarationForm;
use super::native_join_budget::{NativeReadDenied, read_visit};
use super::native_join_storage as storage;
use super::{
    CheckedNodeId, CheckedNodeKind, CheckedNodeOwner, CheckedPackageV2, CheckedTerm, LiteralKind,
    ModelForm, ValueForm,
};
use super::{NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource};
use filament_exact::{Bounds, EnumShape, NodeKey, Stop, StorageBudget, VariantId};

/// One model-owned enum declaration and the Exact key issued by FSL.
///
/// The row carries producer evidence; its constructor does not grant admission.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedModelEnumDeclarationRow {
    /// The admitted `model/variant_type` structural node.
    pub structural_node: CheckedNodeId,
    /// The selected domain model document.
    pub selected_document: Box<str>,
    /// The declaration's original IR identity in that document.
    pub original_identity: Box<str>,
    /// The Exact identity issued by the FSL checking stage.
    pub node_key: NodeKey,
}

impl SelectedModelEnumDeclarationRow {
    /// Carry the checking stage's complete enum declaration claim.
    pub fn new(
        structural_node: CheckedNodeId,
        selected_document: impl Into<Box<str>>,
        original_identity: impl Into<Box<str>>,
        node_key: NodeKey,
    ) -> Self {
        Self {
            structural_node,
            selected_document: selected_document.into(),
            original_identity: original_identity.into(),
            node_key,
        }
    }
}

/// One model-owned enum member and the Exact key issued by FSL.
///
/// The original member identity is selected document data, distinct from the
/// case label and the opaque Exact key.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedModelEnumMemberRow {
    /// The admitted `value/enum_value` structural node.
    pub structural_node: CheckedNodeId,
    /// The admitted declaring `model/variant_type` structural node.
    pub declaration_node: CheckedNodeId,
    /// The selected domain model document.
    pub selected_document: Box<str>,
    /// The enum declaration's original IR identity.
    pub enum_original_identity: Box<str>,
    /// The member's original IR identity.
    pub member_original_identity: Box<str>,
    /// The selected semantic case label.
    pub case: Box<str>,
    /// The Exact member identity issued by FSL.
    pub member_key: NodeKey,
}

/// The checking stage's complete shape of one selected model enum.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedModelEnumShapeRow {
    /// Final declaration node.
    pub structural_node: CheckedNodeId,
    /// FSL-issued declaration key.
    pub node_key: NodeKey,
    /// Selected model document identity.
    pub selected_document: Box<str>,
    /// Original model declaration identity.
    pub original_identity: Box<str>,
    /// FSL-issued ordered flag and canonical variants.
    pub shape: EnumShape,
    /// Complete cases in shape order.
    pub cases: Vec<SelectedModelEnumShapeCaseRow>,
}

/// One checked case in a model enum shape.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedModelEnumShapeCaseRow {
    /// Case label.
    pub case: Box<str>,
    /// Final case node.
    pub structural_node: CheckedNodeId,
    /// FSL-issued member key.
    pub member_key: NodeKey,
    /// Original selected model member identity.
    pub member_original_identity: Box<str>,
    /// FSL-issued variant at this case's canonical rank.
    pub variant: VariantId,
}

/// Producer evidence for a complete selected model enum acquisition.
#[derive(Clone, Copy, Debug, Default)]
pub struct SelectedModelEnumRows<'a> {
    /// Declaration identities issued by the selecting stage.
    pub declarations: &'a [SelectedModelEnumDeclarationRow],
    /// Member identities issued by that same stage.
    pub members: &'a [SelectedModelEnumMemberRow],
    /// Complete canonical shapes and their final admitted case nodes.
    pub shapes: &'a [SelectedModelEnumShapeRow],
}

impl SelectedModelEnumMemberRow {
    /// Carry the checking stage's complete enum member claim.
    pub fn new(
        structural_node: CheckedNodeId,
        declaration_node: CheckedNodeId,
        selected_document: impl Into<Box<str>>,
        enum_original_identity: impl Into<Box<str>>,
        member_original_identity: impl Into<Box<str>>,
        case: impl Into<Box<str>>,
        member_key: NodeKey,
    ) -> Self {
        Self {
            structural_node,
            declaration_node,
            selected_document: selected_document.into(),
            enum_original_identity: enum_original_identity.into(),
            member_original_identity: member_original_identity.into(),
            case: case.into(),
            member_key,
        }
    }
}

/// Stable reason a model enum stage row cannot join an admitted package.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SelectedModelEnumErrorCode {
    /// The validated index belongs to another checked package instance.
    #[error("model enum index belongs to another checked package")]
    ForeignPackage,
    /// The selected structural node is absent.
    #[error("unknown enum structural node")]
    UnknownNode,
    /// The structural node has another admitted form or family.
    #[error("wrong enum structural form")]
    WrongForm,
    /// An admitted declaration or member has no producer row.
    #[error("model enum witness is unavailable")]
    UnavailableWitness,
    /// A row disagrees with the selected model or admitted node.
    #[error("model enum witness does not match admission")]
    MismatchedWitness,
    /// Two rows claim one structural, original, or Exact identity.
    #[error("competing model enum witnesses")]
    ConflictingWitness,
    /// The join stage's discrete visit limit was reached.
    #[error("model enum witness visit limit exhausted")]
    WorkLimit,
    /// The original caller's value, cancellation or physical storage stop.
    #[error("model enum read stopped")]
    Stopped,
}

/// A typed refusal at the first rejected structural node or visit.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{code} at {node:?}")]
pub struct SelectedModelEnumError {
    /// Stable refusal code.
    pub code: SelectedModelEnumErrorCode,
    /// Structural node being joined or read.
    pub node: Option<super::DiagnosticNode>,
    /// Original value, storage or cancellation refusal.
    pub stop: Option<Stop>,
}

/// A bounded model-enum operation either refuses its semantic evidence or
/// stops before deciding it.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SelectedModelEnumBoundedError {
    /// The stage rows do not match the admitted package.
    #[error(transparent)]
    Refused(SelectedModelEnumError),
    /// Kernel value, cancellation, or storage bounds stopped the operation.
    #[error("model enum read stopped: {0:?}")]
    Stopped(Stop),
}

fn bounded_enum_error(mut error: SelectedModelEnumError) -> SelectedModelEnumBoundedError {
    match error.stop.take() {
        Some(stop) => SelectedModelEnumBoundedError::Stopped(stop),
        None => SelectedModelEnumBoundedError::Refused(error),
    }
}

/// Validated model enum stage rows for one admitted checked package instance.
///
/// A caller-created Exact key remains a producer claim. This index verifies
/// correspondence to selected model and checked node facts, not key provenance.
#[derive(Clone, Debug)]
pub struct SelectedModelEnums<'a> {
    package: &'a CheckedPackageV2,
    declarations: storage::IdentityRows<SelectedModelEnumDeclarationRow>,
    members: storage::IdentityRows<SelectedModelEnumMemberRow>,
}

#[derive(Debug)]
pub(super) enum RuntimeEnumError {
    Semantic(SelectedModelEnumError),
    Native(NativeReadDenied),
    Stopped(Stop),
}
impl From<NativeReadDenied> for RuntimeEnumError {
    fn from(error: NativeReadDenied) -> Self {
        Self::Native(error)
    }
}
impl From<Stop> for RuntimeEnumError {
    fn from(stop: Stop) -> Self {
        Self::Stopped(stop)
    }
}
struct EnumVisits<'b> {
    native: Option<&'b mut NativeJoinBudget>,
    bounds: Bounds,
    storage: StorageBudget,
}
impl EnumVisits<'_> {
    fn edit<T: storage::IdentityRow>(
        &mut self,
        rows: &storage::IdentityRows<T>,
    ) -> Result<storage::IdentityRowEdit<T>, RuntimeEnumError> {
        if let Some(native) = self.native.as_deref_mut() {
            rows.edit(native).map_err(row_error)
        } else {
            rows.edit_bounded(&self.bounds, &self.storage)
                .map_err(RuntimeEnumError::Stopped)
        }
    }
    fn insert_claim<T: storage::IdentityRow>(
        &mut self,
        rows: &mut storage::IdentityRowEdit<T>,
        row: storage::RowClaim<'_, T>,
    ) -> Result<(), RuntimeEnumError> {
        if let Some(native) = self.native.as_deref_mut() {
            rows.insert_claim(row, native).map_err(row_error)
        } else {
            rows.insert_claim_bounded(row, &self.bounds, &self.storage)
                .map_err(RuntimeEnumError::Stopped)
        }
    }
    fn publish<T: storage::IdentityRow>(
        &mut self,
        rows: storage::IdentityRowEdit<T>,
    ) -> Result<storage::IdentityRows<T>, RuntimeEnumError> {
        if let Some(native) = self.native.as_deref_mut() {
            rows.publish(native).map_err(row_error)
        } else {
            rows.publish_bounded(&self.bounds, &self.storage)
                .map_err(RuntimeEnumError::Stopped)
        }
    }
    fn row(&mut self, index: usize, form: &'static str) {
        if let Some(native) = self.native.as_deref_mut() {
            native.set_active_locus(Some(NativeJoinLocus {
                source: NativeJoinLocusSource::ReachedRow(index),
                form,
            }));
        }
    }
    fn inspect(&mut self, node: &CheckedNodeId) -> Result<(), RuntimeEnumError> {
        self.bounds.poll()?;
        self.text(&node.package)
    }
    fn text(&mut self, text: &str) -> Result<(), RuntimeEnumError> {
        storage::check_text_bytes(&self.bounds, text.len())?;
        Ok(())
    }
    fn visit(&mut self, node: &CheckedNodeId) -> Result<(), RuntimeEnumError> {
        self.inspect(node)?;
        if let Some(native) = self.native.as_deref_mut() {
            read_visit(native, 1)?;
        }
        Ok(())
    }
    fn refusal(
        &mut self,
        code: SelectedModelEnumErrorCode,
        node: &CheckedNodeId,
    ) -> RuntimeEnumError {
        match super::DiagnosticNode::copy(node, &self.bounds, &self.storage) {
            Ok(node) => RuntimeEnumError::Semantic(SelectedModelEnumError {
                code,
                node: Some(node),
                stop: None,
            }),
            Err(stop) => RuntimeEnumError::Stopped(stop),
        }
    }

    fn public_error(&self, error: RuntimeEnumError) -> SelectedModelEnumError {
        let (code, stop) = match error {
            RuntimeEnumError::Semantic(error) => return error,
            RuntimeEnumError::Native(_) => match self
                .native
                .as_deref()
                .and_then(NativeJoinBudget::read_stop)
            {
                Some(stop) => (SelectedModelEnumErrorCode::Stopped, Some(stop.clone())),
                None => (SelectedModelEnumErrorCode::WorkLimit, None),
            },
            RuntimeEnumError::Stopped(stop) => (SelectedModelEnumErrorCode::Stopped, Some(stop)),
        };
        SelectedModelEnumError {
            code,
            node: None,
            stop,
        }
    }

    fn storage(&self) -> &StorageBudget {
        &self.storage
    }
}

impl<'a> SelectedModelEnums<'a> {
    /// Join producer rows to an admitted package under the caller's visit limit.
    ///
    /// A failure returns no index. Empty input is valid and later reads refuse
    /// missing witnesses. Each row and selected member lookup is a visit.
    pub fn from_stage_rows(
        package: &'a CheckedPackageV2,
        declarations: impl IntoIterator<Item = SelectedModelEnumDeclarationRow>,
        members: impl IntoIterator<Item = SelectedModelEnumMemberRow>,
        budget: &mut NativeJoinBudget,
    ) -> Result<Self, SelectedModelEnumError> {
        budget.begin();
        let mut cx = EnumVisits {
            bounds: budget.bounds().clone(),
            storage: budget.storage().clone(),
            native: Some(budget),
        };
        Self::from_stage_rows_inner(
            package,
            declarations.into_iter().map(storage::RowClaim::Owned),
            members.into_iter().map(storage::RowClaim::Owned),
            &mut cx,
        )
        .map_err(|error| cx.public_error(error))
    }

    /// Join producer rows to an admitted package under kernel bounds and the
    /// caller's live storage owner, without a work counter.
    pub fn from_stage_rows_bounded(
        package: &'a CheckedPackageV2,
        declarations: impl IntoIterator<Item = SelectedModelEnumDeclarationRow>,
        members: impl IntoIterator<Item = SelectedModelEnumMemberRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, SelectedModelEnumBoundedError> {
        bounds
            .poll()
            .map_err(SelectedModelEnumBoundedError::Stopped)?;
        let mut cx = EnumVisits {
            native: None,
            bounds: bounds.clone(),
            storage: storage.clone(),
        };
        Self::from_stage_rows_inner(
            package,
            declarations.into_iter().map(storage::RowClaim::Owned),
            members.into_iter().map(storage::RowClaim::Owned),
            &mut cx,
        )
        .map_err(|error| bounded_enum_error(cx.public_error(error)))
    }

    fn from_stage_rows_inner<'r>(
        package: &'a CheckedPackageV2,
        declarations: impl IntoIterator<Item = storage::RowClaim<'r, SelectedModelEnumDeclarationRow>>,
        members: impl IntoIterator<Item = storage::RowClaim<'r, SelectedModelEnumMemberRow>>,
        cx: &mut EnumVisits<'_>,
    ) -> Result<Self, RuntimeEnumError> {
        let mut selected_declarations = cx.edit(&storage::IdentityRows::default())?;
        let mut original_declarations = storage::LeasedVec::with_capacity(cx.storage(), 0)?;
        let mut exact_keys = storage::LeasedVec::with_capacity(cx.storage(), 0)?;
        for (index, row) in declarations.into_iter().enumerate() {
            cx.row(index, "model_enum_declaration");
            let node = &row.structural_node;
            cx.visit(node)?;
            cx.text(&row.selected_document)?;
            cx.text(&row.original_identity)?;
            if package.node(node).is_none() {
                return Err(cx.refusal(SelectedModelEnumErrorCode::UnknownNode, node));
            }
            if package.node_kind(node) != Some(CheckedNodeKind::Model(ModelForm::VariantType)) {
                return Err(cx.refusal(SelectedModelEnumErrorCode::WrongForm, node));
            }
            let Some((document, original, form)) = package.models.selected_declaration(node) else {
                return Err(cx.refusal(SelectedModelEnumErrorCode::UnavailableWitness, node));
            };
            if form != DeclarationForm::VariantType
                || is_enum_runtime(package, node, cx)? != Some(true)
            {
                return Err(cx.refusal(SelectedModelEnumErrorCode::WrongForm, node));
            }
            let Some(checked) = package.node(node) else {
                return Err(cx.refusal(SelectedModelEnumErrorCode::UnknownNode, node));
            };
            if document != row.selected_document.as_ref()
                || original != row.original_identity.as_ref()
                || !matches!(&checked.owner, Some(CheckedNodeOwner::Model { identity, node })
                    if identity.as_ref() == document && node.as_ref() == original)
            {
                return Err(cx.refusal(SelectedModelEnumErrorCode::MismatchedWitness, node));
            }
            cx.text(&row.selected_document)?;
            cx.text(&row.original_identity)?;
            if selected_declarations.contains_key(node)
                || !original_declarations.insert_unique((document, original))?
                || !exact_keys.insert_unique(row.node_key.clone())?
            {
                return Err(cx.refusal(SelectedModelEnumErrorCode::ConflictingWitness, node));
            }
            cx.insert_claim(&mut selected_declarations, row)?;
        }
        let declarations = cx.publish(selected_declarations)?;
        let mut selected_members = cx.edit(&storage::IdentityRows::default())?;
        let mut original_members = storage::LeasedVec::with_capacity(cx.storage(), 0)?;
        for (index, row) in members.into_iter().enumerate() {
            cx.row(index, "model_enum_member");
            let node = &row.structural_node;
            cx.visit(node)?;
            cx.inspect(&row.declaration_node)?;
            cx.text(&row.selected_document)?;
            cx.text(&row.enum_original_identity)?;
            cx.text(&row.member_original_identity)?;
            cx.text(&row.case)?;
            let Some(checked) = package.node(node) else {
                return Err(cx.refusal(SelectedModelEnumErrorCode::UnknownNode, node));
            };
            if package.node_kind(node) != Some(CheckedNodeKind::Value(ValueForm::EnumValue)) {
                return Err(cx.refusal(SelectedModelEnumErrorCode::WrongForm, node));
            }
            cx.inspect(&row.declaration_node)?;
            let Some(declaration) = declarations.get(&row.declaration_node) else {
                return Err(cx.refusal(SelectedModelEnumErrorCode::UnavailableWitness, node));
            };
            for dependency in &checked.dependencies {
                cx.inspect(dependency)?;
            }
            if declaration.selected_document != row.selected_document
                || declaration.original_identity != row.enum_original_identity
                || checked.semantic_type != row.declaration_node
                || !checked.dependencies.contains(&row.declaration_node)
            {
                return Err(cx.refusal(SelectedModelEnumErrorCode::MismatchedWitness, node));
            }
            cx.text(&row.case)?;
            let Some(case) = package
                .models
                .selected_variant_case(&row.declaration_node, &row.case)
            else {
                return Err(cx.refusal(SelectedModelEnumErrorCode::MismatchedWitness, node));
            };
            cx.visit(node)?;
            if case.payload.is_some()
                || case.identity != row.member_original_identity
                || !matches!(package.term(node), Some(CheckedTerm::Literal {
                    type_id, value_kind: LiteralKind::Enum, value,
                }) if type_id == &row.declaration_node && value.as_str() == Some(row.case.as_ref()))
            {
                return Err(cx.refusal(SelectedModelEnumErrorCode::MismatchedWitness, node));
            }
            cx.text(&row.selected_document)?;
            cx.text(&row.member_original_identity)?;
            if selected_members.contains_key(node)
                || !original_members.insert_unique((
                    declaration.selected_document.as_ref(),
                    case.identity.as_ref(),
                ))?
                || !exact_keys.insert_unique(row.member_key.clone())?
            {
                return Err(cx.refusal(SelectedModelEnumErrorCode::ConflictingWitness, node));
            }
            cx.insert_claim(&mut selected_members, row)?;
        }
        let members = cx.publish(selected_members)?;
        drop(original_members);
        Ok(Self {
            package,
            declarations,
            members,
        })
    }

    /// Return the validated declaration row for this admitted package instance.
    pub fn read_declaration(
        &self,
        package: &CheckedPackageV2,
        node: &CheckedNodeId,
        budget: &mut NativeJoinBudget,
    ) -> Result<&SelectedModelEnumDeclarationRow, SelectedModelEnumError> {
        budget.begin();
        let mut cx = EnumVisits {
            bounds: budget.bounds().clone(),
            storage: budget.storage().clone(),
            native: Some(budget),
        };
        self.read_declaration_inner(package, node, &mut cx)
            .map_err(|error| cx.public_error(error))
    }

    /// Return the validated declaration row under kernel bounds and the
    /// caller's live storage owner, without a work counter.
    pub fn read_declaration_bounded(
        &self,
        package: &CheckedPackageV2,
        node: &CheckedNodeId,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<&SelectedModelEnumDeclarationRow, SelectedModelEnumBoundedError> {
        bounds
            .poll()
            .map_err(SelectedModelEnumBoundedError::Stopped)?;
        let mut cx = EnumVisits { native: None, bounds: bounds.clone(), storage: storage.clone() };
        self.read_declaration_inner(package, node, &mut cx)
            .map_err(|error| bounded_enum_error(cx.public_error(error)))
    }

    fn read_declaration_inner(
        &self,
        package: &CheckedPackageV2,
        node: &CheckedNodeId,
        cx: &mut EnumVisits<'_>,
    ) -> Result<&SelectedModelEnumDeclarationRow, RuntimeEnumError> {
        self.check_read(package, node, cx)?;
        self.declarations
            .get(node)
            .ok_or_else(|| cx.refusal(SelectedModelEnumErrorCode::UnavailableWitness, node))
    }

    /// Return the validated member row for this admitted package instance.
    pub fn read_member(
        &self,
        package: &CheckedPackageV2,
        node: &CheckedNodeId,
        budget: &mut NativeJoinBudget,
    ) -> Result<&SelectedModelEnumMemberRow, SelectedModelEnumError> {
        budget.begin();
        let mut cx = EnumVisits {
            bounds: budget.bounds().clone(),
            storage: budget.storage().clone(),
            native: Some(budget),
        };
        self.read_member_inner(package, node, &mut cx)
            .map_err(|error| cx.public_error(error))
    }

    /// Return the validated member row under kernel bounds and the caller's
    /// live storage owner, without a work counter.
    pub fn read_member_bounded(
        &self,
        package: &CheckedPackageV2,
        node: &CheckedNodeId,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<&SelectedModelEnumMemberRow, SelectedModelEnumBoundedError> {
        bounds
            .poll()
            .map_err(SelectedModelEnumBoundedError::Stopped)?;
        let mut cx = EnumVisits { native: None, bounds: bounds.clone(), storage: storage.clone() };
        self.read_member_inner(package, node, &mut cx)
            .map_err(|error| bounded_enum_error(cx.public_error(error)))
    }

    fn read_member_inner(
        &self,
        package: &CheckedPackageV2,
        node: &CheckedNodeId,
        cx: &mut EnumVisits<'_>,
    ) -> Result<&SelectedModelEnumMemberRow, RuntimeEnumError> {
        self.check_read(package, node, cx)?;
        self.members
            .get(node)
            .ok_or_else(|| cx.refusal(SelectedModelEnumErrorCode::UnavailableWitness, node))
    }

    /// Join one FSL-issued shape to the already admitted declaration and case identities.
    pub fn read_shape(
        &self,
        package: &CheckedPackageV2,
        row: &SelectedModelEnumShapeRow,
        budget: &mut NativeJoinBudget,
    ) -> Result<(), SelectedModelEnumError> {
        budget.begin();
        let mut cx = EnumVisits {
            bounds: budget.bounds().clone(),
            storage: budget.storage().clone(),
            native: Some(budget),
        };
        self.read_shape_inner(package, row, &mut cx)
            .map_err(|error| cx.public_error(error))
    }

    /// Join one shape under kernel bounds and the caller's live storage
    /// owner, without a work counter.
    pub fn read_shape_bounded(
        &self,
        package: &CheckedPackageV2,
        row: &SelectedModelEnumShapeRow,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<(), SelectedModelEnumBoundedError> {
        bounds
            .poll()
            .map_err(SelectedModelEnumBoundedError::Stopped)?;
        let mut cx = EnumVisits { native: None, bounds: bounds.clone(), storage: storage.clone() };
        self.read_shape_inner(package, row, &mut cx)
            .map_err(|error| bounded_enum_error(cx.public_error(error)))
    }
    fn read_shape_inner(
        &self,
        package: &CheckedPackageV2,
        row: &SelectedModelEnumShapeRow,
        cx: &mut EnumVisits<'_>,
    ) -> Result<(), RuntimeEnumError> {
        let node = &row.structural_node;
        cx.text(&row.selected_document)?;
        cx.text(&row.original_identity)?;
        let declaration = self.read_declaration_inner(package, node, cx)?;
        cx.visit(node)?;
        if declaration.node_key != row.node_key
            || declaration.selected_document != row.selected_document
            || declaration.original_identity != row.original_identity
        {
            return Err(cx.refusal(SelectedModelEnumErrorCode::MismatchedWitness, node));
        }
        for variant in row.shape.variants() {
            cx.text(variant.case())?;
        }
        if row.shape.variants().count() != row.cases.len() {
            return Err(cx.refusal(SelectedModelEnumErrorCode::MismatchedWitness, node));
        }
        let selected = package
            .models
            .selected_declaration_entry(node)
            .and_then(|entry| {
                package
                    .models
                    .selected_models()
                    .get(entry.selection)
                    .and_then(|model| model.variant_types.get(&entry.node))
            });
        let Some(declared_cases) = selected else {
            return Err(cx.refusal(SelectedModelEnumErrorCode::UnavailableWitness, node));
        };
        cx.visit(node)?;
        if declared_cases.len() != row.cases.len() {
            return Err(cx.refusal(SelectedModelEnumErrorCode::MismatchedWitness, node));
        }
        let mut cases = storage::LeasedVec::with_capacity(cx.storage(), 0)?;
        for (index, ((case, variant), canonical_name)) in row
            .cases
            .iter()
            .zip(row.shape.variants())
            .zip(declared_cases.keys())
            .enumerate()
        {
            cx.row(index, "model_enum_shape_case");
            cx.visit(&case.structural_node)?;
            cx.text(&case.member_original_identity)?;
            cx.text(case.variant.case())?;
            let member = self.read_member_inner(package, &case.structural_node, cx)?;
            cx.text(&case.case)?;
            cx.text(canonical_name)?;
            let canonical_position = if row.shape.is_ordered() {
                declared_cases
                    .get(&case.case)
                    .is_some_and(|declared| declared.position == index)
            } else {
                &case.case == canonical_name
            };
            if !canonical_position
                || member.declaration_node != *node
                || member.case != case.case
                || member.member_key != case.member_key
                || member.member_original_identity != case.member_original_identity
                || &case.variant != variant
                || variant.owner() != &row.node_key
                || variant.case() != case.case.as_ref()
                || !cases.insert_unique(&case.case)?
            {
                return Err(cx.refusal(
                    SelectedModelEnumErrorCode::MismatchedWitness,
                    &case.structural_node,
                ));
            }
        }
        let mut member_count = 0;
        for (index, member) in self.members.values().enumerate() {
            cx.row(index, "model_enum_shape_member_count");
            cx.visit(&member.structural_node)?;
            cx.inspect(&member.declaration_node)?;
            if member.declaration_node == *node {
                member_count += 1;
            }
        }
        if member_count != row.cases.len() {
            return Err(cx.refusal(SelectedModelEnumErrorCode::MismatchedWitness, node));
        }
        Ok(())
    }

    fn check_read(
        &self,
        package: &CheckedPackageV2,
        node: &CheckedNodeId,
        cx: &mut EnumVisits<'_>,
    ) -> Result<(), RuntimeEnumError> {
        cx.inspect(node)?;
        if !std::ptr::eq(self.package, package) {
            return Err(cx.refusal(SelectedModelEnumErrorCode::ForeignPackage, node));
        }
        if self.package.node(node).is_none() {
            return Err(cx.refusal(SelectedModelEnumErrorCode::UnknownNode, node));
        }
        Ok(())
    }
}

pub(super) fn join_shapes_runtime<'a>(
    package: &CheckedPackageV2,
    rows: SelectedModelEnumRows<'_>,
    required: impl IntoIterator<Item = &'a CheckedNodeId>,
    budget: &mut NativeJoinBudget,
) -> Result<storage::LeasedVec<SelectedModelEnumShapeRow>, RuntimeEnumError> {
    let mut cx = EnumVisits {
        bounds: budget.bounds().clone(),
        storage: budget.storage().clone(),
        native: Some(budget),
    };
    join_shapes_runtime_inner(package, rows, required, &mut cx)
}

pub(super) fn join_shapes_runtime_bounded<'a>(
    package: &CheckedPackageV2,
    rows: SelectedModelEnumRows<'_>,
    required: impl IntoIterator<Item = &'a CheckedNodeId>,
    bounds: &Bounds,
    storage: &StorageBudget,
) -> Result<storage::LeasedVec<SelectedModelEnumShapeRow>, SelectedModelEnumBoundedError> {
    bounds
        .poll()
        .map_err(SelectedModelEnumBoundedError::Stopped)?;
    let mut cx = EnumVisits {
        native: None,
        bounds: bounds.clone(),
        storage: storage.clone(),
    };
    join_shapes_runtime_inner(package, rows, required, &mut cx)
        .map_err(|error| bounded_enum_error(cx.public_error(error)))
}

fn join_shapes_runtime_inner<'a>(
    package: &CheckedPackageV2,
    rows: SelectedModelEnumRows<'_>,
    required: impl IntoIterator<Item = &'a CheckedNodeId>,
    cx: &mut EnumVisits<'_>,
) -> Result<storage::LeasedVec<SelectedModelEnumShapeRow>, RuntimeEnumError> {
    let enums = SelectedModelEnums::from_stage_rows_inner(
        package,
        rows.declarations.iter().map(storage::RowClaim::Borrowed),
        rows.members.iter().map(storage::RowClaim::Borrowed),
        cx,
    )?;
    let mut selected = storage::LeasedVec::with_capacity(cx.storage(), 0)?;
    for (index, row) in rows.shapes.iter().enumerate() {
        cx.row(index, "model_enum_shape_join");
        cx.visit(&row.structural_node)?;
        for previous in &selected {
            let previous: &SelectedModelEnumShapeRow = previous;
            cx.visit(&previous.structural_node)?;
            if previous.structural_node == row.structural_node || previous.node_key == row.node_key
            {
                return Err(cx.refusal(
                    SelectedModelEnumErrorCode::ConflictingWitness,
                    &row.structural_node,
                ));
            }
        }
        enums.read_shape_inner(package, row, cx)?;
        cx.inspect(&row.structural_node)?;
        cx.text(&row.selected_document)?;
        cx.text(&row.original_identity)?;
        for case in &row.cases {
            cx.inspect(&case.structural_node)?;
            cx.text(&case.case)?;
            cx.text(&case.member_original_identity)?;
            cx.text(case.variant.case())?;
        }
        let (row, lease) = storage::RowCopy::new(cx.storage())?.model_enum(row)?;
        selected.push(row)?;
        selected.retain_payload(lease);
    }
    for (index, id) in required.into_iter().enumerate() {
        cx.row(index, "model_enum_required_shape");
        cx.visit(id)?;
        if is_enum_runtime(package, id, cx)? != Some(true) {
            continue;
        }
        let mut found = false;
        for row in &selected {
            cx.visit(&row.structural_node)?;
            found |= &row.structural_node == id;
        }
        if !found {
            return Err(cx.refusal(SelectedModelEnumErrorCode::UnavailableWitness, id));
        }
    }
    Ok(selected)
}

fn is_enum_runtime(
    package: &CheckedPackageV2,
    node: &CheckedNodeId,
    cx: &mut EnumVisits<'_>,
) -> Result<Option<bool>, RuntimeEnumError> {
    let Some(entry) = package.models.selected_declaration_entry(node) else {
        return Ok(None);
    };
    if entry.form != DeclarationForm::VariantType {
        return Ok(None);
    }
    let Some(cases) = package
        .models
        .selected_models()
        .get(entry.selection)
        .and_then(|model| model.variant_types.get(&entry.node))
    else {
        return Ok(None);
    };
    let mut is_enum = true;
    for case in cases.values() {
        cx.visit(node)?;
        is_enum &= case.payload.is_none();
    }
    Ok(Some(is_enum))
}

fn row_error(error: super::ExactTypeProjectionError) -> RuntimeEnumError {
    RuntimeEnumError::Stopped(
        error
            .stop
            .expect("selected enum row storage preserves its typed stop"),
    )
}

#[cfg(test)]
mod bounded_read_tests {
    use super::*;

    fn package() -> CheckedPackageV2 {
        crate::checked_package::v2::composite_operands::tests::package()
    }

    #[test]
    fn bounded_model_enum_entries_keep_refusal_and_stop_distinct() {
        let package = package();
        let node = package
            .node_ids_ascending()
            .next()
            .expect("fixture package has a graph node")
            .clone();
        let storage = crate::exact_fixture::storage();
        let bounds = crate::exact_fixture::bounds();
        let empty =
            SelectedModelEnums::from_stage_rows_bounded(&package, [], [], &bounds, &storage)
                .expect("empty producer rows are a valid index");
        assert!(matches!(
            empty.read_declaration_bounded(&package, &node, &bounds, &storage),
            Err(SelectedModelEnumBoundedError::Refused(
                SelectedModelEnumError {
                    code: SelectedModelEnumErrorCode::UnavailableWitness,
                    ..
                }
            ))
        ));
        assert!(matches!(
            empty.read_member_bounded(&package, &node, &bounds, &storage),
            Err(SelectedModelEnumBoundedError::Refused(
                SelectedModelEnumError {
                    code: SelectedModelEnumErrorCode::UnavailableWitness,
                    ..
                }
            ))
        ));
        let key = crate::exact_fixture::node_key(
            "bounded-model-enum-test",
            vec![filament_exact::PathSegment::Text("enum".into())],
            0,
        )
        .unwrap();
        let shape = SelectedModelEnumShapeRow {
            structural_node: node.clone(),
            node_key: key,
            selected_document: "document".into(),
            original_identity: "declaration".into(),
            shape: crate::exact_fixture::enum_shape(false, []),
            cases: vec![],
        };
        assert!(matches!(
            empty.read_shape_bounded(&package, &shape, &bounds, &storage),
            Err(SelectedModelEnumBoundedError::Refused(
                SelectedModelEnumError {
                    code: SelectedModelEnumErrorCode::UnavailableWitness,
                    ..
                }
            ))
        ));

        let stopped_bounds = crate::exact_fixture::bounds();
        stopped_bounds
            .cancel()
            .cancel(filament_exact::CancelCause::Requested);
        assert!(matches!(
            SelectedModelEnums::from_stage_rows_bounded(
                &package,
                [],
                [],
                &stopped_bounds,
                &storage,
            ),
            Err(SelectedModelEnumBoundedError::Stopped(
                Stop::Cancelled { .. }
            ))
        ));
        assert!(matches!(
            empty.read_declaration_bounded(&package, &node, &stopped_bounds, &storage),
            Err(SelectedModelEnumBoundedError::Stopped(
                Stop::Cancelled { .. }
            ))
        ));
        assert!(matches!(
            empty.read_member_bounded(&package, &node, &stopped_bounds, &storage),
            Err(SelectedModelEnumBoundedError::Stopped(
                Stop::Cancelled { .. }
            ))
        ));
        assert!(matches!(
            empty.read_shape_bounded(&package, &shape, &stopped_bounds, &storage),
            Err(SelectedModelEnumBoundedError::Stopped(
                Stop::Cancelled { .. }
            ))
        ));
    }
}
