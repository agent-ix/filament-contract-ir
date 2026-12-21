// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Bounded reads of explicitly selected model and equality facts (FR-357-AC-5..8).

use super::equality_projection::LeasedEqualityDecision;
use super::exact_projection::{
    project_record_field_type, project_record_field_type_bounded_core, ProjectionBudget,
};
use super::model_members::MemberType;
use super::native_join_storage::{
    copy_declaration_row, copy_field_row, copy_node, copy_text, LeasedVec,
};
use super::{
    AdmittedEqualityReadError, CheckedNodeId, CheckedNodeKind, CheckedOccurrence, CheckedPackageV2,
    EqualityFactWitness, ExactTypeProjectionError, ExactTypeProjectionErrorCode, ModelForm,
    NativeJoinBudget, SelectedEqualityApplicationRow, SelectedEqualityFactRow,
    SelectedExactDeclarationRow, SelectedExactFieldRow, SelectedExactIdentities,
    SelectedSourceUnitRow,
};
use filament_exact::{Bounds, Presence, Stop, StorageBox, StorageBudget, ValueType};

/// An explicitly selected original field of an admitted record declaration.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct SelectedFactFieldId {
    /// Final structural node of the declaring record.
    pub record: CheckedNodeId,
    /// Original selected-document field identity.
    pub original_identity: Box<str>,
}

/// One explicitly selected equality application and exact occurrence.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct SelectedFactEqualityId {
    /// Final application node.
    pub application: CheckedNodeId,
    /// Exact admitted occurrence.
    pub occurrence: CheckedOccurrence,
}

/// Admitted node and occurrence IDs to inspect; these IDs do not assert reachability.
pub struct SelectedFactIds<'a> {
    /// Selected model declarations, possibly repeated.
    pub declarations: &'a [CheckedNodeId],
    /// Selected original record fields, possibly repeated.
    pub fields: &'a [SelectedFactFieldId],
    /// Selected equality applications and occurrences, possibly repeated.
    pub equalities: &'a [SelectedFactEqualityId],
}

/// Full-emission producer rows supplied by the caller from one final emission.
pub struct SelectedFactRows<'a> {
    /// FSL-selected Exact declaration identities.
    pub declarations: &'a [SelectedExactDeclarationRow],
    /// FSL-selected record field identities.
    pub fields: &'a [SelectedExactFieldRow],
    /// Source-unit identities used by selected equality decisions.
    pub source_units: &'a [SelectedSourceUnitRow],
    /// Original equality application identities and occurrences.
    pub equality_applications: &'a [SelectedEqualityApplicationRow],
    /// Original typed equality facts.
    pub equality_facts: &'a [SelectedEqualityFactRow],
}

/// One selected field with admitted order, presence and complete Exact type.
#[derive(Debug, Eq, PartialEq)]
pub struct SelectedFactField {
    /// Joined producer identity row.
    pub row: SelectedExactFieldRow,
    /// Admitted field name.
    pub name: Box<str>,
    /// Zero-based position in the admitted record's effective field order.
    pub order: usize,
    /// Required or optional presence.
    pub presence: Presence,
    /// Admitted, representable field type.
    pub value_type: ValueType,
}

/// One selected equality with its original occurrence and opaque admitted decision.
#[derive(Debug, Eq, PartialEq)]
pub struct SelectedFactEquality {
    /// Full final application node and occurrence.
    pub id: SelectedFactEqualityId,
    /// FR-353's complete admitted decision.
    pub decision: LeasedEqualityDecision,
}

/// Complete facts for only the explicit selection; no monitor closure is certified.
#[derive(Debug, Eq, PartialEq)]
pub struct SelectedFacts {
    /// Selected declaration identities in first-selection order.
    pub declarations: LeasedVec<SelectedExactDeclarationRow>,
    /// Selected fields in first-selection order, with admitted producer order retained.
    pub fields: LeasedVec<SelectedFactField>,
    /// Selected equality decisions in first-selection order.
    pub equalities: LeasedVec<SelectedFactEquality>,
}

