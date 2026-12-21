// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! FR-351: closed step-relation claim body and its V2 body step.

use super::frame::StepGraph;
use super::graph_storage::GraphIndex;
use super::model_members::ModelOwners;
use super::stage_storage::ScratchVec;
use super::stage_storage::{Path, charge_at, node_path, refuse_at};
use super::structural::{typed_anchor_body, typed_clause_body, typed_parameter_binding};
use super::{
    CheckedNodeKind, CheckedNodeOwner, CheckedSemanticNodeV2, CheckedTerm, ClaimForm,
    CompositeTypeForm, CorrespondenceForm, LiteralKind, ModelForm, RawSemanticNodeV2, ReadContext,
    ScalarTypeForm, StateClauseKind, StateForm, ValueForm,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::{
    CheckedNodeId, CheckedOccurrenceRole, CheckedPackageRefusalCause as Cause,
    CheckedPackageRefusalCode as Code,
};

/// One execution variable in an admitted step relation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedStepExecution {
    /// Source variable name.
    pub variable: Box<str>,
    /// Selected model alias.
    pub alias: Box<str>,
    /// Text scalar type of the alias literal.
    pub alias_type: CheckedNodeId,
    /// Operation anchor.
    pub operation: CheckedNodeId,
    /// This execution's binders in FR-341 postcondition order.
    pub parameters: Vec<CheckedNodeId>,
    /// Effective preconditions in node-id order.
    pub preconditions: Vec<CheckedNodeId>,
    /// Effective postconditions in node-id order.
    pub postconditions: Vec<CheckedNodeId>,
    /// Bound abstraction relation, when present.
    pub implementation: Option<CheckedNodeId>,
}

/// The closed, ordered body of a `claim`/`step_relation` node.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedStepRelationBody {
    /// Distinct selected models in first-named order.
    pub subjects: Vec<(Box<str>, CheckedNodeId)>,
    /// Execution variables in source order.
    pub executions: Vec<CheckedStepExecution>,
    /// Each subject's invariant clauses in subject order.
    pub invariants: Vec<(Box<str>, Vec<CheckedNodeId>)>,
    /// Boolean relation expression.
    pub body: CheckedNodeId,
}

/// Capability kind distinguishing the two obligations over one claim occurrence.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CheckedStepRelationCapability {
    /// The relation over reachable model transitions.
    TemporalSatisfaction,
    /// The relation over bound implementation executions.
    OperationContract,
}

impl CheckedStepRelationCapability {
    /// FSpec capability spelling for the requested item.
    #[ix_trace_rs::string_edge]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TemporalSatisfaction => "temporal-satisfaction",
            Self::OperationContract => "operation-contract",
        }
    }
}

/// FR-402 obligation identity: a claim node and its capability kind.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct CheckedStepRelationObligationIdentity {
    /// The one checked claim node that owns both possible items.
    pub claim: CheckedNodeId,
    /// The requested item's distinct capability kind.
    pub capability: CheckedStepRelationCapability,
}

impl CheckedStepRelationBody {
    /// Whether every execution requests the code claim.
    pub fn requests_code_claim(&self) -> bool {
        !self.executions.is_empty()
            && self
                .executions
                .iter()
                .all(|entry| entry.implementation.is_some())
    }
}

impl CheckedSemanticNodeV2 {
    /// Requested obligation identities over this step relation's claim occurrence.
    pub fn step_relation_obligations(&self) -> Option<Vec<CheckedStepRelationObligationIdentity>> {
        let body = self.step_relation_body()?;
        let model = CheckedStepRelationObligationIdentity {
            claim: self.node_id.clone(),
            capability: CheckedStepRelationCapability::TemporalSatisfaction,
        };
        let mut requested = vec![model];
        if body.requests_code_claim() {
            requested.push(CheckedStepRelationObligationIdentity {
                claim: self.node_id.clone(),
                capability: CheckedStepRelationCapability::OperationContract,
            });
        }
        Some(requested)
    }

