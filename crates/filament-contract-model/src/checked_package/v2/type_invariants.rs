// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Strict admission and original-owner lending of FSpec FR-832 invariant facts.

use super::graph_storage::GraphIndex;
use super::stage_storage::ScratchVec;
mod scope;

use super::model_fields::RetainedModels;
use super::model_members::DomainModel;
use super::operation_catalog::OperationCatalog;
use super::stage_storage::{self, Path, Refusal, Site};
use super::structural::{reference_type_target_ref, typed_aggregate, typed_binding};
use super::traversal_budget::{self, CheckedTraversalBudget};
use super::{
    CheckedNodeId, CheckedNodeKind, CheckedNodeOwner, CheckedPackageV2, CheckedPackageWireV2,
    CheckedReferenceTraversalError, CheckedTerm, CompositeTypeForm, ModelForm, NativeJoinLocus,
    NativeJoinLocusSource, PackageReadStage, ReadContext, ScalarTypeForm, ValueForm,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::{
    CheckedPackageRefusalCause as Cause, CheckedPackageRefusalCode as Code,
};
use filament_canonical::{Document, Encode, Error, Node, NodeRef, Sink, Writer};
use ix_trace_rs::implements;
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
    cx: &mut ReadContext,
    row: usize,
    path: Path<'static>,
    amount: usize,
) -> Result<(), ValidationFailure> {
    stage_storage::work(
        cx,
        &site(row, path),
        u64::try_from(amount).unwrap_or(u64::MAX),
    )
}

#[implements("FR-379-AC-3")]
fn refuse(
    cx: &mut ReadContext,
    row: usize,
    path: Path<'static>,
    code: Code,
    cause: Option<Cause>,
) -> ValidationFailure {
    let refusal = Refusal::new(code, path);
    stage_storage::refuse(
        cx,
        &site(row, path),
        match cause {
            Some(cause) => refusal.because(cause),
            None => refusal,
        },
    )
}

#[implements("FR-379-AC-3")]
fn missing(cx: &mut ReadContext, row: usize, path: Path<'static>) -> ValidationFailure {
    refuse(
        cx,
        row,
        path,
        Code::MissingDeclaration,
        Some(Cause::MissingName),
    )
}

#[implements("FR-379-AC-3")]
fn malformed(cx: &mut ReadContext, row: usize, path: Path<'static>) -> ValidationFailure {
    refuse(
        cx,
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

/// Find a declaration in the already admitted document, bounding each comparison.
#[implements("FR-379-AC-2", "FR-379-AC-4")]
fn declaration<'a, E>(
    document: &'a Document,
    original: &str,
    visit: &mut impl FnMut() -> Result<(), E>,
) -> Result<Option<NodeRef<'a>>, E> {
    for node in items(document.root(), "types") {
        let identity = text(node, "identity").unwrap_or("");
        visit()?;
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
    visit: &mut impl FnMut() -> Result<(), E>,
) -> Result<Option<NodeRef<'a>>, E> {
    for clause in items(owner, "clauses") {
        let held = text(clause, "clauseId").unwrap_or("");
        visit()?;
        if held == identity {
            return Ok(Some(clause));
        }
    }
    Ok(None)
}

