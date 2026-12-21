// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Reached model and unit facts for the selected monitor graph walk.

use super::selected_closure_walk::{BoundedRuntimeWalkError, RuntimeWalkError};
use super::selected_type_closure::{
    SelectedMonitorTypeClosureBoundedError, SelectedMonitorTypeClosureError,
    SelectedMonitorTypeClosureErrorCode,
};
use super::CheckedMonitorPlanRef;
use crate::checked_package::v2::model_enum_witness::RuntimeEnumError;
use crate::checked_package::v2::model_members::{DeclarationForm, MemberType};
use crate::checked_package::v2::native_join_budget::{read_node_work, NativeReadDenied};
use crate::checked_package::v2::native_join_storage as storage;
use crate::checked_package::v2::{
    CheckedNodeId, CheckedNodeKind, CheckedNodeOwner, CheckedNodePathSegment, CheckedTerm,
    ExactTypeProjectionBoundedError, ExactTypeProjectionError, NativeJoinBudget, ScalarTypeForm,
    SelectedExactDeclarationRow, SelectedExactFieldRow, SelectedExactIdentities,
    SelectedModelEnumBoundedError, SelectedModelEnumDeclarationRow, SelectedModelEnumError,
    SelectedModelEnumMemberRow, SelectedModelEnumShapeRow, SelectedSourceUnitRow,
    SelectedTupleDeclarationRow, SelectedTypeDeclarations, SelectedTypeDeclarationsBoundedError,
    SelectedTypeDeclarationsError,
};
use crate::checked_package::v2::{NativeJoinLocus, NativeJoinLocusSource};
use filament_exact::Stop;

pub(super) struct ReachedProducerRows<'a> {
    pub(super) declarations: &'a [SelectedExactDeclarationRow],
    pub(super) fields: &'a [SelectedExactFieldRow],
    pub(super) tuples: &'a [SelectedTupleDeclarationRow],
    pub(super) source_units: &'a [SelectedSourceUnitRow],
    pub(super) enum_declarations: &'a [SelectedModelEnumDeclarationRow],
    pub(super) enum_members: &'a [SelectedModelEnumMemberRow],
    pub(super) enum_shapes: &'a [SelectedModelEnumShapeRow],
    pub(super) model_unions: &'a [crate::SelectedModelUnionRow],
}

#[derive(Debug)]
pub(super) struct ReachedModelRead {
    pub(super) types: SelectedTypeDeclarations,
    pub(super) enums: storage::LeasedVec<SelectedModelEnumShapeRow>,
    pub(super) identities: SelectedExactIdentities,
    pub(super) reached: storage::LeasedVec<CheckedNodeId>,
}

#[derive(Debug)]
pub(super) enum ReachedModelError {
    Walk(RuntimeWalkError),
    Exact { error: ExactTypeProjectionError },
    Types(SelectedTypeDeclarationsError),
    Enum { error: SelectedModelEnumError },
    Native(NativeReadDenied),
    Stopped(Stop),
    UnresolvedDependency { at: super::super::DiagnosticNode },
}
impl From<Stop> for ReachedModelError {
    fn from(stop: Stop) -> Self {
        Self::Stopped(stop)
    }
}

impl From<NativeReadDenied> for ReachedModelError {
    fn from(error: NativeReadDenied) -> Self {
        Self::Native(error)
    }
}

impl From<super::super::model_members::RuntimeTypeBudgetDenied> for ReachedModelError {
    fn from(error: super::super::model_members::RuntimeTypeBudgetDenied) -> Self {
        use super::super::model_members::RuntimeTypeBudgetDenied;
        match error {
            RuntimeTypeBudgetDenied::Visits => Self::Native(NativeReadDenied),
            RuntimeTypeBudgetDenied::Stopped(stop) => Self::Stopped(stop),
        }
    }
}
fn charge(budget: &mut NativeJoinBudget, at: &CheckedNodeId) -> Result<(), ReachedModelError> {
    read_node_work(budget, at)?;
    Ok(())
}
fn charge_bounded(
    at: &CheckedNodeId,
    bounds: &filament_exact::Bounds,
    storage_budget: &filament_exact::StorageBudget,
) -> Result<(), SelectedMonitorTypeClosureBoundedError> {
    let mut pending = storage::LeasedVec::with_capacity(storage_budget, 0)
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    pending
        .push(at)
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    while let Some(node) = pending.pop() {
        bounds
            .poll()
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        storage::check_text_bytes(bounds, node.package.len())
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        for segment in &node.path {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            match segment {
                CheckedNodePathSegment::Name(name) => storage::check_text_bytes(bounds, name.len())
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?,
                CheckedNodePathSegment::Node(child) => pending
                    .push(child.as_ref())
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?,
                CheckedNodePathSegment::Dependency { package, .. } => {
                    storage::check_text_bytes(bounds, package.len())
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                }
                CheckedNodePathSegment::Index(_) | CheckedNodePathSegment::Operand(_) => {}
            }
        }
    }
    Ok(())
}

fn unresolved_bounded(
    at: &CheckedNodeId,
    bounds: &filament_exact::Bounds,
    storage_budget: &filament_exact::StorageBudget,
) -> SelectedMonitorTypeClosureBoundedError {
    match super::super::DiagnosticNode::copy(at, bounds, storage_budget) {
        Ok(at) => {
            SelectedMonitorTypeClosureBoundedError::Refused(SelectedMonitorTypeClosureError {
                code: SelectedMonitorTypeClosureErrorCode::UnresolvedDependency,
                at: Some(at),
                occurrence: None,
                denied_locus: None,
                stop: None,
            })
        }
        Err(stop) => SelectedMonitorTypeClosureBoundedError::Stopped(stop),
    }
}

fn exact_bounded_error(
    error: ExactTypeProjectionBoundedError,
) -> SelectedMonitorTypeClosureBoundedError {
    match error {
        ExactTypeProjectionBoundedError::Stopped(stop) => {
            SelectedMonitorTypeClosureBoundedError::Stopped(stop)
        }
        ExactTypeProjectionBoundedError::Refused(error) => {
            SelectedMonitorTypeClosureBoundedError::Refused(SelectedMonitorTypeClosureError {
                code: SelectedMonitorTypeClosureErrorCode::Exact(error.code),
                at: error.at.or(error.requested),
                occurrence: None,
                denied_locus: None,
                stop: None,
            })
        }
    }
}

fn enum_bounded_error(
    error: SelectedModelEnumBoundedError,
) -> SelectedMonitorTypeClosureBoundedError {
    match error {
        SelectedModelEnumBoundedError::Stopped(stop) => {
            SelectedMonitorTypeClosureBoundedError::Stopped(stop)
        }
        SelectedModelEnumBoundedError::Refused(error) => {
            SelectedMonitorTypeClosureBoundedError::Refused(SelectedMonitorTypeClosureError {
                code: SelectedMonitorTypeClosureErrorCode::ModelEnum(error.code),
                at: error.node,
                occurrence: None,
                denied_locus: None,
                stop: None,
            })
        }
    }
}

fn types_bounded_error(
    error: SelectedTypeDeclarationsBoundedError,
) -> SelectedMonitorTypeClosureBoundedError {
    match error {
        SelectedTypeDeclarationsBoundedError::Stopped(stop) => {
            SelectedMonitorTypeClosureBoundedError::Stopped(stop)
        }
        SelectedTypeDeclarationsBoundedError::Refused(error) => {
            SelectedMonitorTypeClosureBoundedError::Refused(SelectedMonitorTypeClosureError {
                code: SelectedMonitorTypeClosureErrorCode::TypeDeclaration(error.code),
                at: error.at,
                occurrence: None,
                denied_locus: None,
                stop: None,
            })
        }
    }
}