    /// The subjects' `(alias, model_root)` pairs in source model declaration
    /// order, borrowed from the optional fifth `subject_declaration_order`
    /// binding. `None` for any other node, a body that does not parse, a
    /// legacy four-binding body, or a present binding with a malformed entry.
    /// The sequence is the supplied one; it is never sorted or inferred.
    #[ix_trace_rs::string_edge]
    pub fn step_relation_subject_declaration_order(
        &self,
    ) -> Option<impl ExactSizeIterator<Item = (&str, &CheckedNodeId)> + '_> {
        if self.node_tag.as_ref() != "claim" || self.semantic_form.as_ref() != "step_relation" {
            return None;
        }
        let bounds = crate::checked_package::common::permissive_bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let mut unmetered = ReadContext::bounded(&bounds, &storage);
        let parsed = view(&self.body, node_path(0).key("body"), &mut unmetered).ok()?;
        let entries = parsed.ok()?.declaration?;
        entries
            .iter()
            .all(|entry| declared(entry).is_some())
            .then(|| DeclarationOrder(entries.iter()))
    }

    /// Parse this node's step-relation body into its closed typed production.
    /// Reader admission additionally checks the referenced graph joins.
    #[ix_trace_rs::string_edge]
    pub fn step_relation_body(&self) -> Option<CheckedStepRelationBody> {
        (self.node_tag.as_ref() == "claim" && self.semantic_form.as_ref() == "step_relation")
            .then(|| parse(&self.body, node_path(0).key("body")))
            .flatten()
    }
}

fn members(term: &CheckedTerm) -> Option<&[CheckedTerm]> {
    match term {
        CheckedTerm::Aggregate { members, .. } => Some(members),
        _ => None,
    }
}

fn binding<'a>(term: &'a CheckedTerm, name: &str) -> Option<&'a CheckedTerm> {
    match term {
        CheckedTerm::Binding {
            name: found, value, ..
        } if found.as_ref() == name => Some(value),
        _ => None,
    }
}

fn named_binding(term: &CheckedTerm) -> Option<(&str, &CheckedTerm)> {
    match term {
        CheckedTerm::Binding { name, value, .. } if !name.as_ref().is_empty() => {
            Some((name, value))
        }
        _ => None,
    }
}

fn reference(term: &CheckedTerm) -> Option<&CheckedNodeId> {
    match term {
        CheckedTerm::Reference { target } => Some(target),
        _ => None,
    }
}

/// A list of `reference` terms, every member a reference.
// The refusal position is a stack path; boxing it would be a heap request.
#[allow(clippy::result_large_err)]
fn reference_list<'a>(
    term: &'a CheckedTerm,
    at: Path<'static>,
) -> Result<&'a [CheckedTerm], Path<'static>> {
    let entries = members(term).ok_or(at)?;
    match entries.iter().position(|entry| reference(entry).is_none()) {
        Some(i) => Err(at.key("members").index(i)),
        None => Ok(entries),
    }
}

/// The targets of a validated reference list, in order.
fn targets(list: &[CheckedTerm]) -> impl Iterator<Item = &CheckedNodeId> + '_ {
    list.iter().filter_map(reference)
}

// The refusal position is a stack path; boxing it would be a heap request.
#[allow(clippy::result_large_err)]
fn ordered<'a, const N: usize>(
    term: &'a CheckedTerm,
    names: [&str; N],
    at: Path<'static>,
) -> Result<[&'a CheckedTerm; N], Path<'static>> {
    let entries = members(term).ok_or(at)?;
    if entries.len() != N {
        return Err(at.key("members").index(entries.len().min(N)));
    }
    ordered_prefix(term, entries, names, at)
}

/// The values of the first `N` entries, each the binding its name requires.
// The refusal position is a stack path; boxing it would be a heap request.
#[allow(clippy::result_large_err)]
fn ordered_prefix<'a, const N: usize>(
    term: &'a CheckedTerm,
    entries: &'a [CheckedTerm],
    names: [&str; N],
    at: Path<'static>,
) -> Result<[&'a CheckedTerm; N], Path<'static>> {
    let mut ordered = [term; N];
    for (i, ((entry, name), slot)) in entries.iter().zip(names).zip(&mut ordered).enumerate() {
        *slot = binding(entry, name).ok_or_else(|| at.key("members").index(i))?;
    }
    Ok(ordered)
}

/// The optional final binding of a step-relation body.
const DECLARATION_ORDER: &str = "subject_declaration_order";

/// The current closed body's required binding count; the optional
/// `subject_declaration_order` binding follows them.
const REQUIRED_MEMBERS: usize = 4;

/// One declaration-order entry as its alias and root reference.
fn declared(entry: &CheckedTerm) -> Option<(&str, &CheckedNodeId)> {
    let (alias, value) = named_binding(entry)?;
    Some((alias, reference(value)?))
}

/// The declaration-order entries in source order, each already shaped as an
/// alias bound to a reference.
struct DeclarationOrder<'a>(std::slice::Iter<'a, CheckedTerm>);

impl<'a> Iterator for DeclarationOrder<'a> {
    type Item = (&'a str, &'a CheckedNodeId);

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().and_then(declared)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl ExactSizeIterator for DeclarationOrder<'_> {}

/// One execution variable, borrowed from the body term.
struct ExecutionView<'a> {
    variable: &'a str,
    alias: &'a str,
    alias_type: &'a CheckedNodeId,
    operation: &'a CheckedNodeId,
    parameters: &'a [CheckedTerm],
    preconditions: &'a [CheckedTerm],
    postconditions: &'a [CheckedTerm],
    implementation: Option<&'a CheckedNodeId>,
}

