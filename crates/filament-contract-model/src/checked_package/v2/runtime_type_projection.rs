// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! FR-354: admitted selected type declarations for a sealed evaluator adapter.

use super::exact_projection::project_record_field_type;
use super::model_members::{DeclarationForm, MemberType};
use super::native_join_storage::{
    self, DiagnosticNode, DiagnosticText, Leased, LeasedMap, LeasedVec,
};
use super::nominal_reads::{NominalDeclarationRow, NominalIdentity, NominalReadCode};
use super::{
    CheckedFrameModification, CheckedNodeId, CheckedNodeKind, CheckedNodeOwner,
    CheckedNodePathSegment, CheckedOperationEffect, CheckedOperationEffectProvenance,
    CheckedPackageV2, CheckedRational, CheckedScopedDeletion, DimensionTerm,
    ExactTypeProjectionError, ExactTypeProjectionErrorCode, NativeJoinBudget, NativeJoinLocus,
    NativeJoinLocusSource, ScalarTypeForm, SelectedExactIdentities, SelectedExactIdentity,
    SelectedRecordView, SelectedSourceUnitRow, SelectedTupleDeclarationRow,
};
use filament_exact::{
    EffectiveId, Integer, NodeKey, PathSegmentView, Presence, Stop, StorageBox, StorageLease,
    UnitId, ValueType,
};
use ix_trace_rs::implements;

/// One admitted effective object field in selected declaration order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedTypeObjectField {
    original_identity: Box<str>,
    name: Box<str>,
    value_type: StorageBox<ValueType>,
    presence: Presence,
}

impl SelectedTypeObjectField {
    /// The selected document's original field identity.
    pub fn original_identity(&self) -> &str {
        &self.original_identity
    }

    /// The selected field name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The complete Exact field type.
    pub fn value_type(&self) -> &ValueType {
        &self.value_type
    }

    /// The selected field's presence.
    pub fn presence(&self) -> Presence {
        self.presence
    }
}

/// An admitted clock-place field declared by a selected model object.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedTypeObjectClockField {
    original_identity: Box<str>,
    name: Box<str>,
    presence: Presence,
    declaring_object: CheckedNodeId,
    authored_position: usize,
}

impl SelectedTypeObjectClockField {
    /// Original member identity in the selected model document.
    pub fn original_identity(&self) -> &str {
        &self.original_identity
    }

    /// Original declared field name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Required or optional presence of the declared field.
    pub fn presence(&self) -> Presence {
        self.presence
    }

    /// The clock-place declaration, identified by its object node and original member identity.
    pub fn clock_place(&self) -> (&CheckedNodeId, &str) {
        (&self.declaring_object, &self.original_identity)
    }

    /// Zero-based position among all authored fields of the declaring object.
    pub fn authored_position(&self) -> usize {
        self.authored_position
    }
}

/// One selected object declaration, its data fields and its own clock places.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedTypeObject {
    original_identity: Box<str>,
    effective_id: EffectiveId,
    supertypes: Vec<EffectiveId>,
    declared_fields: Vec<SelectedTypeObjectField>,
    declared_clock_fields: Vec<SelectedTypeObjectClockField>,
    fields: Vec<SelectedTypeObjectField>,
    operations: Vec<SelectedTypeObjectOperation>,
}

/// A parameter of an object's own selected operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedTypeOperationParameter {
    name: Box<str>,
    value_type: StorageBox<ValueType>,
}

impl SelectedTypeOperationParameter {
    /// Original declared parameter name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Exact parameter value type.
    pub fn value_type(&self) -> &ValueType {
        &self.value_type
    }
}

/// An object's own operation, with the admitted producer effect.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedTypeObjectOperation {
    identity: Box<str>,
    name: Box<str>,
    parameters: Vec<SelectedTypeOperationParameter>,
    result: Option<StorageBox<ValueType>>,
    effect: CheckedOperationEffect,
    provenance: CheckedOperationEffectProvenance,
}

impl SelectedTypeObjectOperation {
    /// Original selected model member identity.
    pub fn identity(&self) -> &str {
        &self.identity
    }

    /// Original operation name on the declaring object.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Parameters in selected source order.
    pub fn parameters(&self) -> &[SelectedTypeOperationParameter] {
        &self.parameters
    }

    /// Optional exact result type.
    pub fn result(&self) -> Option<&ValueType> {
        self.result.as_deref()
    }

    /// Complete admitted effect, including an intentionally empty effect.
    pub fn effect(&self) -> &CheckedOperationEffect {
        &self.effect
    }

    /// The producer's fixed source origin and original member identity.
    pub fn provenance(&self) -> &CheckedOperationEffectProvenance {
        &self.provenance
    }
}

impl SelectedTypeObject {
    /// The original declaration identity in its selected document.
    pub fn original_identity(&self) -> &str {
        &self.original_identity
    }

    /// The FSL-stage witnessed effective object identity.
    pub fn effective_id(&self) -> &EffectiveId {
        &self.effective_id
    }

    /// Direct witnessed object supertypes in selected declaration order.
    pub fn supertypes(&self) -> &[EffectiveId] {
        &self.supertypes
    }

    /// This declaration's own data fields in authored order.
    pub fn declared_fields(&self) -> &[SelectedTypeObjectField] {
        &self.declared_fields
    }

    /// This declaration's own clock-place fields in authored order.
    ///
    /// The declaring supertypes expose inherited clock places.
    pub fn declared_clock_fields(&self) -> &[SelectedTypeObjectClockField] {
        &self.declared_clock_fields
    }

    /// Every effective data field in selected declaration order.
    pub fn fields(&self) -> &[SelectedTypeObjectField] {
        &self.fields
    }

    /// This object's own operations in selected declaration order.
    pub fn operations(&self) -> &[SelectedTypeObjectOperation] {
        &self.operations
    }
}

/// One selected record declaration with its complete Exact view and parents.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedTypeRecord {
    original_identity: Box<str>,
    view: SelectedRecordView,
    supertypes: Vec<NodeKey>,
}

/// A selected tuple with its witnessed key and all positions in authored order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedTypeTuple {
    original_identity: Box<str>,
    node_key: NodeKey,
    positions: StorageBox<LeasedVec<ValueType>>,
}

impl SelectedTypeTuple {
    /// Original identity in the selected document.
    pub fn original_identity(&self) -> &str {
        &self.original_identity
    }
    /// Producer-witnessed Exact composite key.
    pub fn node_key(&self) -> &NodeKey {
        &self.node_key
    }
    /// Exact types of every position in admitted author order.
    pub fn positions(&self) -> &[ValueType] {
        &self.positions
    }
}

/// A source-owned unit and its admitted conversion and producer identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedTypeUnit {
    /// Admitted structural unit node.
    pub structural_node: CheckedNodeId,
    /// Selected source authority.
    pub source_authority: Box<str>,
    /// Selected source identity.
    pub source_identity: Box<str>,
    /// Original qualified declaration in the selected source.
    pub qualified_declaration: Vec<Box<str>>,
    /// Producer-witnessed declared unit identity.
    pub unit_id: UnitId,
    /// Admitted dimension node.
    pub dimension_node: CheckedNodeId,
    /// Canonical dimension powers, empty for a base dimension.
    pub dimension_terms: Vec<DimensionTerm>,
    /// Admitted target unit, absent for a root unit.
    pub target_node: Option<CheckedNodeId>,
    /// Exact conversion scale.
    pub scale: CheckedRational,
    /// Exact conversion offset.
    pub offset: CheckedRational,
}

/// A selected model-owned unit and its admitted exact conversion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedTypeModelUnit {
    /// Final structural unit node.
    pub structural_node: CheckedNodeId,
    /// Selected model document identity.
    pub selected_document: Box<str>,
    /// Original unit identity in the selected model.
    pub original_identity: Box<str>,
    /// FSL-issued declared unit identity.
    pub unit_id: UnitId,
    /// Admitted dimension node.
    pub dimension_node: CheckedNodeId,
    /// Admitted dimension terms.
    pub dimension_terms: Vec<DimensionTerm>,
    /// Conversion target, if this unit is derived.
    pub target_node: Option<CheckedNodeId>,
    /// Exact admitted scale.
    pub scale: CheckedRational,
    /// Exact admitted offset.
    pub offset: CheckedRational,
}

/// A dimension in the complete selected source-unit dependency closure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedTypeDimension {
    /// Admitted dimension node.
    pub structural_node: CheckedNodeId,
    /// Canonical dimension powers.
    pub terms: Vec<DimensionTerm>,
}

impl SelectedTypeRecord {
    /// The original declaration identity in its selected document.
    pub fn original_identity(&self) -> &str {
        &self.original_identity
    }

    /// Complete effective fields and the witnessed record key.
    pub fn view(&self) -> &SelectedRecordView {
        &self.view
    }

    /// Direct witnessed record supertypes in selected declaration order.
    pub fn supertypes(&self) -> &[NodeKey] {
        &self.supertypes
    }
}

