// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Guard-only recursive families. All walks use caller-charged heap stacks.

use super::super::StateClauseKind;
use super::{
    aggregate, binding_at, bindings, bound, check_reference_order, guard_part_constraint_start,
    integer_value, malformed, matches_id, node_path, path_step_kind, read_charge, reference,
    references, same_place_path, spelling, stage_storage, text_member, typed_members, typed_target,
    word, work, Budget, CheckedNodeId, CheckedNodeKind, CheckedPackageRefusalCause,
    CheckedPackageRefusalCode, CheckedTerm, ExpressionForm, Graph, GraphIndex, MemberKind,
    ModelOwners, NativeJoinBudget, OrderAt, Path, PathStepKind, Refusal, Resolved, Site,
    SourceOrderKey, Step, TermNode, TimedModelForm, Trail, ValidationFailure, ValueForm,
    WireFailure, WorkMeter,
};
use ix_trace_rs::implements;

#[implements("FSpec-FR-322-AC-568")]
pub(super) fn wire_families(part: TermNode<'_>) -> Option<TermNode<'_>> {
    let member = part.get("members")?.items()?.nth(1)?;
    match member.view()? {
        super::super::TermView::Binding {
            name: "families",
            value,
            ..
        } => Some(value),
        _ => None,
    }
}

#[implements("FSpec-FR-322-AC-568")]
pub(super) fn families(part: &CheckedTerm) -> Option<&CheckedTerm> {
    match typed_members(part).get(1)? {
        CheckedTerm::Binding { name, value, .. } if name.as_ref() == "families" => Some(value),
        _ => None,
    }
}

#[implements("FSpec-FR-322-AC-568", "FSpec-FR-322-AC-569")]
pub(super) fn wire<'a>(
    parts: &[TermNode<'a>],
    at: &Path,
    budget: &mut NativeJoinBudget,
    site: Site,
    failure_at: &mut Path,
) -> Result<(), WireFailure> {
    if !parts.iter().any(|part| wire_families(*part).is_some()) {
        return Ok(());
    }
    let mut pending = Vec::new();
    read_charge::reserve(budget, site, &mut pending, parts.len())?;
    pending.extend(parts.iter().rev().map(|part| (*part, false)));
    while let Some((part, child)) = pending.pop() {
        super::super::natural::work_at(&mut WorkMeter::over(budget), at.site(), 1)?;
        let has_families = wire_families(part).is_some();
        if !child && !has_families {
            continue;
        }
        let members = aggregate(part, at, budget, site, failure_at)?;
        let Some(first) = members.first() else {
            return Err(malformed(at, failure_at));
        };
        match first.view() {
            Some(super::super::TermView::Binding {
                name: "predicate",
                value,
                ..
            }) => reference(value, at, failure_at)?,
            _ => return Err(malformed(at, failure_at)),
        }
        let constraint_start = if has_families { 2 } else { 1 };
        for member in members.iter().skip(constraint_start) {
            reference(*member, at, failure_at)?;
        }
        let Some(value) = wire_families(part) else {
            continue;
        };
        let families = aggregate(value, at, budget, site, failure_at)?;
        if families.is_empty() {
            return Err(malformed(at, failure_at));
        }
        for family in families.iter().rev() {
            let bindings = bindings(
                *family,
                &["domain", "binders", "quantifier", "parts"],
                at,
                budget,
                site,
                failure_at,
            )?;
            reference(bindings[0].0, at, failure_at)?;
            if aggregate(bindings[1].0, at, budget, site, failure_at)?.is_empty() {
                return Err(malformed(at, failure_at));
            }
            references(bindings[1].0, at, budget, site, failure_at)?;
            word(bindings[2].0, &["each", "some"], at, failure_at)?;
            let children = aggregate(bindings[3].0, at, budget, site, failure_at)?;
            if children.is_empty() {
                return Err(malformed(at, failure_at));
            }
            read_charge::reserve(budget, site, &mut pending, children.len())?;
            pending.extend(children.into_iter().rev().map(|child| (child, true)));
        }
    }
    Ok(())
}

struct Visit<'a> {
    part: &'a CheckedTerm,
    path: Vec<Step<'static>>,
    scope: Option<usize>,
}

struct Family<'a> {
    body: &'a CheckedTerm,
    path: Vec<Step<'static>>,
    parent: Option<usize>,
}

