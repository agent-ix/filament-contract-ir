// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Atomic selected monitor type closure (FR-357-AC-1..4).

use super::authority::{
    SelectedMonitorAuthorityErrorCode, SelectedMonitorAuthorityReceipt, SelectedMonitorAuthorityRow,
};
use super::layout_context::SelectedMonitorLayoutContext;
use super::reached_model_read::{ReachedModelError, ReachedProducerRows};
use super::selected_closure_walk::{RuntimeWalkError, SelectedGraphWalkErrorCode};
use super::{
    CheckedMonitorClockRead, CheckedMonitorClockReadError, CheckedMonitorClockReadErrorCode,
    CheckedMonitorPlanRef,
};
use crate::checked_package::v2::equality_projection::{equality_operator, EqualityRows};
use crate::checked_package::v2::native_join_budget::read_visit;
use crate::checked_package::v2::native_join_storage as storage;
use crate::checked_package::v2::{
    AdmittedEqualityReadError, AdmittedEqualityReadErrorCode, ApplicationOperator,
    BoundedDomainForm, CheckedNodeId, CheckedNodeKind, CheckedOccurrence, CheckedOccurrenceRole,
    CheckedTerm, EqualityFactWitness, ExactTypeProjection, ExactTypeProjectionError,
    ExactTypeProjectionErrorCode, NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource,
    ScalarTypeForm, SelectedEqualityApplicationRow, SelectedEqualityFactRow,
    SelectedExactDeclarationRow, SelectedExactFieldRow, SelectedExactIdentities,
    SelectedFactEquality, SelectedFactEqualityId, SelectedModelEnumDeclarationRow,
    SelectedModelEnumErrorCode, SelectedModelEnumMemberRow, SelectedModelEnumShapeRow,
    SelectedSourceCollectionRow, SelectedSourceEnumRow, SelectedSourceRecordRow,
    SelectedSourceTupleRow, SelectedSourceUnionRow, SelectedSourceUnitRow,
    SelectedTupleDeclarationRow, SelectedTypeDeclarations, SelectedTypeDeclarationsError,
};
use filament_exact::{NodeKey, PathSegmentView};

/// Producer rows from one final emission, split by their native selected channels.
#[derive(Clone, Copy)]
pub struct SelectedMonitorClosureRows<'a> {
    /// Selected model and declared-unit Exact identities.
    pub declarations: &'a [SelectedExactDeclarationRow],
    /// Selected model record-field identities.
    pub fields: &'a [SelectedExactFieldRow],
    /// Selected model tuple identities.
    pub model_tuples: &'a [SelectedTupleDeclarationRow],
    /// Selected source units.
    pub source_units: &'a [SelectedSourceUnitRow],
    /// Selected model enum declarations.
    pub model_enum_declarations: &'a [SelectedModelEnumDeclarationRow],
    /// Selected model enum members.
    pub model_enum_members: &'a [SelectedModelEnumMemberRow],
    /// Complete selected model enum shapes.
    pub model_enum_shapes: &'a [SelectedModelEnumShapeRow],
    /// Complete selected model-union witness rows, joined after the model tuples.
    pub model_unions: &'a [crate::SelectedModelUnionRow],
    /// Complete selected source records.
    pub source_records: &'a [SelectedSourceRecordRow],
    /// Complete selected source tuples.
    pub source_tuples: &'a [SelectedSourceTupleRow],
    /// Complete selected source sealed unions.
    pub source_unions: &'a [SelectedSourceUnionRow],
    /// Complete selected source enum declarations and cases.
    pub source_enums: &'a [SelectedSourceEnumRow],
    /// Selected structural source collections.
    pub source_collections: &'a [SelectedSourceCollectionRow],
    /// Same-emission applications for reached admitted equality decisions.
    pub equality_applications: &'a [SelectedEqualityApplicationRow],
    /// Same-emission facts for reached admitted equality decisions.
    pub equality_facts: &'a [SelectedEqualityFactRow],
    /// The order and progress authority FSL admitted for this final emission.
    pub authority: &'a SelectedMonitorAuthorityRow<'a>,
}

/// A complete result for one admitted monitor root, with no executable plan.
pub struct SelectedMonitorTypeClosure<'a> {
    plan: CheckedMonitorPlanRef<'a>,
    types: SelectedTypeDeclarations,
    identities: SelectedExactIdentities,
    exact_types: storage::LeasedVec<ExactTypeProjection>,
    clocks: storage::LeasedVec<CheckedMonitorClockRead<'a>>,
    authority: SelectedMonitorAuthorityReceipt<'a>,
    layout: SelectedMonitorLayoutContext<'a>,
    equalities: storage::LeasedVec<SelectedFactEquality>,
}

impl std::fmt::Debug for SelectedMonitorTypeClosure<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SelectedMonitorTypeClosure")
            .field("root", self.plan.node_id())
            .field("types", &self.types)
            .field("model_enums", &self.types.enums())
            .field("identities", &self.identities)
            .field("exact_types", &self.exact_types)
            .field("clocks", &self.clocks)
            .field("authority", &self.authority)
            .field("layout", &self.layout)
            .field("equalities", &self.equalities)
            .finish()
    }
}

impl<'a> SelectedMonitorTypeClosure<'a> {
    /// The selected admitted root, four type handles, and ordered entry bodies.
    pub fn plan(&self) -> CheckedMonitorPlanRef<'a> {
        self.plan
    }
    /// Complete reached model records, tuples, objects, units and dimensions.
    pub fn model_types(&self) -> &SelectedTypeDeclarations {
        &self.types
    }
    /// Complete reached model enum shapes and original case identities.
    pub fn model_enums(&self) -> &[SelectedModelEnumShapeRow] {
        self.types.enums()
    }
    /// Complete joined source rows and opaque declaration identities.
    pub fn identities(&self) -> &SelectedExactIdentities {
        &self.identities
    }
    /// Reached Exact types in structural identity order, including complete source views.
    pub fn exact_types(&self) -> &[ExactTypeProjection] {
        &self.exact_types
    }
    /// Selected clause clocks in admitted claim-occurrence order.
    pub fn clocks(&self) -> &[CheckedMonitorClockRead<'a>] {
        &self.clocks
    }
    /// The admitted dimension node of the plan's tick unit (FR-357-AC-18).
    ///
    /// A source and a model tick unit each return their own admitted dimension.
    pub fn tick_unit_dimension(&self) -> &'a CheckedNodeId {
        &self
            .plan
            .package
            .node(self.plan.tick_unit())
            .expect("admitted tick unit")
            .semantic_type
    }
    /// The receipt binding FSL's same-emission order and progress authority.
    pub fn authority(&self) -> &SelectedMonitorAuthorityReceipt<'a> {
        &self.authority
    }
    /// The exact selection values the runtime `Layout` retains (FR-361).
    pub fn layout_context(&self) -> &SelectedMonitorLayoutContext<'a> {
        &self.layout
    }
    /// Complete reached equality decisions in structural node and occurrence order.
    pub fn equalities(&self) -> &[SelectedFactEquality] {
        &self.equalities
    }

    #[cfg(test)]
    pub(super) fn into_equalities(self) -> storage::LeasedVec<SelectedFactEquality> {
        self.equalities
    }
}