/// Complete selected types for a package with supported declarations.
///
/// The view contains no partial tables. Missing producer authority refuses.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedTypeDeclarations {
    data: StorageBox<Leased<SelectedTypeData>>,
}

#[derive(Debug, Eq, PartialEq)]
struct SelectedTypeData {
    enums: Vec<super::SelectedModelEnumShapeRow>,
    unions: Vec<super::SelectedModelUnionRow>,
    records: Vec<SelectedTypeRecord>,
    tuples: Vec<SelectedTypeTuple>,
    objects: Vec<SelectedTypeObject>,
    units: Vec<SelectedTypeUnit>,
    model_units: Vec<SelectedTypeModelUnit>,
    dimensions: Vec<SelectedTypeDimension>,
}

impl SelectedTypeDeclarations {
    /// Complete selected enum declarations and canonical cases in structural order.
    pub fn enums(&self) -> &[super::SelectedModelEnumShapeRow] {
        &self.data.enums
    }

    /// Complete selected model unions, each with its original declaration,
    /// case and payload identities, in structural order.
    pub fn unions(&self) -> &[super::SelectedModelUnionRow] {
        &self.data.unions
    }

    /// Selected records in structural identity order.
    pub fn records(&self) -> &[SelectedTypeRecord] {
        &self.data.records
    }

    /// Selected tuples in structural identity order.
    pub fn tuples(&self) -> &[SelectedTypeTuple] {
        &self.data.tuples
    }

    /// Selected objects in structural identity order.
    pub fn objects(&self) -> &[SelectedTypeObject] {
        &self.data.objects
    }

    /// Selected source units in structural identity order.
    pub fn units(&self) -> &[SelectedTypeUnit] {
        &self.data.units
    }

    /// Reached model-owned units in structural identity order.
    pub fn model_units(&self) -> &[SelectedTypeModelUnit] {
        &self.data.model_units
    }

    /// Complete dimension dependency closure of selected source units.
    pub fn dimensions(&self) -> &[SelectedTypeDimension] {
        &self.data.dimensions
    }
}

/// A typed refusal with the first failing admitted node.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error(
    "selected runtime type projection refused: {code:?} at {form:?} (native locus {denied_locus:?})"
)]
pub struct SelectedTypeDeclarationsError {
    /// Stable refusal category shared with Exact type projection.
    pub code: ExactTypeProjectionErrorCode,
    /// The first node whose selected type could not be projected.
    pub at: Option<DiagnosticNode>,
    /// The admitted family/form, or a named selected join.
    pub form: Option<DiagnosticText>,
    /// Fixed-size native location resolved against the original package and rows.
    pub denied_locus: Option<NativeJoinLocus>,
    /// The original exact stop when execution was interrupted.
    pub stop: Option<filament_exact::Stop>,
}

/// A bounded selected-type projection either refuses or returns a kernel stop.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum SelectedTypeDeclarationsBoundedError {
    /// The selected declaration rows do not match the admitted package.
    #[error(transparent)]
    Refused(SelectedTypeDeclarationsError),
    /// Kernel value, cancellation, or storage bounds stopped projection.
    #[error("selected runtime type projection stopped: {0:?}")]
    Stopped(filament_exact::Stop),
}

fn bounded_declarations_error(
    mut error: SelectedTypeDeclarationsError,
) -> SelectedTypeDeclarationsBoundedError {
    match error.stop.take() {
        Some(stop) => SelectedTypeDeclarationsBoundedError::Stopped(stop),
        None => SelectedTypeDeclarationsBoundedError::Refused(error),
    }
}

impl SelectedTypeDeclarationsError {
    /// Resolve a denied node using the package and row slices supplied to projection.
    /// Package allocations, unresolved declaration request coordinates and the
    /// external adapter, preparer and authority sources have no resolved node. Their fixed input coordinate remains in `denied_locus`;
    /// this resolver never searches for an identity after a denied charge.
    pub fn denied_node<'a>(
        &self,
        package: &'a CheckedPackageV2,
        tuple_rows: &'a [SelectedTupleDeclarationRow],
        source_unit_rows: &'a [SelectedSourceUnitRow],
    ) -> Option<&'a CheckedNodeId> {
        match self.denied_locus?.source {
            NativeJoinLocusSource::Package
            | NativeJoinLocusSource::MonitorSeed(_)
            | NativeJoinLocusSource::ReachedRow(_)
            | NativeJoinLocusSource::AdapterRow(_)
            | NativeJoinLocusSource::AuthorityRow
            | NativeJoinLocusSource::PreparationSelection(_)
            | NativeJoinLocusSource::PreparationOutput(_)
            | NativeJoinLocusSource::MonitorAuthority
            | NativeJoinLocusSource::ModelTupleRow(_)
            | NativeJoinLocusSource::ModelUnionRow(_)
            | NativeJoinLocusSource::PackageRead(..) => None,
            NativeJoinLocusSource::GraphNode(index) => package
                .resolved_graph()
                .nodes
                .get(index)
                .map(|node| &node.node_id),
            NativeJoinLocusSource::SelectedDeclaration(_)
            | NativeJoinLocusSource::IdentityDeclaration(_) => None,
            NativeJoinLocusSource::TupleRow(index) => {
                tuple_rows.get(index).map(|row| &row.structural_node)
            }
            NativeJoinLocusSource::SourceUnitRow(index) => {
                source_unit_rows.get(index).map(|row| &row.structural_node)
            }
        }
    }

    fn exhausted(budget: &NativeJoinBudget) -> Self {
        if let Some(stop) = budget.read_stop() {
            return Self {
                code: ExactTypeProjectionErrorCode::Stopped,
                at: None,
                form: None,
                denied_locus: budget.denial_locus(),
                stop: Some(stop.clone()),
            };
        }
        Self {
            code: ExactTypeProjectionErrorCode::ExhaustedWork,
            at: None,
            form: None,
            denied_locus: budget.denial_locus(),
            stop: None,
        }
    }
}

struct ProjectionBudget<'a> {
    budget: &'a mut NativeJoinBudget,
    output: StorageLease,
}