/// The closed body of a step relation, borrowed from its term.
struct StepView<'a> {
    subjects: Vec<(&'a str, &'a CheckedNodeId)>,
    executions: Vec<ExecutionView<'a>>,
    invariants: Vec<(&'a str, &'a [CheckedTerm])>,
    body: &'a CheckedNodeId,
    /// The optional fifth binding's Group entries, unvalidated beyond the Group.
    declaration: Option<&'a [CheckedTerm]>,
}

/// Reads the closed body shape, charging the three tables it builds. The
/// refusal is the pointer of the first value outside the shape.
fn view<'a>(
    term: &'a CheckedTerm,
    at: Path<'static>,
    cx: &mut ReadContext,
) -> Result<Result<StepView<'a>, Path<'static>>, ValidationFailure> {
    let Some(entries) = members(term) else {
        return Ok(Err(at));
    };
    let len = entries.len();
    if !(REQUIRED_MEMBERS..=REQUIRED_MEMBERS + 1).contains(&len) {
        let first_bad = if len < REQUIRED_MEMBERS {
            len
        } else {
            REQUIRED_MEMBERS + 1
        };
        return Ok(Err(at.key("members").index(first_bad)));
    }
    let ordered_members = ordered_prefix(
        term,
        entries,
        ["subjects", "executions", "invariants", "body"],
        at,
    );
    let [subjects, executions, invariants, body] = match ordered_members {
        Ok(found) => found,
        Err(path) => return Ok(Err(path)),
    };
    let subject_at = at.key("members").index(0).key("value");
    let execution_at = at.key("members").index(1).key("value");
    let invariant_at = at.key("members").index(2).key("value");
    let body_at = at.key("members").index(3).key("value");
    let Some(subject_entries) = members(subjects) else {
        return Ok(Err(subject_at));
    };
    let mut selected = cx.vec(subject_entries.len())?;
    for (i, entry) in subject_entries.iter().enumerate() {
        let path = subject_at.key("members").index(i);
        let Some((alias, target)) = named_binding(entry) else {
            return Ok(Err(path));
        };
        let Some(target) = reference(target) else {
            return Ok(Err(path.key("value")));
        };
        selected.push((alias, target));
    }
    let Some(execution_entries) = members(executions) else {
        return Ok(Err(execution_at));
    };
    let mut variables = cx.vec(execution_entries.len())?;
    for (i, entry) in execution_entries.iter().enumerate() {
        let path = execution_at.key("members").index(i);
        let Some((variable, value)) = named_binding(entry) else {
            return Ok(Err(path));
        };
        let ordered_members = ordered(
            value,
            [
                "alias",
                "operation",
                "parameters",
                "preconditions",
                "postconditions",
                "implementation",
            ],
            path.key("value"),
        );
        let [
            alias,
            operation,
            parameters,
            preconditions,
            postconditions,
            implementation,
        ] = match ordered_members {
            Ok(found) => found,
            Err(path) => return Ok(Err(path)),
        };
        let member_at = |member: usize| path.key("value").key("members").index(member).key("value");
        let alias = match alias {
            CheckedTerm::Literal {
                value_kind: LiteralKind::Text,
                value,
                type_id,
            } => value.as_str().map(|name| (name, type_id)),
            _ => None,
        };
        let Some((alias, alias_type)) = alias else {
            return Ok(Err(member_at(0)));
        };
        let Some(operation) = reference(operation) else {
            return Ok(Err(member_at(1)));
        };
        let parameters = match reference_list(parameters, member_at(2)) {
            Ok(list) => list,
            Err(path) => return Ok(Err(path)),
        };
        let preconditions = match reference_list(preconditions, member_at(3)) {
            Ok(list) => list,
            Err(path) => return Ok(Err(path)),
        };
        let postconditions = match reference_list(postconditions, member_at(4)) {
            Ok(list) => list,
            Err(path) => return Ok(Err(path)),
        };
        let implementation = if let Some(id) = reference(implementation) {
            Some(id)
        } else if members(implementation).is_some_and(<[CheckedTerm]>::is_empty) {
            None
        } else {
            return Ok(Err(path.key("value").key("members").index(5).key("value")));
        };
        variables.push(ExecutionView {
            variable,
            alias,
            alias_type,
            operation,
            parameters,
            preconditions,
            postconditions,
            implementation,
        });
    }
    let Some(invariant_entries) = members(invariants) else {
        return Ok(Err(invariant_at));
    };
    let mut invariant_sets = cx.vec(invariant_entries.len())?;
    for (i, entry) in invariant_entries.iter().enumerate() {
        let path = invariant_at.key("members").index(i);
        let Some((alias, value)) = named_binding(entry) else {
            return Ok(Err(path));
        };
        match reference_list(value, path.key("value")) {
            Ok(list) => invariant_sets.push((alias, list)),
            Err(path) => return Ok(Err(path)),
        }
    }
    let Some(body) = reference(body) else {
        return Ok(Err(body_at));
    };
    // The optional fifth binding's shape is read last, so every earlier
    // layout and value-shape defect keeps its existing priority.
    let declaration_at = at.key("members").index(REQUIRED_MEMBERS);
    let declaration = match entries.get(REQUIRED_MEMBERS) {
        None => None,
        Some(entry) => {
            let Some(value) = binding(entry, DECLARATION_ORDER) else {
                return Ok(Err(declaration_at));
            };
            let Some(group) = members(value) else {
                return Ok(Err(declaration_at.key("value")));
            };
            Some(group)
        }
    };
    Ok(Ok(StepView {
        subjects: cx.retained(selected),
        executions: cx.retained(variables),
        invariants: cx.retained(invariant_sets),
        body,
        declaration,
    }))
}