/// Stable cause of a selected-fact refusal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectedFactsErrorCode {
    /// A selected node is not in this package.
    UnknownNode,
    /// A selected node belongs to another package.
    ForeignNode,
    /// A selected declaration or field has no supported admitted form.
    UnsupportedForm,
    /// A selected field is not in its admitted record.
    UnknownField,
    /// A required selected producer row is absent.
    MissingRow,
    /// A required producer row conflicts with another row.
    DuplicateRow,
    /// An Exact identity or type projection refused.
    Exact,
    /// An admitted equality decision refused.
    Equality,
    /// The next visit exceeds the join stage's visit limit.
    ExhaustedWork,
    /// The original bounded execution stopped before producing a selected view.
    Stopped,
}

impl SelectedFactsErrorCode {
    /// Stable machine-readable spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnknownNode => "unknown_node",
            Self::ForeignNode => "foreign_node",
            Self::UnsupportedForm => "unsupported_form",
            Self::UnknownField => "unknown_field",
            Self::MissingRow => "missing_row",
            Self::DuplicateRow => "duplicate_row",
            Self::Exact => "exact",
            Self::Equality => "equality",
            Self::ExhaustedWork => "exhausted_work",
            Self::Stopped => "stopped",
        }
    }

    /// All stable refusal codes.
    pub const fn all() -> &'static [Self] {
        &[
            Self::UnknownNode,
            Self::ForeignNode,
            Self::UnsupportedForm,
            Self::UnknownField,
            Self::MissingRow,
            Self::DuplicateRow,
            Self::Exact,
            Self::Equality,
            Self::ExhaustedWork,
            Self::Stopped,
        ]
    }

    /// Decode a stable refusal code.
    pub fn from_code(code: &str) -> Option<Self> {
        Self::all()
            .iter()
            .copied()
            .find(|value| value.as_str() == code)
    }
}

/// Typed first refusal; no partial selected view accompanies it.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("selected facts refused: {code:?} at {at:?}")]
pub struct SelectedFactsError {
    /// Stable category.
    pub code: SelectedFactsErrorCode,
    /// First native graph or row locus.
    pub at: Option<super::DiagnosticNode>,
    /// Selected occurrence, when the failing request is equality.
    pub occurrence: Option<CheckedOccurrence>,
    /// Original field identity, when the failing request is a field.
    pub field: Option<super::DiagnosticText>,
    /// Native Exact refusal, when one occurred.
    pub exact: Option<StorageBox<ExactTypeProjectionError>>,
    /// Exact type or identity code returned by the selected field type helper.
    pub exact_code: Option<ExactTypeProjectionErrorCode>,
    /// Native FR-353 refusal, when one occurred.
    pub equality: Option<StorageBox<AdmittedEqualityReadError>>,
    /// Original interruption when a value, physical or cancellation bound stopped execution.
    pub stop: Option<Stop>,
}

impl SelectedFactsError {
    fn new(code: SelectedFactsErrorCode, at: &CheckedNodeId, cx: &FactWalk) -> Self {
        let at = match super::DiagnosticNode::copy(at, &cx.bounds, &cx.owner) {
            Ok(at) => at,
            Err(stop) => return Self::stopped(stop),
        };
        Self {
            code,
            at: Some(at),
            occurrence: None,
            field: None,
            exact: None,
            exact_code: None,
            equality: None,
            stop: None,
        }
    }

    fn stopped(stop: Stop) -> Self {
        Self {
            code: SelectedFactsErrorCode::Stopped,
            at: None,
            occurrence: None,
            field: None,
            exact: None,
            exact_code: None,
            equality: None,
            stop: Some(stop),
        }
    }
}

struct FactWalk<'b> {
    native: Option<&'b mut NativeJoinBudget>,
    bounds: Bounds,
    owner: StorageBudget,
}

enum ExactReadFailure {
    Budget(ExactTypeProjectionError),
    Bounded(super::ExactTypeProjectionBoundedError),
}

enum EqualityReadFailure {
    Budget(AdmittedEqualityReadError),
    Bounded(super::AdmittedEqualityBoundedReadError),
}

