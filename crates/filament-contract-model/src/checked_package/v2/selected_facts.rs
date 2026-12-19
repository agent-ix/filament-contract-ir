// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Bounded reads of explicitly selected model and equality facts (FR-357-AC-5..8).

use super::exact_projection::project_record_field_type;
use super::equality_projection::EqualityRows;
use super::model_members::MemberType;
use super::native_join_storage::{copy_declaration_row, copy_field_row, copy_node, copy_text, LeasedVec};
use super::{
    AdmittedEqualityReadError, CheckedNodeId, CheckedNodeKind, CheckedOccurrence, CheckedPackageV2,
    EqualityFactWitness, ExactTypeProjectionError, ExactTypeProjectionErrorCode, ModelForm,
    NativeJoinBudget, SelectedEqualityApplicationRow, SelectedEqualityFactRow,
    SelectedExactDeclarationRow, SelectedExactFieldRow, SelectedExactIdentities,
    SelectedSourceUnitRow,
};
use filament_exact::{Bounds, Presence, Stop, StorageBox, StorageBudget, ValueType};
use filament_semantic_value::declaration::AdmittedEqualityDecision;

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
    pub decision: AdmittedEqualityDecision,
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
    /// Work charged to produce this complete view.
    pub work: u64,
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
    /// The next charged inspection exceeds the caller's allowance.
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
    /// Charged work before refusal.
    pub work: u64,
    /// First refused charge, zero for a semantic refusal.
    pub attempted_work: u64,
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
    fn new(code: SelectedFactsErrorCode, at: &CheckedNodeId, meter: &Meter) -> Self {
        let at = match super::DiagnosticNode::copy(at, &meter.bounds, &meter.owner) {
            Ok(at) => at,
            Err(stop) => return Self::stopped(stop, meter.used),
        };
        Self {
            code,
            at: Some(at),
            occurrence: None,
            field: None,
            work: meter.used,
            attempted_work: 0,
            exact: None,
            exact_code: None,
            equality: None,
            stop: None,
        }
    }

    fn stopped(stop: Stop, work: u64) -> Self {
        Self {
            code: SelectedFactsErrorCode::Stopped,
            at: None,
            occurrence: None,
            field: None,
            work,
            attempted_work: 0,
            exact: None,
            exact_code: None,
            equality: None,
            stop: Some(stop),
        }
    }
}

struct Meter {
    used: u64,
    limit: u64,
    bounds: Bounds,
    owner: StorageBudget,
}

impl Meter {
    fn charge(&mut self, at: &CheckedNodeId, amount: u64) -> Result<(), SelectedFactsError> {
        self.bounds.poll().map_err(|stop| SelectedFactsError::stopped(stop, self.used))?;
        if self
            .used
            .checked_add(amount)
            .is_none_or(|next| next > self.limit)
        {
            let mut error =
                SelectedFactsError::new(SelectedFactsErrorCode::ExhaustedWork, at, self);
            error.attempted_work = amount;
            return Err(error);
        }
        self.used += amount;
        Ok(())
    }

    fn text(&mut self, _at: &CheckedNodeId, value: &str) -> Result<(), SelectedFactsError> {
        super::native_join_storage::check_text_bytes(&self.bounds, value.len()).map_err(|stop| SelectedFactsError::stopped(stop, self.used))
    }

    fn field_error(&self, mut error: SelectedFactsError, field: &str) -> SelectedFactsError {
        if error.stop.is_none() {
            error.field = match super::DiagnosticText::copy(field, &self.bounds, &self.owner) {
                Ok(field) => Some(field),
                Err(stop) => return SelectedFactsError::stopped(stop, error.work),
            };
        }
        error
    }
}

fn charge_material(
    meter: &mut Meter,
    at: &CheckedNodeId,
    _value: &impl std::fmt::Debug,
) -> Result<(), SelectedFactsError> {
    meter.charge(at, 1)
}

fn remember<'a, T: Ord>(seen: &mut LeasedVec<&'a T>, item: &'a T, work: u64) -> Result<bool, SelectedFactsError> {
    match seen.binary_search(&item) {
        Ok(_) => Ok(false),
        Err(index) => {
            seen.insert(index, item).map_err(|stop| SelectedFactsError::stopped(stop, work))?;
            Ok(true)
        }
    }
}

