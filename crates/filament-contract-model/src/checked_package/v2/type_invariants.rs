// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Strict admission and original-owner lending of FSpec FR-832 invariant facts.

use super::graph_storage::GraphIndex;
use super::model_fields::RetainedModels;
use super::model_members::DomainModel;
use super::stage_storage::{self, Path, Refusal, Site};
use super::structural::{reference_type_target_ref, typed_aggregate, typed_binding};
use super::traversal_budget::{self, CheckedTraversalBudget};
use super::{
    CheckedNodeId, CheckedNodeKind, CheckedNodeOwner, CheckedPackageV2, CheckedPackageWireV2,
    CheckedReferenceTraversalError, CheckedTerm, CompositeTypeForm, ModelForm, NativeJoinLocus,
    NativeJoinLocusSource, PackageReadStage, ScalarTypeForm, ValueForm, WorkMeter,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::{
    CheckedPackageRefusalCause as Cause, CheckedPackageRefusalCode as Code,
};
use ix_trace_rs::implements;
use quire_canonical::{Document, Encode, Error, Node, NodeRef, Sink, Writer};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A producer's checked type-invariant row; strict admission checks its claims.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypeInvariantFormRow {
    /// Model declaration that originally declares the clause.
    pub owner: CheckedNodeId,
    /// Original clause identity in the owner's selected document.
    pub clause: Box<str>,
    /// Checked Boolean expression root.
    pub body: CheckedNodeId,
    /// Original `self` parameter at lexical level zero.
    pub self_parameter: CheckedNodeId,
    /// Complete effective model types, in node-id order.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub applies_to: Vec<CheckedNodeId>,
}

impl Encode for TypeInvariantFormRow {
    #[implements("FR-379-AC-1")]
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        super::encode::encoded(writer, "owner", &self.owner)?;
        super::encode::member(writer, "clause", self.clause.as_ref())?;
        super::encode::encoded(writer, "body", &self.body)?;
        super::encode::encoded(writer, "self_parameter", &self.self_parameter)?;
        super::encode::elements(writer, "applies_to", &self.applies_to)?;
        writer.end_object()
    }
}

/// One invariant borrowed from the original admitted package and model document.
pub struct BorrowedTypeInvariantForm<'a> {
    /// Original admitted carrier row, including the declaring receiver and applicability.
    pub row: &'a TypeInvariantFormRow,
    /// Original selected model clause; its authored diagnostic origin is preserved.
    pub clause: NodeRef<'a>,
    /// Original admitted expression body, without a second graph or source argument.
    pub body: &'a CheckedTerm,
}

fn at() -> Path<'static> {
    Path::root().key("type_invariant_forms")
}

fn site(row: usize, path: Path<'static>) -> Site<'static> {
    Site::new(
        PackageReadStage::TypeInvariantForms,
        row,
        "type_invariant_forms",
        path,
    )
}

#[implements("FR-379-AC-4")]
fn work(
    meter: &mut WorkMeter,
    row: usize,
    path: Path<'static>,
    amount: usize,
) -> Result<(), ValidationFailure> {
    stage_storage::work(
        meter,
        &site(row, path),
        u64::try_from(amount).unwrap_or(u64::MAX),
    )
}

#[implements("FR-379-AC-3")]
fn refuse(
    meter: &mut WorkMeter,
    row: usize,
    path: Path<'static>,
    code: Code,
    cause: Option<Cause>,
) -> ValidationFailure {
    let refusal = Refusal::new(code, path);
    stage_storage::refuse(
        meter,
        &site(row, path),
        match cause {
            Some(cause) => refusal.because(cause),
            None => refusal,
        },
    )
}

#[implements("FR-379-AC-3")]
fn missing(meter: &mut WorkMeter, row: usize, path: Path<'static>) -> ValidationFailure {
    refuse(
        meter,
        row,
        path,
        Code::MissingDeclaration,
        Some(Cause::MissingName),
    )
}

#[implements("FR-379-AC-3")]
fn malformed(meter: &mut WorkMeter, row: usize, path: Path<'static>) -> ValidationFailure {
    refuse(
        meter,
        row,
        path,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
    )
}

fn text<'a>(node: NodeRef<'a>, name: &str) -> Option<&'a str> {
    match node.get(name)?.node() {
        Node::String(text) => Some(text),
        _ => None,
    }
}