impl FactWalk<'_> {
    fn charge(&mut self, at: &CheckedNodeId) -> Result<(), SelectedFactsError> {
        self.bounds.poll().map_err(SelectedFactsError::stopped)?;
        if let Some(native) = self.native.as_deref_mut() {
            if !native.visit(1) {
                return Err(SelectedFactsError::new(
                    SelectedFactsErrorCode::ExhaustedWork,
                    at,
                    self,
                ));
            }
        }
        Ok(())
    }

    fn text(&mut self, _at: &CheckedNodeId, value: &str) -> Result<(), SelectedFactsError> {
        super::native_join_storage::check_text_bytes(&self.bounds, value.len())
            .map_err(SelectedFactsError::stopped)
    }

    fn field_error(&self, mut error: SelectedFactsError, field: &str) -> SelectedFactsError {
        if error.stop.is_none() {
            error.field = match super::DiagnosticText::copy(field, &self.bounds, &self.owner) {
                Ok(field) => Some(field),
                Err(stop) => return SelectedFactsError::stopped(stop),
            };
        }
        error
    }
}

fn charge_material(
    cx: &mut FactWalk,
    at: &CheckedNodeId,
    _value: &impl std::fmt::Debug,
) -> Result<(), SelectedFactsError> {
    cx.charge(at)
}

fn remember<'a, T: Ord>(
    seen: &mut LeasedVec<&'a T>,
    item: &'a T,
) -> Result<bool, SelectedFactsError> {
    match seen.binary_search(&item) {
        Ok(_) => Ok(false),
        Err(index) => {
            seen.insert(index, item)
                .map_err(SelectedFactsError::stopped)?;
            Ok(true)
        }
    }
}

fn exact_error(
    error: ExactTypeProjectionError,
    cx: &FactWalk<'_>,
    fallback: &CheckedNodeId,
) -> SelectedFactsError {
    if let Some(stop) = error.stop.clone() {
        return SelectedFactsError::stopped(stop);
    }
    let at = match error.at.clone().or_else(|| error.requested.clone()) {
        Some(at) => at,
        None => match super::DiagnosticNode::copy(fallback, &cx.bounds, &cx.owner) {
            Ok(at) => at,
            Err(stop) => return SelectedFactsError::stopped(stop),
        },
    };
    let exact = match StorageBox::admitted(error, &cx.bounds, &cx.owner) {
        Ok(error) => error,
        Err(stop) => return SelectedFactsError::stopped(stop),
    };
    SelectedFactsError {
        code: SelectedFactsErrorCode::Exact,
        at: Some(at),
        occurrence: None,
        field: None,
        exact: Some(exact),
        exact_code: None,
        equality: None,
        stop: None,
    }
}

fn exact_bounded_error(
    error: super::ExactTypeProjectionBoundedError,
    cx: &FactWalk<'_>,
    fallback: &CheckedNodeId,
) -> SelectedFactsError {
    match error {
        super::ExactTypeProjectionBoundedError::Stopped(stop) => {
            SelectedFactsError::stopped(stop)
        }
        super::ExactTypeProjectionBoundedError::Refused(error) => {
            exact_error(error, cx, fallback)
        }
    }
}

fn equality_error(
    error: AdmittedEqualityReadError,
    fallback: &CheckedNodeId,
    occurrence: &CheckedOccurrence,
    cx: &FactWalk<'_>,
) -> SelectedFactsError {
    if let Some(stop) = error.stop.clone() {
        return SelectedFactsError::stopped(stop);
    }
    let at = match error.at.clone() {
        Some(at) => at,
        None => match super::DiagnosticNode::copy(fallback, &cx.bounds, &cx.owner) {
            Ok(at) => at,
            Err(stop) => return SelectedFactsError::stopped(stop),
        },
    };
    let equality = match StorageBox::admitted(error, &cx.bounds, &cx.owner) {
        Ok(error) => error,
        Err(stop) => return SelectedFactsError::stopped(stop),
    };
    SelectedFactsError {
        code: SelectedFactsErrorCode::Equality,
        at: Some(at),
        occurrence: Some(occurrence.clone()),
        field: None,
        exact: None,
        exact_code: None,
        equality: Some(equality),
        stop: None,
    }
}

fn equality_bounded_error(
    error: super::AdmittedEqualityBoundedReadError,
    fallback: &CheckedNodeId,
    occurrence: &CheckedOccurrence,
    cx: &FactWalk<'_>,
) -> SelectedFactsError {
    match error {
        super::AdmittedEqualityBoundedReadError::Stopped(stop) => {
            SelectedFactsError::stopped(stop)
        }
        super::AdmittedEqualityBoundedReadError::Refused(error) => {
            equality_error(error, fallback, occurrence, cx)
        }
    }
}