/// The owned typed production of a step relation body. It is off the read
/// path and holds no budget.
fn parse(term: &CheckedTerm, at: Path<'static>) -> Option<CheckedStepRelationBody> {
    let bounds = crate::checked_package::common::permissive_bounds();
    let storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
    let mut unmetered = ReadContext::bounded(&bounds, &storage);
    let Ok(parsed) = view(term, at, &mut unmetered) else {
        return None;
    };
    let view = parsed.ok()?;
    let owned = |list: &[CheckedTerm]| targets(list).cloned().collect::<Vec<_>>();
    Some(CheckedStepRelationBody {
        subjects: view
            .subjects
            .iter()
            .map(|&(alias, target)| (Box::from(alias), target.clone()))
            .collect(),
        executions: view
            .executions
            .iter()
            .map(|entry| CheckedStepExecution {
                variable: Box::from(entry.variable),
                alias: Box::from(entry.alias),
                alias_type: entry.alias_type.clone(),
                operation: entry.operation.clone(),
                parameters: owned(entry.parameters),
                preconditions: owned(entry.preconditions),
                postconditions: owned(entry.postconditions),
                implementation: entry.implementation.cloned(),
            })
            .collect(),
        invariants: view
            .invariants
            .iter()
            .map(|&(alias, list)| (Box::from(alias), owned(list)))
            .collect(),
        body: view.body.clone(),
    })
}

fn refuse(
    cx: &mut ReadContext,
    code: Code,
    cause: Option<Cause>,
    path: Path<'_>,
    node: &CheckedNodeId,
) -> ValidationFailure {
    refuse_at(cx, code, cause, path, node)
}

fn malformed(cx: &mut ReadContext, path: Path<'_>, node: &CheckedNodeId) -> ValidationFailure {
    refuse(
        cx,
        Code::InvalidModelBinding,
        Some(Cause::MalformedDeclaration),
        path,
        node,
    )
}

fn subject_model(node: &RawSemanticNodeV2) -> Option<&str> {
    match &node.owner {
        Some(CheckedNodeOwner::ModelRoot { identity, .. }) => Some(identity),
        _ => None,
    }
}

fn same_model(node: &RawSemanticNodeV2, model: &str, graph: &StepGraph<'_, '_>) -> bool {
    graph
        .owners
        .owner_by_key(&node.node_id)
        .is_some_and(|owner| owner.package.identity.as_ref() == model)
}

