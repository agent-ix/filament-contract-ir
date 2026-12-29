// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Atomic selected monitor type closure (FR-357-AC-1..4).

use super::authority::{
    SelectedMonitorAuthorityErrorCode, SelectedMonitorAuthorityReceipt, SelectedMonitorAuthorityRow,
};
use super::layout_context::SelectedMonitorLayoutContext;
use super::reached_model_read::{exact_bounded_error, ReachedProducerRows};
use super::{CheckedMonitorClockRead, CheckedMonitorClockReadErrorCode, CheckedMonitorPlanRef};
use crate::checked_package::v2::equality_projection::equality_operator;
use crate::checked_package::v2::native_join_storage as storage;
use crate::checked_package::v2::{
    AdmittedEqualityReadErrorCode, ApplicationOperator,
    BoundedDomainForm, CheckedNodeId, CheckedNodeKind, CheckedOccurrence, CheckedOccurrenceRole,
    CheckedTerm, ExactTypeProjection, ExactTypeProjectionErrorCode, ScalarTypeForm,
    SelectedEqualityApplicationRow, SelectedEqualityFactRow, SelectedExactDeclarationRow,
    SelectedExactFieldRow, SelectedExactIdentities, SelectedFactEquality, SelectedFactEqualityId,
    SelectedModelEnumDeclarationRow, SelectedModelEnumErrorCode, SelectedModelEnumMemberRow,
    SelectedModelEnumShapeRow, SelectedSourceCollectionRow, SelectedSourceEnumRow,
    SelectedSourceRecordRow, SelectedSourceTupleRow, SelectedSourceUnionRow, SelectedSourceUnitRow,
    SelectedTupleDeclarationRow, SelectedTypeDeclarations,
};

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
}

/// First typed refusal, without any partial selected closure.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
#[error("selected monitor type closure refused: {code:?} at {at:?}")]
pub struct SelectedMonitorTypeClosureError {
    /// Stable native cause.
    pub code: SelectedMonitorTypeClosureErrorCode,
    /// First native node when its owned diagnostic was admitted.
    pub at: Option<super::super::DiagnosticNode>,
    /// First selected claim occurrence when its diagnostic was admitted.
    pub occurrence: Option<CheckedOccurrence>,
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

impl<'a> CheckedMonitorPlanRef<'a> {
    pub fn project_selected_type_closure_bounded(
        &self,
        rows: SelectedMonitorClosureRows<'a>,
        bounds: &filament_exact::Bounds,
        storage: &filament_exact::StorageBudget,
    ) -> Result<SelectedMonitorTypeClosure<'a>, SelectedMonitorTypeClosureBoundedError> {
        let reached = match self.read_reached_model_facts_bounded(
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
        ) {
            Ok(reached) => reached,
            Err(error) => return Err(error),
        };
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
                    },
                ));
            }
        }
        let mut equalities = storage::LeasedVec::with_capacity(storage, 0)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        for &(id, occurrence) in &equality_occurrences {
            let mut application_rows = storage::LeasedVec::with_capacity(storage, 0)
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            for row in rows.equality_applications {
                bounds
                    .poll()
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                if row.application == *id && row.occurrence == *occurrence {
                    application_rows
                        .push(row)
                        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                }
            }
            let mut fact_rows = storage::LeasedVec::with_capacity(storage, 0)
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            for row in rows.equality_facts {
                bounds
                    .poll()
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                fact_rows
                    .push(row)
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            }
            let mut source_unit_rows = storage::LeasedVec::with_capacity(storage, 0)
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            for row in rows.source_units {
                bounds
                    .poll()
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                source_unit_rows
                    .push(row)
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            }
            let decision = self
                .package
                .admitted_equality_selected_bounded(
                    id,
                    occurrence,
                    &application_rows,
                    &fact_rows,
                    &source_unit_rows,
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
            .map_err(|error| match exact_bounded_error(error) {
                SelectedMonitorTypeClosureBoundedError::Refused(error)
                    if error.code
                        == SelectedMonitorTypeClosureErrorCode::Exact(
                            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        )
                                && error.at.as_ref().is_some_and(|at| {
                            source_collections.iter().any(|(_, row)| {
                                let locus_matches = row.structural_node == **at
                                    || row.key_node.as_ref().is_some_and(|key| *key == **at);
                                let malformed_key = match self.package.node_kind(&row.base_node) {
                                    Some(CheckedNodeKind::CompositeType(
                                        crate::checked_package::v2::CompositeTypeForm::Map,
                                    )) => row.key_node.as_ref().is_none_or(|key| {
                                        key == &row.element_node
                                    }),
                                    _ => row.key_node.is_some(),
                                };
                                locus_matches && malformed_key
                            })
                        }) =>
                {
                    SelectedMonitorTypeClosureBoundedError::Refused(
                        SelectedMonitorTypeClosureError {
                            code: SelectedMonitorTypeClosureErrorCode::CollectionKey,
                            at: error.at,
                            occurrence: error.occurrence,
                        },
                    )
                }
                other => other,
            })?;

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