fn items<'a>(node: NodeRef<'a>, name: &str) -> impl Iterator<Item = NodeRef<'a>> {
    match node.get(name).map(|node| node.node()) {
        Some(Node::Array(items)) => Some(items),
        _ => None,
    }
    .into_iter()
    .flatten()
}

/// Find a declaration in the already admitted document, funding each comparison.
#[implements("FR-379-AC-2", "FR-379-AC-4")]
fn declaration<'a, E>(
    document: &'a Document,
    original: &str,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<Option<NodeRef<'a>>, E> {
    for node in items(document.root(), "types") {
        let identity = text(node, "identity").unwrap_or("");
        charge(
            1_usize
                .saturating_add(identity.len())
                .saturating_add(original.len()),
        )?;
        if identity == original {
            return Ok(Some(node));
        }
    }
    Ok(None)
}

#[implements("FR-379-AC-2", "FR-379-AC-4")]
fn clause<'a, E>(
    owner: NodeRef<'a>,
    identity: &str,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<Option<NodeRef<'a>>, E> {
    for clause in items(owner, "clauses") {
        let held = text(clause, "clauseId").unwrap_or("");
        charge(
            1_usize
                .saturating_add(held.len())
                .saturating_add(identity.len()),
        )?;
        if held == identity {
            return Ok(Some(clause));
        }
    }
    Ok(None)
}