fn exact_error(
    error: ExactTypeProjectionError,
    meter: &Meter,
    fallback: &CheckedNodeId,
) -> SelectedFactsError {
    if let Some(stop) = error.stop.clone() {
        return SelectedFactsError::stopped(stop, meter.used.saturating_add(error.work));
    }
    let work = meter.used.saturating_add(error.work);
    let at = match error.at.clone().or_else(|| error.requested.clone()) {
        Some(at) => at,
        None => match super::DiagnosticNode::copy(fallback, &meter.bounds, &meter.owner) {
            Ok(at) => at,
            Err(stop) => return SelectedFactsError::stopped(stop, work),
        },
    };
    let exact = match StorageBox::admitted(error, &meter.bounds, &meter.owner) {
        Ok(error) => error,
        Err(stop) => return SelectedFactsError::stopped(stop, work),
    };
    SelectedFactsError {
        code: SelectedFactsErrorCode::Exact,
        at: Some(at),
        occurrence: None,
        field: None,
        work,
        attempted_work: 0,
        exact: Some(exact),
        exact_code: None,
        equality: None,
        stop: None,
    }
}

fn equality_error(
    error: AdmittedEqualityReadError,
    fallback: &CheckedNodeId,
    occurrence: &CheckedOccurrence,
    prior: u64,
    native_before: u64,
    meter: &Meter,
) -> SelectedFactsError {
    let work = prior.saturating_add(error.consumed_work.saturating_sub(native_before));
    if let Some(stop) = error.stop.clone() {
        return SelectedFactsError::stopped(stop, work);
    }
    let at = match error.at.clone() {
        Some(at) => at,
        None => match super::DiagnosticNode::copy(fallback, &meter.bounds, &meter.owner) {
            Ok(at) => at,
            Err(stop) => return SelectedFactsError::stopped(stop, work),
        },
    };
    let attempted_work = error.attempted_work;
    let equality = match StorageBox::admitted(error, &meter.bounds, &meter.owner) {
        Ok(error) => error,
        Err(stop) => return SelectedFactsError::stopped(stop, work),
    };
    SelectedFactsError {
        code: SelectedFactsErrorCode::Equality,
        at: Some(at),
        occurrence: Some(occurrence.clone()),
        field: None,
        work,
        attempted_work,
        exact: None,
        exact_code: None,
        equality: Some(equality),
        stop: None,
    }
}

