// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Bounded reads of explicitly selected model and equality facts (FR-357-AC-5..8).

use super::equality_projection::{cursor_work, denied_counter, grant_read_work};
use super::exact_projection::project_record_field_type;
use super::model_members::MemberType;
use super::{
    AdmittedEqualityReadError, CheckedNodeId, CheckedNodeKind, CheckedOccurrence, CheckedPackageV2,
    EqualityFactWitness, ExactTypeProjectionError, ExactTypeProjectionErrorCode, ModelForm,
    NativeJoinBudget, SelectedEqualityApplicationRow, SelectedEqualityFactRow,
    SelectedExactDeclarationRow, SelectedExactFieldRow, SelectedExactIdentities,
    SelectedSourceUnitRow,
};
use filament_exact::{
    accounting_v2::{Counter, Cursor},
    Presence, ValueType,
};
use filament_semantic_value::accounting::GrantStop;
use filament_semantic_value::declaration::AdmittedEqualityDecision;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};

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
#[derive(Clone, Debug, Eq, PartialEq)]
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
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedFactEquality {
    /// Full final application node and occurrence.
    pub id: SelectedFactEqualityId,
    /// FR-353's complete admitted decision.
    pub decision: AdmittedEqualityDecision,
}

/// Complete facts for only the explicit selection; no monitor closure is certified.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedFacts {
    /// Selected declaration identities in first-selection order.
    pub declarations: Vec<SelectedExactDeclarationRow>,
    /// Selected fields in first-selection order, with admitted producer order retained.
    pub fields: Vec<SelectedFactField>,
    /// Selected equality decisions in first-selection order.
    pub equalities: Vec<SelectedFactEquality>,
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
    /// A caller accounting request stopped before a visit was admitted.
    Accounting,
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
            Self::Accounting => "accounting",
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
            Self::Accounting,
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
    pub at: Box<CheckedNodeId>,
    /// Selected occurrence, when the failing request is equality.
    pub occurrence: Option<CheckedOccurrence>,
    /// Original field identity, when the failing request is a field.
    pub field: Option<Box<str>>,
    /// Charged work before refusal.
    pub work: u64,
    /// First refused charge, zero for a semantic refusal.
    pub attempted_work: u64,
    /// The original ordered Cursor refusal, where a selected visit stopped.
    pub accounting: Option<Box<GrantStop>>,
    /// Native Exact refusal, when one occurred.
    pub exact: Option<Box<ExactTypeProjectionError>>,
    /// Exact type or identity code returned by the selected field type helper.
    pub exact_code: Option<ExactTypeProjectionErrorCode>,
    /// Native FR-353 refusal, when one occurred.
    pub equality: Option<Box<AdmittedEqualityReadError>>,
}

impl SelectedFactsError {
    fn new(code: SelectedFactsErrorCode, at: &CheckedNodeId, work: u64) -> Self {
        Self {
            code,
            at: Box::new(at.clone()),
            occurrence: None,
            field: None,
            work,
            attempted_work: 0,
            accounting: None,
            exact: None,
            exact_code: None,
            equality: None,
        }
    }
}

fn accounting_code(cause: &GrantStop) -> SelectedFactsErrorCode {
    if denied_counter(cause).is_some_and(|denied| denied.counter == Counter::Work) {
        SelectedFactsErrorCode::ExhaustedWork
    } else {
        SelectedFactsErrorCode::Accounting
    }
}

struct SelectedRead<'a, 'account> {
    cursor: &'a mut Cursor<'account>,
    start: u64,
}

impl SelectedRead<'_, '_> {
    fn used(&self) -> u64 {
        cursor_work(self.cursor) - self.start
    }

    fn charge(&mut self, at: &CheckedNodeId, amount: u64) -> Result<(), SelectedFactsError> {
        grant_read_work(self.cursor, amount).map_err(|cause| {
            let code = accounting_code(&cause);
            let mut error = SelectedFactsError::new(code, at, self.used());
            error.attempted_work = amount;
            error.accounting = Some(cause);
            error
        })
    }