/// Stable cause of an atomic selected monitor closure refusal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectedMonitorTypeClosureErrorCode {
    /// A reached local node is unavailable.
    UnknownNode,
    /// A reached dependency belongs to another package.
    ForeignDependency,
    /// A reached term form has no ordinary closure rule.
    UnsupportedTerm,
    /// A reached model or unit dependency is unresolved.
    UnresolvedDependency,
    /// The selected model enum join refused.
    ModelEnum(SelectedModelEnumErrorCode),
    /// Exact identity or type projection refused.
    Exact(ExactTypeProjectionErrorCode),
    /// A reached map key or unary collection key disagrees with the admitted edge.
    CollectionKey,
    /// Runtime declaration projection refused.
    TypeDeclaration(ExactTypeProjectionErrorCode),
    /// Selected clause clock correspondence refused.
    Clock(CheckedMonitorClockReadErrorCode),
    /// A reached admitted equality decision refused.
    Equality(AdmittedEqualityReadErrorCode),
    /// The same-emission authority row does not bind this plan.
    Authority(SelectedMonitorAuthorityErrorCode),
    /// The next visit exceeds the join stage's visit limit.
    WorkLimit,
    /// Value, storage or cancellation bounds interrupted the closure read.
    Stopped,
}

/// First typed refusal, without any partial selected closure.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
#[error("selected monitor type closure refused: {code:?} at {at:?} ({denied_locus:?})")]
pub struct SelectedMonitorTypeClosureError {
    /// Stable native cause.
    pub code: SelectedMonitorTypeClosureErrorCode,
    /// First native node when its owned diagnostic was admitted.
    pub at: Option<super::super::DiagnosticNode>,
    /// First selected claim occurrence when its diagnostic was admitted.
    pub occurrence: Option<CheckedOccurrence>,
    /// Fixed-size first native row, node, or seed location.
    pub denied_locus: Option<NativeJoinLocus>,
    /// Original exact interruption, preserved from the reached read.
    pub stop: Option<filament_exact::Stop>,
}

/// A bounded closure projection either refuses its selected inputs or stops.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum SelectedMonitorTypeClosureBoundedError {
    /// A validation refusal with its owned diagnostic.
    #[error(transparent)]
    Refused(SelectedMonitorTypeClosureError),
    /// Kernel value, cancellation, or storage bounds stopped the operation.
    #[error("selected monitor type closure stopped: {0:?}")]
    Stopped(filament_exact::Stop),
}

pub(super) fn native_error(budget: &NativeJoinBudget) -> SelectedMonitorTypeClosureError {
    if let Some(stop) = budget.read_stop() {
        return stopped(budget, stop.clone());
    }
    SelectedMonitorTypeClosureError {
        code: SelectedMonitorTypeClosureErrorCode::WorkLimit,
        at: None,
        occurrence: None,
        denied_locus: budget.denial_locus(),
        stop: None,
    }
}

pub(super) fn stopped(
    budget: &NativeJoinBudget,
    stop: filament_exact::Stop,
) -> SelectedMonitorTypeClosureError {
    SelectedMonitorTypeClosureError {
        code: SelectedMonitorTypeClosureErrorCode::Stopped,
        at: None,
        occurrence: None,
        denied_locus: budget.denial_locus(),
        stop: Some(stop),
    }
}

pub(super) fn semantic_error(
    code: SelectedMonitorTypeClosureErrorCode,
    at: Option<super::super::DiagnosticNode>,
    budget: &NativeJoinBudget,
) -> SelectedMonitorTypeClosureError {
    SelectedMonitorTypeClosureError {
        code,
        at,
        occurrence: None,
        denied_locus: budget.denial_locus(),
        stop: None,
    }
}

pub(super) fn semantic_at(
    code: SelectedMonitorTypeClosureErrorCode,
    at: &CheckedNodeId,
    budget: &NativeJoinBudget,
) -> SelectedMonitorTypeClosureError {
    match super::super::DiagnosticNode::copy(at, budget.bounds(), budget.storage()) {
        Ok(at) => semantic_error(code, Some(at), budget),
        Err(stop) => stopped(budget, stop),
    }
}

fn exact_error(
    error: ExactTypeProjectionError,
    budget: &NativeJoinBudget,
) -> SelectedMonitorTypeClosureError {
    if let Some(stop) = error.stop {
        return stopped(budget, stop);
    }
    let at = error.at.or(error.requested);
    semantic_error(
        SelectedMonitorTypeClosureErrorCode::Exact(error.code),
        at,
        budget,
    )
}

fn reached_error(
    error: ReachedModelError,
    budget: &NativeJoinBudget,
) -> SelectedMonitorTypeClosureError {
    match error {
        ReachedModelError::Walk(RuntimeWalkError::Semantic(error)) => semantic_error(
            match error.code {
                SelectedGraphWalkErrorCode::UnknownNode => {
                    SelectedMonitorTypeClosureErrorCode::UnknownNode
                }
                SelectedGraphWalkErrorCode::ForeignDependency => {
                    SelectedMonitorTypeClosureErrorCode::ForeignDependency
                }
                SelectedGraphWalkErrorCode::UnsupportedTerm => {
                    SelectedMonitorTypeClosureErrorCode::UnsupportedTerm
                }
            },
            Some(error.at),
            budget,
        ),
        ReachedModelError::Walk(RuntimeWalkError::Native(_)) | ReachedModelError::Native(_) => {
            native_error(budget)
        }
        ReachedModelError::Walk(RuntimeWalkError::Stopped(stop)) => stopped(budget, stop),
        ReachedModelError::Exact { error, .. } => exact_error(error, budget),
        ReachedModelError::Types(error) => runtime_error(error, budget),
        ReachedModelError::Enum { error, .. } => semantic_error(
            SelectedMonitorTypeClosureErrorCode::ModelEnum(error.code),
            error.node,
            budget,
        ),
        ReachedModelError::UnresolvedDependency { at, .. } => semantic_error(
            SelectedMonitorTypeClosureErrorCode::UnresolvedDependency,
            Some(at),
            budget,
        ),
        ReachedModelError::Stopped(stop) => stopped(budget, stop),
    }
}