fn model_identity_reached(
    package: &crate::CheckedPackageV2,
    reached: &[CheckedNodeId],
    document: &str,
    original: &str,
    form: Option<DeclarationForm>,
    bounds: &filament_exact::Bounds,
) -> Result<bool, SelectedMonitorTypeClosureBoundedError> {
    for id in reached {
        bounds
            .poll()
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        if let Some((selected_document, selected_original, selected_form)) =
            package.models.selected_declaration(id)
        {
            if selected_document == document
                && selected_original == original
                && form.map_or(true, |expected| expected == selected_form)
            {
                return Ok(true);
            }
        }
        if form.is_none()
            && package.node_kind(id) == Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit))
        {
            if let Some(node) = package.node(id) {
                if let Some(CheckedNodeOwner::Model {
                    identity,
                    node: original_node,
                }) = node.owner.as_ref()
                {
                    if identity.as_ref() == document && original_node.as_ref() == original {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}
fn unresolved(budget: &mut NativeJoinBudget, at: &CheckedNodeId) -> ReachedModelError {
    let at = match super::super::DiagnosticNode::copy(at, budget.bounds(), budget.storage()) {
        Ok(at) => at,
        Err(stop) => return stop.into(),
    };
    ReachedModelError::UnresolvedDependency { at }
}
fn enum_error(error: RuntimeEnumError) -> ReachedModelError {
    match error {
        RuntimeEnumError::Semantic(error) => ReachedModelError::Enum { error },
        RuntimeEnumError::Native(error) => error.into(),
        RuntimeEnumError::Stopped(stop) => stop.into(),
    }
}

fn text_work(budget: &mut NativeJoinBudget, value: &str) -> Result<(), ReachedModelError> {
    storage::check_text_bytes(budget.bounds(), value.len())?;
    Ok(())
}
fn preflight_declarations(
    row: &SelectedExactDeclarationRow,
    budget: &mut NativeJoinBudget,
) -> Result<(), ReachedModelError> {
    read_node_work(budget, &row.structural_node)?;
    text_work(budget, &row.selected_document)?;
    text_work(budget, &row.original_identity)?;
    match &row.exact_identity {
        crate::checked_package::v2::SelectedExactIdentity::Object(id) => {
            for original in id.owner_chain() {
                text_work(budget, original.package())?;
                text_work(budget, original.node())?;
            }
        }
        crate::checked_package::v2::SelectedExactIdentity::DeclaredUnit(id) => {
            storage::preflight_unit(id, budget, &row.structural_node)
                .map_err(|error| ReachedModelError::Exact { error })?;
        }
        _ => {}
    }
    Ok(())
}
fn preflight_fields(
    row: &SelectedExactFieldRow,
    budget: &mut NativeJoinBudget,
) -> Result<(), ReachedModelError> {
    read_node_work(budget, &row.record_node)?;
    text_work(budget, &row.selected_document)?;
    text_work(budget, &row.record_original_identity)?;
    text_work(budget, &row.field_original_identity)?;
    text_work(budget, row.member_id.member())?;
    Ok(())
}
fn preflight_tuples(
    row: &SelectedTupleDeclarationRow,
    budget: &mut NativeJoinBudget,
) -> Result<(), ReachedModelError> {
    read_node_work(budget, &row.structural_node)?;
    text_work(budget, &row.selected_document)?;
    text_work(budget, &row.original_identity)?;
    Ok(())
}
fn preflight_source_units(
    row: &SelectedSourceUnitRow,
    budget: &mut NativeJoinBudget,
) -> Result<(), ReachedModelError> {
    read_node_work(budget, &row.structural_node)?;
    text_work(budget, &row.source_authority)?;
    text_work(budget, &row.source_identity)?;
    for segment in &row.qualified_declaration {
        text_work(budget, segment)?;
    }
    Ok(())
}
fn preflight_enum_declarations(
    row: &SelectedModelEnumDeclarationRow,
    budget: &mut NativeJoinBudget,
) -> Result<(), ReachedModelError> {
    read_node_work(budget, &row.structural_node)?;
    text_work(budget, &row.selected_document)?;
    text_work(budget, &row.original_identity)?;
    Ok(())
}
fn preflight_enum_members(
    row: &SelectedModelEnumMemberRow,
    budget: &mut NativeJoinBudget,
) -> Result<(), ReachedModelError> {
    read_node_work(budget, &row.structural_node)?;
    text_work(budget, &row.selected_document)?;
    text_work(budget, &row.enum_original_identity)?;
    text_work(budget, &row.member_original_identity)?;
    text_work(budget, &row.case)?;
    read_node_work(budget, &row.declaration_node)?;
    Ok(())
}
fn preflight_enum_shapes(
    row: &SelectedModelEnumShapeRow,
    budget: &mut NativeJoinBudget,
) -> Result<(), ReachedModelError> {
    read_node_work(budget, &row.structural_node)?;
    text_work(budget, &row.selected_document)?;
    text_work(budget, &row.original_identity)?;
    for variant in row.shape.variants() {
        text_work(budget, variant.case())?;
    }
    for case in &row.cases {
        read_node_work(budget, &case.structural_node)?;
        text_work(budget, &case.case)?;
        text_work(budget, &case.member_original_identity)?;
        text_work(budget, case.variant.case())?;
    }
    Ok(())
}
impl CheckedMonitorPlanRef<'_> {
    fn follow_member_type(
        &self,
        mut member: &MemberType,
        pending: &mut storage::LeasedVec<(storage::Leased<CheckedNodeId>, NativeJoinLocusSource)>,
        budget: &mut NativeJoinBudget,
        at: &CheckedNodeId,
    ) -> Result<(), ReachedModelError> {
        loop {
            charge(budget, at)?;
            match member {
                MemberType::Reference(id)
                | MemberType::Record(id)
                | MemberType::Tuple(id)
                | MemberType::Variant(id)
                | MemberType::Quantity(id)
                | MemberType::CarriedRational(_, id) => {
                    pending.push((
                        storage::Leased::new(storage::copy_node(id, budget.storage())?),
                        budget
                            .active_locus()
                            .expect("reached parent context")
                            .source,
                    ))?;
                    break;
                }
                MemberType::Option(inner) => member = inner,
                MemberType::Collection { element, .. } => member = element,
                _ => break,
            }
        }
        Ok(())
    }

    fn follow_fields<'a>(
        &self,
        mut fields: impl Iterator<
            Item = crate::checked_package::v2::model_fields::SelectedRecordField<'a>,
        >,
        pending: &mut storage::LeasedVec<(storage::Leased<CheckedNodeId>, NativeJoinLocusSource)>,
        budget: &mut NativeJoinBudget,
        at: &CheckedNodeId,
    ) -> Result<(), ReachedModelError> {
        loop {
            budget.set_locus_form("reached_field");
            charge(budget, at)?;
            let Some(field) = fields.next() else {
                break;
            };
            if let Some(member) = field.member_type {
                self.follow_member_type(member, pending, budget, at)?;
            }
        }
        Ok(())
    }

    fn followed_model_nodes(
        &self,
        reached: &mut storage::LeasedVec<CheckedNodeId>,
        budget: &mut NativeJoinBudget,
    ) -> Result<(), ReachedModelError> {
        let mut pending = storage::LeasedVec::with_capacity(budget.storage(), 0)?;
        for (index, id) in reached.iter().enumerate() {
            let source = NativeJoinLocusSource::ReachedRow(index);
            budget.set_active_locus(Some(NativeJoinLocus {
                source,
                form: "reached_pending",
            }));

            pending.push((
                storage::Leased::new(storage::copy_node(id, budget.storage())?),
                source,
            ))?;
        }
        let mut visited = storage::LeasedVec::<&CheckedNodeId>::with_capacity(budget.storage(), 0)?;
        while let Some((id, source)) = pending.pop() {
            budget.set_active_locus(Some(NativeJoinLocus {
                source,
                form: "reached_model_node",
            }));
            charge(budget, &id)?;
            let (graph_position, canonical) = self
                .package
                .node_with_position(&id)
                .ok_or_else(|| unresolved(budget, &id))?;
            budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));

            if !visited.insert_unique(&canonical.node_id)? {
                continue;
            }
            budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));
            charge(budget, &id)?;
            self.package
                .node(&id)
                .ok_or_else(|| unresolved(budget, &id))?;

            if reached.binary_search(&id).is_err() {
                let (node, lease) = storage::copy_node(&id, budget.storage())?;
                reached.insert_unique(node)?;
                reached.retain_payload(lease);
            }
            if let Some(CheckedTerm::NominalBody(body)) = self.package.term(&id) {
                if let Some((dimension, target, _, _)) = body.unit_details() {
                    budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));
                    charge(budget, &id)?;

                    pending.push((
                        storage::Leased::new(storage::copy_node(dimension, budget.storage())?),
                        budget
                            .active_locus()
                            .expect("reached parent context")
                            .source,
                    ))?;
                    if let Some(target) = target {
                        budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));
                        charge(budget, &id)?;

                        pending.push((
                            storage::Leased::new(storage::copy_node(target, budget.storage())?),
                            budget
                                .active_locus()
                                .expect("reached parent context")
                                .source,
                        ))?;
                    }
                }
                if let Some(terms) = body.dimension_details() {
                    for term in terms {
                        budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));
                        charge(budget, &id)?;

                        pending.push((
                            storage::Leased::new(storage::copy_node(
                                &term.dimension_node_id,
                                budget.storage(),
                            )?),
                            budget
                                .active_locus()
                                .expect("reached parent context")
                                .source,
                        ))?;
                    }
                }
            }
            let Some(declaration) = self.package.models.selected_declaration_entry(&id) else {
                continue;
            };
            let model = self
                .package
                .models
                .selected_models()
                .get(declaration.selection)
                .ok_or_else(|| unresolved(budget, &id))?;
            if declaration.form == DeclarationForm::TupleValueType {
                let positions = model
                    .tuple_types
                    .get(&declaration.node)
                    .ok_or_else(|| unresolved(budget, &id))?;
                for position in positions {
                    budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));
                    charge(budget, &id)?;
                    let member = model
                        .element_type_runtime(position, budget)?
                        .ok_or_else(|| unresolved(budget, &id))?;
                    self.follow_member_type(&member, &mut pending, budget, &id)?;
                }
            }
            if declaration.form == DeclarationForm::VariantType {
                let cases = model
                    .variant_types
                    .get(&declaration.node)
                    .ok_or_else(|| unresolved(budget, &id))?;
                for case in cases.values() {
                    budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));
                    charge(budget, &id)?;
                    if let Some(payload) = &case.payload {
                        let member = model
                            .element_type_runtime(payload, budget)?
                            .ok_or_else(|| unresolved(budget, &id))?;
                        self.follow_member_type(&member, &mut pending, budget, &id)?;
                    }
                }
            }
            let bearing = match declaration.form {
                DeclarationForm::RecordValueType => model.record_types.get(&declaration.node),
                DeclarationForm::ObjectType => model.object_types.get(&declaration.node),
                _ => None,
            };
            if let Some(bearing) = bearing {
                for original in &bearing.supertypes {
                    budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));
                    charge(budget, &id)?;
                    text_work(budget, original)?;

                    let target = self
                        .package
                        .models
                        .selected_declaration_by_original(declaration.selection, original)
                        .ok_or_else(|| unresolved(budget, &id))?;

                    pending.push((
                        storage::Leased::new(storage::copy_node(target, budget.storage())?),
                        budget
                            .active_locus()
                            .expect("reached parent context")
                            .source,
                    ))?;
                }
                budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));
                if declaration.form == DeclarationForm::RecordValueType {
                    let (_, fields) = self
                        .package
                        .models
                        .selected_record_fields(&id)
                        .ok_or_else(|| unresolved(budget, &id))?;
                    self.follow_fields(fields, &mut pending, budget, &id)?;
                } else {
                    let (_, fields) = self
                        .package
                        .models
                        .selected_object_fields(&id)
                        .ok_or_else(|| unresolved(budget, &id))?;
                    self.follow_fields(fields, &mut pending, budget, &id)?;
                }
                if declaration.form == DeclarationForm::ObjectType {
                    for operation in &bearing.operations {
                        budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));
                        charge(budget, &id)?;
                        for parameter in &operation.parameters {
                            if let Some(member) = model.slot_type_runtime(parameter, budget)? {
                                self.follow_member_type(&member, &mut pending, budget, &id)?;
                            }
                        }
                        if let Some(result) = &operation.result {
                            if let Some(member) = model.slot_type_runtime(result, budget)? {
                                self.follow_member_type(&member, &mut pending, budget, &id)?;
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn follow_member_type_bounded(
        &self,
        mut member: &MemberType,
        pending: &mut storage::LeasedVec<storage::Leased<CheckedNodeId>>,
        bounds: &filament_exact::Bounds,
        storage_budget: &filament_exact::StorageBudget,
        at: &CheckedNodeId,
    ) -> Result<(), SelectedMonitorTypeClosureBoundedError> {
        loop {
            charge_bounded(at, bounds, storage_budget)?;
            match member {
                MemberType::Reference(id)
                | MemberType::Record(id)
                | MemberType::Tuple(id)
                | MemberType::Variant(id)
                | MemberType::Quantity(id)
                | MemberType::CarriedRational(_, id) => {
                    pending
                        .push(storage::Leased::new(
                            storage::copy_node(id, storage_budget)
                                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?,
                        ))
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                    break;
                }
                MemberType::Option(inner) => member = inner,
                MemberType::Collection { element, .. } => member = element,
                _ => break,
            }
        }
        Ok(())
    }

    fn follow_fields_bounded<'a>(
        &self,
        mut fields: impl Iterator<
            Item = crate::checked_package::v2::model_fields::SelectedRecordField<'a>,
        >,
        pending: &mut storage::LeasedVec<storage::Leased<CheckedNodeId>>,
        bounds: &filament_exact::Bounds,
        storage_budget: &filament_exact::StorageBudget,
        at: &CheckedNodeId,
    ) -> Result<(), SelectedMonitorTypeClosureBoundedError> {
        loop {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            let Some(field) = fields.next() else {
                break;
            };
            if let Some(member) = field.member_type {
                self.follow_member_type_bounded(member, pending, bounds, storage_budget, at)?;
            }
        }
        Ok(())
    }

    fn followed_model_nodes_bounded(
        &self,
        reached: &mut storage::LeasedVec<CheckedNodeId>,
        bounds: &filament_exact::Bounds,
        storage_budget: &filament_exact::StorageBudget,
    ) -> Result<(), SelectedMonitorTypeClosureBoundedError> {
        let mut pending = storage::LeasedVec::with_capacity(storage_budget, 0)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        for id in reached.iter() {
            charge_bounded(id, bounds, storage_budget)?;
            pending
                .push(storage::Leased::new(
                    storage::copy_node(id, storage_budget)
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?,
                ))
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        }
        let mut visited = storage::LeasedVec::<&CheckedNodeId>::with_capacity(storage_budget, 0)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        while let Some(id) = pending.pop() {
            charge_bounded(&id, bounds, storage_budget)?;
            let Some((_, canonical)) = self.package.node_with_position(&id) else {
                return Err(unresolved_bounded(&id, bounds, storage_budget));
            };
            if !visited
                .insert_unique(&canonical.node_id)
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?
            {
                continue;
            }
            charge_bounded(&id, bounds, storage_budget)?;
            self.package
                .node(&id)
                .ok_or_else(|| unresolved_bounded(&id, bounds, storage_budget))?;
            if reached.binary_search(&id).is_err() {
                let (node, lease) = storage::copy_node(&id, storage_budget)
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                reached
                    .insert_unique(node)
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                reached.retain_payload(lease);
            }
            if let Some(CheckedTerm::NominalBody(body)) = self.package.term(&id) {
                if let Some((dimension, target, _, _)) = body.unit_details() {
                    charge_bounded(&id, bounds, storage_budget)?;
                    pending
                        .push(storage::Leased::new(
                            storage::copy_node(dimension, storage_budget)
                                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?,
                        ))
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                    if let Some(target) = target {
                        charge_bounded(&id, bounds, storage_budget)?;
                        pending
                            .push(storage::Leased::new(
                                storage::copy_node(target, storage_budget)
                                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?,
                            ))
                            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                    }
                }
                if let Some(terms) = body.dimension_details() {
                    for term in terms {
                        charge_bounded(&id, bounds, storage_budget)?;
                        pending
                            .push(storage::Leased::new(
                                storage::copy_node(&term.dimension_node_id, storage_budget)
                                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?,
                            ))
                            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                    }
                }
            }
            let Some(declaration) = self.package.models.selected_declaration_entry(&id) else {
                continue;
            };
            let model = self
                .package
                .models
                .selected_models()
                .get(declaration.selection)
                .ok_or_else(|| unresolved_bounded(&id, bounds, storage_budget))?;
            if declaration.form == DeclarationForm::TupleValueType {
                let positions = model
                    .tuple_types
                    .get(&declaration.node)
                    .ok_or_else(|| unresolved_bounded(&id, bounds, storage_budget))?;
                for position in positions {
                    charge_bounded(&id, bounds, storage_budget)?;
                    let member = model
                        .element_type_runtime_bounded(position, bounds, storage_budget)
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?
                        .ok_or_else(|| unresolved_bounded(&id, bounds, storage_budget))?;
                    self.follow_member_type_bounded(
                        &member,
                        &mut pending,
                        bounds,
                        storage_budget,
                        &id,
                    )?;
                }
            }
            if declaration.form == DeclarationForm::VariantType {
                let cases = model
                    .variant_types
                    .get(&declaration.node)
                    .ok_or_else(|| unresolved_bounded(&id, bounds, storage_budget))?;
                for case in cases.values() {
                    charge_bounded(&id, bounds, storage_budget)?;
                    if let Some(payload) = &case.payload {
                        let member = model
                            .element_type_runtime_bounded(payload, bounds, storage_budget)
                            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?
                            .ok_or_else(|| unresolved_bounded(&id, bounds, storage_budget))?;
                        self.follow_member_type_bounded(
                            &member,
                            &mut pending,
                            bounds,
                            storage_budget,
                            &id,
                        )?;
                    }
                }
            }
            let bearing = match declaration.form {
                DeclarationForm::RecordValueType => model.record_types.get(&declaration.node),
                DeclarationForm::ObjectType => model.object_types.get(&declaration.node),
                _ => None,
            };
            if let Some(bearing) = bearing {
                for original in &bearing.supertypes {
                    charge_bounded(&id, bounds, storage_budget)?;
                    storage::check_text_bytes(bounds, original.len())
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                    let target = self
                        .package
                        .models
                        .selected_declaration_by_original(declaration.selection, original)
                        .ok_or_else(|| unresolved_bounded(&id, bounds, storage_budget))?;
                    pending
                        .push(storage::Leased::new(
                            storage::copy_node(target, storage_budget)
                                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?,
                        ))
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                }
                if declaration.form == DeclarationForm::RecordValueType {
                    let (_, fields) = self
                        .package
                        .models
                        .selected_record_fields(&id)
                        .ok_or_else(|| unresolved_bounded(&id, bounds, storage_budget))?;
                    self.follow_fields_bounded(fields, &mut pending, bounds, storage_budget, &id)?;
                } else {
                    let (_, fields) = self
                        .package
                        .models
                        .selected_object_fields(&id)
                        .ok_or_else(|| unresolved_bounded(&id, bounds, storage_budget))?;
                    self.follow_fields_bounded(fields, &mut pending, bounds, storage_budget, &id)?;
                }
                if declaration.form == DeclarationForm::ObjectType {
                    for operation in &bearing.operations {
                        charge_bounded(&id, bounds, storage_budget)?;
                        for parameter in &operation.parameters {
                            if let Some(member) = model
                                .slot_type_runtime_bounded(parameter, bounds, storage_budget)
                                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?
                            {
                                self.follow_member_type_bounded(
                                    &member,
                                    &mut pending,
                                    bounds,
                                    storage_budget,
                                    &id,
                                )?;
                            }
                        }
                        if let Some(result) = &operation.result {
                            if let Some(member) = model
                                .slot_type_runtime_bounded(result, bounds, storage_budget)
                                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?
                            {
                                self.follow_member_type_bounded(
                                    &member,
                                    &mut pending,
                                    bounds,
                                    storage_budget,
                                    &id,
                                )?;
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The result is a prerequisite fact read, not a complete monitor type closure.
    pub(super) fn read_reached_model_facts(
        &self,
        rows: ReachedProducerRows<'_>,
        budget: &mut NativeJoinBudget,
    ) -> Result<ReachedModelRead, ReachedModelError> {
        budget.begin();
        let previous_locus = budget.active_locus();
        budget.set_active_locus(Some(NativeJoinLocus {
            source: NativeJoinLocusSource::MonitorSeed(0),
            form: "reached_model",
        }));
        let result = (|| {
            let graph = self
                .selected_graph_walk(budget)
                .map_err(ReachedModelError::Walk)?;
            let mut reached = graph.nodes;
            for (index, id) in reached.iter().enumerate() {
                budget.set_active_locus(Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::ReachedRow(index),
                    form: "reached_graph_set",
                }));
                charge(budget, id)?;
            }
            reached.sort_by(Ord::cmp);
            self.followed_model_nodes(&mut reached, budget)?;

            let mut model_declarations = storage::LeasedVec::with_capacity(budget.storage(), 0)?;
            let mut model_records = storage::LeasedVec::with_capacity(budget.storage(), 0)?;
            let mut model_enums = storage::LeasedVec::with_capacity(budget.storage(), 0)?;
            let mut source_unit_declarations =
                storage::LeasedVec::with_capacity(budget.storage(), 0)?;
            for (reached_index, id) in reached.iter().enumerate() {
                budget.set_active_locus(Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::ReachedRow(reached_index),
                    form: "reached_selection",
                }));
                charge(budget, id)?;
                if let Some((position, _)) = self.package.node_with_position(id) {
                    budget.set_locus_source(NativeJoinLocusSource::GraphNode(position));
                }
                if let Some((document, original, form)) =
                    self.package.models.selected_declaration(id)
                {
                    let identity = (document, original);

                    model_declarations.insert_unique(identity)?;
                    if form == DeclarationForm::RecordValueType {
                        model_records.insert_unique(identity)?;
                    }
                    if form == DeclarationForm::VariantType {
                        model_enums.insert_unique(identity)?;
                    }
                }
                let Some(node) = self.package.node(id) else {
                    continue;
                };
                if self.package.node_kind(id)
                    == Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit))
                {
                    match node.owner.as_ref() {
                        Some(CheckedNodeOwner::Model { identity, node }) => {
                            model_declarations.insert_unique((identity.as_ref(), node.as_ref()))?;
                        }
                        Some(CheckedNodeOwner::Source {
                            authority,
                            identity,
                        }) => {
                            if let Some(declaration) = &node.declaration {
                                source_unit_declarations.insert_unique((
                                    authority.as_ref(),
                                    identity.as_ref(),
                                    declaration.qualified_name.as_slice(),
                                ))?;
                            }
                        }
                        _ => {}
                    }
                }
            }

            let mut declarations = storage::LeasedVec::with_capacity(budget.storage(), 0)?;
            let mut fields = storage::LeasedVec::with_capacity(budget.storage(), 0)?;
            let mut tuples = storage::LeasedVec::with_capacity(budget.storage(), 0)?;
            let mut source_units = storage::LeasedVec::with_capacity(budget.storage(), 0)?;
            let mut enum_declarations = storage::LeasedVec::with_capacity(budget.storage(), 0)?;
            let mut enum_members = storage::LeasedVec::with_capacity(budget.storage(), 0)?;
            let mut enum_shapes = storage::LeasedVec::with_capacity(budget.storage(), 0)?;
            for (index, row) in rows.declarations.iter().enumerate() {
                budget.set_active_locus(Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::ReachedRow(index),
                    form: "reached_declarations",
                }));
                charge(budget, &row.structural_node)?;
                preflight_declarations(row, budget)?;
                if reached.contains(&row.structural_node)
                    || model_declarations.contains(&(
                        row.selected_document.as_ref(),
                        row.original_identity.as_ref(),
                    ))
                {
                    let (row, lease) = storage::copy_declaration_row(row, budget.storage())?;
                    declarations.push((row, Some(lease)))?;
                }
            }
            for (index, row) in rows.fields.iter().enumerate() {
                budget.set_active_locus(Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::ReachedRow(index),
                    form: "reached_fields",
                }));
                charge(budget, &row.record_node)?;
                preflight_fields(row, budget)?;
                if reached.contains(&row.record_node)
                    || model_records.contains(&(
                        row.selected_document.as_ref(),
                        row.record_original_identity.as_ref(),
                    ))
                {
                    let (row, lease) = storage::copy_field_row(row, budget.storage())?;
                    fields.push((row, Some(lease)))?;
                }
            }
            for (index, row) in rows.tuples.iter().enumerate() {
                budget.set_active_locus(Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::ReachedRow(index),
                    form: "reached_tuples",
                }));
                charge(budget, &row.structural_node)?;
                preflight_tuples(row, budget)?;
                if reached.contains(&row.structural_node) {
                    let (row, lease) = storage::RowCopy::new(budget.storage())?.tuple(row)?;
                    tuples.push(row)?;
                    tuples.retain_payload(lease);
                }
            }
            for (index, row) in rows.source_units.iter().enumerate() {
                budget.set_active_locus(Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::ReachedRow(index),
                    form: "reached_source_units",
                }));
                charge(budget, &row.structural_node)?;
                preflight_source_units(row, budget)?;
                if reached.contains(&row.structural_node)
                    || source_unit_declarations.contains(&(
                        row.source_authority.as_ref(),
                        row.source_identity.as_ref(),
                        row.qualified_declaration.as_slice(),
                    ))
                {
                    let (row, lease) = storage::RowCopy::new(budget.storage())?.unit(row)?;
                    source_units.push(row)?;
                    source_units.retain_payload(lease);
                }
            }
            for (index, row) in rows.enum_declarations.iter().enumerate() {
                budget.set_active_locus(Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::ReachedRow(index),
                    form: "reached_enum_declarations",
                }));
                charge(budget, &row.structural_node)?;
                preflight_enum_declarations(row, budget)?;
                if reached.contains(&row.structural_node)
                    || model_enums.contains(&(
                        row.selected_document.as_ref(),
                        row.original_identity.as_ref(),
                    ))
                {
                    let (row, lease) =
                        storage::RowCopy::new(budget.storage())?.enum_declaration(row)?;
                    enum_declarations.push(row)?;
                    enum_declarations.retain_payload(lease);
                }
            }
            for (index, row) in rows.enum_members.iter().enumerate() {
                budget.set_active_locus(Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::ReachedRow(index),
                    form: "reached_enum_members",
                }));
                charge(budget, &row.declaration_node)?;
                preflight_enum_members(row, budget)?;
                if reached.contains(&row.declaration_node)
                    || model_enums.contains(&(
                        row.selected_document.as_ref(),
                        row.enum_original_identity.as_ref(),
                    ))
                {
                    let (row, lease) = storage::RowCopy::new(budget.storage())?.enum_member(row)?;
                    enum_members.push(row)?;
                    enum_members.retain_payload(lease);
                }
            }
            for (index, row) in rows.enum_shapes.iter().enumerate() {
                budget.set_active_locus(Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::ReachedRow(index),
                    form: "reached_enum_shapes",
                }));
                charge(budget, &row.structural_node)?;
                preflight_enum_shapes(row, budget)?;
                if reached.contains(&row.structural_node)
                    || model_enums.contains(&(
                        row.selected_document.as_ref(),
                        row.original_identity.as_ref(),
                    ))
                {
                    let (row, lease) = storage::RowCopy::new(budget.storage())?.model_enum(row)?;
                    enum_shapes.push(row)?;
                    enum_shapes.retain_payload(lease);
                }
            }
            let identities = {
                let (declarations, _declaration_storage) = declarations.into_parts();
                let (fields, _field_storage) = fields.into_parts();
                SelectedExactIdentities::admit_stage_rows(
                    self.package,
                    declarations,
                    fields,
                    budget,
                )
                .map_err(|error| ReachedModelError::Exact { error })?
            };
            let selected_enums =
                crate::checked_package::v2::model_enum_witness::join_shapes_runtime(
                    self.package,
                    crate::SelectedModelEnumRows {
                        declarations: &enum_declarations,
                        members: &enum_members,
                        shapes: &enum_shapes,
                    },
                    &reached,
                    budget,
                )
                .map_err(enum_error)?;
            let identities = identities
                .with_model_enum_shapes(&selected_enums, budget)
                .map_err(|error| ReachedModelError::Exact { error })?;
            let identities = identities
                .with_model_union_rows_over(
                    self.package,
                    rows.tuples,
                    rows.model_unions,
                    &reached,
                    budget,
                )
                .map_err(|error| ReachedModelError::Exact { error })?;
            let types = self
                .package
                .project_type_declarations_for_nodes(
                    &identities,
                    &tuples,
                    &source_units,
                    budget,
                    Some(&reached),
                )
                .map_err(ReachedModelError::Types)?;
            Ok(ReachedModelRead {
                types,
                enums: selected_enums,
                identities,
                reached,
            })
        })();
        budget.set_active_locus(previous_locus);
        result
    }

    pub(super) fn read_reached_model_facts_bounded(
        &self,
        rows: ReachedProducerRows<'_>,
        bounds: &filament_exact::Bounds,
        storage_budget: &filament_exact::StorageBudget,
    ) -> Result<ReachedModelRead, SelectedMonitorTypeClosureBoundedError> {
        let graph = self
            .selected_graph_walk_bounded(bounds, storage_budget)
            .map_err(|error| match error {
                BoundedRuntimeWalkError::Stopped(stop) => {
                    SelectedMonitorTypeClosureBoundedError::Stopped(stop)
                }
                BoundedRuntimeWalkError::Semantic(error) => {
                    SelectedMonitorTypeClosureBoundedError::Refused(
                        SelectedMonitorTypeClosureError {
                            code: match error.code {
                                super::SelectedGraphWalkErrorCode::UnknownNode => {
                                    SelectedMonitorTypeClosureErrorCode::UnknownNode
                                }
                                super::SelectedGraphWalkErrorCode::ForeignDependency => {
                                    SelectedMonitorTypeClosureErrorCode::ForeignDependency
                                }
                                super::SelectedGraphWalkErrorCode::UnsupportedTerm => {
                                    SelectedMonitorTypeClosureErrorCode::UnsupportedTerm
                                }
                            },
                            at: Some(error.at),
                            occurrence: None,
                            denied_locus: None,
                            stop: None,
                        },
                    )
                }
            })?;
        let mut reached = graph.nodes;
        reached.sort_by(Ord::cmp);
        self.followed_model_nodes_bounded(&mut reached, bounds, storage_budget)?;

        let mut declarations = storage::LeasedVec::with_capacity(storage_budget, 0)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        for row in rows.declarations {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            if reached.binary_search(&row.structural_node).is_ok()
                || model_identity_reached(
                    self.package,
                    &reached,
                    &row.selected_document,
                    &row.original_identity,
                    None,
                    bounds,
                )?
            {
                declarations
                    .push(row)
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            }
        }
        let mut fields = storage::LeasedVec::with_capacity(storage_budget, 0)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        for row in rows.fields {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            if reached.binary_search(&row.record_node).is_ok()
                || model_identity_reached(
                    self.package,
                    &reached,
                    &row.selected_document,
                    &row.record_original_identity,
                    Some(DeclarationForm::RecordValueType),
                    bounds,
                )?
            {
                fields
                    .push(row)
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            }
        }
        let identities = crate::SelectedExactIdentities::from_stage_rows_ref_bounded(
            self.package,
            declarations.iter().copied(),
            fields.iter().copied(),
            bounds,
            storage_budget,
        )
        .map_err(exact_bounded_error)?;
        let identities = identities
            .with_admitted_model_enum_rows_bounded(
                self.package,
                crate::SelectedModelEnumRows {
                    declarations: rows.enum_declarations,
                    members: rows.enum_members,
                    shapes: rows.enum_shapes,
                },
                bounds,
                storage_budget,
            )
            .map_err(exact_bounded_error)?;
        let identities = identities
            .with_model_union_rows_bounded(
                self.package,
                rows.tuples,
                rows.model_unions,
                &reached,
                bounds,
                storage_budget,
            )
            .map_err(exact_bounded_error)?;
        let types = self
            .package
            .project_type_declarations_for_nodes_bounded(
                &identities,
                rows.tuples,
                rows.source_units,
                &reached,
                bounds,
                storage_budget,
            )
            .map_err(types_bounded_error)?;
        let enums = storage::LeasedVec::with_capacity(storage_budget, 0)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        Ok(ReachedModelRead {
            types,
            enums,
            identities,
            reached,
        })
    }
}

#[cfg(test)]
#[allow(unused_imports)]
#[path = "../../../../../../tests/it/support/checked_package.rs"]
pub(in crate::checked_package::v2) mod fixture_support;

/// A committed genuine producer package's bytes as the current reader's rules
/// require them: the `body_locations` rows of every function body (FSpec
/// FR-322, FR-038-AC-581) and the one `generated` occurrence of each model
/// declaration node (FR-322 stage 5). The committed bytes predate both rules
/// and are not regenerated here; nothing else in the package is rewritten.
///
/// Known limit (QSL-2694 review): because the rules are applied at read time,
/// the committed files stay non-conforming on disk, and a later drift of the
/// producer's output is not surfaced by these tests until the fixtures are
/// regenerated from the producer. Regeneration needs the producer tool, which
/// this crate does not depend on; it belongs to the producer's fixture refresh.
#[cfg(test)]
pub(in crate::checked_package::v2) fn genuine_bytes_under_current_rules(
    committed: &[u8],
) -> Vec<u8> {
    let mut package: serde_json::Value =
        serde_json::from_slice(committed).expect("committed genuine package");
    fixture_support::link_let_binders(&mut package);
    fixture_support::rebuild_body_locations(&mut package);
    fixture_support::align_model_declarations(&mut package);
    fixture_support::canonical(&package)
}

#[cfg(test)]
fn fixture_read(
    bytes: &[u8],
    limits: crate::CheckedPackageReadLimits,
    evidence: &crate::CheckedPackageEvidence,
) -> crate::CheckedPackageV2ReadResult {
    crate::CheckedPackageV2::read(bytes, limits, evidence)
}

#[cfg(test)]
fn fixtures_dir() -> std::path::PathBuf {
    std::path::PathBuf::new()
}
#[cfg(test)]
fn proposal_dir_of(path: &std::path::Path) -> std::path::PathBuf {
    path.to_path_buf()
}
#[cfg(test)]
fn read_json(_path: &std::path::Path) -> Result<serde_json::Value, String> {
    Err("unused".into())
}