#[implements("FR-038-AC-26")]
fn path(
    meter: &mut WorkMeter,
    prefix: &[Step<'static>],
    suffix: &[Step<'static>],
) -> Result<Vec<Step<'static>>, ValidationFailure> {
    let trail = Trail::Base(prefix);
    let position = match prefix {
        [Step::Key("semantic_graph"), Step::Key("nodes"), Step::Index(position), ..] => *position,
        _ => 0,
    };
    let site = stage_storage::Site::new(
        super::super::PackageReadStage::Graph,
        position,
        "guard_scope_path",
        trail,
    );
    let mut result = stage_storage::vec(meter, &site, prefix.len().saturating_add(suffix.len()))?;
    result.extend_from_slice(prefix);
    result.extend_from_slice(suffix);
    Ok(result)
}

#[implements("FR-038-AC-26", "FR-038-AC-508")]
fn scoped_work(
    meter: &mut WorkMeter,
    position: usize,
    at: &[Step<'static>],
    amount: u64,
) -> Result<(), ValidationFailure> {
    stage_storage::work(
        meter,
        &stage_storage::Site::new(
            super::super::PackageReadStage::Graph,
            position,
            "guard_scope_visit",
            Trail::Base(at),
        ),
        amount,
    )
}

#[implements("FSpec-FR-322-AC-569")]
#[implements("FR-038-AC-26", "FR-038-AC-508")]
fn collect<'a>(
    body: &'a CheckedTerm,
    position: usize,
    meter: &mut WorkMeter,
) -> Result<(Vec<Visit<'a>>, Vec<Family<'a>>), ValidationFailure> {
    let mut visits = meter.vec(0)?;
    let mut scopes = meter.vec(0)?;
    let base = binding_at(position, 1);
    for (index, part) in bound(body, 1)
        .map(typed_members)
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        let at = path(
            meter,
            &base.steps[..base.len],
            &[Step::Key("members"), Step::Index(index)],
        )?;
        meter.push(
            &mut visits,
            Visit {
                part,
                path: at,
                scope: None,
            },
        )?;
    }
    let mut cursor = 0;
    while cursor < visits.len() {
        work(meter, node_path(position), 1)?;
        let part = visits[cursor].part;
        let parent = visits[cursor].scope;
        let parent_path = path(meter, &visits[cursor].path, &[])?;
        if let Some(families) = families(part) {
            for (index, family) in typed_members(families).iter().enumerate() {
                let at = path(
                    meter,
                    &parent_path,
                    &[
                        Step::Key("members"),
                        Step::Index(1),
                        Step::Key("value"),
                        Step::Key("members"),
                        Step::Index(index),
                    ],
                )?;
                scoped_work(meter, position, &at, 1)?;
                let scope = scopes.len();
                let child_base = path(
                    meter,
                    &at,
                    &[
                        Step::Key("members"),
                        Step::Index(3),
                        Step::Key("value"),
                        Step::Key("members"),
                    ],
                )?;
                meter.push(
                    &mut scopes,
                    Family {
                        body: family,
                        path: at,
                        parent,
                    },
                )?;
                for (child_index, part) in bound(family, 3)
                    .map(typed_members)
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                {
                    let at = path(meter, &child_base, &[Step::Index(child_index)])?;
                    scoped_work(meter, position, &at, 1)?;
                    meter.push(
                        &mut visits,
                        Visit {
                            part,
                            path: at,
                            scope: Some(scope),
                        },
                    )?;
                }
            }
        }
        cursor += 1;
    }
    Ok((visits, scopes))
}