    fn text(&mut self, at: &CheckedNodeId, value: &str) -> Result<(), SelectedFactsError> {
        self.charge(at, u64::try_from(value.len()).unwrap_or(u64::MAX))
    }
}

struct ChargedDebug<'a, 'read, 'account> {
    read: &'a mut SelectedRead<'read, 'account>,
    at: &'a CheckedNodeId,
    denied: Option<SelectedFactsError>,
}

impl fmt::Write for ChargedDebug<'_, '_, '_> {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        match self.read.text(self.at, value) {
            Ok(()) => Ok(()),
            Err(error) => {
                self.denied = Some(error);
                Err(fmt::Error)
            }
        }
    }
}

fn charge_material(
    read: &mut SelectedRead<'_, '_>,
    at: &CheckedNodeId,
    value: &impl fmt::Debug,
) -> Result<(), SelectedFactsError> {
    read.charge(at, 1)?;
    let mut writer = ChargedDebug {
        read,
        at,
        denied: None,
    };
    if write!(&mut writer, "{value:?}").is_err() {
        return Err(writer.denied.unwrap_or_else(|| {
            SelectedFactsError::new(
                SelectedFactsErrorCode::ExhaustedWork,
                at,
                writer.read.used(),
            )
        }));
    }
    Ok(())
}

fn exact_error(
    error: ExactTypeProjectionError,
    prior: u64,
    fallback: &CheckedNodeId,
) -> SelectedFactsError {
    SelectedFactsError {
        code: match error.accounting.as_ref() {
            Some(cause) => accounting_code(cause),
            None => SelectedFactsErrorCode::Exact,
        },
        at: error
            .at
            .clone()
            .or_else(|| error.requested.clone())
            .unwrap_or_else(|| Box::new(fallback.clone())),
        occurrence: None,
        field: None,
        work: prior,
        attempted_work: error
            .accounting
            .as_deref()
            .and_then(denied_counter)
            .filter(|denied| denied.counter == Counter::Work)
            .map_or(0, |denied| denied.next),
        accounting: error.accounting.clone(),
        exact: Some(Box::new(error)),
        exact_code: None,
        equality: None,
    }
}