/// Role is determined by the original declaring type, never by a subtype.
#[implements("FR-379-AC-2", "FR-379-AC-3", "FR-379-AC-4")]
fn invariant<E>(
    owner: NodeRef<'_>,
    clause: NodeRef<'_>,
    guards: bool,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<bool, E> {
    charge(1)?;
    if text(clause, "language") != Some("quire") {
        return Ok(false);
    }
    let identity = text(clause, "clauseId").unwrap_or("");
    for transition in items(owner, "transitions").filter(|_| guards) {
        charge(1)?;
        if let Some(guard) = transition.get("guard") {
            let held = text(guard, "clauseId").unwrap_or("");
            charge(held.len().saturating_add(identity.len()))?;
            if held == identity {
                return Ok(false);
            }
        }
    }
    for operation in items(owner, "operations") {
        charge(1)?;
        for role in ["pre", "post"] {
            for contract in items(operation, role) {
                let held = match contract.node() {
                    Node::String(identity) => identity,
                    _ => "",
                };
                charge(
                    1_usize
                        .saturating_add(held.len())
                        .saturating_add(identity.len()),
                )?;
                if held == identity {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

#[implements("FR-379-AC-3")]
fn parameter_binding(term: &CheckedTerm) -> Option<(&str, &str)> {
    let [name, level] = typed_aggregate(term)? else {
        return None;
    };
    let CheckedTerm::Literal { value: name, .. } = typed_binding(name, "name")? else {
        return None;
    };
    let CheckedTerm::Literal { value: level, .. } = typed_binding(level, "level")? else {
        return None;
    };
    Some((name.as_str()?, level.as_str()?))
}

#[implements("FR-379-AC-3")]
fn eligible(kind: CheckedNodeKind) -> bool {
    matches!(
        kind,
        CheckedNodeKind::Model(
            ModelForm::RecordValueType
                | ModelForm::EventType
                | ModelForm::ObjectType
                | ModelForm::Process
                | ModelForm::StateMachine
        )
    )
}

/// The same inheritance relation as the selected model, with each original
/// identity comparison and temporary reference paid at this carrier's locus.
#[implements("FR-379-AC-2", "FR-379-AC-4")]
fn applies(
    model: &DomainModel,
    sub: &str,
    original: &str,
    meter: &mut WorkMeter,
    row: usize,
) -> Result<bool, ValidationFailure> {
    let path = at().index(row).key("applies_to");
    let count = model.object_types.len() + model.record_types.len() + model.event_types.len();
    let mut pending = stage_storage::vec(meter, &site(row, path), count)?;
    let mut seen = stage_storage::vec(meter, &site(row, path), count)?;
    work(meter, row, path, 1)?;
    pending.push(sub);
    seen.push(sub);
    while let Some(current) = pending.pop() {
        work(
            meter,
            row,
            path,
            1_usize
                .saturating_add(current.len())
                .saturating_add(original.len()),
        )?;
        if current == original {
            return Ok(true);
        }
        for (identity, declared) in model
            .object_types
            .iter()
            .chain(model.record_types.iter())
            .chain(model.event_types.iter())
        {
            work(
                meter,
                row,
                path,
                1_usize
                    .saturating_add(current.len())
                    .saturating_add(identity.len()),
            )?;
            if current != identity.as_ref() {
                continue;
            }
            for parent in &declared.supertypes {
                work(meter, row, path, 1_usize.saturating_add(parent.len()))?;
                let mut visited = false;
                for earlier in &seen {
                    work(meter, row, path, parent.len().saturating_add(earlier.len()))?;
                    if parent.as_ref() == *earlier {
                        visited = true;
                        break;
                    }
                }
                if !visited {
                    work(meter, row, path, 2)?;
                    seen.push(parent.as_ref());
                    pending.push(parent.as_ref());
                }
            }
            break;
        }
    }
    Ok(false)
}

/// Closed value constraints run with the ordinary wire checks, before joins.
#[implements("FR-379-AC-1", "FR-379-AC-3", "FR-379-AC-4")]
pub(super) fn check_shape<Body>(
    wire: &CheckedPackageWireV2<Body>,
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    let Some(rows) = wire.type_invariant_forms.as_deref() else {
        return Ok(());
    };
    for (row, value) in rows.iter().enumerate() {
        let path = at().index(row);
        work(meter, row, path, 1)?;
        if value.clause.is_empty() {
            return Err(refuse(
                meter,
                row,
                path.key("clause"),
                Code::MalformedWire,
                None,
            ));
        }
        if value.applies_to.is_empty() {
            return Err(refuse(
                meter,
                row,
                path.key("applies_to"),
                Code::MalformedWire,
                None,
            ));
        }
        for (member, id) in [
            ("owner", &value.owner),
            ("body", &value.body),
            ("self_parameter", &value.self_parameter),
        ] {
            id_work(id, &mut |n| work(meter, row, path.key(member), n))?;
            let valid = super::node_id_is_valid(
                id,
                meter.budget_mut().expect("strict read owns its budget"),
                super::read_charge::Site::new(
                    PackageReadStage::WireChecks,
                    row,
                    "type_invariant_forms",
                ),
            )?;
            if !valid {
                return Err(refuse(
                    meter,
                    row,
                    path.key(member),
                    Code::MalformedWire,
                    None,
                ));
            }
        }
        for (position, id) in value.applies_to.iter().enumerate() {
            id_work(id, &mut |n| {
                work(meter, row, path.key("applies_to").index(position), n)
            })?;
            let valid = super::node_id_is_valid(
                id,
                meter.budget_mut().expect("strict read owns its budget"),
                super::read_charge::Site::new(
                    PackageReadStage::WireChecks,
                    row,
                    "type_invariant_forms",
                ),
            )?;
            if !valid {
                return Err(refuse(
                    meter,
                    row,
                    path.key("applies_to").index(position),
                    Code::MalformedWire,
                    None,
                ));
            }
            for earlier in &value.applies_to[..position] {
                id_work(earlier, &mut |n| {
                    work(meter, row, path.key("applies_to"), n)
                })?;
                if earlier == id {
                    return Err(refuse(
                        meter,
                        row,
                        path.key("applies_to"),
                        Code::MalformedWire,
                        None,
                    ));
                }
            }
        }
    }
    Ok(())
}

#[implements("FR-379-AC-2")]
fn model_owner<'a, Body, E>(
    wire: &'a CheckedPackageWireV2<Body>,
    position: usize,
    models: &'a RetainedModels,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<Option<(usize, &'a DomainModel, &'a str)>, E> {
    let Some(CheckedNodeOwner::Model { identity, node }) =
        wire.semantic_graph.nodes[position].owner.as_ref()
    else {
        return Ok(None);
    };
    for (selection, model) in models.selected_models().iter().enumerate() {
        charge(
            1_usize
                .saturating_add(identity.len())
                .saturating_add(model.identity.len()),
        )?;
        if identity.as_ref() == model.identity.as_ref() {
            return Ok(Some((selection, model, node)));
        }
    }
    Ok(None)
}

/// Pay for all variable identity data before comparing a node key.
#[implements("FR-379-AC-4")]
fn id_work<E>(
    id: &CheckedNodeId,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<(), E> {
    use super::CheckedNodePathSegment;
    charge(1_usize.saturating_add(id.package.len()))?;
    for part in &id.path {
        charge(1)?;
        match part {
            CheckedNodePathSegment::Name(name) => charge(name.len())?,
            CheckedNodePathSegment::Dependency { package, .. } => charge(package.len())?,
            CheckedNodePathSegment::Node(_) => {
                unreachable!("strict V2 wire keys have only flat path segments")
            }
            CheckedNodePathSegment::Operand(_) | CheckedNodePathSegment::Index(_) => {}
        }
    }
    Ok(())
}

/// A graph lookup that never creates another index or compares unpaid key bytes.
#[implements("FR-379-AC-4")]
fn position<E>(
    index: &GraphIndex<'_>,
    id: &CheckedNodeId,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<Option<usize>, E> {
    index.find_using(id, |_, left, right| {
        id_work(left, charge)?;
        id_work(right, charge)?;
        Ok(left.cmp(right))
    })
}

/// Ordinary lexical validation owns local binders. The free level-zero
/// receiver of this body must be the one this carrier declares.
#[implements("FR-379-AC-3", "FR-379-AC-4")]
#[allow(clippy::too_many_arguments)] // Original graph views and the same caller meter.
fn receiver_binding<Body>(
    wire: &CheckedPackageWireV2<Body>,
    index: &GraphIndex<'_>,
    kinds: &[CheckedNodeKind],
    terms: &[CheckedTerm],
    form: &TypeInvariantFormRow,
    root: usize,
    meter: &mut WorkMeter,
    row: usize,
) -> Result<(), ValidationFailure> {
    let path = at().index(row).key("self_parameter");
    let count = wire.semantic_graph.nodes.len();
    let mut pending = stage_storage::vec(meter, &site(row, path), count)?;
    let mut seen: Vec<u8> = stage_storage::vec(meter, &site(row, path), count)?;
    seen.resize(count, 0);
    pending.push(root);
    seen[root] = 1;
    while let Some(current) = pending.pop() {
        work(meter, row, path, 1)?;
        let node = &wire.semantic_graph.nodes[current];
        if kinds[current] == CheckedNodeKind::Value(ValueForm::Parameter) {
            if let Some((_, "0")) = parameter_binding(&terms[current]) {
                id_work(&node.node_id, &mut |n| work(meter, row, path, n))?;
                id_work(&form.self_parameter, &mut |n| work(meter, row, path, n))?;
                if node.node_id != form.self_parameter {
                    return Err(malformed(meter, row, path));
                }
            }
        }
        for dependency in &node.dependencies {
            let Some(next) = position(index, dependency, &mut |n| work(meter, row, path, n))?
            else {
                continue;
            };
            work(meter, row, path, 1)?;
            if seen[next] == 0
                && matches!(
                    kinds[next],
                    CheckedNodeKind::Value(_) | CheckedNodeKind::Expression(_)
                )
            {
                work(meter, row, path, 1)?;
                seen[next] = 1;
                pending.push(next);
            }
        }
    }
    Ok(())
}

#[implements("FR-379-AC-1", "FR-379-AC-2", "FR-379-AC-3", "FR-379-AC-4")]
pub(super) fn validate<Body>(
    wire: &CheckedPackageWireV2<Body>,
    graph_index: &GraphIndex<'_>,
    kinds: &[CheckedNodeKind],
    terms: &[CheckedTerm],
    models: &RetainedModels,
    documents: &[Arc<Document>],
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    let Some(rows) = wire.type_invariant_forms.as_deref() else {
        return Ok(());
    };
    let mut previous: Option<(&str, &str)> = None;
    for (index, row) in rows.iter().enumerate() {
        let row_at = at().index(index);
        work(meter, index, row_at, 1)?;
        let owner_pos = position(graph_index, &row.owner, &mut |n| {
            work(meter, index, row_at.key("owner"), n)
        })?
        .ok_or_else(|| missing(meter, index, row_at.key("owner")))?;
        if !eligible(kinds[owner_pos]) {
            return Err(malformed(meter, index, row_at.key("owner")));
        }
        let (selection, model, original) = model_owner(wire, owner_pos, models, &mut |n| {
            work(meter, index, row_at.key("owner"), n)
        })?
        .ok_or_else(|| malformed(meter, index, row_at.key("owner")))?;
        let document = documents
            .get(selection)
            .ok_or_else(|| missing(meter, index, row_at.key("owner")))?;
        let declared = declaration(document, original, &mut |n| {
            work(meter, index, row_at.key("owner"), n)
        })?
        .ok_or_else(|| missing(meter, index, row_at.key("owner")))?;
        let authored = clause(declared, &row.clause, &mut |n| {
            work(meter, index, row_at.key("clause"), n)
        })?
        .ok_or_else(|| missing(meter, index, row_at.key("clause")))?;
        if !invariant(
            declared,
            authored,
            kinds[owner_pos] == CheckedNodeKind::Model(ModelForm::StateMachine),
            &mut |n| work(meter, index, row_at.key("clause"), n),
        )? {
            return Err(malformed(meter, index, row_at.key("clause")));
        }
        let key = (model.identity.as_ref(), row.clause.as_ref());
        if let Some(earlier) = previous {
            work(
                meter,
                index,
                row_at,
                earlier
                    .0
                    .len()
                    .saturating_add(earlier.1.len())
                    .saturating_add(key.0.len())
                    .saturating_add(key.1.len()),
            )?;
            if earlier >= key {
                return Err(refuse(
                    meter,
                    index,
                    row_at,
                    Code::InvalidSemanticGraph,
                    None,
                ));
            }
        }
        previous = Some(key);
        let parameter_pos = position(graph_index, &row.self_parameter, &mut |n| {
            work(meter, index, row_at.key("self_parameter"), n)
        })?
        .ok_or_else(|| missing(meter, index, row_at.key("self_parameter")))?;
        let parameter = &wire.semantic_graph.nodes[parameter_pos];
        let receiver_pos = position(graph_index, &parameter.semantic_type, &mut |n| {
            work(meter, index, row_at.key("self_parameter"), n)
        })?;
        // The ordinary graph pass has already checked the literal types and shape.
        let binding = parameter_binding(&terms[parameter_pos]);
        if let Some((name, level)) = binding {
            work(
                meter,
                index,
                row_at.key("self_parameter"),
                name.len().saturating_add(level.len()),
            )?;
        }
        id_work(&parameter.semantic_type, &mut |n| {
            work(meter, index, row_at.key("self_parameter"), n)
        })?;
        id_work(&row.owner, &mut |n| {
            work(meter, index, row_at.key("self_parameter"), n)
        })?;
        let receiver_matches = if matches!(
            kinds[owner_pos],
            CheckedNodeKind::Model(ModelForm::RecordValueType | ModelForm::EventType)
        ) {
            parameter.semantic_type == row.owner
        } else {
            receiver_pos
                .filter(|&p| {
                    kinds[p] == CheckedNodeKind::CompositeType(CompositeTypeForm::Reference)
                })
                .and_then(|p| terms.get(p))
                .and_then(reference_type_target_ref)
                == Some(&row.owner)
        };
        if kinds.get(parameter_pos) != Some(&CheckedNodeKind::Value(ValueForm::Parameter))
            || binding != Some(("self", "0"))
            || !receiver_matches
        {
            return Err(malformed(meter, index, row_at.key("self_parameter")));
        }
        let body_pos = position(graph_index, &row.body, &mut |n| {
            work(meter, index, row_at.key("body"), n)
        })?
        .ok_or_else(|| missing(meter, index, row_at.key("body")))?;
        receiver_binding(wire, graph_index, kinds, terms, row, body_pos, meter, index)?;
        let body_type = position(
            graph_index,
            &wire.semantic_graph.nodes[body_pos].semantic_type,
            &mut |n| work(meter, index, row_at.key("body"), n),
        )?;
        if !matches!(
            kinds.get(body_pos),
            Some(CheckedNodeKind::Value(_) | CheckedNodeKind::Expression(_))
        ) || body_type.and_then(|p| kinds.get(p))
            != Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean))
        {
            return Err(refuse(
                meter,
                index,
                row_at.key("body"),
                Code::IllTyped,
                Some(Cause::OperatorIneligible),
            ));
        }
        for applicable in &row.applies_to {
            if position(graph_index, applicable, &mut |n| {
                work(meter, index, row_at.key("applies_to"), n)
            })?
            .is_none()
            {
                return Err(missing(meter, index, row_at.key("applies_to")));
            }
        }
        let mut expected: Vec<&CheckedNodeId> = stage_storage::vec(
            meter,
            &site(index, row_at.key("applies_to")),
            wire.semantic_graph.nodes.len(),
        )?;
        for (target_pos, target) in wire.semantic_graph.nodes.iter().enumerate() {
            work(meter, index, row_at.key("applies_to"), 1)?;
            if !eligible(kinds[target_pos]) {
                continue;
            }
            let Some((target_selection, _, target_original)) =
                model_owner(wire, target_pos, models, &mut |n| {
                    work(meter, index, row_at.key("applies_to"), n)
                })?
            else {
                continue;
            };
            if target_selection != selection {
                continue;
            }
            if applies(model, target_original, original, meter, index)? {
                id_work(&target.node_id, &mut |n| {
                    work(meter, index, row_at.key("applies_to"), n)
                })?;
                let mut insert = expected.len();
                for (p, held) in expected.iter().enumerate() {
                    id_work(held, &mut |n| {
                        work(meter, index, row_at.key("applies_to"), n)
                    })?;
                    id_work(&target.node_id, &mut |n| {
                        work(meter, index, row_at.key("applies_to"), n)
                    })?;
                    if *held >= &target.node_id {
                        insert = p;
                        break;
                    }
                }
                expected.insert(insert, &target.node_id);
            }
        }
        for id in &row.applies_to {
            id_work(id, &mut |n| work(meter, index, row_at.key("applies_to"), n))?;
        }
        if row.applies_to.is_empty() || row.applies_to.iter().ne(expected.into_iter()) {
            return Err(malformed(meter, index, row_at.key("applies_to")));
        }
    }
    // Every selected document is checked, including a declaration with no graph row.
    for (selection, document) in documents.iter().enumerate() {
        let model = &models.selected_models()[selection];
        for owner in items(document.root(), "types") {
            work(meter, 0, at(), 1)?;
            let original = text(owner, "identity").unwrap_or("");
            let mut eligible_type = false;
            for (identity, fields) in model
                .object_types
                .iter()
                .chain(model.record_types.iter())
                .chain(model.event_types.iter())
            {
                work(
                    meter,
                    0,
                    at(),
                    1_usize
                        .saturating_add(identity.len())
                        .saturating_add(original.len()),
                )?;
                if identity.as_ref() == original {
                    eligible_type = !fields.interface;
                    break;
                }
            }
            if !eligible_type {
                continue;
            }
            let mut guards = false;
            for machine in model.state_machines.iter() {
                work(
                    meter,
                    0,
                    at(),
                    1_usize
                        .saturating_add(machine.len())
                        .saturating_add(original.len()),
                )?;
                if machine.as_ref() == original {
                    guards = true;
                    break;
                }
            }
            for authored in items(owner, "clauses") {
                if !invariant(owner, authored, guards, &mut |n| work(meter, 0, at(), n))? {
                    continue;
                }
                let identity = text(authored, "clauseId").unwrap_or("");
                let mut found = false;
                for row in rows {
                    work(
                        meter,
                        0,
                        at(),
                        identity.len().saturating_add(row.clause.len()),
                    )?;
                    if row.clause.as_ref() != identity {
                        continue;
                    }
                    let position =
                        position(graph_index, &row.owner, &mut |n| work(meter, 0, at(), n))?
                            .expect("validated row owner");
                    if let Some((selection, _, node)) =
                        model_owner(wire, position, models, &mut |n| work(meter, 0, at(), n))?
                    {
                        work(meter, 0, at(), node.len().saturating_add(original.len()))?;
                        if std::ptr::eq(documents[selection].as_ref(), document.as_ref())
                            && node == original
                        {
                            found = true;
                            break;
                        }
                    }
                }
                if !found {
                    return Err(refuse(meter, 0, at(), Code::InvalidSemanticGraph, None));
                }
            }
        }
    }
    Ok(())
}

impl CheckedPackageV2 {
    /// Borrow the complete admitted table under the caller's original funding
    /// and cancellation. `None` is unavailable; `Some([])` is complete empty.
    /// The returned rows, clauses and bodies all belong to this package.
    #[implements("FR-379-AC-2", "FR-379-AC-4")]
    pub fn type_invariant_forms_with_budget<B: CheckedTraversalBudget + ?Sized>(
        &self,
        budget: &mut B,
    ) -> Result<Option<Vec<BorrowedTypeInvariantForm<'_>>>, CheckedReferenceTraversalError<B::Error>>
    {
        let locus = NativeJoinLocus {
            source: NativeJoinLocusSource::Package,
            form: "type_invariant_forms",
        };
        traversal_budget::work(budget, 1, locus).map_err(CheckedReferenceTraversalError::Budget)?;
        let Some(rows) = self.wire.type_invariant_forms.as_deref() else {
            return Ok(None);
        };
        let bytes = rows
            .len()
            .checked_mul(std::mem::size_of::<BorrowedTypeInvariantForm<'_>>())
            .ok_or(CheckedReferenceTraversalError::Allocation {
                requested: usize::MAX,
            })?;
        traversal_budget::own(
            budget,
            (rows.len() as u128).saturating_mul(3),
            bytes as u128,
            locus,
        )
        .map_err(CheckedReferenceTraversalError::Budget)?;
        traversal_budget::reserve(budget, bytes, locus)
            .map_err(CheckedReferenceTraversalError::Budget)?;
        let mut borrowed = Vec::new();
        borrowed
            .try_reserve_exact(rows.len())
            .map_err(|_| CheckedReferenceTraversalError::Allocation { requested: bytes })?;
        for (index, row) in rows.iter().enumerate() {
            let locus = NativeJoinLocus {
                source: NativeJoinLocusSource::PackageRead(
                    PackageReadStage::TypeInvariantForms,
                    index,
                ),
                form: "type_invariant_forms",
            };
            let mut charge = |n: usize| {
                traversal_budget::work(budget, n as u128, locus)
                    .map_err(CheckedReferenceTraversalError::Budget)
            };
            charge(1)?;
            let owner_pos = self
                .node_index
                .find_using(|p| {
                    id_work(&self.wire.semantic_graph.nodes[p].node_id, &mut charge)?;
                    id_work(&row.owner, &mut charge)?;
                    Ok(self.wire.semantic_graph.nodes[p].node_id.cmp(&row.owner))
                })?
                .expect("admitted invariant owner");
            let (selection, _, original) =
                model_owner(&self.wire, owner_pos, &self.models, &mut charge)?
                    .expect("admitted model owner");
            let declared = declaration(&self.selected_documents[selection], original, &mut charge)?
                .expect("admitted model declaration");
            let clause =
                clause(declared, &row.clause, &mut charge)?.expect("admitted invariant clause");
            let body = self
                .node_index
                .find_using(|p| {
                    id_work(&self.wire.semantic_graph.nodes[p].node_id, &mut charge)?;
                    id_work(&row.body, &mut charge)?;
                    Ok(self.wire.semantic_graph.nodes[p].node_id.cmp(&row.body))
                })?
                .and_then(|p| self.term_at(p))
                .expect("admitted invariant body");
            for id in [&row.owner, &row.body, &row.self_parameter]
                .into_iter()
                .chain(row.applies_to.iter())
            {
                id_work(id, &mut charge)?;
            }
            charge(row.clause.len())?;
            borrowed.push(BorrowedTypeInvariantForm { row, clause, body });
        }
        Ok(Some(borrowed))
    }
}