fn runtime_error(
    error: SelectedTypeDeclarationsError,
    budget: &NativeJoinBudget,
) -> SelectedMonitorTypeClosureError {
    if let Some(stop) = error.stop {
        return stopped(budget, stop);
    }
    semantic_error(
        SelectedMonitorTypeClosureErrorCode::TypeDeclaration(error.code),
        error.at,
        budget,
    )
}

fn clock_error(
    error: CheckedMonitorClockReadError,
    budget: &NativeJoinBudget,
) -> SelectedMonitorTypeClosureError {
    if let Some(stop) = error.stop {
        return stopped(budget, stop);
    }
    SelectedMonitorTypeClosureError {
        code: SelectedMonitorTypeClosureErrorCode::Clock(error.code),
        at: error.at,
        occurrence: error.occurrence,
        denied_locus: budget.denial_locus(),
        stop: None,
    }
}

fn equality_error(
    error: AdmittedEqualityReadError,
    occurrence: &CheckedOccurrence,
    budget: &NativeJoinBudget,
) -> SelectedMonitorTypeClosureError {
    if let Some(stop) = error.stop {
        return stopped(budget, stop);
    }
    SelectedMonitorTypeClosureError {
        code: SelectedMonitorTypeClosureErrorCode::Equality(error.code),
        at: error.at.or(error.application),
        occurrence: Some(occurrence.clone()),
        denied_locus: budget.denial_locus(),
        stop: None,
    }
}

fn preflight_work(
    budget: &mut NativeJoinBudget,
    count: usize,
) -> Result<(), SelectedMonitorTypeClosureError> {
    read_visit(budget, count as u128).map_err(|_| native_error(budget))
}

fn charge_opaque_key(
    key: &NodeKey,
    budget: &mut NativeJoinBudget,
) -> Result<(), SelectedMonitorTypeClosureError> {
    let mut pending = storage::LeasedVec::with_capacity(budget.storage(), 0)
        .map_err(|stop| stopped(budget, stop))?;
    pending
        .push(key.view())
        .map_err(|stop| stopped(budget, stop))?;
    while let Some(view) = pending.pop() {
        read_visit(budget, 1).map_err(|_| native_error(budget))?;
        storage::check_text_bytes(budget.bounds(), view.package().len())
            .map_err(|stop| stopped(budget, stop))?;
        for segment in view.path() {
            read_visit(budget, 1).map_err(|_| native_error(budget))?;
            match segment {
                PathSegmentView::Text(text) => {
                    storage::check_text_bytes(budget.bounds(), text.len())
                        .map_err(|stop| stopped(budget, stop))?
                }
                PathSegmentView::Node(child) => {
                    pending.push(child).map_err(|stop| stopped(budget, stop))?
                }
            }
        }
    }
    Ok(())
}

fn preflight_equality_application(
    row: &SelectedEqualityApplicationRow,
    budget: &mut NativeJoinBudget,
) -> Result<(), SelectedMonitorTypeClosureError> {
    preflight_work(budget, row.source_map_entry.regions.len())?;
    charge_opaque_key(&row.node_key, budget)?;
    charge_opaque_key(row.location.node(), budget)
}

fn preflight_source_record(
    row: &SelectedSourceRecordRow,
    budget: &mut NativeJoinBudget,
) -> Result<(), SelectedMonitorTypeClosureError> {
    preflight_work(
        budget,
        row.qualified_declaration
            .len()
            .saturating_add(row.members.len()),
    )?;
    for member in &row.members {
        if let (Some(value_type), Some(type_node)) = (&member.value_type, &member.type_node) {
            storage::preflight_value_type(value_type, budget, type_node)
                .map_err(|error| exact_error(error, budget))?;
        }
    }
    Ok(())
}

fn preflight_source_tuple(
    row: &SelectedSourceTupleRow,
    budget: &mut NativeJoinBudget,
) -> Result<(), SelectedMonitorTypeClosureError> {
    preflight_work(
        budget,
        row.qualified_declaration
            .len()
            .saturating_add(row.positions.len()),
    )?;
    for position in &row.positions {
        if let (Some(value_type), Some(type_node)) = (&position.value_type, &position.type_node) {
            storage::preflight_value_type(value_type, budget, type_node)
                .map_err(|error| exact_error(error, budget))?;
        }
    }
    Ok(())
}

fn preflight_source_union(
    row: &SelectedSourceUnionRow,
    budget: &mut NativeJoinBudget,
) -> Result<(), SelectedMonitorTypeClosureError> {
    preflight_work(
        budget,
        row.qualified_declaration
            .len()
            .saturating_add(row.members.len()),
    )?;
    for member in &row.members {
        preflight_work(
            budget,
            member
                .payload_nodes
                .len()
                .saturating_add(member.payload.len()),
        )?;
        for value in member.payload.iter() {
            storage::preflight_value_type(value, budget, &row.structural_node)
                .map_err(|error| exact_error(error, budget))?;
        }
    }
    Ok(())
}

fn preflight_source_enum(
    row: &SelectedSourceEnumRow,
    budget: &mut NativeJoinBudget,
) -> Result<(), SelectedMonitorTypeClosureError> {
    preflight_work(
        budget,
        row.declaration
            .qualified_declaration
            .len()
            .saturating_add(row.members.len()),
    )?;
    storage::preflight_enum_shape(
        &row.declaration.shape,
        budget,
        &row.declaration.structural_node,
    )
    .map_err(|error| exact_error(error, budget))?;
    for member in &row.members {
        preflight_work(budget, member.declaration_qualified_name.len())?;
    }
    Ok(())
}