impl CheckedPackageV2 {
    /// Read complete, explicitly selected model and equality facts under the caller's visit limit and storage owner.
    ///
    /// The caller supplies rows from one final FSL emission. Structural joins are checked here,
    /// but an opaque Exact payload cannot be authenticated from caller-created rows. The result
    /// does not prove entry reachability or a generated-source declaration closure.
    pub fn project_selected_facts(
        &self,
        ids: SelectedFactIds<'_>,
        rows: SelectedFactRows<'_>,
        native_budget: &mut NativeJoinBudget,
    ) -> Result<SelectedFacts, SelectedFactsError> {
        native_budget.begin();
        let mut cx = FactWalk {
            bounds: native_budget.bounds().clone(),
            owner: native_budget.storage().clone(),
            native: Some(native_budget),
        };
        self.project_selected_facts_with_walk(ids, rows, cx)
    }

    fn project_selected_facts_with_walk(
        &self,
        ids: SelectedFactIds<'_>,
        rows: SelectedFactRows<'_>,
        mut cx: FactWalk<'_>,
    ) -> Result<SelectedFacts, SelectedFactsError> {
        let owner = cx.owner.clone();
        let mut selected_declarations =
            LeasedVec::with_capacity(&owner, 0).map_err(SelectedFactsError::stopped)?;
        let mut selected_fields =
            LeasedVec::with_capacity(&owner, 0).map_err(SelectedFactsError::stopped)?;
        let mut selected_equalities =
            LeasedVec::with_capacity(&owner, 0).map_err(SelectedFactsError::stopped)?;
        let mut seen_declarations =
            LeasedVec::with_capacity(&owner, 0).map_err(SelectedFactsError::stopped)?;
        let mut seen_fields =
            LeasedVec::with_capacity(&owner, 0).map_err(SelectedFactsError::stopped)?;
        let mut seen_equalities =
            LeasedVec::with_capacity(&owner, 0).map_err(SelectedFactsError::stopped)?;
        let mut joined_declarations =
            LeasedVec::with_capacity(&owner, 0).map_err(SelectedFactsError::stopped)?;

        for id in ids.declarations {
            charge_material(&mut cx, id, id)?;
            if !remember(&mut seen_declarations, id)? {
                continue;
            }
            let declaration =
                self.selected_fact_declaration(id, &rows, &mut cx, &mut joined_declarations)?;
            cx.charge(id)?;
            let (row, lease) =
                copy_declaration_row(declaration, &owner).map_err(SelectedFactsError::stopped)?;
            selected_declarations
                .push(row)
                .map_err(SelectedFactsError::stopped)?;
            selected_declarations.retain_payload(lease);
        }

        for id in ids.fields {
            charge_material(&mut cx, &id.record, id)?;
            cx.text(&id.record, &id.original_identity)?;
            if !remember(&mut seen_fields, id)? {
                continue;
            }
            let declaration = self.selected_fact_declaration(
                &id.record,
                &rows,
                &mut cx,
                &mut joined_declarations,
            )?;
            let (ambiguous, fields) =
                self.models
                    .selected_record_fields(&id.record)
                    .ok_or_else(|| {
                        let mut error = SelectedFactsError::new(
                            SelectedFactsErrorCode::UnsupportedForm,
                            &id.record,
                            &cx,
                        );
                        error = cx.field_error(error, &id.original_identity);
                        error
                    })?;
            if ambiguous.is_some() {
                return Err(SelectedFactsError::new(
                    SelectedFactsErrorCode::UnsupportedForm,
                    &id.record,
                    &cx,
                ));
            }
            let mut selected = None;
            for (order, field) in fields.enumerate() {
                cx.charge(&id.record)?;
                if field.identity == id.original_identity.as_ref() {
                    selected = Some((order, field));
                    break;
                }
            }
            let (order, field) = selected.ok_or_else(|| {
                let mut error =
                    SelectedFactsError::new(SelectedFactsErrorCode::UnknownField, &id.record, &cx);
                error = cx.field_error(error, &id.original_identity);
                error
            })?;
            let row = find_field_row(rows.fields, id, declaration, &mut cx)?;
            cx.charge(&id.record)?;
            let member_type = field.member_type.ok_or_else(|| {
                SelectedFactsError::new(SelectedFactsErrorCode::UnsupportedForm, &id.record, &cx)
            })?;
            let member_type = if field.optional {
                match member_type {
                    MemberType::Option(inner) => inner.as_ref(),
                    _ => {
                        return Err(SelectedFactsError::new(
                            SelectedFactsErrorCode::UnsupportedForm,
                            &id.record,
                            &cx,
                        ));
                    }
                }
            } else {
                member_type
            };
            charge_material(&mut cx, &id.record, member_type)?;
            let (declaration, declaration_lease) =
                copy_declaration_row(declaration, &owner).map_err(SelectedFactsError::stopped)?;
            let mut declaration_rows = [Some((declaration, Some(declaration_lease))), None];
            if let MemberType::Reference(target)
            | MemberType::Record(target)
            | MemberType::Quantity(target) = member_type
            {
                cx.charge(target)?;
                if target != &id.record {
                    let target = find_declaration_row(rows.declarations, target, None, &mut cx)?;
                    let (target, lease) = copy_declaration_row(target, &owner)
                        .map_err(SelectedFactsError::stopped)?;
                    declaration_rows[1] = Some((target, Some(lease)));
                }
            }
            for (declaration_row, _) in declaration_rows.iter().flatten() {
                cx.text(
                    &declaration_row.structural_node,
                    &declaration_row.selected_document,
                )?;
                cx.text(
                    &declaration_row.structural_node,
                    &declaration_row.original_identity,
                )?;
                cx.charge(&declaration_row.structural_node)?;
            }
            cx.text(&id.record, &row.selected_document)?;
            cx.text(&id.record, &row.record_original_identity)?;
            cx.text(&id.record, &row.field_original_identity)?;
            cx.charge(&id.record)?;
            let (join_row, field_storage) =
                copy_field_row(row, &owner).map_err(SelectedFactsError::stopped)?;
            let identities_result = if let Some(native) = cx.native.as_deref_mut() {
                SelectedExactIdentities::admit_stage_rows(
                    self,
                    declaration_rows.into_iter().flatten(),
                    [(join_row, Some(field_storage))],
                    native,
                )
                .map_err(ExactReadFailure::Budget)
            } else {
                let declaration_refs = declaration_rows
                    .iter()
                    .flatten()
                    .map(|(row, _)| row);
                let field_rows = [join_row];
                SelectedExactIdentities::from_stage_rows_ref_bounded(
                    self,
                    declaration_refs,
                    field_rows.iter(),
                    &cx.bounds,
                    &owner,
                )
                .map_err(ExactReadFailure::Bounded)
            };
            let identities = match identities_result {
                Ok(identities) => identities,
                Err(ExactReadFailure::Budget(error)) => {
                    return Err(exact_error(error, &cx, &id.record));
                }
                Err(ExactReadFailure::Bounded(error)) => {
                    return Err(exact_bounded_error(error, &cx, &id.record));
                }
            };
            cx.charge(&id.record)?;
            let value_type_result = if let Some(native) = cx.native.as_deref_mut() {
                project_record_field_type(self, &identities, member_type, &id.record, native)
            } else {
                let mut budget = ProjectionBudget::new(&cx.bounds, &owner);
                project_record_field_type_bounded_core(
                    self,
                    &identities,
                    member_type,
                    &id.record,
                    &mut budget,
                )
            };
            let value_type = match value_type_result {
                Ok(value_type) => value_type,
                Err(exact) => {
                    let code = exact.code;
                    let mut error = if cx.native.is_some() {
                        exact_error(exact, &cx, &id.record)
                    } else {
                        exact_bounded_error(
                            super::ExactTypeProjectionBoundedError::Refused(exact),
                            &cx,
                            &id.record,
                        )
                    };
                    if error.stop.is_none() {
                        error = cx.field_error(error, &id.original_identity);
                        error.exact_code = Some(code);
                    }
                    return Err(error);
                }
            };
            cx.text(&id.record, field.name)?;
            cx.charge(&id.record)?;
            let (row, row_lease) =
                copy_field_row(row, &owner).map_err(SelectedFactsError::stopped)?;
            let (name, name_lease) =
                copy_text(field.name, &owner).map_err(SelectedFactsError::stopped)?;
            selected_fields
                .push(SelectedFactField {
                    row,
                    name,
                    order,
                    presence: if field.optional {
                        Presence::Optional
                    } else {
                        Presence::Required
                    },
                    value_type,
                })
                .map_err(SelectedFactsError::stopped)?;
            selected_fields.retain_payload(row_lease);
            selected_fields.retain_payload(name_lease);
        }

        for id in ids.equalities {
            cx.charge(&id.application)?;
            if !remember(&mut seen_equalities, id)? {
                continue;
            }
            charge_material(&mut cx, &id.application, id)?;
            cx.charge(&id.application)?;
            if self.node(&id.application).is_none() {
                return Err(SelectedFactsError::new(
                    if id.application.package.as_ref() == self.name() {
                        SelectedFactsErrorCode::UnknownNode
                    } else {
                        SelectedFactsErrorCode::ForeignNode
                    },
                    &id.application,
                    &cx,
                ));
            }
            let application_row = find_equality_row(rows.equality_applications, id, &mut cx)?;
            let mut facts =
                LeasedVec::with_capacity(&owner, 0).map_err(SelectedFactsError::stopped)?;
            for row in rows.equality_facts {
                cx.charge(&row.structural_node)?;
                if (row.checked_application == id.application && row.occurrence == id.occurrence)
                    || row.application == application_row.node_key
                {
                    charge_material(&mut cx, &row.structural_node, row)?;
                    facts.push(row).map_err(SelectedFactsError::stopped)?;
                }
            }
            let mut units =
                LeasedVec::with_capacity(&owner, 0).map_err(SelectedFactsError::stopped)?;
            for row in rows.source_units {
                cx.charge(&row.structural_node)?;
                let mut selected = false;
                for fact in &facts {
                    cx.charge(&fact.structural_node)?;
                    selected |= fact.structural_node == row.structural_node
                        || matches!(&fact.fact, EqualityFactWitness::Unit { unit_id, .. } if unit_id == &row.unit_id);
                }
                if selected {
                    charge_material(&mut cx, &row.structural_node, row)?;
                    units.push(row).map_err(SelectedFactsError::stopped)?;
                }
            }
            let decision_result = if let Some(native) = cx.native.as_deref_mut() {
                self.admitted_equality(
                    &id.application,
                    &id.occurrence,
                    std::slice::from_ref(application_row),
                    &facts,
                    &units,
                    native,
                )
                .map_err(EqualityReadFailure::Budget)
            } else {
                self.admitted_equality_bounded(
                    &id.application,
                    &id.occurrence,
                    std::slice::from_ref(application_row),
                    &facts,
                    &units,
                    &cx.bounds,
                    &owner,
                )
                .map_err(EqualityReadFailure::Bounded)
            };
            let decision = match decision_result {
                Ok(decision) => decision,
                Err(EqualityReadFailure::Budget(error)) => {
                    return Err(equality_error(error, &id.application, &id.occurrence, &cx));
                }
                Err(EqualityReadFailure::Bounded(error)) => {
                    return Err(equality_bounded_error(
                        error,
                        &id.application,
                        &id.occurrence,
                        &cx,
                    ));
                }
            };
            let (application, lease) =
                copy_node(&id.application, &owner).map_err(SelectedFactsError::stopped)?;
            selected_equalities
                .push(SelectedFactEquality {
                    id: SelectedFactEqualityId {
                        application,
                        occurrence: id.occurrence.clone(),
                    },
                    decision,
                })
                .map_err(SelectedFactsError::stopped)?;
            selected_equalities.retain_payload(lease);
        }

        Ok(SelectedFacts {
            declarations: selected_declarations,
            fields: selected_fields,
            equalities: selected_equalities,
        })
    }