#[cfg(test)]
#[path = "../../../../../../tests/it/support/monitor_plan.rs"]
mod monitor_plan_fixtures;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked_package::v2::{
        CheckedPackageReadLimits, CheckedPackageV2, CheckedPackageV2ReadResult,
    };
    use crate::checked_package::v2::{
        ExactTypeProjectionErrorCode, SelectedExactDeclarationForm, SelectedExactIdentity,
    };
    use crate::{
        SelectedModelEnumErrorCode, SelectedModelUnionPayload, SelectedMonitorClosureRows,
        SelectedMonitorTypeClosureBoundedError, SelectedMonitorTypeClosureError,
        SelectedMonitorTypeClosureErrorCode,
    };
    use filament_exact::{
        CollectionKind, CollectionType, MemberOwner, NodeKey, PathSegment, Presence, UnitId,
        ValueType,
    };
    use filament_semantic_value::declaration::{EqualityOperator, EqualitySchedule};
    use ix_trace_rs::trace;

    /// A row for the fixture's first claim, read from the package under test.
    fn test_authority(package: &CheckedPackageV2) -> crate::SelectedMonitorAuthorityRow<'static> {
        use crate::{CheckedMonitorClock, SelectedMonitorAuthorityRow, SelectedMonitorTimeSource};
        let plan = package.monitor_plans().next().unwrap();
        let clause = plan.clause().clone();
        let occurrence = package
            .node(&clause)
            .unwrap()
            .occurrences
            .iter()
            .find(|occurrence| occurrence.role == crate::CheckedOccurrenceRole::Claim)
            .unwrap()
            .clone();
        let clock = plan
            .clock_for_claim_bounded(
                &clause,
                &occurrence,
                &crate::exact_fixture::bounds(),
                &crate::exact_fixture::storage(),
            )
            .unwrap();
        let CheckedMonitorClock::ModelTime { source, .. } = clock.clock() else {
            panic!("the fixture clause is a Timed model-time clause");
        };
        let time_source =
            match crate::checked_package::v2::timed_model::admitted_time_source(package, source) {
                Some(crate::checked_package::v2::timed_model::AdmittedTimeSource::Tick {
                    period,
                }) => {
                    let (numerator, denominator) = period.split_once('/').unwrap_or((period, "1"));
                    SelectedMonitorTimeSource::Tick {
                        period: crate::CheckedRational {
                            numerator: numerator.into(),
                            denominator: denominator.into(),
                        },
                    }
                }
                _ => SelectedMonitorTimeSource::Dense,
            };
        SelectedMonitorAuthorityRow::try_new(
            package.admission_binding(),
            clause,
            occurrence,
            time_source,
            b"order",
            b"progress",
        )
        .unwrap()
    }

    fn admitted_monitor() -> CheckedPackageV2 {
        admitted_monitor_with_variant(false)
    }

    fn admitted_monitor_for_closure() -> CheckedPackageV2 {
        admitted_monitor_for_closure_with_status("integer")
    }

    fn admitted_monitor_for_closure_with_status(status: &str) -> CheckedPackageV2 {
        admitted_monitor_for_closure_with(
            status,
            serde_json::json!([{"role":"expression","ordinal":0}]),
            false,
            false,
        )
    }

    fn admitted_monitor_for_closure_with_maps(status: &str, maps: bool) -> CheckedPackageV2 {
        admitted_monitor_for_closure_with(
            status,
            serde_json::json!([{"role":"expression","ordinal":0}]),
            false,
            maps,
        )
    }

    fn admitted_monitor_for_closure_with(
        status: &str,
        equality_occurrences: serde_json::Value,
        bounded_sequence: bool,
        maps: bool,
    ) -> CheckedPackageV2 {
        admitted_closure_monitor(status, equality_occurrences, bounded_sequence, maps, false)
    }

    /// The closure fixture whose tick unit is the selected model-owned unit,
    /// whose model dimension is the base `Time`.
    fn admitted_monitor_for_closure_with_model_tick_unit() -> CheckedPackageV2 {
        admitted_closure_monitor(
            "integer",
            serde_json::json!([{"role":"expression","ordinal":0}]),
            false,
            false,
            true,
        )
    }

    fn admitted_closure_monitor(
        status: &str,
        equality_occurrences: serde_json::Value,
        bounded_sequence: bool,
        maps: bool,
        model_tick_unit: bool,
    ) -> CheckedPackageV2 {
        let (wire, document) = closure_monitor_wire(
            status,
            equality_occurrences,
            bounded_sequence,
            maps,
            model_tick_unit,
            None,
        );
        admit_wire(&wire, &document)
    }

    fn closure_monitor_wire(
        status: &str,
        equality_occurrences: serde_json::Value,
        bounded_sequence: bool,
        maps: bool,
        model_tick_unit: bool,
        tick: Option<&str>,
    ) -> (serde_json::Value, serde_json::Value) {
        let (mut wire, mut document) =
            monitor_plan_fixtures::model_fact_monitor_with_status(false, status);
        let boolean = monitor_plan_fixtures::find(&wire, "boolean");
        let equality = monitor_plan_fixtures::append(
            &mut wire,
            "expression",
            "binary",
            Some(&boolean),
            serde_json::json!({"term":"application","operator":"binary",
                "operation":{"identity":"filament.op.boolean.eq","laws":[],"leaves":[],
                    "member":null,"mode":null},"result_type":boolean,
                "arguments":[
                    {"term":"literal","type":boolean,"value_kind":"boolean","value":true},
                    {"term":"literal","type":boolean,"value_kind":"boolean","value":true}]}),
            "monitor_equality",
        );
        let equality_position = monitor_plan_fixtures::position(&wire, &equality);
        wire["semantic_graph"]["nodes"][equality_position]["occurrences"] = equality_occurrences;
        let conditional_position = wire["semantic_graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .position(|node| {
                node["semantic_form"] == "conditional" && node["node_id"]["path"][2] == "on_gap"
            })
            .expect("on_gap conditional");
        wire["semantic_graph"]["nodes"][conditional_position]["body"]["arguments"][0] =
            monitor_plan_fixtures::reference(&equality);
        wire["semantic_graph"]["nodes"][conditional_position]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(equality.clone());
        monitor_plan_fixtures::rekey(&mut wire, conditional_position);
        if wire["checked_term_data"].is_null() {
            wire["checked_term_data"] = serde_json::json!({
                "equality_decisions":[],"protocol_locations":[],
                "dispatch_tables":[],"clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims":[]});
        }
        let decided_occurrence = wire["semantic_graph"]["nodes"][equality_position]["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .find(|occurrence| occurrence["role"] == "expression")
            .unwrap_or(&wire["semantic_graph"]["nodes"][equality_position]["occurrences"][0])
            .clone();
        wire["checked_term_data"]["equality_decisions"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"application":equality,
                "occurrence":decided_occurrence,"term_path":[],
                "operator":"equal","schedule":"plan",
                "left":{"operand":0,"source_type":boolean,"conversion_target":null},
                "right":{"operand":1,"source_type":boolean,"conversion_target":null},
                "units":[],"enum_members":[]}));
        if bounded_sequence {
            let integer = monitor_plan_fixtures::find(&wire, "integer");
            let plan_position = wire["semantic_graph"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .position(|node| node["semantic_form"] == "monitor_plan")
                .expect("monitor plan");
            let scope = wire["semantic_graph"]["nodes"][plan_position]["body"]["members"]
                .as_array()
                .unwrap()
                .iter()
                .find(|member| member["name"] == "scope")
                .unwrap()["value"]["target"]
                .clone();
            let state_position = monitor_plan_fixtures::position(&wire, &scope);
            let base = monitor_plan_fixtures::type_node(
                &mut wire,
                "sequence",
                monitor_plan_fixtures::aggregate(vec![monitor_plan_fixtures::reference(&integer)]),
                "bounded_base",
            );
            let integer_at = monitor_plan_fixtures::position(&wire, &integer);
            let base_at = monitor_plan_fixtures::position(&wire, &base);
            let bound = |name: &str, value: &str| {
                serde_json::json!({"term":"binding","name":name,"value":{
                    "term":"literal","type":integer,"value_kind":"integer","value":value}})
            };
            let wrapper = serde_json::json!({"package":wire["name"],"path":[
                "bounded_domain","collection_bounds","min",{"node":integer_at},"0",
                "max",{"node":integer_at},"3",{"node":base_at}],"ordinal":0});
            wire["semantic_graph"]["nodes"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!({
                "schema_version":"filament.checked-semantic-graph/v2","node_id":wrapper,
                "node_tag":"bounded_domain","semantic_form":"collection_bounds",
                "semantic_type":base,"dependencies":[base],
                "occurrences":[{"role":"type","ordinal":0}],
                "body":monitor_plan_fixtures::aggregate(vec![bound("min","0"),bound("max","3")])}));
            let state = &mut wire["semantic_graph"]["nodes"][state_position];
            state["body"]["members"]
                .as_array_mut()
                .unwrap()
                .push(monitor_plan_fixtures::binding(
                    "bounded",
                    monitor_plan_fixtures::reference(&wrapper),
                ));
            state["dependencies"].as_array_mut().unwrap().push(wrapper);
            monitor_plan_fixtures::rekey(&mut wire, state_position);
        }
        let source = wire["lock"]["sources"][0].clone();
        for node in wire["semantic_graph"]["nodes"].as_array_mut().unwrap() {
            if node["node_tag"] != "composite_type"
                || !matches!(
                    node["semantic_form"].as_str(),
                    Some("record" | "tuple" | "union")
                )
            {
                continue;
            }
            let Some(name) = node["node_id"]["path"][2].as_str().map(str::to_owned) else {
                continue;
            };
            node["owner"] = fixture_support::source_owner(&source);
            node["declaration"] = serde_json::json!({"qualified_name":["Example",name]});
            node["occurrences"] = serde_json::json!([{"role":"declaration","ordinal":0}]);
        }
        if maps {
            let text = monitor_plan_fixtures::find(&wire, "text");
            let target = |node: &serde_json::Value, name: &str| {
                node["body"]["members"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|binding| binding["name"] == name)
                    .unwrap_or_else(|| panic!("existing {name} binding"))["value"]["target"]
                    .clone()
            };
            let graph = wire["semantic_graph"]["nodes"].as_array().unwrap();
            let root = graph
                .iter()
                .find(|node| node["semantic_form"] == "monitor_plan")
                .unwrap();
            let inputs_id = target(root, "inputs");
            let state_id = target(root, "state");
            let state = graph
                .iter()
                .find(|node| node["node_id"] == state_id)
                .unwrap();
            let activations_id = target(state, "activations");
            let activations = graph
                .iter()
                .find(|node| node["node_id"] == activations_id)
                .unwrap();
            let activation = activations["body"]["members"][0]["target"].clone();
            assert!(
                graph.iter().any(|node| node["node_id"] == activation
                    && node["semantic_form"] == "record"
                    && node["declaration"].is_object()),
                "the state sequence names an existing declared activation record"
            );
            let boolean = monitor_plan_fixtures::find(&wire, "boolean");
            let append_map = |wire: &mut serde_json::Value, value: &serde_json::Value| {
                let key_position = monitor_plan_fixtures::position(wire, &text);
                let value_position = monitor_plan_fixtures::position(wire, value);
                let id = serde_json::json!({"package":wire["name"],
                    "path":["composite_type","map",{"node":key_position},{"node":value_position}],
                    "ordinal":0});
                wire["semantic_graph"]["nodes"].as_array_mut().unwrap().push(serde_json::json!({
                    "schema_version":"filament.checked-semantic-graph/v2", "node_id":id,
                    "node_tag":"composite_type", "semantic_form":"map", "semantic_type":id,
                    "dependencies":[text,value], "occurrences":[{"role":"type","ordinal":0}],
                    "body":{"term":"aggregate","members":[
                        {"term":"binding","name":"key","value":{"term":"reference","target":text}},
                        {"term":"binding","name":"value","value":{"term":"reference","target":value}}
                    ]}}));
                id
            };
            let map = append_map(&mut wire, &activation);
            let _unrelated = append_map(&mut wire, &boolean);
            let inputs = wire["semantic_graph"]["nodes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|node| node["node_id"] == inputs_id)
                .expect("monitor's actual Inputs record");
            inputs["body"]["members"]
                .as_array_mut()
                .unwrap()
                .push(monitor_plan_fixtures::binding(
                    "by_key",
                    monitor_plan_fixtures::reference(&map),
                ));
            inputs["dependencies"].as_array_mut().unwrap().push(map);
        }
        if model_tick_unit {
            document["dimensions"][0]["name"] = serde_json::json!("Time");
            let nodes = wire["semantic_graph"]["nodes"].as_array().unwrap();
            let model_unit = nodes
                .iter()
                .find(|node| node["owner"]["node"] == "ix://test/families/unit/Foot")
                .expect("model unit")["node_id"]
                .clone();
            let plan_at = nodes
                .iter()
                .position(|node| node["semantic_form"] == "monitor_plan")
                .expect("monitor plan");
            let plan = &mut wire["semantic_graph"]["nodes"][plan_at];
            let binding = plan["body"]["members"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|member| member["name"] == "tick_unit")
                .expect("tick_unit binding");
            let source_unit =
                std::mem::replace(&mut binding["value"]["target"], model_unit.clone());
            let dependencies = plan["dependencies"].as_array_mut().unwrap();
            dependencies.retain(|dependency| *dependency != source_unit);
            dependencies.push(model_unit);
            monitor_plan_fixtures::rekey(&mut wire, plan_at);
        }
        use_model_time_with(&mut wire, tick);
        fixture_support::rebuild_complete_source_map(&mut wire);
        fixture_support::refresh_identity(&mut wire);
        for node in wire["semantic_graph"]["nodes"].as_array_mut().unwrap() {
            node["dependencies"]
                .as_array_mut()
                .unwrap()
                .sort_by(|a, b| {
                    let a: CheckedNodeId = serde_json::from_value(a.clone()).unwrap();
                    let b: CheckedNodeId = serde_json::from_value(b.clone()).unwrap();
                    a.cmp(&b)
                });
        }
        (wire, document)
    }

    /// Give the closure fixture an admitted dense model clock. Its existing
    /// entry, type, equality and map facts stay the subjects of their tests.
    fn use_model_time(wire: &mut serde_json::Value) {
        use_model_time_with(wire, None);
    }

    /// As `use_model_time`; `tick` is the period of a tick source whose model is
    /// the clause's model and whose operation is an attached `operation_anchor`.
    fn use_model_time_with(wire: &mut serde_json::Value, tick: Option<&str>) {
        use monitor_plan_fixtures::{aggregate, binding, reference};
        use serde_json::json;
        let model = monitor_plan_fixtures::find(wire, "object_type");
        let unit = fixture_support::node_id("qualified:Example/Second");
        let unit_at = monitor_plan_fixtures::position(wire, &unit);
        let dimension =
            wire["semantic_graph"]["nodes"][unit_at]["body"]["dimension_node_id"].clone();
        let text = monitor_plan_fixtures::find(wire, "text");
        let clause = monitor_plan_fixtures::find(wire, "temporal_clause");
        let clause_at = monitor_plan_fixtures::position(wire, &clause);
        let parameter =
            wire["semantic_graph"]["nodes"][clause_at]["body"]["arguments"][0]["target"].clone();
        let parameter_at = monitor_plan_fixtures::position(wire, &parameter);
        let subject_type = monitor_plan_fixtures::type_node(
            wire,
            "reference",
            aggregate(vec![reference(&model)]),
            "MonitorSubject",
        );
        let subject_type_at = monitor_plan_fixtures::position(wire, &subject_type);
        wire["semantic_graph"]["nodes"][parameter_at]["semantic_type"] = subject_type;
        // The owner edge is derived from the `over` type: a clause whose
        // `over` reaches an object type names that model (FR-064-AC-1).
        let unowned = monitor_plan_fixtures::find(wire, "protocol_clause");
        let protocol = monitor_plan_fixtures::position(wire, &unowned);
        let model_at = monitor_plan_fixtures::position(wire, &model);
        let mut owned = unowned.clone();
        owned["path"]
            .as_array_mut()
            .unwrap()
            .push(json!({"node": model_at}));
        fixture_support::reassign_node_id(wire, &unowned, &owned);
        wire["semantic_graph"]["nodes"][protocol]["owner_model"] = model.clone();
        wire["semantic_graph"]["nodes"][protocol]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(model.clone());
        let profile = json!({"role":"temporal_profile", "definition":{
            "authority":"agent-ix", "identity":"filament.temporal.timed/v1"}});
        wire["lock"]["profile_selections"]
            .as_array_mut()
            .unwrap()
            .push(profile.clone());
        for node in wire["semantic_graph"]["nodes"].as_array_mut().unwrap() {
            if node["body"]["term"] != "application" {
                continue;
            }
            if let Some(laws) = node["body"]["operation"]["laws"].as_array_mut() {
                for law in laws {
                    if law["role"] == "temporal_profile" {
                        *law = profile.clone();
                    }
                }
            }
            if node["body"]["operation"]["member"]["kind"] != "temporal_interval" {
                continue;
            }
            let interval = &mut node["body"]["operation"]["member"]["interval"];
            if interval.is_object() && interval["lower"].is_string() {
                let lower = interval["lower"].clone();
                let upper = interval["upper"].clone();
                *interval = json!({"lower":{"numerator":lower,"denominator":"1"},
                    "upper":{"numerator":upper,"denominator":"1"},
                    "lower_end":"closed", "upper_end":"closed"});
            }
        }
        wire["semantic_graph"]["nodes"][clause_at]["body"]["arguments"][1]["value"] =
            json!("model-time");
        wire["semantic_graph"]["nodes"][clause_at]["body"]["arguments"][2] =
            aggregate(vec![binding(
                "kind",
                monitor_plan_fixtures::literal(&text, "text", json!("origin")),
            )]);
        let source = if let Some(period) = tick {
            let rational = monitor_plan_fixtures::append(
                wire,
                "scalar_type",
                "rational",
                None,
                aggregate(vec![]),
                "rational",
            );
            let frame = monitor_plan_fixtures::append(
                wire,
                "state",
                "frame",
                Some(&model),
                json!({"term":"frame","creates":[],"deletes":[],"deletes_scoped":[],"modifies":[]}),
                "frame",
            );
            let anchor = monitor_plan_fixtures::append(
                wire,
                "state",
                "operation_anchor",
                Some(&model),
                aggregate(vec![
                    binding("context", reference(&model)),
                    binding(
                        "operation",
                        monitor_plan_fixtures::literal(&text, "text", json!("deposit")),
                    ),
                    binding("frame", reference(&frame)),
                ]),
                "deposit",
            );
            let anchor_at = monitor_plan_fixtures::position(wire, &anchor);
            wire["semantic_graph"]["nodes"][anchor_at]["occurrences"] =
                json!([{"role":"anchor","ordinal":0}]);
            monitor_plan_fixtures::append(
                wire,
                "timed_model",
                "time_source",
                None,
                aggregate(vec![
                    binding(
                        "kind",
                        monitor_plan_fixtures::literal(&text, "text", json!("tick")),
                    ),
                    binding("unit", reference(&unit)),
                    binding("model", reference(&model)),
                    binding("operation", reference(&anchor)),
                    binding(
                        "period",
                        monitor_plan_fixtures::literal(&rational, "rational", json!(period)),
                    ),
                ]),
                "tick",
            )
        } else {
            monitor_plan_fixtures::append(
                wire,
                "timed_model",
                "time_source",
                None,
                aggregate(vec![
                    binding(
                        "kind",
                        monitor_plan_fixtures::literal(&text, "text", json!("dense")),
                    ),
                    binding("unit", reference(&unit)),
                ]),
                "dense",
            )
        };
        let source_at = monitor_plan_fixtures::position(wire, &source);
        wire["semantic_graph"]["nodes"][source_at]["occurrences"] =
            json!([{"role":"expression", "ordinal":0}]);
        monitor_plan_fixtures::rekey(wire, source_at);
        let source = wire["semantic_graph"]["nodes"][source_at]["node_id"].clone();
        let mut members = vec![
            binding("model", reference(&model)),
            binding("time_dimension", reference(&dimension)),
            binding("source", reference(&source)),
        ];
        for name in [
            "clock_places",
            "resets",
            "guards",
            "invariants",
            "urgencies",
            "constraints",
        ] {
            members.push(binding(name, aggregate(vec![])));
        }
        let root = monitor_plan_fixtures::append(
            wire,
            "timed_model",
            "timed_model",
            None,
            aggregate(members),
            "Timed",
        );
        let root_at = monitor_plan_fixtures::position(wire, &root);
        let owner = fixture_support::source_owner(&wire["lock"]["sources"][0]);
        wire["semantic_graph"]["nodes"][root_at]["owner"] = owner;
        wire["semantic_graph"]["nodes"][root_at]["declaration"] =
            json!({"qualified_name":["Example","Timed"]});
        wire["semantic_graph"]["nodes"][root_at]["occurrences"] =
            json!([{"role":"declaration", "ordinal":0}]);
        monitor_plan_fixtures::finish_from(wire, subject_type_at);
        fixture_support::settle(wire);
    }

    fn equality_rows(package: &CheckedPackageV2) -> Vec<crate::SelectedEqualityApplicationRow> {
        let application = package.resolved_graph().nodes.iter().find(|node| {
            matches!(node.node_id.path.get(2),
                Some(crate::CheckedNodePathSegment::Name(name)) if name.as_ref() == "monitor_equality")
        }).expect("reached monitor equality").node_id.clone();
        let source_map_entry = package
            .source_map()
            .iter()
            .find(|row| {
                row.node_id == application && row.role == crate::CheckedOccurrenceRole::Expression
            })
            .or_else(|| {
                package
                    .source_map()
                    .iter()
                    .find(|row| row.node_id == application)
            })
            .expect("equality source occurrence")
            .clone();
        let occurrence = crate::CheckedOccurrence {
            role: source_map_entry.role.clone(),
            ordinal: source_map_entry.ordinal,
        };
        let key = crate::exact_fixture::node_key(
            package.name(),
            vec![PathSegment::Text("monitor-equality".into())],
            0,
        )
        .unwrap();
        vec![crate::SelectedEqualityApplicationRow::new(
            application,
            occurrence,
            source_map_entry,
            key.clone(),
            crate::exact_fixture::location(
                key,
                crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
            ),
        )]
    }

    /// Project `package` with the fixture's source rows plus `wrappers`, and
    /// return the reached equality occurrences and the projected Exact type nodes.
    fn project_closure(
        package: &CheckedPackageV2,
        wrappers: Vec<crate::SelectedSourceCollectionRow>,
    ) -> Result<
        (Vec<crate::CheckedOccurrence>, Vec<ValueType>),
        super::super::selected_type_closure::SelectedMonitorTypeClosureBoundedError,
    > {
        let equality_apps = equality_rows(package);
        let (declarations, fields, source_units) = producer_rows(package);
        let (source_records, source_tuples, source_unions, mut source_collections) =
            source_rows(package);
        source_collections.retain(|row| {
            !wrappers
                .iter()
                .any(|wrapper| wrapper.base_node == row.structural_node)
        });
        source_collections.extend(wrappers);
        let authority = test_authority(package);
        let rows = super::super::selected_type_closure::SelectedMonitorClosureRows {
            declarations: &declarations,
            fields: &fields,
            model_tuples: &[],
            source_units: &source_units,
            model_enum_declarations: &[],
            model_enum_members: &[],
            model_enum_shapes: &[],
            model_unions: &[],
            source_records: &source_records,
            source_tuples: &source_tuples,
            source_unions: &source_unions,
            source_enums: &[],
            source_collections: &source_collections,
            equality_applications: &equality_apps,
            equality_facts: &[],
            authority: &authority,
        };
        let plan = package.monitor_plans().next().unwrap();
        let closure = plan
            .project_selected_type_closure_bounded(
                rows,
                &crate::exact_fixture::bounds(),
                &crate::exact_fixture::storage(),
            )?;
        Ok((
            closure
                .equalities()
                .iter()
                .map(|equality| equality.id.occurrence.clone())
                .collect(),
            closure
                .exact_types()
                .iter()
                .map(|projection| crate::exact_fixture::copy_value(projection.value_type()))
                .collect(),
        ))
    }

    #[trace("TC-470", "FR-357-AC-21")]
    #[test]
    fn a_claim_registration_of_a_reached_equality_needs_no_decision() {
        let both = admitted_monitor_for_closure_with(
            "integer",
            serde_json::json!([{"role":"claim","ordinal":0},{"role":"expression","ordinal":0}]),
            false,
            false,
        );
        let (occurrences, _) = project_closure(&both, Vec::new()).expect("expression site decided");
        assert_eq!(
            occurrences,
            vec![crate::CheckedOccurrence {
                role: crate::CheckedOccurrenceRole::Expression,
                ordinal: 0,
            }]
        );
        let claim_only = admitted_monitor_for_closure_with(
            "integer",
            serde_json::json!([{"role":"claim","ordinal":0}]),
            false,
            false,
        );
        let error = project_closure(&claim_only, Vec::new()).expect_err("no evaluation site");
        assert_eq!(
            error.code,
            crate::SelectedMonitorTypeClosureErrorCode::Equality(
                crate::AdmittedEqualityReadErrorCode::UnavailableEqualityDecision
            )
        );
    }

    #[trace("TC-470", "FR-357-AC-22")]
    #[test]
    fn a_bounded_collection_row_projects_its_base_with_the_wrapper() {
        let package = admitted_monitor_for_closure_with(
            "integer",
            serde_json::json!([{"role":"expression","ordinal":0}]),
            true,
            false,
        );
        let wrapper = package
            .resolved_graph()
            .nodes
            .iter()
            .find(|node| node.semantic_form.as_ref() == "collection_bounds")
            .expect("bounded wrapper");
        let base = wrapper.semantic_type.clone();
        let element = package
            .resolved_graph()
            .nodes
            .iter()
            .find(|node| node.semantic_form.as_ref() == "integer")
            .expect("integer")
            .node_id
            .clone();
        let row = crate::SelectedSourceCollectionRow {
            structural_node: wrapper.node_id.clone(),
            base_node: base.clone(),
            element_node: element,
            key_node: None,
            value_type: crate::exact_fixture::collection(CollectionType::new(
                CollectionKind::Sequence,
                ValueType::Integer,
                Some(filament_exact::CardinalityBound::new(0, 3).unwrap()),
            ))
            .into(),
        };
        let bounded = row.value_type.clone();
        let (_, projected) = project_closure(&package, vec![row]).expect("wrapper row alone");
        assert!(projected.contains(&bounded));
    }

    struct TickRows {
        declarations: Vec<SelectedExactDeclarationRow>,
        fields: Vec<SelectedExactFieldRow>,
        units: Vec<SelectedSourceUnitRow>,
        equalities: Vec<crate::SelectedEqualityApplicationRow>,
        records: Vec<crate::SelectedSourceRecordRow>,
        tuples: Vec<crate::SelectedSourceTupleRow>,
        unions: Vec<crate::SelectedSourceUnionRow>,
        collections: Vec<crate::SelectedSourceCollectionRow>,
    }

    impl TickRows {
        fn new(package: &CheckedPackageV2) -> Self {
            let (declarations, fields, units) = producer_rows(package);
            let (records, tuples, unions, collections) = source_rows(package);
            Self {
                declarations,
                fields,
                units,
                equalities: equality_rows(package),
                records,
                tuples,
                unions,
                collections,
            }
        }

        fn view<'a>(
            &'a self,
            authority: &'a crate::SelectedMonitorAuthorityRow<'a>,
        ) -> SelectedMonitorClosureRows<'a> {
            SelectedMonitorClosureRows {
                declarations: &self.declarations,
                fields: &self.fields,
                model_tuples: &[],
                source_units: &self.units,
                model_enum_declarations: &[],
                model_enum_members: &[],
                model_enum_shapes: &[],
                model_unions: &[],
                source_records: &self.records,
                source_tuples: &self.tuples,
                source_unions: &self.unions,
                source_enums: &[],
                source_collections: &self.collections,
                equality_applications: &self.equalities,
                equality_facts: &[],
                authority,
            }
        }
    }

    #[trace("TC-471", "FR-357-AC-18")]
    #[test]
    fn closure_seeds_the_source_and_the_model_tick_unit_with_their_own_dimension() {
        for model in [false, true] {
            let package = if model {
                admitted_monitor_for_closure_with_model_tick_unit()
            } else {
                admitted_monitor_for_closure()
            };
            let plan = package.monitor_plans().next().unwrap();
            let tick = plan.tick_unit().clone();
            let dimension = package.node(&tick).unwrap().semantic_type.clone();
            let parts = TickRows::new(&package);
            let authority = test_authority(&package);
            let rows = parts.view(&authority);
            let storage = crate::exact_fixture::storage();
            let closure = plan
                .project_selected_type_closure_bounded(
                    rows,
                    &crate::exact_fixture::bounds(),
                    &storage,
                )
                .unwrap_or_else(|error| panic!("model={model}: {error:?}"));
            let retained = storage.live();
            assert!(retained > 0, "the closure holds live storage");
            assert_eq!(closure.tick_unit_dimension(), &dimension, "model={model}");
            let types = closure.model_types();
            if model {
                assert!(types
                    .model_units()
                    .iter()
                    .any(|unit| unit.structural_node == tick));
            } else {
                assert!(types
                    .units()
                    .iter()
                    .any(|unit| unit.structural_node == tick));
            }
            assert!(
                types
                    .dimensions()
                    .iter()
                    .any(|row| row.structural_node == dimension),
                "model={model}"
            );
            // The repeat read of the same package agrees (a clone included).
            let again = package.clone();
            let plan = again.monitor_plans().next().unwrap();
            let rows = parts.view(&authority);
            let closure = plan
                .project_selected_type_closure_bounded(
                    rows,
                    &crate::exact_fixture::bounds(),
                    &crate::exact_fixture::storage(),
                )
                .unwrap();
            assert_eq!(closure.tick_unit_dimension(), &dimension);
            let rows = parts.view(&authority);
            let short = filament_exact::StorageBudget::new(
                filament_exact::StorageClass::Workspace,
                retained.saturating_sub(1),
            );
            let error = plan_for(&package)
                .project_selected_type_closure_bounded(
                    rows,
                    &crate::exact_fixture::bounds(),
                    &short,
                )
                .expect_err("storage below the retained bytes");
            assert!(matches!(
                error,
                SelectedMonitorTypeClosureBoundedError::Stopped(_)
            ));
            assert_eq!(short.live(), 0, "a stopped read holds nothing");
        }
    }

    /// The closure code is a visit-limit refusal of the closure or of the
    /// stage that ran out of visits.
    fn is_visit_limit(code: SelectedMonitorTypeClosureErrorCode) -> bool {
        use SelectedMonitorTypeClosureErrorCode as Code;
        matches!(
            code,
            Code::WorkLimit
                | Code::Exact(ExactTypeProjectionErrorCode::ExhaustedWork)
                | Code::TypeDeclaration(ExactTypeProjectionErrorCode::ExhaustedWork)
                | Code::ModelEnum(SelectedModelEnumErrorCode::WorkLimit)
                | Code::Clock(crate::CheckedMonitorClockReadErrorCode::WorkLimit)
                | Code::Equality(crate::AdmittedEqualityReadErrorCode::WorkLimit)
        )
    }

    /// The least storage bound at which `completes` holds, by bisection. A
    /// read's live peak is fixed by its inputs, so every larger bound also
    /// completes and every smaller one stops.
    fn least_storage_bound(completes: impl Fn(u64) -> bool) -> u64 {
        assert!(completes(u64::MAX), "an unbounded owner completes");
        let (mut low, mut high) = (0_u64, u64::MAX);
        while low < high {
            let middle = low + (high - low) / 2;
            if completes(middle) {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
    }

    /// The closure error is the storage owner's workspace-limit stop.
    fn is_workspace_limit(error: &SelectedMonitorTypeClosureError) -> bool {
        error.code == SelectedMonitorTypeClosureErrorCode::Stopped
            && matches!(
                error.stop,
                Some(Stop::Physical(
                    filament_exact::PhysicalStop::WorkspaceLimit { .. }
                ))
            )
    }

    fn dense_closure() -> (serde_json::Value, CheckedPackageV2) {
        let (wire, document) = closure_monitor_wire(
            "integer",
            serde_json::json!([{"role":"expression","ordinal":0}]),
            false,
            false,
            false,
            None,
        );
        let package = admit_wire(&wire, &document);
        (wire, package)
    }

    fn tick_closure(period: &str) -> CheckedPackageV2 {
        let (wire, document) = closure_monitor_wire(
            "integer",
            serde_json::json!([{"role":"expression","ordinal":0}]),
            false,
            false,
            false,
            Some(period),
        );
        admit_wire(&wire, &document)
    }

    const PROFILE: &str = r#"{"authority":"agent-ix","identity":"filament.temporal.timed/v1","role":"temporal_profile"}"#;
    const OBJECT_SUBJECT: &str = r#"{"original":{"node":"ix://test/families/Account","package":"test/families"},"owner_effective_type":null}"#;

    #[trace("TC-471", "FR-361-AC-3")]
    #[test]
    fn layout_context_carries_the_exact_runtime_values_of_a_dense_source() {
        let (wire, package) = dense_closure();
        let parts = TickRows::new(&package);
        let authority = test_authority(&package);
        let plan = plan_for(&package);
        let closure = plan
            .project_selected_type_closure(
                parts.view(&authority),
                &mut NativeJoinBudget::new(u64::MAX, u64::MAX),
            )
            .unwrap();
        let layout = closure.layout_context();
        assert_eq!(layout.root_key(), plan.structural_key());
        assert_eq!(
            layout.entry_keys(),
            [
                plan.init().structural_key(),
                plan.on_event().structural_key(),
                plan.on_watermark().structural_key(),
                plan.on_gap().structural_key(),
            ]
        );
        let (clause_at, _) = package.node_with_position(plan.clause()).unwrap();
        assert_eq!(
            layout.clause_key(),
            package.structural_key_at(clause_at).unwrap()
        );
        assert_eq!(
            layout.package_lock(),
            fixture_support::canonical(&wire["lock"])
        );
        assert_eq!(
            layout.occurrence(),
            filament_canonical::to_vec(
                package
                    .source_map()
                    .iter()
                    .find(|entry| entry.node_id == *plan.clause()
                        && entry.role == crate::CheckedOccurrenceRole::Claim)
                    .unwrap(),
                filament_canonical::Limits::new(u64::MAX)
            )
            .unwrap()
        );
        assert_eq!(layout.profile(), PROFILE);
        assert_eq!(layout.subject(), OBJECT_SUBJECT);
        let unit = serde_json::to_string(&crate::exact_fixture::node_text(&key("Second"))).unwrap();
        let expected = format!(
            r#"{{"binding_kind":"model-time","selected_profile_identity":{PROFILE},"sequence_authority":"step-order","time_source":{{"kind":"dense","model":"ix://test/families/Account"}},"unit":{unit}}}"#
        );
        assert_eq!(
            std::str::from_utf8(layout.clock_binding()).unwrap(),
            expected
        );
    }

    fn claim_clock<'a>(
        plan: &crate::CheckedMonitorPlanRef<'a>,
        package: &CheckedPackageV2,
    ) -> crate::CheckedMonitorClockRead<'a> {
        let occurrence = package
            .node(plan.clause())
            .unwrap()
            .occurrences
            .iter()
            .find(|o| o.role == crate::CheckedOccurrenceRole::Claim)
            .unwrap()
            .clone();
        plan.clock_for_claim_bounded(
            plan.clause(),
            &occurrence,
            &crate::exact_fixture::bounds(),
            &crate::exact_fixture::storage(),
        )
        .unwrap()
    }

    /// The subject text the layout read yields once the model's declaration row
    /// carries `identity`.
    fn subject_text(package: &CheckedPackageV2, identity: SelectedExactIdentity) -> String {
        let mut parts = TickRows::new(package);
        let authority = test_authority(package);
        let plan = plan_for(package);
        let clock = claim_clock(&plan, package);
        let crate::CheckedMonitorClock::ModelTime { model, .. } = clock.clock() else {
            panic!("model time")
        };
        parts
            .declarations
            .iter_mut()
            .find(|row| row.structural_node == *model)
            .expect("subject row")
            .exact_identity = identity;
        plan.layout_context(
            &parts.view(&authority),
            &clock,
            0,
            &mut NativeJoinBudget::new(u64::MAX, u64::MAX),
        )
        .expect("the layout reads")
        .subject()
        .to_owned()
    }

    #[trace("TC-471", "FR-361-AC-3")]
    #[test]
    fn a_record_subject_is_its_node_key_text() {
        let (_, package) = dense_closure();
        assert_eq!(
            subject_text(&package, SelectedExactIdentity::Record(key("Subject"))),
            crate::exact_fixture::node_text(&key("Subject"))
        );
    }

    #[trace("TC-471", "FR-361-AC-3")]
    #[test]
    fn a_two_level_object_subject_is_the_fr150_text_root_innermost() {
        let (_, package) = dense_closure();
        let root = crate::exact_fixture::effective(
            None,
            crate::exact_fixture::original("pkg/root", "ix://root/Outer"),
        );
        let leaf = crate::exact_fixture::effective(
            Some(root),
            crate::exact_fixture::original("pkg/leaf", "ix://leaf/Inner"),
        );
        let text = subject_text(&package, SelectedExactIdentity::Object(leaf));
        // The member's own declaration is outermost; the root type is the
        // innermost owner and the only one whose owner is null.
        assert_eq!(
            text,
            r#"{"original":{"node":"ix://leaf/Inner","package":"pkg/leaf"},"owner_effective_type":{"original":{"node":"ix://root/Outer","package":"pkg/root"},"owner_effective_type":null}}"#
        );
        // And it is byte for byte IR's own `CheckedEffectiveId` encoding.
        let checked = crate::CheckedEffectiveId {
            owner_effective_type: Some(Box::new(crate::CheckedEffectiveId {
                owner_effective_type: None,
                original: crate::CheckedOriginalDeclarationId {
                    package: "pkg/root".into(),
                    node: "ix://root/Outer".into(),
                },
            })),
            original: crate::CheckedOriginalDeclarationId {
                package: "pkg/leaf".into(),
                node: "ix://leaf/Inner".into(),
            },
        };
        assert_eq!(
            text.as_bytes(),
            filament_canonical::to_vec(&checked, filament_canonical::Limits::new(u64::MAX))
                .unwrap()
        );
    }

    /// Every visit step of `read`, found by walking the visit limit: the step
    /// refused at limit `a` started after `visits()` visits and needed
    /// `denied.visits`; limit `visits() + needed - 1` is the exact one-below
    /// and must refuse that same step at that same locus. Limit
    /// `visits() + needed` admits it, so the walk moves to the next step.
    fn each_visit_refuses_exactly_one_below<T: std::fmt::Debug>(
        read: impl Fn(&mut NativeJoinBudget) -> Result<T, SelectedMonitorTypeClosureError>,
    ) -> Vec<(crate::NativeJoinLocus, u128)> {
        let mut steps = Vec::new();
        let mut limit = 0_u64;
        loop {
            let mut budget = NativeJoinBudget::new(limit, u64::MAX);
            let Err(error) = read(&mut budget) else {
                return steps;
            };
            assert!(is_visit_limit(error.code), "limit {limit}: {error:?}");
            let denied = budget.visit_denial().expect("a refusal names its visit");
            let before = budget.visits();
            assert!(before <= budget.visit_limit());
            let locus = error.denied_locus.expect("a refusal names its locus");
            let needed = u64::try_from(denied.visits).expect("a small step");
            assert!(
                before <= limit && limit < before + needed,
                "limit {limit}: {before} + {needed}"
            );
            let below = before + needed - 1;
            let mut budget = NativeJoinBudget::new(below, u64::MAX);
            let again = read(&mut budget).expect_err("one below refuses");
            let repeated = budget.visit_denial().expect("the same visit");
            assert_eq!(
                (repeated.visits, budget.visits()),
                (denied.visits, before),
                "one below {before} + {needed}"
            );
            assert_eq!(
                again.denied_locus,
                Some(locus),
                "one below {before} + {needed}"
            );
            steps.push((locus, denied.visits));
            limit = before + needed;
        }
    }

    /// A storage bound of zero stops `read` with the workspace limit and
    /// leaves nothing live once the refusal drops.
    fn zero_storage_stops<T: std::fmt::Debug>(
        read: impl Fn(&mut NativeJoinBudget) -> Result<T, SelectedMonitorTypeClosureError>,
    ) {
        let mut budget = NativeJoinBudget::new(u64::MAX, 0);
        let error = read(&mut budget).expect_err("no storage");
        assert!(is_workspace_limit(&error), "{error:?}");
        drop(error);
        assert_eq!(budget.storage().live(), 0);
    }

    #[trace("TC-471", "FR-361-AC-4")]
    #[test]
    fn layout_context_succeeds_at_the_exact_allowance_and_refuses_one_below() {
        let (_, package) = dense_closure();
        let parts = TickRows::new(&package);
        let authority = test_authority(&package);
        let plan = plan_for(&package);
        let mut measured = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let closure = plan
            .project_selected_type_closure(parts.view(&authority), &mut measured)
            .unwrap();
        let spent = measured.visits();
        let retained = measured.storage().live();
        let again = package.clone();
        let mut clone_budget = NativeJoinBudget::new(spent, u64::MAX);
        let cloned = plan_for(&again)
            .project_selected_type_closure(parts.view(&authority), &mut clone_budget)
            .expect("the measured visits on a clone");
        assert_eq!(cloned.layout_context(), closure.layout_context());
        assert_eq!(clone_budget.visits(), spent);
        assert!(
            clone_budget.storage().live() > 0,
            "the clone's closure holds storage"
        );
        // The layout read itself, visit step by visit step.
        let clock = claim_clock(&plan, &package);
        let rows = parts.view(&authority);
        let read = |budget: &mut NativeJoinBudget| plan.layout_context(&rows, &clock, 0, budget);
        let steps = each_visit_refuses_exactly_one_below(read);
        let forms: std::collections::BTreeSet<_> = steps
            .iter()
            .map(|(locus, _)| {
                assert_eq!(locus.source, crate::NativeJoinLocusSource::MonitorSeed(0));
                locus.form
            })
            .collect();
        assert_eq!(
            forms,
            ["selected_clock_binding", "selected_layout_context"].into()
        );
        zero_storage_stops(read);
        // Whole closure: one visit fewer, or storage below the retained
        // bytes, still refuses.
        let error = plan
            .project_selected_type_closure(
                parts.view(&authority),
                &mut NativeJoinBudget::new(spent - 1, u64::MAX),
            )
            .expect_err("one visit fewer");
        assert!(is_visit_limit(error.code), "{error:?}");
        let error = plan
            .project_selected_type_closure(
                parts.view(&authority),
                &mut NativeJoinBudget::new(u64::MAX, retained - 1),
            )
            .expect_err("storage below the retained bytes");
        assert!(is_workspace_limit(&error), "{error:?}");
    }

    #[trace("TC-471", "FR-361-AC-3")]
    #[trace("TC-471", "FR-361-AC-4")]
    #[test]
    fn a_tick_source_binds_its_period_operation_and_model_end_to_end() {
        let spelled = |period: &str| {
            let package = tick_closure(period);
            let parts = TickRows::new(&package);
            let authority = test_authority(&package);
            let plan = plan_for(&package);
            let closure = plan
                .project_selected_type_closure(
                    parts.view(&authority),
                    &mut NativeJoinBudget::new(u64::MAX, u64::MAX),
                )
                .expect("the tick closure reads");
            let layout = closure.layout_context();
            let clock = claim_clock(&plan, &package);
            let rows = parts.view(&authority);
            let read =
                |budget: &mut NativeJoinBudget| plan.layout_context(&rows, &clock, 0, budget);
            each_visit_refuses_exactly_one_below(read);
            zero_storage_stops(read);
            (
                std::str::from_utf8(layout.clock_binding())
                    .unwrap()
                    .to_owned(),
                layout.subject().to_owned(),
            )
        };
        let unit = serde_json::to_string(&crate::exact_fixture::node_text(&key("Second"))).unwrap();
        let binding = |model: &str, numerator: &str, denominator: &str| {
            format!(
                r#"{{"binding_kind":"model-time","period":{{"denominator":"{denominator}","numerator":"{numerator}"}},"selected_profile_identity":{PROFILE},"sequence_authority":"step-order","time_source":{{"kind":"tick","model":"{model}","operation":"deposit"}},"unit":{unit}}}"#
            )
        };
        // The model document's node has no declaration: its owning model
        // identity is the name. The operation anchor's own text is verbatim.
        let (fraction, subject) = spelled("2/1");
        assert_eq!(fraction, binding("ix://test/families/Account", "2", "1"));
        assert_eq!(subject, OBJECT_SUBJECT);
        let (integer, _) = spelled("5");
        assert_eq!(integer, binding("ix://test/families/Account", "5", "1"));
        assert!(!integer.contains("5/"), "the integer period has no '/'");
        let (ratio, _) = spelled("3/4");
        assert_eq!(ratio, binding("ix://test/families/Account", "3", "4"));
    }

    /// Bounded identity rendering retains its output lease and releases it
    /// with the last owner. A denied reservation returns the original stop.
    #[trace("TC-471", "FR-361-AC-4")]
    #[test]
    fn identity_text_keeps_the_original_live_storage_owner() {
        use super::super::layout_context::node_identity_text;
        use filament_exact::{PhysicalStop, Stop, StorageBudget, StorageClass};
        let key = key(
            "identity much longer than sixty-four bytes: 0123456789012345678901234567890123456789",
        );
        let bounds = crate::exact_fixture::bounds();
        let owner = StorageBudget::new(StorageClass::Workspace, 1 << 20);
        let budget = NativeJoinBudget::new(u64::MAX, u64::MAX).with_execution(&bounds, &owner);
        let rendered = node_identity_text(&key, &budget).unwrap();
        assert_eq!(rendered.as_str(), crate::exact_fixture::node_text(&key));
        assert!(owner.live() > 0);
        drop(rendered);
        assert_eq!(owner.live(), 0);

        let denied_owner = StorageBudget::new(StorageClass::Workspace, 0);
        let denied =
            NativeJoinBudget::new(u64::MAX, u64::MAX).with_execution(&bounds, &denied_owner);
        let error = node_identity_text(&key, &denied).unwrap_err();
        assert!(matches!(
            error.stop,
            Some(Stop::Physical(PhysicalStop::WorkspaceLimit {
                bound: 0,
                ..
            }))
        ));
        assert_eq!(denied_owner.live(), 0);
    }

    #[trace("TC-471", "FR-361-AC-3")]
    #[test]
    fn a_declared_node_is_named_by_its_declaration_path_joined_by_dots() {
        let package = tick_closure("2/1");
        let plan = plan_for(&package);
        let clock = claim_clock(&plan, &package);
        // The timed-model root is source-declared as `Example.Timed`.
        let crate::CheckedMonitorClock::ModelTime { timed_root, .. } = clock.clock() else {
            panic!("model time")
        };
        let timed = package.node(timed_root).expect("the timed root");
        assert!(timed.declaration.is_some());
        let name = super::super::layout_context::declared_name(
            &package,
            timed_root,
            &mut NativeJoinBudget::new(u64::MAX, u64::MAX),
        )
        .expect("declared");
        assert_eq!(name.as_ref(), "Example.Timed");
        let bounds = crate::exact_fixture::bounds();
        let owner = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            "Example.Timed".len() as u64,
        );
        let mut exact = NativeJoinBudget::new(u64::MAX, u64::MAX).with_execution(&bounds, &owner);
        let measured =
            super::super::layout_context::declared_name(&package, timed_root, &mut exact).unwrap();
        assert_eq!(owner.live(), "Example.Timed".len() as u64);
        drop(measured);
        assert_eq!(owner.live(), 0);
        let short = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            "Example.Timed".len() as u64 - 1,
        );
        let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX).with_execution(&bounds, &short);
        let error = super::super::layout_context::declared_name(&package, timed_root, &mut budget)
            .unwrap_err();
        assert!(matches!(
            error.stop,
            Some(filament_exact::Stop::Physical(
                filament_exact::PhysicalStop::WorkspaceLimit { .. }
            ))
        ));
        assert_eq!(short.live(), 0);
    }

    /// The layout read on rows that the preceding reached-model steps would
    /// not accept, as for a time-source unit that the plan does not reach.
    #[trace("TC-471", "FR-361-AC-2")]
    #[test]
    fn missing_ambiguous_or_unsupported_identities_refuse_layout_identity_unavailable() {
        use crate::SelectedMonitorAuthorityErrorCode::LayoutIdentityUnavailable;
        let (_, package) = dense_closure();
        let plan = plan_for(&package);
        let occurrence = package
            .node(plan.clause())
            .unwrap()
            .occurrences
            .iter()
            .find(|o| o.role == crate::CheckedOccurrenceRole::Claim)
            .unwrap()
            .clone();
        let clock = plan
            .clock_for_claim(
                plan.clause(),
                &occurrence,
                &mut NativeJoinBudget::new(u64::MAX, u64::MAX),
            )
            .unwrap();
        let crate::CheckedMonitorClock::ModelTime { model, unit, .. } = clock.clock() else {
            panic!("model time")
        };
        let authority = test_authority(&package);
        let read = |parts: &TickRows| {
            plan.layout_context(
                &parts.view(&authority),
                &clock,
                0,
                &mut NativeJoinBudget::new(u64::MAX, u64::MAX),
            )
        };
        read(&TickRows::new(&package)).expect("complete rows");
        let unit_row = |parts: &TickRows| {
            parts
                .units
                .iter()
                .position(|row| row.structural_node == *unit)
                .expect("unit row")
        };
        let subject_row = |parts: &TickRows| {
            parts
                .declarations
                .iter()
                .position(|row| row.structural_node == *model)
                .expect("subject row")
        };
        let mut cases: Vec<(&str, TickRows, &CheckedNodeId)> = Vec::new();
        let mut missing_unit = TickRows::new(&package);
        let at = unit_row(&missing_unit);
        missing_unit.units.remove(at);
        cases.push(("missing unit", missing_unit, unit));
        let mut ambiguous_unit = TickRows::new(&package);
        let at = unit_row(&ambiguous_unit);
        let duplicate = ambiguous_unit.units[at].clone();
        ambiguous_unit.units.push(duplicate);
        cases.push(("ambiguous unit", ambiguous_unit, unit));
        let mut compound_unit = TickRows::new(&package);
        let at = unit_row(&compound_unit);
        compound_unit.units[at].unit_id = crate::exact_fixture::compound(vec![]);
        cases.push(("compound unit", compound_unit, unit));
        let mut missing_subject = TickRows::new(&package);
        let at = subject_row(&missing_subject);
        missing_subject.declarations.remove(at);
        cases.push(("missing subject", missing_subject, model));
        let mut ambiguous_subject = TickRows::new(&package);
        let at = subject_row(&ambiguous_subject);
        let duplicate = ambiguous_subject.declarations[at].clone();
        ambiguous_subject.declarations.push(duplicate);
        cases.push(("ambiguous subject", ambiguous_subject, model));
        let mut union_subject = TickRows::new(&package);
        let at = subject_row(&union_subject);
        union_subject.declarations[at].exact_identity = SelectedExactIdentity::Union(key("U"));
        cases.push(("union subject", union_subject, model));
        for (name, parts, node) in &cases {
            let error = read(parts).expect_err(name);
            assert_eq!(
                error.code,
                SelectedMonitorTypeClosureErrorCode::Authority(LayoutIdentityUnavailable),
                "{name}: {error:?}"
            );
            assert_eq!(error.at.as_deref(), Some(*node), "{name}");
            assert_eq!(
                error.denied_locus, None,
                "{name}: a semantic refusal, not an allowance stop"
            );
        }
    }

    fn plan_for(package: &CheckedPackageV2) -> crate::CheckedMonitorPlanRef<'_> {
        package.monitor_plans().next().unwrap()
    }

    #[trace("TC-470", "FR-357-AC-1")]
    #[test]
    fn source_owned_monitor_closure_fixture_admits() {
        let package = admitted_monitor_for_closure();
        assert_eq!(package.monitor_plans().len(), 1);
    }

    fn admitted_monitor_with_variant(reach_variant: bool) -> CheckedPackageV2 {
        admitted_monitor_with_selected_model(reach_variant, false)
    }

    fn admitted_monitor_with_selected_model(
        reach_variant: bool,
        unrelated_model: bool,
    ) -> CheckedPackageV2 {
        let (mut wire, document) =
            monitor_plan_fixtures::model_fact_monitor_with_variant(reach_variant);
        if unrelated_model {
            fixture_support::select_model(&mut wire, "aaa/other");
            fixture_support::refresh_identity(&mut wire);
        }
        admit_wire(&wire, &document)
    }

    fn admit_wire(wire: &serde_json::Value, document: &serde_json::Value) -> CheckedPackageV2 {
        let evidence = fixture_support::evidence_with_document(wire, "test/families", document);
        let result = CheckedPackageV2::read(
            &fixture_support::canonical(wire),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        );
        let CheckedPackageV2ReadResult::Admitted(package) = result else {
            panic!("self-contained monitor admits: {result:?}")
        };
        *package
    }

    fn with_unemitted_record(document: &mut serde_json::Value) {
        let mut record = document["types"]
            .as_array()
            .unwrap()
            .iter()
            .find(|ty| ty["identity"] == "ix://test/families/Receipt")
            .unwrap()
            .clone();
        record["identity"] = serde_json::json!("ix://test/families/Unemitted");
        record["displayName"] = serde_json::json!("Unemitted");
        record["fields"] = serde_json::json!([]);
        document["types"].as_array_mut().unwrap().push(record);
    }

    fn admitted_document_change(change: impl FnOnce(&mut serde_json::Value)) -> CheckedPackageV2 {
        let (wire, mut document) = monitor_plan_fixtures::model_fact_monitor_with_variant(false);
        change(&mut document);
        admit_wire(&wire, &document)
    }

    fn read<'a>(
        package: &'a CheckedPackageV2,
        declarations: &'a [SelectedExactDeclarationRow],
        fields: &'a [SelectedExactFieldRow],
        units: &'a [SelectedSourceUnitRow],
        limit: u64,
    ) -> Result<ReachedModelRead, ReachedModelError> {
        read_measured(package, declarations, fields, units, limit).0
    }

    /// The reached read under a visit limit of `limit`, with the visits it
    /// admitted.
    fn read_measured<'a>(
        package: &'a CheckedPackageV2,
        declarations: &'a [SelectedExactDeclarationRow],
        fields: &'a [SelectedExactFieldRow],
        units: &'a [SelectedSourceUnitRow],
        limit: u64,
    ) -> (Result<ReachedModelRead, ReachedModelError>, u64) {
        let mut budget = NativeJoinBudget::new(limit, u64::MAX);
        let result = package
            .monitor_plans()
            .next()
            .unwrap()
            .read_reached_model_facts(
                ReachedProducerRows {
                    declarations,
                    fields,
                    tuples: &[],
                    source_units: units,
                    enum_declarations: &[],
                    enum_members: &[],
                    enum_shapes: &[],
                    model_unions: &[],
                },
                &mut budget,
            );
        (result, budget.visits())
    }

    fn key(name: &str) -> NodeKey {
        crate::exact_fixture::node_key("producer-stage", vec![PathSegment::Text(name.into())], 0)
            .unwrap()
    }

    fn selected_node(package: &CheckedPackageV2, original: &str) -> CheckedNodeId {
        package
            .resolved_graph()
            .nodes
            .iter()
            .find(|node| {
                matches!(&node.owner,
            Some(CheckedNodeOwner::Model {node: selected, ..}) if selected.as_ref() == original)
            })
            .expect("selected model node")
            .node_id
            .clone()
    }

    fn source_unit(package: &CheckedPackageV2, name: &str) -> SelectedSourceUnitRow {
        let node = package
            .resolved_graph()
            .nodes
            .iter()
            .find(|node| {
                node.semantic_form.as_ref() == "unit"
                    && node.declaration.as_ref().is_some_and(|declaration| {
                        declaration
                            .qualified_name
                            .last()
                            .is_some_and(|part| part.as_ref() == name)
                    })
            })
            .expect("source unit node");
        let CheckedNodeOwner::Source {
            authority,
            identity,
        } = node.owner.as_ref().unwrap()
        else {
            panic!("source owner")
        };
        SelectedSourceUnitRow::new(
            node.node_id.clone(),
            authority.clone(),
            identity.clone(),
            node.declaration.as_ref().unwrap().qualified_name.clone(),
            UnitId::Declared(key(name)),
        )
    }

    fn producer_rows(
        package: &CheckedPackageV2,
    ) -> (
        Vec<SelectedExactDeclarationRow>,
        Vec<SelectedExactFieldRow>,
        Vec<SelectedSourceUnitRow>,
    ) {
        let model = "test/families";
        let record_original = "ix://test/families/Receipt";
        let object_original = "ix://test/families/Account";
        let unit_original = "ix://test/families/unit/Foot";
        let derived_original = "ix://test/families/unit/Inch";
        let record = selected_node(package, record_original);
        let object = selected_node(package, object_original);
        let unit = selected_node(package, unit_original);
        let derived = selected_node(package, derived_original);
        let record_key = key("Receipt");
        let declarations = vec![
            SelectedExactDeclarationRow::new(
                record.clone(),
                model,
                SelectedExactDeclarationForm::RecordValueType,
                record_original,
                SelectedExactIdentity::Record(record_key.clone()),
            ),
            SelectedExactDeclarationRow::new(
                object.clone(),
                model,
                SelectedExactDeclarationForm::ObjectType,
                object_original,
                SelectedExactIdentity::Object(crate::exact_fixture::effective(
                    None,
                    crate::exact_fixture::original(model, object_original),
                )),
            ),
            SelectedExactDeclarationRow::new(
                unit,
                model,
                SelectedExactDeclarationForm::DeclaredUnit,
                unit_original,
                SelectedExactIdentity::DeclaredUnit(UnitId::Declared(key("Foot"))),
            ),
            SelectedExactDeclarationRow::new(
                derived,
                model,
                SelectedExactDeclarationForm::DeclaredUnit,
                derived_original,
                SelectedExactIdentity::DeclaredUnit(UnitId::Declared(key("Inch"))),
            ),
        ];
        let fields = std::iter::once((record.clone(), record_original, record_key, "amount"))
            .map(|(node, owner, key, name)| {
                SelectedExactFieldRow::new(
                    node,
                    model,
                    owner,
                    format!("{owner}/{name}"),
                    crate::exact_fixture::member(MemberOwner::Node(key), name).unwrap(),
                )
            })
            .collect();
        (
            declarations,
            fields,
            vec![
                source_unit(package, "Metre"),
                source_unit(package, "Second"),
            ],
        )
    }

    fn source_rows(
        package: &CheckedPackageV2,
    ) -> (
        Vec<crate::SelectedSourceRecordRow>,
        Vec<crate::SelectedSourceTupleRow>,
        Vec<crate::SelectedSourceUnionRow>,
        Vec<crate::SelectedSourceCollectionRow>,
    ) {
        use crate::{
            SelectedSourceCollectionRow, SelectedSourceRecordMemberRow, SelectedSourceRecordRow,
            SelectedSourceTupleRow, SelectedSourceUnionRow, SelectedTuplePositionRow,
            SelectedUnionMemberRow,
        };
        let source = &package.lock().sources[0];
        let mut records = Vec::new();
        let mut tuples = Vec::new();
        let mut unions = Vec::new();
        let mut collections = Vec::new();
        for node in &package.resolved_graph().nodes {
            let Some(CheckedTerm::Aggregate { members, .. }) = package.term(&node.node_id) else {
                continue;
            };
            let qualified = node
                .declaration
                .as_ref()
                .map(|declaration| declaration.qualified_name.clone());
            match (package.node_kind(&node.node_id), qualified) {
                (
                    Some(CheckedNodeKind::CompositeType(super::super::CompositeTypeForm::Record)),
                    Some(qualified_declaration),
                ) => {
                    let members = members
                        .iter()
                        .map(|term| {
                            let CheckedTerm::Binding { name, value, .. } = term else {
                                panic!("record field")
                            };
                            let (presence, target) = match value.as_ref() {
                                CheckedTerm::Reference { target } => {
                                    (Presence::Required, target.clone())
                                }
                                CheckedTerm::Aggregate { members, .. } => {
                                    let [CheckedTerm::Binding { value, .. }] = members.as_slice()
                                    else {
                                        panic!("optional field")
                                    };
                                    let CheckedTerm::Reference { target } = value.as_ref() else {
                                        panic!("optional target")
                                    };
                                    (Presence::Optional, target.clone())
                                }
                                _ => panic!("record field reference"),
                            };
                            SelectedSourceRecordMemberRow {
                                original_member_identity: name.to_string().into(),
                                admitted_name: name.to_string().into(),
                                presence,
                                type_node: Some(target),
                                value_type: Some(ValueType::Integer.into()),
                                member_type: None,
                                collections: Vec::new(),
                            }
                        })
                        .collect();
                    records.push(SelectedSourceRecordRow {
                        structural_node: node.node_id.clone(),
                        source_authority: source.authority.clone(),
                        source_identity: source.identity.clone(),
                        qualified_declaration,
                        record_key: key(&format!("fixture-record-{}", records.len())),
                        members,
                    });
                }
                (
                    Some(CheckedNodeKind::CompositeType(super::super::CompositeTypeForm::Tuple)),
                    Some(qualified_declaration),
                ) => {
                    let positions = members
                        .iter()
                        .enumerate()
                        .map(|(ordinal, term)| {
                            let CheckedTerm::Reference { target } = term else {
                                panic!("tuple position")
                            };
                            SelectedTuplePositionRow {
                                ordinal: ordinal as u64,
                                type_node: Some(target.clone()),
                                value_type: Some(ValueType::Integer.into()),
                                member_type: None,
                                collections: Vec::new(),
                            }
                        })
                        .collect();
                    tuples.push(SelectedSourceTupleRow {
                        structural_node: node.node_id.clone(),
                        source_authority: source.authority.clone(),
                        source_identity: source.identity.clone(),
                        qualified_declaration,
                        type_handle: key(&format!("fixture-tuple-{}", tuples.len())),
                        positions,
                    });
                }
                (
                    Some(CheckedNodeKind::CompositeType(super::super::CompositeTypeForm::Union)),
                    Some(qualified_declaration),
                ) => {
                    let settled = key("outcome-settled");
                    let members = members
                        .iter()
                        .map(|term| {
                            let CheckedTerm::Binding { name, value, .. } = term else {
                                panic!("union case")
                            };
                            let CheckedTerm::Aggregate { members, .. } = value.as_ref() else {
                                panic!("union payload")
                            };
                            let payload_nodes = members
                                .iter()
                                .map(|item| {
                                    let CheckedTerm::Reference { target } = item else {
                                        panic!("union payload type")
                                    };
                                    target.clone()
                                })
                                .collect::<Vec<_>>();
                            SelectedUnionMemberRow::new(
                                crate::exact_fixture::union_member(settled.clone(), name.as_ref())
                                    .unwrap(),
                                payload_nodes.clone(),
                                (0..payload_nodes.len())
                                    .map(|_| ValueType::Integer)
                                    .collect(),
                            )
                        })
                        .collect();
                    unions.push(SelectedSourceUnionRow::new(
                        node.node_id.clone(),
                        source.authority.clone(),
                        source.identity.clone(),
                        qualified_declaration,
                        key("outcome-handle"),
                        settled,
                        members,
                    ));
                }
                (
                    Some(CheckedNodeKind::CompositeType(super::super::CompositeTypeForm::Sequence)),
                    None,
                ) => {
                    let [CheckedTerm::Reference { target }] = members.as_slice() else {
                        continue;
                    };
                    collections.push(SelectedSourceCollectionRow {
                        structural_node: node.node_id.clone(),
                        base_node: node.node_id.clone(),
                        key_node: None,
                        element_node: target.clone(),
                        value_type: crate::exact_fixture::collection(CollectionType::new(
                            CollectionKind::Sequence,
                            ValueType::Integer,
                            None,
                        ))
                        .into(),
                    });
                }
                (
                    Some(CheckedNodeKind::CompositeType(super::super::CompositeTypeForm::Map)),
                    None,
                ) => {
                    let [CheckedTerm::Binding { value: key, .. }, CheckedTerm::Binding { value, .. }] =
                        members.as_slice()
                    else {
                        panic!("map operands");
                    };
                    let (
                        CheckedTerm::Reference { target: key },
                        CheckedTerm::Reference { target: value },
                    ) = (key.as_ref(), value.as_ref())
                    else {
                        panic!("map reference operands");
                    };
                    collections.push(SelectedSourceCollectionRow {
                        structural_node: node.node_id.clone(),
                        base_node: node.node_id.clone(),
                        key_node: Some(key.clone()),
                        element_node: value.clone(),
                        value_type: crate::exact_fixture::map(
                            filament_exact::MapType::new(
                                filament_exact::ValueType::String,
                                ValueType::Integer,
                                None,
                            )
                            .expect("a string map key is a leaf"),
                        )
                        .into(),
                    });
                }
                _ => {}
            }
        }
        for row in &mut collections {
            let element = &row.element_node;
            let value = records
                .iter()
                .find(|record| &record.structural_node == element)
                .map(|record| ValueType::Composite(record.record_key.clone()))
                .or_else(|| {
                    tuples
                        .iter()
                        .find(|tuple| &tuple.structural_node == element)
                        .map(|tuple| ValueType::Composite(tuple.type_handle.clone()))
                })
                .or_else(|| {
                    unions
                        .iter()
                        .find(|union| &union.structural_node == element)
                        .map(|union| ValueType::Composite(union.type_handle.clone()))
                })
                .unwrap_or_else(|| {
                    if package.node_kind(element)
                        == Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean))
                    {
                        ValueType::Boolean
                    } else {
                        ValueType::Integer
                    }
                });
            row.value_type = if row.key_node.is_some() {
                crate::exact_fixture::map(
                    filament_exact::MapType::new(filament_exact::ValueType::String, value, None)
                        .expect("a string map key is a leaf"),
                )
            } else {
                crate::exact_fixture::collection(CollectionType::new(
                    CollectionKind::Sequence,
                    value,
                    None,
                ))
            }
            .into();
        }
        for record in &mut records {
            for member in &mut record.members {
                if let Some(map) = collections.iter().find(|row| {
                    row.key_node.is_some()
                        && member.type_node.as_ref() == Some(&row.structural_node)
                }) {
                    member.value_type = Some(map.value_type.clone());
                }
            }
        }
        (records, tuples, unions, collections)
    }

    #[trace("TC-470", "FR-357-AC-1", "FR-357-AC-3")]
    #[test]
    fn selected_monitor_closure_reuses_one_context_for_reached_model_facts() {
        let package = admitted_monitor_for_closure();
        let authority = test_authority(&package);
        let equality_apps = equality_rows(&package);
        let (declarations, fields, source_units) = producer_rows(&package);
        let (source_records, source_tuples, source_unions, source_collections) =
            source_rows(&package);
        let rows = super::super::selected_type_closure::SelectedMonitorClosureRows {
            declarations: &declarations,
            fields: &fields,
            model_tuples: &[],
            source_units: &source_units,
            model_enum_declarations: &[],
            model_enum_members: &[],
            model_enum_shapes: &[],
            model_unions: &[],
            source_records: &source_records,
            source_tuples: &source_tuples,
            source_unions: &source_unions,
            source_enums: &[],
            source_collections: &source_collections,
            equality_applications: &equality_apps,
            equality_facts: &[],
            authority: &authority,
        };
        let plan = package.monitor_plans().next().unwrap();
        let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let closure = plan
            .project_selected_type_closure(rows, &mut budget)
            .unwrap();
        assert_eq!(closure.model_types().records().len(), 1);
        assert_eq!(closure.model_types().objects().len(), 1);
        assert_eq!(closure.plan().state(), plan.state());
        assert_eq!(closure.plan().init().node_id(), plan.init().node_id());
        assert_eq!(closure.plan().on_event().body(), plan.on_event().body());
        assert_eq!(
            closure.plan().on_watermark().result_type(),
            plan.on_watermark().result_type()
        );
        assert_eq!(closure.plan().on_gap().parameter_types().len(), 2);
        assert!(!closure.clocks().is_empty());
        assert_eq!(closure.clocks()[0].clause(), plan.clause());
        assert_eq!(closure.equalities().len(), 1);
        let equality = &closure.equalities()[0];
        assert_eq!(equality.id.application, equality_apps[0].application);
        assert_eq!(equality.id.occurrence, equality_apps[0].occurrence);
        assert_eq!(equality.decision.application(), &equality_apps[0].node_key);
        assert_eq!(equality.decision.operator(), EqualityOperator::Equal);
        assert_eq!(equality.decision.schedule(), EqualitySchedule::Plan);
        assert_eq!(equality.decision.left().source(), &ValueType::Boolean);
        assert_eq!(equality.decision.right().source(), &ValueType::Boolean);
        let union = closure
            .identities()
            .source_union_rows()
            .next()
            .expect("reached union");
        assert_eq!(union.members, source_unions[0].members);
        assert_eq!(union.type_handle, source_unions[0].type_handle);
        let projected_union = closure
            .exact_types()
            .iter()
            .find(|projection| projection.type_node() == &union.structural_node)
            .expect("reached union Exact type");
        assert_eq!(
            projected_union.value_type(),
            &ValueType::Composite(union.type_handle.clone())
        );
        let record = closure
            .identities()
            .source_record_rows()
            .find(|row| {
                row.qualified_declaration
                    .last()
                    .is_some_and(|name| name.as_ref() == "Result")
            })
            .expect("reached result record");
        assert_eq!(record.members.len(), 2);
        assert_eq!(record.members[0].admitted_name.as_ref(), "instance");
        assert_eq!(record.members[1].admitted_name.as_ref(), "outcome");
        assert_eq!(
            record.members[1].value_type.as_deref(),
            Some(&ValueType::Integer)
        );
        let used = budget.visits();
        let retained = budget.storage().live();
        assert!(retained > 0, "the closure holds live storage");
        let mut model_budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
        plan.read_reached_model_facts(
            ReachedProducerRows {
                declarations: &declarations,
                fields: &fields,
                tuples: &[],
                source_units: &source_units,
                enum_declarations: &[],
                enum_members: &[],
                enum_shapes: &[],
                model_unions: &[],
            },
            &mut model_budget,
        )
        .expect("individually affordable reached read");
        let mut source_budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
        SelectedExactIdentities::empty()
            .with_source_record_rows(&package, source_records.clone(), &mut source_budget)
            .expect("individually affordable source join");
        let mut equality_budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let native_equality = package
            .admitted_equality(
                &equality_apps[0].application,
                &equality_apps[0].occurrence,
                &equality_apps,
                &[],
                &source_units,
                &mut equality_budget,
            )
            .expect("individually affordable equality read");
        assert_eq!(native_equality, equality.decision);
        let combined_short = model_budget
            .visits()
            .max(source_budget.visits())
            .max(equality_budget.visits());
        assert!(combined_short < used);
        let mut combined_budget = NativeJoinBudget::new(combined_short, u64::MAX);
        let error = plan
            .project_selected_type_closure(rows, &mut combined_budget)
            .expect_err("the shared visit limit refuses");
        assert!(is_visit_limit(error.code), "{error:?}");
        let mut exact = NativeJoinBudget::new(used, u64::MAX);
        assert_eq!(
            plan.project_selected_type_closure(rows, &mut exact)
                .unwrap()
                .exact_types()
                .len(),
            closure.exact_types().len()
        );
        let mut short = NativeJoinBudget::new(used - 1, u64::MAX);
        let error = plan
            .project_selected_type_closure(rows, &mut short)
            .expect_err("visit refusal");
        assert!(is_visit_limit(error.code), "{error:?}");
        assert!(short.denial_locus().is_some());
        assert!(short.visits() <= short.visit_limit());
        let mut short_storage = NativeJoinBudget::new(u64::MAX, retained - 1);
        let error = plan
            .project_selected_type_closure(rows, &mut short_storage)
            .expect_err("storage refusal");
        assert!(is_workspace_limit(&error), "{error:?}");
        drop(error);
        assert_eq!(short_storage.storage().live(), 0);
        let mut zero_storage = NativeJoinBudget::new(u64::MAX, 0);
        let compact = plan
            .project_selected_type_closure(rows, &mut zero_storage)
            .expect_err("zero storage refusal");
        assert!(is_workspace_limit(&compact), "{compact:?}");
        assert_eq!(compact.at, None);
        let cloned = package.clone();
        let mut cloned_budget = NativeJoinBudget::new(used, u64::MAX);
        let cloned_closure = cloned
            .monitor_plans()
            .next()
            .unwrap()
            .project_selected_type_closure(rows, &mut cloned_budget)
            .unwrap();
        assert_eq!(cloned_budget.visits(), used);
        assert_eq!(cloned_closure.model_types(), closure.model_types());
        assert_eq!(cloned_closure.identities(), closure.identities());
        assert_eq!(cloned_closure.exact_types(), closure.exact_types());
        assert_eq!(cloned_closure.equalities(), closure.equalities());
        drop((closure, cloned_closure));
        assert_eq!(
            budget.storage().live(),
            0,
            "dropping the closure releases its storage"
        );
    }

    #[trace("TC-470", "FR-357-AC-3")]
    #[test]
    fn selected_monitor_closure_precharges_variable_equality_key_and_location() {
        use super::super::selected_type_closure::SelectedMonitorClosureRows;

        let package = admitted_monitor_for_closure();
        let authority = test_authority(&package);
        let applications = equality_rows(&package);
        let (declarations, fields, source_units) = producer_rows(&package);
        let (source_records, source_tuples, source_unions, source_collections) =
            source_rows(&package);
        let plan = package.monitor_plans().next().unwrap();
        let read = |apps: &[crate::SelectedEqualityApplicationRow],
                    budget: &mut NativeJoinBudget| {
            plan.project_selected_type_closure(
                SelectedMonitorClosureRows {
                    declarations: &declarations,
                    fields: &fields,
                    model_tuples: &[],
                    source_units: &source_units,
                    model_enum_declarations: &[],
                    model_enum_members: &[],
                    model_enum_shapes: &[],
                    model_unions: &[],
                    source_records: &source_records,
                    source_tuples: &source_tuples,
                    source_unions: &source_unions,
                    source_enums: &[],
                    source_collections: &source_collections,
                    equality_applications: apps,
                    equality_facts: &[],
                    authority: &authority,
                },
                budget,
            )
            .map(|closure| closure.into_equalities())
        };
        let mut short_budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let short = read(&applications, &mut short_budget).expect("short key closure");
        let short_retained = short_budget.storage().live();
        let width = usize::try_from(short_retained).unwrap() + 1024;
        let long_key = crate::exact_fixture::node_key(
            package.name(),
            vec![PathSegment::Text("x".repeat(width))],
            0,
        )
        .unwrap();
        let mut long_applications = applications.clone();
        long_applications[0].node_key = long_key.clone();
        long_applications[0].location = crate::exact_fixture::location(
            long_key.clone(),
            crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
        );
        let mut ample = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let closure = read(&long_applications, &mut ample).expect("long key closure");
        let needed = ample.visits();
        assert_eq!(closure[0].decision.application(), &long_key);
        // The decision shares the caller's key rather than copying it, so the
        // key's width holds no reader storage.
        assert_eq!(ample.storage().live(), short_retained);
        drop(short);
        assert_eq!(short_budget.storage().live(), 0);
        let mut exact = NativeJoinBudget::new(needed, u64::MAX);
        assert_eq!(read(&long_applications, &mut exact).unwrap(), closure);
        let mut one_fewer = NativeJoinBudget::new(needed - 1, u64::MAX);
        let refusal = read(&long_applications, &mut one_fewer).expect_err("one visit fewer");
        assert!(is_visit_limit(refusal.code), "{refusal:?}");

        // The long key's read needs exactly the short key's live peak.
        let peak = |apps: &[crate::SelectedEqualityApplicationRow]| {
            least_storage_bound(|bound| {
                read(apps, &mut NativeJoinBudget::new(u64::MAX, bound)).is_ok()
            })
        };
        let needed_storage = peak(&applications);
        assert_eq!(peak(&long_applications), needed_storage);
        let mut probe = NativeJoinBudget::new(u64::MAX, needed_storage - 1);
        let refusal =
            read(&long_applications, &mut probe).expect_err("one byte below the live need");
        assert!(is_workspace_limit(&refusal), "{refusal:?}");
        assert_eq!(refusal.at, None);
        drop(refusal);
        assert_eq!(probe.storage().live(), 0, "a stopped read holds nothing");

        // The key's text is admitted against the value bound before the
        // selected row is copied.
        let mut limits = *crate::exact_fixture::bounds().limits();
        limits.text_input_bytes = u64::try_from(width).unwrap() - 1;
        let bounds = filament_exact::Bounds::new(limits, filament_exact::Cancel::new());
        let owner =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let mut narrow = NativeJoinBudget::new(u64::MAX, u64::MAX).with_execution(&bounds, &owner);
        let refusal =
            read(&long_applications, &mut narrow).expect_err("key text exceeds the value bound");
        assert_eq!(refusal.code, SelectedMonitorTypeClosureErrorCode::Stopped);
        assert!(matches!(
            refusal.stop,
            Some(Stop::ValueLimit {
                limit: filament_exact::LimitKind::TextInputBytes,
                ..
            })
        ));
        assert_eq!(refusal.at, None);
        drop(refusal);
        assert_eq!(owner.live(), 0);
    }

    #[trace("TC-470", "FR-357-AC-2", "FR-357-AC-3")]
    #[test]
    fn selected_monitor_closure_refuses_reached_rows_and_ignores_unreached_rows() {
        use super::super::selected_type_closure::{
            SelectedMonitorClosureRows, SelectedMonitorTypeClosureErrorCode as Code,
        };
        let package = admitted_monitor_for_closure();
        let authority = test_authority(&package);
        let equality_apps = equality_rows(&package);
        let (declarations, fields, source_units) = producer_rows(&package);
        let (source_records, source_tuples, source_unions, source_collections) =
            source_rows(&package);
        let plan = package.monitor_plans().next().unwrap();
        let read = |records: &[crate::SelectedSourceRecordRow]| {
            let rows = SelectedMonitorClosureRows {
                declarations: &declarations,
                fields: &fields,
                model_tuples: &[],
                source_units: &source_units,
                model_enum_declarations: &[],
                model_enum_members: &[],
                model_enum_shapes: &[],
                model_unions: &[],
                source_records: records,
                source_tuples: &source_tuples,
                source_unions: &source_unions,
                source_enums: &[],
                source_collections: &source_collections,
                equality_applications: &equality_apps,
                equality_facts: &[],
                authority: &authority,
            };
            let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
            plan.project_selected_type_closure(rows, &mut budget)
                .map(|closure| (budget.visits(), closure.identities().clone()))
        };
        let (baseline_work, baseline) = read(&source_records).expect("complete fixture");
        let read_equalities = |applications: &[crate::SelectedEqualityApplicationRow]| {
            let rows = SelectedMonitorClosureRows {
                declarations: &declarations,
                fields: &fields,
                model_tuples: &[],
                source_units: &source_units,
                model_enum_declarations: &[],
                model_enum_members: &[],
                model_enum_shapes: &[],
                model_unions: &[],
                source_records: &source_records,
                source_tuples: &source_tuples,
                source_unions: &source_unions,
                source_enums: &[],
                source_collections: &source_collections,
                equality_applications: applications,
                equality_facts: &[],
                authority: &authority,
            };
            let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
            plan.project_selected_type_closure(rows, &mut budget)
                .map(|closure| (budget.visits(), closure.into_equalities()))
        };
        let (equality_work, equality_values) =
            read_equalities(&equality_apps).expect("reached equality");
        assert_eq!(equality_values.len(), 1);
        let missing_equality = read_equalities(&[]).expect_err("reached equality requires row");
        assert_eq!(
            missing_equality.code,
            Code::Equality(crate::AdmittedEqualityReadErrorCode::UnavailableEqualityWitness)
        );
        assert_eq!(
            missing_equality.at.as_deref(),
            Some(&equality_apps[0].application)
        );
        assert_eq!(
            missing_equality.occurrence,
            Some(equality_apps[0].occurrence.clone())
        );
        let mut stale_equality = equality_apps.clone();
        stale_equality[0].node_key = crate::exact_fixture::node_key(
            package.name(),
            vec![PathSegment::Text("stale-equality".into())],
            0,
        )
        .unwrap();
        let stale_error = read_equalities(&stale_equality).expect_err("stale equality row");
        assert_eq!(
            stale_error.code,
            Code::Equality(crate::AdmittedEqualityReadErrorCode::MismatchedEqualityWitness)
        );
        let mut with_unreached_equality = equality_apps.clone();
        let mut irrelevant_equality = equality_apps[0].clone();
        irrelevant_equality.application.package = "foreign/package".into();
        with_unreached_equality.push(irrelevant_equality);
        let (extra_work, same_equalities) = read_equalities(&with_unreached_equality)
            .expect("unreached unsupported equality row ignored");
        assert_eq!(same_equalities, equality_values);
        assert!(extra_work > equality_work);
        let mut missing = source_records.clone();
        missing.retain(|row| {
            row.qualified_declaration
                .last()
                .is_none_or(|name| name.as_ref() != "Result")
        });
        let error = read(&missing).expect_err("reached record requires row");
        assert_eq!(
            error.code,
            Code::Exact(ExactTypeProjectionErrorCode::UnavailableIdentityWitness)
        );
        assert!(error.at.is_some());
        let missing_rows = SelectedMonitorClosureRows {
            declarations: &declarations,
            fields: &fields,
            model_tuples: &[],
            source_units: &source_units,
            model_enum_declarations: &[],
            model_enum_members: &[],
            model_enum_shapes: &[],
            model_unions: &[],
            source_records: &missing,
            source_tuples: &source_tuples,
            source_unions: &source_unions,
            source_enums: &[],
            source_collections: &source_collections,
            equality_applications: &equality_apps,
            equality_facts: &[],
            authority: &authority,
        };
        let mut diagnostic_budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let semantic = plan
            .project_selected_type_closure(missing_rows, &mut diagnostic_budget)
            .expect_err("complete diagnostic");
        assert_eq!(
            semantic.code,
            Code::Exact(ExactTypeProjectionErrorCode::UnavailableIdentityWitness)
        );
        // The least storage bound that yields the typed refusal; one byte
        // below it the read stops with the workspace limit instead.
        let needed = least_storage_bound(|bound| {
            let mut budget = NativeJoinBudget::new(u64::MAX, bound);
            match plan.project_selected_type_closure(missing_rows, &mut budget) {
                Err(error) if error.code == Code::Stopped => false,
                Err(error) => {
                    assert_eq!(error.code, semantic.code, "bound {bound}");
                    true
                }
                Ok(_) => panic!("bound {bound}: the missing row admitted"),
            }
        });
        assert!(needed > 0);
        let mut short_diagnostic = NativeJoinBudget::new(u64::MAX, needed - 1);
        let compact = plan
            .project_selected_type_closure(missing_rows, &mut short_diagnostic)
            .expect_err("diagnostic storage refusal");
        assert!(is_workspace_limit(&compact), "{compact:?}");
        assert_eq!(compact.at, None);
        drop(compact);
        assert_eq!(short_diagnostic.storage().live(), 0);
        let mut foreign = source_records.clone();
        foreign[0].source_identity = "other/source".into();
        let error = read(&foreign).expect_err("foreign selected source refuses");
        assert_eq!(
            error.code,
            Code::Exact(ExactTypeProjectionErrorCode::MismatchedIdentityWitness)
        );
        assert_eq!(error.at.as_deref(), Some(&foreign[0].structural_node));
        let mut stale = source_records.clone();
        stale[0].members[0].type_node = Some(plan.state().clone());
        let error = read(&stale).expect_err("stale member type refuses");
        assert_eq!(
            error.code,
            Code::Exact(ExactTypeProjectionErrorCode::MismatchedIdentityWitness)
        );
        let mut with_unreached = source_records.clone();
        let mut irrelevant = source_records[0].clone();
        irrelevant.structural_node = CheckedNodeId {
            package: "foreign/package".into(),
            path: vec![crate::CheckedNodePathSegment::Name("unsupported".into())],
            ordinal: 0,
        };
        irrelevant.source_identity = "unsupported/source".into();
        with_unreached.push(irrelevant);
        let (work, selected) = read(&with_unreached).expect("unreached row ignored");
        assert_eq!(selected, baseline);
        assert!(
            work > baseline_work,
            "unreached row lookup still charges inspection"
        );
        let unrepresentable = admitted_monitor_for_closure_with_status("text");
        let unrepresentable_authority = test_authority(&unrepresentable);
        let unrepresentable_equalities = equality_rows(&unrepresentable);
        let (unrepresentable_declarations, unrepresentable_fields, unrepresentable_units) =
            producer_rows(&unrepresentable);
        let (
            unrepresentable_records,
            unrepresentable_tuples,
            unrepresentable_unions,
            unrepresentable_collections,
        ) = source_rows(&unrepresentable);
        let error = unrepresentable
            .monitor_plans()
            .next()
            .unwrap()
            .project_selected_type_closure(
                SelectedMonitorClosureRows {
                    declarations: &unrepresentable_declarations,
                    fields: &unrepresentable_fields,
                    model_tuples: &[],
                    source_units: &unrepresentable_units,
                    model_enum_declarations: &[],
                    model_enum_members: &[],
                    model_enum_shapes: &[],
                    model_unions: &[],
                    source_records: &unrepresentable_records,
                    source_tuples: &unrepresentable_tuples,
                    source_unions: &unrepresentable_unions,
                    source_enums: &[],
                    source_collections: &unrepresentable_collections,
                    equality_applications: &unrepresentable_equalities,
                    equality_facts: &[],
                    authority: &unrepresentable_authority,
                },
                &mut NativeJoinBudget::new(u64::MAX, u64::MAX),
            )
            .expect_err("unrepresentable reached type");
        assert_eq!(
            error.code,
            Code::Exact(ExactTypeProjectionErrorCode::UnsupportedExactType),
            "first native locus: {:?}",
            error.at
        );
    }

    #[test]
    fn selected_monitor_closure_bounded_distinguishes_refusal_from_stop() {
        use super::super::selected_type_closure::SelectedMonitorClosureRows;
        let package = admitted_monitor_for_closure();
        let authority = test_authority(&package);
        let equality_apps = equality_rows(&package);
        let (declarations, fields, source_units) = producer_rows(&package);
        let (source_records, source_tuples, source_unions, source_collections) =
            source_rows(&package);
        let plan = package.monitor_plans().next().unwrap();
        let full_rows = SelectedMonitorClosureRows {
            declarations: &declarations,
            fields: &fields,
            model_tuples: &[],
            source_units: &source_units,
            model_enum_declarations: &[],
            model_enum_members: &[],
            model_enum_shapes: &[],
            model_unions: &[],
            source_records: &source_records,
            source_tuples: &source_tuples,
            source_unions: &source_unions,
            source_enums: &[],
            source_collections: &source_collections,
            equality_applications: &equality_apps,
            equality_facts: &[],
            authority: &authority,
        };
        let missing_rows = SelectedMonitorClosureRows {
            declarations: &declarations,
            fields: &fields,
            model_tuples: &[],
            source_units: &source_units,
            model_enum_declarations: &[],
            model_enum_members: &[],
            model_enum_shapes: &[],
            model_unions: &[],
            source_records: &[],
            source_tuples: &source_tuples,
            source_unions: &source_unions,
            source_enums: &[],
            source_collections: &source_collections,
            equality_applications: &equality_apps,
            equality_facts: &[],
            authority: &authority,
        };
        let storage = crate::exact_fixture::storage();
        let cancelled = crate::exact_fixture::bounds();
        cancelled
            .cancel()
            .cancel(filament_exact::CancelCause::Requested);
        assert!(matches!(
            plan.project_selected_type_closure_bounded(full_rows, &cancelled, &storage,),
            Err(crate::SelectedMonitorTypeClosureBoundedError::Stopped(
                filament_exact::Stop::Cancelled {
                    cause: filament_exact::CancelCause::Requested
                }
            ))
        ));
        assert!(matches!(
            plan.project_selected_type_closure_bounded(
                missing_rows,
                &crate::exact_fixture::bounds(),
                &storage,
            ),
            Err(crate::SelectedMonitorTypeClosureBoundedError::Refused(_))
        ));
    }

    /// Trace: FR-357, FR-357-AC-13. The admitted root reaches exactly the
    /// record, object and unit facts asserted below.
    #[trace("TC-469", "FR-357", "FR-357-AC-13", "FR-357-AC-14")]
    #[test]
    fn self_contained_model_fact_monitor_admits() {
        let package = admitted_monitor();
        assert_eq!(package.monitor_plans().len(), 1);
        let (declarations, fields, source_units) = producer_rows(&package);
        let (result, needed) =
            read_measured(&package, &declarations, &fields, &source_units, u64::MAX);
        let result = result.expect("reached model read");
        assert_eq!(result.types.records().len(), 1);
        assert_eq!(
            result.types.records()[0].original_identity(),
            "ix://test/families/Receipt"
        );
        assert_eq!(result.types.records()[0].view().fields().len(), 1);
        assert_eq!(result.types.objects().len(), 1);
        assert_eq!(
            result.types.objects()[0].original_identity(),
            "ix://test/families/Account"
        );
        assert_eq!(result.types.objects()[0].fields().len(), 2);
        assert_eq!(result.types.model_units().len(), 2);
        assert_eq!(
            result.types.model_units()[0].original_identity.as_ref(),
            "ix://test/families/unit/Foot"
        );
        // The reached Metre and, since the plan's tick unit seeds the read
        // (FR-357-AC-18), the source tick unit Second.
        assert_eq!(result.types.units().len(), 2);
        let names: Vec<_> = result
            .types
            .units()
            .iter()
            .map(|unit| unit.qualified_declaration.last().unwrap().as_ref())
            .collect();
        assert!(
            names.contains(&"Metre") && names.contains(&"Second"),
            "{names:?}"
        );
        assert_eq!(result.types.objects()[0].operations().len(), 2);
        assert_eq!(result.types.objects()[0].operations()[0].name(), "deposit");
        assert_eq!(
            result.types.objects()[0].operations()[0].parameters().len(),
            1
        );
        assert_eq!(
            result.types.objects()[0].operations()[0].parameters()[0].name(),
            "delta"
        );
        assert!(result.types.objects()[0].operations()[0].result().is_some());
        assert_eq!(result.types.objects()[0].operations()[1].name(), "withdraw");
        assert_eq!(
            result.types.model_units()[0].unit_id,
            UnitId::Declared(key("Foot"))
        );
        assert_eq!(result.types.model_units()[0].scale.numerator.as_ref(), "1");
        assert_eq!(
            result.types.model_units()[0].scale.denominator.as_ref(),
            "1"
        );
        assert_eq!(
            result.types.model_units()[1].original_identity.as_ref(),
            "ix://test/families/unit/Inch"
        );
        assert_eq!(
            result.types.model_units()[1].unit_id,
            UnitId::Declared(key("Inch"))
        );
        assert_eq!(result.types.model_units()[1].scale.numerator.as_ref(), "1");
        assert_eq!(
            result.types.model_units()[1].scale.denominator.as_ref(),
            "12"
        );
        assert_eq!(
            result.types.model_units()[1].target_node.as_ref(),
            Some(&result.types.model_units()[0].structural_node)
        );
        let metre = result
            .types
            .units()
            .iter()
            .find(|unit| unit.qualified_declaration.last().unwrap().as_ref() == "Metre")
            .expect("reached Metre");
        assert_eq!(metre.unit_id, UnitId::Declared(key("Metre")));
        assert!(matches!(
            package.node(&metre.structural_node).unwrap().owner,
            Some(CheckedNodeOwner::Source { .. })
        ));
        assert!(matches!(
            package
                .node(&result.types.model_units()[0].structural_node)
                .unwrap()
                .owner,
            Some(CheckedNodeOwner::Model { .. })
        ));
        assert_eq!(metre.scale.numerator.as_ref(), "1");
        assert_eq!(metre.offset.numerator.as_ref(), "0");
        assert_eq!(result.types.model_units()[0].offset.numerator.as_ref(), "0");
        assert!(result.enums.is_empty());
        let mut with_unrelated = declarations.clone();
        with_unrelated.push(SelectedExactDeclarationRow::new(
            selected_node(&package, "ix://test/families/Flow"),
            "test/families",
            SelectedExactDeclarationForm::ObjectType,
            "ix://test/families/Flow",
            SelectedExactIdentity::Object(crate::exact_fixture::effective(
                None,
                crate::exact_fixture::original("test/families", "ix://test/families/Flow"),
            )),
        ));
        let (unrelated, unrelated_visits) =
            read_measured(&package, &with_unrelated, &fields, &source_units, u64::MAX);
        let unrelated = unrelated.expect("unreached selected declaration is not projected");
        assert_eq!(unrelated.types.records(), result.types.records());
        assert_eq!(unrelated.types.objects(), result.types.objects());
        assert!(unrelated_visits > needed);
        assert_eq!(
            read(&package, &declarations, &fields, &source_units, needed)
                .unwrap()
                .types,
            result.types
        );
        match read(&package, &declarations, &fields, &source_units, needed - 1) {
            Err(ReachedModelError::Native(_))
            | Err(ReachedModelError::Walk(RuntimeWalkError::Native(_))) => {}
            Err(ReachedModelError::Exact { error, .. }) => assert_eq!(
                error.code,
                crate::ExactTypeProjectionErrorCode::ExhaustedWork
            ),
            Err(ReachedModelError::Types(error)) => assert_eq!(
                error.code,
                crate::ExactTypeProjectionErrorCode::ExhaustedWork
            ),
            other => panic!("one below shared visit limit refuses: {other:?}"),
        }
        let cloned = package.clone();
        assert_eq!(
            read(&cloned, &declarations, &fields, &source_units, needed)
                .unwrap()
                .types,
            result.types
        );
    }

    #[ix_trace_rs::trace("TC-469", "FR-357-AC-14")]
    #[test]
    fn unrelated_selected_model_does_not_change_reached_work() {
        let baseline = admitted_monitor();
        let with_unrelated = admitted_monitor_with_selected_model(false, true);
        let (declarations, fields, units) = producer_rows(&baseline);
        let (expected, needed) = read_measured(&baseline, &declarations, &fields, &units, u64::MAX);
        let expected = expected.expect("baseline reached facts");
        let (actual, visits) =
            read_measured(&with_unrelated, &declarations, &fields, &units, needed);
        let actual = actual.expect("unrelated selected model uses the same visits");
        assert_eq!(visits, needed);
        assert_eq!(actual.types, expected.types);
    }

    #[ix_trace_rs::trace("TC-469", "FR-357-AC-14")]
    #[test]
    fn reached_rows_refuse_missing_foreign_and_duplicate_claims() {
        let package = admitted_monitor();
        let (declarations, fields, units) = producer_rows(&package);
        let reached_record = selected_node(&package, "ix://test/families/Receipt");
        let reached_unit = selected_node(&package, "ix://test/families/unit/Foot");
        let missing_field = read(&package, &declarations, &[], &units, u64::MAX).unwrap_err();
        assert!(
            matches!(missing_field,ReachedModelError::Types(ref error)
            if error.code == crate::ExactTypeProjectionErrorCode::UnavailableIdentityWitness && error.at.as_deref() == Some(&reached_record)),
            "{missing_field:?}"
        );
        let without_model_unit = declarations[..2].to_vec();
        let missing_unit =
            read(&package, &without_model_unit, &fields, &units, u64::MAX).unwrap_err();
        assert!(
            matches!(missing_unit,ReachedModelError::Types(ref error)
            if error.code == crate::ExactTypeProjectionErrorCode::UnavailableIdentityWitness && error.at.as_deref() == Some(&reached_unit)),
            "{missing_unit:?}"
        );
        let mut foreign_units = units.clone();
        foreign_units[0].source_authority = "foreign".into();
        let foreign = read(&package, &declarations, &fields, &foreign_units, u64::MAX).unwrap_err();
        assert!(
            matches!(foreign,ReachedModelError::Types(ref error)
            if error.code == crate::ExactTypeProjectionErrorCode::MismatchedIdentityWitness),
            "{foreign:?}"
        );
        let mut duplicate = declarations.clone();
        duplicate.push(declarations[0].clone());
        let duplicate_error = read(&package, &duplicate, &fields, &units, u64::MAX).unwrap_err();
        assert!(
            matches!(duplicate_error,ReachedModelError::Exact {ref error,..}
            if error.code == crate::ExactTypeProjectionErrorCode::ConflictingIdentityWitness),
            "{duplicate_error:?}"
        );
    }

    #[ix_trace_rs::trace("TC-469", "FR-357-AC-14")]
    #[test]
    fn changed_owner_original_and_stale_reached_rows_refuse() {
        use crate::ExactTypeProjectionErrorCode as Code;
        let package = admitted_monitor();
        let (declarations, fields, units) = producer_rows(&package);
        let record = selected_node(&package, "ix://test/families/Receipt");

        let mut changed_owner = declarations.clone();
        changed_owner[0].selected_document = "aaa/other".into();
        let owner_error = read(&package, &changed_owner, &fields, &units, u64::MAX).unwrap_err();
        assert!(
            matches!(owner_error,ReachedModelError::Exact {ref error,..}
            if error.code == Code::MismatchedIdentityWitness && error.at.as_deref() == Some(&record)),
            "{owner_error:?}"
        );

        let mut changed_original = declarations.clone();
        changed_original[0].original_identity = "ix://test/families/Other".into();
        let original_error =
            read(&package, &changed_original, &fields, &units, u64::MAX).unwrap_err();
        assert!(
            matches!(original_error,ReachedModelError::Exact {ref error,..}
            if error.code == Code::MismatchedIdentityWitness && error.at.as_deref() == Some(&record)),
            "{original_error:?}"
        );

        let mut stale_fields = fields.clone();
        stale_fields[0].record_node.package = "foreign".into();
        let stale_field_node = stale_fields[0].record_node.clone();
        let field_error =
            read(&package, &declarations, &stale_fields, &units, u64::MAX).unwrap_err();
        assert!(
            matches!(field_error,ReachedModelError::Exact {ref error,..}
            if error.code == Code::ForeignNode && error.at.as_deref() == Some(&stale_field_node)),
            "{field_error:?}"
        );

        let mut stale_model_units = declarations.clone();
        stale_model_units[2].structural_node.package = "foreign".into();
        let stale_model_node = stale_model_units[2].structural_node.clone();
        let model_error =
            read(&package, &stale_model_units, &fields, &units, u64::MAX).unwrap_err();
        assert!(
            matches!(model_error,ReachedModelError::Exact {ref error,..}
            if error.code == Code::ForeignNode && error.at.as_deref() == Some(&stale_model_node)),
            "{model_error:?}"
        );

        let mut stale_source_units = units.clone();
        stale_source_units[0].structural_node.package = "foreign".into();
        let stale_source_node = stale_source_units[0].structural_node.clone();
        let source_error = read(
            &package,
            &declarations,
            &fields,
            &stale_source_units,
            u64::MAX,
        )
        .unwrap_err();
        assert!(
            matches!(source_error,ReachedModelError::Types(ref error)
            if error.code == Code::ForeignNode && error.at.as_deref() == Some(&stale_source_node)),
            "{source_error:?}"
        );
    }

    #[ix_trace_rs::trace("TC-469", "FR-357-AC-14")]
    #[test]
    fn reached_field_operation_ancestry_and_unit_dependencies_refuse_when_unemitted() {
        use crate::ExactTypeProjectionErrorCode as Code;
        let missing_record = || -> CheckedNodeId {
            serde_json::from_value(fixture_support::structural_id(
                "test/families",
                vec![
                    serde_json::json!("model"),
                    serde_json::json!("record_value_type"),
                    serde_json::json!("ix://test/families/Unemitted"),
                ],
                0,
            ))
            .unwrap()
        };
        let field_package = admitted_document_change(|document| {
            with_unemitted_record(document);
            let receipt = document["types"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|ty| ty["identity"] == "ix://test/families/Receipt")
                .unwrap();
            receipt["fields"][0]["typeRef"] = serde_json::json!("ix://test/families/Unemitted");
        });
        let (decl, fields, units) = producer_rows(&field_package);
        let field_error = read(&field_package, &decl, &fields, &units, u64::MAX).unwrap_err();
        assert!(
            matches!(field_error,ReachedModelError::UnresolvedDependency {ref at,..}
            if **at == missing_record()),
            "{field_error:?}"
        );

        let operation_package = admitted_document_change(|document| {
            with_unemitted_record(document);
            let account = document["types"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|ty| ty["identity"] == "ix://test/families/Account")
                .unwrap();
            account["operations"][0]["params"][0]["typeRef"] =
                serde_json::json!("ix://test/families/Unemitted");
        });
        let (decl, fields, units) = producer_rows(&operation_package);
        let operation_error =
            read(&operation_package, &decl, &fields, &units, u64::MAX).unwrap_err();
        assert!(
            matches!(operation_error,ReachedModelError::UnresolvedDependency {ref at,..}
            if **at == missing_record()),
            "{operation_error:?}"
        );

        let ancestry_package = admitted_document_change(|document| {
            document["types"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!({
                    "identity":"ix://test/families/Base","displayName":"Base",
                    "kind":{"module":"test/families","name":"entity"},
                    "roles":[],"constraints":[],"extensions":[],"unknownPolicy":"reject",
                    "supertypes":[],"fields":[],"operations":[]
                }));
            let account = document["types"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|ty| ty["identity"] == "ix://test/families/Account")
                .unwrap();
            account["supertypes"] = serde_json::json!(["ix://test/families/Base"]);
        });
        let (decl, fields, units) = producer_rows(&ancestry_package);
        let account = selected_node(&ancestry_package, "ix://test/families/Account");
        let ancestry_error = read(&ancestry_package, &decl, &fields, &units, u64::MAX).unwrap_err();
        assert!(
            matches!(ancestry_error,ReachedModelError::UnresolvedDependency {ref at,..}
            if **at == account),
            "{ancestry_error:?}"
        );

        let unit_package = admitted_monitor();
        let (mut decl, fields, units) = producer_rows(&unit_package);
        decl.remove(2); // Foot is the reached conversion target of Inch.
        let foot = selected_node(&unit_package, "ix://test/families/unit/Foot");
        let unit_error = read(&unit_package, &decl, &fields, &units, u64::MAX).unwrap_err();
        assert!(
            matches!(unit_error,ReachedModelError::Types(ref error)
            if error.code == Code::UnavailableIdentityWitness && error.at.as_deref() == Some(&foot)),
            "{unit_error:?}"
        );
    }

    #[ix_trace_rs::trace("TC-469", "FR-357-AC-14")]
    #[test]
    fn reached_unrepresentable_member_refuses_without_facts() {
        let package = admitted_document_change(|document| {
            let receipt = document["types"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|ty| ty["identity"] == "ix://test/families/Receipt")
                .unwrap();
            receipt["fields"][0]["typeRef"] = serde_json::json!("ix://filament/native/Clock");
        });
        let (decl, fields, units) = producer_rows(&package);
        let record = selected_node(&package, "ix://test/families/Receipt");
        let error = read(&package, &decl, &fields, &units, u64::MAX).unwrap_err();
        assert!(
            matches!(error,ReachedModelError::Types(ref refusal)
            if refusal.code == crate::ExactTypeProjectionErrorCode::UnsupportedExactType
                && refusal.at.as_deref() == Some(&record)),
            "{error:?}"
        );
    }

    #[ix_trace_rs::trace("TC-469", "FR-357-AC-14")]
    #[test]
    fn reached_variant_needs_fsl_issued_shape() {
        let package = admitted_monitor_with_variant(true);
        let (declarations, fields, units) = producer_rows(&package);
        let variant = selected_node(&package, "ix://test/families/Tier");
        let error = read(&package, &declarations, &fields, &units, u64::MAX).unwrap_err();
        assert!(
            matches!(error,ReachedModelError::Enum {ref error,..}
            if error.code == SelectedModelEnumErrorCode::UnavailableWitness && error.node.as_deref() == Some(&variant)),
            "{error:?}"
        );
    }

    #[trace("TC-470", "FR-360-AC-1", "FR-360-AC-2", "FR-360-AC-3", "FR-360-AC-4")]
    #[test]
    fn reached_read_shares_exact_work_storage_and_restores_caller_context() {
        let package = admitted_monitor();
        let (declarations, fields, source_units) = producer_rows(&package);
        let plan = package.monitor_plans().next().unwrap();
        let read = |budget: &mut NativeJoinBudget| {
            plan.read_reached_model_facts(
                ReachedProducerRows {
                    declarations: &declarations,
                    fields: &fields,
                    tuples: &[],
                    source_units: &source_units,
                    enum_declarations: &[],
                    enum_members: &[],
                    enum_shapes: &[],
                    model_unions: &[],
                },
                budget,
            )
        };
        let caller = Some(NativeJoinLocus {
            source: NativeJoinLocusSource::TupleRow(91),
            form: "caller",
        });
        let mut generous = NativeJoinBudget::new(u64::MAX, u64::MAX);
        generous.set_active_locus(caller);
        let complete = read(&mut generous).unwrap();
        let used = generous.visits();
        let retained = generous.storage().live();
        assert!(retained > 0, "the reached read holds live storage");
        assert_eq!(generous.visit_denial(), None);
        assert_eq!(generous.active_locus(), caller);
        let mut exact = NativeJoinBudget::new(used, u64::MAX);
        assert_eq!(read(&mut exact).unwrap().types, complete.types);
        assert_eq!(exact.visits(), used);
        drop(complete);
        assert_eq!(
            generous.storage().live(),
            0,
            "dropping the read releases its storage"
        );
        for limit in [0, used - 1] {
            let mut budget = NativeJoinBudget::new(limit, u64::MAX);
            budget.set_active_locus(caller);
            let error = read(&mut budget).expect_err("the visit limit refuses");
            assert!(reached_visit_limit(&error), "{error:?}");
            assert!(budget.visit_denial().is_some());
            assert!(budget.denial_locus().is_some());
            assert!(budget.visits() <= limit);
            assert_eq!(budget.active_locus(), caller);
            if limit == 0 {
                assert_eq!(budget.visits(), 0);
                assert_eq!(
                    budget.denial_locus(),
                    Some(NativeJoinLocus {
                        source: NativeJoinLocusSource::MonitorSeed(0),
                        form: "monitor_graph_inspection",
                    })
                );
            }
        }
        for bound in [0, retained - 1] {
            let mut budget = NativeJoinBudget::new(u64::MAX, bound);
            budget.set_active_locus(caller);
            let error = read(&mut budget).expect_err("the storage bound stops");
            assert!(reached_workspace_limit(&error), "{error:?}");
            assert_eq!(budget.visit_denial(), None);
            assert_eq!(budget.active_locus(), caller);
            drop(error);
            assert_eq!(budget.storage().live(), 0, "a stopped read holds nothing");
        }
        let mut shared = NativeJoinBudget::new(used * 2 - 1, u64::MAX);
        let first = read(&mut shared).unwrap();
        assert_eq!(shared.visits(), used);
        let error = read(&mut shared).expect_err("the second read shares the visit limit");
        assert!(reached_visit_limit(&error), "{error:?}");
        assert!(shared.visits() >= used);
        assert!(shared.visits() <= shared.visit_limit());
        assert!(shared.visit_denial().is_some());
        drop((first, error));
        assert_eq!(shared.storage().live(), 0);
    }

    /// The reached read's own or a stage's visit-limit refusal.
    fn reached_visit_limit(error: &ReachedModelError) -> bool {
        match error {
            ReachedModelError::Native(_) | ReachedModelError::Walk(RuntimeWalkError::Native(_)) => {
                true
            }
            ReachedModelError::Exact { error } => {
                error.stop.is_none() && error.code == ExactTypeProjectionErrorCode::ExhaustedWork
            }
            ReachedModelError::Types(error) => {
                error.stop.is_none() && error.code == ExactTypeProjectionErrorCode::ExhaustedWork
            }
            ReachedModelError::Enum { error } => {
                error.stop.is_none() && error.code == SelectedModelEnumErrorCode::WorkLimit
            }
            _ => false,
        }
    }

    /// The reached read stopped with the storage owner's workspace limit.
    fn reached_workspace_limit(error: &ReachedModelError) -> bool {
        let stop = match error {
            ReachedModelError::Stopped(stop)
            | ReachedModelError::Walk(RuntimeWalkError::Stopped(stop)) => Some(stop),
            ReachedModelError::Exact { error } => error.stop.as_ref(),
            ReachedModelError::Types(error) => error.stop.as_ref(),
            ReachedModelError::Enum { error } => error.stop.as_ref(),
            _ => None,
        };
        matches!(
            stop,
            Some(Stop::Physical(
                filament_exact::PhysicalStop::WorkspaceLimit { .. }
            ))
        )
    }

    #[trace("TC-470", "FR-360-AC-2", "FR-360-AC-3", "FR-360-AC-5", "FR-352-AC-30")]
    #[test]
    fn reached_enum_shape_uses_the_same_budget_as_model_and_unit_reads() {
        use crate::SelectedModelEnumShapeCaseRow;
        let package = admitted_monitor_with_variant(true);
        let (declarations, fields, source_units) = producer_rows(&package);
        let original = "ix://test/families/Tier";
        let enum_node = selected_node(&package, original);
        let member_node = package
            .resolved_graph()
            .nodes
            .iter()
            .find(|node| {
                node.semantic_form.as_ref() == "enum_value" && node.semantic_type == enum_node
            })
            .unwrap()
            .node_id
            .clone();
        let declaration = SelectedModelEnumDeclarationRow::new(
            enum_node.clone(),
            "test/families",
            original,
            key("Tier"),
        );
        let member = SelectedModelEnumMemberRow::new(
            member_node.clone(),
            enum_node.clone(),
            "test/families",
            original,
            "ix://test/families/Tier/Gold",
            "Gold",
            key("Gold"),
        );
        let variant = crate::exact_fixture::variant(declaration.node_key.clone(), "Gold").unwrap();
        let shape = SelectedModelEnumShapeRow {
            structural_node: enum_node,
            node_key: declaration.node_key.clone(),
            selected_document: declaration.selected_document.clone(),
            original_identity: declaration.original_identity.clone(),
            shape: crate::exact_fixture::enum_shape(false, [variant.clone()]),
            cases: vec![SelectedModelEnumShapeCaseRow {
                structural_node: member_node,
                case: member.case.clone(),
                member_key: member.member_key.clone(),
                member_original_identity: member.member_original_identity.clone(),
                variant,
            }],
        };
        let enum_declarations = [declaration];
        let enum_members = [member];
        let enum_shapes = [shape];
        let plan = package.monitor_plans().next().unwrap();
        let read = |budget: &mut NativeJoinBudget| {
            plan.read_reached_model_facts(
                ReachedProducerRows {
                    declarations: &declarations,
                    fields: &fields,
                    tuples: &[],
                    source_units: &source_units,
                    enum_declarations: &enum_declarations,
                    enum_members: &enum_members,
                    enum_shapes: &enum_shapes,
                    model_unions: &[],
                },
                budget,
            )
        };
        let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let complete = read(&mut budget).unwrap();
        assert_eq!(&*complete.enums, enum_shapes.as_slice());
        assert!(!complete.types.objects().is_empty());
        assert!(!complete.types.model_units().is_empty());
        let used = budget.visits();
        let retained = budget.storage().live();
        assert!(retained > 0, "the reached read holds live storage");
        let mut exact = NativeJoinBudget::new(used, u64::MAX);
        assert_eq!(read(&mut exact).unwrap().types, complete.types);
        let mut exhausted = NativeJoinBudget::new(u64::MAX, retained - 1);
        let error = read(&mut exhausted).expect_err("storage below the retained bytes");
        assert!(reached_workspace_limit(&error), "{error:?}");
        drop(error);
        assert_eq!(exhausted.storage().live(), 0);

        // These are authored IR fixture identities, not FSL producer evidence.
        let requested = &enum_shapes[0].structural_node;
        let projected = package
            .project_exact_type(requested, &complete.identities, &mut budget)
            .expect("the installed selected model enum projects directly");
        assert_eq!(
            projected.value_type(),
            &ValueType::Enum(enum_shapes[0].shape.clone())
        );
        assert_eq!(projected.type_node(), requested);
        let total = budget.visits();
        assert!(total > used);
        let mut exact = NativeJoinBudget::new(total, u64::MAX);
        let exact_rows = read(&mut exact).expect("reached read fits the shared visit limit");
        assert_eq!(
            package.project_exact_type(requested, &exact_rows.identities, &mut exact),
            Ok(projected.clone())
        );
        assert_eq!(exact.visits(), total);
        assert_eq!(
            package.clone().project_exact_type(
                requested,
                &complete.identities,
                &mut NativeJoinBudget::new(u64::MAX, u64::MAX),
            ),
            Ok(projected)
        );
        // One visit fewer: the read fits, and the projection on the same
        // context refuses instead of resetting the shared visit limit.
        let mut short = NativeJoinBudget::new(total - 1, u64::MAX);
        let reached = read(&mut short).expect("prefix is affordable");
        let error = package
            .project_exact_type(requested, &reached.identities, &mut short)
            .expect_err("projection cannot reset the shared visit limit");
        assert_eq!(error.code, ExactTypeProjectionErrorCode::ExhaustedWork);
        assert_eq!(error.stop, None);
        assert!(short.visit_denial().is_some());
        assert!(short.denial_locus().is_some());
        assert!(short.visits() <= short.visit_limit());
        // Below the least storage bound of read and projection together, one
        // of them stops with the workspace limit of the one shared owner.
        let read_and_project = |bound: u64| {
            let mut budget = NativeJoinBudget::new(u64::MAX, bound);
            let outcome = read(&mut budget).map(|reached| {
                package.project_exact_type(requested, &reached.identities, &mut budget)
            });
            (outcome, budget)
        };
        let needed = least_storage_bound(|bound| matches!(read_and_project(bound).0, Ok(Ok(_))));
        let (outcome, short_storage) = read_and_project(needed - 1);
        match outcome {
            Err(error) => assert!(reached_workspace_limit(&error), "{error:?}"),
            Ok(Err(error)) => {
                assert_eq!(error.code, ExactTypeProjectionErrorCode::Stopped);
                assert!(matches!(
                    error.stop,
                    Some(Stop::Physical(
                        filament_exact::PhysicalStop::WorkspaceLimit { .. }
                    ))
                ));
            }
            Ok(Ok(_)) => panic!("one byte below the least bound completed"),
        }
        assert_eq!(short_storage.storage().live(), 0);
        let missing = package
            .project_exact_type(
                requested,
                &SelectedExactIdentities::empty(),
                &mut NativeJoinBudget::new(u64::MAX, u64::MAX),
            )
            .expect_err("declaration alone supplies no opaque enum shape");
        assert_eq!(
            missing.code,
            ExactTypeProjectionErrorCode::UnavailableIdentityWitness
        );
        let independently_admitted = admitted_monitor_with_variant(true);
        let foreign = independently_admitted
            .project_exact_type(
                requested,
                &complete.identities,
                &mut NativeJoinBudget::new(u64::MAX, u64::MAX),
            )
            .expect_err("an installed shape remains bound to its admission");
        assert_eq!(foreign.code, ExactTypeProjectionErrorCode::ForeignNode);
    }
    #[trace("TC-470", "FR-357-AC-13", "FR-357-AC-14", "FR-360-AC-2")]
    #[test]
    fn emitted_unreached_declaration_does_not_change_exact_shared_allowance() {
        let (wire, mut document) = monitor_plan_fixtures::model_fact_monitor_with_variant(false);
        with_unemitted_record(&mut document);
        let baseline = admit_wire(&wire, &document);
        let mut emitted = wire;
        let original = "ix://test/families/Unemitted";
        let id = fixture_support::structural_id(
            "test/families",
            vec![
                serde_json::json!("model"),
                serde_json::json!("record_value_type"),
                serde_json::json!(original),
            ],
            0,
        );
        emitted["semantic_graph"]["nodes"].as_array_mut().unwrap().push(serde_json::json!({
            "node_id": id, "schema_version":"filament.checked-semantic-graph/v2", "node_tag":"model", "semantic_form":"record_value_type", "semantic_type":id, "dependencies":[], "occurrences":[{"role":"generated","ordinal":0}], "owner":{"kind":"model","identity":"test/families","node":original}, "body": {"term":"aggregate", "members":[]}
        }));
        fixture_support::rebuild_complete_source_map(&mut emitted);
        fixture_support::refresh_identity(&mut emitted);
        let extra = admit_wire(&emitted, &document);
        assert!(extra
            .models
            .selected_declaration_entry(&selected_node(&extra, original))
            .is_some());
        let (declarations, fields, units) = producer_rows(&baseline);
        let read = |package: &CheckedPackageV2, budget: &mut NativeJoinBudget| {
            package
                .monitor_plans()
                .next()
                .unwrap()
                .read_reached_model_facts(
                    ReachedProducerRows {
                        declarations: &declarations,
                        fields: &fields,
                        tuples: &[],
                        source_units: &units,
                        enum_declarations: &[],
                        enum_members: &[],
                        enum_shapes: &[],
                        model_unions: &[],
                    },
                    budget,
                )
        };
        let mut generous = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let expected = read(&baseline, &mut generous).unwrap();
        let used = generous.visits();
        let mut exact = NativeJoinBudget::new(used, u64::MAX);
        let actual = read(&extra, &mut exact).expect(
            "an emitted unreachable declaration must not enter reached lookup or its visits",
        );
        assert_eq!(actual.types, expected.types);
        assert_eq!(exact.visits(), used);
        assert_eq!(exact.storage().live(), generous.storage().live());
    }
    #[trace("TC-470", "FR-360-AC-2", "FR-360-AC-3")]
    #[test]
    fn runtime_field_stream_stops_before_first_unpaid_field_inspection() {
        use std::cell::Cell;
        let package = admitted_monitor();
        let record = selected_node(&package, "ix://test/families/Receipt");
        let inspected = Cell::new(0);
        let (_, fields) = package.models.selected_record_fields(&record).unwrap();
        assert!(fields.len() > 0);
        let fields = fields.inspect(|_| inspected.set(inspected.get() + 1));
        let mut budget = NativeJoinBudget::new(0, u64::MAX);
        let (position, _) = package.node_with_position(&record).unwrap();
        budget.set_active_locus(Some(NativeJoinLocus {
            source: NativeJoinLocusSource::GraphNode(position),
            form: "parent",
        }));
        let mut pending = storage::LeasedVec::with_capacity(budget.storage(), 0).unwrap();
        let result = package.monitor_plans().next().unwrap().follow_fields(
            fields,
            &mut pending,
            &mut budget,
            &record,
        );
        assert!(matches!(result, Err(ReachedModelError::Native(_))));
        assert_eq!(inspected.get(), 0);
        assert!(pending.is_empty());
        assert_eq!(budget.visits(), 0);
        assert_eq!(budget.storage().live(), 0);
        assert_eq!(
            budget.denial_locus(),
            Some(NativeJoinLocus {
                source: NativeJoinLocusSource::GraphNode(position),
                form: "reached_field"
            })
        );
    }
    #[trace("TC-470", "FR-357-AC-12", "FR-360-AC-2", "FR-360-AC-3")]
    #[test]
    fn repeated_runtime_reference_adds_one_term_charge_and_no_edge_copy() {
        let mut single = admitted_monitor();
        let plan = single.monitor_plans().next().unwrap();
        let entry = plan.init().node_id().clone();
        let target = plan.state().clone();
        let (position, _) = single.node_with_position(&entry).unwrap();
        std::sync::Arc::make_mut(&mut single.wire)
            .semantic_graph
            .nodes[position]
            .body = CheckedTerm::aggregate(vec![CheckedTerm::reference(target.clone())]);
        let mut repeated = single.clone();
        std::sync::Arc::make_mut(&mut repeated.wire)
            .semantic_graph
            .nodes[position]
            .body = CheckedTerm::aggregate(vec![
            CheckedTerm::reference(target.clone()),
            CheckedTerm::reference(target),
        ]);
        let mut once_budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let mut twice_budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let once = single
            .monitor_plans()
            .next()
            .unwrap()
            .selected_graph_walk(&mut once_budget)
            .unwrap();
        let twice = repeated
            .monitor_plans()
            .next()
            .unwrap()
            .selected_graph_walk(&mut twice_budget)
            .unwrap();
        assert_eq!(twice.nodes, once.nodes);
        assert_eq!(
            twice_budget.visits(),
            once_budget.visits() + 1,
            "only the additional term inspection is a visit; the edge is already admitted"
        );
        assert_eq!(
            twice_budget.storage().live(),
            once_budget.storage().live(),
            "the repeated edge retains no copy"
        );
        drop((once, twice));
        assert_eq!(once_budget.storage().live(), 0);
        assert_eq!(twice_budget.storage().live(), 0);
    }
    mod reached_map_rows {
        use super::super::super::selected_type_closure::{
            SelectedMonitorClosureRows, SelectedMonitorTypeClosureErrorCode,
        };
        use super::*;
        use crate::{
            SelectedEqualityApplicationRow, SelectedSourceCollectionRow, SelectedSourceRecordRow,
            SelectedSourceTupleRow, SelectedSourceUnionRow,
        };

        struct Rows {
            declarations: Vec<SelectedExactDeclarationRow>,
            fields: Vec<SelectedExactFieldRow>,
            units: Vec<SelectedSourceUnitRow>,
            records: Vec<SelectedSourceRecordRow>,
            tuples: Vec<SelectedSourceTupleRow>,
            unions: Vec<SelectedSourceUnionRow>,
            collections: Vec<SelectedSourceCollectionRow>,
            equalities: Vec<SelectedEqualityApplicationRow>,
            authority: crate::SelectedMonitorAuthorityRow<'static>,
        }
        impl Rows {
            fn new(package: &CheckedPackageV2) -> Self {
                let (declarations, fields, units) = producer_rows(package);
                let (records, tuples, unions, mut collections) = source_rows(package);
                let unrelated = collections
                    .iter()
                    .position(|row| {
                        row.key_node.is_some()
                            && row.value_type.as_ref()
                                == &crate::exact_fixture::map(
                                    filament_exact::MapType::new(
                                        filament_exact::ValueType::String,
                                        ValueType::Boolean,
                                        None,
                                    )
                                    .expect("a string map key is a leaf"),
                                )
                    })
                    .expect("unrelated boolean map has no opaque record payload");
                let unrelated = collections.remove(unrelated);
                collections.insert(0, unrelated);
                let selected_map = collections.iter().position(|row| row.key_node.is_some()
                    && matches!(row.value_type.as_ref(), ValueType::Map(map) if matches!(map.values(), ValueType::Composite(_))))
                    .expect("selected map");
                let selected_map = collections.remove(selected_map);
                collections.insert(1, selected_map);
                Self {
                    declarations,
                    fields,
                    units,
                    records,
                    tuples,
                    unions,
                    collections,
                    equalities: equality_rows(package),
                    authority: test_authority(package),
                }
            }
            fn view(&self) -> SelectedMonitorClosureRows<'_> {
                SelectedMonitorClosureRows {
                    declarations: &self.declarations,
                    fields: &self.fields,
                    model_tuples: &[],
                    source_units: &self.units,
                    model_enum_declarations: &[],
                    model_enum_members: &[],
                    model_enum_shapes: &[],
                    model_unions: &[],
                    source_records: &self.records,
                    source_tuples: &self.tuples,
                    source_unions: &self.unions,
                    source_enums: &[],
                    source_collections: &self.collections,
                    equality_applications: &self.equalities,
                    equality_facts: &[],
                    authority: &self.authority,
                }
            }
            fn reached_map(&self) -> &SelectedSourceCollectionRow {
                self.collections.iter().find(|row| row.key_node.is_some()
                    && matches!(row.value_type.as_ref(), ValueType::Map(map) if matches!(map.values(), ValueType::Composite(_))))
                    .expect("map of authentic source record")
            }
        }

        #[trace("TC-473", "FR-357-AC-19")]
        #[trace("TC-473", "FR-357-AC-20")]
        #[test]
        fn selected_closure_retains_only_reached_map_and_composes_exact_budget() {
            let package = admitted_monitor_for_closure_with_maps("integer", true);
            let rows = Rows::new(&package);
            let row = rows.reached_map();
            let plan = package.monitor_plans().next().expect("plan");
            let mut ample = NativeJoinBudget::new(u64::MAX, u64::MAX);
            let closure = plan
                .project_selected_type_closure(rows.view(), &mut ample)
                .expect("reached map closure");
            let maps: Vec<_> = closure
                .identities()
                .source_collection_rows()
                .filter(|row| row.key_node.is_some())
                .collect();
            assert_eq!(maps, vec![row]);
            let member = closure
                .identities()
                .source_record_rows()
                .flat_map(|record| record.members.iter())
                .find(|member| member.type_node.as_ref() == Some(&row.structural_node))
                .expect("the retained Inputs member names the reached map");
            assert_eq!(member.admitted_name.as_ref(), "by_key");
            assert_eq!(member.value_type.as_ref(), Some(&row.value_type));

            assert_eq!(
                package.node_kind(row.key_node.as_ref().expect("key")),
                Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Text))
            );
            let record = closure
                .identities()
                .source_record_rows()
                .find(|record| record.structural_node == row.element_node)
                .expect("map value record reached");
            assert_eq!(
                row.value_type.as_ref(),
                &crate::exact_fixture::map(
                    filament_exact::MapType::new(
                        filament_exact::ValueType::String,
                        ValueType::Composite(record.record_key.clone()),
                        None
                    )
                    .expect("a string map key is a leaf")
                )
            );
            let projected = closure
                .exact_types()
                .iter()
                .find(|projection| projection.type_node() == &row.structural_node)
                .expect("map exact projection");
            assert_eq!(projected.value_type(), row.value_type.as_ref());
            let used = ample.visits();
            let retained = ample.storage().live();
            let mut exact = NativeJoinBudget::new(used, u64::MAX);
            let exact_closure = plan
                .project_selected_type_closure(rows.view(), &mut exact)
                .expect("exact map closure");
            assert_eq!(exact_closure.identities(), closure.identities());
            assert_eq!(exact_closure.exact_types(), closure.exact_types());
            assert_eq!(exact.visits(), used);
            let mut short = NativeJoinBudget::new(used - 1, u64::MAX);
            let error = plan
                .project_selected_type_closure(rows.view(), &mut short)
                .expect_err("one visit under the map closure");
            assert!(is_visit_limit(error.code), "{error:?}");
            assert!(short.visit_denial().is_some());
            assert_eq!(error.denied_locus, short.denial_locus());
            assert!(short.visits() > 0 && short.visits() <= short.visit_limit());
            let mut short = NativeJoinBudget::new(u64::MAX, retained - 1);
            let error = plan
                .project_selected_type_closure(rows.view(), &mut short)
                .expect_err("storage under the map closure's retained bytes");
            assert!(is_workspace_limit(&error), "{error:?}");
            assert_eq!(short.visit_denial(), None);
            drop(error);
            assert_eq!(short.storage().live(), 0);
        }

        #[trace("TC-473", "FR-357-AC-19")]
        #[test]
        fn selected_map_key_refusal_is_typed_and_unreached_bad_key_is_ignored() {
            let package = admitted_monitor_for_closure_with_maps("integer", true);
            let plan = package.monitor_plans().next().expect("plan");
            for mismatch in [false, true] {
                let mut rows = Rows::new(&package);
                let row = rows.reached_map().structural_node.clone();
                let map = rows
                    .collections
                    .iter_mut()
                    .find(|item| item.structural_node == row)
                    .unwrap();
                map.key_node = mismatch.then(|| map.element_node.clone());
                let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
                let error = plan
                    .project_selected_type_closure(rows.view(), &mut budget)
                    .expect_err("malformed reached key");
                assert_eq!(
                    error.code,
                    SelectedMonitorTypeClosureErrorCode::CollectionKey
                );
                assert_eq!(error.at.as_deref(), Some(&row));
                assert!(budget.visits() > 0);
                assert_eq!(error.stop, None);
                assert_eq!(budget.visit_denial(), None);
            }
            let mut rows = Rows::new(&package);
            rows.collections[0].key_node = None;
            let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
            let closure = plan
                .project_selected_type_closure(rows.view(), &mut budget)
                .expect("unreached malformed map does not refuse");
            assert!(!closure
                .identities()
                .source_collection_rows()
                .any(|row| row.structural_node == rows.collections[0].structural_node));
            let mut rows = Rows::new(&package);
            let key = rows.reached_map().key_node.clone();
            let unary = rows
                .collections
                .iter_mut()
                .find(|row| row.key_node.is_none())
                .expect("ordinary sequence");
            let node = unary.structural_node.clone();
            unary.key_node = key;
            let error = plan
                .project_selected_type_closure(
                    rows.view(),
                    &mut NativeJoinBudget::new(u64::MAX, u64::MAX),
                )
                .expect_err("unary collection cannot carry map key");
            assert_eq!(
                error.code,
                SelectedMonitorTypeClosureErrorCode::CollectionKey
            );
            assert_eq!(error.at.as_deref(), Some(&node));
        }
        #[trace("TC-473", "FR-357-AC-20")]
        #[test]
        fn selected_map_row_keeps_original_index_and_precharges_its_actual_copy() {
            let package = admitted_monitor_for_closure_with_maps("integer", true);
            let plan = package.monitor_plans().next().expect("plan");
            let rows = Rows::new(&package);
            let index = rows
                .collections
                .iter()
                .position(|row| row.structural_node == rows.reached_map().structural_node)
                .unwrap();
            assert!(
                index > 0,
                "an unrelated earlier row precedes this selected map"
            );
            let mut malformed = Rows::new(&package);
            malformed.collections[index].key_node = None;
            let mut diagnostic = NativeJoinBudget::new(u64::MAX, u64::MAX);
            let error = plan
                .project_selected_type_closure(malformed.view(), &mut diagnostic)
                .unwrap_err();
            assert_eq!(
                error.code,
                SelectedMonitorTypeClosureErrorCode::CollectionKey
            );
            let locus = Some(NativeJoinLocus {
                source: NativeJoinLocusSource::ReachedRow(index),
                form: "source_collection_selection",
            });
            let mut measured = NativeJoinBudget::new(u64::MAX, u64::MAX);
            let complete = plan
                .project_selected_type_closure(rows.view(), &mut measured)
                .expect("complete rows");
            let needed = measured.visits();
            drop(complete);
            // Some visit limit stops at the selected map row, named by its
            // original index among the caller's rows.
            let mut found = None;
            for limit in 0..needed {
                let mut budget = NativeJoinBudget::new(limit, u64::MAX);
                let error = plan
                    .project_selected_type_closure(rows.view(), &mut budget)
                    .expect_err("below the measured visits");
                if budget.denial_locus() == locus {
                    found = Some((budget, error));
                    break;
                }
            }
            let (budget, error) = found.expect("the selected map row is visited");
            assert!(is_visit_limit(error.code), "{error:?}");
            assert_eq!(error.denied_locus, locus);
            assert!(budget.visits() <= budget.visit_limit());
            drop(error);
            assert_eq!(budget.storage().live(), 0);
            // Storage is reserved before memory is requested: a zero bound
            // stops before any allocation.
            let mut zero = NativeJoinBudget::new(u64::MAX, 0);
            let mut zero_result = None;
            let zero_allocations = allocation_counter::measure(|| {
                zero_result = Some(plan.project_selected_type_closure(rows.view(), &mut zero));
            });
            let error = zero_result.unwrap().expect_err("zero storage");
            assert_eq!(zero_allocations.count_total, 0);
            assert!(is_workspace_limit(&error), "{error:?}");
            assert_eq!(error.at, None);
            drop(error);
            assert_eq!(zero.storage().live(), 0);
        }
    }

    const CHOICE: &str = "ix://test/families/Choice";

    /// The IR-owned monitor fixture whose selected model also declares the
    /// union `Choice {Num(Integer), Nothing}` and reaches it from the record
    /// `Receipt` (required and optional fields).
    fn admitted_monitor_reaching_a_union() -> CheckedPackageV2 {
        let (mut wire, mut document) =
            monitor_plan_fixtures::model_fact_monitor_with_variant(false);
        let model = "test/families";
        let field = |owner: &str, name: &str, presence: &str| {
            serde_json::json!({"identity": format!("{owner}/{name}"), "name": name,
                "typeRef": CHOICE, "presence": presence, "nullable": false,
                "defaultKind": "none",
                "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true}})
        };
        document["types"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "identity": CHOICE, "displayName": "Choice",
                "kind": {"module": model, "name": "variant"},
                "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
                "variants": [
                    {"identity": format!("{CHOICE}/Num"), "name": "Num",
                        "payloadType": "ix://filament/native/Integer"},
                    {"identity": format!("{CHOICE}/Nothing"), "name": "Nothing"}
                ]
            }));
        for ty in document["types"].as_array_mut().unwrap() {
            if ty["identity"] == "ix://test/families/Receipt" {
                let owner = "ix://test/families/Receipt";
                ty["fields"].as_array_mut().unwrap().extend([
                    field(owner, "choice", "required"),
                    field(owner, "maybe", "optional"),
                ]);
            }
        }
        let id = fixture_support::structural_id(
            model,
            vec![
                serde_json::json!("model"),
                serde_json::json!("variant_type"),
                serde_json::json!(CHOICE),
            ],
            0,
        );
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "node_id": id, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "model", "semantic_form": "variant_type", "semantic_type": id,
                "dependencies": [], "occurrences": [{"role": "generated", "ordinal": 0}],
                "owner": {"kind": "model", "identity": model, "node": CHOICE},
                "body": serde_json::json!({"term": "aggregate", "members": []})
            }));
        let integer = fixture_support::structural_id(
            model,
            vec![
                serde_json::json!("scalar_type"),
                serde_json::json!("integer"),
            ],
            0,
        );
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "node_id": integer, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "scalar_type", "semantic_form": "integer", "semantic_type": integer,
                "dependencies": [], "occurrences": [{"role": "generated", "ordinal": 0}],
                "body": {"term": "aggregate", "members": []}
            }));
        fixture_support::rebuild_complete_source_map(&mut wire);
        fixture_support::refresh_identity(&mut wire);
        admit_wire(&wire, &document)
    }

    fn choice_row(package: &CheckedPackageV2) -> crate::SelectedModelUnionRow {
        use crate::{SelectedModelUnionCaseRow, SelectedModelUnionPayload, SelectedModelUnionRow};
        let node = selected_node(package, CHOICE);
        let integer = package
            .resolved_graph()
            .nodes
            .iter()
            .find(|candidate| {
                candidate.semantic_form.as_ref() == "integer"
                    && format!("{:?}", candidate.node_id).contains("scalar_type")
            })
            .expect("the integer scalar node")
            .node_id
            .clone();
        let settled = key("ChoiceSettled");
        let case = |rank, position, name: &str, payload| SelectedModelUnionCaseRow {
            rank,
            position,
            name: name.into(),
            original_case: crate::exact_fixture::original(
                "test/families",
                format!("{CHOICE}/{name}"),
            ),
            member: crate::exact_fixture::union_member(settled.clone(), name).unwrap(),
            payload,
        };
        SelectedModelUnionRow {
            structural_node: node,
            selected_document: "test/families".into(),
            type_handle: key("Choice"),
            settled_key: settled.clone(),
            cases: vec![
                case(0, 1, "Nothing", SelectedModelUnionPayload::None),
                case(
                    1,
                    0,
                    "Num",
                    SelectedModelUnionPayload::Data {
                        node: integer,
                        original_type: ValueType::Integer.into(),
                    },
                ),
            ],
        }
    }

    fn union_producer_rows(
        package: &CheckedPackageV2,
    ) -> (
        Vec<SelectedExactDeclarationRow>,
        Vec<SelectedExactFieldRow>,
        Vec<SelectedSourceUnitRow>,
    ) {
        let (declarations, mut fields, units) = producer_rows(package);
        let model = "test/families";
        let record = selected_node(package, "ix://test/families/Receipt");
        for name in ["choice", "maybe"] {
            fields.push(SelectedExactFieldRow::new(
                record.clone(),
                model,
                "ix://test/families/Receipt",
                format!("ix://test/families/Receipt/{name}"),
                crate::exact_fixture::member(MemberOwner::Node(key("Receipt")), name).unwrap(),
            ));
        }
        (declarations, fields, units)
    }

    /// The reached read joins the model-union row of the closure and projects
    /// it, through a direct and an optional record field,
    /// as the composite its own `type_handle` names.
    #[trace("FR-352-AC-35", "FR-358-AC-16")]
    #[test]
    fn reached_read_joins_model_union_rows_and_projects_direct_and_optional_record_fields() {
        let package = admitted_monitor_reaching_a_union();
        let (declarations, fields, units) = union_producer_rows(&package);
        let row = choice_row(&package);
        let plan = package.monitor_plans().next().unwrap();
        let read = |budget: &mut NativeJoinBudget, unions: &[crate::SelectedModelUnionRow]| {
            plan.read_reached_model_facts(
                ReachedProducerRows {
                    declarations: &declarations,
                    fields: &fields,
                    tuples: &[],
                    source_units: &units,
                    enum_declarations: &[],
                    enum_members: &[],
                    enum_shapes: &[],
                    model_unions: unions,
                },
                budget,
            )
        };
        let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let complete = read(&mut budget, std::slice::from_ref(&row)).expect("the row joins");
        assert_eq!(complete.types.unions(), std::slice::from_ref(&row));
        assert_eq!(
            complete.identities.model_union_row(&row.structural_node),
            Some(&row)
        );
        let handle = ValueType::Composite(row.type_handle.clone());
        let record = &complete.types.records()[0];
        let by_name = |name: &str| {
            record
                .view()
                .fields()
                .iter()
                .find(|field| field.name() == name)
                .unwrap_or_else(|| panic!("{name}"))
                .value_type()
        };
        assert_eq!(by_name("choice"), &handle, "a direct record field");
        assert_eq!(
            by_name("maybe"),
            &handle,
            "an optional record field keeps the union handle; presence is not a wrapper"
        );
        // The shared context: the measured visits reproduce the read; one
        // visit fewer refuses, and storage below the retained bytes stops.
        let used = budget.visits();
        let retained = budget.storage().live();
        let mut exact = NativeJoinBudget::new(used, u64::MAX);
        assert_eq!(
            read(&mut exact, std::slice::from_ref(&row)).unwrap().types,
            complete.types
        );
        assert_eq!(exact.visits(), used);
        let mut short = NativeJoinBudget::new(used - 1, u64::MAX);
        let error = read(&mut short, std::slice::from_ref(&row)).expect_err("one visit fewer");
        assert!(reached_visit_limit(&error), "{error:?}");
        assert!(short.visit_denial().is_some());
        let mut short = NativeJoinBudget::new(u64::MAX, retained - 1);
        let error =
            read(&mut short, std::slice::from_ref(&row)).expect_err("storage below retained");
        assert!(reached_workspace_limit(&error), "{error:?}");
        drop(error);
        assert_eq!(short.storage().live(), 0);
        // Without the row the closure is unavailable, at the union node.
        let refused = read(&mut NativeJoinBudget::new(u64::MAX, u64::MAX), &[])
            .expect_err("a reached union without its row");
        assert!(
            matches!(&refused, ReachedModelError::Exact { error, .. }
                if error.code == ExactTypeProjectionErrorCode::UnavailableIdentityWitness
                    && error.at.as_deref() == Some(&row.structural_node)
                    && error.form.as_deref() == Some("/model_unions")),
            "{refused:?}"
        );
    }

    /// Rebinding re-validates a retained union row's contents against the
    /// package it is rebound to, before completeness: rows valid in one admission
    /// are checked again against an independent second admission.
    #[trace("FR-352-AC-37")]
    #[test]
    fn rebinding_re_validates_union_row_contents_against_an_independent_admission() {
        let first = admitted_monitor_reaching_a_union();
        let (declarations, fields, units) = union_producer_rows(&first);
        let row = choice_row(&first);
        let plan = first.monitor_plans().next().unwrap();
        let complete = plan
            .read_reached_model_facts(
                ReachedProducerRows {
                    declarations: &declarations,
                    fields: &fields,
                    tuples: &[],
                    source_units: &units,
                    enum_declarations: &[],
                    enum_members: &[],
                    enum_shapes: &[],
                    model_unions: std::slice::from_ref(&row),
                },
                &mut NativeJoinBudget::new(u64::MAX, u64::MAX),
            )
            .expect("the row joins");
        let second = admitted_monitor_reaching_a_union();
        let mut wrong = row.clone();
        let SelectedModelUnionPayload::Data { original_type, .. } = &mut wrong.cases[1].payload
        else {
            panic!("Num carries data");
        };
        *original_type = ValueType::String.into();
        let tampered = complete
            .identities
            .unbound_with_model_union_row_for_tests(wrong);
        let before = tampered.clone();
        let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let refusal = tampered
            .validate_and_rebind(&second, &mut budget)
            .expect_err("a wrong union row fails content re-validation");
        assert_eq!(
            refusal.code,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness
        );
        let SelectedModelUnionPayload::Data {
            node: payload_node, ..
        } = &row.cases[1].payload
        else {
            panic!("Num carries data");
        };
        assert_eq!(refusal.at.as_deref(), Some(payload_node));
        assert_eq!(
            refusal.form.as_deref(),
            Some("/model_unions/0/cases/1/payload/original_type")
        );
        assert_eq!(tampered, before, "the receiver is unchanged");
        // The same rows, correct, pass the content stage on the second admission.
        let valid = complete
            .identities
            .unbound_with_model_union_row_for_tests(row);
        let verdict = valid
            .validate_and_rebind(&second, &mut NativeJoinBudget::new(u64::MAX, u64::MAX))
            .expect_err("the fixture's selected process has no complete witness");
        assert_eq!(
            verdict.code,
            ExactTypeProjectionErrorCode::UnsupportedExactType
        );
        assert_eq!(
            verdict.at.as_deref(),
            Some(&selected_node(&second, "ix://test/families/Flow")),
            "the correct rows pass contents and stop at the completeness stage"
        );
    }
}