fn issue(
    graph: &Graph<'_>,
    position: usize,
    at: &[Step<'static>],
    meter: &mut WorkMeter,
) -> ValidationFailure {
    let trail = Trail::Base(at);
    let site = stage_storage::Site::new(
        super::super::PackageReadStage::Graph,
        position,
        "guard_family",
        trail,
    );
    stage_storage::refuse(
        meter,
        &site,
        Refusal::new(CheckedPackageRefusalCode::InvalidPackage, trail)
            .because(CheckedPackageRefusalCause::TimedNodeReference)
            .at_node(&graph.nodes[position].node_id),
    )
}

fn target(
    graph: &Graph<'_>,
    position: usize,
    term: Option<&CheckedTerm>,
    at: &[Step<'static>],
    meter: &mut WorkMeter,
) -> Result<usize, ValidationFailure> {
    term.and_then(typed_target)
        .and_then(|id| graph.index.get(id))
        .copied()
        .ok_or_else(|| issue(graph, position, at, meter))
}

fn same_target(
    left: &CheckedTerm,
    right: &CheckedTerm,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    match (typed_target(left), typed_target(right)) {
        (Some(left), Some(right)) => Ok(meter.compare_ids(left, right)?.is_eq()),
        _ => Ok(false),
    }
}

#[implements("FSpec-FR-322-AC-569")]
fn operation_parameter(
    graph: &Graph<'_>,
    anchor: usize,
    parameter: usize,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    let anchor_body = graph.body(meter, anchor)?;
    let Some(context) = bound(anchor_body, 0)
        .and_then(typed_target)
        .and_then(|id| graph.index.get(id))
        .copied()
    else {
        return Ok(false);
    };
    let Some(name) = text_member(anchor_body, 1) else {
        return Ok(false);
    };
    if let Ok((owner, Resolved::Operation(operation))) =
        owners.resolve_member(&graph.nodes[context], MemberKind::Operation, name, meter)?
    {
        let parameter_body = graph.body(meter, parameter)?;
        let name = text_member(parameter_body, 0);
        for slot in &operation.parameters {
            work(meter, node_path(parameter), 1)?;
            if slot.name.as_deref() != name {
                continue;
            }
            let mut budget = Budget::new(meter, owner.package.root, owner.package.bytes);
            if let Some(expected) =
                owner
                    .package
                    .slot_type_charged(slot, false, &mut budget, "member_type")?
            {
                if let Some(expected) =
                    expected.node_id_in(&graph.nodes[parameter].node_id.package, &mut budget)?
                {
                    return Ok(meter
                        .compare_ids(&expected, &graph.nodes[parameter].semantic_type)?
                        .is_eq());
                }
            }
        }
        return Ok(false);
    }
    for term in graph.terms.iter().flatten() {
        work(meter, node_path(parameter), 1)?;
        let Some(clause) = super::super::structural::typed_clause_body(term) else {
            continue;
        };
        if clause.clause != StateClauseKind::Precondition {
            continue;
        }
        if !meter
            .compare_ids(clause.anchor, &graph.nodes[anchor].node_id)?
            .is_eq()
        {
            continue;
        }
        for binder in clause.parameters() {
            if meter
                .compare_ids(binder, &graph.nodes[parameter].node_id)?
                .is_eq()
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

struct Domain<'a> {
    steps: &'a [CheckedTerm],
    selectors: Vec<(usize, &'a CheckedTerm)>,
    arguments: &'a [CheckedTerm],
    binders: &'a [CheckedTerm],
    final_slot: usize,
}

#[derive(Debug, PartialEq, Eq)]
enum ScopeUse {
    Absent,
    Selected,
    WrongPosition,
}

#[implements("FSpec-FR-322-AC-568", "FSpec-FR-322-AC-569")]
#[implements("FR-038-AC-508")]
fn scope_use(
    slots: &[CheckedTerm],
    binders: &[CheckedTerm],
    at: stage_storage::Site<'_>,
    meter: &mut WorkMeter,
) -> Result<ScopeUse, ValidationFailure> {
    let Some(selected) = binders.last() else {
        return Ok(ScopeUse::Absent);
    };
    let expected = binders.len() - 1;
    let mut found = false;
    for (index, slot) in slots.iter().enumerate() {
        stage_storage::work(meter, &at, 1)?;
        if same_target(slot, selected, meter)? {
            if index != expected {
                return Ok(ScopeUse::WrongPosition);
            }
            found = true;
        }
    }
    Ok(if found {
        ScopeUse::Selected
    } else {
        ScopeUse::Absent
    })
}

#[implements("FSpec-FR-322-AC-569", "FSpec-FR-772-AC-3")]
#[implements("FR-038-AC-508")]
fn resolve_domain<'a>(
    graph: &'a Graph<'_>,
    position: usize,
    family: &Family<'a>,
    meter: &mut WorkMeter,
) -> Result<Domain<'a>, ValidationFailure> {
    let at = path(
        meter,
        &family.path,
        &[
            Step::Key("members"),
            Step::Index(0),
            Step::Key("value"),
            Step::Key("target"),
        ],
    )?;
    let index = target(graph, position, bound(family.body, 0), &at, meter)?;
    if graph.kinds[index] != CheckedNodeKind::Expression(ExpressionForm::PresenceRead) {
        return Err(issue(graph, position, &at, meter));
    }
    let CheckedTerm::Application {
        operation,
        arguments,
        ..
    } = graph.body(meter, index)?
    else {
        return Err(issue(graph, position, &at, meter));
    };
    if operation.identity() != Some("filament.op.option.slots") {
        return Err(issue(graph, position, &at, meter));
    }
    let place = target(graph, position, arguments.first(), &at, meter)?;
    if graph.kinds[place] != CheckedNodeKind::TimedModel(TimedModelForm::Place) {
        return Err(issue(graph, position, &at, meter));
    }
    let place_body = graph.body(meter, place)?;
    let steps = bound(place_body, 1).map(typed_members).unwrap_or_default();
    let mut selectors = meter.vec(0)?;
    for (step_index, step) in steps.iter().enumerate() {
        scoped_work(meter, position, &at, 1)?;
        if path_step_kind(step) == Some(PathStepKind::Slot) {
            meter.push(&mut selectors, (step_index, step))?;
        }
    }
    let Some(&(final_slot, _)) = selectors.last() else {
        return Err(issue(graph, position, &at, meter));
    };
    let binders = bound(family.body, 1).map(typed_members).unwrap_or_default();
    Ok(Domain {
        steps,
        selectors,
        arguments,
        binders,
        final_slot,
    })
}

#[implements("FSpec-FR-322-AC-569")]
fn collection_read_matches<'a>(
    graph: &'a Graph<'_>,
    mut term: &'a CheckedTerm,
    domain: &Domain<'_>,
    position: usize,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    let mut remaining = domain.final_slot;
    let mut outer_selector = domain.selectors.len().saturating_sub(1);
    loop {
        work(meter, node_path(position), 1)?;
        if remaining == 0
            && same_place_path(term, &domain.arguments[1], meter, &node_path(position))?
        {
            return Ok(true);
        }
        if let Some(index) = typed_target(term)
            .and_then(|id| graph.index.get(id))
            .copied()
        {
            term = graph.body(meter, index)?;
            continue;
        }
        let CheckedTerm::Application {
            operation,
            arguments,
            ..
        } = term
        else {
            return Ok(false);
        };
        if operation.identity() == Some("filament.op.model.deref") {
            let Some(owner) = arguments.first() else {
                return Ok(false);
            };
            term = owner;
            continue;
        }
        if remaining == 0 {
            return Ok(false);
        }
        let step = &domain.steps[remaining - 1];
        let matches = match path_step_kind(step) {
            Some(PathStepKind::Field) => {
                operation.identity() == Some("filament.op.record.project")
                    && operation.member_name() == text_member(step, 1)
            }
            Some(PathStepKind::Tuple) => {
                operation.identity() == Some("filament.op.tuple.project")
                    && operation
                        .member_node()
                        .and_then(|member| member.get("position"))
                        .and_then(TermNode::as_u64)
                        == bound(step, 1).and_then(integer_value)
            }
            Some(PathStepKind::Slot) => {
                let Some(selector) = outer_selector.checked_sub(1) else {
                    return Ok(false);
                };
                outer_selector = selector;
                operation.identity() == Some("filament.op.collection.index")
                    && arguments.get(1).is_some()
                    && same_place_path(
                        &arguments[1],
                        &domain.arguments[selector + 2],
                        meter,
                        &node_path(position),
                    )?
            }
            Some(PathStepKind::Union) | None => false,
        };
        if !matches {
            return Ok(false);
        }
        let Some(owner) = arguments.first() else {
            return Ok(false);
        };
        term = owner;
        remaining -= 1;
    }
}

struct Lexical<'g> {
    name: &'g str,
    binder: Option<&'g CheckedNodeId>,
    parent: Option<usize>,
}

#[derive(Default)]
struct PredicateScratch<'g> {
    pending: Vec<(&'g CheckedTerm, usize, Option<usize>)>,
    seen: Vec<(usize, Option<usize>)>,
    lexical: Vec<Lexical<'g>>,
}

struct Scope<'s, 'g, 'o> {
    position: usize,
    anchor: usize,
    owners: &'s ModelOwners<'o>,
    visit: &'s Visit<'g>,
    families: &'s [Family<'g>],
    lexical: &'s [Lexical<'g>],
    local: Option<usize>,
}

