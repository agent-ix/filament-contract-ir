// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Guard-only recursive families. All walks use caller-charged heap stacks.

use super::*;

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

fn path(
    meter: &mut WorkMeter,
    prefix: &[Step<'static>],
    suffix: &[Step<'static>],
) -> Result<Vec<Step<'static>>, ValidationFailure> {
    let mut result = meter.vec(prefix.len().saturating_add(suffix.len()))?;
    result.extend_from_slice(prefix);
    result.extend_from_slice(suffix);
    Ok(result)
}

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

struct Domain<'a> {
    steps: &'a [CheckedTerm],
    arguments: &'a [CheckedTerm],
    binders: &'a [CheckedTerm],
    final_slot: usize,
}

fn domain<'a>(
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
    let Some(final_slot) = steps
        .iter()
        .rposition(|step| path_step_kind(step) == Some(PathStepKind::Slot))
    else {
        return Err(issue(graph, position, &at, meter));
    };
    let binders = bound(family.body, 1).map(typed_members).unwrap_or_default();
    Ok(Domain {
        steps,
        arguments,
        binders,
        final_slot,
    })
}

#[implements("FSpec-FR-322-AC-568", "FSpec-FR-322-AC-569", "FSpec-FR-772-AC-3")]
pub(super) fn validate(
    graph: &Graph<'_>,
    position: usize,
    body: &CheckedTerm,
    anchor: usize,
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
        let domain = domain(graph, position, family, meter)?;
        let count = domain
            .steps
            .iter()
            .filter(|step| path_step_kind(step) == Some(PathStepKind::Slot))
            .count();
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
            let binder_position = target(graph, position, Some(binder), &binder_at, meter)?;
            if graph.kinds[binder_position] != CheckedNodeKind::Value(ValueForm::Parameter) {
                return Err(issue(graph, position, &binder_at, meter));
            }
            let selector = domain
                .steps
                .iter()
                .filter(|step| path_step_kind(step) == Some(PathStepKind::Slot))
                .nth(index)
                .and_then(|step| bound(step, 2))
                .and_then(typed_target);
            if !matches_id(selector, &graph.nodes[binder_position].semantic_type, meter)? {
                return Err(issue(graph, position, &binder_at, meter));
            }
            for earlier in &domain.binders[..index] {
                if matches_id(
                    typed_target(earlier),
                    &graph.nodes[binder_position].node_id,
                    meter,
                )? {
                    return Err(issue(graph, position, &binder_at, meter));
                }
            }
            if index + 1 < count {
                if !same_place_path(
                    binder,
                    &domain.arguments[index + 2],
                    meter,
                    &node_path(position),
                )? {
                    return Err(issue(graph, position, &binder_at, meter));
                }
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
                if outer_binder.is_some_and(|outer| typed_target(outer) == typed_target(binder)) {
                    found = true;
                }
                parent = outer.parent;
            }
            if (index + 1 < count && !found) || (index + 1 == count && found) {
                return Err(issue(graph, position, &binder_at, meter));
            }
        }
    }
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
            let mut scope = visit.scope;
            while let Some(scope_index) = scope {
                let family = &scopes[scope_index];
                let domain = domain(graph, position, family, meter)?;
                let slots = bound(constraint_body, 3)
                    .map(typed_members)
                    .unwrap_or_default();
                for (slot, binder) in slots.iter().zip(domain.binders) {
                    if typed_target(slot) == typed_target(binder) {
                        let place = target(graph, position, bound(constraint_body, 1), &at, meter)?;
                        let constraint_place = graph.body(meter, place)?;
                        let steps = bound(constraint_place, 1)
                            .map(typed_members)
                            .unwrap_or_default();
                        if steps.len() <= domain.final_slot
                            || !same_place_path(
                                bound(constraint_body, 2).unwrap_or(constraint_body),
                                &domain.arguments[1],
                                meter,
                                &node_path(position),
                            )?
                        {
                            return Err(issue(graph, position, &at, meter));
                        }
                        for (left, right) in steps[..=domain.final_slot]
                            .iter()
                            .zip(&domain.steps[..=domain.final_slot])
                        {
                            if !same_place_path(left, right, meter, &node_path(position))? {
                                return Err(issue(graph, position, &at, meter));
                            }
                        }
                    }
                }
                scope = family.parent;
            }
        }
    }
    Ok(())
}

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

pub(in super::super) fn uses_domain(
    terms: &[Option<CheckedTerm>],
    kinds: &[CheckedNodeKind],
    id: &CheckedNodeId,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    for (position, (body, kind)) in terms.iter().zip(kinds).enumerate() {
        if *kind != CheckedNodeKind::TimedModel(TimedModelForm::Guard) {
            continue;
        }
        let Some(body) = body else {
            continue;
        };
        if !bound(body, 1)
            .map(typed_members)
            .unwrap_or_default()
            .iter()
            .any(|part| families(part).is_some())
        {
            continue;
        }
        let (_, scopes) = collect(body, position, meter)?;
        for family in scopes {
            if matches_id(bound(family.body, 0).and_then(typed_target), id, meter)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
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