/// Whether `text` is the canonical spelling of `value`.
fn spells(text: &str, value: usize) -> bool {
    let mut digits = [0_u8; 20];
    let mut at = digits.len();
    let mut rest = value;
    loop {
        at -= 1;
        digits[at] = b'0' + u8::try_from(rest % 10).unwrap_or(0);
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    text.as_bytes() == &digits[at..]
}

/// The index of the first key equal to an earlier one, over keys paired with
/// their positions and sorted by key then position.
fn first_repeated<K: Eq>(sorted: &[(K, usize)]) -> Option<usize> {
    sorted
        .windows(2)
        .filter(|pair| pair[0].0 == pair[1].0)
        .map(|pair| pair[1].1)
        .min()
}

/// Whether the state clauses of the graph that `wants` selects are exactly
/// the `provided` references, in node-id order. Every clause is one work
/// unit, charged at `at` before it is read.
fn clauses_are(
    graph: &StepGraph<'_, '_>,
    terms: &[Option<CheckedTerm>],
    cx: &mut ReadContext,
    at: Path<'static>,
    provided: &[CheckedTerm],
    wants: impl Fn(&super::structural::ClauseBody<'_>) -> bool,
) -> Result<bool, ValidationFailure> {
    let mut expected = targets(provided);
    let mut agrees = true;
    for (clause_pos, clause) in graph.each(CheckedNodeKind::State(StateForm::StateClause)) {
        charge_at(cx, at)?;
        let parsed = terms
            .get(clause_pos)
            .and_then(Option::as_ref)
            .and_then(typed_clause_body);
        if parsed.as_ref().is_some_and(&wants) && expected.next() != Some(&clause.node_id) {
            agrees = false;
        }
    }
    Ok(agrees && expected.next().is_none())
}

/// Validate the body step after terminal and before protocol.
pub(super) fn validate_step_relations(
    nodes: &[RawSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    terms: &[Option<CheckedTerm>],
    index: &GraphIndex<'_>,
    structural_keys: &[std::sync::Arc<CheckedNodeId>],
    owners: &ModelOwners<'_>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let graph = StepGraph {
        nodes,
        kinds,
        index,
        owners,
        structural_keys: &[],
    };
    for (position, node) in graph.each(CheckedNodeKind::Claim(ClaimForm::StepRelation)) {
        cx.at_node(position, "claim");
        let at = node_path(position).key("body");
        let term = terms
            .get(position)
            .and_then(Option::as_ref)
            .ok_or_else(|| refuse(cx, Code::InvalidSemanticGraph, None, at, &node.node_id))?;
        let body = view(term, at, cx)?
            .map_err(|path| refuse(cx, Code::InvalidSemanticGraph, None, path, &node.node_id))?;
        let subject_at = at.key("members").index(0).key("value").key("members");
        let execution_at = at.key("members").index(1).key("value").key("members");
        let invariant_at = at.key("members").index(2).key("value").key("members");
        let body_at = at.key("members").index(3).key("value").key("target");
        // The subjects' aliases, sorted for lookup; the first repeat refuses.
        let mut aliases = cx.vec::<(&str, usize)>(body.subjects.len())?;
        aliases.extend(
            body.subjects
                .iter()
                .enumerate()
                .map(|(i, &(alias, _))| (alias, i)),
        );
        aliases.sort_unstable();
        if let Some(i) = first_repeated(&aliases) {
            return Err(refuse(
                cx,
                Code::InvalidSemanticGraph,
                None,
                subject_at.index(i),
                &node.node_id,
            ));
        }
        let mut variable_keys = cx.vec::<(&str, usize)>(body.executions.len())?;
        variable_keys.extend(
            body.executions
                .iter()
                .enumerate()
                .map(|(i, entry)| (entry.variable, i)),
        );
        variable_keys.sort_unstable();
        let repeated_variable = first_repeated(&variable_keys);
        drop(variable_keys);
        let mut named = cx.vec::<&str>(body.executions.len())?;
        for (i, entry) in body.executions.iter().enumerate() {
            if repeated_variable == Some(i) {
                return Err(refuse(
                    cx,
                    Code::InvalidSemanticGraph,
                    None,
                    execution_at.index(i),
                    &node.node_id,
                ));
            }
            if graph
                .node(entry.alias_type)
                .is_none_or(|(_, kind)| kind != CheckedNodeKind::ScalarType(ScalarTypeForm::Text))
            {
                return Err(refuse(
                    cx,
                    Code::InvalidSemanticGraph,
                    None,
                    execution_at.index(i).key("value").key("members").index(0),
                    &node.node_id,
                ));
            }
            if aliases
                .binary_search_by(|(alias, _)| (*alias).cmp(entry.alias))
                .is_err()
            {
                return Err(refuse(
                    cx,
                    Code::MissingDeclaration,
                    Some(Cause::MissingName),
                    execution_at.index(i).key("value").key("members").index(0),
                    &node.node_id,
                ));
            }
            named.push(entry.alias);
        }
        named.sort_unstable();
        for (i, &(alias, _)) in body.subjects.iter().enumerate() {
            if named.binary_search(&alias).is_err() {
                return Err(refuse(
                    cx,
                    Code::InvalidSemanticGraph,
                    None,
                    subject_at.index(i),
                    &node.node_id,
                ));
            }
        }
        drop(named);
        // The first occurrence of each execution alias, in source order.
        let mut occurrences = cx.vec::<(&str, usize)>(body.executions.len())?;
        occurrences.extend(
            body.executions
                .iter()
                .enumerate()
                .map(|(i, entry)| (entry.alias, i)),
        );
        occurrences.sort_unstable();
        let mut heads = cx.vec::<usize>(occurrences.len())?;
        heads.extend(
            occurrences
                .iter()
                .enumerate()
                .filter(|&(at, (alias, _))| {
                    at == 0
                        || occurrences
                            .get(at - 1)
                            .is_none_or(|(before, _)| before != alias)
                })
                .map(|(_, &(_, first))| first),
        );
        heads.sort_unstable();
        for (i, (&(alias, _), &first)) in body.subjects.iter().zip(&heads).enumerate() {
            if body.executions.get(first).map(|entry| entry.alias) != Some(alias) {
                return Err(refuse(
                    cx,
                    Code::InvalidSemanticGraph,
                    None,
                    subject_at.index(i),
                    &node.node_id,
                ));
            }
        }
        drop(heads);
        drop(occurrences);
        let mut subject_models = cx.vec::<(&str, &str)>(body.subjects.len())?;
        for (i, &(alias, target)) in body.subjects.iter().enumerate() {
            let Some((model_node, kind)) = graph.node(target) else {
                return Err(malformed(
                    cx,
                    subject_at.index(i).key("value").key("target"),
                    target,
                ));
            };
            if kind != CheckedNodeKind::Model(ModelForm::ModelRoot) {
                return Err(malformed(
                    cx,
                    subject_at.index(i).key("value").key("target"),
                    target,
                ));
            }
            let Some(model) = subject_model(model_node) else {
                return Err(malformed(
                    cx,
                    subject_at.index(i).key("value").key("target"),
                    target,
                ));
            };
            subject_models.push((alias, model));
        }
        if let Some(entries) = body.declaration {
            // Supplied entries are checked in sequence, first offender wins;
            // omission is only known after all of them.
            let declaration_at = at
                .key("members")
                .index(REQUIRED_MEMBERS)
                .key("value")
                .key("members");
            let mut covered = cx.filled(body.subjects.len(), false)?;
            for (i, entry) in entries.iter().enumerate() {
                let entry_at = declaration_at.index(i);
                charge_at(cx, entry_at)?;
                let Some((alias, value)) = named_binding(entry) else {
                    return Err(refuse(
                        cx,
                        Code::InvalidSemanticGraph,
                        None,
                        entry_at,
                        &node.node_id,
                    ));
                };
                let slot = aliases
                    .binary_search_by(|(found, _)| (*found).cmp(alias))
                    .ok()
                    .and_then(|at| aliases.get(at))
                    .map(|&(_, slot)| slot)
                    .filter(|&slot| covered.get(slot) == Some(&false));
                let Some(slot) = slot else {
                    return Err(refuse(
                        cx,
                        Code::InvalidSemanticGraph,
                        None,
                        entry_at.key("name"),
                        &node.node_id,
                    ));
                };
                if let Some(flag) = covered.get_mut(slot) {
                    *flag = true;
                }
                let joined = reference(value)
                    .zip(body.subjects.get(slot))
                    .is_some_and(|(target, &(_, expected))| target == expected);
                if !joined {
                    return Err(refuse(
                        cx,
                        Code::InvalidSemanticGraph,
                        None,
                        entry_at.key("value").key("target"),
                        &node.node_id,
                    ));
                }
            }
            if entries.len() != body.subjects.len() {
                return Err(refuse(
                    cx,
                    Code::InvalidSemanticGraph,
                    None,
                    declaration_at.index(entries.len()),
                    &node.node_id,
                ));
            }
        }
        subject_models.sort_unstable_by(|left, right| left.0.cmp(right.0));
        let model_of = |alias: &str| {
            subject_models
                .binary_search_by(|(found, _)| (*found).cmp(alias))
                .ok()
                .map(|at| subject_models[at].1)
        };
        let mut anchors = cx.vec(body.executions.len())?;
        for (i, entry) in body.executions.iter().enumerate() {
            let Some((_, kind)) = graph.node(entry.operation) else {
                return Err(malformed(
                    cx,
                    execution_at
                        .index(i)
                        .key("value")
                        .key("members")
                        .index(1)
                        .key("value")
                        .key("target"),
                    entry.operation,
                ));
            };
            let anchor_body = graph
                .index
                .get(entry.operation)
                .and_then(|&pos| terms.get(pos))
                .and_then(Option::as_ref)
                .and_then(typed_anchor_body);
            let operation_at = execution_at
                .index(i)
                .key("value")
                .key("members")
                .index(1)
                .key("value")
                .key("target");
            let Some(anchor_body) = anchor_body else {
                return Err(malformed(cx, operation_at, entry.operation));
            };
            let Some(model) = model_of(entry.alias) else {
                return Err(refuse(
                    cx,
                    Code::MissingDeclaration,
                    Some(Cause::MissingName),
                    execution_at.index(i).key("value").key("members").index(0),
                    &node.node_id,
                ));
            };
            let context_ok = graph
                .node(anchor_body.context)
                .is_some_and(|(context, _)| same_model(context, model, &graph));
            if kind != CheckedNodeKind::State(StateForm::OperationAnchor) || !context_ok {
                return Err(malformed(
                    cx,
                    execution_at
                        .index(i)
                        .key("value")
                        .key("members")
                        .index(1)
                        .key("value")
                        .key("target"),
                    entry.operation,
                ));
            }
            if let Some(implementation) = entry.implementation {
                let valid = graph.node(implementation).is_some_and(|(_, kind)| {
                    kind == CheckedNodeKind::Correspondence(CorrespondenceForm::AbstractionRelation)
                        && graph
                            .index
                            .get(implementation)
                            .and_then(|&pos| terms.get(pos))
                            .and_then(Option::as_ref)
                            .is_some_and(|term| match term {
                                CheckedTerm::AbstractionRelation { frames, .. } => {
                                    frames.iter().any(|frame| {
                                        frame.context == *anchor_body.context
                                            && frame.operation.as_ref() == anchor_body.operation
                                    })
                                }
                                _ => false,
                            })
                });
                if !valid {
                    return Err(malformed(
                        cx,
                        execution_at
                            .index(i)
                            .key("value")
                            .key("members")
                            .index(5)
                            .key("value")
                            .key("target"),
                        implementation,
                    ));
                }
            }
            anchors.push(anchor_body);
        }
        let mut level = 0usize;
        for (i, (entry, anchor)) in body.executions.iter().zip(&anchors).enumerate() {
            let param_at = execution_at
                .index(i)
                .key("value")
                .key("members")
                .index(2)
                .key("value");
            let Some((context, kind)) = graph.node(anchor.context) else {
                return Err(malformed(cx, param_at, entry.operation));
            };
            let expected =
                super::state::resolve_operation(context, kind, anchor.operation, &graph, cx)?;
            let Ok(Some((owner, operation))) = expected else {
                return Err(malformed(cx, param_at, entry.operation));
            };
            let expected_count =
                1 + usize::from(operation.result.is_some()) + operation.parameters.len();
            if entry.parameters.len() != expected_count {
                return Err(malformed(cx, param_at, entry.operation));
            }
            for (j, id) in targets(entry.parameters).enumerate() {
                let Some((parameter, kind)) = graph.node(id) else {
                    return Err(malformed(cx, param_at, id));
                };
                let declared = graph
                    .index
                    .get(id)
                    .and_then(|&pos| terms.get(pos))
                    .and_then(Option::as_ref)
                    .and_then(|body| {
                        typed_parameter_binding(body, &|id| graph.node(id).map(|(_, kind)| kind))
                    });
                let expected_name = if j == 0 {
                    Some("self")
                } else if j == 1 && operation.result.is_some() {
                    Some("result")
                } else {
                    operation
                        .result
                        .iter()
                        .chain(&operation.parameters)
                        .nth(j - 1)
                        .and_then(|slot| slot.name.as_deref())
                };
                let type_ok = if j == 0 {
                    graph
                        .index
                        .get(&parameter.semantic_type)
                        .filter(|&&at| {
                            graph.kinds.get(at)
                                == Some(&CheckedNodeKind::CompositeType(
                                    CompositeTypeForm::Reference,
                                ))
                        })
                        .and_then(|&at| terms.get(at))
                        .and_then(Option::as_ref)
                        .and_then(super::structural::reference_type_target_ref)
                        == Some(anchor.context)
                } else {
                    let mut budget = super::model_members::Budget::new(
                        cx,
                        owner.package.root,
                        owner.package.bytes,
                    );
                    let expected = if let Some(slot) = operation
                        .result
                        .iter()
                        .chain(&operation.parameters)
                        .nth(j - 1)
                    {
                        if let Some(kind) = owner.package.slot_type_charged(
                            slot,
                            false,
                            &mut budget,
                            "member_type",
                        )? {
                            kind.node_id_in(&parameter.node_id.package, &mut budget)?
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let actual = graph
                        .index
                        .get(&parameter.semantic_type)
                        .and_then(|&position| structural_keys.get(position))
                        .map(std::sync::Arc::as_ref);
                    match (actual, expected.as_ref()) {
                        (Some(actual), Some(expected)) => {
                            cx.compare_ids(actual, expected)? == std::cmp::Ordering::Equal
                        }
                        _ => false,
                    }
                };
                let declared_ok = declared.map(|(name, text)| (name, spells(text, level)))
                    == expected_name.map(|name| (name, true));
                if kind != CheckedNodeKind::Value(ValueForm::Parameter) || !type_ok || !declared_ok
                {
                    return Err(malformed(cx, param_at, id));
                }
                level += 1;
            }
            for (slot, clause_kind, provided) in [
                (3, StateClauseKind::Precondition, entry.preconditions),
                (4, StateClauseKind::Postcondition, entry.postconditions),
            ] {
                let matches = clauses_are(
                    &graph,
                    terms,
                    cx,
                    execution_at.index(i),
                    provided,
                    |parsed| parsed.clause == clause_kind && *parsed.anchor == *entry.operation,
                )?;
                if !matches {
                    return Err(malformed(
                        cx,
                        execution_at
                            .index(i)
                            .key("value")
                            .key("members")
                            .index(slot)
                            .key("value"),
                        entry.operation,
                    ));
                }
            }
        }
        if body.invariants.len() != body.subjects.len() {
            return Err(malformed(cx, invariant_at, &node.node_id));
        }
        for (i, (&(alias, model_id), &(found, provided))) in
            body.subjects.iter().zip(&body.invariants).enumerate()
        {
            let path = invariant_at.index(i);
            if alias != found {
                return Err(malformed(cx, path, model_id));
            }
            let Some(model) = model_of(alias) else {
                return Err(malformed(cx, path, model_id));
            };
            let matches = clauses_are(&graph, terms, cx, path, provided, |parsed| {
                parsed.clause == StateClauseKind::Invariant
                    && graph.node(parsed.anchor).is_some_and(|(context, kind)| {
                        matches!(
                            kind,
                            CheckedNodeKind::Model(
                                ModelForm::ObjectType
                                    | ModelForm::Process
                                    | ModelForm::StateMachine
                            )
                        ) && same_model(context, model, &graph)
                    })
            })?;
            if !matches {
                return Err(malformed(cx, path.key("value"), model_id));
            }
        }
        let valid_body = graph.node(body.body).is_some_and(|(expression, kind)| {
            matches!(kind, CheckedNodeKind::Expression(_))
                && graph
                    .node(&expression.semantic_type)
                    .is_some_and(|(_, kind)| {
                        kind == CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean)
                    })
        });
        if !valid_body {
            return Err(refuse(
                cx,
                Code::IllTyped,
                Some(Cause::NonBooleanRoot),
                body_at,
                body.body,
            ));
        }
        let binder_count = body
            .executions
            .iter()
            .map(|entry| entry.parameters.len())
            .sum();
        let mut binders = cx.vec::<&CheckedNodeId>(binder_count)?;
        binders.extend(
            body.executions
                .iter()
                .flat_map(|entry| targets(entry.parameters)),
        );
        binders.sort_unstable();
        // The nodes met, by position; a target that names no node is met once
        // per distinct id, in a small sorted table.
        let mut seen = cx.filled(nodes.len(), false)?;
        let mut unresolved: ScratchVec<&CheckedNodeId> = ScratchVec::default();
        let mut pending = cx.vec::<&CheckedNodeId>(1)?;
        pending.push(body.body);
        while let Some(target) = pending.pop() {
            match graph.index.get(target) {
                Some(&met) => {
                    if seen.get(met).copied().unwrap_or(true) {
                        continue;
                    }
                    if let Some(flag) = seen.get_mut(met) {
                        *flag = true;
                    }
                }
                None => match unresolved.binary_search(&target) {
                    Ok(_) => continue,
                    Err(at) => {
                        cx.room(&mut unresolved, 1)?;
                        unresolved.insert(at, target);
                    }
                },
            }
            charge_at(cx, body_at)?;
            let Some((read, kind)) = graph.node(target) else {
                continue;
            };
            if kind == CheckedNodeKind::Value(ValueForm::Parameter) {
                if binders.binary_search(&target).is_err() {
                    return Err(malformed(cx, body_at, target));
                }
            } else {
                cx.room(&mut pending, read.dependencies.len())?;
                pending.extend(read.dependencies.iter());
            }
        }
        if graph
            .node(&node.semantic_type)
            .is_none_or(|(_, kind)| kind != CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean))
            || node
                .owner
                .as_ref()
                .is_none_or(|owner| !matches!(owner, CheckedNodeOwner::Source { .. }))
            || node.declaration.is_none()
            || node.occurrences.len() != 2
            || node
                .occurrences
                .iter()
                .filter(|item| item.role == CheckedOccurrenceRole::Declaration)
                .count()
                != 1
            || node
                .occurrences
                .iter()
                .filter(|item| item.role == CheckedOccurrenceRole::Claim)
                .count()
                != 1
        {
            return Err(refuse(
                cx,
                Code::InvalidSemanticGraph,
                None,
                node_path(position),
                &node.node_id,
            ));
        }
    }
    Ok(())
}