#[derive(Clone, Copy)]
enum ReadAt<'a> {
    Constraint(&'a [Step<'static>]),
    Application(usize),
}

#[implements("FSpec-FR-322-AC-569")]
fn bad_read(
    graph: &Graph<'_>,
    scope: &Scope<'_, '_, '_>,
    at: ReadAt<'_>,
    argument: usize,
    term: &CheckedTerm,
    meter: &mut WorkMeter,
) -> ValidationFailure {
    match at {
        ReadAt::Constraint(path) => issue(graph, scope.position, path, meter),
        ReadAt::Application(position) => {
            let steps = [
                Step::Key("semantic_graph"),
                Step::Key("nodes"),
                Step::Index(position),
                Step::Key("body"),
                Step::Key("arguments"),
                Step::Index(argument),
                Step::Key("target"),
            ];
            issue(
                graph,
                position,
                &steps[..if typed_target(term).is_some() { 7 } else { 6 }],
                meter,
            )
        }
    }
}

#[implements("FSpec-FR-322-AC-569")]
fn selector_bound(
    graph: &Graph<'_>,
    selector: &CheckedTerm,
    scope: &Scope<'_, '_, '_>,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    let Some(parameter) = typed_target(selector)
        .and_then(|id| graph.index.get(id))
        .copied()
    else {
        return Ok(true);
    };
    if graph.kinds[parameter] != CheckedNodeKind::Value(ValueForm::Parameter) {
        return Ok(true);
    }
    let mut local = scope.local;
    while let Some(index) = local {
        work(meter, node_path(scope.position), 1)?;
        let lexical = &scope.lexical[index];
        let bound = match lexical.binder {
            Some(id) => meter
                .compare_ids(id, &graph.nodes[parameter].node_id)?
                .is_eq(),
            None => text_member(graph.body(meter, parameter)?, 0) == Some(lexical.name),
        };
        if bound {
            return Ok(true);
        }
        local = lexical.parent;
    }
    let mut parent = scope.visit.scope;
    while let Some(index) = parent {
        work(meter, node_path(scope.position), 1)?;
        let family = &scope.families[index];
        if let Some(binder) = bound(family.body, 1)
            .map(typed_members)
            .unwrap_or_default()
            .last()
        {
            if same_target(selector, binder, meter)? {
                return Ok(true);
            }
        }
        parent = family.parent;
    }
    operation_parameter(graph, scope.anchor, parameter, scope.owners, meter)
}

struct PlaceRead<'a> {
    place: &'a CheckedTerm,
    owner: &'a CheckedTerm,
    selectors: &'a [CheckedTerm],
    at: ReadAt<'a>,
}