    /// Project explicitly selected model and equality facts under caller-owned exact bounds.
    ///
    /// Validation refusals retain their `SelectedFactsErrorCode`; an execution
    /// stop is returned with code `Stopped` and the original kernel stop in
    /// `SelectedFactsError::stop`.
    pub fn project_selected_facts_bounded(
        &self,
        ids: SelectedFactIds<'_>,
        rows: SelectedFactRows<'_>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<SelectedFacts, SelectedFactsError> {
        bounds.poll().map_err(SelectedFactsError::stopped)?;
        let cx = FactWalk {
            native: None,
            bounds: bounds.clone(),
            owner: storage.clone(),
        };
        self.project_selected_facts_with_walk(ids, rows, cx)
    }

    fn selected_fact_declaration<'i, 'r>(
        &self,
        id: &'i CheckedNodeId,
        rows: &SelectedFactRows<'r>,
        cx: &mut FactWalk<'_>,
        joined: &mut LeasedVec<(&'i CheckedNodeId, &'r SelectedExactDeclarationRow)>,
    ) -> Result<&'r SelectedExactDeclarationRow, SelectedFactsError> {
        cx.charge(id)?;
        let insert_at = match joined.binary_search_by(|(key, _)| (*key).cmp(id)) {
            Ok(index) => return Ok(joined[index].1),
            Err(index) => index,
        };
        if self.node(id).is_none() {
            return Err(SelectedFactsError::new(
                if id.package.as_ref() == self.name() {
                    SelectedFactsErrorCode::UnknownNode
                } else {
                    SelectedFactsErrorCode::ForeignNode
                },
                id,
                cx,
            ));
        }
        if !matches!(
            self.node_kind(id),
            Some(CheckedNodeKind::Model(
                ModelForm::RecordValueType | ModelForm::ObjectType
            ))
        ) {
            return Err(SelectedFactsError::new(
                SelectedFactsErrorCode::UnsupportedForm,
                id,
                cx,
            ));
        }
        let expected = self
            .models
            .selected_declaration(id)
            .map(|(document, original, _)| (document, original));
        let row = find_declaration_row(rows.declarations, id, expected, cx)?;
        cx.text(id, &row.selected_document)?;
        cx.text(id, &row.original_identity)?;
        cx.charge(id)?;
        let (owned, storage) =
            copy_declaration_row(row, &cx.owner).map_err(SelectedFactsError::stopped)?;
        let admitted = if let Some(native) = cx.native.as_deref_mut() {
            SelectedExactIdentities::admit_stage_rows(self, [(owned, Some(storage))], [], native)
                .map_err(ExactReadFailure::Budget)
        } else {
            SelectedExactIdentities::from_stage_rows_bounded(
                self,
                [owned],
                [],
                &cx.bounds,
                &cx.owner,
            )
            .map_err(ExactReadFailure::Bounded)
        };
        match admitted {
            Ok(_) => {}
            Err(ExactReadFailure::Budget(error)) => return Err(exact_error(error, cx, id)),
            Err(ExactReadFailure::Bounded(error)) => {
                return Err(exact_bounded_error(error, cx, id));
            }
        }
        joined
            .insert(insert_at, (id, row))
            .map_err(SelectedFactsError::stopped)?;
        Ok(row)
    }
}