impl ProjectionBudget<'_> {
    fn stop(&self, stop: Stop) -> SelectedTypeDeclarationsError {
        SelectedTypeDeclarationsError {
            code: ExactTypeProjectionErrorCode::Stopped,
            at: None,
            form: None,
            denied_locus: self.budget.active_locus(),
            stop: Some(stop),
        }
    }

    fn vector<T>(&self) -> Result<LeasedVec<T>, SelectedTypeDeclarationsError> {
        LeasedVec::with_capacity(self.budget.storage(), 0).map_err(|stop| self.stop(stop))
    }

    fn map<K: Ord, V>(&self) -> Result<LeasedMap<K, V>, SelectedTypeDeclarationsError> {
        LeasedMap::new(self.budget.storage()).map_err(|stop| self.stop(stop))
    }

    fn retain(&mut self, lease: StorageLease) {
        self.output
            .merge(lease)
            .expect("projection output uses one storage owner");
    }

    fn copy_text(&mut self, text: &str) -> Result<Box<str>, SelectedTypeDeclarationsError> {
        native_join_storage::check_text_bytes(self.budget.bounds(), text.len())
            .map_err(|stop| self.stop(stop))?;
        let (text, lease) = native_join_storage::copy_text(text, self.budget.storage())
            .map_err(|stop| self.stop(stop))?;
        self.retain(lease);
        Ok(text)
    }

    fn copy_node(
        &mut self,
        node: &CheckedNodeId,
    ) -> Result<CheckedNodeId, SelectedTypeDeclarationsError> {
        let (node, lease) = native_join_storage::copy_node(node, self.budget.storage())
            .map_err(|stop| self.stop(stop))?;
        self.retain(lease);
        Ok(node)
    }

    fn retain_vector<T>(&mut self, vector: LeasedVec<T>) -> Vec<T> {
        let (vector, lease) = vector.into_parts();
        self.retain(lease);
        vector
    }

    fn share_type(
        &self,
        value_type: ValueType,
    ) -> Result<StorageBox<ValueType>, SelectedTypeDeclarationsError> {
        StorageBox::admitted(value_type, self.budget.bounds(), self.budget.storage())
            .map_err(|stop| self.stop(stop))
    }

    fn copy_texts(
        &mut self,
        texts: &[Box<str>],
    ) -> Result<Vec<Box<str>>, SelectedTypeDeclarationsError> {
        let mut copied = self.vector()?;
        for text in texts {
            copied
                .push(self.copy_text(text)?)
                .map_err(|stop| self.stop(stop))?;
        }
        Ok(self.retain_vector(copied))
    }

    fn copy_nodes(
        &mut self,
        nodes: &[CheckedNodeId],
    ) -> Result<Vec<CheckedNodeId>, SelectedTypeDeclarationsError> {
        let mut copied = self.vector()?;
        for node in nodes {
            copied
                .push(self.copy_node(node)?)
                .map_err(|stop| self.stop(stop))?;
        }
        Ok(self.retain_vector(copied))
    }

    fn copy_terms(
        &mut self,
        terms: &[DimensionTerm],
    ) -> Result<Vec<DimensionTerm>, SelectedTypeDeclarationsError> {
        let mut copied = self.vector()?;
        for term in terms {
            copied
                .push(DimensionTerm {
                    dimension_node_id: self.copy_node(&term.dimension_node_id)?,
                    exponent: self.copy_text(&term.exponent)?,
                })
                .map_err(|stop| self.stop(stop))?;
        }
        Ok(self.retain_vector(copied))
    }

    fn copy_rational(
        &mut self,
        row: &CheckedRational,
    ) -> Result<CheckedRational, SelectedTypeDeclarationsError> {
        Ok(CheckedRational {
            numerator: self.copy_text(&row.numerator)?,
            denominator: self.copy_text(&row.denominator)?,
        })
    }

    fn copy_effect(
        &mut self,
        row: &CheckedOperationEffect,
    ) -> Result<CheckedOperationEffect, SelectedTypeDeclarationsError> {
        let mut modifies = self.vector()?;
        for grant in &row.modifies {
            modifies
                .push(match grant {
                    CheckedFrameModification::Relationship { declaration } => {
                        CheckedFrameModification::Relationship {
                            declaration: self.copy_node(declaration)?,
                        }
                    }
                    CheckedFrameModification::Field {
                        declaration,
                        name,
                        scope,
                    } => CheckedFrameModification::Field {
                        declaration: self.copy_node(declaration)?,
                        name: self.copy_text(name)?,
                        scope: *scope,
                    },
                })
                .map_err(|stop| self.stop(stop))?;
        }
        let mut deletes_scoped = self.vector()?;
        for grant in &row.deletes_scoped {
            deletes_scoped
                .push(match grant {
                    CheckedScopedDeletion::Receiver => CheckedScopedDeletion::Receiver,
                    CheckedScopedDeletion::Parameter { name } => CheckedScopedDeletion::Parameter {
                        name: self.copy_text(name)?,
                    },
                })
                .map_err(|stop| self.stop(stop))?;
        }
        Ok(CheckedOperationEffect {
            modifies: self.retain_vector(modifies),
            creates: self.copy_nodes(&row.creates)?,
            deletes: self.copy_nodes(&row.deletes)?,
            deletes_scoped: self.retain_vector(deletes_scoped),
        })
    }

    fn package_locus(&mut self, form: &'static str) {
        self.budget.set_active_locus(Some(NativeJoinLocus {
            source: NativeJoinLocusSource::Package,
            form,
        }));
    }

    fn activate(&mut self, source: NativeJoinLocusSource, form: &'static str) {
        self.budget
            .set_active_locus(Some(NativeJoinLocus { source, form }));
    }

    fn form(&mut self, form: &'static str) {
        self.budget.set_locus_form(form);
    }

    fn charge(
        &mut self,
        _at: &CheckedNodeId,
        form: &'static str,
    ) -> Result<(), SelectedTypeDeclarationsError> {
        self.form(form);
        self.visit(1)
    }

    fn visit(&mut self, visits: u128) -> Result<(), SelectedTypeDeclarationsError> {
        self.budget
            .bounds()
            .poll()
            .map_err(|stop| SelectedTypeDeclarationsError {
                code: ExactTypeProjectionErrorCode::Stopped,
                at: None,
                form: None,
                denied_locus: None,
                stop: Some(stop),
            })?;
        if self.budget.visit(visits) {
            Ok(())
        } else {
            Err(SelectedTypeDeclarationsError::exhausted(self.budget))
        }
    }

    fn visits(
        &mut self,
        form: &'static str,
        count: usize,
    ) -> Result<(), SelectedTypeDeclarationsError> {
        self.form(form);
        self.visit(u128::try_from(count).unwrap_or(u128::MAX))
    }

    fn check_text(&mut self, text: &str) -> Result<(), SelectedTypeDeclarationsError> {
        native_join_storage::check_text_bytes(self.budget.bounds(), text.len())
            .map_err(|stop| self.stop(stop))
    }

    fn error(
        &mut self,
        code: ExactTypeProjectionErrorCode,
        at: &CheckedNodeId,
        form: &'static str,
    ) -> SelectedTypeDeclarationsError {
        if let Err(error) = self.charge_structural_id(at, "runtime_diagnostic") {
            return error;
        }
        let admitted = (|| {
            let at = DiagnosticNode::copy(at, self.budget.bounds(), self.budget.storage())?;
            let form = DiagnosticText::copy(form, self.budget.bounds(), self.budget.storage())?;
            Ok((at, form))
        })();
        match admitted {
            Ok((at, form)) => SelectedTypeDeclarationsError {
                code,
                at: Some(at),
                form: Some(form),
                denied_locus: None,
                stop: None,
            },
            Err(stop) => self.stop(stop),
        }
    }

    fn error_pair(
        &mut self,
        code: ExactTypeProjectionErrorCode,
        at: &CheckedNodeId,
        tag: &str,
        semantic: &str,
    ) -> SelectedTypeDeclarationsError {
        if let Err(error) = self.charge_structural_id(at, "runtime_diagnostic") {
            return error;
        }
        let admitted = (|| {
            let at = DiagnosticNode::copy(at, self.budget.bounds(), self.budget.storage())?;
            let form =
                DiagnosticText::pair(tag, semantic, self.budget.bounds(), self.budget.storage())?;
            Ok((at, form))
        })();
        match admitted {
            Ok((at, form)) => SelectedTypeDeclarationsError {
                code,
                at: Some(at),
                form: Some(form),
                denied_locus: None,
                stop: None,
            },
            Err(stop) => self.stop(stop),
        }
    }

    fn charge_structural_id(
        &mut self,
        at: &CheckedNodeId,
        form: &'static str,
    ) -> Result<(), SelectedTypeDeclarationsError> {
        self.form(form);
        let mut pending = self.vector()?;
        pending.push(at).map_err(|stop| self.stop(stop))?;
        while let Some(id) = pending.pop() {
            self.charge(at, form)?;
            native_join_storage::check_text_bytes(self.budget.bounds(), id.package.len())
                .map_err(|stop| self.stop(stop))?;
            for segment in &id.path {
                self.charge(at, form)?;
                match segment {
                    CheckedNodePathSegment::Name(name) => {
                        native_join_storage::check_text_bytes(self.budget.bounds(), name.len())
                            .map_err(|stop| self.stop(stop))?
                    }
                    CheckedNodePathSegment::Index(_)
                    | CheckedNodePathSegment::Operand(_)
                    | CheckedNodePathSegment::Dependency { .. } => {}
                    CheckedNodePathSegment::Node(child) => {
                        pending.push(child).map_err(|stop| self.stop(stop))?
                    }
                }
            }
        }
        Ok(())
    }

    fn charge_node_key(
        &mut self,
        at: &CheckedNodeId,
        form: &'static str,
        key: &NodeKey,
    ) -> Result<(), SelectedTypeDeclarationsError> {
        self.form(form);
        let mut pending = self.vector()?;
        pending.push(key.view()).map_err(|stop| self.stop(stop))?;
        while let Some(view) = pending.pop() {
            self.charge(at, form)?;
            native_join_storage::check_text_bytes(self.budget.bounds(), view.package().len())
                .map_err(|stop| self.stop(stop))?;
            for segment in view.path() {
                self.charge(at, form)?;
                match segment {
                    PathSegmentView::Text(text) => {
                        native_join_storage::check_text_bytes(self.budget.bounds(), text.len())
                            .map_err(|stop| self.stop(stop))?
                    }
                    PathSegmentView::Node(child) => {
                        pending.push(child).map_err(|stop| self.stop(stop))?
                    }
                }
            }
        }
        Ok(())
    }

    fn exact_read<T>(
        &mut self,
        read: impl FnOnce(&mut NativeJoinBudget) -> Result<T, ExactTypeProjectionError>,
    ) -> Result<T, ExactTypeProjectionError> {
        let previous_locus = self.budget.active_locus();
        let result = read(self.budget);
        self.budget.set_active_locus(previous_locus);
        result
    }

    fn exact_error(&mut self, error: ExactTypeProjectionError) -> SelectedTypeDeclarationsError {
        if error.code == ExactTypeProjectionErrorCode::ExhaustedWork && error.stop.is_none() {
            return SelectedTypeDeclarationsError::exhausted(self.budget);
        }
        // Moving the Exact locus and form adds no owned payload.
        SelectedTypeDeclarationsError {
            code: error.code,
            at: error.at.or(error.requested),
            form: error.form,
            denied_locus: None,
            stop: error.stop,
        }
    }

    fn exact_error_with_form(
        &mut self,
        error: ExactTypeProjectionError,
        form: &'static str,
    ) -> SelectedTypeDeclarationsError {
        if error.stop.is_some() {
            return self.exact_error(error);
        }
        if error.code == ExactTypeProjectionErrorCode::ExhaustedWork && error.stop.is_none() {
            return SelectedTypeDeclarationsError::exhausted(self.budget);
        }
        let form = match DiagnosticText::copy(form, self.budget.bounds(), self.budget.storage()) {
            Ok(form) => form,
            Err(stop) => return self.stop(stop),
        };
        SelectedTypeDeclarationsError {
            code: error.code,
            at: error.at.or(error.requested),
            form: Some(form),
            denied_locus: None,
            stop: None,
        }
    }
}