#[implements("FSpec-FR-322-AC-569")]
fn authenticate_place(
    graph: &Graph<'_>,
    read: PlaceRead<'_>,
    scope: &Scope<'_, '_, '_>,
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    for (index, selector) in read.selectors.iter().enumerate() {
        work(meter, node_path(scope.position), 1)?;
        if !selector_bound(graph, selector, scope, meter)? {
            return Err(bad_read(graph, scope, read.at, index + 2, selector, meter));
        }
    }
    let Some(place) = typed_target(read.place)
        .and_then(|id| graph.index.get(id))
        .copied()
    else {
        return Err(bad_read(graph, scope, read.at, 0, read.place, meter));
    };
    let body = graph.body(meter, place)?;
    let steps = bound(body, 1).map(typed_members).unwrap_or_default();
    let mut parent = scope.visit.scope;
    while let Some(index) = parent {
        work(meter, node_path(scope.position), 1)?;
        let family = &scope.families[index];
        let domain = resolve_domain(graph, scope.position, family, meter)?;
        let application_at = match read.at {
            ReadAt::Application(position) => node_path(position).key("body").key("arguments"),
            ReadAt::Constraint(_) => node_path(scope.position),
        };
        let site = match read.at {
            ReadAt::Application(_) => application_at.site(),
            ReadAt::Constraint(at) => stage_storage::Site::new(
                super::super::PackageReadStage::Graph,
                scope.position,
                "guard_scope_read",
                Trail::Base(at),
            ),
        };
        match scope_use(read.selectors, domain.binders, site, meter)? {
            ScopeUse::Absent => {}
            ScopeUse::WrongPosition => {
                for (at, selector) in read.selectors.iter().enumerate() {
                    work(meter, node_path(scope.position), 1)?;
                    if same_target(selector, domain.binders.last().unwrap(), meter)? {
                        return Err(bad_read(graph, scope, read.at, at + 2, selector, meter));
                    }
                }
            }
            ScopeUse::Selected => {
                if steps.len() <= domain.final_slot {
                    return Err(bad_read(graph, scope, read.at, 0, read.place, meter));
                }
                for (left, right) in steps[..=domain.final_slot]
                    .iter()
                    .zip(&domain.steps[..=domain.final_slot])
                {
                    work(meter, node_path(scope.position), 1)?;
                    if !same_place_path(left, right, meter, &node_path(scope.position))? {
                        return Err(bad_read(graph, scope, read.at, 0, read.place, meter));
                    }
                }
                if !same_place_path(
                    read.owner,
                    &domain.arguments[1],
                    meter,
                    &node_path(scope.position),
                )? {
                    return Err(bad_read(graph, scope, read.at, 1, read.owner, meter));
                }
                for (index, (selector, outer)) in read
                    .selectors
                    .iter()
                    .zip(domain.arguments.iter().skip(2))
                    .enumerate()
                {
                    work(meter, node_path(scope.position), 1)?;
                    if !same_place_path(selector, outer, meter, &node_path(scope.position))? {
                        return Err(bad_read(graph, scope, read.at, index + 2, selector, meter));
                    }
                }
            }
        }
        parent = family.parent;
    }
    Ok(())
}