#[cfg(test)]
mod bounded_tests {
    use super::*;
    use filament_exact::{CancelCause, Stop};

    fn fixture_package() -> CheckedPackageV2 {
        super::super::relationship_end::tests::admitted().0
    }

    #[test]
    fn bounded_selected_facts_keeps_refusal_distinct_from_stop() {
        let package = fixture_package();
        let ids = [serde_json::from_value(serde_json::json!({
            "package": package.name(), "path": ["unselected"], "ordinal": 0
        })).unwrap()];
        let bounds = crate::exact_fixture::bounds();
        let storage = crate::exact_fixture::storage();
        let refusal = package.project_selected_facts_bounded(
            SelectedFactIds { declarations: &ids, fields: &[], equalities: &[] },
            SelectedFactRows {
                declarations: &[], fields: &[], source_units: &[],
                equality_applications: &[], equality_facts: &[],
            },
            &bounds,
            &storage,
        )
            .expect_err("unknown selected node must remain a validation refusal");
        assert_eq!(refusal.code, SelectedFactsErrorCode::UnknownNode);
        assert!(refusal.stop.is_none());

        let bounds = crate::exact_fixture::bounds();
        bounds.cancel().cancel(CancelCause::Requested);
        let stopped = package.project_selected_facts_bounded(
            SelectedFactIds { declarations: &ids, fields: &[], equalities: &[] },
            SelectedFactRows {
                declarations: &[], fields: &[], source_units: &[],
                equality_applications: &[], equality_facts: &[],
            },
            &bounds,
            &storage,
        )
            .expect_err("pre-cancelled execution must stop");
        assert_eq!(stopped.code, SelectedFactsErrorCode::Stopped);
        assert!(matches!(stopped.stop, Some(Stop::Cancelled { cause: CancelCause::Requested })));
    }
}