fn preflight_source_collection(
    package: &super::super::CheckedPackageV2,
    row: &SelectedSourceCollectionRow,
    budget: &mut NativeJoinBudget,
) -> Result<(), SelectedMonitorTypeClosureError> {
    read_visit(budget, 1).map_err(|_| native_error(budget))?;
    let map = package.node_kind(&row.base_node)
        == Some(super::super::CheckedNodeKind::CompositeType(
            super::super::CompositeTypeForm::Map,
        ));
    if (map && !super::super::exact_projection::source_map_key_matches(package, row))
        || (!map && row.key_node.is_some())
    {
        return Err(semantic_at(
            SelectedMonitorTypeClosureErrorCode::CollectionKey,
            &row.structural_node,
            budget,
        ));
    }
    storage::preflight_value_type(&row.value_type, budget, &row.structural_node)
        .map_err(|error| exact_error(error, budget))
}

fn preflight_source_unit(
    row: &SelectedSourceUnitRow,
    budget: &mut NativeJoinBudget,
) -> Result<(), SelectedMonitorTypeClosureError> {
    preflight_work(budget, row.qualified_declaration.len())?;
    storage::preflight_unit(&row.unit_id, budget, &row.structural_node)
        .map_err(|error| exact_error(error, budget))
}

fn select_rows<'r, T>(
    rows: &'r [T],
    reached: impl Fn(&CheckedNodeId) -> bool,
    budget: &mut NativeJoinBudget,
    form: &'static str,
    node: impl Fn(&T) -> &CheckedNodeId,
    preflight: impl Fn(&T, &mut NativeJoinBudget) -> Result<(), SelectedMonitorTypeClosureError>,
) -> Result<storage::LeasedVec<&'r T>, SelectedMonitorTypeClosureError> {
    budget.set_locus_form(form);
    let mut selected = storage::LeasedVec::with_capacity(budget.storage(), 0)
        .map_err(|stop| stopped(budget, stop))?;
    for (index, row) in rows.iter().enumerate() {
        budget.set_active_locus(Some(NativeJoinLocus {
            source: NativeJoinLocusSource::ReachedRow(index),
            form,
        }));
        read_visit(budget, 1).map_err(|_| native_error(budget))?;
        let id = node(row);
        if reached(id) {
            preflight(row, budget)?;
            selected.push(row).map_err(|stop| stopped(budget, stop))?;
        }
    }
    Ok(selected)
}

fn select_rows_bounded<'r, T>(
    rows: &'r [T],
    reached: &[CheckedNodeId],
    bounds: &filament_exact::Bounds,
    storage_budget: &filament_exact::StorageBudget,
    node: impl Fn(&T) -> &CheckedNodeId,
) -> Result<storage::LeasedVec<&'r T>, SelectedMonitorTypeClosureBoundedError> {
    let mut selected = storage::LeasedVec::with_capacity(storage_budget, 0)
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    for row in rows {
        bounds
            .poll()
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        if reached.binary_search(node(row)).is_ok() {
            selected
                .push(row)
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        }
    }
    Ok(selected)
}

fn select_source_collections_bounded<'r>(
    rows: &'r [SelectedSourceCollectionRow],
    reached: &[CheckedNodeId],
    bounds: &filament_exact::Bounds,
    storage_budget: &filament_exact::StorageBudget,
) -> Result<
    storage::LeasedVec<(usize, &'r SelectedSourceCollectionRow)>,
    SelectedMonitorTypeClosureBoundedError,
> {
    let mut selected = storage::LeasedVec::with_capacity(storage_budget, 0)
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    for (index, row) in rows.iter().enumerate() {
        bounds
            .poll()
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        if reached.binary_search(&row.structural_node).is_ok() {
            selected
                .push((index, row))
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        }
    }
    Ok(selected)
}

fn select_source_collections<'r>(
    package: &super::super::CheckedPackageV2,
    rows: &'r [SelectedSourceCollectionRow],
    reached: &[CheckedNodeId],
    budget: &mut NativeJoinBudget,
) -> Result<
    storage::LeasedVec<(usize, &'r SelectedSourceCollectionRow)>,
    SelectedMonitorTypeClosureError,
> {
    budget.set_locus_form("source_collection_selection");
    let mut selected = storage::LeasedVec::with_capacity(budget.storage(), 0)
        .map_err(|stop| stopped(budget, stop))?;
    for (index, row) in rows.iter().enumerate() {
        budget.set_active_locus(Some(NativeJoinLocus {
            source: NativeJoinLocusSource::ReachedRow(index),
            form: "source_collection_selection",
        }));
        read_visit(budget, 1).map_err(|_| native_error(budget))?;
        if reached.contains(&row.structural_node) {
            preflight_source_collection(package, row, budget)?;
            budget.set_locus_form("source_collection_selection");
            selected
                .push((index, row))
                .map_err(|stop| stopped(budget, stop))?;
        }
    }
    Ok(selected)
}

fn select_equality_facts<'r>(
    rows: &'r [SelectedEqualityFactRow],
    reached: &storage::LeasedVec<&CheckedNodeId>,
    budget: &mut NativeJoinBudget,
) -> Result<storage::LeasedVec<&'r SelectedEqualityFactRow>, SelectedMonitorTypeClosureError> {
    budget.set_locus_form("equality_fact_selection");
    let mut selected = storage::LeasedVec::with_capacity(budget.storage(), 0)
        .map_err(|stop| stopped(budget, stop))?;
    for (index, row) in rows.iter().enumerate() {
        budget.set_active_locus(Some(NativeJoinLocus {
            source: NativeJoinLocusSource::ReachedRow(index),
            form: "equality_fact_selection",
        }));
        read_visit(budget, 1).map_err(|_| native_error(budget))?;
        if reached.binary_search(&&row.checked_application).is_err() {
            continue;
        }
        preflight_work(budget, row.source_map_entry.regions.len())?;
        if let Some(value) = &row.value_type {
            storage::preflight_value_type(value, budget, &row.structural_node)
                .map_err(|error| exact_error(error, budget))?;
        }
        let unit_id = match &row.fact {
            EqualityFactWitness::Unit { unit_id, .. }
            | EqualityFactWitness::DimensionDeclaration { unit_id, .. }
            | EqualityFactWitness::DimensionTerm { unit_id, .. }
            | EqualityFactWitness::ConversionEdge { unit_id, .. } => Some(unit_id),
            _ => None,
        };
        if let Some(unit_id) = unit_id {
            storage::preflight_unit(unit_id, budget, &row.structural_node)
                .map_err(|error| exact_error(error, budget))?;
        }
        selected.push(row).map_err(|stop| stopped(budget, stop))?;
    }
    Ok(selected)
}