fn equality_error(
    error: AdmittedEqualityReadError,
    fallback: &CheckedNodeId,
    occurrence: &CheckedOccurrence,
    used: u64,
) -> SelectedFactsError {
    SelectedFactsError {
        code: match error.accounting.as_ref() {
            Some(cause) => accounting_code(cause),
            None => SelectedFactsErrorCode::Equality,
        },
        at: error
            .at
            .clone()
            .unwrap_or_else(|| Box::new(fallback.clone())),
        occurrence: Some(occurrence.clone()),
        field: None,
        work: used,
        attempted_work: error.attempted_work,
        accounting: error.accounting.clone(),
        exact: None,
        exact_code: None,
        equality: Some(Box::new(error)),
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
        native_budget: &mut NativeJoinBudget,
        cursor: &mut Cursor<'_>,
    ) -> Result<SelectedFacts, SelectedFactsError> {
        let start = cursor_work(cursor);
        let mut read = SelectedRead { cursor, start };
        let mut selected_declarations = Vec::new();
        let mut selected_fields = Vec::new();
        let mut selected_equalities = Vec::new();
        let mut seen_declarations = BTreeSet::new();
        let mut seen_fields = BTreeSet::new();
        let mut seen_equalities = BTreeSet::new();
        let mut joined_declarations = BTreeMap::new();

        for id in ids.declarations {
            charge_material(&mut read, id, id)?;
            if !seen_declarations.insert(id) {
                continue;
            }
            self.selected_fact_declaration(
                id,
                &rows,
                &mut read,
                native_budget,
                &mut joined_declarations,
            )?;
            read.charge(id, 1)?;
            selected_declarations.push(joined_declarations[id].clone());
        }

        for id in ids.fields {
            charge_material(&mut read, &id.record, id)?;
            read.text(&id.record, &id.original_identity)?;
            if !seen_fields.insert(id) {
                continue;
            }
            self.selected_fact_declaration(
                &id.record,
                &rows,
                &mut read,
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
                            read.used(),
                        );
                        error.field = Some(id.original_identity.clone());
                        error
                    })?;
            if ambiguous.is_some() {
                return Err(SelectedFactsError::new(
                    SelectedFactsErrorCode::UnsupportedForm,
                    &id.record,
                    read.used(),
                ));
            }
            let mut selected = None;
            for (order, field) in fields.enumerate() {
                read.charge(&id.record, 1)?;
                if field.identity == id.original_identity.as_ref() {
                    selected = Some((order, field));
                    break;
                }
            }
            let (order, field) = selected.ok_or_else(|| {
                let mut error = SelectedFactsError::new(
                    SelectedFactsErrorCode::UnknownField,
                    &id.record,
                    read.used(),
                );
                error.field = Some(id.original_identity.clone());
                error
            })?;
            let expected_declaration = joined_declarations
                .get(&id.record)
                .expect("joined record identity");
            let row = find_field_row(rows.fields, id, expected_declaration, &mut read)?;
            read.charge(&id.record, 1)?;
            let declaration = joined_declarations
                .get(&id.record)
                .expect("joined record identity")
                .clone();
            let member_type = field.member_type.ok_or_else(|| {
                SelectedFactsError::new(
                    SelectedFactsErrorCode::UnsupportedForm,
                    &id.record,
                    read.used(),
                )
            })?;
            let member_type = if field.optional {
                match member_type {
                    MemberType::Option(inner) => inner.as_ref(),
                    _ => {
                        return Err(SelectedFactsError::new(
                            SelectedFactsErrorCode::UnsupportedForm,
                            &id.record,
                            read.used(),
                        ));
                    }
                }
            } else {
                member_type
            };
            charge_material(&mut read, &id.record, member_type)?;
            let mut declaration_rows = vec![declaration];
            if let MemberType::Reference(target)
            | MemberType::Record(target)
            | MemberType::Quantity(target) = member_type
            {
                read.charge(target, 1)?;
                if target != &id.record {
                    declaration_rows.push(find_declaration_row(
                        rows.declarations,
                        target,
                        None,
                        &mut read,
                    )?);
                }
            }
            for declaration_row in &declaration_rows {
                read.text(
                    &declaration_row.structural_node,
                    &declaration_row.selected_document,
                )?;
                read.text(
                    &declaration_row.structural_node,
                    &declaration_row.original_identity,
                )?;
                read.charge(&declaration_row.structural_node, 1)?;
            }
            read.text(&id.record, &row.selected_document)?;
            read.text(&id.record, &row.record_original_identity)?;
            read.text(&id.record, &row.field_original_identity)?;
            read.charge(&id.record, 1)?;
            let identities = SelectedExactIdentities::from_stage_rows(
                self,
                declaration_rows,
                [row.clone()],
                native_budget,
                read.cursor,
            )
            .map_err(|error| exact_error(error, read.used(), &id.record))?;
            read.charge(&id.record, 1)?;
            let value_type = project_record_field_type(
                self,
                &identities,
                member_type,
                &id.record,
                native_budget,
                read.cursor,
            )
            .map_err(|exact| {
                let code = exact.code;
                let mut error = exact_error(exact, read.used(), &id.record);
                error.field = Some(id.original_identity.clone());
                error.exact_code = Some(code);
                error
            })?;
            read.text(&id.record, field.name)?;
            read.charge(&id.record, 1)?;
            selected_fields.push(SelectedFactField {
                row,
                name: field.name.into(),
                order,
                presence: if field.optional {
                    Presence::Optional
                } else {
                    Presence::Required
                },
                value_type,
            });
        }

        for id in ids.equalities {
            read.charge(&id.application, 1)?;
            if !seen_equalities.insert(id) {
                continue;
            }
            charge_material(&mut read, &id.application, id)?;
            read.charge(&id.application, 1)?;
            if self.node(&id.application).is_none() {
                return Err(SelectedFactsError::new(
                    if id.application.package.as_ref() == self.name() {
                        SelectedFactsErrorCode::UnknownNode
                    } else {
                        SelectedFactsErrorCode::ForeignNode
                    },
                    &id.application,
                    read.used(),
                ));
            }
            let application_row = find_equality_row(rows.equality_applications, id, &mut read)?;
            let mut facts = Vec::new();
            for row in rows.equality_facts {
                read.charge(&row.structural_node, 1)?;
                if (row.checked_application == id.application && row.occurrence == id.occurrence)
                    || row.application == application_row.node_key
                {
                    charge_material(&mut read, &row.structural_node, row)?;
                    facts.push(row.clone());
                }
            }
            let mut units = Vec::new();
            for row in rows.source_units {
                read.charge(&row.structural_node, 1)?;
                let mut selected = false;
                for fact in &facts {
                    read.charge(&fact.structural_node, 1)?;
                    selected |= fact.structural_node == row.structural_node
                        || matches!(&fact.fact, EqualityFactWitness::Unit { unit_id, .. } if unit_id == &row.unit_id);
                }
                if selected {
                    charge_material(&mut read, &row.structural_node, row)?;
                    units.push(row.clone());
                }
            }
            let decision = self
                .admitted_equality(
                    &id.application,
                    &id.occurrence,
                    &[application_row],
                    &facts,
                    &units,
                    native_budget,
                    read.cursor,
                )
                .map_err(|error| {
                    equality_error(error, &id.application, &id.occurrence, read.used())
                })?;
            selected_equalities.push(SelectedFactEquality {
                id: id.clone(),
                decision,
            });
        }

        Ok(SelectedFacts {
            declarations: selected_declarations,
            fields: selected_fields,
            equalities: selected_equalities,
            work: read.used(),
        })
    }

    fn selected_fact_declaration(
        &self,
        id: &CheckedNodeId,
        rows: &SelectedFactRows<'_>,
        read: &mut SelectedRead<'_, '_>,
        native_budget: &mut NativeJoinBudget,
        joined: &mut BTreeMap<CheckedNodeId, SelectedExactDeclarationRow>,
    ) -> Result<(), SelectedFactsError> {
        read.charge(id, 1)?;
        if joined.contains_key(id) {
            return Ok(());
        }
        if self.node(id).is_none() {
            return Err(SelectedFactsError::new(
                if id.package.as_ref() == self.name() {
                    SelectedFactsErrorCode::UnknownNode
                } else {
                    SelectedFactsErrorCode::ForeignNode
                },
                id,
                read.used(),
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
                read.used(),
            ));
        }
        let expected = self
            .models
            .selected_declaration(id)
            .map(|(document, original, _)| (document, original));
        let row = find_declaration_row(rows.declarations, id, expected, read)?;
        read.text(id, &row.selected_document)?;
        read.text(id, &row.original_identity)?;
        read.charge(id, 1)?;
        SelectedExactIdentities::from_stage_rows(
            self,
            [row.clone()],
            [],
            native_budget,
            read.cursor,
        )
        .map_err(|error| exact_error(error, read.used(), id))?;
        joined.insert(id.clone(), row);
        Ok(())
    }
}