impl CheckedPackageV2 {
    /// Read complete, explicitly selected model and equality facts under one finite allowance.
    ///
    /// The caller supplies rows from one final FSL emission. Structural joins are checked here,
    /// but an opaque Exact payload cannot be authenticated from caller-created rows. The result
    /// does not prove entry reachability or a generated-source declaration closure.
    pub fn project_selected_facts(
        &self,
        ids: SelectedFactIds<'_>,
        rows: SelectedFactRows<'_>,
        work_limit: u64,
        native_budget: &mut NativeJoinBudget,
    ) -> Result<SelectedFacts, SelectedFactsError> {
        let mut meter = Meter {
            used: 0,
            limit: work_limit,
            bounds: native_budget.bounds().clone(),
            owner: native_budget.storage().clone(),
        };
        let owner = native_budget.storage().clone();
        let mut selected_declarations = LeasedVec::with_capacity(&owner, 0).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
        let mut selected_fields = LeasedVec::with_capacity(&owner, 0).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
        let mut selected_equalities = LeasedVec::with_capacity(&owner, 0).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
        let mut seen_declarations = LeasedVec::with_capacity(&owner, 0).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
        let mut seen_fields = LeasedVec::with_capacity(&owner, 0).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
        let mut seen_equalities = LeasedVec::with_capacity(&owner, 0).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
        let mut joined_declarations = LeasedVec::with_capacity(&owner, 0).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;

        for id in ids.declarations {
            charge_material(&mut meter, id, id)?;
            if !remember(&mut seen_declarations, id, meter.used)? {
                continue;
            }
            let declaration = self.selected_fact_declaration(
                id,
                &rows,
                &mut meter,
                native_budget,
                &mut joined_declarations,
            )?;
            meter.charge(id, 1)?;
            let (row, lease) = copy_declaration_row(declaration, &owner)
                .map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
            selected_declarations.push(row).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
            selected_declarations.retain_payload(lease);
        }

        for id in ids.fields {
            charge_material(&mut meter, &id.record, id)?;
            meter.text(&id.record, &id.original_identity)?;
            if !remember(&mut seen_fields, id, meter.used)? {
                continue;
            }
            let declaration = self.selected_fact_declaration(
                &id.record,
                &rows,
                &mut meter,
                native_budget,
                &mut joined_declarations,
            )?;
            let (ambiguous, fields) =
                self.models
                    .selected_record_fields(&id.record)
                    .ok_or_else(|| {
                        let mut error = SelectedFactsError::new(
                            SelectedFactsErrorCode::UnsupportedForm,
                            &id.record,
                            &meter,
                        );
                        error = meter.field_error(error, &id.original_identity);
                        error
                    })?;
            if ambiguous.is_some() {
                return Err(SelectedFactsError::new(
                    SelectedFactsErrorCode::UnsupportedForm,
                    &id.record,
                    &meter,
                ));
            }
            let mut selected = None;
            for (order, field) in fields.enumerate() {
                meter.charge(&id.record, 1)?;
                if field.identity == id.original_identity.as_ref() {
                    selected = Some((order, field));
                    break;
                }
            }
            let (order, field) = selected.ok_or_else(|| {
                let mut error = SelectedFactsError::new(
                    SelectedFactsErrorCode::UnknownField,
                    &id.record,
                    &meter,
                );
                error = meter.field_error(error, &id.original_identity);
                error
            })?;
            let row = find_field_row(rows.fields, id, declaration, &mut meter)?;
            meter.charge(&id.record, 1)?;
            let member_type = field.member_type.ok_or_else(|| {
                SelectedFactsError::new(
                    SelectedFactsErrorCode::UnsupportedForm,
                    &id.record,
                    &meter,
                )
            })?;
            let member_type = if field.optional {
                match member_type {
                    MemberType::Option(inner) => inner.as_ref(),
                    _ => {
                        return Err(SelectedFactsError::new(
                            SelectedFactsErrorCode::UnsupportedForm,
                            &id.record,
                            &meter,
                        ));
                    }
                }
            } else {
                member_type
            };
            charge_material(&mut meter, &id.record, member_type)?;
            let (declaration, declaration_lease) = copy_declaration_row(declaration, &owner).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
            let mut declaration_rows = [Some((declaration, Some(declaration_lease))), None];
            if let MemberType::Reference(target)
            | MemberType::Record(target)
            | MemberType::Quantity(target) = member_type
            {
                meter.charge(target, 1)?;
                if target != &id.record {
                    let target = find_declaration_row(
                        rows.declarations,
                        target,
                        None,
                        &mut meter,
                    )?;
                    let (target, lease) = copy_declaration_row(target, &owner).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
                    declaration_rows[1] = Some((target, Some(lease)));
                }
            }
            for (declaration_row, _) in declaration_rows.iter().flatten() {
                meter.text(
                    &declaration_row.structural_node,
                    &declaration_row.selected_document,
                )?;
                meter.text(
                    &declaration_row.structural_node,
                    &declaration_row.original_identity,
                )?;
                meter.charge(&declaration_row.structural_node, 1)?;
            }
            meter.text(&id.record, &row.selected_document)?;
            meter.text(&id.record, &row.record_original_identity)?;
            meter.text(&id.record, &row.field_original_identity)?;
            meter.charge(&id.record, 1)?;
            let (join_row, field_storage) = copy_field_row(row, &owner).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
            let identities = SelectedExactIdentities::admit_stage_rows(
                self,
                declaration_rows.into_iter().flatten(),
                [(join_row, Some(field_storage))],
                native_budget,
            )
            .map_err(|error| exact_error(error, &meter, &id.record))?;
            meter.charge(&id.record, 1)?;
            let value_type = project_record_field_type(
                self,
                &identities,
                member_type,
                &id.record,
                native_budget,
            )
            .map_err(|exact| {
                let code = exact.code;
                let mut error = exact_error(exact, &meter, &id.record);
                if error.stop.is_none() {
                    error = meter.field_error(error, &id.original_identity);
                    error.exact_code = Some(code);
                }
                error
            })?;
            meter.text(&id.record, field.name)?;
            meter.charge(&id.record, 1)?;
            let (row, row_lease) = copy_field_row(row, &owner).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
            let (name, name_lease) = copy_text(field.name, &owner).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
            selected_fields.push(SelectedFactField {
                row,
                name,
                order,
                presence: if field.optional {
                    Presence::Optional
                } else {
                    Presence::Required
                },
                value_type,
            }).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
            selected_fields.retain_payload(row_lease);
            selected_fields.retain_payload(name_lease);
        }

        for id in ids.equalities {
            meter.charge(&id.application, 1)?;
            if !remember(&mut seen_equalities, id, meter.used)? {
                continue;
            }
            charge_material(&mut meter, &id.application, id)?;
            meter.charge(&id.application, 1)?;
            if self.node(&id.application).is_none() {
                return Err(SelectedFactsError::new(
                    if id.application.package.as_ref() == self.name() {
                        SelectedFactsErrorCode::UnknownNode
                    } else {
                        SelectedFactsErrorCode::ForeignNode
                    },
                    &id.application,
                    &meter,
                ));
            }
            let application_row = find_equality_row(rows.equality_applications, id, &mut meter)?;
            let mut facts = LeasedVec::with_capacity(&owner, 0).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
            for row in rows.equality_facts {
                meter.charge(&row.structural_node, 1)?;
                if (row.checked_application == id.application && row.occurrence == id.occurrence)
                    || row.application == application_row.node_key
                {
                    charge_material(&mut meter, &row.structural_node, row)?;
                    facts.push(row).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
                }
            }
            let mut units = LeasedVec::with_capacity(&owner, 0).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
            for row in rows.source_units {
                meter.charge(&row.structural_node, 1)?;
                let mut selected = false;
                for fact in &facts {
                    meter.charge(&fact.structural_node, 1)?;
                    selected |= fact.structural_node == row.structural_node
                        || matches!(&fact.fact, EqualityFactWitness::Unit { unit_id, .. } if unit_id == &row.unit_id);
                }
                if selected {
                    charge_material(&mut meter, &row.structural_node, row)?;
                    units.push(row).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
                }
            }
            let prior = meter.used;
            let native_before = native_budget.consumed().work;
            let decision = self
                .admitted_equality_metered(
                    &id.application,
                    &id.occurrence,
                    EqualityRows::All(std::slice::from_ref(application_row)),
                    EqualityRows::Selected(&facts),
                    EqualityRows::Selected(&units),
                    native_budget,
                )
                .map_err(|error| {
                    equality_error(error, &id.application, &id.occurrence, prior, native_before, &meter)
                })?;
            meter.charge(
                &id.application,
                native_budget
                    .last_success_delta()
                    .expect("successful equality read records its charge")
                    .work,
            )?;
            let (application, lease) = copy_node(&id.application, &owner).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
            selected_equalities.push(SelectedFactEquality {
                id: SelectedFactEqualityId { application, occurrence: id.occurrence.clone() },
                decision,
            }).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
            selected_equalities.retain_payload(lease);
        }

        Ok(SelectedFacts {
            declarations: selected_declarations,
            fields: selected_fields,
            equalities: selected_equalities,
            work: meter.used,
        })
    }