impl<'a> CheckedMonitorPlanRef<'a> {
    /// Project one complete selected monitor type closure under one finite caller budget.
    ///
    /// All source rows are structural claims over admitted facts. Their opaque Exact
    /// values are carried without deriving replacement identities.
    pub fn project_selected_type_closure(
        &self,
        rows: SelectedMonitorClosureRows<'a>,
        budget: &mut NativeJoinBudget,
    ) -> Result<SelectedMonitorTypeClosure<'a>, SelectedMonitorTypeClosureError> {
        budget.begin();
        (|| {
            let reached = self
                .read_reached_model_facts(
                    ReachedProducerRows {
                        declarations: rows.declarations,
                        fields: rows.fields,
                        tuples: rows.model_tuples,
                        source_units: rows.source_units,
                        enum_declarations: rows.model_enum_declarations,
                        enum_members: rows.model_enum_members,
                        enum_shapes: rows.model_enum_shapes,
                        model_unions: rows.model_unions,
                    },
                    budget,
                )
                .map_err(|error| reached_error(error, budget))?;
            budget.set_active_locus(Some(NativeJoinLocus {
                source: NativeJoinLocusSource::MonitorSeed(0),
                form: "selected_clock_output",
            }));

            let mut clocks = storage::LeasedVec::with_capacity(budget.storage(), 0)
                .map_err(|stop| stopped(budget, stop))?;
            let clause = self.package.node(self.clause()).expect("admitted clause");
            for (index, occurrence) in clause.occurrences.iter().enumerate() {
                budget.set_active_locus(Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::MonitorSeed(index),
                    form: "selected_claim_occurrence",
                }));
                read_visit(budget, 1).map_err(|_| native_error(budget))?;
                if occurrence.role != CheckedOccurrenceRole::Claim {
                    continue;
                }
                let clock = self
                    .clock_for_claim(self.clause(), occurrence, budget)
                    .map_err(|error| clock_error(error, budget))?;

                clocks.push(clock).map_err(|stop| stopped(budget, stop))?;
            }
            let (authority, authority_index) =
                self.bind_authority(rows.authority, &clocks, budget)?;
            budget.set_active_locus(Some(NativeJoinLocus {
                source: NativeJoinLocusSource::MonitorSeed(0),
                form: "selected_equality_output",
            }));