fn find_declaration_row(
    rows: &[SelectedExactDeclarationRow],
    id: &CheckedNodeId,
    expected: Option<(&str, &str)>,
    read: &mut SelectedRead<'_, '_>,
) -> Result<SelectedExactDeclarationRow, SelectedFactsError> {
    let mut selected = None;
    let mut stale = None;
    for row in rows {
        read.charge(&row.structural_node, 1)?;
        if &row.structural_node == id {
            if selected.is_some() || stale.is_some() {
                charge_material(read, &row.structural_node, row)?;
                return Err(SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &row.structural_node,
                    read.used(),
                ));
            }
            charge_material(read, &row.structural_node, row)?;
            selected = Some(row.clone());
        } else if expected.is_some_and(|(document, original)| {
            row.selected_document.as_ref() == document && row.original_identity.as_ref() == original
        }) {
            if stale.is_some() || selected.is_some() {
                charge_material(read, &row.structural_node, row)?;
                return Err(SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &row.structural_node,
                    read.used(),
                ));
            }
            charge_material(read, &row.structural_node, row)?;
            stale = Some(row.clone());
        }
    }
    selected
        .or(stale)
        .ok_or_else(|| SelectedFactsError::new(SelectedFactsErrorCode::MissingRow, id, read.used()))
}

