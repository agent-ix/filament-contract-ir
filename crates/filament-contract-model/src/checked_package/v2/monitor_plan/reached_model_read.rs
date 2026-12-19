// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Reached model and unit facts for the selected monitor graph walk.

use super::selected_closure_walk::RuntimeWalkError;
use super::selected_type_closure::{
    read_charge, read_node_storage, read_node_work, MonitorReadStop,
};
use super::CheckedMonitorPlanRef;
use crate::checked_package::v2::exact_projection::ProjectionRead;
use crate::checked_package::v2::model_enum_witness::RuntimeEnumError;
use crate::checked_package::v2::model_members::{DeclarationForm, MemberType};
use crate::checked_package::v2::native_join_budget::NativeReadDenied;
use crate::checked_package::v2::native_join_storage as storage;
use crate::checked_package::v2::{
    CheckedNodeId, CheckedNodeKind, CheckedNodeOwner, CheckedTerm, ExactTypeProjectionError,
    ScalarTypeForm, SelectedExactDeclarationRow, SelectedExactFieldRow, SelectedExactIdentities,
    SelectedModelEnumDeclarationRow, SelectedModelEnumError, SelectedModelEnumMemberRow,
    SelectedModelEnumShapeRow, SelectedSourceUnitRow, SelectedTupleDeclarationRow,
    SelectedTypeDeclarations, SelectedTypeDeclarationsError,
};
use crate::checked_package::v2::{NativeJoinChargeKind, NativeJoinLocus, NativeJoinLocusSource};
use filament_semantic_value::accounting::GrantStop;
use std::collections::BTreeSet;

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
    pub(super) enums: Vec<SelectedModelEnumShapeRow>,
    pub(super) identities: SelectedExactIdentities,
    pub(super) reached: BTreeSet<CheckedNodeId>,
    pub(super) work: u64,
}

#[derive(Debug)]
pub(super) enum ReachedModelError {
    Walk(RuntimeWalkError),
    Exact {
        prior_work: u64,
        error: Box<ExactTypeProjectionError>,
    },
    Types(Box<SelectedTypeDeclarationsError>),
    Enum {
        prior_work: u64,
        error: SelectedModelEnumError,
    },
    Native(NativeReadDenied),
    Accounting(Box<GrantStop>),
    UnresolvedDependency {
        at: CheckedNodeId,
        work: u64,
    },
}

impl From<NativeReadDenied> for ReachedModelError {
    fn from(error: NativeReadDenied) -> Self {
        Self::Native(error)
    }
}
impl From<MonitorReadStop> for ReachedModelError {
    fn from(error: MonitorReadStop) -> Self {
        match error {
            MonitorReadStop::Native(error) => Self::Native(error),
            MonitorReadStop::Accounting(cause) => Self::Accounting(cause),
        }
    }
}
fn charge(
    budget: &mut ProjectionRead<'_, '_>,
    at: &CheckedNodeId,
) -> Result<(), ReachedModelError> {
    read_node_work(budget, at)?;
    Ok(())
}
fn retain(budget: &mut ProjectionRead<'_, '_>, amount: u128) -> Result<(), ReachedModelError> {
    read_charge(budget, NativeJoinChargeKind::Storage, amount)?;
    Ok(())
}
fn unresolved(budget: &mut ProjectionRead<'_, '_>, at: &CheckedNodeId) -> ReachedModelError {
    if let Err(error) = read_node_storage(budget, at) {
        return error.into();
    }
    ReachedModelError::UnresolvedDependency {
        at: at.clone(),
        work: budget.current(),
    }
}
fn enum_error(error: RuntimeEnumError, work: u64) -> ReachedModelError {
    match error {
        RuntimeEnumError::Semantic(error) => ReachedModelError::Enum {
            prior_work: work,
            error,
        },
        RuntimeEnumError::Native(error) => error.into(),
        RuntimeEnumError::Accounting(error) => ReachedModelError::Exact {
            prior_work: work,
            error: Box::new(error),
        },
    }
}