fn projected_field_type(
    package: &CheckedPackageV2,
    identities: &SelectedExactIdentities,
    member_type: Option<&MemberType>,
    optional: bool,
    at: &CheckedNodeId,
    form: &'static str,
    ctx: &mut ProjectionBudget<'_>,
) -> Result<ValueType, SelectedTypeDeclarationsError> {
    let member_type = member_type
        .ok_or_else(|| ctx.error(ExactTypeProjectionErrorCode::UnsupportedExactType, at, form))?;
    let member_type = if optional {
        match member_type {
            MemberType::Option(inner) => inner.as_ref(),
            _ => {
                return Err(ctx.error(
                    ExactTypeProjectionErrorCode::UnsupportedExactType,
                    at,
                    form,
                ));
            }
        }
    } else {
        member_type
    };
    ctx.exact_read(|budget| project_record_field_type(package, identities, member_type, at, budget))
        .map_err(|error| ctx.exact_error_with_form(error, form))
}

impl CheckedPackageV2 {
    /// Project every selected record, tuple, object and source unit as one bounded view.
    ///
    /// Enum shapes must first join through `with_admitted_model_enum_rows`.
    /// Model-unit selections return a typed refusal before a view is exposed.
    /// Identity rows must originate from
    /// the stage selecting the same documents; IR checks their structural join
    /// but cannot authenticate an opaque Exact key supplied by another caller.
    /// The caller budget limits discrete visits; owned storage is leased from its
    /// storage owner and released when the view drops.
    pub fn project_selected_type_declarations(
        &self,
        identities: &SelectedExactIdentities,
        tuple_rows: &[SelectedTupleDeclarationRow],
        source_unit_rows: &[SelectedSourceUnitRow],
        budget: &mut NativeJoinBudget,
    ) -> Result<SelectedTypeDeclarations, SelectedTypeDeclarationsError> {
        self.project_type_declarations_for_nodes(
            identities,
            tuple_rows,
            source_unit_rows,
            budget,
            None,
        )
    }

    /// Project selected runtime types under caller value and storage bounds.
    pub fn project_selected_type_declarations_bounded(
        &self,
        identities: &SelectedExactIdentities,
        tuple_rows: &[SelectedTupleDeclarationRow],
        source_unit_rows: &[SelectedSourceUnitRow],
        bounds: &filament_exact::Bounds,
        storage: &filament_exact::StorageBudget,
    ) -> Result<SelectedTypeDeclarations, SelectedTypeDeclarationsBoundedError> {
        let mut budget = NativeJoinBudget::unlimited().with_execution(bounds, storage);
        self.project_selected_type_declarations(
            identities,
            tuple_rows,
            source_unit_rows,
            &mut budget,
        )
        .map_err(bounded_declarations_error)
    }