    fn selected_fact_declaration<'i, 'r>(
        &self,
        id: &'i CheckedNodeId,
        rows: &SelectedFactRows<'r>,
        meter: &mut Meter,
        native_budget: &mut NativeJoinBudget,
        joined: &mut LeasedVec<(&'i CheckedNodeId, &'r SelectedExactDeclarationRow)>,
    ) -> Result<&'r SelectedExactDeclarationRow, SelectedFactsError> {
        meter.charge(id, 1)?;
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
                &meter,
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
                &meter,
            ));
        }
        let expected = self
            .models
            .selected_declaration(id)
            .map(|(document, original, _)| (document, original));
        let row = find_declaration_row(rows.declarations, id, expected, meter)?;
        meter.text(id, &row.selected_document)?;
        meter.text(id, &row.original_identity)?;
        meter.charge(id, 1)?;
        let (owned, storage) = copy_declaration_row(row, native_budget.storage()).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
        SelectedExactIdentities::admit_stage_rows(self, [(owned, Some(storage))], [], native_budget)
            .map_err(|error| exact_error(error, &meter, id))?;
        joined.insert(insert_at, (id, row)).map_err(|stop| SelectedFactsError::stopped(stop, meter.used))?;
        Ok(row)
    }
}

fn find_declaration_row<'r>(
    rows: &'r [SelectedExactDeclarationRow],
    id: &CheckedNodeId,
    expected: Option<(&str, &str)>,
    meter: &mut Meter,
) -> Result<&'r SelectedExactDeclarationRow, SelectedFactsError> {
    let mut selected = None;
    let mut stale = None;
    for row in rows {
        meter.charge(&row.structural_node, 1)?;
        if &row.structural_node == id {
            if selected.is_some() || stale.is_some() {
                charge_material(meter, &row.structural_node, row)?;
                return Err(SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &row.structural_node,
                    &meter,
                ));
            }
            charge_material(meter, &row.structural_node, row)?;
            selected = Some(row);
        } else if expected.is_some_and(|(document, original)| {
            row.selected_document.as_ref() == document && row.original_identity.as_ref() == original
        }) {
            if stale.is_some() || selected.is_some() {
                charge_material(meter, &row.structural_node, row)?;
                return Err(SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &row.structural_node,
                    &meter,
                ));
            }
            charge_material(meter, &row.structural_node, row)?;
            stale = Some(row);
        }
    }
    selected
        .or(stale)
        .ok_or_else(|| SelectedFactsError::new(SelectedFactsErrorCode::MissingRow, id, &meter))
}