#[implements("FSpec-FR-322-AC-569")]
#[implements("FR-038-AC-508")]
fn predicate_reads<'g>(
    graph: &'g Graph<'g>,
    position: usize,
    predicate: usize,
    visit: &Visit<'g>,
    scopes: &[Family<'g>],
    input: (usize, &ModelOwners<'_>),
    scratch: &mut PredicateScratch<'g>,
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    scratch.pending.clear();
    scratch.seen.clear();
    scratch.lexical.clear();
    let body = graph.body(meter, predicate)?;
    meter.push(&mut scratch.pending, (body, predicate, None))?;
    meter.push(&mut scratch.seen, (predicate, None))?;
    while let Some((term, index, local)) = scratch.pending.pop() {
        work(meter, node_path(index).key("body"), 1)?;
        match term {
            CheckedTerm::Reference { target } => {
                let Some(&target) = graph.index.get(target) else {
                    continue;
                };
                if !matches!(
                    graph.kinds[target],
                    CheckedNodeKind::Expression(_) | CheckedNodeKind::Value(_)
                ) {
                    continue;
                }
                let mut seen = false;
                for entry in &scratch.seen {
                    work(meter, node_path(index).key("body"), 1)?;
                    if *entry == (target, local) {
                        seen = true;
                        break;
                    }
                }
                if seen {
                    continue;
                }
                meter.push(&mut scratch.seen, (target, local))?;
                let body = graph.body(meter, target)?;
                meter.push(&mut scratch.pending, (body, target, local))?;
            }
            CheckedTerm::Aggregate { members, .. } => {
                meter.room(&mut scratch.pending, members.len())?;
                scratch
                    .pending
                    .extend(members.iter().rev().map(|term| (term, index, local)));
            }
            CheckedTerm::Binding { value, .. } => {
                meter.push(&mut scratch.pending, (&**value, index, local))?
            }
            CheckedTerm::Application {
                operation,
                arguments,
                ..
            } => {
                let scope = Scope {
                    position,
                    anchor: input.0,
                    owners: input.1,
                    visit,
                    families: scopes,
                    lexical: &scratch.lexical,
                    local,
                };
                if arguments
                    .first()
                    .and_then(typed_target)
                    .and_then(|id| graph.index.get(id))
                    .is_some_and(|target| {
                        graph.kinds[*target] == CheckedNodeKind::TimedModel(TimedModelForm::Place)
                    })
                    && arguments.len() >= 2
                {
                    authenticate_place(
                        graph,
                        PlaceRead {
                            place: &arguments[0],
                            owner: &arguments[1],
                            selectors: &arguments[2..],
                            at: ReadAt::Application(index),
                        },
                        &scope,
                        meter,
                    )?;
                }
                if operation.identity() == Some("filament.op.collection.index")
                    && arguments.len() == 2
                {
                    if !selector_bound(graph, &arguments[1], &scope, meter)? {
                        return Err(bad_read(
                            graph,
                            &scope,
                            ReadAt::Application(index),
                            1,
                            &arguments[1],
                            meter,
                        ));
                    }
                    let mut parent = visit.scope;
                    while let Some(scope_index) = parent {
                        work(meter, node_path(index).key("body"), 1)?;
                        let family = &scopes[scope_index];
                        let domain = resolve_domain(graph, position, family, meter)?;
                        if same_target(&arguments[1], domain.binders.last().unwrap(), meter)?
                            && !collection_read_matches(
                                graph,
                                &arguments[0],
                                &domain,
                                position,
                                meter,
                            )?
                        {
                            return Err(bad_read(
                                graph,
                                &scope,
                                ReadAt::Application(index),
                                0,
                                &arguments[0],
                                meter,
                            ));
                        }
                        parent = family.parent;
                    }
                }
                let is_let = operation.identity() == Some("filament.op.control.let");
                let binds = is_let
                    || operation
                        .identity()
                        .is_some_and(|id| id.starts_with("filament.op.collection."));
                let mut body_local = local;
                if is_let {
                    if let Some(CheckedTerm::Binding {
                        name,
                        binder: Some(binder),
                        ..
                    }) = arguments.first()
                    {
                        body_local = Some(scratch.lexical.len());
                        meter.push(
                            &mut scratch.lexical,
                            Lexical {
                                name,
                                binder: Some(binder),
                                parent: local,
                            },
                        )?;
                    }
                }
                for argument in arguments.iter().rev() {
                    if let CheckedTerm::Binding {
                        name,
                        binder,
                        value,
                    } = argument
                    {
                        let mut inside = local;
                        if binds && !is_let {
                            inside = Some(scratch.lexical.len());
                            meter.push(
                                &mut scratch.lexical,
                                Lexical {
                                    name,
                                    binder: binder.as_ref(),
                                    parent: local,
                                },
                            )?;
                        }
                        meter.push(&mut scratch.pending, (&**value, index, inside))?;
                    } else {
                        meter.push(&mut scratch.pending, (argument, index, body_local))?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[implements("FSpec-FR-322-AC-568", "FSpec-FR-322-AC-569", "FSpec-FR-772-AC-3")]
pub(super) fn validate(
    graph: &Graph<'_>,
    position: usize,
    body: &CheckedTerm,
    anchor: usize,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    if !bound(body, 1)
        .map(typed_members)
        .unwrap_or_default()
        .iter()
        .any(|part| families(part).is_some())
    {
        return Ok(());
    }
    let (visits, scopes) = collect(body, position, meter)?;
    for family in &scopes {
        scoped_work(meter, position, &family.path, 1)?;
        if let Some(&application) = bound(family.body, 0)
            .and_then(typed_target)
            .and_then(|id| graph.index.get(id))
        {
            if graph.kinds[application] == CheckedNodeKind::Expression(ExpressionForm::PresenceRead)
                && matches!(graph.terms[application].as_ref(), Some(CheckedTerm::Application { operation, .. }) if operation.identity() == Some("filament.op.option.slots"))
            {
                super::super::operations::validate_scoped_slot_arguments(
                    graph.nodes,
                    graph.kinds,
                    graph.terms,
                    graph.index,
                    owners,
                    application,
                    meter,
                )?;
            }
        }
        let domain = resolve_domain(graph, position, family, meter)?;
        let count = domain.selectors.len();
        let at = path(
            meter,
            &family.path,
            &[
                Step::Key("members"),
                Step::Index(1),
                Step::Key("value"),
                Step::Key("members"),
            ],
        )?;
        if domain.binders.len() != count || domain.arguments.len() != count + 1 {
            return Err(issue(graph, position, &at, meter));
        }
        for (index, binder) in domain.binders.iter().enumerate() {
            let binder_at = path(meter, &at, &[Step::Index(index), Step::Key("target")])?;
            scoped_work(meter, position, &binder_at, 1)?;
            let binder_position = target(graph, position, Some(binder), &binder_at, meter)?;
            if graph.kinds[binder_position] != CheckedNodeKind::Value(ValueForm::Parameter) {
                return Err(issue(graph, position, &binder_at, meter));
            }
            let selector = bound(domain.selectors[index].1, 2).and_then(typed_target);
            if !matches_id(selector, &graph.nodes[binder_position].semantic_type, meter)? {
                return Err(issue(graph, position, &binder_at, meter));
            }
            for earlier in &domain.binders[..index] {
                scoped_work(meter, position, &binder_at, 1)?;
                if matches_id(
                    typed_target(earlier),
                    &graph.nodes[binder_position].node_id,
                    meter,
                )? {
                    return Err(issue(graph, position, &binder_at, meter));
                }
            }
            if index + 1 < count
                && !same_place_path(
                    binder,
                    &domain.arguments[index + 2],
                    meter,
                    &node_path(position),
                )?
            {
                return Err(issue(graph, position, &binder_at, meter));
            }
            let mut parent = family.parent;
            let mut found = false;
            while let Some(parent_index) = parent {
                work(meter, node_path(position), 1)?;
                let outer = &scopes[parent_index];
                let outer_binder = bound(outer.body, 1)
                    .map(typed_members)
                    .unwrap_or_default()
                    .last();
                if let Some(outer) = outer_binder {
                    if same_target(outer, binder, meter)? {
                        found = true;
                    }
                }
                parent = outer.parent;
            }
            if (index + 1 < count && !found) || (index + 1 == count && found) {
                return Err(issue(graph, position, &binder_at, meter));
            }
        }
        for (selector_index, binder) in domain
            .binders
            .iter()
            .take(count.saturating_sub(1))
            .enumerate()
        {
            let binder_at = path(
                meter,
                &at,
                &[Step::Index(selector_index), Step::Key("target")],
            )?;
            let mut parent = family.parent;
            while let Some(parent_index) = parent {
                scoped_work(meter, position, &binder_at, 1)?;
                let outer = &scopes[parent_index];
                if let Some(outer_binder) = bound(outer.body, 1)
                    .map(typed_members)
                    .unwrap_or_default()
                    .last()
                {
                    if same_target(outer_binder, binder, meter)? {
                        let outer_domain = resolve_domain(graph, position, outer, meter)?;
                        if outer_domain.binders.len() != selector_index + 1
                            || outer_domain.final_slot != domain.selectors[selector_index].0
                            || outer_domain.arguments.len() != selector_index + 2
                        {
                            return Err(issue(graph, position, &binder_at, meter));
                        }
                        for (left, right) in domain.binders[..=selector_index]
                            .iter()
                            .zip(outer_domain.binders)
                        {
                            scoped_work(meter, position, &binder_at, 1)?;
                            if !same_target(left, right, meter)? {
                                return Err(issue(graph, position, &binder_at, meter));
                            }
                        }
                        let domain_at = path(
                            meter,
                            &family.path,
                            &[
                                Step::Key("members"),
                                Step::Index(0),
                                Step::Key("value"),
                                Step::Key("target"),
                            ],
                        )?;
                        if domain.steps.len() <= outer_domain.final_slot
                            || !same_place_path(
                                &domain.arguments[1],
                                &outer_domain.arguments[1],
                                meter,
                                &node_path(position),
                            )?
                        {
                            return Err(issue(graph, position, &domain_at, meter));
                        }
                        for (left, right) in domain.steps[..=outer_domain.final_slot]
                            .iter()
                            .zip(&outer_domain.steps[..=outer_domain.final_slot])
                        {
                            scoped_work(meter, position, &domain_at, 1)?;
                            if !same_place_path(left, right, meter, &node_path(position))? {
                                return Err(issue(graph, position, &domain_at, meter));
                            }
                        }
                        for (left, right) in domain
                            .arguments
                            .iter()
                            .skip(2)
                            .zip(outer_domain.arguments.iter().skip(2))
                        {
                            scoped_work(meter, position, &domain_at, 1)?;
                            if !same_place_path(left, right, meter, &node_path(position))? {
                                return Err(issue(graph, position, &domain_at, meter));
                            }
                        }
                        break;
                    }
                }
                parent = outer.parent;
            }
        }
    }
    let mut predicate_scratch = PredicateScratch::default();
    for visit in &visits {
        if visit.scope.is_none() && families(visit.part).is_none() {
            continue;
        }
        let predicate_at = path(
            meter,
            &visit.path,
            &[
                Step::Key("members"),
                Step::Index(0),
                Step::Key("value"),
                Step::Key("target"),
            ],
        )?;
        let predicate = target(graph, position, bound(visit.part, 0), &predicate_at, meter)?;
        if !matches!(graph.kinds[predicate],CheckedNodeKind::Expression(form) if form!=ExpressionForm::ClockPredicate)
            || !graph.is_boolean(predicate)
        {
            return Err(issue(graph, position, &predicate_at, meter));
        }
        predicate_reads(
            graph,
            position,
            predicate,
            visit,
            &scopes,
            (anchor, owners),
            &mut predicate_scratch,
            meter,
        )?;
        for (index, constraint) in typed_members(visit.part)
            .iter()
            .enumerate()
            .skip(guard_part_constraint_start(visit.part))
        {
            let at = path(
                meter,
                &visit.path,
                &[
                    Step::Key("members"),
                    Step::Index(index),
                    Step::Key("target"),
                ],
            )?;
            let constraint = target(graph, position, Some(constraint), &at, meter)?;
            if graph.kinds[constraint] != CheckedNodeKind::TimedModel(TimedModelForm::Constraint) {
                return Err(issue(graph, position, &at, meter));
            }
            let constraint_body = graph.body(meter, constraint)?;
            if bound(constraint_body, 0).and_then(spelling) == Some("parameter")
                && !matches_id(
                    bound(constraint_body, 1).and_then(typed_target),
                    &graph.nodes[anchor].node_id,
                    meter,
                )?
            {
                return Err(issue(graph, position, &at, meter));
            }
            if bound(constraint_body, 0).and_then(spelling) == Some("place") {
                let scope = Scope {
                    position,
                    anchor,
                    owners,
                    visit,
                    families: &scopes,
                    lexical: &[],
                    local: None,
                };
                authenticate_place(
                    graph,
                    PlaceRead {
                        place: bound(constraint_body, 1).unwrap_or(constraint_body),
                        owner: bound(constraint_body, 2).unwrap_or(constraint_body),
                        selectors: bound(constraint_body, 3)
                            .map(typed_members)
                            .unwrap_or_default(),
                        at: ReadAt::Constraint(&at),
                    },
                    &scope,
                    meter,
                )?;
            }
        }
    }
    Ok(())
}

#[implements("FSpec-FR-322-AC-569")]
pub(super) fn constraints<'a>(
    body: &'a CheckedTerm,
    position: usize,
    meter: &mut WorkMeter,
) -> Result<Vec<&'a CheckedTerm>, ValidationFailure> {
    if !bound(body, 1)
        .map(typed_members)
        .unwrap_or_default()
        .iter()
        .any(|part| families(part).is_some())
    {
        return Ok(Vec::new());
    }
    let (visits, _) = collect(body, position, meter)?;
    let mut result = meter.vec(0)?;
    for visit in visits {
        let constraints = &typed_members(visit.part)[guard_part_constraint_start(visit.part)..];
        meter.room(&mut result, constraints.len())?;
        result.extend(constraints);
    }
    Ok(result)
}

pub(in super::super) struct ScopedDomains {
    pub(in super::super) nodes: Vec<bool>,
    pub(in super::super) edges: Vec<*const CheckedNodeId>,
}

#[implements("FSpec-FR-772-AC-3", "FSpec-FR-772-AC-5")]
#[implements("FR-038-AC-508")]
pub(in super::super) fn domain_index(
    terms: &[Option<CheckedTerm>],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
    meter: &mut WorkMeter,
) -> Result<ScopedDomains, ValidationFailure> {
    if !terms.iter().zip(kinds).any(|(body, kind)| {
        *kind == CheckedNodeKind::TimedModel(TimedModelForm::Guard)
            && body
                .as_ref()
                .and_then(|body| bound(body, 1))
                .map(typed_members)
                .unwrap_or_default()
                .iter()
                .any(|part| families(part).is_some())
    }) {
        return Ok(ScopedDomains {
            nodes: Vec::new(),
            edges: Vec::new(),
        });
    }
    let nodes_at = Path::root().key("semantic_graph").key("nodes");
    let mut initialize = nodes_at.site();
    initialize.form = "guard_domain_index_init";
    stage_storage::work(
        meter,
        &initialize,
        u64::try_from(terms.len()).unwrap_or(u64::MAX),
    )?;
    let mut domains = stage_storage::vec(meter, &initialize, terms.len())?;
    domains.resize(terms.len(), false);
    let mut edges = meter.vec(0)?;
    for (position, (body, kind)) in terms.iter().zip(kinds).enumerate() {
        let node_at = node_path(position);
        let mut scan = node_at.site();
        scan.form = "guard_domain_index";
        stage_storage::work(meter, &scan, 1)?;
        if *kind != CheckedNodeKind::TimedModel(TimedModelForm::Guard) {
            continue;
        }
        let Some(body) = body else {
            continue;
        };
        let (_, scopes) = collect(body, position, meter)?;
        for family in scopes {
            let at = Trail::Base(&family.path);
            let site = stage_storage::Site::new(
                super::super::PackageReadStage::Graph,
                position,
                "guard_domain_register",
                at,
            );
            stage_storage::work(meter, &site, 1)?;
            if let Some((id, position)) = bound(family.body, 0)
                .and_then(typed_target)
                .and_then(|id| Some((id, index.get(id)?)))
            {
                domains[*position] = true;
                meter.push(&mut edges, std::ptr::from_ref(id))?;
            }
        }
    }
    edges.sort_unstable();
    Ok(ScopedDomains {
        nodes: domains,
        edges,
    })
}

#[implements("FSpec-FR-322-AC-569")]
pub(super) fn order(
    graph: &Graph<'_>,
    position: usize,
    body: &CheckedTerm,
    keys: &[(&CheckedNodeId, SourceOrderKey<'_>)],
    active: &mut [bool],
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    if !bound(body, 1)
        .map(typed_members)
        .unwrap_or_default()
        .iter()
        .any(|part| families(part).is_some())
    {
        return Ok(());
    }
    let (visits, _) = collect(body, position, meter)?;
    for visit in visits {
        if visit.scope.is_none() {
            continue;
        }
        let start = guard_part_constraint_start(visit.part);
        check_reference_order(
            graph,
            &typed_members(visit.part)[start..],
            OrderAt {
                base: node_path(position).key("body"),
                nested: Some(&visit.path),
            },
            start,
            keys,
            active,
            meter,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ix_trace_rs::trace;
    use serde_json::json;

    fn selector(name: &str) -> CheckedTerm {
        CheckedTerm::Reference {
            target: serde_json::from_value(
                json!({"package":"scope","path":["value","parameter",name],"ordinal":0}),
            )
            .expect("selector id"),
        }
    }

    #[trace("FSpec-FR-322-AC-568", "FSpec-FR-322-AC-569")]
    #[test]
    fn nested_scope_joins_only_its_fresh_selector_and_keeps_outer_reads() {
        let mut meter = WorkMeter::new(u64::MAX);
        let at = Path::root();
        let binders = [selector("i"), selector("j")];
        assert_eq!(
            scope_use(&[selector("i")], &binders, at.site(), &mut meter).expect("outer-only read"),
            ScopeUse::Absent
        );
        assert_eq!(
            scope_use(
                &[selector("i"), selector("j")],
                &binders,
                at.site(),
                &mut meter
            )
            .expect("nested selected read"),
            ScopeUse::Selected
        );
        assert_eq!(
            scope_use(
                &[selector("j"), selector("i")],
                &binders,
                at.site(),
                &mut meter
            )
            .expect("misplaced selector"),
            ScopeUse::WrongPosition
        );
    }
}