/// Role is determined by the original declaring type, never by a subtype.
#[implements("FR-379-AC-2", "FR-379-AC-3", "FR-379-AC-4", "FR-379-AC-5")]
fn invariant<E>(
    owner: NodeRef<'_>,
    clause: NodeRef<'_>,
    guards: bool,
    visit: &mut impl FnMut() -> Result<(), E>,
) -> Result<bool, E> {
    visit()?;
    if text(clause, "language") != Some("filament") {
        return Ok(false);
    }
    let identity = text(clause, "clauseId").unwrap_or("");
    for transition in items(owner, "transitions").filter(|_| guards) {
        visit()?;
        if let Some(guard) = transition.get("guard") {
            let held = match guard.node() {
                Node::String(identity) => identity,
                _ => "",
            };
            visit()?;
            if held == identity {
                return Ok(false);
            }
        }
    }
    for operation in items(owner, "operations") {
        visit()?;
        for role in ["pre", "post"] {
            for contract in items(operation, role) {
                let held = match contract.node() {
                    Node::String(identity) => identity,
                    _ => "",
                };
                visit()?;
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
/// identity comparison and temporary reference reserved at this carrier's locus.
#[implements("FR-379-AC-2", "FR-379-AC-4")]
fn applies(
    model: &DomainModel,
    sub: &str,
    original: &str,
    cx: &mut ReadContext,
    row: usize,
) -> Result<bool, ValidationFailure> {
    let path = at().index(row).key("applies_to");
    let count = model.object_types.len() + model.record_types.len() + model.event_types.len();
    let mut pending = stage_storage::vec(cx, &site(row, path), count)?;
    let mut seen = stage_storage::vec(cx, &site(row, path), count)?;
    work(cx, row, path, 1)?;
    pending.push(sub);
    seen.push(sub);
    while let Some(current) = pending.pop() {
        work(cx, row, path, 1)?;
        if current == original {
            return Ok(true);
        }
        for (identity, declared) in model
            .object_types
            .iter()
            .chain(model.record_types.iter())
            .chain(model.event_types.iter())
        {
            work(cx, row, path, 1)?;
            if current != identity.as_ref() {
                continue;
            }
            for parent in &declared.supertypes {
                work(cx, row, path, 1)?;
                let mut visited = false;
                for earlier in &seen {
                    work(cx, row, path, 1)?;
                    if parent.as_ref() == *earlier {
                        visited = true;
                        break;
                    }
                }
                if !visited {
                    work(cx, row, path, 2)?;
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
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let Some(rows) = wire.type_invariant_forms.as_deref() else {
        return Ok(());
    };
    for (row, value) in rows.iter().enumerate() {
        let path = at().index(row);
        work(cx, row, path, 1)?;
        if value.clause.is_empty() {
            return Err(refuse(
                cx,
                row,
                path.key("clause"),
                Code::MalformedWire,
                None,
            ));
        }
        if value.applies_to.is_empty() {
            return Err(refuse(
                cx,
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
            id_visits(id, &mut || work(cx, row, path.key(member), 1))?;
            let valid = super::node_id_is_valid(
                id,
                cx,
                super::read_charge::Site::new(
                    PackageReadStage::WireChecks,
                    row,
                    "type_invariant_forms",
                ),
            )?;
            if !valid {
                return Err(refuse(cx, row, path.key(member), Code::MalformedWire, None));
            }
        }
        for (position, id) in value.applies_to.iter().enumerate() {
            id_visits(id, &mut || {
                work(cx, row, path.key("applies_to").index(position), 1)
            })?;
            let valid = super::node_id_is_valid(
                id,
                cx,
                super::read_charge::Site::new(
                    PackageReadStage::WireChecks,
                    row,
                    "type_invariant_forms",
                ),
            )?;
            if !valid {
                return Err(refuse(
                    cx,
                    row,
                    path.key("applies_to").index(position),
                    Code::MalformedWire,
                    None,
                ));
            }
            for earlier in &value.applies_to[..position] {
                id_visits(earlier, &mut || work(cx, row, path.key("applies_to"), 1))?;
                if earlier == id {
                    return Err(refuse(
                        cx,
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
    visit: &mut impl FnMut() -> Result<(), E>,
) -> Result<Option<(usize, &'a DomainModel, &'a str)>, E> {
    let Some(CheckedNodeOwner::Model { identity, node }) =
        wire.semantic_graph.nodes[position].owner.as_ref()
    else {
        return Ok(None);
    };
    for (selection, model) in models.selected_models().iter().enumerate() {
        visit()?;
        if identity.as_ref() == model.identity.as_ref() {
            return Ok(Some((selection, model, node)));
        }
    }
    Ok(None)
}

/// Visit each segment of a node key before comparing it.
#[implements("FR-379-AC-4")]
fn id_visits<E>(id: &CheckedNodeId, visit: &mut impl FnMut() -> Result<(), E>) -> Result<(), E> {
    use super::CheckedNodePathSegment;
    visit()?;
    for part in &id.path {
        visit()?;
        if let CheckedNodePathSegment::Node(_) = part {
            unreachable!("strict V2 wire keys have only flat path segments")
        }
    }
    Ok(())
}

/// A graph lookup that never creates another index; each comparison visits its keys.
#[implements("FR-379-AC-4")]
fn position<E>(
    index: &GraphIndex<'_>,
    id: &CheckedNodeId,
    visit: &mut impl FnMut() -> Result<(), E>,
) -> Result<Option<usize>, E> {
    index.find_using(id, |_, left, right| {
        id_visits(left, visit)?;
        id_visits(right, visit)?;
        Ok(left.cmp(right))
    })
}

#[implements("FR-379-AC-1", "FR-379-AC-2", "FR-379-AC-3", "FR-379-AC-4")]
#[allow(clippy::too_many_arguments)] // Borrow original admission views and catalog together.
pub(super) fn validate<Body>(
    wire: &CheckedPackageWireV2<Body>,
    graph_index: &GraphIndex<'_>,
    catalog: &OperationCatalog,
    kinds: &[CheckedNodeKind],
    terms: &[CheckedTerm],
    models: &RetainedModels,
    documents: &[Arc<Document>],
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let Some(rows) = wire.type_invariant_forms.as_deref() else {
        return Ok(());
    };
    let mut previous: Option<(&str, &str)> = None;
    for (index, row) in rows.iter().enumerate() {
        let row_at = at().index(index);
        work(cx, index, row_at, 1)?;
        let owner_pos = position(graph_index, &row.owner, &mut || {
            work(cx, index, row_at.key("owner"), 1)
        })?
        .ok_or_else(|| missing(cx, index, row_at.key("owner")))?;
        if !eligible(kinds[owner_pos]) {
            return Err(malformed(cx, index, row_at.key("owner")));
        }
        let (selection, model, original) = model_owner(wire, owner_pos, models, &mut || {
            work(cx, index, row_at.key("owner"), 1)
        })?
        .ok_or_else(|| malformed(cx, index, row_at.key("owner")))?;
        let document = documents
            .get(selection)
            .ok_or_else(|| missing(cx, index, row_at.key("owner")))?;
        let declared = declaration(document, original, &mut || {
            work(cx, index, row_at.key("owner"), 1)
        })?
        .ok_or_else(|| missing(cx, index, row_at.key("owner")))?;
        let authored = clause(declared, &row.clause, &mut || {
            work(cx, index, row_at.key("clause"), 1)
        })?
        .ok_or_else(|| missing(cx, index, row_at.key("clause")))?;
        if !invariant(
            declared,
            authored,
            kinds[owner_pos] == CheckedNodeKind::Model(ModelForm::StateMachine),
            &mut || work(cx, index, row_at.key("clause"), 1),
        )? {
            return Err(malformed(cx, index, row_at.key("clause")));
        }
        let key = (model.identity.as_ref(), row.clause.as_ref());
        if let Some(earlier) = previous {
            work(cx, index, row_at, 1)?;
            if earlier >= key {
                return Err(refuse(cx, index, row_at, Code::InvalidSemanticGraph, None));
            }
        }
        previous = Some(key);
        let parameter_pos = position(graph_index, &row.self_parameter, &mut || {
            work(cx, index, row_at.key("self_parameter"), 1)
        })?
        .ok_or_else(|| missing(cx, index, row_at.key("self_parameter")))?;
        let parameter = &wire.semantic_graph.nodes[parameter_pos];
        let receiver_pos = position(graph_index, &parameter.semantic_type, &mut || {
            work(cx, index, row_at.key("self_parameter"), 1)
        })?;
        // The ordinary graph pass has already checked the literal types and shape.
        let binding = parameter_binding(&terms[parameter_pos]);
        if binding.is_some() {
            work(cx, index, row_at.key("self_parameter"), 1)?;
        }
        id_visits(&parameter.semantic_type, &mut || {
            work(cx, index, row_at.key("self_parameter"), 1)
        })?;
        id_visits(&row.owner, &mut || {
            work(cx, index, row_at.key("self_parameter"), 1)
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
            return Err(malformed(cx, index, row_at.key("self_parameter")));
        }
        let body_pos = position(graph_index, &row.body, &mut || {
            work(cx, index, row_at.key("body"), 1)
        })?
        .ok_or_else(|| missing(cx, index, row_at.key("body")))?;
        scope::validate(
            scope::Graph {
                wire,
                index: graph_index,
                kinds,
                terms,
                catalog,
            },
            row,
            body_pos,
            cx,
            index,
        )?;
        let body_type = position(
            graph_index,
            &wire.semantic_graph.nodes[body_pos].semantic_type,
            &mut || work(cx, index, row_at.key("body"), 1),
        )?;
        if !matches!(
            kinds.get(body_pos),
            Some(CheckedNodeKind::Value(_) | CheckedNodeKind::Expression(_))
        ) || body_type.and_then(|p| kinds.get(p))
            != Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean))
        {
            return Err(refuse(
                cx,
                index,
                row_at.key("body"),
                Code::IllTyped,
                Some(Cause::OperatorIneligible),
            ));
        }
        for applicable in &row.applies_to {
            if position(graph_index, applicable, &mut || {
                work(cx, index, row_at.key("applies_to"), 1)
            })?
            .is_none()
            {
                return Err(missing(cx, index, row_at.key("applies_to")));
            }
        }
        let mut expected: ScratchVec<&CheckedNodeId> = stage_storage::vec(
            cx,
            &site(index, row_at.key("applies_to")),
            wire.semantic_graph.nodes.len(),
        )?;
        for (target_pos, target) in wire.semantic_graph.nodes.iter().enumerate() {
            work(cx, index, row_at.key("applies_to"), 1)?;
            if !eligible(kinds[target_pos]) {
                continue;
            }
            let Some((target_selection, _, target_original)) =
                model_owner(wire, target_pos, models, &mut || {
                    work(cx, index, row_at.key("applies_to"), 1)
                })?
            else {
                continue;
            };
            if target_selection != selection {
                continue;
            }
            if applies(model, target_original, original, cx, index)? {
                id_visits(&target.node_id, &mut || {
                    work(cx, index, row_at.key("applies_to"), 1)
                })?;
                let mut insert = expected.len();
                for (p, held) in expected.iter().enumerate() {
                    id_visits(held, &mut || work(cx, index, row_at.key("applies_to"), 1))?;
                    id_visits(&target.node_id, &mut || {
                        work(cx, index, row_at.key("applies_to"), 1)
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
            id_visits(id, &mut || work(cx, index, row_at.key("applies_to"), 1))?;
        }
        if row.applies_to.is_empty() || row.applies_to.iter().ne(expected) {
            return Err(malformed(cx, index, row_at.key("applies_to")));
        }
    }
    // Every selected document is checked, including a declaration with no graph row.
    for (selection, document) in documents.iter().enumerate() {
        let model = &models.selected_models()[selection];
        for owner in items(document.root(), "types") {
            work(cx, 0, at(), 1)?;
            let original = text(owner, "identity").unwrap_or("");
            let mut eligible_type = false;
            for (identity, fields) in model
                .object_types
                .iter()
                .chain(model.record_types.iter())
                .chain(model.event_types.iter())
            {
                work(cx, 0, at(), 1)?;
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
                work(cx, 0, at(), 1)?;
                if machine.as_ref() == original {
                    guards = true;
                    break;
                }
            }
            for authored in items(owner, "clauses") {
                if !invariant(owner, authored, guards, &mut || work(cx, 0, at(), 1))? {
                    continue;
                }
                let identity = text(authored, "clauseId").unwrap_or("");
                let mut found = false;
                for row in rows {
                    work(cx, 0, at(), 1)?;
                    if row.clause.as_ref() != identity {
                        continue;
                    }
                    let position = position(graph_index, &row.owner, &mut || work(cx, 0, at(), 1))?
                        .expect("validated row owner");
                    if let Some((selection, _, node)) =
                        model_owner(wire, position, models, &mut || work(cx, 0, at(), 1))?
                    {
                        work(cx, 0, at(), 1)?;
                        if std::ptr::eq(documents[selection].as_ref(), document.as_ref())
                            && node == original
                        {
                            found = true;
                            break;
                        }
                    }
                }
                if !found {
                    return Err(refuse(cx, 0, at(), Code::InvalidSemanticGraph, None));
                }
            }
        }
    }
    Ok(())
}

impl CheckedPackageV2 {
    /// Borrow the admitted wire slot for exact canonical re-encoding only.
    ///
    /// This O(1) borrow preserves absence, present emptiness and row order. It
    /// performs no validation, allocation or budget use and carries no checked
    /// semantic meaning. Use `type_invariant_forms_bounded` for semantic
    /// reading under kernel bounds and live storage limits.
    #[implements("FR-379-AC-6")]
    pub fn type_invariant_form_rows(&self) -> Option<&[TypeInvariantFormRow]> {
        self.wire.type_invariant_forms.as_deref()
    }

    /// Borrow the complete admitted table under kernel bounds and live storage
    /// limits. `None` is unavailable; `Some([])` is complete empty. The
    /// returned rows, clauses and bodies all belong to this package.
    #[implements("FR-379-AC-2", "FR-379-AC-4")]
    pub fn type_invariant_forms_bounded(
        &self,
        bounds: &filament_exact::Bounds,
        storage: &filament_exact::StorageBudget,
    ) -> Result<
        Option<super::LeasedVec<BorrowedTypeInvariantForm<'_>>>,
        CheckedReferenceTraversalError<filament_exact::Stop>,
    > {
        let mut budget = traversal_budget::CheckedNativeTraversalBudget::new(bounds, storage);
        self.type_invariant_forms_core(&mut budget)
    }

    fn type_invariant_forms_core<B: CheckedTraversalBudget + ?Sized>(
        &self,
        budget: &mut B,
    ) -> Result<
        Option<super::LeasedVec<BorrowedTypeInvariantForm<'_>>>,
        CheckedReferenceTraversalError<B::Error>,
    > {
        traversal_budget::poll(&*budget).map_err(CheckedReferenceTraversalError::Budget)?;
        let Some(rows) = self.wire.type_invariant_forms.as_deref() else {
            return Ok(None);
        };
        let mut borrowed = super::LeasedVec::with_capacity(budget.storage(), rows.len())
            .map_err(|stop| CheckedReferenceTraversalError::Budget(stop.into()))?;
        for (index, row) in rows.iter().enumerate() {
            let locus = NativeJoinLocus {
                source: NativeJoinLocusSource::PackageRead(
                    PackageReadStage::TypeInvariantForms,
                    index,
                ),
                form: "type_invariant_forms",
            };
            let comparison_error = |error| match error {
                traversal_budget::CheckedNodeComparisonError::Budget(error) => {
                    CheckedReferenceTraversalError::Budget(error)
                }
                traversal_budget::CheckedNodeComparisonError::Allocation { requested, .. } => {
                    CheckedReferenceTraversalError::Budget(
                        filament_exact::Stop::Physical(filament_exact::PhysicalStop::Allocation {
                            requested_bytes: requested,
                        })
                        .into(),
                    )
                }
            };
            let owner_pos = traversal_budget::node_position(self, &row.owner, budget, locus)
                .map_err(comparison_error)?
                .expect("admitted invariant owner");
            let clause = {
                let mut charge = || {
                    traversal_budget::poll(&*budget).map_err(CheckedReferenceTraversalError::Budget)
                };
                let (selection, _, original) =
                    model_owner(&self.wire, owner_pos, &self.models, &mut charge)?
                        .expect("admitted model owner");
                let declared =
                    declaration(&self.selected_documents[selection], original, &mut charge)?
                        .expect("admitted model declaration");
                clause(declared, &row.clause, &mut charge)?.expect("admitted invariant clause")
            };
            let body = traversal_budget::node_position(self, &row.body, budget, locus)
                .map_err(comparison_error)?
                .and_then(|p| self.term_at(p))
                .expect("admitted invariant body");
            for id in [&row.owner, &row.body, &row.self_parameter]
                .into_iter()
                .chain(row.applies_to.iter())
            {
                traversal_budget::check_node(id, budget)
                    .map_err(CheckedReferenceTraversalError::Budget)?;
            }
            super::native_join_storage::check_text_bytes(budget.bounds(), row.clause.len())
                .map_err(|stop| CheckedReferenceTraversalError::Budget(stop.into()))?;
            borrowed
                .push(BorrowedTypeInvariantForm { row, clause, body })
                .map_err(|stop| CheckedReferenceTraversalError::Budget(stop.into()))?;
        }
        Ok(Some(borrowed))
    }
}