fn find_field_row(
    rows: &[SelectedExactFieldRow],
    id: &SelectedFactFieldId,
    declaration: &SelectedExactDeclarationRow,
    read: &mut SelectedRead<'_, '_>,
) -> Result<SelectedExactFieldRow, SelectedFactsError> {
    let mut selected = None;
    let mut stale = None;
    for row in rows {
        read.charge(&row.record_node, 1)?;
        if row.record_node == id.record && row.field_original_identity == id.original_identity {
            if selected.is_some() || stale.is_some() {
                charge_material(read, &row.record_node, row)?;
                let mut error = SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &row.record_node,
                    read.used(),
                );
                error.field = Some(id.original_identity.clone());
                return Err(error);
            }
            charge_material(read, &row.record_node, row)?;
            selected = Some(row.clone());
        } else if row.selected_document == declaration.selected_document
            && row.record_original_identity == declaration.original_identity
            && row.field_original_identity == id.original_identity
        {
            if stale.is_some() || selected.is_some() {
                charge_material(read, &row.record_node, row)?;
                let mut error = SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &row.record_node,
                    read.used(),
                );
                error.field = Some(id.original_identity.clone());
                return Err(error);
            }
            charge_material(read, &row.record_node, row)?;
            stale = Some(row.clone());
        }
    }
    selected.or(stale).ok_or_else(|| {
        let mut error =
            SelectedFactsError::new(SelectedFactsErrorCode::MissingRow, &id.record, read.used());
        error.field = Some(id.original_identity.clone());
        error
    })
}

fn find_equality_row(
    rows: &[SelectedEqualityApplicationRow],
    id: &SelectedFactEqualityId,
    read: &mut SelectedRead<'_, '_>,
) -> Result<SelectedEqualityApplicationRow, SelectedFactsError> {
    let mut selected = None;
    let mut wrong_occurrence = None;
    for row in rows {
        read.charge(&row.application, 1)?;
        if row.application == id.application {
            if row.occurrence != id.occurrence {
                if wrong_occurrence.is_none() {
                    charge_material(read, &row.application, row)?;
                    wrong_occurrence = Some(row.clone());
                }
                continue;
            }
            if selected.is_some() {
                charge_material(read, &row.application, row)?;
                let mut error = SelectedFactsError::new(
                    SelectedFactsErrorCode::DuplicateRow,
                    &id.application,
                    read.used(),
                );
                error.occurrence = Some(id.occurrence.clone());
                return Err(error);
            }
            charge_material(read, &row.application, row)?;
            selected = Some(row.clone());
        }
    }
    selected.or(wrong_occurrence).ok_or_else(|| {
        let mut error = SelectedFactsError::new(
            SelectedFactsErrorCode::MissingRow,
            &id.application,
            read.used(),
        );
        error.occurrence = Some(id.occurrence.clone());
        error
    })
}