fn text_work(budget: &mut ProjectionRead<'_, '_>, value: &str) -> Result<(), ReachedModelError> {
    read_charge(budget, NativeJoinChargeKind::Work, value.len() as u128)?;
    Ok(())
}
fn preflight_declarations(
    row: &SelectedExactDeclarationRow,
    budget: &mut ProjectionRead<'_, '_>,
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
            storage::preflight_unit(id, budget, &row.structural_node).map_err(|error| {
                ReachedModelError::Exact {
                    prior_work: 0,
                    error: Box::new(error),
                }
            })?;
        }
        _ => {}
    }
    Ok(())
}
fn preflight_fields(
    row: &SelectedExactFieldRow,
    budget: &mut ProjectionRead<'_, '_>,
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
    budget: &mut ProjectionRead<'_, '_>,
) -> Result<(), ReachedModelError> {
    read_node_work(budget, &row.structural_node)?;
    text_work(budget, &row.selected_document)?;
    text_work(budget, &row.original_identity)?;
    Ok(())
}
fn preflight_source_units(
    row: &SelectedSourceUnitRow,
    budget: &mut ProjectionRead<'_, '_>,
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
    budget: &mut ProjectionRead<'_, '_>,
) -> Result<(), ReachedModelError> {
    read_node_work(budget, &row.structural_node)?;
    text_work(budget, &row.selected_document)?;
    text_work(budget, &row.original_identity)?;
    Ok(())
}
fn preflight_enum_members(
    row: &SelectedModelEnumMemberRow,
    budget: &mut ProjectionRead<'_, '_>,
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
    budget: &mut ProjectionRead<'_, '_>,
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
        member: &MemberType,
        pending: &mut Vec<(CheckedNodeId, NativeJoinLocusSource)>,
        budget: &mut ProjectionRead<'_, '_>,
        at: &CheckedNodeId,
    ) -> Result<(), ReachedModelError> {
        retain(budget, 2)?;
        let mut types = vec![member];
        while let Some(member) = types.pop() {
            charge(budget, at)?;
            match member {
                MemberType::Reference(id)
                | MemberType::Record(id)
                | MemberType::Tuple(id)
                | MemberType::Variant(id)
                | MemberType::Quantity(id)
                | MemberType::CarriedRational(_, id) => {
                    read_node_storage(budget, id)?;
                    retain(budget, 1)?;
                    pending.push((
                        id.clone(),
                        budget
                            .active_locus()
                            .expect("reached parent context")
                            .source,
                    ));
                }
                MemberType::Option(inner) => {
                    retain(budget, 1)?;
                    types.push(inner);
                }
                MemberType::Collection { element, .. } => {
                    retain(budget, 1)?;
                    types.push(element);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn follow_fields<'a>(
        &self,
        mut fields: impl Iterator<
            Item = crate::checked_package::v2::model_fields::SelectedRecordField<'a>,
        >,
        pending: &mut Vec<(CheckedNodeId, NativeJoinLocusSource)>,
        budget: &mut ProjectionRead<'_, '_>,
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
        reached: &mut BTreeSet<CheckedNodeId>,
        budget: &mut ProjectionRead<'_, '_>,
    ) -> Result<(), ReachedModelError> {
        retain(budget, 2)?;
        let mut pending = Vec::new();
        for (index, id) in reached.iter().enumerate() {
            let source = NativeJoinLocusSource::ReachedRow(index);
            budget.set_active_locus(Some(NativeJoinLocus {
                source,
                form: "reached_pending",
            }));
            read_node_storage(budget, id)?;
            retain(budget, 1)?;
            pending.push((id.clone(), source));
        }
        let mut visited = BTreeSet::new();
        while let Some((id, source)) = pending.pop() {
            budget.set_active_locus(Some(NativeJoinLocus {
                source,
                form: "reached_model_node",
            }));
            charge(budget, &id)?;
            let graph_position = self
                .package
                .node_with_position(&id)
                .map(|(position, _)| position)
                .ok_or_else(|| unresolved(budget, &id))?;
            budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));
            read_node_storage(budget, &id)?;
            retain(budget, 1)?;
            if !visited.insert(id.clone()) {
                continue;
            }
            budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));
            charge(budget, &id)?;
            self.package
                .node(&id)
                .ok_or_else(|| unresolved(budget, &id))?;
            read_node_storage(budget, &id)?;
            retain(budget, 1)?;
            reached.insert(id.clone());
            if let Some(CheckedTerm::NominalBody(body)) = self.package.term(&id) {
                if let Some((dimension, target, _, _)) = body.unit_details() {
                    budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));
                    charge(budget, &id)?;
                    read_node_storage(budget, dimension)?;
                    retain(budget, 1)?;
                    pending.push((
                        dimension.clone(),
                        budget
                            .active_locus()
                            .expect("reached parent context")
                            .source,
                    ));
                    if let Some(target) = target {
                        budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));
                        charge(budget, &id)?;
                        read_node_storage(budget, target)?;
                        retain(budget, 1)?;
                        pending.push((
                            target.clone(),
                            budget
                                .active_locus()
                                .expect("reached parent context")
                                .source,
                        ));
                    }
                }
                if let Some(terms) = body.dimension_details() {
                    for term in terms {
                        budget.set_locus_source(NativeJoinLocusSource::GraphNode(graph_position));
                        charge(budget, &id)?;
                        read_node_storage(budget, &term.dimension_node_id)?;
                        retain(budget, 1)?;
                        pending.push((
                            term.dimension_node_id.clone(),
                            budget
                                .active_locus()
                                .expect("reached parent context")
                                .source,
                        ));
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
                        .element_type_with_cost(position, budget)
                        .map_err(|error| ReachedModelError::Exact {
                            prior_work: budget.current(),
                            error: Box::new(error),
                        })?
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
                            .element_type_with_cost(payload, budget)
                            .map_err(|error| ReachedModelError::Exact {
                                prior_work: budget.current(),
                                error: Box::new(error),
                            })?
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
                    retain(budget, storage::text_parts(&[original]))?;
                    let target = self
                        .package
                        .models
                        .selected_declaration_by_original(declaration.selection, original)
                        .ok_or_else(|| unresolved(budget, &id))?;
                    read_node_storage(budget, target)?;
                    retain(budget, 1)?;
                    pending.push((
                        target.clone(),
                        budget
                            .active_locus()
                            .expect("reached parent context")
                            .source,
                    ));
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
                            if let Some(member) = model
                                .slot_type_with_cost(parameter, budget)
                                .map_err(|error| ReachedModelError::Exact {
                                    prior_work: budget.current(),
                                    error: Box::new(error),
                                })?
                            {
                                self.follow_member_type(&member, &mut pending, budget, &id)?;
                            }
                        }
                        if let Some(result) = &operation.result {
                            if let Some(member) = model
                                .slot_type_with_cost(result, budget)
                                .map_err(|error| ReachedModelError::Exact {
                                    prior_work: budget.current(),
                                    error: Box::new(error),
                                })?
                            {
                                self.follow_member_type(&member, &mut pending, budget, &id)?;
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
        budget: &mut ProjectionRead<'_, '_>,
    ) -> Result<ReachedModelRead, ReachedModelError> {
        let before = budget.begin();
        let previous_locus = budget.active_locus();
        let previous_mode = budget.exact_diagnostics();
        budget.set_exact_diagnostics(true);
        budget.set_active_locus(Some(NativeJoinLocus {
            source: NativeJoinLocusSource::MonitorSeed(0),
            form: "reached_model",
        }));
        let result = (|| {
            let graph = self
                .selected_graph_walk(budget)
                .map_err(ReachedModelError::Walk)?;
            retain(budget, 1)?;
            let mut reached = BTreeSet::new();
            for (index, id) in graph.nodes.into_iter().enumerate() {
                budget.set_active_locus(Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::ReachedRow(index),
                    form: "reached_graph_set",
                }));
                charge(budget, &id)?;
                retain(budget, 1)?;
                reached.insert(id);
            }
            self.followed_model_nodes(&mut reached, budget)?;
            retain(budget, 4)?;
            let mut model_declarations = BTreeSet::new();
            let mut model_records = BTreeSet::new();
            let mut model_enums = BTreeSet::new();
            let mut source_unit_declarations = BTreeSet::new();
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
                    retain(budget, 1)?;
                    model_declarations.insert(identity);
                    if form == DeclarationForm::RecordValueType {
                        retain(budget, 1)?;
                        model_records.insert(identity);
                    }
                    if form == DeclarationForm::VariantType {
                        retain(budget, 1)?;
                        model_enums.insert(identity);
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
                            retain(budget, 1)?;
                            model_declarations.insert((identity.as_ref(), node.as_ref()));
                        }
                        Some(CheckedNodeOwner::Source {
                            authority,
                            identity,
                        }) => {
                            if let Some(declaration) = &node.declaration {
                                retain(budget, 1)?;
                                source_unit_declarations.insert((
                                    authority.as_ref(),
                                    identity.as_ref(),
                                    declaration.qualified_name.as_slice(),
                                ));
                            }
                        }
                        _ => {}
                    }
                }
            }
            retain(budget, 7)?;
            let mut declarations = Vec::new();
            let mut fields = Vec::new();
            let mut tuples = Vec::new();
            let mut source_units = Vec::new();
            let mut enum_declarations = Vec::new();
            let mut enum_members = Vec::new();
            let mut enum_shapes = Vec::new();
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
                    retain(budget, storage::stage_declaration(row).saturating_add(1))?;
                    declarations.push(row.clone());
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
                    retain(budget, storage::stage_field(row).saturating_add(1))?;
                    fields.push(row.clone());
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
                    retain(budget, storage::runtime_tuple(row).saturating_add(1))?;
                    tuples.push(row.clone());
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
                    retain(budget, storage::runtime_source_unit(row).saturating_add(1))?;
                    source_units.push(row.clone());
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
                    retain(
                        budget,
                        storage::model_enum_declaration(row).saturating_add(1),
                    )?;
                    enum_declarations.push(row.clone());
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
                    retain(budget, storage::model_enum_member(row).saturating_add(1))?;
                    enum_members.push(row.clone());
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
                    retain(budget, storage::model_enum_shape(row).saturating_add(1))?;
                    enum_shapes.push(row.clone());
                }
            }
            let identities = SelectedExactIdentities::from_stage_rows(
                self.package,
                declarations,
                fields,
                budget.native,
                budget.cursor,
            )
            .map_err(|error| ReachedModelError::Exact {
                prior_work: budget.current(),
                error: Box::new(error),
            })?;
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
                .map_err(|error| enum_error(error, budget.current()))?;
            let identities = identities
                .with_model_enum_shapes(&selected_enums, budget)
                .map_err(|error| ReachedModelError::Exact {
                    prior_work: budget.current(),
                    error: Box::new(error),
                })?;
            let identities = identities
                .with_model_union_rows_over(
                    self.package,
                    rows.tuples,
                    rows.model_unions,
                    &reached,
                    budget,
                )
                .map_err(|error| ReachedModelError::Exact {
                    prior_work: budget.current(),
                    error: Box::new(error),
                })?;
            let prior_projection_work = budget.consumed().work - before.work;
            let types = self
                .package
                .project_type_declarations_for_nodes(
                    &identities,
                    &tuples,
                    &source_units,
                    budget.native,
                    Some(&reached),
                    prior_projection_work,
                    budget.cursor,
                )
                .map_err(ReachedModelError::Types)?;
            Ok(ReachedModelRead {
                types,
                enums: selected_enums,
                identities,
                reached,
                work: budget.current() - before.work,
            })
        })();
        budget.set_active_locus(previous_locus);
        budget.set_exact_diagnostics(previous_mode);
        if result.is_ok() {
            budget.finish(before);
        } else {
            budget.abort();
        }
        result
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
    use crate::checked_package::v2::NativeJoinBudget;

    fn reached_accounting(error: &ReachedModelError) -> Option<&GrantStop> {
        match error {
            ReachedModelError::Accounting(cause)
            | ReachedModelError::Walk(RuntimeWalkError::Accounting(cause)) => Some(cause.as_ref()),
            ReachedModelError::Exact { error, .. } => error.accounting.as_deref(),
            ReachedModelError::Types(error) => error.accounting.as_deref(),
            _ => None,
        }
    }
    use crate::checked_package::v2::{
        CheckedPackageReadLimits, CheckedPackageV2, CheckedPackageV2ReadResult,
    };
    use crate::checked_package::v2::{
        ExactTypeProjectionErrorCode, SelectedExactDeclarationForm, SelectedExactIdentity,
    };
    use crate::{
        NativeJoinChargeKind, SelectedModelEnumErrorCode, SelectedModelUnionPayload,
        SelectedMonitorClosureRows, SelectedMonitorTypeClosureError,
        SelectedMonitorTypeClosureErrorCode,
    };
    use filament_exact::{
        CollectionKind, CollectionType, EffectiveId, Location, MemberId, MemberOwner, NodeKey,
        Origin, OriginalDeclarationKey, PathSegment, Presence, Role, UnionMember, UnitId,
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
            .clock_for_claim(
                &clause,
                &occurrence,
                &mut NativeJoinBudget::new(0, u64::MAX),
                &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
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
        let key = NodeKey::new(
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
            Location::new(key, Origin::new(Role::from("expression"), 0)),
        )]
    }

    /// Project `package` with the fixture's source rows plus `wrappers`, and
    /// return the reached equality occurrences and the projected Exact type nodes.
    fn project_closure(
        package: &CheckedPackageV2,
        wrappers: Vec<crate::SelectedSourceCollectionRow>,
    ) -> Result<
        (Vec<crate::CheckedOccurrence>, Vec<ValueType>),
        Box<super::super::selected_type_closure::SelectedMonitorTypeClosureError>,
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
        let closure = plan.project_selected_type_closure(
            rows,
            &mut NativeJoinBudget::new(0, u64::MAX),
            &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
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
                .map(|projection| projection.value_type().clone())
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
            value_type: ValueType::collection(CollectionType::new(
                CollectionKind::Sequence,
                ValueType::Integer,
                Some(filament_exact::CardinalityBound::new(0, 3).unwrap()),
            )),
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
            let mut measured_native = NativeJoinBudget::new(0, u64::MAX);
            let mut measured_account = crate::reader_test_account::read_account_with_work(u64::MAX);
            let mut measured_cursor = measured_account.cursor();
            let measured = ProjectionRead::new(&mut measured_native, &mut measured_cursor);
            let closure = plan
                .project_selected_type_closure(rows, measured.native, measured.cursor)
                .unwrap_or_else(|error| panic!("model={model}: {error:?}"));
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
                .project_selected_type_closure(
                    rows,
                    &mut NativeJoinBudget::new(0, u64::MAX),
                    &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
                )
                .unwrap();
            assert_eq!(closure.tick_unit_dimension(), &dimension);
            // The seed charge is the first unpaid charge at some small allowance.
            let spent = measured.consumed();
            // Some work allowance makes the tick-unit seed the first unpaid
            // charge: its own charge is denied at the seed's locus, and the walk
            // stops without overspending.
            let tick_index = 8 + [
                plan.init(),
                plan.on_event(),
                plan.on_watermark(),
                plan.on_gap(),
            ]
            .iter()
            .map(|entry| entry.parameter_types().len() + 1)
            .sum::<usize>();
            let tick_seed = crate::NativeJoinLocusSource::MonitorSeed(tick_index);
            let mut first = None;
            for work in 0..spent.work {
                let mut walk_native = NativeJoinBudget::new(0, u64::MAX);
                let mut walk_account = crate::reader_test_account::read_account_with_work(work);
                let mut walk_cursor = walk_account.cursor();
                let mut walk = ProjectionRead::new(&mut walk_native, &mut walk_cursor);
                let RuntimeWalkError::Accounting(cause) =
                    plan.selected_graph_walk(&mut walk).unwrap_err()
                else {
                    panic!("work refusal at caller Cursor");
                };
                if walk.active_locus().map(|locus| locus.source) == Some(tick_seed) {
                    first = Some((work, cause));
                    break;
                }
            }
            let (work, denied) = first.expect("the tick-unit seed is charged");
            assert_eq!(
                crate::checked_package::v2::equality_projection::denied_counter(&denied)
                    .unwrap()
                    .counter,
                filament_exact::accounting_v2::Counter::Work
            );
            let mut below_native = NativeJoinBudget::new(0, u64::MAX);
            let mut below_account = crate::reader_test_account::read_account_with_work(work);
            let mut below_cursor = below_account.cursor();
            let mut below = ProjectionRead::new(&mut below_native, &mut below_cursor);
            assert!(plan.selected_graph_walk(&mut below).is_err());
            assert!(below.consumed().work <= work, "refused before overspending");
            // Exact allowance succeeds; one unit below either resource refuses.
            let rows = parts.view(&authority);
            plan_for(&package)
                .project_selected_type_closure(
                    rows,
                    &mut NativeJoinBudget::new(0, spent.storage),
                    &mut crate::reader_test_account::read_account_with_work(spent.work).cursor(),
                )
                .expect("exact allowance");
            for (w, s) in [
                (spent.work - 1, spent.storage),
                (spent.work, spent.storage - 1),
            ] {
                let rows = parts.view(&authority);
                assert!(plan_for(&package)
                    .project_selected_type_closure(
                        rows,
                        &mut NativeJoinBudget::new(0, s),
                        &mut crate::reader_test_account::read_account_with_work(w).cursor()
                    )
                    .is_err());
            }
        }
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
                &mut NativeJoinBudget::new(0, u64::MAX),
                &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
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
        let unit = serde_json::to_string(&key("Second").to_string()).unwrap();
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
        plan.clock_for_claim(
            plan.clause(),
            &occurrence,
            &mut NativeJoinBudget::new(0, u64::MAX),
            &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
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
            &mut ProjectionRead::new(
                &mut NativeJoinBudget::new(0, u64::MAX),
                &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
            ),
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
            key("Subject").to_string()
        );
    }

    #[trace("TC-471", "FR-361-AC-3")]
    #[test]
    fn a_two_level_object_subject_is_the_fr150_text_root_innermost() {
        let (_, package) = dense_closure();
        let root = EffectiveId::new(
            None,
            OriginalDeclarationKey::new("pkg/root", "ix://root/Outer"),
        );
        let leaf = EffectiveId::new(
            Some(root),
            OriginalDeclarationKey::new("pkg/leaf", "ix://leaf/Inner"),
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

    /// Every charge of `read`, found by walking the allowance: the charge that
    /// refuses at allowance `a` started after `consumed` units and asked for
    /// `amount`; allowance `consumed + amount - 1` is the exact one-below, and
    /// must refuse that same charge at that same locus. Allowance
    /// `consumed + amount` pays it, so the walk moves to the next charge.
    fn each_charge_refuses_exactly_one_below<T: std::fmt::Debug>(
        kind: NativeJoinChargeKind,
        read: impl Fn(&mut ProjectionRead<'_, '_>) -> Result<T, Box<SelectedMonitorTypeClosureError>>,
    ) -> Vec<(crate::NativeJoinLocus, u128)> {
        use super::super::selected_type_closure::MonitorReadFixture;
        let budget_for = |allowance: u64| match kind {
            NativeJoinChargeKind::Work => MonitorReadFixture::new(allowance, u64::MAX),
            NativeJoinChargeKind::Storage => MonitorReadFixture::new(u64::MAX, allowance),
        };
        let consumed = |budget: &mut MonitorReadFixture| match kind {
            NativeJoinChargeKind::Work => budget.consumed().work,
            NativeJoinChargeKind::Storage => budget.consumed().storage,
        };
        let denied_amount = |error: &SelectedMonitorTypeClosureError| match kind {
            NativeJoinChargeKind::Work => {
                let denied = error
                    .accounting
                    .as_deref()
                    .and_then(crate::checked_package::v2::equality_projection::denied_counter)
                    .expect("the Cursor reported its denied counter");
                assert_eq!(denied.counter, filament_exact::accounting_v2::Counter::Work);
                u128::from(denied.next)
            }
            NativeJoinChargeKind::Storage => {
                let denied = error.denied.expect("native storage refusal");
                assert_eq!(denied.kind, NativeJoinChargeKind::Storage);
                denied.amount
            }
        };
        let mut charges = Vec::new();
        let mut allowance = 0_u64;
        loop {
            let mut budget = budget_for(allowance);
            let Err(error) = budget.with_read(&read) else {
                return charges;
            };
            let denied = denied_amount(&error);
            let before = consumed(&mut budget);
            let locus = error.denied_locus.expect("a refusal names its locus");
            let amount = u64::try_from(denied).expect("a small charge");
            assert!(
                before <= allowance && allowance < before + amount,
                "allowance {allowance}: {before} + {amount}"
            );
            let below = before + amount - 1;
            let mut budget = budget_for(below);
            let again = budget.with_read(&read).expect_err("one below refuses");
            let repeated = denied_amount(&again);
            assert_eq!(
                (repeated, consumed(&mut budget)),
                (denied, before),
                "one below {before} + {amount}"
            );
            assert_eq!(
                again.denied_locus,
                Some(locus),
                "one below {before} + {amount}"
            );
            charges.push((locus, denied));
            allowance = before + amount;
        }
    }

    #[trace("TC-471", "FR-361-AC-4")]
    #[test]
    fn layout_context_succeeds_at_the_exact_allowance_and_refuses_one_below() {
        let (_, package) = dense_closure();
        let parts = TickRows::new(&package);
        let authority = test_authority(&package);
        let plan = plan_for(&package);
        let mut measured_native = NativeJoinBudget::new(0, u64::MAX);
        let mut measured_account = crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut measured_cursor = measured_account.cursor();
        let measured = ProjectionRead::new(&mut measured_native, &mut measured_cursor);
        let closure = plan
            .project_selected_type_closure(parts.view(&authority), measured.native, measured.cursor)
            .unwrap();
        let spent = measured.consumed();
        let again = package.clone();
        let mut clone_budget_native = NativeJoinBudget::new(0, spent.storage);
        let mut clone_budget_account =
            crate::reader_test_account::read_account_with_work(spent.work);
        let mut clone_budget_cursor = clone_budget_account.cursor();
        let clone_budget = ProjectionRead::new(&mut clone_budget_native, &mut clone_budget_cursor);
        let cloned = plan_for(&again)
            .project_selected_type_closure(
                parts.view(&authority),
                clone_budget.native,
                clone_budget.cursor,
            )
            .expect("exact allowance on a clone");
        assert_eq!(cloned.layout_context(), closure.layout_context());
        assert_eq!(clone_budget.consumed(), spent);
        // The layout read itself, charge by charge, on both resources.
        let clock = claim_clock(&plan, &package);
        let rows = parts.view(&authority);
        let read =
            |budget: &mut ProjectionRead<'_, '_>| plan.layout_context(&rows, &clock, 0, budget);
        for kind in [NativeJoinChargeKind::Work, NativeJoinChargeKind::Storage] {
            let charges = each_charge_refuses_exactly_one_below(kind, read);
            let forms: std::collections::BTreeSet<_> = charges
                .iter()
                .map(|(locus, _)| {
                    assert_eq!(locus.source, crate::NativeJoinLocusSource::MonitorSeed(0));
                    locus.form
                })
                .collect();
            assert_eq!(
                forms,
                ["selected_clock_binding", "selected_layout_context"].into(),
                "{kind:?}"
            );
        }
        // Whole closure: one below on either resource still refuses.
        for (work, storage) in [
            (spent.work - 1, spent.storage),
            (spent.work, spent.storage - 1),
        ] {
            assert!(plan
                .project_selected_type_closure(
                    parts.view(&authority),
                    &mut NativeJoinBudget::new(0, storage),
                    &mut crate::reader_test_account::read_account_with_work(work).cursor()
                )
                .is_err());
        }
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
                    &mut NativeJoinBudget::new(0, u64::MAX),
                    &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
                )
                .expect("the tick closure reads");
            let layout = closure.layout_context();
            let clock = claim_clock(&plan, &package);
            let rows = parts.view(&authority);
            let read =
                |budget: &mut ProjectionRead<'_, '_>| plan.layout_context(&rows, &clock, 0, budget);
            for kind in [NativeJoinChargeKind::Work, NativeJoinChargeKind::Storage] {
                each_charge_refuses_exactly_one_below(kind, read);
            }
            (
                std::str::from_utf8(layout.clock_binding())
                    .unwrap()
                    .to_owned(),
                layout.subject().to_owned(),
            )
        };
        let unit = serde_json::to_string(&key("Second").to_string()).unwrap();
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

    /// An identity whose `Display` is not 64 bytes is paid for exactly, and one
    /// that changes length between its two renderings is refused unbuilt.
    #[trace("TC-471", "FR-361-AC-4")]
    #[test]
    fn an_identity_text_is_paid_at_its_measured_length() {
        use super::super::layout_context::hex_text;
        struct Shown(&'static str);
        impl std::fmt::Display for Shown {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.0)
            }
        }
        struct Growing(std::cell::Cell<bool>);
        impl std::fmt::Display for Growing {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(if self.0.replace(true) {
                    "much longer"
                } else {
                    "short"
                })
            }
        }
        let (_, package) = dense_closure();
        let at = plan_for(&package).clause().clone();
        for text in [
            "",
            "ab",
            "a text much longer than sixty-four bytes: 0123456789012345678901234567890123456789",
        ] {
            let mut budget_native = NativeJoinBudget::new(0, u64::MAX);
            let mut budget_account = crate::reader_test_account::read_account_with_work(u64::MAX);
            let mut budget_cursor = budget_account.cursor();
            let mut budget = ProjectionRead::new(&mut budget_native, &mut budget_cursor);
            assert_eq!(hex_text(&Shown(text), &at, &mut budget).unwrap(), text);
            assert_eq!(budget.consumed().storage, text.len() as u64 + 1, "{text:?}");
            let mut below_native = NativeJoinBudget::new(0, text.len() as u64);
            let mut below_account = crate::reader_test_account::read_account_with_work(u64::MAX);
            let mut below_cursor = below_account.cursor();
            let mut below = ProjectionRead::new(&mut below_native, &mut below_cursor);
            let error = hex_text(&Shown(text), &at, &mut below).expect_err("one below");
            assert_eq!(
                error.code,
                SelectedMonitorTypeClosureErrorCode::StorageLimit
            );
        }
        let mut budget_native = NativeJoinBudget::new(0, u64::MAX);
        let mut budget_account = crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut budget_cursor = budget_account.cursor();
        let mut budget = ProjectionRead::new(&mut budget_native, &mut budget_cursor);
        let error = hex_text(&Growing(false.into()), &at, &mut budget).expect_err("unstable");
        assert_eq!(
            error.code,
            SelectedMonitorTypeClosureErrorCode::Authority(
                crate::SelectedMonitorAuthorityErrorCode::LayoutIdentityUnavailable
            )
        );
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
            &mut ProjectionRead::new(
                &mut NativeJoinBudget::new(0, u64::MAX),
                &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
            ),
        )
        .expect("declared");
        assert_eq!(name, "Example.Timed");
        // One-below on its storage refuses at its own charge.
        let mut exact_native = NativeJoinBudget::new(0, u64::MAX);
        let mut exact_account = crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut exact_cursor = exact_account.cursor();
        let mut exact = ProjectionRead::new(&mut exact_native, &mut exact_cursor);
        super::super::layout_context::declared_name(&package, timed_root, &mut exact).unwrap();
        let spent = exact.consumed();
        for (work, storage) in [
            (spent.work - 1, spent.storage),
            (spent.work, spent.storage - 1),
        ] {
            assert!(super::super::layout_context::declared_name(
                &package,
                timed_root,
                &mut ProjectionRead::new(
                    &mut NativeJoinBudget::new(0, storage),
                    &mut crate::reader_test_account::read_account_with_work(work).cursor()
                )
            )
            .is_err());
        }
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
                &mut NativeJoinBudget::new(0, u64::MAX),
                &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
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
                &mut ProjectionRead::new(
                    &mut NativeJoinBudget::new(0, u64::MAX),
                    &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
                ),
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
        compound_unit.units[at].unit_id = UnitId::Compound(Box::new([]));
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
        package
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
                &mut ProjectionRead::new(
                    &mut NativeJoinBudget::new(0, u64::MAX),
                    &mut crate::reader_test_account::read_account_with_work(limit).cursor(),
                ),
            )
    }

    fn key(name: &str) -> NodeKey {
        NodeKey::new("producer-stage", vec![PathSegment::Text(name.into())], 0).unwrap()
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
                SelectedExactIdentity::Object(EffectiveId::new(
                    None,
                    OriginalDeclarationKey::new(model, object_original),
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
                    MemberId::new(MemberOwner::Node(key), name).unwrap(),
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
                                value_type: Some(ValueType::Integer),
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
                                value_type: Some(ValueType::Integer),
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
                                UnionMember::from_admitted(settled.clone(), name.as_ref()).unwrap(),
                                payload_nodes.clone(),
                                vec![ValueType::Integer; payload_nodes.len()],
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
                        value_type: ValueType::collection(CollectionType::new(
                            CollectionKind::Sequence,
                            ValueType::Integer,
                            None,
                        )),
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
                        value_type: ValueType::map(
                            filament_exact::MapType::new(
                                filament_exact::ValueType::String,
                                ValueType::Integer,
                                None,
                            )
                            .expect("a string map key is a leaf"),
                        ),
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
                ValueType::map(
                    filament_exact::MapType::new(filament_exact::ValueType::String, value, None)
                        .expect("a string map key is a leaf"),
                )
            } else {
                ValueType::collection(CollectionType::new(CollectionKind::Sequence, value, None))
            };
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
    fn selected_monitor_closure_reuses_caller_cursor_for_reached_model_facts() {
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
        let mut budget_native = NativeJoinBudget::new(0, u64::MAX);
        let mut budget_account = crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut budget_cursor = budget_account.cursor();
        let budget = ProjectionRead::new(&mut budget_native, &mut budget_cursor);
        let closure = plan
            .project_selected_type_closure(rows, budget.native, budget.cursor)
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
        assert_eq!(record.members[1].value_type, Some(ValueType::Integer));
        let used = budget.consumed();
        assert_eq!(closure.work(), used.work);
        let mut model_budget_native = NativeJoinBudget::new(0, u64::MAX);
        let mut model_budget_account = crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut model_budget_cursor = model_budget_account.cursor();
        let mut model_budget =
            ProjectionRead::new(&mut model_budget_native, &mut model_budget_cursor);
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
        let mut source_budget_native = NativeJoinBudget::new(0, u64::MAX);
        let mut source_budget_account =
            crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut source_budget_cursor = source_budget_account.cursor();
        let source_budget =
            ProjectionRead::new(&mut source_budget_native, &mut source_budget_cursor);
        SelectedExactIdentities::empty()
            .with_source_record_rows(
                &package,
                source_records.clone(),
                source_budget.native,
                source_budget.cursor,
            )
            .expect("individually affordable source join");
        let mut equality_budget_native = NativeJoinBudget::new(0, u64::MAX);
        let mut equality_budget_account =
            crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut equality_budget_cursor = equality_budget_account.cursor();
        let equality_budget =
            ProjectionRead::new(&mut equality_budget_native, &mut equality_budget_cursor);
        let native_equality = package
            .admitted_equality(
                &equality_apps[0].application,
                &equality_apps[0].occurrence,
                &equality_apps,
                &[],
                &source_units,
                equality_budget.native,
                equality_budget.cursor,
            )
            .expect("individually affordable equality read");
        assert_eq!(native_equality, equality.decision);
        let combined_short = model_budget
            .consumed()
            .work
            .max(source_budget.consumed().work)
            .max(equality_budget.consumed().work);
        assert!(combined_short < used.work);
        let mut combined_budget_native = NativeJoinBudget::new(0, used.storage);
        let mut combined_budget_account =
            crate::reader_test_account::read_account_with_work(combined_short);
        let mut combined_budget_cursor = combined_budget_account.cursor();
        let combined_budget =
            ProjectionRead::new(&mut combined_budget_native, &mut combined_budget_cursor);
        assert_eq!(
            plan.project_selected_type_closure(
                rows,
                combined_budget.native,
                combined_budget.cursor
            )
            .expect_err("combined charge refuses")
            .code,
            super::super::selected_type_closure::SelectedMonitorTypeClosureErrorCode::WorkLimit
        );
        let mut exact_native = NativeJoinBudget::new(0, used.storage);
        let mut exact_account = crate::reader_test_account::read_account_with_work(used.work);
        let mut exact_cursor = exact_account.cursor();
        let exact = ProjectionRead::new(&mut exact_native, &mut exact_cursor);
        assert_eq!(
            plan.project_selected_type_closure(rows, exact.native, exact.cursor)
                .unwrap()
                .exact_types()
                .len(),
            closure.exact_types().len()
        );
        let mut short_native = NativeJoinBudget::new(0, used.storage);
        let mut short_account = crate::reader_test_account::read_account_with_work(used.work - 1);
        let mut short_cursor = short_account.cursor();
        let short = ProjectionRead::new(&mut short_native, &mut short_cursor);
        assert_eq!(
            plan.project_selected_type_closure(rows, short.native, short.cursor)
                .expect_err("work refusal")
                .code,
            super::super::selected_type_closure::SelectedMonitorTypeClosureErrorCode::WorkLimit
        );
        assert!(short.consumed().work < used.work);
        let mut short_storage_native = NativeJoinBudget::new(0, used.storage - 1);
        let mut short_storage_account =
            crate::reader_test_account::read_account_with_work(used.work);
        let mut short_storage_cursor = short_storage_account.cursor();
        let short_storage =
            ProjectionRead::new(&mut short_storage_native, &mut short_storage_cursor);
        assert_eq!(
            plan.project_selected_type_closure(rows, short_storage.native, short_storage.cursor)
                .expect_err("storage refusal")
                .code,
            super::super::selected_type_closure::SelectedMonitorTypeClosureErrorCode::StorageLimit
        );
        assert!(short_storage.first_unpaid_locus().is_some());
        let mut zero_storage_native = NativeJoinBudget::new(0, 0);
        let mut zero_storage_account =
            crate::reader_test_account::read_account_with_work(used.work);
        let mut zero_storage_cursor = zero_storage_account.cursor();
        let zero_storage = ProjectionRead::new(&mut zero_storage_native, &mut zero_storage_cursor);
        let compact = plan
            .project_selected_type_closure(rows, zero_storage.native, zero_storage.cursor)
            .expect_err("zero storage refusal");
        assert_eq!(
            compact.code,
            super::super::selected_type_closure::SelectedMonitorTypeClosureErrorCode::StorageLimit
        );
        assert_eq!(compact.at, None);
        assert_eq!(compact.denied.unwrap().kind, NativeJoinChargeKind::Storage);
        let cloned = package.clone();
        let mut cloned_budget_native = NativeJoinBudget::new(0, used.storage);
        let mut cloned_budget_account =
            crate::reader_test_account::read_account_with_work(used.work);
        let mut cloned_budget_cursor = cloned_budget_account.cursor();
        let cloned_budget =
            ProjectionRead::new(&mut cloned_budget_native, &mut cloned_budget_cursor);
        let cloned_closure = cloned
            .monitor_plans()
            .next()
            .unwrap()
            .project_selected_type_closure(rows, cloned_budget.native, cloned_budget.cursor)
            .unwrap();
        assert_eq!(cloned_budget.consumed(), used);
        assert_eq!(cloned_closure.model_types(), closure.model_types());
        assert_eq!(cloned_closure.identities(), closure.identities());
        assert_eq!(cloned_closure.exact_types(), closure.exact_types());
        assert_eq!(cloned_closure.equalities(), closure.equalities());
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
                    budget: &mut ProjectionRead<'_, '_>| {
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
                budget.native,
                budget.cursor,
            )
            .map(|closure| closure.equalities().to_vec())
        };
        let mut short_budget_native = NativeJoinBudget::new(0, u64::MAX);
        let mut short_budget_account = crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut short_budget_cursor = short_budget_account.cursor();
        let mut short_budget =
            ProjectionRead::new(&mut short_budget_native, &mut short_budget_cursor);
        read(&applications, &mut short_budget).expect("short key closure");
        let short_charge = short_budget.consumed();
        let width = usize::try_from(short_charge.storage).unwrap() + 1024;
        let long_key = NodeKey::new(
            package.name(),
            vec![PathSegment::Text("x".repeat(width))],
            0,
        )
        .unwrap();
        let mut long_applications = applications.clone();
        long_applications[0].node_key = long_key.clone();
        long_applications[0].location =
            Location::new(long_key.clone(), Origin::new(Role::from("expression"), 0));
        let mut ample_native = NativeJoinBudget::new(0, u64::MAX);
        let mut ample_account = crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut ample_cursor = ample_account.cursor();
        let mut ample = ProjectionRead::new(&mut ample_native, &mut ample_cursor);
        let closure = read(&long_applications, &mut ample).expect("long key closure");
        let exact_charge = ample.consumed();
        assert_eq!(closure[0].decision.application(), &long_key);
        assert!(exact_charge.storage >= short_charge.storage + (width as u64 - 16) * 2);
        assert!(exact_charge.work > short_charge.work);
        let mut exact_native = NativeJoinBudget::new(0, exact_charge.storage);
        let mut exact_account =
            crate::reader_test_account::read_account_with_work(exact_charge.work);
        let mut exact_cursor = exact_account.cursor();
        let mut exact = ProjectionRead::new(&mut exact_native, &mut exact_cursor);
        assert_eq!(read(&long_applications, &mut exact).unwrap(), closure);

        let mut probe_native = NativeJoinBudget::new(0, short_charge.storage);
        let mut probe_account =
            crate::reader_test_account::read_account_with_work(exact_charge.work);
        let mut probe_cursor = probe_account.cursor();
        let mut probe = ProjectionRead::new(&mut probe_native, &mut probe_cursor);
        let refusal =
            read(&long_applications, &mut probe).expect_err("long key exceeds short allowance");
        assert_eq!(
            refusal.code,
            super::super::selected_type_closure::SelectedMonitorTypeClosureErrorCode::StorageLimit
        );
        let denied = refusal.denied.expect("first unpaid key bytes");
        assert_eq!(denied.kind, NativeJoinChargeKind::Storage);
        assert_eq!(denied.amount, width as u128 + 1);
        assert_eq!(
            refusal.denied_locus.unwrap().source,
            NativeJoinLocusSource::ReachedRow(0)
        );
        assert_eq!(
            refusal.denied_locus.unwrap().form,
            "equality_application_selection"
        );
        assert_eq!(refusal.at, None);
        let one_below = probe.consumed().storage + u64::try_from(denied.amount).unwrap() - 1;
        let mut one_below_budget_native = NativeJoinBudget::new(0, one_below);
        let mut one_below_budget_account =
            crate::reader_test_account::read_account_with_work(exact_charge.work);
        let mut one_below_budget_cursor = one_below_budget_account.cursor();
        let mut one_below_budget =
            ProjectionRead::new(&mut one_below_budget_native, &mut one_below_budget_cursor);
        let one_below_refusal = read(&long_applications, &mut one_below_budget)
            .expect_err("one below key charge stops before selected-row clone");
        assert_eq!(one_below_refusal.denied, Some(denied));
        assert_eq!(one_below_refusal.denied_locus, refusal.denied_locus);
        assert_eq!(
            one_below_budget.consumed().storage,
            probe.consumed().storage
        );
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
            plan.project_selected_type_closure(
                rows,
                &mut NativeJoinBudget::new(0, u64::MAX),
                &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
            )
            .map(|closure| (closure.work(), closure.identities().clone()))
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
            plan.project_selected_type_closure(
                rows,
                &mut NativeJoinBudget::new(0, u64::MAX),
                &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
            )
            .map(|closure| (closure.work(), closure.equalities().to_vec()))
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
        stale_equality[0].node_key = NodeKey::new(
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
        let mut diagnostic_budget_native = NativeJoinBudget::new(0, u64::MAX);
        let mut diagnostic_budget_account =
            crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut diagnostic_budget_cursor = diagnostic_budget_account.cursor();
        let diagnostic_budget =
            ProjectionRead::new(&mut diagnostic_budget_native, &mut diagnostic_budget_cursor);
        let semantic = plan
            .project_selected_type_closure(
                missing_rows,
                diagnostic_budget.native,
                diagnostic_budget.cursor,
            )
            .expect_err("complete diagnostic");
        assert_eq!(
            semantic.code,
            Code::Exact(ExactTypeProjectionErrorCode::UnavailableIdentityWitness)
        );
        let mut short_diagnostic_native =
            NativeJoinBudget::new(0, diagnostic_budget.consumed().storage - 1);
        let mut short_diagnostic_account =
            crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut short_diagnostic_cursor = short_diagnostic_account.cursor();
        let short_diagnostic =
            ProjectionRead::new(&mut short_diagnostic_native, &mut short_diagnostic_cursor);
        let compact = plan
            .project_selected_type_closure(
                missing_rows,
                short_diagnostic.native,
                short_diagnostic.cursor,
            )
            .expect_err("diagnostic storage refusal");
        assert_eq!(
            compact.code,
            Code::Exact(ExactTypeProjectionErrorCode::ExhaustedStorage)
        );
        assert_eq!(compact.at, None);
        assert!(compact.denied_locus.is_some());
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
                &mut NativeJoinBudget::new(0, u64::MAX),
                &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
            )
            .expect_err("unrepresentable reached type");
        assert_eq!(
            error.code,
            Code::Exact(ExactTypeProjectionErrorCode::UnsupportedExactType),
            "first native locus: {:?}",
            error.at
        );
    }

    /// Trace: FR-357, FR-357-AC-13. The admitted root reaches exactly the
    /// record, object and unit facts asserted below.
    #[trace("TC-469", "FR-357", "FR-357-AC-13", "FR-357-AC-14")]
    #[test]
    fn self_contained_model_fact_monitor_admits() {
        let package = admitted_monitor();
        assert_eq!(package.monitor_plans().len(), 1);
        let (declarations, fields, source_units) = producer_rows(&package);
        let result = read(&package, &declarations, &fields, &source_units, u64::MAX)
            .expect("reached model read");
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
        assert_eq!(result.work, result.types.work());
        let mut with_unrelated = declarations.clone();
        with_unrelated.push(SelectedExactDeclarationRow::new(
            selected_node(&package, "ix://test/families/Flow"),
            "test/families",
            SelectedExactDeclarationForm::ObjectType,
            "ix://test/families/Flow",
            SelectedExactIdentity::Object(EffectiveId::new(
                None,
                OriginalDeclarationKey::new("test/families", "ix://test/families/Flow"),
            )),
        ));
        let unrelated = read(&package, &with_unrelated, &fields, &source_units, u64::MAX)
            .expect("unreached selected declaration is not projected");
        assert_eq!(unrelated.types.records(), result.types.records());
        assert_eq!(unrelated.types.objects(), result.types.objects());
        assert!(unrelated.work > result.work);
        assert_eq!(
            read(&package, &declarations, &fields, &source_units, result.work)
                .unwrap()
                .types,
            result.types
        );
        match read(
            &package,
            &declarations,
            &fields,
            &source_units,
            result.work - 1,
        ) {
            Err(ReachedModelError::Accounting(_))
            | Err(ReachedModelError::Walk(RuntimeWalkError::Accounting(_))) => {}
            Err(ReachedModelError::Exact { error, .. }) => assert_eq!(
                error.code,
                crate::ExactTypeProjectionErrorCode::ExhaustedWork
            ),
            Err(ReachedModelError::Types(error)) => assert_eq!(
                error.code,
                crate::ExactTypeProjectionErrorCode::ExhaustedWork
            ),
            other => panic!("one below shared work limit refuses: {other:?}"),
        }
        let cloned = package.clone();
        assert_eq!(
            read(&cloned, &declarations, &fields, &source_units, result.work)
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
        let expected = read(&baseline, &declarations, &fields, &units, u64::MAX)
            .expect("baseline reached facts");
        let actual = read(
            &with_unrelated,
            &declarations,
            &fields,
            &units,
            expected.work,
        )
        .expect("unrelated selected model uses the same exact allowance");
        assert_eq!(actual.work, expected.work);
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
            if at == &missing_record()),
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
            if at == &missing_record()),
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
            if at == &account),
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
            if error.code == SelectedModelEnumErrorCode::UnavailableWitness && error.node == variant),
            "{error:?}"
        );
    }

    #[trace("TC-470", "FR-360-AC-1", "FR-360-AC-2", "FR-360-AC-3", "FR-360-AC-4")]
    #[test]
    fn reached_read_shares_exact_work_storage_and_restores_caller_context() {
        let package = admitted_monitor();
        let (declarations, fields, source_units) = producer_rows(&package);
        let plan = package.monitor_plans().next().unwrap();
        let read = |budget: &mut ProjectionRead<'_, '_>| {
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
        let mut generous_native = NativeJoinBudget::new(0, u64::MAX);
        let mut generous_account = crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut generous_cursor = generous_account.cursor();
        let mut generous = ProjectionRead::new(&mut generous_native, &mut generous_cursor);
        generous.set_active_locus(caller);
        let complete = read(&mut generous).unwrap();
        let used = generous.consumed();
        assert_eq!(complete.work, used.work);
        assert_eq!(
            generous.native.last_success_delta().unwrap().storage,
            used.storage
        );
        assert_eq!(generous.active_locus(), caller);
        assert!(!generous.exact_diagnostics());
        let mut exact_native = NativeJoinBudget::new(0, used.storage);
        let mut exact_account = crate::reader_test_account::read_account_with_work(used.work);
        let mut exact_cursor = exact_account.cursor();
        let mut exact = ProjectionRead::new(&mut exact_native, &mut exact_cursor);
        assert_eq!(read(&mut exact).unwrap().types, complete.types);
        assert_eq!(exact.consumed(), used);
        for (work, storage, kind) in [
            (0, u64::MAX, NativeJoinChargeKind::Work),
            (u64::MAX, 0, NativeJoinChargeKind::Storage),
            (used.work - 1, u64::MAX, NativeJoinChargeKind::Work),
            (u64::MAX, used.storage - 1, NativeJoinChargeKind::Storage),
        ] {
            let mut budget_native = NativeJoinBudget::new(0, storage);
            let mut budget_account = crate::reader_test_account::read_account_with_work(work);
            let mut budget_cursor = budget_account.cursor();
            let mut budget = ProjectionRead::new(&mut budget_native, &mut budget_cursor);
            budget.set_active_locus(caller);
            let error = read(&mut budget).unwrap_err();
            if kind == NativeJoinChargeKind::Work {
                assert!(reached_accounting(&error).is_some());
                assert!(budget.consumed().work <= work);
            } else {
                assert_eq!(budget.first_unpaid().unwrap().kind, kind);
                assert!(budget.first_unpaid_locus().is_some());
            }
            assert_eq!(budget.active_locus(), caller);
            assert!(!budget.exact_diagnostics());
            assert_eq!(budget.native.last_success_delta(), None);
            if work == 0 || storage == 0 {
                assert_eq!(budget.consumed().work, 0);
                if storage == 0 {
                    assert_eq!(
                        budget.first_unpaid_locus().unwrap().source,
                        NativeJoinLocusSource::MonitorSeed(0)
                    );
                    assert_eq!(
                        budget.first_unpaid_locus().unwrap().form,
                        "monitor_graph_storage"
                    );
                }
            }
        }
        let mut shared_native = NativeJoinBudget::new(0, u64::MAX);
        let mut shared_account =
            crate::reader_test_account::read_account_with_work(used.work * 2 - 1);
        let mut shared_cursor = shared_account.cursor();
        let mut shared = ProjectionRead::new(&mut shared_native, &mut shared_cursor);
        read(&mut shared).unwrap();
        let first = shared.consumed();
        let stop = read(&mut shared).unwrap_err();
        assert!(shared.consumed().work >= first.work);
        assert!(reached_accounting(&stop).is_some());
        assert_eq!(shared.native.last_success_delta(), None);
    }

    #[trace("TC-470", "FR-360-AC-2", "FR-360-AC-3", "FR-360-AC-5", "FR-352-AC-30")]
    #[test]
    fn reached_enum_shape_uses_the_same_budget_as_model_and_unit_reads() {
        use crate::SelectedModelEnumShapeCaseRow;
        use filament_exact::{EnumShape, VariantId};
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
        let variant = VariantId::new(declaration.node_key.clone(), "Gold").unwrap();
        let shape = SelectedModelEnumShapeRow {
            structural_node: enum_node,
            node_key: declaration.node_key.clone(),
            selected_document: declaration.selected_document.clone(),
            original_identity: declaration.original_identity.clone(),
            shape: EnumShape::new(false, [variant.clone()]),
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
        let read = |budget: &mut ProjectionRead<'_, '_>| {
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
        let mut budget_native = NativeJoinBudget::new(0, u64::MAX);
        let mut budget_account = crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut budget_cursor = budget_account.cursor();
        let mut budget = ProjectionRead::new(&mut budget_native, &mut budget_cursor);
        let complete = read(&mut budget).unwrap();
        assert_eq!(complete.enums, enum_shapes);
        assert!(!complete.types.objects().is_empty());
        assert!(!complete.types.model_units().is_empty());
        let used = budget.consumed();
        let mut exact_native = NativeJoinBudget::new(0, used.storage);
        let mut exact_account = crate::reader_test_account::read_account_with_work(used.work);
        let mut exact_cursor = exact_account.cursor();
        let mut exact = ProjectionRead::new(&mut exact_native, &mut exact_cursor);
        assert_eq!(read(&mut exact).unwrap().types, complete.types);
        let mut exhausted_native = NativeJoinBudget::new(0, used.storage - 1);
        let mut exhausted_account = crate::reader_test_account::read_account_with_work(used.work);
        let mut exhausted_cursor = exhausted_account.cursor();
        let mut exhausted = ProjectionRead::new(&mut exhausted_native, &mut exhausted_cursor);
        assert!(read(&mut exhausted).is_err());
        assert_eq!(
            exhausted.first_unpaid().unwrap().kind,
            NativeJoinChargeKind::Storage
        );
        assert!(exhausted.first_unpaid_locus().is_some());

        // These are authored IR fixture identities, not FSL producer evidence.
        let requested = &enum_shapes[0].structural_node;
        let projected = package
            .project_exact_type(
                requested,
                &complete.identities,
                budget.native,
                budget.cursor,
            )
            .expect("the installed selected model enum projects directly");
        assert_eq!(
            projected.value_type(),
            &ValueType::Enum(enum_shapes[0].shape.clone())
        );
        assert_eq!(projected.type_node(), requested);
        let total = budget.consumed();
        assert!(total.work > used.work && total.storage > used.storage);
        let mut exact_native = NativeJoinBudget::new(0, total.storage);
        let mut exact_account = crate::reader_test_account::read_account_with_work(total.work);
        let mut exact_cursor = exact_account.cursor();
        let mut exact = ProjectionRead::new(&mut exact_native, &mut exact_cursor);
        let exact_rows = read(&mut exact).expect("reached read fits cumulative budget");
        assert_eq!(
            package.project_exact_type(
                requested,
                &exact_rows.identities,
                exact.native,
                exact.cursor
            ),
            Ok(projected.clone())
        );
        assert_eq!(exact.consumed(), total);
        assert_eq!(
            package.clone().project_exact_type(
                requested,
                &complete.identities,
                &mut NativeJoinBudget::new(0, u64::MAX),
                &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor()
            ),
            Ok(projected)
        );
        for kind in [NativeJoinChargeKind::Work, NativeJoinChargeKind::Storage] {
            let (work, storage) = match kind {
                NativeJoinChargeKind::Work => (total.work - 1, u64::MAX),
                NativeJoinChargeKind::Storage => (u64::MAX, total.storage - 1),
            };
            let mut short_native = NativeJoinBudget::new(0, storage);
            let mut short_account = crate::reader_test_account::read_account_with_work(work);
            let mut short_cursor = short_account.cursor();
            let mut short = ProjectionRead::new(&mut short_native, &mut short_cursor);
            let reached = read(&mut short).expect("prefix is affordable");
            let error = package
                .project_exact_type(requested, &reached.identities, short.native, short.cursor)
                .expect_err("projection cannot reset the shared allowance");
            if kind == NativeJoinChargeKind::Work {
                assert!(error.accounting.is_some() || error.order_stop.is_some());
                assert!(short.consumed().work <= work);
            } else {
                assert_eq!(error.denied, short.first_unpaid());
                assert_eq!(error.denied.unwrap().kind, kind);
                assert_eq!(error.configured_bound, Some(storage));
                assert!(short.first_unpaid_locus().is_some());
            }
            assert_eq!(short.native.last_success_delta(), None);
        }
        let missing = package
            .project_exact_type(
                requested,
                &SelectedExactIdentities::empty(),
                &mut NativeJoinBudget::new(0, u64::MAX),
                &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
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
                &mut NativeJoinBudget::new(0, u64::MAX),
                &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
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
        let read = |package: &CheckedPackageV2, budget: &mut ProjectionRead<'_, '_>| {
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
        let mut generous_native = NativeJoinBudget::new(0, u64::MAX);
        let mut generous_account = crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut generous_cursor = generous_account.cursor();
        let mut generous = ProjectionRead::new(&mut generous_native, &mut generous_cursor);
        let expected = read(&baseline, &mut generous).unwrap();
        let used = generous.consumed();
        let mut exact_native = NativeJoinBudget::new(0, used.storage);
        let mut exact_account = crate::reader_test_account::read_account_with_work(used.work);
        let mut exact_cursor = exact_account.cursor();
        let mut exact = ProjectionRead::new(&mut exact_native, &mut exact_cursor);
        let actual = read(&extra, &mut exact).expect(
            "an emitted unreachable declaration must not enter reached lookup or its allowance",
        );
        assert_eq!(actual.types, expected.types);
        assert_eq!(exact.consumed(), used);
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
        let mut budget_native = NativeJoinBudget::new(0, u64::MAX);
        let mut budget_account = crate::reader_test_account::read_account_with_work(0);
        let mut budget_cursor = budget_account.cursor();
        let mut budget = ProjectionRead::new(&mut budget_native, &mut budget_cursor);
        let (position, _) = package.node_with_position(&record).unwrap();
        budget.set_active_locus(Some(NativeJoinLocus {
            source: NativeJoinLocusSource::GraphNode(position),
            form: "parent",
        }));
        let mut pending = Vec::new();
        let result = package.monitor_plans().next().unwrap().follow_fields(
            fields,
            &mut pending,
            &mut budget,
            &record,
        );
        assert!(matches!(result, Err(ReachedModelError::Accounting(_))));
        assert_eq!(inspected.get(), 0);
        assert!(pending.is_empty());
        assert_eq!(
            budget.consumed(),
            crate::NativeJoinCharge {
                work: 0,
                storage: 0
            }
        );
        assert_eq!(
            budget.active_locus(),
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
        let mut once_budget_native = NativeJoinBudget::new(0, u64::MAX);
        let mut once_budget_account = crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut once_budget_cursor = once_budget_account.cursor();
        let mut once_budget = ProjectionRead::new(&mut once_budget_native, &mut once_budget_cursor);
        let mut twice_budget_native = NativeJoinBudget::new(0, u64::MAX);
        let mut twice_budget_account = crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut twice_budget_cursor = twice_budget_account.cursor();
        let mut twice_budget =
            ProjectionRead::new(&mut twice_budget_native, &mut twice_budget_cursor);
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
            twice.work,
            once.work + 1,
            "only the additional term inspection is work; the edge is already admitted"
        );
        assert_eq!(
            twice_budget.consumed().work,
            once_budget.consumed().work + 1
        );
        assert_eq!(
            twice_budget.consumed().storage,
            once_budget.consumed().storage + 2,
            "only the extra borrowed visitor continuation and child frames are retained"
        );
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
                            && row.value_type
                                == ValueType::map(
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
                    && matches!(&row.value_type, ValueType::Map(map) if matches!(map.values(), ValueType::Composite(_))))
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
                    && matches!(&row.value_type, ValueType::Map(map) if matches!(map.values(), ValueType::Composite(_))))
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
            let mut ample_native = NativeJoinBudget::new(0, u64::MAX);
            let mut ample_account = crate::reader_test_account::read_account_with_work(u64::MAX);
            let mut ample_cursor = ample_account.cursor();
            let ample = ProjectionRead::new(&mut ample_native, &mut ample_cursor);
            let closure = plan
                .project_selected_type_closure(rows.view(), ample.native, ample.cursor)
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
                row.value_type,
                ValueType::map(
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
            assert_eq!(projected.value_type(), &row.value_type);
            let used = ample.consumed();
            let mut exact_native = NativeJoinBudget::new(0, used.storage);
            let mut exact_account = crate::reader_test_account::read_account_with_work(used.work);
            let mut exact_cursor = exact_account.cursor();
            let exact = ProjectionRead::new(&mut exact_native, &mut exact_cursor);
            let exact_closure = plan
                .project_selected_type_closure(rows.view(), exact.native, exact.cursor)
                .expect("exact map closure");
            assert_eq!(exact_closure.identities(), closure.identities());
            assert_eq!(exact_closure.exact_types(), closure.exact_types());
            assert_eq!(exact.consumed(), used);
            for kind in [NativeJoinChargeKind::Work, NativeJoinChargeKind::Storage] {
                let limits = match kind {
                    NativeJoinChargeKind::Work => (used.work - 1, used.storage),
                    NativeJoinChargeKind::Storage => (used.work, used.storage - 1),
                };
                let mut short_native = NativeJoinBudget::new(0, limits.1);
                let mut short_account =
                    crate::reader_test_account::read_account_with_work(limits.0);
                let mut short_cursor = short_account.cursor();
                let short = ProjectionRead::new(&mut short_native, &mut short_cursor);
                let error = plan
                    .project_selected_type_closure(rows.view(), short.native, short.cursor)
                    .expect_err("one under map closure");
                if kind == NativeJoinChargeKind::Work {
                    assert!(
                        error.accounting.is_some()
                            || error.order_stop.is_some()
                            || error.materialization.is_some()
                    );
                    assert!(short.consumed().work <= limits.0);
                } else {
                    let denied = short.first_unpaid().expect("first unpaid storage");
                    assert_eq!(denied.kind, kind);
                    assert_eq!(error.denied, Some(denied));
                    assert_eq!(error.denied_locus, short.first_unpaid_locus());
                }
                assert!(short.consumed().work > 0 && short.consumed().storage > 0);
                assert_eq!(short.native.last_success_delta(), None);
                assert_eq!(short.native.storage_limit(), limits.1);
            }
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
                let mut budget_native = NativeJoinBudget::new(0, u64::MAX);
                let mut budget_account =
                    crate::reader_test_account::read_account_with_work(u64::MAX);
                let mut budget_cursor = budget_account.cursor();
                let budget = ProjectionRead::new(&mut budget_native, &mut budget_cursor);
                let error = plan
                    .project_selected_type_closure(rows.view(), budget.native, budget.cursor)
                    .expect_err("malformed reached key");
                assert_eq!(
                    error.code,
                    SelectedMonitorTypeClosureErrorCode::CollectionKey
                );
                assert_eq!(error.at.as_deref(), Some(&row));
                assert!(error.work > 0);
                assert_eq!(error.denied, None);
                assert_eq!(budget.native.last_success_delta(), None);
            }
            let mut rows = Rows::new(&package);
            rows.collections[0].key_node = None;
            let mut budget_native = NativeJoinBudget::new(0, u64::MAX);
            let mut budget_account = crate::reader_test_account::read_account_with_work(u64::MAX);
            let mut budget_cursor = budget_account.cursor();
            let budget = ProjectionRead::new(&mut budget_native, &mut budget_cursor);
            let closure = plan
                .project_selected_type_closure(rows.view(), budget.native, budget.cursor)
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
                    &mut NativeJoinBudget::new(0, u64::MAX),
                    &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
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
            let mut diagnostic_native = NativeJoinBudget::new(0, u64::MAX);
            let mut diagnostic_account =
                crate::reader_test_account::read_account_with_work(u64::MAX);
            let mut diagnostic_cursor = diagnostic_account.cursor();
            let diagnostic = ProjectionRead::new(&mut diagnostic_native, &mut diagnostic_cursor);
            let error = plan
                .project_selected_type_closure(
                    malformed.view(),
                    diagnostic.native,
                    diagnostic.cursor,
                )
                .unwrap_err();
            assert_eq!(
                error.code,
                SelectedMonitorTypeClosureErrorCode::CollectionKey
            );
            let mut diagnostic_short_native =
                NativeJoinBudget::new(0, diagnostic.consumed().storage - 1);
            let mut diagnostic_short_account =
                crate::reader_test_account::read_account_with_work(u64::MAX);
            let mut diagnostic_short_cursor = diagnostic_short_account.cursor();
            let diagnostic_short =
                ProjectionRead::new(&mut diagnostic_short_native, &mut diagnostic_short_cursor);
            plan.project_selected_type_closure(
                malformed.view(),
                diagnostic_short.native,
                diagnostic_short.cursor,
            )
            .unwrap_err();
            let prefix = diagnostic_short.consumed().storage;
            let mut at_copy_native = NativeJoinBudget::new(0, prefix);
            let mut at_copy_account = crate::reader_test_account::read_account_with_work(u64::MAX);
            let mut at_copy_cursor = at_copy_account.cursor();
            let at_copy = ProjectionRead::new(&mut at_copy_native, &mut at_copy_cursor);
            plan.project_selected_type_closure(rows.view(), at_copy.native, at_copy.cursor)
                .unwrap_err();
            let copy_charge = at_copy.first_unpaid().expect("map row retention charge");
            assert_eq!(copy_charge.kind, NativeJoinChargeKind::Storage);
            assert_eq!(
                at_copy.first_unpaid_locus(),
                Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::ReachedRow(index),
                    form: "source_collection_selection",
                })
            );
            let exact_copy = prefix + u64::try_from(copy_charge.amount).unwrap();
            let mut short_native = NativeJoinBudget::new(0, exact_copy - 1);
            let mut short_account = crate::reader_test_account::read_account_with_work(u64::MAX);
            let mut short_cursor = short_account.cursor();
            let short = ProjectionRead::new(&mut short_native, &mut short_cursor);
            let mut result = None;
            let unpaid = allocation_counter::measure(|| {
                result = Some(plan.project_selected_type_closure(
                    rows.view(),
                    short.native,
                    short.cursor,
                ));
            });
            let error = result.unwrap().expect_err("one below selected map copy");
            assert_eq!(error.denied, Some(copy_charge));
            assert_eq!(
                error.denied_locus,
                Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::ReachedRow(index),
                    form: "source_collection_selection",
                })
            );
            assert_eq!(short.consumed().storage, prefix);
            assert_eq!(short.native.storage_limit(), exact_copy - 1);
            assert_eq!(short.native.last_success_delta(), None);
            let mut paid_native = NativeJoinBudget::new(0, exact_copy);
            let mut paid_account = crate::reader_test_account::read_account_with_work(u64::MAX);
            let mut paid_cursor = paid_account.cursor();
            let paid = ProjectionRead::new(&mut paid_native, &mut paid_cursor);
            let mut paid_result = None;
            let admitted = allocation_counter::measure(|| {
                paid_result =
                    Some(plan.project_selected_type_closure(rows.view(), paid.native, paid.cursor));
            });
            paid_result.unwrap().expect_err("later join remains unpaid");
            assert!(
                admitted.count_total > unpaid.count_total,
                "the selected map row is actually cloned only after its storage admission"
            );
            assert!(unpaid.count_total > 0, "earlier paid work allocated");
            assert_eq!(paid.consumed().storage, exact_copy);
            let mut zero_native = NativeJoinBudget::new(0, 0);
            let mut zero_account = crate::reader_test_account::read_account_with_work(u64::MAX);
            let mut zero_cursor = zero_account.cursor();
            let zero = ProjectionRead::new(&mut zero_native, &mut zero_cursor);
            let mut zero_result = None;
            let zero_allocations = allocation_counter::measure(|| {
                zero_result =
                    Some(plan.project_selected_type_closure(rows.view(), zero.native, zero.cursor));
            });
            let error = zero_result.unwrap().expect_err("zero storage");
            assert_eq!(zero_allocations.count_total, 0);
            assert_eq!(
                error.code,
                SelectedMonitorTypeClosureErrorCode::StorageLimit
            );
            assert_eq!(error.at, None);
            assert_eq!(zero.consumed().storage, 0);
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
            original_case: OriginalDeclarationKey::new("test/families", format!("{CHOICE}/{name}")),
            member: UnionMember::from_admitted(settled.clone(), name).unwrap(),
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
                        original_type: ValueType::Integer,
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
                MemberId::new(MemberOwner::Node(key("Receipt")), name).unwrap(),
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
        let read = |budget: &mut ProjectionRead<'_, '_>,
                    unions: &[crate::SelectedModelUnionRow]| {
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
        let mut budget_native = NativeJoinBudget::new(0, u64::MAX);
        let mut budget_account = crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut budget_cursor = budget_account.cursor();
        let mut budget = ProjectionRead::new(&mut budget_native, &mut budget_cursor);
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
                .clone()
        };
        assert_eq!(by_name("choice"), handle, "a direct record field");
        assert_eq!(
            by_name("maybe"),
            handle.clone(),
            "an optional record field keeps the union handle; presence is not a wrapper"
        );
        // The shared budget: the exact allowance reproduces, one below exhausts.
        let used = budget.consumed();
        let mut exact_native = NativeJoinBudget::new(0, used.storage);
        let mut exact_account = crate::reader_test_account::read_account_with_work(used.work);
        let mut exact_cursor = exact_account.cursor();
        let mut exact = ProjectionRead::new(&mut exact_native, &mut exact_cursor);
        assert_eq!(
            read(&mut exact, std::slice::from_ref(&row)).unwrap().types,
            complete.types
        );
        assert_eq!(exact.consumed(), used);
        for (work, storage, kind) in [
            (used.work - 1, u64::MAX, NativeJoinChargeKind::Work),
            (u64::MAX, used.storage - 1, NativeJoinChargeKind::Storage),
        ] {
            let mut short_native = NativeJoinBudget::new(0, storage);
            let mut short_account = crate::reader_test_account::read_account_with_work(work);
            let mut short_cursor = short_account.cursor();
            let mut short = ProjectionRead::new(&mut short_native, &mut short_cursor);
            let error = read(&mut short, std::slice::from_ref(&row)).unwrap_err();
            if kind == NativeJoinChargeKind::Work {
                assert!(reached_accounting(&error).is_some());
            } else {
                assert_eq!(short.first_unpaid().unwrap().kind, kind);
            }
        }
        // Without the row the closure is unavailable, at the union node.
        let refused = read(
            &mut ProjectionRead::new(
                &mut NativeJoinBudget::new(0, u64::MAX),
                &mut crate::reader_test_account::read_account().cursor(),
            ),
            &[],
        )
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
                &mut ProjectionRead::new(
                    &mut NativeJoinBudget::new(0, u64::MAX),
                    &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
                ),
            )
            .expect("the row joins");
        let second = admitted_monitor_reaching_a_union();
        let mut wrong = row.clone();
        let SelectedModelUnionPayload::Data { original_type, .. } = &mut wrong.cases[1].payload
        else {
            panic!("Num carries data");
        };
        *original_type = ValueType::String;
        let tampered = complete
            .identities
            .unbound_with_model_union_row_for_tests(wrong);
        let before = tampered.clone();
        let mut budget_native = NativeJoinBudget::new(0, u64::MAX);
        let mut budget_account = crate::reader_test_account::read_account_with_work(u64::MAX);
        let mut budget_cursor = budget_account.cursor();
        let budget = ProjectionRead::new(&mut budget_native, &mut budget_cursor);
        let refusal = tampered
            .validate_and_rebind(&second, budget.native, budget.cursor)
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
            .validate_and_rebind(
                &second,
                &mut NativeJoinBudget::new(0, u64::MAX),
                &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
            )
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