    #[implements("FR-354-AC-17", "FR-354-AC-18", "FR-354-AC-19")]
    pub(super) fn project_type_declarations_for_nodes(
        &self,
        identities: &SelectedExactIdentities,
        tuple_rows: &[SelectedTupleDeclarationRow],
        source_unit_rows: &[SelectedSourceUnitRow],
        budget: &mut NativeJoinBudget,
        reached: Option<&[CheckedNodeId]>,
    ) -> Result<SelectedTypeDeclarations, SelectedTypeDeclarationsError> {
        budget.begin();
        let previous_locus = budget.active_locus();
        budget.set_active_locus(Some(NativeJoinLocus {
            source: NativeJoinLocusSource::Package,
            form: "runtime_projection",
        }));
        let result = (|| {
            let output =
                budget
                    .storage()
                    .reserve(0)
                    .map_err(|stop| SelectedTypeDeclarationsError {
                        code: ExactTypeProjectionErrorCode::Stopped,
                        at: None,
                        form: None,
                        denied_locus: budget.active_locus(),
                        stop: Some(stop),
                    })?;
            let mut ctx = ProjectionBudget { budget, output };

            let mut selected_source_units = ctx.vector()?;

            let mut selected_model_units = ctx.vector()?;

            let mut selected_declarations = ctx.vector()?;
            let mut reached_nodes = ctx.vector()?;
            if let Some(reached) = reached {
                for (request_index, id) in reached.iter().enumerate() {
                    ctx.activate(
                        NativeJoinLocusSource::ReachedRow(request_index),
                        "reached_graph_node",
                    );
                    ctx.charge_structural_id(id, "reached_graph_node")?;
                    let Some((position, node)) = self.node_with_position(id) else {
                        return Err(ctx.error(
                            ExactTypeProjectionErrorCode::UnknownNode,
                            id,
                            "graph_node",
                        ));
                    };
                    ctx.activate(
                        NativeJoinLocusSource::GraphNode(position),
                        "reached_graph_node",
                    );

                    reached_nodes
                        .push((position, (node, &self.node_kinds()[position])))
                        .map_err(|stop| ctx.stop(stop))?;
                }
            }
            for (index, (node, kind)) in self
                .resolved_graph()
                .nodes
                .iter()
                .zip(self.node_kinds())
                .enumerate()
                .take(if reached.is_none() {
                    self.resolved_graph().nodes.len()
                } else {
                    0
                })
                .chain(reached_nodes.iter().copied())
            {
                ctx.activate(NativeJoinLocusSource::GraphNode(index), "graph_node");
                ctx.charge(&node.node_id, "graph_node")?;
                if reached.is_some() {
                    ctx.charge_structural_id(&node.node_id, "reached_declaration_lookup")?;
                    if let Some(declaration) = self.models.selected_declaration_entry(&node.node_id)
                    {
                        selected_declarations
                            .push((
                                &node.node_id,
                                declaration,
                                NativeJoinLocusSource::GraphNode(index),
                            ))
                            .map_err(|stop| ctx.stop(stop))?;
                    }
                }
                if *kind == CheckedNodeKind::ScalarType(ScalarTypeForm::Unit)
                    && matches!(node.owner, Some(CheckedNodeOwner::Source { .. }))
                {
                    ctx.charge_structural_id(&node.node_id, "selected_source_unit")?;

                    selected_source_units
                        .push((index, &node.node_id))
                        .map_err(|stop| ctx.stop(stop))?;
                } else if reached.is_some()
                    && *kind == CheckedNodeKind::ScalarType(ScalarTypeForm::Unit)
                    && matches!(node.owner, Some(CheckedNodeOwner::Model { .. }))
                {
                    ctx.charge_structural_id(&node.node_id, "selected_model_unit")?;

                    selected_model_units
                        .push((index, &node.node_id))
                        .map_err(|stop| ctx.stop(stop))?;
                } else if *kind == CheckedNodeKind::ScalarType(ScalarTypeForm::Enum)
                    && matches!(node.owner, Some(CheckedNodeOwner::Source { .. }))
                {
                    let projection = ctx
                        .exact_read(|budget| {
                            self.project_exact_type(&node.node_id, identities, budget)
                        })
                        .map_err(|error| ctx.exact_error(error))?;
                    if projection.source_enum_view().is_none() {
                        return Err(ctx.error(
                            ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                            &node.node_id,
                            "selected_source_enum",
                        ));
                    }
                } else if matches!(
                    kind,
                    CheckedNodeKind::ScalarType(
                        ScalarTypeForm::Unit | ScalarTypeForm::Enum | ScalarTypeForm::CompoundUnit
                    )
                ) {
                    return Err(ctx.error_pair(
                        ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                        &node.node_id,
                        &node.node_tag,
                        &node.semantic_form,
                    ));
                }
            }

            if reached.is_none() {
                for (index, (id, declaration)) in self.models.selected_declarations().enumerate() {
                    let source = NativeJoinLocusSource::SelectedDeclaration(index);
                    ctx.activate(source, "selected_declaration_index");
                    ctx.charge(id, "selected_declaration_index")?;

                    selected_declarations
                        .push((id, declaration, source))
                        .map_err(|stop| ctx.stop(stop))?;
                }
            }
            ctx.package_locus("selected_declaration_index");

            let mut by_original = ctx.map()?;
            for &(id, declaration, source) in &selected_declarations {
                ctx.activate(source, "selected_declaration");
                ctx.charge(id, "selected_declaration")?;

                if by_original
                    .insert(
                        (declaration.selection, declaration.node.as_ref()),
                        (id, declaration.form),
                    )
                    .map_err(|stop| ctx.stop(stop))?
                    .is_some()
                {
                    return Err(ctx.error(
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        id,
                        "selected_declaration",
                    ));
                }
                if declaration.form == DeclarationForm::VariantType {
                    ctx.charge_structural_id(id, "selected_variant")?;
                    let cases = self
                        .models
                        .selected_models()
                        .get(declaration.selection)
                        .and_then(|model| model.variant_types.get(&declaration.node))
                        .ok_or_else(|| {
                            ctx.error(
                                ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                                id,
                                "selected_variant",
                            )
                        })?;
                    let mut is_enum = true;
                    for case in cases.values() {
                        ctx.charge(id, "selected_variant_case")?;
                        is_enum &= case.payload.is_none();
                    }
                    if is_enum {
                        let mut found = false;
                        for row in identities.model_enum_rows() {
                            ctx.charge(&row.structural_node, "selected_variant")?;
                            found |= &row.structural_node == id;
                        }
                        if !found {
                            return Err(ctx.error(
                                ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                                id,
                                "selected_variant",
                            ));
                        }
                    } else {
                        let mut found = false;
                        for row in identities.model_union_rows() {
                            ctx.charge(&row.structural_node, "selected_union")?;
                            found |= &row.structural_node == id;
                        }
                        if !found {
                            return Err(ctx.error(
                                ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                                id,
                                "selected_union",
                            ));
                        }
                    }
                }
            }

            // An admitted selected document can declare types that no graph node
            // currently names. Such a document cannot yield a complete runtime
            // environment from this graph and must refuse as a whole.
            for (selection, model) in self.models.selected_models().iter().enumerate() {
                if reached.is_some() {
                    continue;
                }
                ctx.activate(
                    NativeJoinLocusSource::GraphNode(model.root),
                    "selected_document_type",
                );
                let root = &self
                    .resolved_graph()
                    .nodes
                    .get(model.root)
                    .expect("admitted selected model root is a graph node")
                    .node_id;
                for original in model.record_types.keys().chain(model.object_types.keys()) {
                    if model.end_declaration_form(original)
                        == Some(DeclarationForm::SystemsInterface)
                        || model.state_machines.contains(original)
                        || model.processes.contains(original)
                    {
                        continue;
                    }
                    ctx.charge(root, "selected_document_type")?;
                    if !by_original.contains_key(&(selection, original.as_ref())) {
                        return Err(ctx.error(
                            ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                            root,
                            "selected_document_type",
                        ));
                    }
                }
                for original in model.tuple_types.keys() {
                    ctx.charge(root, "selected_document_tuple")?;
                    if !by_original.contains_key(&(selection, original.as_ref())) {
                        return Err(ctx.error(
                            ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                            root,
                            "selected_document_tuple",
                        ));
                    }
                }
                for original in model.variant_types.keys() {
                    ctx.charge(root, "selected_document_type")?;
                    if !by_original.contains_key(&(selection, original.as_ref())) {
                        return Err(ctx.error(
                            ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                            root,
                            "selected_variant",
                        ));
                    }
                }
                if !model.units.is_empty() {
                    ctx.charge(root, "selected_unit")?;
                    return Err(ctx.error(
                        ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                        root,
                        "selected_unit",
                    ));
                }
            }

            ctx.package_locus("runtime_identity_indices");

            let mut model_unit_by_node = ctx.map()?;
            let mut tuple_by_node = ctx.map()?;
            let mut source_unit_by_node = ctx.map()?;
            let mut exact_keys = ctx.vector()?;
            for (index, row) in identities.declaration_rows().enumerate() {
                ctx.activate(
                    NativeJoinLocusSource::IdentityDeclaration(index),
                    "selected_exact_key",
                );
                ctx.charge(&row.structural_node, "selected_exact_key")?;
                let key = match &row.exact_identity {
                    SelectedExactIdentity::Record(key)
                    | SelectedExactIdentity::Union(key)
                    | SelectedExactIdentity::DeclaredUnit(UnitId::Declared(key)) => Some(key),
                    SelectedExactIdentity::Object(_)
                    | SelectedExactIdentity::DeclaredUnit(UnitId::Compound(_)) => None,
                };
                if let Some(key) = key {
                    ctx.charge_node_key(&row.structural_node, "selected_exact_key", key)?;

                    exact_keys
                        .insert_unique(key)
                        .map_err(|stop| ctx.stop(stop))?;
                }
                if row.form == super::SelectedExactDeclarationForm::DeclaredUnit {
                    model_unit_by_node
                        .insert(&row.structural_node, row)
                        .map_err(|stop| ctx.stop(stop))?;
                }
            }
            for (index, row) in tuple_rows.iter().enumerate() {
                ctx.activate(NativeJoinLocusSource::TupleRow(index), "selected_tuple_row");
                ctx.charge(&row.structural_node, "selected_tuple_row")?;
                ctx.charge_structural_id(&row.structural_node, "selected_tuple_row")?;
                ctx.check_text(&row.selected_document)?;
                ctx.check_text(&row.original_identity)?;
                ctx.charge_node_key(&row.structural_node, "selected_tuple_row", &row.node_key)?;
            }
            for (index, row) in source_unit_rows.iter().enumerate() {
                ctx.activate(
                    NativeJoinLocusSource::SourceUnitRow(index),
                    "selected_source_unit_row",
                );
                ctx.charge(&row.structural_node, "selected_source_unit_row")?;
                ctx.charge_structural_id(&row.structural_node, "selected_source_unit_row")?;
                ctx.check_text(&row.source_authority)?;
                ctx.check_text(&row.source_identity)?;
                for segment in &row.qualified_declaration {
                    ctx.charge(&row.structural_node, "selected_source_unit_row")?;
                    ctx.check_text(segment)?;
                }
                if let UnitId::Declared(key) = &row.unit_id {
                    ctx.charge_node_key(&row.structural_node, "selected_source_unit_row", key)?;
                }
            }
            // The checked join remains the sole semantic tuple/unit authority.
            let admitted_identities = ctx
                .exact_read(|budget| {
                    identities.with_admitted_type_rows(self, tuple_rows, source_unit_rows, budget)
                })
                .map_err(|error| ctx.exact_error(error))?;
            for (index, row) in tuple_rows.iter().enumerate() {
                ctx.activate(
                    NativeJoinLocusSource::TupleRow(index),
                    "selected_tuple_index",
                );

                if tuple_by_node
                    .insert(&row.structural_node, row)
                    .map_err(|stop| ctx.stop(stop))?
                    .is_some()
                    || !exact_keys
                        .insert_unique(&row.node_key)
                        .map_err(|stop| ctx.stop(stop))?
                {
                    return Err(ctx.error(
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        &row.structural_node,
                        "selected_tuple_row",
                    ));
                }
            }
            for (index, row) in source_unit_rows.iter().enumerate() {
                ctx.activate(
                    NativeJoinLocusSource::SourceUnitRow(index),
                    "selected_source_unit_index",
                );
                let UnitId::Declared(key) = &row.unit_id else {
                    unreachable!("checked declared domain")
                };

                if source_unit_by_node
                    .insert(&row.structural_node, row)
                    .map_err(|stop| ctx.stop(stop))?
                    .is_some()
                    || !exact_keys
                        .insert_unique(key)
                        .map_err(|stop| ctx.stop(stop))?
                {
                    return Err(ctx.error(
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        &row.structural_node,
                        "selected_source_unit_row",
                    ));
                }
            }
            for (position, id) in &selected_source_units {
                ctx.activate(
                    NativeJoinLocusSource::GraphNode(*position),
                    "selected_source_unit",
                );
                ctx.charge(id, "selected_source_unit")?;
                if !source_unit_by_node.contains_key(id) {
                    return Err(ctx.error(
                        ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                        id,
                        "selected_source_unit",
                    ));
                }
            }

            for (position, id) in &selected_model_units {
                ctx.activate(
                    NativeJoinLocusSource::GraphNode(*position),
                    "selected_model_unit",
                );
                ctx.charge_structural_id(id, "selected_model_unit")?;
                if !model_unit_by_node.contains_key(id) {
                    return Err(ctx.error(
                        ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                        id,
                        "selected_model_unit",
                    ));
                }
            }

            let identities = &admitted_identities;
            ctx.package_locus("runtime_declarations");

            let mut enums = ctx.vector()?;
            for row in identities.model_enum_rows() {
                ctx.charge_structural_id(&row.structural_node, "selected_enum_output")?;
                ctx.check_text(&row.selected_document)?;
                ctx.check_text(&row.original_identity)?;
                for case in &row.cases {
                    ctx.charge_structural_id(&case.structural_node, "selected_enum_case_output")?;
                    ctx.check_text(&case.case)?;
                    ctx.check_text(&case.member_original_identity)?;
                    ctx.check_text(case.variant.case())?;
                }

                let (row, lease) = native_join_storage::RowCopy::new(ctx.budget.storage())
                    .and_then(|copy| copy.model_enum(row))
                    .map_err(|stop| ctx.stop(stop))?;
                enums.push(row).map_err(|stop| ctx.stop(stop))?;
                ctx.retain(lease);
            }
            let mut unions = ctx.vector()?;
            for row in identities.model_union_rows() {
                ctx.charge_structural_id(&row.structural_node, "selected_union_output")?;
                ctx.check_text(&row.selected_document)?;

                let (row, lease) = native_join_storage::RowCopy::new(ctx.budget.storage())
                    .and_then(|copy| copy.model_union(row))
                    .map_err(|stop| ctx.stop(stop))?;
                unions.push(row).map_err(|stop| ctx.stop(stop))?;
                ctx.retain(lease);
            }
            let mut records = ctx.vector()?;
            let mut tuples = ctx.vector()?;
            let mut objects = ctx.vector()?;
            for &(id, declaration, source) in &selected_declarations {
                ctx.activate(source, "selected_declaration");
                ctx.charge(id, "selected_declaration")?;
                let Some(model) = self.models.selected_models().get(declaration.selection) else {
                    return Err(ctx.error(
                        ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                        id,
                        "selected_model",
                    ));
                };
                let (supertypes, expected_form) = match declaration.form {
                    DeclarationForm::RecordValueType => (
                        model
                            .record_types
                            .get(&declaration.node)
                            .map(|value| value.supertypes.as_slice()),
                        DeclarationForm::RecordValueType,
                    ),
                    DeclarationForm::ObjectType => (
                        model
                            .object_types
                            .get(&declaration.node)
                            .map(|value| value.supertypes.as_slice()),
                        DeclarationForm::ObjectType,
                    ),
                    DeclarationForm::TupleValueType => (None, DeclarationForm::TupleValueType),
                    _ => continue,
                };
                let supertypes = if declaration.form == DeclarationForm::TupleValueType {
                    &[][..]
                } else {
                    supertypes.ok_or_else(|| {
                        ctx.error(
                            ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                            id,
                            declaration.form.form(),
                        )
                    })?
                };

                let mut record_parents = ctx.vector()?;
                let mut object_parents = ctx.vector()?;
                for original in supertypes {
                    ctx.charge(id, "selected_supertype")?;
                    let Some((parent_id, parent_form)) =
                        by_original.get(&(declaration.selection, original.as_ref()))
                    else {
                        return Err(ctx.error(
                            ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                            id,
                            "selected_supertype",
                        ));
                    };
                    if *parent_form != expected_form {
                        return Err(ctx.error(
                            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                            parent_id,
                            "selected_supertype",
                        ));
                    }
                    let identity = identities
                        .declaration_identity(self, parent_id)
                        .map_err(|code| ctx.error(code, parent_id, "selected_supertype"))?;
                    match (declaration.form, identity) {
                        (DeclarationForm::RecordValueType, SelectedExactIdentity::Record(key)) => {
                            record_parents
                                .push(key.clone())
                                .map_err(|stop| ctx.stop(stop))?;
                        }
                        (DeclarationForm::ObjectType, SelectedExactIdentity::Object(key)) => {
                            object_parents
                                .push(key.clone())
                                .map_err(|stop| ctx.stop(stop))?;
                        }
                        _ => {
                            return Err(ctx.error(
                                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                                parent_id,
                                "selected_supertype",
                            ));
                        }
                    }
                }
                match declaration.form {
                    DeclarationForm::TupleValueType => {
                        let Some(row) = tuple_by_node.get(id) else {
                            return Err(ctx.error(
                                ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                                id,
                                "tuple_value_type",
                            ));
                        };
                        let Some(positions) = model.tuple_types.get(&declaration.node) else {
                            return Err(ctx.error(
                                ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                                id,
                                "tuple_value_type",
                            ));
                        };

                        let mut projected = ctx.vector()?;
                        for position in positions {
                            ctx.charge(id, "tuple_position")?;
                            let member_type = model
                                .element_type_runtime(position, ctx.budget)
                                .map_err(|_| SelectedTypeDeclarationsError::exhausted(ctx.budget))?
                                .ok_or_else(|| {
                                    ctx.error(
                                        ExactTypeProjectionErrorCode::UnsupportedExactType,
                                        id,
                                        "tuple_position",
                                    )
                                })?;
                            let value_type = projected_field_type(
                                self,
                                identities,
                                Some(&member_type),
                                false,
                                id,
                                "tuple_position",
                                &mut ctx,
                            )?;

                            projected.push(value_type).map_err(|stop| ctx.stop(stop))?;
                        }

                        tuples
                            .push(SelectedTypeTuple {
                                original_identity: ctx.copy_text(&declaration.node)?,
                                node_key: row.node_key.clone(),
                                positions: StorageBox::admitted(
                                    projected,
                                    ctx.budget.bounds(),
                                    ctx.budget.storage(),
                                )
                                .map_err(|stop| ctx.stop(stop))?,
                            })
                            .map_err(|stop| ctx.stop(stop))?;
                    }
                    DeclarationForm::RecordValueType => {
                        let projection = self
                            .project_exact_type(id, identities, ctx.budget)
                            .map_err(|error| ctx.exact_error(error))?;
                        let view = projection.record_view().ok_or_else(|| {
                            ctx.error(
                                ExactTypeProjectionErrorCode::UnsupportedExactType,
                                id,
                                "record_value_type",
                            )
                        })?;

                        records
                            .push(SelectedTypeRecord {
                                original_identity: ctx.copy_text(&declaration.node)?,
                                view: view.clone(),
                                supertypes: ctx.retain_vector(record_parents),
                            })
                            .map_err(|stop| ctx.stop(stop))?;
                    }
                    DeclarationForm::ObjectType => {
                        ctx.charge(id, "object_type")?;
                        let declared =
                            model.object_types.get(&declaration.node).ok_or_else(|| {
                                ctx.error(
                                    ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                                    id,
                                    "object_type",
                                )
                            })?;

                        let mut projected_operations = ctx.vector()?;
                        for operation in &declared.operations {
                            ctx.charge(id, "object_operation")?;
                            let name = super::model_members::member_name(&operation.identity);
                            let row = self
                                .selected_operation_effect(&model.identity, id, name)
                                .ok_or_else(|| {
                                    ctx.error(
                                        ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                                        id,
                                        "object_operation_effect",
                                    )
                                })?;

                            let mut parameters = ctx.vector()?;
                            for parameter in &operation.parameters {
                                ctx.charge(id, "object_operation_parameter")?;
                                let name = parameter.name.as_ref().ok_or_else(|| {
                                    ctx.error(
                                        ExactTypeProjectionErrorCode::UnsupportedExactType,
                                        id,
                                        "object_operation_parameter_name",
                                    )
                                })?;
                                let member_type =
                                    model.slot_type_runtime(parameter, ctx.budget).map_err(
                                        |_| SelectedTypeDeclarationsError::exhausted(ctx.budget),
                                    )?;
                                let value_type = projected_field_type(
                                    self,
                                    identities,
                                    member_type.as_deref(),
                                    false,
                                    id,
                                    "object_operation_parameter_type",
                                    &mut ctx,
                                )?;

                                parameters
                                    .push(SelectedTypeOperationParameter {
                                        name: ctx.copy_text(name)?,
                                        value_type: ctx.share_type(value_type)?,
                                    })
                                    .map_err(|stop| ctx.stop(stop))?;
                            }
                            let result = operation
                                .result
                                .as_ref()
                                .map(|slot| {
                                    ctx.charge(id, "object_operation_result")?;
                                    let member_type = model
                                        .slot_type_runtime(slot, ctx.budget)
                                        .map_err(|_| {
                                            SelectedTypeDeclarationsError::exhausted(ctx.budget)
                                        })?;
                                    projected_field_type(
                                        self,
                                        identities,
                                        member_type.as_deref(),
                                        false,
                                        id,
                                        "object_operation_result_type",
                                        &mut ctx,
                                    )
                                })
                                .transpose()?
                                .map(|value| ctx.share_type(value))
                                .transpose()?;
                            let effect = &row.effect;
                            for _ in &effect.modifies {
                                ctx.charge(id, "object_operation_effect")?;
                            }
                            for _ in &effect.creates {
                                ctx.charge(id, "object_operation_effect")?;
                            }
                            for _ in &effect.deletes {
                                ctx.charge(id, "object_operation_effect")?;
                            }
                            for _ in &effect.deletes_scoped {
                                ctx.charge(id, "object_operation_effect")?;
                            }

                            projected_operations
                                .push(SelectedTypeObjectOperation {
                                    identity: ctx.copy_text(&operation.identity)?,
                                    name: ctx.copy_text(name)?,
                                    parameters: ctx.retain_vector(parameters),
                                    result,
                                    effect: ctx.copy_effect(effect)?,
                                    provenance: CheckedOperationEffectProvenance {
                                        origin: row.provenance.origin,
                                        member: ctx.copy_text(&row.provenance.member)?,
                                    },
                                })
                                .map_err(|stop| ctx.stop(stop))?;
                        }
                        for field in &declared.fields {
                            ctx.charge(id, "declared_object_field")?;
                            if field.redefines.is_some() {
                                return Err(ctx.error(
                                    ExactTypeProjectionErrorCode::UnsupportedExactType,
                                    id,
                                    "object_field_redefinition",
                                ));
                            }
                        }
                        let effective_id = match identities
                            .declaration_identity(self, id)
                            .map_err(|code| ctx.error(code, id, "object_type"))?
                        {
                            SelectedExactIdentity::Object(key) => key.clone(),
                            _ => {
                                return Err(ctx.error(
                                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                                    id,
                                    "object_type",
                                ));
                            }
                        };
                        let (ambiguous, fields) =
                            self.models.selected_object_fields(id).ok_or_else(|| {
                                ctx.error(
                                    ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                                    id,
                                    "object_type_fields",
                                )
                            })?;
                        if ambiguous.is_some() {
                            return Err(ctx.error(
                                ExactTypeProjectionErrorCode::UnsupportedExactType,
                                id,
                                "ambiguous_object_field",
                            ));
                        }

                        let mut projected_fields = ctx.vector()?;
                        let mut effective_clocks = ctx.vector()?;
                        for field in fields {
                            ctx.charge(id, "object_field")?;
                            if field.clock_only {
                                effective_clocks
                                    .push(field.identity)
                                    .map_err(|stop| ctx.stop(stop))?;
                                continue;
                            }
                            let value_type = projected_field_type(
                                self,
                                identities,
                                field.member_type,
                                field.optional,
                                id,
                                "object_field_type",
                                &mut ctx,
                            )?;

                            projected_fields
                                .push(SelectedTypeObjectField {
                                    original_identity: ctx.copy_text(field.identity)?,
                                    name: ctx.copy_text(field.name)?,
                                    value_type: ctx.share_type(value_type)?,
                                    presence: if field.optional {
                                        Presence::Optional
                                    } else {
                                        Presence::Required
                                    },
                                })
                                .map_err(|stop| ctx.stop(stop))?;
                        }

                        let mut by_identity = ctx.map()?;
                        let data_fields = projected_fields
                            .iter()
                            .map(|field| (field.original_identity(), Some(field)));
                        let clock_fields = effective_clocks
                            .iter()
                            .copied()
                            .map(|identity| (identity, None));
                        for (identity, data) in data_fields.chain(clock_fields) {
                            ctx.charge(id, "object_field_join")?;

                            if by_identity
                                .insert(identity, data)
                                .map_err(|stop| ctx.stop(stop))?
                                .is_some()
                            {
                                return Err(ctx.error(
                                    ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                                    id,
                                    "object_field_join",
                                ));
                            }
                        }

                        let mut declared_fields = ctx.vector()?;
                        let mut declared_clock_fields = ctx.vector()?;
                        for (authored_position, field) in declared.fields.iter().enumerate() {
                            ctx.charge(id, "declared_object_field")?;
                            let projected =
                                by_identity.get(field.identity.as_ref()).ok_or_else(|| {
                                    ctx.error(
                                        ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                                        id,
                                        "declared_object_field",
                                    )
                                })?;
                            let Some(projected) = projected else {
                                ctx.charge(id, "declared_clock_field")?;
                                let name = super::model_members::member_name(&field.identity);

                                declared_clock_fields
                                    .push(SelectedTypeObjectClockField {
                                        original_identity: ctx.copy_text(&field.identity)?,
                                        name: ctx.copy_text(name)?,
                                        presence: if field.optional {
                                            Presence::Optional
                                        } else {
                                            Presence::Required
                                        },
                                        declaring_object: ctx.copy_node(id)?,
                                        authored_position,
                                    })
                                    .map_err(|stop| ctx.stop(stop))?;
                                continue;
                            };

                            declared_fields
                                .push(SelectedTypeObjectField {
                                    original_identity: ctx
                                        .copy_text(projected.original_identity())?,
                                    name: ctx.copy_text(projected.name())?,
                                    value_type: projected.value_type.clone(),
                                    presence: projected.presence,
                                })
                                .map_err(|stop| ctx.stop(stop))?;
                        }

                        drop(by_identity);
                        objects
                            .push(SelectedTypeObject {
                                original_identity: ctx.copy_text(&declaration.node)?,
                                effective_id,
                                supertypes: ctx.retain_vector(object_parents),
                                declared_fields: ctx.retain_vector(declared_fields),
                                declared_clock_fields: ctx.retain_vector(declared_clock_fields),
                                fields: ctx.retain_vector(projected_fields),
                                operations: ctx.retain_vector(projected_operations),
                            })
                            .map_err(|stop| ctx.stop(stop))?;
                    }
                    _ => unreachable!("selected runtime declaration form was checked"),
                }
            }
            selected_source_units.sort_by(|(_, left), (_, right)| left.cmp(right));
            ctx.package_locus("runtime_nominal_rows");

            let mut requested_units = ctx.vector()?;
            let mut requested_positions = ctx.vector()?;
            let mut dimension_positions = ctx.vector()?;
            let mut nominal_rows = ctx.vector()?;
            for &(position, id) in &selected_source_units {
                ctx.activate(
                    NativeJoinLocusSource::GraphNode(position),
                    "selected_source_unit",
                );

                let (node, lease) = native_join_storage::copy_node(id, ctx.budget.storage())
                    .map_err(|stop| ctx.stop(stop))?;
                requested_units.push(node).map_err(|stop| ctx.stop(stop))?;
                requested_units.retain_payload(lease);
                requested_positions
                    .push(position)
                    .map_err(|stop| ctx.stop(stop))?;
            }
            for (index, id) in requested_units.iter().enumerate() {
                let position = requested_positions[index];
                ctx.activate(
                    NativeJoinLocusSource::GraphNode(position),
                    "selected_source_unit",
                );
                ctx.charge(id, "selected_source_unit")?;
                let row = source_unit_by_node
                    .get(id)
                    .expect("checked complete source-unit rows");
                let node = &self.resolved_graph().nodes[position];

                nominal_rows
                    .push(NominalDeclarationRow {
                        node: id,
                        owner: node.owner.as_ref().expect("admitted source owner"),
                        declaration: node
                            .declaration
                            .as_ref()
                            .expect("admitted source declaration"),
                        identity: NominalIdentity::Unit(&row.unit_id),
                    })
                    .map_err(|stop| ctx.stop(stop))?;
            }
            let unit_read = self
                .read_unit_definition_runtime(
                    &requested_units,
                    &nominal_rows,
                    &requested_positions,
                    &mut dimension_positions,
                    ctx.budget,
                )
                .map_err(|error| {
                    if let Some(stop) = error.stop {
                        return ctx.stop(stop);
                    }
                    if ctx.budget.read_stop().is_some() || ctx.budget.visit_denial().is_some() {
                        return SelectedTypeDeclarationsError::exhausted(ctx.budget);
                    }
                    let code = match error.code {
                        NominalReadCode::MissingNode => ExactTypeProjectionErrorCode::UnknownNode,
                        NominalReadCode::MissingWitness => {
                            ExactTypeProjectionErrorCode::UnavailableIdentityWitness
                        }
                        NominalReadCode::ForeignWitness => {
                            ExactTypeProjectionErrorCode::MismatchedIdentityWitness
                        }
                        NominalReadCode::ConflictingWitness => {
                            ExactTypeProjectionErrorCode::ConflictingIdentityWitness
                        }
                        NominalReadCode::UnsupportedForm
                        | NominalReadCode::UnresolvedConversion => {
                            ExactTypeProjectionErrorCode::UnsupportedExactType
                        }
                        NominalReadCode::LimitReached => {
                            ExactTypeProjectionErrorCode::ExhaustedWork
                        }
                        NominalReadCode::Stopped => ExactTypeProjectionErrorCode::Stopped,
                    };
                    ctx.error(code, error.node, "selected_source_unit")
                })?;
            ctx.package_locus("runtime_unit_results");

            let mut units = ctx.vector()?;
            for (index, unit) in unit_read.units.iter().enumerate() {
                ctx.activate(
                    NativeJoinLocusSource::ReachedRow(index),
                    "selected_source_unit_result",
                );
                ctx.charge_structural_id(&unit.node.node_id, "selected_source_unit_result")?;
                let (position, _) = self
                    .node_with_position(&unit.node.node_id)
                    .expect("read admitted source unit");
                ctx.activate(
                    NativeJoinLocusSource::GraphNode(position),
                    "selected_source_unit",
                );
                ctx.charge(&unit.node.node_id, "selected_source_unit")?;
                ctx.charge_structural_id(&unit.node.node_id, "selected_source_unit")?;
                let Some(row) = source_unit_by_node.get(&unit.node.node_id) else {
                    continue;
                };

                units
                    .push(SelectedTypeUnit {
                        structural_node: ctx.copy_node(&unit.node.node_id)?,
                        source_authority: ctx.copy_text(&row.source_authority)?,
                        source_identity: ctx.copy_text(&row.source_identity)?,
                        qualified_declaration: ctx.copy_texts(&row.qualified_declaration)?,
                        unit_id: unit.identity.clone(),
                        dimension_node: ctx.copy_node(&unit.dimension.node_id)?,
                        dimension_terms: ctx.copy_terms(unit.dimension_terms)?,
                        target_node: unit
                            .target
                            .map(|node| ctx.copy_node(&node.node_id))
                            .transpose()?,
                        scale: ctx.copy_rational(unit.scale)?,
                        offset: ctx.copy_rational(unit.offset)?,
                    })
                    .map_err(|stop| ctx.stop(stop))?;
            }
            let mut dimensions = ctx.vector()?;
            for (index, dimension) in unit_read.dimensions.iter().enumerate() {
                ctx.activate(
                    NativeJoinLocusSource::GraphNode(dimension_positions[index]),
                    "selected_dimension",
                );

                dimensions
                    .push(SelectedTypeDimension {
                        structural_node: ctx.copy_node(&dimension.node.node_id)?,
                        terms: ctx.copy_terms(dimension.terms)?,
                    })
                    .map_err(|stop| ctx.stop(stop))?;
            }
            ctx.package_locus("runtime_model_units");

            let mut model_units = ctx.vector()?;
            if let Some(reached) = reached {
                let find_model_node =
                    |model_identity: &str,
                     original: &str,
                     form: ScalarTypeForm,
                     ctx: &mut ProjectionBudget<'_>,
                     at: &CheckedNodeId|
                     -> Result<&CheckedNodeId, SelectedTypeDeclarationsError> {
                        for candidate in reached {
                            ctx.charge_structural_id(candidate, "model_unit_dependency")?;
                            let Some(node) = self.node(candidate) else {
                                continue;
                            };
                            if self.node_kind(candidate) == Some(CheckedNodeKind::ScalarType(form))
                                && matches!(&node.owner, Some(CheckedNodeOwner::Model { identity, node })
                                if identity.as_ref() == model_identity && node.as_ref() == original)
                            {
                                return Ok(candidate);
                            }
                        }
                        Err(ctx.error(
                            ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                            at,
                            "model_unit_dependency",
                        ))
                    };
                for (position, id) in &selected_model_units {
                    ctx.activate(NativeJoinLocusSource::GraphNode(*position), "model_unit");
                    ctx.charge(id, "model_unit")?;
                    let row = model_unit_by_node
                        .get(*id)
                        .expect("checked complete model unit rows");
                    let Some(CheckedNodeOwner::Model {
                        identity,
                        node: original,
                    }) = self.node(id).and_then(|node| node.owner.as_ref())
                    else {
                        return Err(ctx.error(
                            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                            id,
                            "model_unit_owner",
                        ));
                    };
                    ctx.charge(id, "model_unit_selection")?;
                    let model = self.models.selected_model(identity).ok_or_else(|| {
                        ctx.error(
                            ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                            id,
                            "model_unit_selection",
                        )
                    })?;
                    let unit = model.units.get(original).ok_or_else(|| {
                        ctx.error(
                            ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                            id,
                            "model_unit",
                        )
                    })?;
                    let dimension_node = find_model_node(
                        identity,
                        &unit.dimension,
                        ScalarTypeForm::Dimension,
                        &mut ctx,
                        id,
                    )?;

                    let mut pending = ctx.vector()?;
                    pending
                        .push(unit.dimension.as_ref())
                        .map_err(|stop| ctx.stop(stop))?;
                    let mut seen_dimensions = ctx.vector()?;
                    let mut unit_terms = Vec::new();
                    while let Some(current) = pending.pop() {
                        ctx.charge(id, "model_dimension")?;
                        ctx.check_text(current)?;

                        if !seen_dimensions
                            .insert_unique(current)
                            .map_err(|stop| ctx.stop(stop))?
                        {
                            continue;
                        }
                        let current_node = find_model_node(
                            identity,
                            current,
                            ScalarTypeForm::Dimension,
                            &mut ctx,
                            id,
                        )?;
                        let current_dimension = model.dimensions.get(current).ok_or_else(|| {
                            ctx.error(
                                ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                                id,
                                "model_unit_dimension",
                            )
                        })?;

                        let mut terms = ctx.vector()?;
                        for (original, exponent) in &current_dimension.terms {
                            ctx.charge(id, "model_dimension_term")?;

                            let node = find_model_node(
                                identity,
                                original,
                                ScalarTypeForm::Dimension,
                                &mut ctx,
                                id,
                            )?;
                            terms
                                .push((node, exponent.as_ref()))
                                .map_err(|stop| ctx.stop(stop))?;
                            pending
                                .push(original.as_ref())
                                .map_err(|stop| ctx.stop(stop))?;
                        }
                        if current == unit.dimension.as_ref() {
                            let mut copied = ctx.vector()?;
                            for (node, exponent) in &terms {
                                copied
                                    .push(DimensionTerm {
                                        dimension_node_id: ctx.copy_node(node)?,
                                        exponent: ctx.copy_text(exponent)?,
                                    })
                                    .map_err(|stop| ctx.stop(stop))?;
                            }
                            unit_terms = ctx.retain_vector(copied);
                        }
                        ctx.visits("model_dimension_join", dimensions.len())?;
                        if !dimensions
                            .iter()
                            .any(|entry| &entry.structural_node == current_node)
                        {
                            let mut copied = ctx.vector()?;
                            for (node, exponent) in &terms {
                                copied
                                    .push(DimensionTerm {
                                        dimension_node_id: ctx.copy_node(node)?,
                                        exponent: ctx.copy_text(exponent)?,
                                    })
                                    .map_err(|stop| ctx.stop(stop))?;
                            }
                            dimensions
                                .push(SelectedTypeDimension {
                                    structural_node: ctx.copy_node(current_node)?,
                                    terms: ctx.retain_vector(copied),
                                })
                                .map_err(|stop| ctx.stop(stop))?;
                        }
                    }
                    let target_node = unit
                        .target
                        .as_ref()
                        .map(|target| {
                            find_model_node(identity, target, ScalarTypeForm::Unit, &mut ctx, id)
                        })
                        .transpose()?;
                    let ratio =
                    |raw: &str,
                     ctx: &mut ProjectionBudget<'_>|
                     -> Result<CheckedRational, SelectedTypeDeclarationsError> {
                        ctx.check_text(raw)?;
                        let (numerator, denominator) = raw.split_once('/').unwrap_or((raw, "1"));


                        let parse = |value: &str| {
                            Integer::parse_canonical(value, ctx.budget.bounds(), ctx.budget.storage())
                        };
                        let parsed = parse(numerator).and_then(|_| parse(denominator));
                        let valid = match parsed {
                            Ok(value) => !value.is_zero() && !value.is_negative(),
                            Err(Stop::Semantic(_)) => false,
                            Err(stop) => return Err(ctx.stop(stop)),
                        };
                        if !valid {
                            return Err(ctx.error(
                                ExactTypeProjectionErrorCode::UnsupportedExactType,
                                id,
                                "model_unit_ratio",
                            ));
                        }


                        Ok(CheckedRational {
                            numerator: ctx.copy_text(numerator)?,
                            denominator: ctx.copy_text(denominator)?,
                        })
                    };
                    let SelectedExactIdentity::DeclaredUnit(unit_id) = &row.exact_identity else {
                        unreachable!("joined model unit")
                    };

                    model_units
                        .push(SelectedTypeModelUnit {
                            structural_node: ctx.copy_node(id)?,
                            selected_document: ctx.copy_text(&row.selected_document)?,
                            original_identity: ctx.copy_text(&row.original_identity)?,
                            unit_id: unit_id.clone(),
                            dimension_node: ctx.copy_node(dimension_node)?,
                            dimension_terms: unit_terms,
                            target_node: target_node.map(|node| ctx.copy_node(node)).transpose()?,
                            scale: ratio(&unit.scale, &mut ctx)?,
                            offset: ratio(&unit.offset, &mut ctx)?,
                        })
                        .map_err(|stop| ctx.stop(stop))?;
                }
            }

            let data = SelectedTypeData {
                enums: ctx.retain_vector(enums),
                unions: ctx.retain_vector(unions),
                records: ctx.retain_vector(records),
                tuples: ctx.retain_vector(tuples),
                objects: ctx.retain_vector(objects),
                units: ctx.retain_vector(units),
                model_units: ctx.retain_vector(model_units),
                dimensions: ctx.retain_vector(dimensions),
            };
            let data = StorageBox::admitted(
                Leased::new((data, ctx.output)),
                ctx.budget.bounds(),
                ctx.budget.storage(),
            )
            .map_err(|stop| SelectedTypeDeclarationsError {
                code: ExactTypeProjectionErrorCode::Stopped,
                at: None,
                form: None,
                denied_locus: ctx.budget.active_locus(),
                stop: Some(stop),
            })?;
            Ok(SelectedTypeDeclarations { data })
        })();
        budget.set_active_locus(previous_locus);
        result
    }

    /// Project only the declarations reached by an already-admitted closure
    /// under the caller's kernel and live storage bounds.
    pub(super) fn project_type_declarations_for_nodes_bounded(
        &self,
        identities: &SelectedExactIdentities,
        tuple_rows: &[SelectedTupleDeclarationRow],
        source_unit_rows: &[SelectedSourceUnitRow],
        reached: &[CheckedNodeId],
        bounds: &filament_exact::Bounds,
        storage: &filament_exact::StorageBudget,
    ) -> Result<SelectedTypeDeclarations, SelectedTypeDeclarationsBoundedError> {
        let mut budget = NativeJoinBudget::unlimited().with_execution(bounds, storage);
        self.project_type_declarations_for_nodes(
            identities,
            tuple_rows,
            source_unit_rows,
            &mut budget,
            Some(reached),
        )
        .map_err(bounded_declarations_error)
    }
}