            let mut equality_ids =
                storage::LeasedVec::<&CheckedNodeId>::with_capacity(budget.storage(), 0)
                    .map_err(|stop| stopped(budget, stop))?;
            let mut equality_occurrences = storage::LeasedVec::with_capacity(budget.storage(), 0)
                .map_err(|stop| stopped(budget, stop))?;
            for id in &reached.reached {
                let Some(node) = self.package.node(id) else {
                    continue;
                };
                budget.set_locus_form("reached_equality_node");
                read_visit(budget, 1).map_err(|_| native_error(budget))?;
                let mut decision = None;
                if let Some(data) = self.package.checked_term_data() {
                    for possible_decision in &data.equality_decisions {
                        read_visit(budget, 1).map_err(|_| native_error(budget))?;
                        if &possible_decision.application == id {
                            decision = Some(possible_decision);
                            break;
                        }
                    }
                }
                let expected = match decision.map(|decision| decision.schedule) {
                    Some(crate::CheckedEqualitySchedule::Float) => {
                        (crate::ExpressionForm::Call, ApplicationOperator::Call)
                    }
                    Some(
                        crate::CheckedEqualitySchedule::Text
                        | crate::CheckedEqualitySchedule::Enum
                        | crate::CheckedEqualitySchedule::Quantity
                        | crate::CheckedEqualitySchedule::Plan,
                    )
                    | None => (crate::ExpressionForm::Binary, ApplicationOperator::Binary),
                };
                if self.package.node_kind(id) != Some(CheckedNodeKind::Expression(expected.0)) {
                    continue;
                }
                let Some(CheckedTerm::Application {
                    operator,
                    operation,
                    ..
                }) = self.package.term(id)
                else {
                    continue;
                };
                if *operator != expected.1 {
                    continue;
                }
                if !operation
                    .identity()
                    .is_some_and(|name| equality_operator(name).is_some())
                {
                    continue;
                }

                equality_ids
                    .insert_unique(id)
                    .map_err(|stop| stopped(budget, stop))?;
                // A decision belongs to an evaluation site of the application.
                // The clause's claim registration of an interned application is
                // the same computation and carries no decision of its own.
                let mut has_site = false;
                for occurrence in &node.occurrences {
                    budget.set_locus_form("reached_equality_occurrence");
                    read_visit(budget, 1).map_err(|_| native_error(budget))?;
                    if occurrence.role != CheckedOccurrenceRole::Expression {
                        continue;
                    }

                    has_site = true;
                    equality_occurrences
                        .push((id, occurrence))
                        .map_err(|stop| stopped(budget, stop))?;
                }
                if !has_site {
                    return Err(semantic_at(
                        SelectedMonitorTypeClosureErrorCode::Equality(
                            AdmittedEqualityReadErrorCode::UnavailableEqualityDecision,
                        ),
                        id,
                        budget,
                    ));
                }
            }
            let equality_applications = select_rows(
                rows.equality_applications,
                |id| equality_ids.binary_search(&id).is_ok(),
                budget,
                "equality_application_selection",
                |row| &row.application,
                preflight_equality_application,
            )?;
            let equality_facts = select_equality_facts(rows.equality_facts, &equality_ids, budget)?;
            let source_units = select_rows(
                rows.source_units,
                |id| reached.reached.contains(id),
                budget,
                "equality_source_unit_selection",
                |row| &row.structural_node,
                preflight_source_unit,
            )?;
            let mut equalities = storage::LeasedVec::with_capacity(budget.storage(), 0)
                .map_err(|stop| stopped(budget, stop))?;
            for &(id, occurrence) in &equality_occurrences {
                let decision = self
                    .package
                    .admitted_equality_in(
                        id,
                        occurrence,
                        EqualityRows::Selected(&equality_applications),
                        EqualityRows::Selected(&equality_facts),
                        EqualityRows::Selected(&source_units),
                        budget,
                    )
                    .map_err(|error| equality_error(error, occurrence, budget))?;

                let (application, lease) = storage::copy_node(id, budget.storage())
                    .map_err(|stop| stopped(budget, stop))?;
                equalities
                    .push(SelectedFactEquality {
                        id: SelectedFactEqualityId {
                            application,
                            occurrence: occurrence.clone(),
                        },
                        decision,
                    })
                    .map_err(|stop| stopped(budget, stop))?;
                equalities.retain_payload(lease);
            }
            let source_records = select_rows(
                rows.source_records,
                |id| reached.reached.contains(id),
                budget,
                "source_record_selection",
                |row| &row.structural_node,
                preflight_source_record,
            )?;
            let source_tuples = select_rows(
                rows.source_tuples,
                |id| reached.reached.contains(id),
                budget,
                "source_tuple_selection",
                |row| &row.structural_node,
                preflight_source_tuple,
            )?;
            let source_unions = select_rows(
                rows.source_unions,
                |id| reached.reached.contains(id),
                budget,
                "source_union_selection",
                |row| &row.structural_node,
                preflight_source_union,
            )?;
            let source_enums = select_rows(
                rows.source_enums,
                |id| reached.reached.contains(id),
                budget,
                "source_enum_selection",
                |row| &row.declaration.structural_node,
                preflight_source_enum,
            )?;
            let source_collections = select_source_collections(
                self.package,
                rows.source_collections,
                &reached.reached,
                budget,
            )?;
            let identities = reached
                .identities
                .with_source_record_claims(
                    self.package,
                    source_records
                        .iter()
                        .copied()
                        .map(storage::RowClaim::Borrowed),
                    budget,
                )
                .map_err(|error| exact_error(error, budget))?
                .with_source_tuple_claims(
                    self.package,
                    source_tuples
                        .iter()
                        .copied()
                        .map(storage::RowClaim::Borrowed),
                    budget,
                )
                .map_err(|error| exact_error(error, budget))?
                .with_source_union_claims(
                    self.package,
                    source_unions
                        .iter()
                        .copied()
                        .map(storage::RowClaim::Borrowed),
                    budget,
                )
                .map_err(|error| exact_error(error, budget))?
                .with_source_enum_claims(
                    self.package,
                    source_enums
                        .iter()
                        .copied()
                        .map(storage::RowClaim::Borrowed),
                    budget,
                )
                .map_err(|error| exact_error(error, budget))?
                .with_indexed_source_collection_claims(
                    self.package,
                    source_collections
                        .iter()
                        .map(|&(index, row)| (index, storage::RowClaim::Borrowed(row))),
                    budget,
                )
                .map_err(|error| exact_error(error, budget))?;
            // A parameter's name literal uses FSpec's unbounded Text marker.
            // It is metadata, not the parameter's ordinary value type. A Text
            // node used by an ordinary declaration or value remains required
            // and reaches the native unsupported-type refusal below.
            let mut required_types =
                storage::LeasedVec::<&CheckedNodeId>::with_capacity(budget.storage(), 0)
                    .map_err(|stop| stopped(budget, stop))?;
            for id in &reached.reached {
                let Some(node) = self.package.node(id) else {
                    continue;
                };
                budget.set_locus_form("ordinary_type_selection");
                read_visit(budget, 1).map_err(|_| native_error(budget))?;
                if node.semantic_type != *id {
                    required_types
                        .insert_unique(&node.semantic_type)
                        .map_err(|stop| stopped(budget, stop))?;
                }
            }
            for row in identities.source_record_rows() {
                for member in &row.members {
                    read_visit(budget, 1).map_err(|_| native_error(budget))?;

                    if let Some(type_node) = &member.type_node {
                        required_types
                            .insert_unique(type_node)
                            .map_err(|stop| stopped(budget, stop))?;
                    }
                }
            }
            for row in identities.source_tuple_rows() {
                for position in &row.positions {
                    read_visit(budget, 1).map_err(|_| native_error(budget))?;

                    if let Some(type_node) = &position.type_node {
                        required_types
                            .insert_unique(type_node)
                            .map_err(|stop| stopped(budget, stop))?;
                    }
                }
            }
            for row in identities.source_union_rows() {
                for member in &row.members {
                    for node in &member.payload_nodes {
                        read_visit(budget, 1).map_err(|_| native_error(budget))?;

                        required_types
                            .insert_unique(node)
                            .map_err(|stop| stopped(budget, stop))?;
                    }
                }
            }
            for row in identities.source_collection_rows() {
                read_visit(budget, 1).map_err(|_| native_error(budget))?;

                required_types
                    .insert_unique(&row.element_node)
                    .map_err(|stop| stopped(budget, stop))?;
            }
            // A bounded collection row projects its unbounded base node as part
            // of the wrapper. The base is projected on its own only when some
            // other reached node is typed by it, and then it needs its own row.
            let mut row_nodes =
                storage::LeasedVec::<&CheckedNodeId>::with_capacity(budget.storage(), 0)
                    .map_err(|stop| stopped(budget, stop))?;
            for row in identities.source_collection_rows() {
                read_visit(budget, 1).map_err(|_| native_error(budget))?;

                row_nodes
                    .insert_unique(&row.structural_node)
                    .map_err(|stop| stopped(budget, stop))?;
            }
            let mut wrapped_bases =
                storage::LeasedVec::<&CheckedNodeId>::with_capacity(budget.storage(), 0)
                    .map_err(|stop| stopped(budget, stop))?;
            for row in identities.source_collection_rows() {
                read_visit(budget, 1).map_err(|_| native_error(budget))?;
                if row.structural_node != row.base_node
                    && !row_nodes.binary_search(&&row.base_node).is_ok()
                {
                    wrapped_bases
                        .insert_unique(&row.base_node)
                        .map_err(|stop| stopped(budget, stop))?;
                }
            }
            for id in &reached.reached {
                let Some(node) = self.package.node(id) else {
                    continue;
                };
                read_visit(budget, 1).map_err(|_| native_error(budget))?;
                if node.semantic_type != *id && !row_nodes.binary_search(&id).is_ok() {
                    wrapped_bases.remove_key(&&node.semantic_type);
                }
            }
            budget.set_active_locus(Some(NativeJoinLocus {
                source: NativeJoinLocusSource::MonitorSeed(0),
                form: "selected_type_output",
            }));