fn find_declaration_row<'r>(
    rows: &'r [SelectedExactDeclarationRow],
    id: &CheckedNodeId,
    expected: Option<(&str, &str)>,
    cx: &mut FactWalk<'_>,
) -> Result<&'r SelectedExactDeclarationRow, SelectedFactsError> {
    let mut selected = None;
    let mut stale = None;
    for row in rows {
        cx.charge(&row.structural_node)?;
        if &row.structural_node == id {
            if selected.is_some() || stale.is_some() {
                charge_material(cx, &row.structural_node, row)?;
                return Err(SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &row.structural_node,
                    cx,
                ));
            }
            charge_material(cx, &row.structural_node, row)?;
            selected = Some(row);
        } else if expected.is_some_and(|(document, original)| {
            row.selected_document.as_ref() == document && row.original_identity.as_ref() == original
        }) {
            if stale.is_some() || selected.is_some() {
                charge_material(cx, &row.structural_node, row)?;
                return Err(SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &row.structural_node,
                    cx,
                ));
            }
            charge_material(cx, &row.structural_node, row)?;
            stale = Some(row);
        }
    }
    selected
        .or(stale)
        .ok_or_else(|| SelectedFactsError::new(SelectedFactsErrorCode::MissingRow, id, cx))
}

fn find_field_row<'r>(
    rows: &'r [SelectedExactFieldRow],
    id: &SelectedFactFieldId,
    declaration: &SelectedExactDeclarationRow,
    cx: &mut FactWalk<'_>,
) -> Result<&'r SelectedExactFieldRow, SelectedFactsError> {
    let mut selected = None;
    let mut stale = None;
    for row in rows {
        cx.charge(&row.record_node)?;
        if row.record_node == id.record && row.field_original_identity == id.original_identity {
            if selected.is_some() || stale.is_some() {
                charge_material(cx, &row.record_node, row)?;
                let mut error = SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &row.record_node,
                    cx,
                );
                error = cx.field_error(error, &id.original_identity);
                return Err(error);
            }
            charge_material(cx, &row.record_node, row)?;
            selected = Some(row);
        } else if row.selected_document == declaration.selected_document
            && row.record_original_identity == declaration.original_identity
            && row.field_original_identity == id.original_identity
        {
            if stale.is_some() || selected.is_some() {
                charge_material(cx, &row.record_node, row)?;
                let mut error = SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &row.record_node,
                    cx,
                );
                error = cx.field_error(error, &id.original_identity);
                return Err(error);
            }
            charge_material(cx, &row.record_node, row)?;
            stale = Some(row);
        }
    }
    selected.or(stale).ok_or_else(|| {
        let mut error = SelectedFactsError::new(SelectedFactsErrorCode::MissingRow, &id.record, cx);
        error = cx.field_error(error, &id.original_identity);
        error
    })
}

fn find_equality_row<'r>(
    rows: &'r [SelectedEqualityApplicationRow],
    id: &SelectedFactEqualityId,
    cx: &mut FactWalk<'_>,
) -> Result<&'r SelectedEqualityApplicationRow, SelectedFactsError> {
    let mut selected = None;
    let mut wrong_occurrence = None;
    for row in rows {
        cx.charge(&row.application)?;
        if row.application == id.application {
            if row.occurrence != id.occurrence {
                if wrong_occurrence.is_none() {
                    charge_material(cx, &row.application, row)?;
                    wrong_occurrence = Some(row);
                }
                continue;
            }
            if selected.is_some() {
                charge_material(cx, &row.application, row)?;
                let mut error = SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &id.application,
                    cx,
                );
                error.occurrence = Some(id.occurrence.clone());
                return Err(error);
            }
            charge_material(cx, &row.application, row)?;
            selected = Some(row);
        }
    }
    selected.or(wrong_occurrence).ok_or_else(|| {
        let mut error =
            SelectedFactsError::new(SelectedFactsErrorCode::MissingRow, &id.application, cx);
        error.occurrence = Some(id.occurrence.clone());
        error
    })
}