fn find_field_row<'r>(
    rows: &'r [SelectedExactFieldRow],
    id: &SelectedFactFieldId,
    declaration: &SelectedExactDeclarationRow,
    meter: &mut Meter,
) -> Result<&'r SelectedExactFieldRow, SelectedFactsError> {
    let mut selected = None;
    let mut stale = None;
    for row in rows {
        meter.charge(&row.record_node, 1)?;
        if row.record_node == id.record && row.field_original_identity == id.original_identity {
            if selected.is_some() || stale.is_some() {
                charge_material(meter, &row.record_node, row)?;
                let mut error = SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &row.record_node,
                    &meter,
                );
                error = meter.field_error(error, &id.original_identity);
                return Err(error);
            }
            charge_material(meter, &row.record_node, row)?;
            selected = Some(row);
        } else if row.selected_document == declaration.selected_document
            && row.record_original_identity == declaration.original_identity
            && row.field_original_identity == id.original_identity
        {
            if stale.is_some() || selected.is_some() {
                charge_material(meter, &row.record_node, row)?;
                let mut error = SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &row.record_node,
                    &meter,
                );
                error = meter.field_error(error, &id.original_identity);
                return Err(error);
            }
            charge_material(meter, &row.record_node, row)?;
            stale = Some(row);
        }
    }
    selected.or(stale).ok_or_else(|| {
        let mut error =
            SelectedFactsError::new(SelectedFactsErrorCode::MissingRow, &id.record, &meter);
        error = meter.field_error(error, &id.original_identity);
        error
    })
}

fn find_equality_row<'r>(
    rows: &'r [SelectedEqualityApplicationRow],
    id: &SelectedFactEqualityId,
    meter: &mut Meter,
) -> Result<&'r SelectedEqualityApplicationRow, SelectedFactsError> {
    let mut selected = None;
    let mut wrong_occurrence = None;
    for row in rows {
        meter.charge(&row.application, 1)?;
        if row.application == id.application {
            if row.occurrence != id.occurrence {
                if wrong_occurrence.is_none() {
                    charge_material(meter, &row.application, row)?;
                    wrong_occurrence = Some(row);
                }
                continue;
            }
            if selected.is_some() {
                charge_material(meter, &row.application, row)?;
                let mut error = SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &id.application,
                    &meter,
                );
                error.occurrence = Some(id.occurrence.clone());
                return Err(error);
            }
            charge_material(meter, &row.application, row)?;
            selected = Some(row);
        }
    }
    selected.or(wrong_occurrence).ok_or_else(|| {
        let mut error = SelectedFactsError::new(
            SelectedFactsErrorCode::MissingRow,
            &id.application,
            &meter,
        );
        error.occurrence = Some(id.occurrence.clone());
        error
    })
}