            let mut exact_types = storage::LeasedVec::with_capacity(budget.storage(), 0)
                .map_err(|stop| stopped(budget, stop))?;
            for id in &reached.reached {
                let Some((position, _)) = self.package.node_with_position(id) else {
                    continue;
                };
                budget.set_active_locus(Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::GraphNode(position),
                    form: "selected_exact_type",
                }));
                read_visit(budget, 1).map_err(|_| native_error(budget))?;
                let is_exact_type = match self.package.node_kind(id) {
                    Some(CheckedNodeKind::ScalarType(
                        ScalarTypeForm::Dimension
                        | ScalarTypeForm::DimensionEquivalence
                        | ScalarTypeForm::Unit
                        | ScalarTypeForm::CompoundUnit,
                    )) => false,
                    Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Text)) => {
                        required_types.binary_search(&id).is_ok()
                    }
                    Some(CheckedNodeKind::ScalarType(_) | CheckedNodeKind::CompositeType(_)) => {
                        true
                    }
                    Some(CheckedNodeKind::BoundedDomain(BoundedDomainForm::CollectionBounds)) => {
                        row_nodes.binary_search(&id).is_ok()
                    }
                    _ => false,
                };
                if !is_exact_type || wrapped_bases.binary_search(&id).is_ok() {
                    continue;
                }
                let projection = self
                    .package
                    .project_exact_type(id, &identities, budget)
                    .map_err(|error| exact_error(error, budget))?;

                exact_types
                    .push(projection)
                    .map_err(|stop| stopped(budget, stop))?;
            }
            let layout =
                self.layout_context(&rows, &clocks[authority_index], authority_index, budget)?;
            Ok(SelectedMonitorTypeClosure {
                plan: *self,
                types: reached.types,
                identities,
                exact_types,
                clocks,
                authority,
                layout,
                equalities,
            })
        })()
    }

    /// Project one complete selected monitor type closure under kernel bounds.
    ///
    /// A validation refusal and a kernel stop are distinct outcomes. No partial
    /// selected closure is returned.
    pub fn project_selected_type_closure_bounded(
        &self,
        rows: SelectedMonitorClosureRows<'a>,
        bounds: &filament_exact::Bounds,
        storage: &filament_exact::StorageBudget,
    ) -> Result<SelectedMonitorTypeClosure<'a>, SelectedMonitorTypeClosureBoundedError> {
        let reached = self.read_reached_model_facts_bounded(
            ReachedProducerRows {
                declarations: rows.declarations,
                fields: rows.fields,
                tuples: rows.model_tuples,
                source_units: rows.source_units,
                enum_declarations: rows.model_enum_declarations,
                enum_members: rows.model_enum_members,
                enum_shapes: rows.model_enum_shapes,
                model_unions: rows.model_unions,
            },
            bounds,
            storage,
        )?;
        let clause = self.package.node(self.clause()).expect("admitted clause");
        let mut clocks = storage::LeasedVec::with_capacity(storage, 0)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        for occurrence in &clause.occurrences {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            if occurrence.role != CheckedOccurrenceRole::Claim {
                continue;
            }
            let clock = self
                .clock_for_claim_bounded(self.clause(), occurrence, bounds, storage)
                .map_err(|error| match error {
                    super::CheckedMonitorClockBoundedReadError::Stopped(stop) => {
                        SelectedMonitorTypeClosureBoundedError::Stopped(stop)
                    }
                    super::CheckedMonitorClockBoundedReadError::Refused(error) => {
                        SelectedMonitorTypeClosureBoundedError::Refused(
                            SelectedMonitorTypeClosureError {
                                code: SelectedMonitorTypeClosureErrorCode::Clock(error.code),
                                at: error.at,
                                occurrence: error.occurrence,
                                denied_locus: None,
                                stop: None,
                            },
                        )
                    }
                })?;
            clocks
                .push(clock)
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        }
        let (authority, authority_index) =
            self.bind_authority_bounded(rows.authority, &clocks, bounds, storage)?;

        let mut equality_occurrences = storage::LeasedVec::with_capacity(storage, 0)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        for id in &reached.reached {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            let Some(node) = self.package.node(id) else {
                continue;
            };
            let mut decision = None;
            if let Some(data) = self.package.checked_term_data() {
                for candidate in &data.equality_decisions {
                    bounds
                        .poll()
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                    if &candidate.application == id {
                        decision = Some(candidate);
                        break;
                    }
                }
            }
            let expected = match decision.map(|decision| decision.schedule) {
                Some(crate::CheckedEqualitySchedule::Float) => {
                    (crate::ExpressionForm::Call, ApplicationOperator::Call)
                }
                Some(
                    crate::CheckedEqualitySchedule::Text
                    | crate::CheckedEqualitySchedule::Enum
                    | crate::CheckedEqualitySchedule::Quantity
                    | crate::CheckedEqualitySchedule::Plan,
                )
                | None => (crate::ExpressionForm::Binary, ApplicationOperator::Binary),
            };
            if self.package.node_kind(id) != Some(CheckedNodeKind::Expression(expected.0)) {
                continue;
            }
            let Some(CheckedTerm::Application {
                operator,
                operation,
                ..
            }) = self.package.term(id)
            else {
                continue;
            };
            if *operator != expected.1
                || !operation
                    .identity()
                    .is_some_and(|name| equality_operator(name).is_some())
            {
                continue;
            }
            let mut has_site = false;
            for occurrence in &node.occurrences {
                bounds
                    .poll()
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                if occurrence.role != CheckedOccurrenceRole::Expression {
                    continue;
                }
                has_site = true;
                equality_occurrences
                    .push((id, occurrence))
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            }
            if !has_site {
                let at = super::super::DiagnosticNode::copy(id, bounds, storage)
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                return Err(SelectedMonitorTypeClosureBoundedError::Refused(
                    SelectedMonitorTypeClosureError {
                        code: SelectedMonitorTypeClosureErrorCode::Equality(
                            AdmittedEqualityReadErrorCode::UnavailableEqualityDecision,
                        ),
                        at: Some(at),
                        occurrence: None,
                        denied_locus: None,
                        stop: None,
                    },
                ));
            }
        }
        let mut equalities = storage::LeasedVec::with_capacity(storage, 0)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        for &(id, occurrence) in &equality_occurrences {
            let decision = self
                .package
                .admitted_equality_bounded(
                    id,
                    occurrence,
                    rows.equality_applications,
                    rows.equality_facts,
                    rows.source_units,
                    bounds,
                    storage,
                )
                .map_err(|error| match error {
                    crate::AdmittedEqualityBoundedReadError::Stopped(stop) => {
                        SelectedMonitorTypeClosureBoundedError::Stopped(stop)
                    }
                    crate::AdmittedEqualityBoundedReadError::Refused(error) => {
                        SelectedMonitorTypeClosureBoundedError::Refused(
                            SelectedMonitorTypeClosureError {
                                code: SelectedMonitorTypeClosureErrorCode::Equality(error.code),
                                at: error.at.or(error.application),
                                occurrence: Some(occurrence.clone()),
                                denied_locus: None,
                                stop: None,
                            },
                        )
                    }
                })?;
            let (application, lease) = storage::copy_node(id, storage)
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            equalities
                .push(SelectedFactEquality {
                    id: SelectedFactEqualityId {
                        application,
                        occurrence: occurrence.clone(),
                    },
                    decision,
                })
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            equalities.retain_payload(lease);
        }

        let source_records = select_rows_bounded(
            rows.source_records,
            &reached.reached,
            bounds,
            storage,
            |row| &row.structural_node,
        )?;
        let source_tuples = select_rows_bounded(
            rows.source_tuples,
            &reached.reached,
            bounds,
            storage,
            |row| &row.structural_node,
        )?;
        let source_unions = select_rows_bounded(
            rows.source_unions,
            &reached.reached,
            bounds,
            storage,
            |row| &row.structural_node,
        )?;
        let source_enums = select_rows_bounded(
            rows.source_enums,
            &reached.reached,
            bounds,
            storage,
            |row| &row.declaration.structural_node,
        )?;
        let source_collections = select_source_collections_bounded(
            rows.source_collections,
            &reached.reached,
            bounds,
            storage,
        )?;
        let identities = reached
            .identities
            .with_source_record_rows_ref_bounded(
                self.package,
                source_records.iter().copied(),
                bounds,
                storage,
            )
            .map_err(exact_bounded_error)?
            .with_source_tuple_rows_ref_bounded(
                self.package,
                source_tuples.iter().copied(),
                bounds,
                storage,
            )
            .map_err(exact_bounded_error)?
            .with_source_union_rows_ref_bounded(
                self.package,
                source_unions.iter().copied(),
                bounds,
                storage,
            )
            .map_err(exact_bounded_error)?
            .with_source_enum_rows_ref_bounded(
                self.package,
                source_enums.iter().copied(),
                bounds,
                storage,
            )
            .map_err(exact_bounded_error)?
            .with_indexed_source_collection_rows_ref_bounded(
                self.package,
                source_collections.iter().copied(),
                bounds,
                storage,
            )
            .map_err(exact_bounded_error)?;

        let mut required_types = storage::LeasedVec::<&CheckedNodeId>::with_capacity(storage, 0)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        for id in &reached.reached {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            if let Some(node) = self.package.node(id) {
                if node.semantic_type != *id {
                    required_types
                        .insert_unique(&node.semantic_type)
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                }
            }
        }
        for row in identities.source_record_rows() {
            for member in &row.members {
                bounds
                    .poll()
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                if let Some(type_node) = &member.type_node {
                    required_types
                        .insert_unique(type_node)
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                }
            }
        }
        for row in identities.source_tuple_rows() {
            for position in &row.positions {
                bounds
                    .poll()
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                if let Some(type_node) = &position.type_node {
                    required_types
                        .insert_unique(type_node)
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                }
            }
        }
        for row in identities.source_union_rows() {
            for member in &row.members {
                for node in &member.payload_nodes {
                    bounds
                        .poll()
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                    required_types
                        .insert_unique(node)
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                }
            }
        }
        for row in identities.source_collection_rows() {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            required_types
                .insert_unique(&row.element_node)
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        }
        let mut row_nodes = storage::LeasedVec::<&CheckedNodeId>::with_capacity(storage, 0)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        let mut wrapped_bases = storage::LeasedVec::<&CheckedNodeId>::with_capacity(storage, 0)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        for row in identities.source_collection_rows() {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            row_nodes
                .insert_unique(&row.structural_node)
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            if row.structural_node != row.base_node {
                wrapped_bases
                    .insert_unique(&row.base_node)
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            }
        }
        for id in &reached.reached {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            if let Some(node) = self.package.node(id) {
                if node.semantic_type != *id && row_nodes.binary_search(&id).is_err() {
                    wrapped_bases.remove_key(&&node.semantic_type);
                }
            }
        }
        let mut exact_types = storage::LeasedVec::with_capacity(storage, 0)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        for id in &reached.reached {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            let is_exact_type = match self.package.node_kind(id) {
                Some(CheckedNodeKind::ScalarType(
                    ScalarTypeForm::Dimension
                    | ScalarTypeForm::DimensionEquivalence
                    | ScalarTypeForm::Unit
                    | ScalarTypeForm::CompoundUnit,
                )) => false,
                Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Text)) => {
                    required_types.binary_search(&id).is_ok()
                }
                Some(CheckedNodeKind::ScalarType(_) | CheckedNodeKind::CompositeType(_)) => true,
                Some(CheckedNodeKind::BoundedDomain(BoundedDomainForm::CollectionBounds)) => {
                    row_nodes.binary_search(&id).is_ok()
                }
                _ => false,
            };
            if !is_exact_type || wrapped_bases.binary_search(&id).is_ok() {
                continue;
            }
            let projection = self
                .package
                .project_exact_type_bounded(id, &identities, bounds, storage)
                .map_err(exact_bounded_error)?;
            exact_types
                .push(projection)
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        }
        let layout = self.layout_context_bounded(
            &rows,
            &clocks[authority_index],
            authority_index,
            bounds,
            storage,
        )?;
        Ok(SelectedMonitorTypeClosure {
            plan: *self,
            types: reached.types,
            identities,
            exact_types,
            clocks,
            authority,
            layout,
            equalities,
        })
    }
}
