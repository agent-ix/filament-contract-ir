// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Closed timed-model node wire shapes checked before identity validation.

use super::graph_storage::{GraphIndex, ResolvedKey, SortedTable};
use super::model_members::{
    Budget, CollectionKind, DomainModel, FieldDecl, MemberKind, ModelFailure, ModelOwners,
    Resolved, SelectedTypeRef,
};
use super::native_join_budget::NativeJoinBudget;
use super::read_charge::{self, Site};
use super::stage_storage::{self, Refusal};
use super::TermNode;
use super::{
    CheckedNodeId, CheckedNodeOwner, CheckedTerm, ExecutionPoint, LiteralKind,
    RawSemanticNodeV2 as CheckedSemanticNodeV2, TimedModelForm,
};
use crate::checked_package::common::{Step, Trail, ValidationFailure};
use crate::checked_package::shared::{
    CheckedNodeIdOrder, CheckedNodePathSegment, CheckedOccurrenceRole, CheckedPackageRefusalCode,
    CheckedSourceMapEntry,
};

mod scoped_guards;
mod source_place;
pub(super) use scoped_guards::domain_index as scoped_guard_domain_index;

// Timed-model records name at most sixteen closed-schema steps. Arbitrary
// term depth is inspected by retained handles and never extends these paths.
#[derive(Clone, Copy)]
struct Path {
    steps: [Step<'static>; 18],
    len: usize,
    stage: super::PackageReadStage,
}
impl Path {
    fn root() -> Self {
        Self {
            steps: [Step::Index(0); 18],
            len: 0,
            stage: super::PackageReadStage::Graph,
        }
    }
    fn key(mut self, key: &'static str) -> Self {
        self.steps[self.len] = Step::Key(key);
        self.len += 1;
        self
    }
    fn index(mut self, index: usize) -> Self {
        self.steps[self.len] = Step::Index(index);
        self.len += 1;
        self
    }
    fn trail(&self) -> Trail<'_> {
        Trail::Base(&self.steps[..self.len])
    }
    fn site(&self) -> stage_storage::Site<'_> {
        let index = match self.steps[..self.len] {
            [Step::Key("semantic_graph"), Step::Key("nodes"), Step::Index(index), ..] => index,
            _ => 0,
        };
        stage_storage::Site::new(self.stage, index, "timed_model", self.trail())
    }
}
impl From<&Path> for Path {
    fn from(path: &Path) -> Self {
        *path
    }
}
fn node_path(position: usize) -> Path {
    Path::root()
        .key("semantic_graph")
        .key("nodes")
        .index(position)
}
// The first malformed position stays on the caller stack until the final
// closed-schema remapping is known; no intermediate refusal is allocated.
enum WireFailure {
    Malformed,
    Storage(ValidationFailure),
}
impl From<ValidationFailure> for WireFailure {
    fn from(failure: ValidationFailure) -> Self {
        Self::Storage(failure)
    }
}
fn malformed(at: impl Into<Path>, failure_at: &mut Path) -> WireFailure {
    *failure_at = at.into();
    WireFailure::Malformed
}

/// The selected model of a package identity.
pub(super) trait ModelLookup {
    fn model(&self, identity: &str) -> Option<&DomainModel>;
}

impl ModelLookup for SortedTable<&str, &DomainModel> {
    fn model(&self, identity: &str) -> Option<&DomainModel> {
        self.get(&identity).copied()
    }
}

/// A source Time has a declared nominal body; a selected model Time is
/// identified by its FCD declaration and has no declaration or body terms.
#[ix_trace_rs::string_edge]
pub(super) fn is_base_time_dimension<Body>(
    node: &super::CheckedSemanticNodeV2<Body>,
    term: Option<&CheckedTerm>,
    models: &impl ModelLookup,
) -> bool {
    match node.owner.as_ref() {
        Some(CheckedNodeOwner::Model {
            identity,
            node: fcd_id,
        }) => {
            node.declaration.is_none()
                && models
                    .model(identity.as_ref())
                    .and_then(|model| model.dimensions.get(fcd_id))
                    .is_some_and(|dimension| dimension.name.as_ref() == "Time" && dimension.base)
        }
        Some(CheckedNodeOwner::Source { .. }) => {
            matches!(term,
                Some(CheckedTerm::NominalBody(body))
                    if matches!(body.kind(),
                        super::identity::NominalBodyKind::Dimension { base: true, .. }))
                && node
                    .declaration
                    .as_ref()
                    .and_then(|declaration| declaration.qualified_name.last())
                    .is_some_and(|name| name.as_ref() == "Time")
        }
        _ => false,
    }
}

fn aggregate<'a>(
    value: TermNode<'a>,
    at: &Path,
    budget: &mut NativeJoinBudget,
    site: Site,
    failure_at: &mut Path,
) -> Result<Vec<TermNode<'a>>, WireFailure> {
    if !value.exact_members(&["term", "members"])
        || value.kind() != Some(super::BodyTerm::Aggregate)
    {
        return Err(malformed(at, failure_at));
    }
    let items = value
        .get("members")
        .and_then(TermNode::items)
        .ok_or_else(|| malformed(at.key("members"), failure_at))?;
    let mut members = Vec::new();
    read_charge::reserve(budget, site, &mut members, items.len())?;
    members.extend(items);
    Ok(members)
}

fn bindings<'a>(
    value: TermNode<'a>,
    names: &[&str],
    at: &Path,
    budget: &mut NativeJoinBudget,
    site: Site,
    failure_at: &mut Path,
) -> Result<Vec<(TermNode<'a>, Path)>, WireFailure> {
    let members = aggregate(value, at, budget, site, failure_at)?;
    if members.len() != names.len() {
        return Err(malformed(at.key("members"), failure_at));
    }
    let mut result = Vec::new();
    read_charge::reserve(budget, site, &mut result, names.len())?;
    for (index, (member, name)) in members.into_iter().zip(names).enumerate() {
        let member_at = at.key("members").index(index);
        let binding = match member.view() {
            Some(super::TermView::Binding {
                name: actual,
                value,
                ..
            }) if actual == *name => (value, member_at.key("value")),
            _ => return Err(malformed(member_at, failure_at)),
        };
        result.push(binding);
    }
    Ok(result)
}

/// Reads a timed-clause shape while retaining `point_anchor` for the semantic
/// step. Its location and target are checked after the ordinary operation
/// anchor join, so misplaced or cross-operation anchors receive the timed
/// reference refusal rather than a wire-shape refusal.
fn bindings_with_point_anchor<'a>(
    value: TermNode<'a>,
    names: &[&str],
    at: &Path,
    budget: &mut NativeJoinBudget,
    site: Site,
    failure_at: &mut Path,
) -> Result<Vec<(TermNode<'a>, Path)>, WireFailure> {
    let members = aggregate(value, at, budget, site, failure_at)?;
    let mut result = Vec::new();
    read_charge::reserve(budget, site, &mut result, names.len())?;
    let mut expected = 0;
    for (index, member) in members.into_iter().enumerate() {
        let member_at = at.key("members").index(index);
        let Some(super::TermView::Binding { name, value, .. }) = member.view() else {
            return Err(malformed(member_at, failure_at));
        };
        if super::TermBindingName::from_wire(name) == super::TermBindingName::PointAnchor {
            reference(value, &member_at.key("value"), failure_at)?;
            continue;
        }
        if names.get(expected).copied() != Some(name) {
            return Err(malformed(member_at, failure_at));
        }
        result.push((value, member_at.key("value")));
        expected += 1;
    }
    if expected != names.len() {
        return Err(malformed(at.key("members"), failure_at));
    }
    Ok(result)
}

fn possible_binding_value<'a>(value: &TermNode<'a>) -> Option<TermNode<'a>> {
    value.get("value")
}

#[ix_trace_rs::string_edge]
fn reference(value: TermNode<'_>, at: &Path, failure_at: &mut Path) -> Result<(), WireFailure> {
    match value.view() {
        Some(super::TermView::Reference { .. }) => Ok(()),
        _ => Err(malformed(at, failure_at)),
    }
}

fn literal<'a>(
    value: TermNode<'a>,
    kind: &str,
    at: &Path,
    failure_at: &mut Path,
) -> Result<TermNode<'a>, WireFailure> {
    match value.view() {
        Some(super::TermView::Literal {
            value_kind, value, ..
        }) if Some(value_kind) == LiteralKind::from_wire(kind) => Ok(value),
        _ => Err(malformed(at, failure_at)),
    }
}

fn text<'a>(value: TermNode<'a>, at: &Path, failure_at: &mut Path) -> Result<&'a str, WireFailure> {
    literal(value, "text", at, failure_at)?
        .as_str()
        .ok_or_else(|| malformed(at.key("value"), failure_at))
}

fn word(
    value: TermNode<'_>,
    words: &[&str],
    at: &Path,
    failure_at: &mut Path,
) -> Result<(), WireFailure> {
    if words.contains(&text(value, at, failure_at)?) {
        Ok(())
    } else {
        Err(malformed(at.key("value"), failure_at))
    }
}

fn integer(value: TermNode<'_>, at: &Path, failure_at: &mut Path) -> Result<(), WireFailure> {
    if literal(value, "integer", at, failure_at)?
        .as_u64()
        .is_some()
    {
        Ok(())
    } else {
        Err(malformed(at.key("value"), failure_at))
    }
}

struct ExactMagnitude<'a> {
    numerator: &'a str,
    denominator: &'a str,
    zero: bool,
}

impl<'a> ExactMagnitude<'a> {
    #[ix_trace_rs::string_edge]
    fn from_wire(spelling: &'a str) -> Option<Self> {
        let natural = |s: &str| {
            s == "0"
                || s.as_bytes()
                    .first()
                    .is_some_and(|c| matches!(c, b'1'..=b'9'))
                    && s.bytes().all(|c| c.is_ascii_digit())
        };
        let (numerator, denominator) = spelling.split_once('/').unwrap_or((spelling, "1"));
        (natural(numerator) && natural(denominator) && denominator != "0").then_some(Self {
            numerator,
            denominator,
            zero: numerator == "0",
        })
    }
}

fn magnitude(
    value: TermNode<'_>,
    kind: &str,
    at: &Path,
    failure_at: &mut Path,
) -> Result<(), WireFailure> {
    let Some(spelling) = literal(value, kind, at, failure_at)?.as_str() else {
        return Err(malformed(at.key("value"), failure_at));
    };
    if ExactMagnitude::from_wire(spelling).is_some() {
        Ok(())
    } else {
        Err(malformed(at.key("value"), failure_at))
    }
}

fn references(
    value: TermNode<'_>,
    at: &Path,
    budget: &mut NativeJoinBudget,
    site: Site,
    failure_at: &mut Path,
) -> Result<(), WireFailure> {
    for (index, member) in aggregate(value, at, budget, site, failure_at)?
        .into_iter()
        .enumerate()
    {
        reference(member, &at.key("members").index(index), failure_at)?;
    }
    Ok(())
}

fn path(
    value: TermNode<'_>,
    at: &Path,
    budget: &mut NativeJoinBudget,
    site: Site,
    failure_at: &mut Path,
) -> Result<(), WireFailure> {
    let steps = aggregate(value, at, budget, site, failure_at)?;
    if steps.is_empty() {
        return Err(malformed(at.key("members"), failure_at));
    }
    for (index, step) in steps.iter().copied().enumerate() {
        let step_at = at.key("members").index(index);
        let members = aggregate(step, &step_at, budget, site, failure_at)?;
        let kind_at = step_at.key("members").index(0).key("value");
        let kind = members
            .first()
            .and_then(possible_binding_value)
            .ok_or_else(|| malformed(step_at, failure_at))?;
        match PathStepKind::from_wire(text(kind, &kind_at, failure_at)?) {
            Some(PathStepKind::Field) => {
                let b = bindings(step, &["kind", "name"], &step_at, budget, site, failure_at)?;
                text(b[1].0, &b[1].1, failure_at)?;
            }
            Some(PathStepKind::Tuple) => {
                let b = bindings(step, &["kind", "index"], &step_at, budget, site, failure_at)?;
                integer(b[1].0, &b[1].1, failure_at)?;
            }
            Some(PathStepKind::Union) => {
                let b = bindings(step, &["kind", "case"], &step_at, budget, site, failure_at)?;
                text(b[1].0, &b[1].1, failure_at)?;
            }
            Some(PathStepKind::Slot) => {
                let b = bindings(
                    step,
                    &["kind", "collection", "selector", "minimum", "maximum"],
                    &step_at,
                    budget,
                    site,
                    failure_at,
                )?;
                word(
                    b[1].0,
                    &["sequence", "map", "set", "bag", "ordered_set"],
                    &b[1].1,
                    failure_at,
                )?;
                if matches!(b[2].0.view(), Some(super::TermView::Reference { .. })) {
                    reference(b[2].0, &b[2].1, failure_at)?;
                } else {
                    integer(b[2].0, &b[2].1, failure_at)?;
                }
                integer(b[3].0, &b[3].1, failure_at)?;
                if matches!(
                    b[4].0.view(),
                    Some(super::TermView::Literal {
                        value_kind: LiteralKind::Text,
                        ..
                    })
                ) {
                    word(b[4].0, &["unbounded"], &b[4].1, failure_at)?;
                } else {
                    integer(b[4].0, &b[4].1, failure_at)?;
                }
            }
            _ => return Err(malformed(kind_at.key("value"), failure_at)),
        }
    }
    Ok(())
}

/// Validate the complete closed outer record and its ordered nested body.
#[ix_trace_rs::string_edge]
pub(super) fn check_wire(
    node: &CheckedSemanticNodeV2,
    form: TimedModelForm,
    position: usize,
    budget: &mut NativeJoinBudget,
) -> Result<(), ValidationFailure> {
    let mut failure_at = node_path(position);
    check_wire_shape(node, form, position, budget, &mut failure_at).map_err(|failure| match failure
    {
        WireFailure::Storage(failure) => failure,
        WireFailure::Malformed => stage_storage::refuse(
            &mut WorkMeter::over(budget),
            &failure_at.site(),
            Refusal::new(CheckedPackageRefusalCode::MalformedWire, failure_at.trail()),
        ),
    })
}

/// The closed `clock_predicate` expression (FSpec FR-322 "Clock-reading
/// predicate expression"): one `parts` binding, each part a `predicate`
/// reference followed by bare references, and no declaration. A body defect
/// refuses at the node's `body`.
#[implements("FR-038-AC-648")]
pub(super) fn check_clock_predicate_wire(
    node: &CheckedSemanticNodeV2,
    position: usize,
    budget: &mut NativeJoinBudget,
) -> Result<(), ValidationFailure> {
    let site = Site::new(
        super::PackageReadStage::WireChecks,
        position,
        "clock_predicate",
    );
    let mut at = node_path(position);
    at.stage = super::PackageReadStage::WireChecks;
    let outcome = if node.declaration.is_some() {
        Err((at.key("declaration"), WireFailure::Malformed))
    } else {
        let body_at = at.key("body");
        clock_predicate_shape(node, &body_at, budget, site).map_err(|failure| (body_at, failure))
    };
    outcome.map_err(|(at, failure)| match failure {
        WireFailure::Storage(failure) => failure,
        WireFailure::Malformed => stage_storage::refuse(
            &mut WorkMeter::over(budget),
            &at.site(),
            Refusal::new(CheckedPackageRefusalCode::MalformedWire, at.trail()),
        ),
    })
}

#[ix_trace_rs::string_edge]
fn clock_predicate_shape(
    node: &CheckedSemanticNodeV2,
    body_at: &Path,
    budget: &mut NativeJoinBudget,
    site: Site,
) -> Result<(), WireFailure> {
    // The caller reports one locus for every body defect.
    let mut ignored = *body_at;
    let failure_at = &mut ignored;
    let b = bindings(
        TermNode::of(&node.body),
        &["parts"],
        body_at,
        budget,
        site,
        failure_at,
    )?;
    let parts = aggregate(b[0].0, &b[0].1, budget, site, failure_at)?;
    if parts.is_empty() {
        return Err(WireFailure::Malformed);
    }
    for part in parts {
        let members = aggregate(part, body_at, budget, site, failure_at)?;
        let [first, constraints @ ..] = members.as_slice() else {
            return Err(WireFailure::Malformed);
        };
        match first.view() {
            Some(super::TermView::Binding {
                name: "predicate",
                value,
                ..
            }) => reference(value, body_at, failure_at)?,
            _ => return Err(WireFailure::Malformed),
        }
        if constraints.is_empty() {
            return Err(WireFailure::Malformed);
        }
        for constraint in constraints {
            reference(*constraint, body_at, failure_at)?;
        }
    }
    Ok(())
}

#[ix_trace_rs::string_edge]
#[implements("FSpec-FR-322-AC-568", "FSpec-FR-322-AC-569")]
fn check_wire_shape(
    node: &CheckedSemanticNodeV2,
    form: TimedModelForm,
    position: usize,
    budget: &mut NativeJoinBudget,
    failure_at: &mut Path,
) -> Result<(), WireFailure> {
    let site = Site::new(super::PackageReadStage::WireChecks, position, "timed_model");
    let mut at = node_path(position);
    at.stage = super::PackageReadStage::WireChecks;
    if node.recursion_group.is_some() {
        return Err(malformed(at.key("recursion_group"), failure_at));
    }
    let root = form == TimedModelForm::Model;
    if root {
        if node.owner.is_none() || node.declaration.is_none() {
            return Err(malformed(at, failure_at));
        }
        if node.occurrences.len() != 1 {
            return Err(malformed(at.key("occurrences"), failure_at));
        }
    } else {
        if node.owner.is_some() {
            return Err(malformed(at.key("owner"), failure_at));
        }
        if node.declaration.is_some() {
            return Err(malformed(at.key("declaration"), failure_at));
        }
        if node.occurrences.is_empty() {
            return Err(malformed(at.key("occurrences"), failure_at));
        }
    }
    let role = if root {
        CheckedOccurrenceRole::Declaration
    } else {
        CheckedOccurrenceRole::Expression
    };
    for (index, occurrence) in node.occurrences.iter().enumerate() {
        if occurrence.role != role {
            return Err(malformed(
                at.key("occurrences").index(index).key("role"),
                failure_at,
            ));
        }
    }
    let body_at = at.key("body");
    let body = TermNode::of(&node.body);
    match form {
        TimedModelForm::Model => {
            let b = bindings(
                body,
                &[
                    "model",
                    "time_dimension",
                    "source",
                    "clock_places",
                    "resets",
                    "guards",
                    "invariants",
                    "urgencies",
                    "constraints",
                ],
                &body_at,
                budget,
                site,
                failure_at,
            )?;
            reference(b[0].0, &b[0].1, failure_at)?;
            reference(b[1].0, &b[1].1, failure_at)?;
            reference(b[2].0, &b[2].1, failure_at)?;
            for (value, at) in &b[3..] {
                references(*value, at, budget, site, failure_at)?;
            }
        }
        TimedModelForm::Source => {
            let members = aggregate(body, &body_at, budget, site, failure_at)?;
            let kind_at = body_at.key("members").index(0).key("value");
            let kind = members
                .first()
                .and_then(possible_binding_value)
                .ok_or_else(|| malformed(body_at, failure_at))?;
            match TimeSourceKind::from_wire(text(kind, &kind_at, failure_at)?) {
                Some(TimeSourceKind::Dense) => {
                    let b = bindings(body, &["kind", "unit"], &body_at, budget, site, failure_at)?;
                    reference(b[1].0, &b[1].1, failure_at)?;
                }
                Some(TimeSourceKind::Tick) => {
                    let b = bindings(
                        body,
                        &["kind", "unit", "model", "operation", "period"],
                        &body_at,
                        budget,
                        site,
                        failure_at,
                    )?;
                    reference(b[1].0, &b[1].1, failure_at)?;
                    reference(b[2].0, &b[2].1, failure_at)?;
                    reference(b[3].0, &b[3].1, failure_at)?;
                    magnitude(b[4].0, "rational", &b[4].1, failure_at)?;
                }
                _ => return Err(malformed(kind_at.key("value"), failure_at)),
            }
        }
        TimedModelForm::Place => {
            let b = bindings(
                body,
                &["model", "path", "resolved_path"],
                &body_at,
                budget,
                site,
                failure_at,
            )
            .map_err(|failure| match failure {
                WireFailure::Malformed => malformed(body_at, failure_at),
                other => other,
            })?;
            reference(b[0].0, &b[0].1, failure_at)?;
            path(b[1].0, &b[1].1, budget, site, failure_at)?;
            let rows = aggregate(b[2].0, &b[2].1, budget, site, failure_at)?;
            for (index, row) in rows.iter().copied().enumerate() {
                let row_at = b[2].1.key("members").index(index);
                let fields = bindings(
                    row,
                    &[
                        "path_step",
                        "declaring_type",
                        "member_identity",
                        "member_type",
                        "collection_kind",
                        "minimum",
                        "maximum",
                    ],
                    &row_at,
                    budget,
                    site,
                    failure_at,
                )?;
                integer(fields[0].0, &fields[0].1, failure_at)?;
                for (value, at) in &fields[1..] {
                    text(*value, at, failure_at)?;
                }
            }
        }
        TimedModelForm::Reset => {
            let members = aggregate(body, &body_at, budget, site, failure_at)?;
            let kind_at = body_at.key("members").index(0).key("value");
            let kind = members
                .first()
                .and_then(possible_binding_value)
                .ok_or_else(|| malformed(body_at, failure_at))?;
            match text(kind, &kind_at, failure_at)? {
                "place" => {
                    let b = bindings_with_point_anchor(
                        body,
                        &[
                            "kind",
                            "operation",
                            "place",
                            "owner",
                            "slots",
                            "binders",
                            "condition",
                            "value",
                        ],
                        &body_at,
                        budget,
                        site,
                        failure_at,
                    )
                    .map_err(|failure| match failure {
                        WireFailure::Malformed => malformed(body_at, failure_at),
                        other => other,
                    })?;
                    reference(b[1].0, &b[1].1, failure_at)?;
                    reference(b[2].0, &b[2].1, failure_at)?;
                    reference(b[3].0, &b[3].1, failure_at)?;
                    references(b[4].0, &b[4].1, budget, site, failure_at)?;
                    references(b[5].0, &b[5].1, budget, site, failure_at)?;
                    reference(b[6].0, &b[6].1, failure_at)?;
                    magnitude(b[7].0, "quantity", &b[7].1, failure_at)?;
                }
                "parameter" => {
                    let b = bindings_with_point_anchor(
                        body,
                        &["kind", "operation", "parameter", "value"],
                        &body_at,
                        budget,
                        site,
                        failure_at,
                    )
                    .map_err(|failure| match failure {
                        WireFailure::Malformed => malformed(body_at, failure_at),
                        other => other,
                    })?;
                    reference(b[1].0, &b[1].1, failure_at)?;
                    text(b[2].0, &b[2].1, failure_at)?;
                    magnitude(b[3].0, "quantity", &b[3].1, failure_at)?;
                }
                _ => return Err(malformed(kind_at.key("value"), failure_at)),
            }
        }
        TimedModelForm::Guard => {
            let b = bindings_with_point_anchor(
                body,
                &["operation", "parts"],
                &body_at,
                budget,
                site,
                failure_at,
            )?;
            reference(b[0].0, &b[0].1, failure_at)?;
            let parts = aggregate(b[1].0, &b[1].1, budget, site, failure_at)?;
            if parts.is_empty() {
                return Err(malformed(body_at, failure_at));
            }
            scoped_guards::wire(&parts, &body_at, budget, site, failure_at)?;
            for (index, part) in parts.iter().enumerate() {
                let at = b[1].1.key("members").index(index);
                if scoped_guards::wire_families(*part).is_some() {
                    continue;
                }
                let members = aggregate(*part, &at, budget, site, failure_at)?;
                if members.len() < 2 {
                    return Err(malformed(body_at, failure_at));
                }
                // A part starts with its predicate, may bind quantified slots, then names constraints.
                let first_at = at.key("members").index(0);
                let predicate = match members[0].view() {
                    Some(super::TermView::Binding {
                        name: "predicate",
                        value,
                        ..
                    }) => value,
                    _ => return Err(malformed(first_at, failure_at)),
                };
                reference(predicate, &first_at.key("value"), failure_at)?;
                let first_constraint = match members.get(1).and_then(|member| member.view()) {
                    Some(super::TermView::Binding {
                        name: "binders",
                        value,
                        ..
                    }) => {
                        let binders_at = at.key("members").index(1).key("value");
                        if aggregate(value, &binders_at, budget, site, failure_at)?.is_empty() {
                            return Err(malformed(binders_at.key("members"), failure_at));
                        }
                        references(value, &binders_at, budget, site, failure_at)?;
                        match members.get(2).and_then(|member| member.view()) {
                            Some(super::TermView::Binding {
                                name: "quantifier",
                                value,
                                ..
                            }) => {
                                let quantifier_at = at.key("members").index(2).key("value");
                                if let Err(failure) =
                                    word(value, &["each", "some"], &quantifier_at, failure_at)
                                {
                                    return Err(match failure {
                                        WireFailure::Malformed => malformed(at, failure_at),
                                        other => other,
                                    });
                                }
                                3
                            }
                            _ => 2,
                        }
                    }
                    _ => 1,
                };
                if members.len() <= first_constraint {
                    return Err(malformed(body_at, failure_at));
                }
                for (reference_index, member) in members.iter().enumerate().skip(first_constraint) {
                    reference(
                        *member,
                        &at.key("members").index(reference_index),
                        failure_at,
                    )?;
                }
            }
        }
        TimedModelForm::Invariant => {
            let members = aggregate(body, &body_at, budget, site, failure_at)?;
            let quantified = matches!(
                members.get(1).and_then(|member| member.view()),
                Some(super::TermView::Binding {
                    name: "binders",
                    ..
                })
            );
            let b = if quantified {
                bindings_with_point_anchor(
                    body,
                    &["predicate", "binders", "bounds"],
                    &body_at,
                    budget,
                    site,
                    failure_at,
                )?
            } else {
                bindings_with_point_anchor(
                    body,
                    &["predicate", "bounds"],
                    &body_at,
                    budget,
                    site,
                    failure_at,
                )?
            };
            reference(b[0].0, &b[0].1, failure_at)?;
            if quantified {
                if aggregate(b[1].0, &b[1].1, budget, site, failure_at)?.is_empty() {
                    return Err(malformed(b[1].1.key("members"), failure_at));
                }
                references(b[1].0, &b[1].1, budget, site, failure_at)?;
            }
            let bounds_index = if quantified { 2 } else { 1 };
            let bounds = aggregate(
                b[bounds_index].0,
                &b[bounds_index].1,
                budget,
                site,
                failure_at,
            )?;
            if bounds.is_empty() {
                return Err(malformed(body_at, failure_at));
            }
            for (index, member) in bounds.iter().enumerate() {
                reference(
                    *member,
                    &b[bounds_index].1.key("members").index(index),
                    failure_at,
                )?;
            }
        }
        TimedModelForm::Urgency => {
            let members = aggregate(body, &body_at, budget, site, failure_at)?;
            let kind_at = body_at.key("members").index(0).key("value");
            let kind = members
                .first()
                .and_then(possible_binding_value)
                .ok_or_else(|| malformed(body_at, failure_at))?;
            match UrgencyKind::from_wire(text(kind, &kind_at, failure_at)?) {
                Some(UrgencyKind::When) => {
                    let b = bindings_with_point_anchor(
                        body,
                        &["kind", "predicate"],
                        &body_at,
                        budget,
                        site,
                        failure_at,
                    )?;
                    reference(b[1].0, &b[1].1, failure_at)?;
                }
                Some(UrgencyKind::Operation) => {
                    let b = bindings_with_point_anchor(
                        body,
                        &["kind", "model", "operation_name"],
                        &body_at,
                        budget,
                        site,
                        failure_at,
                    )?;
                    reference(b[1].0, &b[1].1, failure_at)?;
                    text(b[2].0, &b[2].1, failure_at)?;
                }
                _ => return Err(malformed(kind_at.key("value"), failure_at)),
            }
        }
        TimedModelForm::Constraint => {
            let members = aggregate(body, &body_at, budget, site, failure_at)?;
            let kind_at = body_at.key("members").index(0).key("value");
            let kind = members
                .first()
                .and_then(possible_binding_value)
                .ok_or_else(|| malformed(body_at, failure_at))?;
            match text(kind, &kind_at, failure_at)? {
                "place" => {
                    let b = bindings_with_point_anchor(
                        body,
                        &["kind", "place", "owner", "slots", "comparison", "bound"],
                        &body_at,
                        budget,
                        site,
                        failure_at,
                    )?;
                    reference(b[1].0, &b[1].1, failure_at)?;
                    reference(b[2].0, &b[2].1, failure_at)?;
                    references(b[3].0, &b[3].1, budget, site, failure_at)?;
                    word(b[4].0, &["lt", "le", "eq", "ge", "gt"], &b[4].1, failure_at).map_err(
                        |failure| match failure {
                            WireFailure::Malformed => malformed(body_at, failure_at),
                            other => other,
                        },
                    )?;
                    magnitude(b[5].0, "quantity", &b[5].1, failure_at)?;
                }
                "parameter" => {
                    let b = bindings_with_point_anchor(
                        body,
                        &["kind", "operation", "parameter", "comparison", "bound"],
                        &body_at,
                        budget,
                        site,
                        failure_at,
                    )?;
                    reference(b[1].0, &b[1].1, failure_at)?;
                    text(b[2].0, &b[2].1, failure_at)?;
                    word(b[3].0, &["lt", "le", "eq", "ge", "gt"], &b[3].1, failure_at).map_err(
                        |failure| match failure {
                            WireFailure::Malformed => malformed(body_at, failure_at),
                            other => other,
                        },
                    )?;
                    magnitude(b[4].0, "quantity", &b[4].1, failure_at)?;
                }
                _ => return Err(malformed(kind_at.key("value"), failure_at)),
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum WorkAt<'a> {
    Fixed(Path),
    Legacy(stage_storage::Site<'a>),
    Scoped(stage_storage::Site<'a>),
}
impl From<Path> for WorkAt<'_> {
    fn from(path: Path) -> Self {
        Self::Fixed(path)
    }
}
impl From<&Path> for WorkAt<'_> {
    fn from(path: &Path) -> Self {
        Self::Fixed(*path)
    }
}
impl<'a> From<stage_storage::Site<'a>> for WorkAt<'a> {
    fn from(site: stage_storage::Site<'a>) -> Self {
        Self::Legacy(site)
    }
}
#[implements("FR-038-AC-26", "FR-038-AC-508")]
fn work<'a>(
    meter: &mut WorkMeter,
    at: impl Into<WorkAt<'a>>,
    amount: u64,
) -> Result<(), ValidationFailure> {
    match at.into() {
        WorkAt::Fixed(at) => super::natural::work_at(meter, at.site(), amount),
        WorkAt::Scoped(at) => stage_storage::work(meter, &at, amount),
        WorkAt::Legacy(at) => super::natural::work_at(meter, at, amount),
    }
}

use super::{
    CheckedFrameModification, CheckedNodeKind, CompositeTypeForm, ExpressionForm, ScalarTypeForm,
    StateForm, TemporalForm, TemporalProfile, ValueForm, WorkMeter,
};
use crate::checked_package::shared::CheckedPackageRefusalCause;
use ix_trace_rs::implements;
use std::cmp::Ordering;

fn typed_members(term: &CheckedTerm) -> &[CheckedTerm] {
    match term {
        CheckedTerm::Aggregate { members, .. } => members,
        CheckedTerm::OperationAnchorBody(body) => &body.members,
        _ => &[],
    }
}

fn bound(term: &CheckedTerm, index: usize) -> Option<&CheckedTerm> {
    match typed_members(term).get(index)? {
        CheckedTerm::Binding { value, .. } => Some(value),
        _ => None,
    }
}

fn typed_target(term: &CheckedTerm) -> Option<&CheckedNodeId> {
    match term {
        CheckedTerm::Reference { target } => Some(target),
        _ => None,
    }
}

fn spelling(term: &CheckedTerm) -> Option<&str> {
    match term {
        CheckedTerm::Literal { value, .. } => value.as_str(),
        _ => None,
    }
}

fn integer_value(term: &CheckedTerm) -> Option<u64> {
    match term {
        CheckedTerm::Literal {
            value_kind: LiteralKind::Integer,
            value,
            ..
        } => value.as_u64(),
        _ => None,
    }
}

/// Whether the integer or text literal `term` spells `text`; a term that
/// is neither (or an integer past `u64`) spells nothing.
fn scalar_matches(term: Option<&CheckedTerm>, text: Option<&str>) -> bool {
    match term {
        Some(CheckedTerm::Literal {
            value_kind: LiteralKind::Integer,
            value,
            ..
        }) => match value.as_u64() {
            Some(number) => text.is_some_and(|text| decimal_is(text, number)),
            None => text.is_none(),
        },
        Some(CheckedTerm::Literal {
            value_kind: LiteralKind::Text,
            value,
            ..
        }) => value.as_str() == text,
        _ => text.is_none(),
    }
}

/// Whether `text` is `number` in decimal, compared without rendering it.
fn decimal_is(text: &str, number: u64) -> bool {
    let mut digits = [0_u8; 20];
    let mut at = digits.len();
    let mut rest = number;
    loop {
        at -= 1;
        digits[at] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    text.as_bytes() == &digits[at..]
}

/// Whether `text` is the concatenation of `parts`, compared without
/// building it.
fn concat_is(text: &str, parts: &[&str]) -> bool {
    let mut rest = text;
    for part in parts {
        match rest.strip_prefix(part) {
            Some(after) => rest = after,
            None => return false,
        }
    }
    rest.is_empty()
}

/// A qualified name written with `/` between its parts.
struct Slashed<'a>(&'a [Box<str>]);

impl std::fmt::Display for Slashed<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (at, part) in self.0.iter().enumerate() {
            if at > 0 {
                formatter.write_str("/")?;
            }
            formatter.write_str(part)?;
        }
        Ok(())
    }
}

fn text_member(term: &CheckedTerm, index: usize) -> Option<&str> {
    bound(term, index).and_then(spelling)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PathStepKind {
    Field,
    Tuple,
    Union,
    Slot,
}

enum TimeSourceKind {
    Dense,
    Tick,
}

impl TimeSourceKind {
    #[ix_trace_rs::string_edge]
    fn from_wire(value: &str) -> Option<Self> {
        match value {
            "dense" => Some(Self::Dense),
            "tick" => Some(Self::Tick),
            _ => None,
        }
    }
}

enum UrgencyKind {
    When,
    Operation,
}

impl UrgencyKind {
    #[ix_trace_rs::string_edge]
    fn from_wire(value: &str) -> Option<Self> {
        match value {
            "when" => Some(Self::When),
            "operation" => Some(Self::Operation),
            _ => None,
        }
    }
}

impl PathStepKind {
    #[ix_trace_rs::string_edge]
    fn from_wire(value: &str) -> Option<Self> {
        match value {
            "field" => Some(Self::Field),
            "tuple" => Some(Self::Tuple),
            "union" => Some(Self::Union),
            "slot" => Some(Self::Slot),
            _ => None,
        }
    }
}

fn path_step_kind(step: &CheckedTerm) -> Option<PathStepKind> {
    text_member(step, 0).and_then(PathStepKind::from_wire)
}

/// Borrowed selector type nodes from a validated place path.
pub(super) struct PlaceSelectors<'a> {
    steps: &'a [CheckedTerm],
    len: usize,
}
impl PlaceSelectors<'_> {
    pub(super) fn len(&self) -> usize {
        self.len
    }
    pub(super) fn iter(&self) -> impl Iterator<Item = &CheckedNodeId> {
        self.steps
            .iter()
            .filter(|step| path_step_kind(step) == Some(PathStepKind::Slot))
            .filter_map(|step| bound(step, 2).and_then(typed_target))
    }
}

/// The selected model and selector type nodes of an already validated place template.
pub(super) fn place_template(place: &CheckedTerm) -> Option<(&CheckedNodeId, PlaceSelectors<'_>)> {
    let model = bound(place, 0).and_then(typed_target)?;
    let steps = bound(place, 1).map(typed_members)?;
    let mut len = 0;
    for step in steps
        .iter()
        .filter(|step| path_step_kind(step) == Some(PathStepKind::Slot))
    {
        bound(step, 2).and_then(typed_target)?;
        len += 1;
    }
    Some((model, PlaceSelectors { steps, len }))
}

enum RenderedCollectionType<'a> {
    Map(&'a str),
    OtherCollection(&'a str, &'static str),
    Other,
}

impl<'a> RenderedCollectionType<'a> {
    #[ix_trace_rs::string_edge]
    fn from_wire(text: &'a str) -> Self {
        if let Some(inner) = text.strip_prefix("Map<").and_then(|s| s.strip_suffix('>')) {
            return Self::Map(inner);
        }
        for (prefix, kind) in [
            ("Sequence<", "sequence"),
            ("Set<", "set"),
            ("Bag<", "bag"),
            ("OrderedSet<", "ordered_set"),
        ] {
            if let Some(inner) = text.strip_prefix(prefix).and_then(|s| s.strip_suffix('>')) {
                return Self::OtherCollection(inner, kind);
            }
        }
        Self::Other
    }
}

/// The rendered type of a declared field. The element's own rendering comes
/// from `render`; each wrapper around it is written into a block charged
/// first.
fn declared_field_type(
    field: &FieldDecl,
    render: impl FnOnce(&SelectedTypeRef) -> Option<String>,
    meter: &mut WorkMeter,
) -> Result<Option<String>, ValidationFailure> {
    let Some(element) = field.slot.type_ref.as_ref().and_then(render) else {
        return Ok(None);
    };
    let multiplicity = field.slot.multiplicity;
    let optional_clock_element = field.optional
        && matches!(
            field.slot.type_ref.as_ref(),
            Some(SelectedTypeRef::Native(
                super::model_members::NativeTypeRef::Clock
            ))
        )
        && (multiplicity.lower, multiplicity.upper) != (1, Some(1));
    let element = if optional_clock_element {
        meter
            .formatted(format_args!("Option<{element}>"))?
            .into_string()
    } else {
        element
    };
    let value = if (multiplicity.lower, multiplicity.upper) == (1, Some(1)) {
        element
    } else {
        let kind = match CollectionKind::of(multiplicity.ordered, multiplicity.unique) {
            CollectionKind::Set => "Set",
            CollectionKind::Bag => "Bag",
            CollectionKind::Sequence => "Sequence",
            CollectionKind::OrderedSet => "OrderedSet",
        };
        meter
            .formatted(format_args!("{kind}<{element}>"))?
            .into_string()
    };
    Ok(Some(if field.optional && !optional_clock_element {
        meter
            .formatted(format_args!("Option<{value}>"))?
            .into_string()
    } else {
        value
    }))
}

#[ix_trace_rs::string_edge]
fn terminal_clock(value: &str) -> bool {
    let inner = value
        .strip_prefix("Option<")
        .and_then(|value| value.strip_suffix('>'))
        .unwrap_or(value);
    inner == "ix://filament/native/Clock"
}

#[ix_trace_rs::string_edge]
#[implements("FR-038-AC-335")]
fn selector_fits(
    parent_type: &str,
    collection: &str,
    member_type: &str,
    selector_kind: Option<CheckedNodeKind>,
) -> bool {
    match RenderedCollectionType::from_wire(parent_type) {
        RenderedCollectionType::Map(inner) if collection == "map" => {
            inner.split_once(", ").is_some_and(|(key, value)| {
                value == member_type
                    && matches!(
                        (key, selector_kind),
                        (
                            "Text",
                            Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Text))
                        ) | (
                            "String",
                            Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Text))
                        ) | (
                            "Integer",
                            Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Integer))
                        ) | (
                            "Boolean",
                            Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean))
                        ) | (
                            "UUID",
                            Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Uuid))
                        ) | (
                            "Timestamp",
                            Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Timestamp)),
                        ) | (
                            "Bytes",
                            Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Bytes))
                        )
                    )
            })
        }
        RenderedCollectionType::OtherCollection(inner, kind) if collection == kind => {
            inner == member_type
                && selector_kind == Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Integer))
        }
        _ => false,
    }
}

#[ix_trace_rs::string_edge]
fn check_resolved_path(
    graph: &Graph<'_>,
    position: usize,
    place: &CheckedTerm,
    root_model: usize,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    use CheckedPackageRefusalCause as Cause;
    let rows_at = binding_at(position, 2);
    let steps = bound(place, 1).map(typed_members).unwrap_or_default();
    let rows = bound(place, 2).map(typed_members).unwrap_or_default();
    let fail =
        |meter: &mut WorkMeter, at| graph.issue(meter, position, Cause::MalformedClockPlace, at);
    if steps.first().and_then(path_step_kind) == Some(PathStepKind::Slot) {
        return Err(fail(
            meter,
            node_path(position).key("body").key("members").index(1),
        ));
    }
    if rows.len() != steps.len() {
        return Err(fail(meter, rows_at.key("members")));
    }
    let model_node = &graph.nodes[root_model];
    let source_identity = source_place::source_root_identity(model_node);
    let model_name: Option<Word<'_>> = if let Some(identity) = source_identity {
        source_place::root_rendering(model_node, identity, meter)?
    } else {
        match model_node.declaration.as_ref() {
            Some(declaration) => Some(match declaration.qualified_name.as_slice() {
                [only] => Word::Borrowed(only),
                parts => Word::Owned(meter.formatted(format_args!("{}", Slashed(parts)))?),
            }),
            None => match model_node.owner.as_ref() {
                Some(CheckedNodeOwner::Model { node, .. }) => Some(Word::Borrowed(node)),
                _ => None,
            },
        }
    };
    let mut expected_declaring = model_name;
    let mut previous_kind: Option<PathStepKind> = None;
    for (index, (step, row)) in steps.iter().zip(rows).enumerate() {
        let at = rows_at.key("members").index(index);
        work(meter, at, 1)?;
        let step_kind = path_step_kind(step);
        let parent_type = expected_declaring.as_ref().map(Word::as_str);
        let declaring_expected = if step_kind == Some(PathStepKind::Slot) {
            parent_type.and_then(|ty| match RenderedCollectionType::from_wire(ty) {
                RenderedCollectionType::Map(_) => Some(ty),
                RenderedCollectionType::OtherCollection(inner, _) => Some(inner),
                RenderedCollectionType::Other => None,
            })
        } else {
            parent_type
        };
        let step_index = bound(row, 0).and_then(integer_value);
        let declaring = text_member(row, 1);
        let identity = text_member(row, 2);
        let member_type = text_member(row, 3);
        let collection = text_member(row, 4);
        let minimum = text_member(row, 5);
        let maximum = text_member(row, 6);
        if step_index != Some(index as u64)
            || declaring != declaring_expected
            || identity.is_none()
            || member_type.is_none()
            || collection.is_none()
            || minimum.is_none()
            || maximum.is_none()
        {
            return Err(fail(meter, at));
        }
        let declared = declaring.unwrap_or_default();
        let identity_matches = identity.is_some_and(|identity| match step_kind {
            Some(PathStepKind::Field) => {
                text_member(step, 1).is_some_and(|name| concat_is(identity, &[declared, "/", name]))
            }
            // A selected tuple or variant is joined below; a source one is
            // spelled by FSpec FR-789 "Rendering".
            Some(PathStepKind::Tuple | PathStepKind::Union) if source_identity.is_none() => true,
            Some(PathStepKind::Tuple) => {
                bound(step, 1)
                    .and_then(integer_value)
                    .is_some_and(|ordinal| {
                        source_place::is_prefixed_decimal(identity, &[declared, "/p"], ordinal)
                    })
            }
            Some(PathStepKind::Union) => {
                text_member(step, 1).is_some_and(|case| concat_is(identity, &[declared, "/", case]))
            }
            Some(PathStepKind::Slot) => {
                parent_type.is_some_and(|name| concat_is(identity, &[name, "[slot]"]))
            }
            _ => false,
        });
        if let Some(identity_of_owner) = source_identity {
            if step_kind != Some(PathStepKind::Slot) {
                let next_slot = steps
                    .get(index + 1)
                    .filter(|next| path_step_kind(next) == Some(PathStepKind::Slot))
                    .and(collection.zip(minimum).zip(maximum))
                    .map(|((collection, minimum), maximum)| (collection, minimum, maximum));
                if !source_place::check_row(
                    graph,
                    identity_of_owner,
                    step_kind.unwrap_or(PathStepKind::Slot),
                    step,
                    declared,
                    member_type.unwrap_or_default(),
                    previous_kind == Some(PathStepKind::Union),
                    next_slot,
                    meter,
                )? {
                    return Err(fail(meter, at));
                }
            }
        } else if step_kind == Some(PathStepKind::Field) {
            let path_at = binding_at(position, 1).key("members").index(index);
            let model_owner = owners
                .recover(model_node)
                .map_err(|_| fail(meter, path_at))?;
            let declaration = parent_type.unwrap_or_default();
            let mut budget =
                Budget::new(meter, model_owner.package.root, model_owner.package.bytes);
            let resolved = model_owner
                .package
                .resolve(
                    declaration,
                    MemberKind::Field,
                    text_member(step, 1).unwrap_or_default(),
                    &mut budget,
                )
                .map_err(|failure| match failure {
                    ModelFailure::Refused(_) => fail(meter, path_at),
                    ModelFailure::Limit(failure) => failure,
                })?;
            let Resolved::Field(field) = resolved else {
                return Err(fail(meter, at));
            };
            let actual_declaring = field.identity.rsplit_once('/').map(|(owner, _)| owner);
            let rendered = if let Some(reference) = field.slot.type_ref.as_ref() {
                model_owner.package.clock_type_name_in(
                    reference,
                    &mut Budget::new(meter, model_owner.package.root, model_owner.package.bytes),
                )?
            } else {
                None
            };
            let actual_type = declared_field_type(field.declaration, |_| rendered, meter)?
                .ok_or_else(|| fail(meter, at))?;
            if actual_declaring != declaring
                || Some(field.identity.as_ref()) != identity
                || actual_type != member_type.unwrap_or_default()
            {
                return Err(fail(meter, at));
            }
            if steps.get(index + 1).and_then(path_step_kind) == Some(PathStepKind::Slot) {
                let multiplicity = field.slot.multiplicity;
                let unwrapped = actual_type
                    .strip_prefix("Option<")
                    .and_then(|inner| inner.strip_suffix('>'))
                    .unwrap_or(&actual_type);
                let exact_one = (multiplicity.lower, multiplicity.upper) == (1, Some(1));
                // The collection form and the bounds the slot must spell.
                let expected = match RenderedCollectionType::from_wire(unwrapped) {
                    RenderedCollectionType::Map(_) if exact_one => {
                        // The map type's own declared bound, not an unbounded default.
                        let bound = field
                            .slot
                            .type_ref
                            .as_ref()
                            .and_then(|reference| model_owner.package.map_bound(reference));
                        Some((
                            "map",
                            bound.map_or(0, |bound| bound.lower),
                            bound.and_then(|bound| bound.upper),
                        ))
                    }
                    _ if !exact_one => Some((
                        CollectionKind::of(multiplicity.ordered, multiplicity.unique).form(),
                        multiplicity.lower,
                        multiplicity.upper,
                    )),
                    _ => None,
                };
                if expected.is_none_or(|(kind, lower, upper)| {
                    collection != Some(kind)
                        || !minimum.is_some_and(|text| decimal_is(text, lower))
                        || !match upper {
                            None => maximum == Some("unbounded"),
                            Some(upper) => maximum.is_some_and(|text| decimal_is(text, upper)),
                        }
                }) {
                    return Err(fail(meter, at));
                }
            }
        }
        if source_identity.is_none()
            && matches!(step_kind, Some(PathStepKind::Tuple | PathStepKind::Union))
        {
            let path_at = binding_at(position, 1).key("members").index(index);
            let model_owner = owners
                .recover(model_node)
                .map_err(|_| fail(meter, path_at))?;
            let (tuple_index, case) = if step_kind == Some(PathStepKind::Tuple) {
                (bound(step, 1).and_then(integer_value), None)
            } else {
                (None, text_member(step, 1))
            };
            let mut budget =
                Budget::new(meter, model_owner.package.root, model_owner.package.bytes);
            let joined = model_owner.package.aggregate_step_member(
                declared,
                tuple_index,
                case,
                &mut budget,
            )?;
            if !joined.is_some_and(|(selected, rendered)| {
                identity == Some(selected.as_str()) && member_type == Some(rendered.as_str())
            }) {
                return Err(fail(meter, at));
            }
        }
        if !identity_matches {
            return Err(fail(meter, at));
        }
        if step_kind == Some(PathStepKind::Slot) {
            let step_at = binding_at(position, 1).key("members").index(index);
            let selector_kind = bound(step, 2)
                .and_then(typed_target)
                .and_then(|target| graph.index.get(target).copied())
                .and_then(|position| graph.kinds.get(position).copied());
            if !selector_fits(
                parent_type.unwrap_or_default(),
                text_member(step, 1).unwrap_or_default(),
                member_type.unwrap_or_default(),
                selector_kind,
            ) {
                return Err(fail(meter, step_at));
            }
        }
        let next_kind = steps.get(index + 1).and_then(path_step_kind);
        if next_kind == Some(PathStepKind::Slot) {
            let next = &steps[index + 1];
            let expected_collection = text_member(next, 1);
            if collection != expected_collection
                || !scalar_matches(bound(next, 3), minimum)
                || !scalar_matches(bound(next, 4), maximum)
            {
                return Err(fail(meter, at));
            }
        } else if collection != Some("none") || minimum != Some("") || maximum != Some("") {
            return Err(fail(meter, at));
        }
        expected_declaring = member_type.map(Word::Borrowed);
        previous_kind = step_kind;
    }
    if !rows
        .last()
        .and_then(|row| text_member(row, 3))
        .is_some_and(terminal_clock)
    {
        return Err(fail(
            meter,
            rows_at.key("members").index(rows.len().saturating_sub(1)),
        ));
    }
    Ok(())
}

struct Graph<'a> {
    nodes: &'a [CheckedSemanticNodeV2],
    kinds: &'a [CheckedNodeKind],
    terms: &'a [Option<CheckedTerm>],
    index: &'a GraphIndex<'a>,
}

struct PlaceBindings {
    place: usize,
    owner: usize,
    slots: usize,
}

impl Graph<'_> {
    fn issue(
        &self,
        meter: &mut WorkMeter,
        position: usize,
        cause: CheckedPackageRefusalCause,
        at: Path,
    ) -> ValidationFailure {
        let code = if cause == CheckedPackageRefusalCause::InvalidTimeQuantity {
            CheckedPackageRefusalCode::IllTyped
        } else {
            CheckedPackageRefusalCode::InvalidPackage
        };
        stage_storage::refuse(
            meter,
            &at.site(),
            Refusal::new(code, at.trail())
                .because(cause)
                .at_node(&self.nodes[position].node_id),
        )
    }

    fn body(
        &self,
        meter: &mut WorkMeter,
        position: usize,
    ) -> Result<&CheckedTerm, ValidationFailure> {
        self.terms
            .get(position)
            .and_then(Option::as_ref)
            .ok_or_else(|| {
                self.issue(
                    meter,
                    position,
                    CheckedPackageRefusalCause::TimedNodeReference,
                    node_path(position).key("body"),
                )
            })
    }

    fn target(
        &self,
        meter: &mut WorkMeter,
        position: usize,
        term: Option<&CheckedTerm>,
        at: Path,
        accepts: impl FnOnce(CheckedNodeKind) -> bool,
    ) -> Result<usize, ValidationFailure> {
        let target = term
            .and_then(typed_target)
            .and_then(|key| self.index.get(key))
            .copied();
        match target {
            Some(target) if self.kinds.get(target).is_some_and(|kind| accepts(*kind)) => Ok(target),
            _ => Err(self.issue(
                meter,
                position,
                CheckedPackageRefusalCause::TimedNodeReference,
                at,
            )),
        }
    }

    /// Requires a Boolean expression that is not a `clock_predicate`: the
    /// clock reset, guard, invariant and urgency predicates read discrete
    /// state only.
    #[implements("FR-038-AC-652")]
    fn boolean(
        &self,
        meter: &mut WorkMeter,
        position: usize,
        term: Option<&CheckedTerm>,
        at: Path,
    ) -> Result<(), ValidationFailure> {
        let target = self.target(meter, position, term, at, |kind| {
            matches!(kind, CheckedNodeKind::Expression(form) if form != ExpressionForm::ClockPredicate)
        })?;
        if self.is_boolean(target) {
            Ok(())
        } else {
            Err(self.issue(
                meter,
                position,
                CheckedPackageRefusalCause::TimedNodeReference,
                at,
            ))
        }
    }

    /// Whether the node at `position` is typed by a Boolean scalar type.
    fn is_boolean(&self, position: usize) -> bool {
        self.index
            .get(&self.nodes[position].semantic_type)
            .and_then(|&at| self.kinds.get(at))
            == Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean))
    }

    fn exact(
        &self,
        position: usize,
        term: Option<&CheckedTerm>,
        positive: bool,
        at: Path,
        meter: &mut WorkMeter,
    ) -> Result<(), ValidationFailure> {
        let invalid = |meter: &mut WorkMeter| {
            self.issue(
                meter,
                position,
                CheckedPackageRefusalCause::InvalidTimeQuantity,
                at,
            )
        };
        let value = term.and_then(spelling).ok_or_else(|| invalid(meter))?;
        let exact = ExactMagnitude::from_wire(value).ok_or_else(|| invalid(meter))?;
        // The strict shape has checked nonnegative decimal syntax. Shared
        // reserved arithmetic charges a conservative reduction-work bound.
        if positive && exact.zero
            || !super::natural::coprime(exact.numerator, exact.denominator, meter, at.site())?
        {
            return Err(invalid(meter));
        }
        Ok(())
    }

    fn type_issue(
        &self,
        meter: &mut WorkMeter,
        position: usize,
        cause: CheckedPackageRefusalCause,
        at: Path,
    ) -> ValidationFailure {
        stage_storage::refuse(
            meter,
            &at.site(),
            Refusal::new(CheckedPackageRefusalCode::IllTyped, at.trail())
                .because(cause)
                .at_node(&self.nodes[position].node_id),
        )
    }

    fn anchor(
        &self,
        meter: &mut WorkMeter,
        position: usize,
        term: Option<&CheckedTerm>,
        at: Path,
        model: usize,
    ) -> Result<usize, ValidationFailure> {
        let anchor = self.target(meter, position, term, at, |kind| {
            kind == CheckedNodeKind::State(StateForm::OperationAnchor)
        })?;
        let body = self.body(meter, anchor)?;
        if matches!(body, CheckedTerm::OperationAnchorBody(body) if body.execution_point.is_some())
        {
            return Err(self.issue(
                meter,
                position,
                CheckedPackageRefusalCause::TimedNodeReference,
                at,
            ));
        }
        let context = self.target(
            meter,
            anchor,
            bound(body, 0),
            binding_at(anchor, 0).key("target"),
            |kind| matches!(kind, CheckedNodeKind::Model(_)),
        )?;
        if context != model {
            return Err(self.issue(
                meter,
                position,
                CheckedPackageRefusalCause::TimedNodeReference,
                at,
            ));
        }
        Ok(anchor)
    }

    fn point_anchor(
        &self,
        meter: &mut WorkMeter,
        position: usize,
        term: Option<&CheckedTerm>,
        at: Path,
        base_anchor: usize,
        model: usize,
        pre: bool,
    ) -> Result<(), ValidationFailure> {
        let point_anchor = self.target(meter, position, term, at, |kind| {
            kind == CheckedNodeKind::State(StateForm::OperationAnchor)
        })?;
        let base_body = self.body(meter, base_anchor)?;
        let point_body = self.body(meter, point_anchor)?;
        let Some(base) = super::structural::typed_anchor_body(base_body) else {
            return Err(self.issue(
                meter,
                position,
                CheckedPackageRefusalCause::TimedNodeReference,
                at,
            ));
        };
        let Some(point) = super::structural::typed_anchor_body(point_body) else {
            return Err(self.issue(
                meter,
                position,
                CheckedPackageRefusalCause::TimedNodeReference,
                at,
            ));
        };
        let expected_point = match (pre, point.execution_point) {
            (true, Some(ExecutionPoint::Pre { operation })) => operation.as_str() == base.operation,
            (false, Some(ExecutionPoint::Post { operation })) => {
                operation.as_str() == base.operation
            }
            _ => false,
        };
        if point.context != base.context
            || point.operation != base.operation
            || !expected_point
            || self
                .index
                .get(point.context)
                .copied()
                .is_none_or(|context| context != model)
        {
            return Err(self.issue(
                meter,
                position,
                CheckedPackageRefusalCause::TimedNodeReference,
                at,
            ));
        }
        Ok(())
    }

    fn place_terms(
        &self,
        position: usize,
        body: &CheckedTerm,
        bindings: PlaceBindings,
        model: usize,
        owners: &ModelOwners<'_>,
        meter: &mut WorkMeter,
    ) -> Result<usize, ValidationFailure> {
        use CheckedPackageRefusalCause as Cause;
        let PlaceBindings {
            place: place_binding,
            owner: owner_binding,
            slots: slots_binding,
        } = bindings;
        let place = self.target(
            meter,
            position,
            bound(body, place_binding),
            binding_at(position, place_binding).key("target"),
            |kind| kind == CheckedNodeKind::TimedModel(TimedModelForm::Place),
        )?;
        let place_body = self.body(meter, place)?;
        let place_model = self.target(
            meter,
            place,
            bound(place_body, 0),
            binding_at(place, 0).key("target"),
            |kind| matches!(kind, CheckedNodeKind::Model(_)),
        )?;
        if place_model != model {
            return Err(self.issue(
                meter,
                position,
                Cause::TimedNodeReference,
                binding_at(position, place_binding).key("target"),
            ));
        }
        check_resolved_path(self, place, place_body, model, owners, meter)?;
        let owner = self.target(
            meter,
            position,
            bound(body, owner_binding),
            binding_at(position, owner_binding).key("target"),
            |kind| {
                matches!(
                    kind,
                    CheckedNodeKind::Value(_) | CheckedNodeKind::Expression(_)
                )
            },
        )?;
        let owner_type = self.index.get(&self.nodes[owner].semantic_type).copied();
        let correct_owner = matches_id(
            owner_type
                .and_then(|p| self.terms.get(p).and_then(Option::as_ref))
                .and_then(|body| typed_members(body).first())
                .and_then(typed_target),
            &self.nodes[model].node_id,
            meter,
        )?;
        if !correct_owner {
            return Err(self.type_issue(
                meter,
                position,
                Cause::TypeMismatch,
                binding_at(position, owner_binding),
            ));
        }
        let slots = bound(body, slots_binding)
            .map(typed_members)
            .unwrap_or_default();
        // Walked twice (count, then pair) instead of collected.
        let selectors = || {
            bound(place_body, 1)
                .map(typed_members)
                .unwrap_or_default()
                .iter()
                .filter(|step| path_step_kind(step) == Some(PathStepKind::Slot))
                .filter_map(|step| bound(step, 2).and_then(typed_target))
        };
        if slots.len() != selectors().count() {
            return Err(self.type_issue(
                meter,
                position,
                Cause::OperatorIneligible,
                binding_at(position, slots_binding),
            ));
        }
        for (index, (slot, selector)) in slots.iter().zip(selectors()).enumerate() {
            let at = binding_at(position, slots_binding)
                .key("members")
                .index(index);
            let target = self.target(meter, position, Some(slot), at, |kind| {
                matches!(
                    kind,
                    CheckedNodeKind::Value(_) | CheckedNodeKind::Expression(_)
                )
            })?;
            if !meter
                .compare_ids(&self.nodes[target].semantic_type, selector)?
                .is_eq()
            {
                return Err(self.type_issue(meter, position, Cause::TypeMismatch, at));
            }
        }
        Ok(place)
    }

    fn frame_writes_place(
        &self,
        meter: &mut WorkMeter,
        anchor: usize,
        place: usize,
        model: usize,
    ) -> Result<bool, ValidationFailure> {
        let Some(anchor_body) = self.terms.get(anchor).and_then(Option::as_ref) else {
            return Ok(false);
        };
        let Some(frame) = bound(anchor_body, 2)
            .and_then(typed_target)
            .and_then(|key| self.index.get(key))
            .copied()
        else {
            return Ok(false);
        };
        let Some(CheckedTerm::Frame { modifies, .. }) =
            self.terms.get(frame).and_then(Option::as_ref)
        else {
            return Ok(false);
        };
        let Some(place_body) = self.terms.get(place).and_then(Option::as_ref) else {
            return Ok(false);
        };
        let field = bound(place_body, 1)
            .map(typed_members)
            .and_then(|steps| steps.first())
            .and_then(|step| text_member(step, 1));
        for entry in modifies {
            if let CheckedFrameModification::Field {
                declaration, name, ..
            } = entry
            {
                if meter
                    .compare_ids(declaration, &self.nodes[model].node_id)?
                    .is_eq()
                    && Some(name.as_ref()) == field
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

fn point_anchor_bindings(body: &CheckedTerm) -> impl Iterator<Item = (usize, &CheckedTerm)> {
    typed_members(body)
        .iter()
        .enumerate()
        .filter_map(|(index, member)| match member {
            CheckedTerm::Binding { name, value, .. }
                if name.internal_kind() == super::TermBindingName::PointAnchor =>
            {
                Some((index, value.as_ref()))
            }
            _ => None,
        })
}

fn validate_point_anchor_placement(
    graph: &Graph<'_>,
    meter: &mut WorkMeter,
    position: usize,
    body: &CheckedTerm,
    expected_index: Option<usize>,
    base_anchor: Option<usize>,
    model: usize,
    pre: bool,
) -> Result<(), ValidationFailure> {
    let mut found = false;
    for (index, term) in point_anchor_bindings(body) {
        let at = binding_at(position, index).key("target");
        if expected_index != Some(index) || found {
            return Err(graph.issue(
                meter,
                position,
                CheckedPackageRefusalCause::TimedNodeReference,
                at,
            ));
        }
        found = true;
        let Some(base_anchor) = base_anchor else {
            return Err(graph.issue(
                meter,
                position,
                CheckedPackageRefusalCause::TimedNodeReference,
                at,
            ));
        };
        graph.point_anchor(meter, position, Some(term), at, base_anchor, model, pre)?;
    }
    Ok(())
}

fn frame_writes_clock(
    graph: &Graph<'_>,
    anchor: usize,
    model: usize,
    owners: &ModelOwners<'_>,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    let Some(body) = graph.terms.get(anchor).and_then(Option::as_ref) else {
        return Ok(false);
    };
    let Some(frame) = bound(body, 2)
        .and_then(typed_target)
        .and_then(|key| graph.index.get(key))
        .copied()
    else {
        return Ok(false);
    };
    let Some(CheckedTerm::Frame { modifies, .. }) = graph.terms.get(frame).and_then(Option::as_ref)
    else {
        return Ok(false);
    };
    if source_place::source_root_identity(&graph.nodes[model]).is_some() {
        // A source root's frame writes a clock when it names a field of the
        // root that has no binding in the root's body (FR-374).
        for entry in modifies {
            let CheckedFrameModification::Field {
                declaration, name, ..
            } = entry
            else {
                continue;
            };
            if meter
                .compare_ids(declaration, &graph.nodes[model].node_id)?
                .is_eq()
                && source_place::names_clock_field(graph, model, name)
            {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    let model_owner = owners.recover(&graph.nodes[model]).map_err(|_| {
        graph.issue(
            meter,
            anchor,
            CheckedPackageRefusalCause::TimedNodeReference,
            binding_at(anchor, 0),
        )
    })?;
    for entry in modifies {
        let CheckedFrameModification::Field {
            declaration, name, ..
        } = entry
        else {
            continue;
        };
        if !meter
            .compare_ids(declaration, &graph.nodes[model].node_id)?
            .is_eq()
        {
            continue;
        }
        let mut budget = Budget::new(meter, model_owner.package.root, model_owner.package.bytes);
        match model_owner
            .package
            .resolve(model_owner.node, MemberKind::Field, name, &mut budget)
        {
            Ok(Resolved::Field(field))
                if matches!(
                    field.slot.type_ref,
                    Some(SelectedTypeRef::Native(
                        super::model_members::NativeTypeRef::Clock
                    ))
                ) =>
            {
                return Ok(true);
            }
            Err(ModelFailure::Limit(failure)) => return Err(failure),
            _ => {}
        }
    }
    Ok(false)
}

fn canonical_value_bytes(
    value: &super::CheckedJson,
    meter: &mut WorkMeter,
    at: &Path,
) -> Result<Option<Vec<u8>>, ValidationFailure> {
    let site = at.site();
    let limits = filament_canonical::Limits::new(u64::MAX);
    let mut count = stage_storage::CountingSink::default();
    let mut charges = stage_storage::WriterCharges::new(meter, site);
    let encoded =
        filament_canonical::encode_with_reservation(&mut count, value, limits, &mut charges);
    if let Some(failure) = charges.failure.take() {
        return Err(failure);
    }
    if encoded.is_err() {
        return Ok(None);
    }
    let mut bytes: Vec<u8> = stage_storage::vec(meter, &site, count.0)?;
    let mut charges = stage_storage::WriterCharges::new(meter, site);
    let encoded =
        filament_canonical::encode_with_reservation(&mut bytes, value, limits, &mut charges);
    if let Some(failure) = charges.failure.take() {
        return Err(failure);
    }
    Ok(encoded.ok().map(|_| bytes))
}

// Canonical scalar equality reads the retained values directly. The closed
// path schema uses text and nonnegative integers; the paid fallback preserves
// the same canonical-encoding equality for other retained JSON shapes.
fn same_literal_value(
    left: &super::CheckedJson,
    right: &super::CheckedJson,
    meter: &mut WorkMeter,
    at: &Path,
) -> Result<bool, ValidationFailure> {
    use filament_canonical::Node;
    match (left.node().node(), right.node().node()) {
        (Node::Null, Node::Null) => Ok(true),
        (Node::Bool(left), Node::Bool(right)) => Ok(left == right),
        (Node::Number(left), Node::Number(right)) => {
            // Match CheckedJson's canonical encoder: exact integer tokens
            // past 2^53 are refused before any rounded double is compared.
            let encodable = |text: &str, value: f64| match text.parse::<i128>() {
                Ok(integer) => integer.unsigned_abs() <= (1_u128 << 53),
                Err(_) => {
                    value.is_finite()
                        && !(value.fract() == 0.0 && value.abs() > 9_007_199_254_740_992.0)
                }
            };
            Ok(encodable(left.text(), left.value())
                && encodable(right.text(), right.value())
                && left.value() == right.value())
        }
        (Node::String(left), Node::String(right)) => Ok(left == right),
        (Node::Array(_), Node::Array(_)) | (Node::Object(_), Node::Object(_)) => Ok(
            match (
                canonical_value_bytes(left, meter, at)?,
                canonical_value_bytes(right, meter, at)?,
            ) {
                (Some(left), Some(right)) => left == right,
                _ => false,
            },
        ),
        _ => Ok(false),
    }
}

/// Compare the retained path terms exactly, charging each actual term visit.
fn same_place_path(
    left: &CheckedTerm,
    right: &CheckedTerm,
    meter: &mut WorkMeter,
    at: &Path,
) -> Result<bool, ValidationFailure> {
    let mut pending = meter.vec(1)?;
    pending.push((left, right));
    while let Some((left, right)) = pending.pop() {
        work(meter, at, 1)?;
        match (left, right) {
            (
                CheckedTerm::Aggregate { members: left, .. },
                CheckedTerm::Aggregate { members: right, .. },
            ) => {
                if left.len() != right.len() {
                    return Ok(false);
                }
                meter.room(&mut pending, left.len())?;
                pending.extend(left.iter().zip(right));
            }
            (
                CheckedTerm::Binding {
                    name: left_name,
                    value: left,
                    ..
                },
                CheckedTerm::Binding {
                    name: right_name,
                    value: right,
                    ..
                },
            ) => {
                if left_name != right_name {
                    return Ok(false);
                }
                meter.push(&mut pending, (&**left, &**right))?;
            }
            (CheckedTerm::Reference { target: left }, CheckedTerm::Reference { target: right }) => {
                if !meter.compare_ids(left, right)?.is_eq() {
                    return Ok(false);
                }
            }
            (
                CheckedTerm::Literal {
                    type_id: left_type,
                    value_kind: left_kind,
                    value: left,
                },
                CheckedTerm::Literal {
                    type_id: right_type,
                    value_kind: right_kind,
                    value: right,
                },
            ) => {
                if !meter.compare_ids(left_type, right_type)?.is_eq()
                    || left_kind != right_kind
                    || !same_literal_value(left, right, meter, at)?
                {
                    return Ok(false);
                }
            }
            _ if left != right => return Ok(false),
            _ => {}
        }
    }
    Ok(true)
}

fn binding_at(position: usize, index: usize) -> Path {
    node_path(position)
        .key("body")
        .key("members")
        .index(index)
        .key("value")
}

#[ix_trace_rs::string_edge]
fn is_quantified_binders(term: Option<&CheckedTerm>) -> bool {
    matches!(term, Some(CheckedTerm::Binding { name, .. }) if name.as_ref() == "binders")
}

#[ix_trace_rs::string_edge]
fn is_guard_part_quantifier(term: Option<&CheckedTerm>) -> bool {
    matches!(term, Some(CheckedTerm::Binding { name, .. }) if name.as_ref() == "quantifier")
}

#[implements("FSpec-FR-322-AC-568")]
fn guard_part_constraint_start(part: &CheckedTerm) -> usize {
    if scoped_guards::families(part).is_some() {
        return 2;
    }
    if !is_quantified_binders(typed_members(part).get(1)) {
        return 1;
    }
    if is_guard_part_quantifier(typed_members(part).get(2)) {
        3
    } else {
        2
    }
}

#[ix_trace_rs::string_edge]
fn extend_place_slots<'a>(
    slots: &mut Vec<&'a CheckedNodeId>,
    constraint: &'a CheckedTerm,
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    if bound(constraint, 0).and_then(spelling) == Some("place") {
        let more = bound(constraint, 3)
            .map(typed_members)
            .unwrap_or_default()
            .iter()
            .filter_map(typed_target);
        meter.room(slots, more.clone().count())?;
        slots.extend(more);
    }
    Ok(())
}

fn guard_part_binds_unbounded_slot(
    graph: &Graph<'_>,
    position: usize,
    part: &CheckedTerm,
    part_at: Path,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    let members = typed_members(part);
    if !is_quantified_binders(members.get(1)) {
        return Ok(false);
    }
    let binders = bound(part, 1).map(typed_members).unwrap_or_default();
    let constraint_start = guard_part_constraint_start(part);
    for (constraint_index, constraint) in members.iter().enumerate().skip(constraint_start) {
        let constraint_at = part_at.key("members").index(constraint_index).key("target");
        let constraint_position =
            graph.target(meter, position, Some(constraint), constraint_at, |kind| {
                kind == CheckedNodeKind::TimedModel(TimedModelForm::Constraint)
            })?;
        let constraint_body = graph.body(meter, constraint_position)?;
        if bound(constraint_body, 0).and_then(spelling) != Some("place") {
            continue;
        }
        let place_position = graph.target(
            meter,
            position,
            bound(constraint_body, 1),
            constraint_at,
            |kind| kind == CheckedNodeKind::TimedModel(TimedModelForm::Place),
        )?;
        let place_body = graph.body(meter, place_position)?;
        let steps = bound(place_body, 1).map(typed_members).unwrap_or_default();
        let rows = bound(place_body, 2).map(typed_members).unwrap_or_default();
        let slots = bound(constraint_body, 3)
            .map(typed_members)
            .unwrap_or_default();
        let mut slot_index = 0;
        for (step_index, _) in steps.iter().enumerate() {
            work(meter, part_at, 1)?;
            if !steps
                .get(step_index + 1)
                .is_some_and(|next| path_step_kind(next) == Some(PathStepKind::Slot))
            {
                continue;
            }
            let row = rows.get(step_index);
            let slot = slots.get(slot_index).and_then(typed_target);
            slot_index += 1;
            if row.and_then(|row| text_member(row, 6)) != Some("unbounded") {
                continue;
            }
            let Some(slot) = slot else {
                continue;
            };
            for binder in binders {
                work(meter, part_at, 1)?;
                if let Some(target) = typed_target(binder) {
                    if meter.compare_ids(target, slot)?.is_eq() {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

fn check_quantified_binders(
    graph: &Graph<'_>,
    position: usize,
    binders: Option<&CheckedTerm>,
    at: Path,
    slots: &[&CheckedNodeId],
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    let Some(binders) = binders else {
        return Ok(());
    };
    work(meter, at, u64::try_from(slots.len()).unwrap_or(u64::MAX))?;
    let mut slot_positions = meter.vec::<(&CheckedNodeId, usize)>(slots.len())?;
    slot_positions.extend(
        slots
            .iter()
            .enumerate()
            .map(|(position, id)| (*id, position)),
    );
    let mut order = paid_id_order(slots.iter().copied(), slots.len(), meter)?;
    slot_positions.sort_unstable_by(|left, right| {
        order
            .compare_bounded(left.0, right.0)
            .then(left.1.cmp(&right.1))
    });
    slot_positions.dedup_by(|later, earlier| order.compare_bounded(later.0, earlier.0).is_eq());
    let mut previous_slot = None;
    for (index, binder) in typed_members(binders).iter().enumerate() {
        let binder_at = at.key("members").index(index).key("target");
        work(meter, binder_at, 1)?;
        let target = graph.target(meter, position, Some(binder), binder_at, |kind| {
            kind == CheckedNodeKind::Value(ValueForm::Parameter)
        })?;
        let Some(slot) = find_id(&slot_positions, &graph.nodes[target].node_id, meter)? else {
            return Err(graph.issue(
                meter,
                position,
                CheckedPackageRefusalCause::TimedNodeReference,
                binder_at,
            ));
        };
        let slot_index = slot_positions[slot].1;
        if previous_slot.is_some_and(|previous| slot_index <= previous) {
            return Err(graph.issue(
                meter,
                position,
                CheckedPackageRefusalCause::TimedNodeReference,
                binder_at,
            ));
        }
        previous_slot = Some(slot_index);
    }
    Ok(())
}

type SourceOrderKey<'a> = (&'a str, u64, u64);

/// A word of an order key: borrowed from the graph when the package spells
/// it, otherwise formatted into a block charged first.
#[derive(Debug)]
enum Word<'g> {
    Borrowed(&'g str),
    Owned(Box<str>),
}

impl Word<'_> {
    fn as_str(&self) -> &str {
        match self {
            Self::Borrowed(text) => text,
            Self::Owned(text) => text,
        }
    }
}

#[derive(Debug)]
enum OrderPart<'g> {
    End,
    Word(Word<'g>),
    Number(u64),
    Infinity,
    Ratio(filament_exact::Integer, filament_exact::Integer),
    Start,
}

impl OrderPart<'_> {
    fn rank(&self) -> u8 {
        match self {
            Self::End => 0,
            Self::Number(_) => 1,
            Self::Infinity => 2,
            Self::Word(_) => 3,
            Self::Ratio(..) => 4,
            Self::Start => 5,
        }
    }

    /// The order of two parts. Two ratios compare by cross multiplication,
    /// each product's limb blocks charged before they are requested.
    fn compare(&self, other: &Self, meter: &mut WorkMeter) -> Result<Ordering, ValidationFailure> {
        Ok(match (self, other) {
            (Self::End, Self::End) | (Self::Start, Self::Start) => Ordering::Equal,
            (Self::Word(left), Self::Word(right)) => left.as_str().cmp(right.as_str()),
            (Self::Number(left), Self::Number(right)) => left.cmp(right),
            (Self::Infinity, Self::Infinity) => Ordering::Equal,
            (Self::Ratio(left_n, left_d), Self::Ratio(right_n, right_d)) => {
                let left = meter.exact_mul(left_n, right_d)?;
                let right = meter.exact_mul(right_n, left_d)?;
                left.cmp(&right)
            }
            _ => self.rank().cmp(&other.rank()),
        })
    }
}

/// Lexicographic order of two keys, a shorter prefix first.
fn compare_keys(
    left: &[OrderPart<'_>],
    right: &[OrderPart<'_>],
    meter: &mut WorkMeter,
) -> Result<Ordering, ValidationFailure> {
    for (left, right) in left.iter().zip(right) {
        match left.compare(right, meter)? {
            Ordering::Equal => {}
            order => return Ok(order),
        }
    }
    Ok(left.len().cmp(&right.len()))
}

#[implements("FR-038-AC-26", "FR-038-AC-508")]
fn quantity_key<'g>(
    term: Option<&CheckedTerm>,
    meter: &mut WorkMeter,
    at: WorkAt<'_>,
) -> Result<Option<OrderPart<'g>>, ValidationFailure> {
    let Some(value) = term.and_then(spelling) else {
        return Ok(None);
    };
    // Cross multiplication compares two values of this size. Charge its
    // quadratic upper bound before either decimal parse or multiplication.
    let digits = u64::try_from(value.len()).unwrap_or(u64::MAX);
    work(meter, at, digits.saturating_mul(digits))?;
    let Some(exact) = ExactMagnitude::from_wire(value) else {
        return Ok(None);
    };
    let (Some(numerator), Some(denominator)) = (
        meter.exact_integer(exact.numerator)?,
        meter.exact_integer(exact.denominator)?,
    ) else {
        return Ok(None);
    };
    Ok(Some(OrderPart::Ratio(numerator, denominator)))
}

/// Flatten the nested structural term key with explicit list delimiters.
/// A reference is replaced by its target's form and body; node ids and
/// source regions therefore cannot decide the order of a shared term.
/// `active` marks the positions on the current reference path, all clear on
/// entry and on return.
#[implements("FR-038-AC-26", "FR-038-AC-508")]
fn term_key<'g>(
    graph: &Graph<'g>,
    term: Option<&'g CheckedTerm>,
    active: &mut [bool],
    meter: &mut WorkMeter,
    at: WorkAt<'_>,
) -> Result<Option<Vec<OrderPart<'g>>>, ValidationFailure> {
    enum Visit<'g> {
        Term(&'g CheckedTerm),
        Atom(OrderPart<'g>),
        Exit(usize),
    }
    let Some(term) = term else {
        return Ok(None);
    };
    let terms: &'g [Option<CheckedTerm>] = graph.terms;
    let mut key: Vec<OrderPart<'g>> = Vec::new();
    let mut pending: Vec<Visit<'g>> = meter.vec(1)?;
    pending.push(Visit::Term(term));
    let outcome = 'walk: {
        while let Some(visit) = pending.pop() {
            work(meter, at, 1)?;
            match visit {
                Visit::Atom(atom) => meter.push(&mut key, atom)?,
                Visit::Exit(position) => {
                    if let Some(mark) = active.get_mut(position) {
                        *mark = false;
                    }
                }
                Visit::Term(CheckedTerm::Reference { target }) => {
                    let Some(&position) = graph.index.get(target) else {
                        break 'walk None;
                    };
                    match active.get_mut(position) {
                        Some(mark) if !*mark => *mark = true,
                        _ => break 'walk None,
                    }
                    let Some(body) = terms.get(position).and_then(Option::as_ref) else {
                        break 'walk None;
                    };
                    let Some(kind) = graph.kinds.get(position) else {
                        break 'walk None;
                    };
                    let word = meter.formatted(format_args!("{kind:?}"))?;
                    meter.room(&mut pending, 5)?;
                    pending.push(Visit::Exit(position));
                    pending.push(Visit::Atom(OrderPart::End));
                    pending.push(Visit::Term(body));
                    pending.push(Visit::Atom(OrderPart::Word(Word::Owned(word))));
                    pending.push(Visit::Atom(OrderPart::Start));
                }
                Visit::Term(CheckedTerm::Aggregate { members, .. }) => {
                    meter.room(&mut pending, members.len() + 2)?;
                    pending.push(Visit::Atom(OrderPart::End));
                    pending.extend(members.iter().rev().map(Visit::Term));
                    pending.push(Visit::Atom(OrderPart::Start));
                }
                Visit::Term(CheckedTerm::Binding { name, value, .. }) => {
                    meter.room(&mut pending, 4)?;
                    pending.push(Visit::Atom(OrderPart::End));
                    pending.push(Visit::Term(value));
                    pending.push(Visit::Atom(OrderPart::Word(Word::Borrowed(name))));
                    pending.push(Visit::Atom(OrderPart::Start));
                }
                Visit::Term(CheckedTerm::Literal {
                    value_kind, value, ..
                }) => {
                    // The spelling a JSON value prints with: its text, its
                    // number as written, `true`/`false`, or `null`.
                    let spelled = match (value.as_str(), value.number_text(), value.as_bool()) {
                        (Some(text), _, _) | (None, Some(text), _) => Word::Borrowed(text),
                        (None, None, Some(flag)) => {
                            Word::Borrowed(if flag { "true" } else { "false" })
                        }
                        (None, None, None) if value.is_null() => Word::Borrowed("null"),
                        (None, None, None) => {
                            Word::Owned(meter.formatted(format_args!("{:?}", value))?)
                        }
                    };
                    let kind = meter.formatted(format_args!("{value_kind:?}"))?;
                    meter.room(&mut pending, 4)?;
                    pending.push(Visit::Atom(OrderPart::End));
                    pending.push(Visit::Atom(OrderPart::Word(spelled)));
                    pending.push(Visit::Atom(OrderPart::Word(Word::Owned(kind))));
                    pending.push(Visit::Atom(OrderPart::Start));
                }
                Visit::Term(CheckedTerm::Application {
                    operator,
                    arguments,
                    ..
                }) => {
                    let word = meter.formatted(format_args!("{operator:?}"))?;
                    meter.room(&mut pending, arguments.len() + 5)?;
                    pending.push(Visit::Atom(OrderPart::End));
                    pending.push(Visit::Atom(OrderPart::End));
                    pending.extend(arguments.iter().rev().map(Visit::Term));
                    pending.push(Visit::Atom(OrderPart::Start));
                    pending.push(Visit::Atom(OrderPart::Word(Word::Owned(word))));
                    pending.push(Visit::Atom(OrderPart::Start));
                }
                // These closed bodies cannot be owner, slot, binder or predicate
                // terms. Leave their typed refusal to the later per-node join.
                Visit::Term(_) => break 'walk None,
            }
        }
        Some(())
    };
    for visit in pending {
        if let Visit::Exit(position) = visit {
            if let Some(mark) = active.get_mut(position) {
                *mark = false;
            }
        }
    }
    Ok(outcome.map(|()| key))
}

/// Gives a key `more` parts, charged first.
fn append<'g>(
    meter: &mut WorkMeter,
    key: &mut Vec<OrderPart<'g>>,
    more: Vec<OrderPart<'g>>,
) -> Result<(), ValidationFailure> {
    meter.room(key, more.len())?;
    key.extend(more);
    Ok(())
}

macro_rules! need {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

fn place_path_key<'g>(
    graph: &Graph<'g>,
    place: usize,
    meter: &mut WorkMeter,
) -> Result<Option<Vec<OrderPart<'g>>>, ValidationFailure> {
    let terms: &'g [Option<CheckedTerm>] = graph.terms;
    let body = need!(terms.get(place).and_then(Option::as_ref));
    let steps = need!(bound(body, 1).map(typed_members));
    // At most five parts a step, between the opening and closing marks.
    let mut key: Vec<OrderPart<'g>> = meter.vec(steps.len().saturating_mul(5).saturating_add(2))?;
    key.push(OrderPart::Start);
    for step in steps {
        match need!(path_step_kind(step)) {
            PathStepKind::Field => {
                key.push(OrderPart::Number(0));
                key.push(OrderPart::Word(Word::Borrowed(need!(text_member(step, 1)))));
            }
            PathStepKind::Union => {
                key.push(OrderPart::Number(2));
                key.push(OrderPart::Word(Word::Borrowed(need!(text_member(step, 1)))));
            }
            PathStepKind::Tuple => {
                key.push(OrderPart::Number(1));
                key.push(OrderPart::Number(need!(
                    bound(step, 1).and_then(integer_value)
                )));
            }
            PathStepKind::Slot => {
                key.push(OrderPart::Number(3));
                key.push(OrderPart::Word(Word::Borrowed(need!(text_member(step, 1)))));
                key.push(OrderPart::Number(need!(
                    bound(step, 3).and_then(integer_value)
                )));
                key.push(if text_member(step, 4) == Some("unbounded") {
                    OrderPart::Infinity
                } else {
                    OrderPart::Number(need!(bound(step, 4).and_then(integer_value)))
                });
            }
        }
    }
    key.push(OrderPart::End);
    Ok(Some(key))
}

fn operation_name<'g>(graph: &Graph<'g>, term: Option<&CheckedTerm>) -> Option<&'g str> {
    let terms: &'g [Option<CheckedTerm>] = graph.terms;
    let position = *graph.index.get(typed_target(term?)?)?;
    let body = terms.get(position)?.as_ref()?;
    bound(body, 1).and_then(spelling)
}

#[derive(Clone, Copy)]
enum Shape {
    Term,
    Quantity,
}

/// What the key builders share: the graph, the path marks of the reference
/// walk, the meter and where the work is charged.
struct KeyWork<'w, 'g, 'b> {
    graph: &'w Graph<'g>,
    active: &'w mut [bool],
    meter: &'w mut WorkMeter<'b>,
    at: WorkAt<'w>,
}

impl<'g> KeyWork<'_, 'g, '_> {
    fn shape(
        &mut self,
        term: Option<&'g CheckedTerm>,
        shape: Shape,
    ) -> Result<Option<Vec<OrderPart<'g>>>, ValidationFailure> {
        match shape {
            Shape::Term => term_key(self.graph, term, self.active, self.meter, self.at),
            Shape::Quantity => match quantity_key(term, self.meter, self.at)? {
                Some(part) => {
                    let mut one = self.meter.vec(1)?;
                    one.push(part);
                    Ok(Some(one))
                }
                None => Ok(None),
            },
        }
    }

    /// Appends the key of `term` to `key`; `false` when it has none.
    fn extend(
        &mut self,
        key: &mut Vec<OrderPart<'g>>,
        term: Option<&'g CheckedTerm>,
        shape: Shape,
    ) -> Result<bool, ValidationFailure> {
        match self.shape(term, shape)? {
            Some(more) => {
                append(self.meter, key, more)?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn push(
        &mut self,
        key: &mut Vec<OrderPart<'g>>,
        part: OrderPart<'g>,
    ) -> Result<(), ValidationFailure> {
        self.meter.push(key, part)
    }

    fn inner(&mut self, position: usize) -> Result<Option<Vec<OrderPart<'g>>>, ValidationFailure> {
        let graph = self.graph;
        let terms: &'g [Option<CheckedTerm>] = graph.terms;
        let body = need!(terms.get(position).and_then(Option::as_ref));
        let kind = need!(graph.kinds.get(position));
        let mut key: Vec<OrderPart<'g>> = Vec::new();
        macro_rules! got {
            ($call:expr) => {
                if !$call? {
                    return Ok(None);
                }
            };
        }
        match kind {
            CheckedNodeKind::TimedModel(TimedModelForm::Place) => {
                return place_path_key(graph, position, self.meter);
            }
            CheckedNodeKind::TimedModel(TimedModelForm::Constraint) => {
                if bound(body, 0).and_then(spelling) == Some("place") {
                    self.push(&mut key, OrderPart::Number(0))?;
                    let place = *need!(graph.index.get(need!(typed_target(need!(bound(body, 1))))));
                    let path = need!(place_path_key(graph, place, self.meter)?);
                    append(self.meter, &mut key, path)?;
                    got!(self.extend(&mut key, bound(body, 2), Shape::Term));
                    self.push(&mut key, OrderPart::Start)?;
                    for slot in need!(bound(body, 3).map(typed_members)) {
                        got!(self.extend(&mut key, Some(slot), Shape::Term));
                    }
                    self.push(&mut key, OrderPart::End)?;
                    let rank = need!(comparison_rank(need!(bound(body, 4).and_then(spelling))));
                    self.push(&mut key, OrderPart::Number(rank))?;
                    got!(self.extend(&mut key, bound(body, 5), Shape::Quantity));
                } else {
                    self.push(&mut key, OrderPart::Number(1))?;
                    let name = need!(operation_name(graph, bound(body, 1)));
                    self.push(&mut key, OrderPart::Word(Word::Borrowed(name)))?;
                    let member = need!(text_member(body, 2));
                    self.push(&mut key, OrderPart::Word(Word::Borrowed(member)))?;
                    let rank = need!(comparison_rank(need!(bound(body, 3).and_then(spelling))));
                    self.push(&mut key, OrderPart::Number(rank))?;
                    got!(self.extend(&mut key, bound(body, 4), Shape::Quantity));
                }
            }
            CheckedNodeKind::TimedModel(TimedModelForm::Reset) => {
                if bound(body, 0).and_then(spelling) == Some("place") {
                    self.push(&mut key, OrderPart::Number(0))?;
                    let place = *need!(graph.index.get(need!(typed_target(need!(bound(body, 2))))));
                    let path = need!(place_path_key(graph, place, self.meter)?);
                    append(self.meter, &mut key, path)?;
                    let name = need!(operation_name(graph, bound(body, 1)));
                    self.push(&mut key, OrderPart::Word(Word::Borrowed(name)))?;
                    got!(self.extend(&mut key, bound(body, 6), Shape::Term));
                    self.push(&mut key, OrderPart::Start)?;
                    for binder in need!(bound(body, 5).map(typed_members)) {
                        got!(self.extend(&mut key, Some(binder), Shape::Term));
                    }
                    self.push(&mut key, OrderPart::End)?;
                    got!(self.extend(&mut key, bound(body, 3), Shape::Term));
                    self.push(&mut key, OrderPart::Start)?;
                    for slot in need!(bound(body, 4).map(typed_members)) {
                        got!(self.extend(&mut key, Some(slot), Shape::Term));
                    }
                    self.push(&mut key, OrderPart::End)?;
                    got!(self.extend(&mut key, bound(body, 7), Shape::Quantity));
                    self.push(
                        &mut key,
                        OrderPart::Number(if bound(body, 8).is_some() { 1 } else { 0 }),
                    )?;
                    if let Some(point_anchor) = bound(body, 8) {
                        got!(self.extend(&mut key, Some(point_anchor), Shape::Term));
                    }
                } else {
                    self.push(&mut key, OrderPart::Number(1))?;
                    let name = need!(operation_name(graph, bound(body, 1)));
                    self.push(&mut key, OrderPart::Word(Word::Borrowed(name)))?;
                    let member = need!(text_member(body, 2));
                    self.push(&mut key, OrderPart::Word(Word::Borrowed(member)))?;
                    got!(self.extend(&mut key, bound(body, 3), Shape::Quantity));
                    self.push(
                        &mut key,
                        OrderPart::Number(if bound(body, 4).is_some() { 1 } else { 0 }),
                    )?;
                    if let Some(point_anchor) = bound(body, 4) {
                        got!(self.extend(&mut key, Some(point_anchor), Shape::Term));
                    }
                }
            }
            CheckedNodeKind::TimedModel(TimedModelForm::Guard) => {
                let name = need!(operation_name(graph, bound(body, 0)));
                self.push(&mut key, OrderPart::Word(Word::Borrowed(name)))?;
                self.push(
                    &mut key,
                    OrderPart::Number(if bound(body, 2).is_some() { 1 } else { 0 }),
                )?;
                if let Some(point_anchor) = bound(body, 2) {
                    got!(self.extend(&mut key, Some(point_anchor), Shape::Term));
                }
            }
            CheckedNodeKind::TimedModel(TimedModelForm::Invariant) => {
                self.push(&mut key, OrderPart::Start)?;
                let bounds_index = if is_quantified_binders(typed_members(body).get(1)) {
                    2
                } else {
                    1
                };
                for bound_term in need!(bound(body, bounds_index).map(typed_members)) {
                    let bound_position = *need!(graph.index.get(need!(typed_target(bound_term))));
                    let inner = need!(self.inner(bound_position)?);
                    append(self.meter, &mut key, inner)?;
                }
                self.push(&mut key, OrderPart::End)?;
                got!(self.extend(&mut key, bound(body, 0), Shape::Term));
            }
            CheckedNodeKind::TimedModel(TimedModelForm::Urgency) => {
                let first = need!(text_member(body, 0));
                self.push(&mut key, OrderPart::Word(Word::Borrowed(first)))?;
                let second = text_member(body, 2).unwrap_or_default();
                self.push(&mut key, OrderPart::Word(Word::Borrowed(second)))?;
            }
            _ => return Ok(None),
        }
        Ok(Some(key))
    }
}

#[implements("FR-038-AC-26")]
fn structural_order_key<'g>(
    graph: &Graph<'g>,
    position: usize,
    active: &mut [bool],
    meter: &mut WorkMeter,
    at: WorkAt<'_>,
) -> Result<Option<Vec<OrderPart<'g>>>, ValidationFailure> {
    KeyWork {
        graph,
        active,
        meter,
        at,
    }
    .inner(position)
}

#[ix_trace_rs::string_edge]
fn comparison_rank(value: &str) -> Option<u64> {
    Some(match value {
        "lt" => 0,
        "le" => 1,
        "eq" => 2,
        "ge" => 3,
        "gt" => 4,
        _ => return None,
    })
}

/// A source-map entry may add an earlier region to an existing node. Keep
/// the minimum across every occurrence and region, independently of node id.
fn search_id_refs(
    rows: &[&CheckedNodeId],
    target: &CheckedNodeId,
    meter: &mut WorkMeter,
) -> Result<Result<usize, usize>, ValidationFailure> {
    let mut lower = 0;
    let mut upper = rows.len();
    while lower < upper {
        let middle = lower + (upper - lower) / 2;
        match meter.compare_ids(rows[middle], target)? {
            Ordering::Less => lower = middle + 1,
            Ordering::Equal => return Ok(Ok(middle)),
            Ordering::Greater => upper = middle,
        }
    }
    Ok(Err(lower))
}
fn insert_id_ref<'a>(
    rows: &mut Vec<&'a CheckedNodeId>,
    target: &'a CheckedNodeId,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    match search_id_refs(rows, target, meter)? {
        Ok(_) => Ok(false),
        Err(position) => {
            meter.room(rows, 1)?;
            rows.insert(position, target);
            Ok(true)
        }
    }
}

fn matches_id(
    actual: Option<&CheckedNodeId>,
    expected: &CheckedNodeId,
    meter: &mut WorkMeter,
) -> Result<bool, ValidationFailure> {
    match actual {
        Some(actual) => Ok(meter.compare_ids(actual, expected)?.is_eq()),
        None => Ok(false),
    }
}

fn find_id<T>(
    rows: &[(&CheckedNodeId, T)],
    target: &CheckedNodeId,
    meter: &mut WorkMeter,
) -> Result<Option<usize>, ValidationFailure> {
    let mut lower = 0;
    let mut upper = rows.len();
    while lower < upper {
        let middle = lower + (upper - lower) / 2;
        if meter.compare_ids(rows[middle].0, target)?.is_lt() {
            lower = middle + 1;
        } else {
            upper = middle;
        }
    }
    match rows.get(lower) {
        Some((id, _)) if meter.compare_ids(id, target)?.is_eq() => Ok(Some(lower)),
        _ => Ok(None),
    }
}

// The depth belongs to the retained identities themselves, including any
// foreign-package operands. Memoizing by borrowed address visits a shared DAG
// only once; both traversal scratch vectors are paid before each growth.
fn identity_depth<'a>(
    ids: impl Iterator<Item = &'a CheckedNodeId>,
    meter: &mut WorkMeter,
) -> Result<usize, ValidationFailure> {
    struct Frame<'a> {
        id: &'a CheckedNodeId,
        next: usize,
        depth: usize,
    }
    let mut pending: Vec<Frame<'a>> = Vec::new();
    let mut depths: Vec<(*const CheckedNodeId, usize)> = Vec::new();
    let mut maximum = 0;
    for id in ids {
        if let Ok(position) = depths.binary_search_by_key(&std::ptr::from_ref(id), |row| row.0) {
            maximum = maximum.max(depths[position].1);
            continue;
        }
        meter.push(
            &mut pending,
            Frame {
                id,
                next: 0,
                depth: 0,
            },
        )?;
        while let Some(frame) = pending.last_mut() {
            if let Some(segment) = frame.id.path.get(frame.next) {
                frame.next += 1;
                if let CheckedNodePathSegment::Node(child) = segment {
                    match depths.binary_search_by_key(&std::sync::Arc::as_ptr(child), |row| row.0) {
                        Ok(position) => {
                            frame.depth = frame.depth.max(depths[position].1.saturating_add(1))
                        }
                        Err(_) => meter.push(
                            &mut pending,
                            Frame {
                                id: child,
                                next: 0,
                                depth: 0,
                            },
                        )?,
                    }
                }
            } else {
                let Some(frame) = pending.pop() else { break };
                let pointer = std::ptr::from_ref(frame.id);
                if let Err(position) = depths.binary_search_by_key(&pointer, |row| row.0) {
                    meter.room(&mut depths, 1)?;
                    depths.insert(position, (pointer, frame.depth));
                }
                maximum = maximum.max(frame.depth);
                if let Some(parent) = pending.last_mut() {
                    parent.depth = parent.depth.max(frame.depth.saturating_add(1));
                }
            }
        }
    }
    Ok(maximum)
}

fn paid_id_order<'a>(
    ids: impl Iterator<Item = &'a CheckedNodeId> + Clone,
    count: usize,
    meter: &mut WorkMeter,
) -> Result<CheckedNodeIdOrder<'a>, ValidationFailure> {
    let capacity = if count > 1
        && ids.clone().any(|id| {
            id.path
                .iter()
                .any(|step| matches!(step, CheckedNodePathSegment::Node(_)))
        }) {
        identity_depth(ids, meter)?
    } else {
        0
    };
    meter.reserve(CheckedNodeIdOrder::bytes(capacity))?;
    Ok(CheckedNodeIdOrder::with_capacity(capacity))
}

/// The result is one entry per node, in id order.
fn source_order_keys<'a>(
    source_map: &'a [CheckedSourceMapEntry],
    meter: &mut WorkMeter,
) -> Result<Vec<(&'a CheckedNodeId, SourceOrderKey<'a>)>, ValidationFailure> {
    let regions = source_map.iter().fold(0_usize, |sum, entry| {
        sum.saturating_add(entry.regions.len())
    });
    let mut keys: Vec<(&CheckedNodeId, SourceOrderKey<'_>)> = meter.vec(regions)?;
    for (at, entry) in source_map.iter().enumerate() {
        meter.at_row("source_map", at);
        for region in &entry.regions {
            work(meter, Path::root().key("source_map"), 1)?;
            keys.push((
                &entry.node_id,
                (region.source.identity.as_ref(), region.start, region.end),
            ));
        }
    }
    let mut order = paid_id_order(keys.iter().map(|row| row.0), keys.len(), meter)?;
    keys.sort_unstable_by(|left, right| {
        order
            .compare_bounded(left.0, right.0)
            .then(left.1.cmp(&right.1))
    });
    keys.dedup_by(|later, earlier| order.compare_bounded(later.0, earlier.0).is_eq());
    Ok(keys)
}

struct OrderAt<'a> {
    base: Path,
    nested: Option<&'a [Step<'static>]>,
}

#[implements("FSpec-FR-322-AC-569")]
#[implements("FR-038-AC-26", "FR-038-AC-508")]
fn check_reference_order<'g>(
    graph: &Graph<'g>,
    members: &'g [CheckedTerm],
    at: OrderAt<'_>,
    first_index: usize,
    keys: &[(&CheckedNodeId, SourceOrderKey<'_>)],
    active: &mut [bool],
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    let mut previous: Option<(SourceOrderKey<'_>, Vec<OrderPart<'g>>)> = None;
    for (index, member) in members.iter().enumerate() {
        let member_at = at.base.key("members").index(index + first_index);
        let nested = Trail::Base(at.nested.unwrap_or(&[]));
        let nested_members = nested.key("members");
        let nested_member = nested_members.index(index + first_index);
        let site = match at.nested {
            Some(_) => stage_storage::Site::new(
                super::PackageReadStage::Graph,
                match at.base.steps[2] {
                    Step::Index(position) => position,
                    _ => 0,
                },
                "guard_family_order",
                nested_member,
            ),
            None => member_at.site(),
        };
        let charge = if at.nested.is_some() {
            WorkAt::Scoped(site)
        } else {
            WorkAt::Legacy(site)
        };
        work(meter, charge, 1)?;
        let Some(target) = typed_target(member) else {
            continue;
        };
        let member_key = match graph.index.get(target) {
            Some(&target) => structural_order_key(graph, target, active, meter, charge)?,
            None => None,
        };
        let source = find_id(keys, target, meter)?.map(|position| keys[position].1);
        let key = source.zip(member_key);
        // Graph-shape and source-map checks have already validated every
        // reference and region. Their refusal has precedence over this step.
        let Some(key) = key else {
            continue;
        };
        work(
            meter,
            charge,
            u64::try_from(key.1.len()).unwrap_or(u64::MAX),
        )?;
        if let Some(before) = previous.as_ref() {
            let order = match key.0.cmp(&before.0) {
                Ordering::Equal => compare_keys(&key.1, &before.1, meter)?,
                order => order,
            };
            if order != Ordering::Greater {
                return Err(stage_storage::refuse(
                    meter,
                    &site,
                    Refusal::new(CheckedPackageRefusalCode::InvalidSemanticGraph, site.at),
                ));
            }
        }
        previous = Some(key);
    }
    Ok(())
}

#[implements("FSpec-FR-322-AC-569")]
fn check_timed_reference_order(
    graph: &Graph<'_>,
    source_map: &[CheckedSourceMapEntry],
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    let keys = source_order_keys(source_map, meter)?;
    // The positions on the reference path the key walk is on.
    let mut active = meter.filled(graph.nodes.len(), false)?;
    for position in 0..graph.nodes.len() {
        let Some(body) = graph.terms.get(position).and_then(Option::as_ref) else {
            continue;
        };
        let bindings: &[usize] = match graph.kinds.get(position) {
            Some(CheckedNodeKind::TimedModel(TimedModelForm::Model)) => &[3, 4, 5, 6, 7, 8],
            Some(CheckedNodeKind::TimedModel(TimedModelForm::Invariant))
                if is_quantified_binders(typed_members(body).get(1)) =>
            {
                &[2]
            }
            Some(CheckedNodeKind::TimedModel(TimedModelForm::Invariant)) => &[1],
            _ => &[],
        };
        for &binding in bindings {
            check_reference_order(
                graph,
                bound(body, binding).map(typed_members).unwrap_or_default(),
                OrderAt {
                    base: binding_at(position, binding),
                    nested: None,
                },
                0,
                &keys,
                &mut active,
                meter,
            )?;
        }
        if graph.kinds.get(position) != Some(&CheckedNodeKind::TimedModel(TimedModelForm::Guard)) {
            continue;
        }
        scoped_guards::order(graph, position, body, &keys, &mut active, meter)?;
        for (part_index, part) in bound(body, 1)
            .map(typed_members)
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let at = binding_at(position, 1).key("members").index(part_index);
            let first_constraint = guard_part_constraint_start(part);
            if let Some(members) = typed_members(part).get(first_constraint..) {
                check_reference_order(
                    graph,
                    members,
                    OrderAt {
                        base: at,
                        nested: None,
                    },
                    first_constraint,
                    &keys,
                    &mut active,
                    meter,
                )?;
            }
        }
    }
    Ok(())
}

/// Refuses a list member that is not above its predecessor in structural order.
fn not_above(meter: &mut WorkMeter, at: Path) -> ValidationFailure {
    stage_storage::refuse(
        meter,
        &at.site(),
        Refusal::new(CheckedPackageRefusalCode::InvalidSemanticGraph, at.trail()),
    )
}

/// The order of two `clock_predicate` parts (FSpec FR-322 "Clock-reading
/// predicate expression"), which a writer calls to list them.
///
/// A part is given as its key nodes: the predicate node, then the constraint
/// nodes in their listed order. Each id is the node's structural key (its
/// rebuilt `node_id`, never one still holding operand-slot numbers), so ids
/// compare in FSpec FR-322's ascending node-id order. Parts compare their key
/// nodes in turn, and a part that is a proper prefix of the other sorts first.
/// The V2 reader refuses a list that is not strictly ascending in this order.
#[implements("FR-038-AC-650")]
pub fn clock_predicate_part_order(left: &[&CheckedNodeId], right: &[&CheckedNodeId]) -> Ordering {
    let order: Result<Ordering, std::convert::Infallible> =
        part_order(left, right, |left, right| Ok(left.cmp(right)));
    match order {
        Ok(order) => order,
        Err(never) => match never {},
    }
}

/// The part order itself, over whichever form of node key the caller compares:
/// the reader compares its graph's key ranks and charges what it must.
#[implements("FR-038-AC-650")]
fn part_order<K, E>(
    left: &[K],
    right: &[K],
    mut compare: impl FnMut(&K, &K) -> Result<Ordering, E>,
) -> Result<Ordering, E> {
    for (left, right) in left.iter().zip(right) {
        match compare(left, right)? {
            Ordering::Equal => {}
            order => return Ok(order),
        }
    }
    Ok(left.len().cmp(&right.len()))
}

/// Joins every `clock_predicate` node: a Boolean type, a Boolean predicate that
/// is not itself a `clock_predicate`, `clock_constraint` targets, and strictly
/// ascending constraints and parts (FSpec FR-475-AC-7, FR-322-AC-556). Returns
/// the constraints the parts name, in id order.
#[implements("FR-038-AC-649", "FR-038-AC-650")]
fn check_clock_predicates<'g>(
    graph: &Graph<'g>,
    structural_keys: &[std::sync::Arc<CheckedNodeId>],
    meter: &mut WorkMeter,
) -> Result<Vec<&'g CheckedNodeId>, ValidationFailure> {
    let terms: &'g [Option<CheckedTerm>] = graph.terms;
    let predicate_form = CheckedNodeKind::Expression(ExpressionForm::ClockPredicate);
    let mut named = Vec::new();
    // The positions on the reference path a key walk is on.
    let mut active: Vec<bool> = Vec::new();
    for &position in graph.index.values() {
        if graph.kinds.get(position) != Some(&predicate_form) {
            continue;
        }
        work(meter, node_path(position), 1)?;
        if active.is_empty() {
            active = meter.filled(graph.nodes.len(), false)?;
        }
        if !graph.is_boolean(position) {
            return Err(graph.issue(
                meter,
                position,
                CheckedPackageRefusalCause::TimedNodeReference,
                node_path(position).key("semantic_type"),
            ));
        }
        let Some(body) = terms.get(position).and_then(Option::as_ref) else {
            continue;
        };
        let mut previous_part: Option<Vec<ResolvedKey<'_>>> = None;
        for (part_index, part) in bound(body, 0)
            .map(typed_members)
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let part_at = binding_at(position, 0).key("members").index(part_index);
            work(meter, part_at, 1)?;
            let predicate_at = part_at.key("members").index(0).key("value").key("target");
            let predicate =
                graph.target(meter, position, bound(part, 0), predicate_at, |kind| {
                    kind != predicate_form
                        && matches!(
                            kind,
                            CheckedNodeKind::Expression(_)
                                | CheckedNodeKind::Value(ValueForm::Literal)
                        )
                })?;
            if !graph.is_boolean(predicate) {
                return Err(graph.issue(
                    meter,
                    position,
                    CheckedPackageRefusalCause::TimedNodeReference,
                    predicate_at,
                ));
            }
            let mut part_key = Vec::new();
            meter.push(
                &mut part_key,
                graph.index.resolved_at(predicate, structural_keys),
            )?;
            let mut previous_constraint: Option<Vec<OrderPart<'g>>> = None;
            for (index, member) in typed_members(part).iter().enumerate().skip(1) {
                let member_at = part_at.key("members").index(index);
                let target = graph.target(
                    meter,
                    position,
                    Some(member),
                    member_at.key("target"),
                    |kind| kind == CheckedNodeKind::TimedModel(TimedModelForm::Constraint),
                )?;
                insert_id_ref(&mut named, &graph.nodes[target].node_id, meter)?;
                meter.push(
                    &mut part_key,
                    graph.index.resolved_at(target, structural_keys),
                )?;
                let Some(next) = structural_order_key(
                    graph,
                    target,
                    &mut active,
                    meter,
                    member_at.site().into(),
                )?
                else {
                    continue;
                };
                work(
                    meter,
                    member_at,
                    u64::try_from(next.len()).unwrap_or(u64::MAX),
                )?;
                if let Some(before) = previous_constraint.as_ref() {
                    if compare_keys(&next, before, meter)? != Ordering::Greater {
                        return Err(not_above(meter, member_at));
                    }
                }
                previous_constraint = Some(next);
            }
            work(
                meter,
                part_at,
                u64::try_from(part_key.len()).unwrap_or(u64::MAX),
            )?;
            if let Some(before) = previous_part.as_ref() {
                let order = part_order(&part_key, before, |left, right| left.order(right, meter))?;
                if order != Ordering::Greater {
                    return Err(not_above(meter, part_at));
                }
            }
            previous_part = Some(part_key);
        }
    }
    Ok(named)
}

/// Resolve a clause's model subject, leaving trace subjects without a model join.
fn clause_model_subject<'a>(graph: &'a Graph<'_>, position: usize) -> Option<&'a CheckedNodeId> {
    model_subject_of(graph.nodes, graph.kinds, graph.terms, graph.index, position)
}

/// Whether the clause at `position` ranges over a model subject, as opposed to
/// a trace subject.
pub(super) fn is_model_subject_clause<B>(
    nodes: &[super::CheckedSemanticNodeV2<B>],
    kinds: &[CheckedNodeKind],
    terms: &[Option<CheckedTerm>],
    index: &GraphIndex<'_>,
    position: usize,
) -> bool {
    model_subject_of(nodes, kinds, terms, index, position).is_some()
        || hybrid_subject(nodes, kinds, terms, index, position)
}

/// Whether the clause's `over` parameter is typed by a hybrid model, whose
/// time is the model's and which carries no clock row.
fn hybrid_subject<B>(
    nodes: &[super::CheckedSemanticNodeV2<B>],
    kinds: &[CheckedNodeKind],
    terms: &[Option<CheckedTerm>],
    index: &GraphIndex<'_>,
    position: usize,
) -> bool {
    let Some(Some(CheckedTerm::Application { arguments, .. })) = terms.get(position) else {
        return false;
    };
    let Some(&parameter) = arguments
        .first()
        .and_then(typed_target)
        .and_then(|target| index.get(target))
    else {
        return false;
    };
    kinds.get(parameter) == Some(&CheckedNodeKind::Value(ValueForm::Parameter))
        && index
            .get(&nodes[parameter].semantic_type)
            .and_then(|&at| kinds.get(at))
            == Some(&CheckedNodeKind::Hybrid(super::HybridForm::Model))
}

fn model_subject_of<'a, B>(
    nodes: &'a [super::CheckedSemanticNodeV2<B>],
    kinds: &[CheckedNodeKind],
    terms: &'a [Option<CheckedTerm>],
    index: &GraphIndex<'_>,
    position: usize,
) -> Option<&'a CheckedNodeId> {
    let CheckedTerm::Application { arguments, .. } = terms.get(position)?.as_ref()? else {
        return None;
    };
    let parameter = *index.get(typed_target(arguments.first()?)?)?;
    if kinds.get(parameter) != Some(&CheckedNodeKind::Value(ValueForm::Parameter)) {
        return None;
    }
    let type_id = &nodes[parameter].semantic_type;
    let type_position = *index.get(type_id)?;
    match kinds.get(type_position)? {
        CheckedNodeKind::Model(_) => Some(type_id),
        CheckedNodeKind::CompositeType(CompositeTypeForm::Reference) => {
            let target = typed_members(terms.get(type_position)?.as_ref()?).first()?;
            let model = typed_target(target)?;
            let model_position = *index.get(model)?;
            matches!(kinds.get(model_position), Some(CheckedNodeKind::Model(_))).then_some(model)
        }
        _ => None,
    }
}

/// The four admitted identities of a selected model-time binding.
#[derive(Clone, Copy)]
pub(super) struct ModelTimeBinding<'a> {
    /// The checked timed-model root.
    pub timed_root: &'a CheckedNodeId,
    /// The clause's model subject.
    pub model: &'a CheckedNodeId,
    /// The checked time source.
    pub source: &'a CheckedNodeId,
    /// The source's exact unit.
    pub unit: &'a CheckedNodeId,
}

/// Find the admitted model-time source without allocating or inspecting an
/// uncharged timed root. A trace subject has no checked-model source.
pub(super) fn admitted_model_time<'a, E>(
    package: &'a super::CheckedPackageV2,
    clause: &CheckedNodeId,
    mut charge: impl FnMut(&CheckedNodeId) -> Result<(), E>,
) -> Result<Option<ModelTimeBinding<'a>>, E> {
    let Some(CheckedTerm::Application { arguments, .. }) = package.term(clause) else {
        return Ok(None);
    };
    let Some(parameter) = arguments.first().and_then(typed_target) else {
        return Ok(None);
    };
    let Some(parameter_node) = package.node(parameter) else {
        return Ok(None);
    };
    let type_id = &parameter_node.semantic_type;
    let model = match package.node_kind(type_id) {
        Some(CheckedNodeKind::Model(_)) => Some(type_id),
        Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Reference)) => package
            .term(type_id)
            .and_then(|term| typed_members(term).first())
            .and_then(typed_target)
            .filter(|target| matches!(package.node_kind(target), Some(CheckedNodeKind::Model(_)))),
        _ => None,
    };
    let Some(model) = model else {
        return Ok(None);
    };
    for &position in &package.timed_model_roots {
        let root = &package.resolved_graph().nodes[position];
        charge(&root.node_id)?;
        let Some(body) = package.term(&root.node_id) else {
            continue;
        };
        if bound(body, 0).and_then(typed_target) != Some(model) {
            continue;
        }
        let Some(source) = bound(body, 2).and_then(typed_target) else {
            continue;
        };
        charge(source)?;
        let Some(unit) = package
            .term(source)
            .and_then(|body| bound(body, 1))
            .and_then(typed_target)
        else {
            continue;
        };
        charge(unit)?;
        return Ok(Some(ModelTimeBinding {
            timed_root: &root.node_id,
            model,
            source,
            unit,
        }));
    }
    Ok(None)
}

/// The kind, and for a tick source the exact period spelling, of one admitted
/// checked time source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AdmittedTimeSource<'a> {
    Dense,
    Tick { period: &'a str },
}

/// Read the admitted `kind` and `period` bindings of one checked time source.
pub(super) fn admitted_time_source<'a>(
    package: &'a super::CheckedPackageV2,
    source: &CheckedNodeId,
) -> Option<AdmittedTimeSource<'a>> {
    let body = package.term(source)?;
    match TimeSourceKind::from_wire(text_member(body, 0)?)? {
        TimeSourceKind::Dense => Some(AdmittedTimeSource::Dense),
        TimeSourceKind::Tick => Some(AdmittedTimeSource::Tick {
            period: bound(body, 4).and_then(spelling)?,
        }),
    }
}

/// The `model` and `operation` references of an admitted tick time source.
pub(super) fn tick_source_references<'a>(
    package: &'a super::CheckedPackageV2,
    source: &CheckedNodeId,
) -> Option<(&'a CheckedNodeId, &'a CheckedNodeId)> {
    let body = package.term(source)?;
    Some((
        bound(body, 2).and_then(typed_target)?,
        bound(body, 3).and_then(typed_target)?,
    ))
}

/// The `operation` text of an admitted `operation_anchor` node.
#[ix_trace_rs::string_edge]
pub(super) fn anchor_operation_text<'a>(
    package: &'a super::CheckedPackageV2,
    node: &CheckedNodeId,
) -> Option<&'a str> {
    let term = package.term(node)?;
    typed_members(term).iter().find_map(|member| match member {
        CheckedTerm::Binding { name, value, .. } if name.as_ref() == "operation" => spelling(value),
        _ => None,
    })
}

/// A checked model-time binding borrowed from one admitted Timed clause.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CheckedModelTimeRead<'a> {
    clause: &'a CheckedNodeId,
    timed_root: &'a CheckedNodeId,
    model: &'a CheckedNodeId,
    source: &'a CheckedNodeId,
    unit: &'a CheckedNodeId,
    work: u64,
}

impl<'a> CheckedModelTimeRead<'a> {
    /// The Timed clause read by this call.
    pub fn clause(&self) -> &'a CheckedNodeId {
        self.clause
    }
    /// The checked timed-model root.
    pub fn timed_root(&self) -> &'a CheckedNodeId {
        self.timed_root
    }
    /// The clause's selected model subject.
    pub fn model(&self) -> &'a CheckedNodeId {
        self.model
    }
    /// The root's checked time source.
    pub fn source(&self) -> &'a CheckedNodeId {
        self.source
    }
    /// The source's exact admitted time unit.
    pub fn unit(&self) -> &'a CheckedNodeId {
        self.unit
    }
    /// Work charged by this read.
    pub fn work(&self) -> u64 {
        self.work
    }
}

/// Stable refusal of a bounded model-time read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedModelTimeReadErrorCode {
    /// The supplied node is not an admitted Timed clause.
    WrongClause,
    /// The next inspection exceeds the caller's finite allowance.
    WorkLimit,
}

/// No partial model-time binding is returned on a read refusal.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("model-time read refused: {code:?} at {at:?}")]
pub struct CheckedModelTimeReadError {
    /// Stable refusal code.
    pub code: CheckedModelTimeReadErrorCode,
    /// The first uncharged node, or the wrong clause.
    pub at: Box<CheckedNodeId>,
    /// Work consumed before refusal.
    pub work: u64,
    /// First refused charge, zero for a semantic refusal.
    pub attempted_work: u64,
}

impl super::CheckedPackageV2 {
    /// Read the checked source for one Timed model clause under a finite work limit.
    /// A Timed trace clause returns `None`: it reads no checked model, and its clock is its `timed` row.
    pub fn model_time_for_clause(
        &self,
        clause: &CheckedNodeId,
        work_limit: u64,
    ) -> Result<Option<CheckedModelTimeRead<'_>>, CheckedModelTimeReadError> {
        let mut work = 0;
        let mut charge = |at: &CheckedNodeId| {
            if work >= work_limit {
                return Err(CheckedModelTimeReadError {
                    code: CheckedModelTimeReadErrorCode::WorkLimit,
                    at: Box::new(at.clone()),
                    work,
                    attempted_work: 1,
                });
            }
            work += 1;
            Ok(())
        };
        charge(clause)?;
        let timed = self.node_kind(clause)
            == Some(CheckedNodeKind::Temporal(TemporalForm::TemporalClause))
            && self.term(clause).is_some_and(|term| {
                matches!(term, CheckedTerm::Application { operation, .. }
                    if operation.law_definitions().ok().is_some_and(|laws|
                        matches!(laws, [law] if TemporalProfile::from_wire(&law.identity)
                            == Some(TemporalProfile::Timed))))
            });
        if !timed {
            return Err(CheckedModelTimeReadError {
                code: CheckedModelTimeReadErrorCode::WrongClause,
                at: Box::new(clause.clone()),
                work,
                attempted_work: 0,
            });
        }
        let selected = admitted_model_time(self, clause, &mut charge)?;
        Ok(selected.map(|binding| CheckedModelTimeRead {
            clause: &self.node(clause).expect("admitted Timed clause").node_id,
            timed_root: binding.timed_root,
            model: binding.model,
            source: binding.source,
            unit: binding.unit,
            work,
        }))
    }
}

/// Join the retained timed roots, members and local typed targets in structural ID order.
#[implements("FR-038-AC-651")]
#[implements("FSpec-FR-322-AC-568", "FSpec-FR-322-AC-569")]
#[ix_trace_rs::string_edge]
#[allow(clippy::too_many_arguments)] // each argument is a separate admitted table the timed joins read
pub(super) fn validate_models<'a>(
    nodes: &'a [CheckedSemanticNodeV2],
    kinds: &'a [CheckedNodeKind],
    terms: &'a [Option<CheckedTerm>],
    index: &'a GraphIndex<'a>,
    structural_keys: &[std::sync::Arc<CheckedNodeId>],
    source_map: &[CheckedSourceMapEntry],
    owners: &ModelOwners<'_>,
    models: &[DomainModel],
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    use CheckedPackageRefusalCause as Cause;
    use TimedModelForm as Form;
    let graph = Graph {
        nodes,
        kinds,
        terms,
        index,
    };
    // Index selected FCD packages once; looking one up for each timed root
    // must not rescan every selected document.
    // Of two models with one identity the later one is kept, as a map built
    // by insertion would hold; the slice address orders them.
    let mut identified = meter.vec::<(&str, &DomainModel)>(models.len())?;
    identified.extend(models.iter().map(|model| (model.identity.as_ref(), model)));
    let models_by_identity = SortedTable::from_vec(identified, |left, right| {
        std::ptr::from_ref(*right).cmp(&std::ptr::from_ref(*left))
    });
    let root_count = index
        .values()
        .filter(|&&position| kinds.get(position) == Some(&CheckedNodeKind::TimedModel(Form::Model)))
        .count();
    let mut roots: Vec<usize> = meter.vec(root_count)?;
    // Each root names itself and every member node of its bindings.
    let mut named = root_count;
    for &position in index.values() {
        if kinds.get(position) != Some(&CheckedNodeKind::TimedModel(Form::Model)) {
            continue;
        }
        for member in typed_members(graph.body(meter, position)?).iter().skip(2) {
            if let CheckedTerm::Binding { value, .. } = member {
                named = named
                    .saturating_add(usize::from(typed_target(value).is_some()))
                    .saturating_add(typed_members(value).iter().filter_map(typed_target).count());
            }
        }
    }
    let mut represented = meter.vec::<&CheckedNodeId>(named)?;
    // The root a node belongs to, by position; `usize::MAX` for none.
    let mut root_of = meter.filled(nodes.len(), usize::MAX)?;
    for &position in index.values() {
        if kinds.get(position) != Some(&CheckedNodeKind::TimedModel(Form::Model)) {
            continue;
        }
        let body = graph.body(meter, position)?;
        roots.push(position);
        represented.push(&nodes[position].node_id);
        root_of[position] = position;
        for (member_index, member) in typed_members(body).iter().enumerate().skip(2) {
            work(meter, binding_at(position, member_index), 1)?;
            let CheckedTerm::Binding { value, .. } = member else {
                continue;
            };
            if let Some(key) = typed_target(value) {
                represented.push(key);
                if let Some(&child) = index.get(key) {
                    root_of[child] = position;
                }
            }
            for child in typed_members(value) {
                if let Some(key) = typed_target(child) {
                    represented.push(key);
                    if let Some(&child) = index.get(key) {
                        root_of[child] = position;
                    }
                }
            }
        }
    }
    let mut order = paid_id_order(represented.iter().copied(), represented.len(), meter)?;
    represented.sort_unstable_by(|left, right| order.compare_bounded(left, right));
    represented.dedup_by(|left, right| order.compare_bounded(left, right).is_eq());
    if !roots.is_empty() {
        check_timed_reference_order(&graph, source_map, meter)?;
    }
    for &position in index.values() {
        let Some(CheckedNodeKind::TimedModel(_)) = kinds.get(position).copied() else {
            continue;
        };
        if roots.is_empty() {
            return Err(graph.issue(
                meter,
                position,
                Cause::MissingTimedModel,
                Path::root().key("semantic_graph").key("nodes"),
            ));
        }
        if search_id_refs(&represented, &nodes[position].node_id, meter)?.is_err() {
            return Err(graph.issue(
                meter,
                position,
                Cause::TimedNodeReference,
                node_path(position).key("body"),
            ));
        }
    }
    for &position in index.values() {
        let Some(CheckedNodeKind::TimedModel(form)) = kinds.get(position).copied() else {
            continue;
        };
        work(meter, node_path(position), 1)?;
        let body = graph.body(meter, position)?;
        let root = match root_of[position] {
            usize::MAX => position,
            root => root,
        };
        let root_body = graph.body(meter, root)?;
        let root_model = graph.target(
            meter,
            root,
            bound(root_body, 0),
            binding_at(root, 0).key("target"),
            |kind| matches!(kind, CheckedNodeKind::Model(_)),
        )?;
        match form {
            Form::Model => {
                let model = graph.target(
                    meter,
                    position,
                    bound(body, 0),
                    binding_at(position, 0),
                    |kind| matches!(kind, CheckedNodeKind::Model(_)),
                )?;
                let dimension = graph.target(
                    meter,
                    position,
                    bound(body, 1),
                    binding_at(position, 1),
                    |kind| kind == CheckedNodeKind::ScalarType(ScalarTypeForm::Dimension),
                )?;
                let source = graph.target(
                    meter,
                    position,
                    bound(body, 2),
                    binding_at(position, 2),
                    |kind| kind == CheckedNodeKind::TimedModel(Form::Source),
                )?;
                let source_body = graph.body(meter, source)?;
                let unit = graph.target(
                    meter,
                    source,
                    bound(source_body, 1),
                    binding_at(source, 1),
                    |kind| kind == CheckedNodeKind::ScalarType(ScalarTypeForm::Unit),
                )?;
                let is_base_time = is_base_time_dimension(
                    &nodes[dimension],
                    graph.terms.get(dimension).and_then(Option::as_ref),
                    &models_by_identity,
                );
                if !is_base_time
                    || !meter
                        .compare_ids(&nodes[unit].semantic_type, &nodes[dimension].node_id)?
                        .is_eq()
                {
                    return Err(graph.issue(
                        meter,
                        source,
                        Cause::InvalidTimeQuantity,
                        binding_at(source, 1).key("target"),
                    ));
                }
                if bound(source_body, 0).and_then(spelling) == Some("tick") {
                    let source_model = graph.target(
                        meter,
                        source,
                        bound(source_body, 2),
                        binding_at(source, 2).key("target"),
                        |kind| matches!(kind, CheckedNodeKind::Model(_)),
                    )?;
                    if source_model != model {
                        return Err(graph.issue(
                            meter,
                            source,
                            Cause::TimedNodeReference,
                            binding_at(source, 2).key("target"),
                        ));
                    }
                    let operation = graph.target(
                        meter,
                        source,
                        bound(source_body, 3),
                        binding_at(source, 3).key("target"),
                        |kind| kind == CheckedNodeKind::State(super::StateForm::OperationAnchor),
                    )?;
                    let operation_body = graph.body(meter, operation)?;
                    let context = graph.target(
                        meter,
                        operation,
                        bound(operation_body, 0),
                        binding_at(operation, 0).key("target"),
                        |kind| matches!(kind, CheckedNodeKind::Model(_)),
                    )?;
                    if context != source_model {
                        return Err(graph.issue(
                            meter,
                            source,
                            Cause::TimedNodeReference,
                            binding_at(source, 3).key("target"),
                        ));
                    }
                }
                for (member_index, expected) in [
                    Form::Place,
                    Form::Reset,
                    Form::Guard,
                    Form::Invariant,
                    Form::Urgency,
                    Form::Constraint,
                ]
                .into_iter()
                .enumerate()
                {
                    let member_index = member_index + 3;
                    let children = bound(body, member_index)
                        .map(typed_members)
                        .unwrap_or_default();
                    let mut seen_places: Vec<(&CheckedNodeId, &CheckedTerm)> =
                        meter.vec(children.len())?;
                    for (child_index, child) in children.iter().enumerate() {
                        let at = binding_at(position, member_index)
                            .key("members")
                            .index(child_index);
                        work(meter, at, 1)?;
                        let target = graph.target(meter, position, Some(child), at, |kind| {
                            kind == CheckedNodeKind::TimedModel(expected)
                        })?;
                        if expected == Form::Place
                            && bound(source_body, 0).and_then(spelling) == Some("tick")
                        {
                            return Err(graph.issue(
                                meter,
                                target,
                                Cause::ClockWithoutDenseTime,
                                binding_at(target, 0).key("target"),
                            ));
                        }
                        if expected == Form::Place {
                            let place = graph.body(meter, target)?;
                            let place_model =
                                bound(place, 0).and_then(typed_target).ok_or_else(|| {
                                    graph.issue(
                                        meter,
                                        target,
                                        Cause::TimedNodeReference,
                                        binding_at(target, 0),
                                    )
                                })?;
                            let place_model = index.get(place_model).copied().ok_or_else(|| {
                                graph.issue(
                                    meter,
                                    target,
                                    Cause::TimedNodeReference,
                                    binding_at(target, 0),
                                )
                            })?;
                            if place_model != model {
                                return Err(graph.issue(
                                    meter,
                                    target,
                                    Cause::TimedNodeReference,
                                    binding_at(target, 0),
                                ));
                            }
                            let path = bound(place, 1).ok_or_else(|| {
                                graph.issue(
                                    meter,
                                    target,
                                    Cause::MalformedClockPlace,
                                    binding_at(target, 1),
                                )
                            })?;
                            check_resolved_path(&graph, target, place, model, owners, meter)?;
                            for (seen_model, seen_path) in &seen_places {
                                work(meter, at, 1)?;
                                if meter
                                    .compare_ids(seen_model, &nodes[model].node_id)?
                                    .is_eq()
                                    && same_place_path(seen_path, path, meter, &at)?
                                {
                                    return Err(graph.issue(
                                        meter,
                                        position,
                                        Cause::DuplicateClockPlace,
                                        at,
                                    ));
                                }
                            }
                            seen_places.push((&nodes[model].node_id, path));
                        }
                    }
                }
            }
            Form::Source => {
                graph.target(
                    meter,
                    position,
                    bound(body, 1),
                    binding_at(position, 1),
                    |kind| kind == CheckedNodeKind::ScalarType(ScalarTypeForm::Unit),
                )?;
                if bound(body, 0).and_then(spelling) == Some("tick") {
                    graph.target(
                        meter,
                        position,
                        bound(body, 3),
                        binding_at(position, 3).key("target"),
                        |kind| kind == CheckedNodeKind::State(super::StateForm::OperationAnchor),
                    )?;
                    graph.exact(
                        position,
                        bound(body, 4),
                        true,
                        binding_at(position, 4).key("value"),
                        meter,
                    )?;
                }
            }
            Form::Place => {
                graph.target(
                    meter,
                    position,
                    bound(body, 0),
                    binding_at(position, 0),
                    |kind| matches!(kind, CheckedNodeKind::Model(_)),
                )?;
            }
            Form::Reset | Form::Constraint => {
                if form == Form::Constraint {
                    validate_point_anchor_placement(
                        &graph, meter, position, body, None, None, root_model, false,
                    )?;
                }
                let place = bound(body, 0).and_then(spelling) == Some("place");
                if place {
                    let place_index = if form == Form::Reset { 2 } else { 1 };
                    let (owner_index, slots_index) =
                        if form == Form::Reset { (3, 4) } else { (2, 3) };
                    let anchor = if form == Form::Reset {
                        Some(graph.anchor(
                            meter,
                            position,
                            bound(body, 1),
                            binding_at(position, 1).key("target"),
                            root_model,
                        )?)
                    } else {
                        None
                    };
                    if let Some(anchor) = anchor {
                        validate_point_anchor_placement(
                            &graph,
                            meter,
                            position,
                            body,
                            Some(8),
                            Some(anchor),
                            root_model,
                            false,
                        )?;
                    }
                    let place_position = graph.place_terms(
                        position,
                        body,
                        PlaceBindings {
                            place: place_index,
                            owner: owner_index,
                            slots: slots_index,
                        },
                        root_model,
                        owners,
                        meter,
                    )?;
                    if let Some(anchor) = anchor {
                        if !graph.frame_writes_place(meter, anchor, place_position, root_model)? {
                            return Err(graph.issue(
                                meter,
                                position,
                                Cause::TimedNodeReference,
                                binding_at(position, place_index).key("target"),
                            ));
                        }
                        let slots = bound(body, 4).map(typed_members).unwrap_or_default();
                        let binders = bound(body, 5).map(typed_members).unwrap_or_default();
                        let mut previous_slot = None;
                        for (binder_index, binder) in binders.iter().enumerate() {
                            let at = binding_at(position, 5)
                                .key("members")
                                .index(binder_index)
                                .key("target");
                            let binder_target =
                                graph.target(meter, position, Some(binder), at, |kind| {
                                    kind == CheckedNodeKind::Value(ValueForm::Parameter)
                                })?;
                            let mut slot_index = None;
                            for (index, slot) in slots.iter().enumerate() {
                                if matches_id(
                                    typed_target(slot),
                                    &nodes[binder_target].node_id,
                                    meter,
                                )? {
                                    slot_index = Some(index);
                                    break;
                                }
                            }
                            let Some(slot_index) = slot_index else {
                                return Err(graph.issue(
                                    meter,
                                    position,
                                    Cause::TimedNodeReference,
                                    at,
                                ));
                            };

                            if previous_slot.is_some_and(|previous| slot_index <= previous) {
                                return Err(graph.issue(
                                    meter,
                                    position,
                                    Cause::TimedNodeReference,
                                    at,
                                ));
                            }
                            previous_slot = Some(slot_index);
                        }
                        graph.boolean(
                            meter,
                            position,
                            bound(body, 6),
                            binding_at(position, 6).key("target"),
                        )?;
                    }
                } else {
                    let anchor = graph.anchor(
                        meter,
                        position,
                        bound(body, 1),
                        binding_at(position, 1).key("target"),
                        root_model,
                    )?;
                    if form == Form::Reset {
                        validate_point_anchor_placement(
                            &graph,
                            meter,
                            position,
                            body,
                            Some(4),
                            Some(anchor),
                            root_model,
                            false,
                        )?;
                    }
                    let parameter_name = bound(body, 2).and_then(spelling).unwrap_or_default();
                    let operation_name = graph
                        .terms
                        .get(anchor)
                        .and_then(Option::as_ref)
                        .and_then(|body| bound(body, 1))
                        .and_then(spelling)
                        .unwrap_or_default();
                    // A source root's operations are not resolved here: the
                    // identity-row join checks the parameter (FR-374).
                    let source_root =
                        source_place::source_root_identity(&nodes[root_model]).is_some();
                    let parameter_is_clock = source_root || {
                        let model_owner = owners.recover(&nodes[root_model]).map_err(|_| {
                            graph.issue(
                                meter,
                                position,
                                Cause::TimedNodeReference,
                                binding_at(position, 2),
                            )
                        })?;
                        let mut budget =
                            Budget::new(meter, model_owner.package.root, model_owner.package.bytes);
                        let declared = model_owner.package.resolve(
                            model_owner.node,
                            MemberKind::Operation,
                            operation_name,
                            &mut budget,
                        );
                        let parameter = match declared {
                            Ok(Resolved::Operation(operation)) => operation
                                .parameters
                                .iter()
                                .find(|parameter| parameter.name.as_deref() == Some(parameter_name))
                                .cloned(),
                            Err(ModelFailure::Limit(failure)) => return Err(failure),
                            _ => None,
                        };
                        parameter.is_some_and(|parameter| {
                            matches!(
                                parameter.type_ref,
                                Some(SelectedTypeRef::Native(
                                    super::model_members::NativeTypeRef::Clock
                                ))
                            )
                        })
                    };
                    if !parameter_is_clock {
                        return Err(graph.issue(
                            meter,
                            position,
                            Cause::TimedNodeReference,
                            binding_at(position, 2),
                        ));
                    }
                    if form == Form::Reset
                        && !frame_writes_clock(&graph, anchor, root_model, owners, meter)?
                    {
                        return Err(graph.issue(
                            meter,
                            position,
                            Cause::TimedNodeReference,
                            binding_at(position, 1).key("target"),
                        ));
                    }
                }
                let amount = match (form, place) {
                    (Form::Reset, true) => 7,
                    (Form::Reset, false) => 3,
                    (Form::Constraint, true) => 5,
                    (Form::Constraint, false) => 4,
                    _ => unreachable!(),
                };
                graph.exact(
                    position,
                    bound(body, amount),
                    false,
                    binding_at(position, amount),
                    meter,
                )?;
                let unit = match bound(body, amount) {
                    Some(CheckedTerm::Literal {
                        type_id,
                        value_kind: LiteralKind::Quantity,
                        ..
                    }) => Some(type_id),
                    _ => None,
                };
                if !unit
                    .and_then(|id| index.get(id))
                    .and_then(|&p| kinds.get(p))
                    .is_some_and(|kind| *kind == CheckedNodeKind::ScalarType(ScalarTypeForm::Unit))
                {
                    return Err(graph.issue(
                        meter,
                        position,
                        Cause::InvalidTimeQuantity,
                        binding_at(position, amount).key("type"),
                    ));
                }
            }
            Form::Guard => {
                let anchor = graph.anchor(
                    meter,
                    position,
                    bound(body, 0),
                    binding_at(position, 0).key("target"),
                    root_model,
                )?;
                validate_point_anchor_placement(
                    &graph,
                    meter,
                    position,
                    body,
                    Some(2),
                    Some(anchor),
                    root_model,
                    true,
                )?;
                scoped_guards::validate(&graph, position, body, anchor, owners, meter)?;
                for (part_index, part) in bound(body, 1)
                    .map(typed_members)
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                {
                    let at = binding_at(position, 1).key("members").index(part_index);
                    if scoped_guards::families(part).is_some() {
                        continue;
                    }
                    graph.boolean(
                        meter,
                        position,
                        bound(part, 0),
                        at.key("members").index(0).key("value").key("target"),
                    )?;
                    let first_constraint = guard_part_constraint_start(part);
                    let mut slots = Vec::new();

                    for (constraint_index, constraint) in typed_members(part)
                        .iter()
                        .enumerate()
                        .skip(first_constraint)
                    {
                        let at = at.key("members").index(constraint_index).key("target");
                        let target =
                            graph.target(meter, position, Some(constraint), at, |kind| {
                                kind == CheckedNodeKind::TimedModel(Form::Constraint)
                            })?;
                        let constraint_body = graph.body(meter, target)?;
                        extend_place_slots(&mut slots, constraint_body, meter)?;
                        if bound(constraint_body, 0).and_then(spelling) == Some("parameter")
                            && !matches_id(
                                bound(constraint_body, 1).and_then(typed_target),
                                &nodes[anchor].node_id,
                                meter,
                            )?
                        {
                            return Err(graph.issue(
                                meter,
                                position,
                                Cause::TimedNodeReference,
                                at,
                            ));
                        }
                    }
                    if first_constraint >= 2 {
                        check_quantified_binders(
                            &graph,
                            position,
                            bound(part, 1),
                            at.key("members").index(1).key("value"),
                            &slots,
                            meter,
                        )?;
                    }
                    let family =
                        guard_part_binds_unbounded_slot(&graph, position, part, at, meter)?;
                    let has_quantifier = is_guard_part_quantifier(typed_members(part).get(2));
                    if family && !has_quantifier {
                        return Err(graph.issue(meter, position, Cause::TimedNodeReference, at));
                    }
                    if !family && has_quantifier {
                        return Err(graph.issue(
                            meter,
                            position,
                            Cause::TimedNodeReference,
                            at.key("members").index(2).key("value"),
                        ));
                    }
                }
            }
            Form::Invariant => {
                validate_point_anchor_placement(
                    &graph, meter, position, body, None, None, root_model, false,
                )?;
                graph.boolean(
                    meter,
                    position,
                    bound(body, 0),
                    binding_at(position, 0).key("target"),
                )?;
                let bounds_index = if is_quantified_binders(typed_members(body).get(1)) {
                    2
                } else {
                    1
                };
                let mut slots = Vec::new();

                for (bound_index, constraint) in bound(body, bounds_index)
                    .map(typed_members)
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                {
                    let at = binding_at(position, bounds_index)
                        .key("members")
                        .index(bound_index)
                        .key("target");
                    let target = graph.target(meter, position, Some(constraint), at, |kind| {
                        kind == CheckedNodeKind::TimedModel(Form::Constraint)
                    })?;
                    let constraint_body = graph.body(meter, target)?;
                    extend_place_slots(&mut slots, constraint_body, meter)?;
                    if bound(constraint_body, 0).and_then(spelling) != Some("place")
                        || !matches!(
                            bound(constraint_body, 4).and_then(spelling),
                            Some("lt" | "le")
                        )
                    {
                        return Err(graph.issue(meter, position, Cause::TimedNodeReference, at));
                    }
                }
                if bounds_index == 2 {
                    check_quantified_binders(
                        &graph,
                        position,
                        bound(body, 1),
                        binding_at(position, 1),
                        &slots,
                        meter,
                    )?;
                }
            }
            Form::Urgency => {
                validate_point_anchor_placement(
                    &graph, meter, position, body, None, None, root_model, false,
                )?;
                if bound(body, 0).and_then(spelling) == Some("when") {
                    graph.boolean(meter, position, bound(body, 1), binding_at(position, 1))?;
                } else {
                    graph.target(
                        meter,
                        position,
                        bound(body, 1),
                        binding_at(position, 1),
                        |kind| matches!(kind, CheckedNodeKind::Model(_)),
                    )?;
                }
            }
        }
    }
    let predicate_constraints = check_clock_predicates(&graph, structural_keys, meter)?;
    for &root in &roots {
        let body = graph.body(meter, root)?;
        let guards = bound(body, 5).map(typed_members).unwrap_or_default();
        let mut anchors: Vec<&CheckedNodeId> = meter.vec(guards.len())?;
        let mut used_constraints: Vec<&CheckedNodeId> = Vec::new();
        let listed = bound(body, 8).map(typed_members).unwrap_or_default();
        let mut listed_constraints: Vec<&CheckedNodeId> =
            meter.vec(listed.iter().filter_map(typed_target).count())?;
        listed_constraints.extend(listed.iter().filter_map(typed_target));
        let mut listed_order = paid_id_order(
            listed_constraints.iter().copied(),
            listed_constraints.len(),
            meter,
        )?;
        listed_constraints
            .sort_unstable_by(|left, right| listed_order.compare_bounded(left, right));
        listed_constraints
            .dedup_by(|left, right| listed_order.compare_bounded(left, right).is_eq());
        for guard in bound(body, 5).map(typed_members).unwrap_or_default() {
            let Some(&guard) = typed_target(guard).and_then(|id| index.get(id)) else {
                continue;
            };
            let guard_body = graph.body(meter, guard)?;
            if let Some(anchor) = bound(guard_body, 0).and_then(typed_target) {
                if !insert_id_ref(&mut anchors, anchor, meter)? {
                    return Err(graph.issue(
                        meter,
                        guard,
                        Cause::TimedNodeReference,
                        binding_at(guard, 0).key("target"),
                    ));
                }
            }
            for member in scoped_guards::constraints(guard_body, guard, meter)? {
                if let Some(target) = typed_target(member) {
                    if search_id_refs(&listed_constraints, target, meter)?.is_err() {
                        return Err(graph.issue(
                            meter,
                            guard,
                            Cause::TimedNodeReference,
                            binding_at(guard, 1),
                        ));
                    }
                    insert_id_ref(&mut used_constraints, target, meter)?;
                }
            }
            for (part_index, part) in bound(guard_body, 1)
                .map(typed_members)
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                let first_constraint = guard_part_constraint_start(part);
                for (constraint_index, member) in typed_members(part)
                    .iter()
                    .enumerate()
                    .skip(first_constraint)
                {
                    if let Some(target) = typed_target(member) {
                        if search_id_refs(&listed_constraints, target, meter)?.is_err() {
                            return Err(graph.issue(
                                meter,
                                guard,
                                Cause::TimedNodeReference,
                                binding_at(guard, 1)
                                    .key("members")
                                    .index(part_index)
                                    .key("members")
                                    .index(constraint_index)
                                    .key("target"),
                            ));
                        }
                        insert_id_ref(&mut used_constraints, target, meter)?;
                    }
                }
            }
        }
        for invariant in bound(body, 6).map(typed_members).unwrap_or_default() {
            let Some(&invariant) = typed_target(invariant).and_then(|id| index.get(id)) else {
                continue;
            };
            let invariant_body = graph.body(meter, invariant)?;
            let bounds_index = if is_quantified_binders(typed_members(invariant_body).get(1)) {
                2
            } else {
                1
            };
            for (bound_index, member) in bound(invariant_body, bounds_index)
                .map(typed_members)
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                if let Some(target) = typed_target(member) {
                    if search_id_refs(&listed_constraints, target, meter)?.is_err() {
                        return Err(graph.issue(
                            meter,
                            invariant,
                            Cause::TimedNodeReference,
                            binding_at(invariant, bounds_index)
                                .key("members")
                                .index(bound_index)
                                .key("target"),
                        ));
                    }
                    insert_id_ref(&mut used_constraints, target, meter)?;
                }
            }
        }
        // A constraint a `clock_predicate` part names is a named member too.
        for &target in &predicate_constraints {
            insert_id_ref(&mut used_constraints, target, meter)?;
        }
        for (position, constraint) in bound(body, 8)
            .map(typed_members)
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let unused = match typed_target(constraint) {
                Some(target) => search_id_refs(&used_constraints, target, meter)?.is_err(),
                None => false,
            };
            if unused {
                return Err(graph.issue(
                    meter,
                    root,
                    Cause::TimedNodeReference,
                    binding_at(root, 8)
                        .key("members")
                        .index(position)
                        .key("target"),
                ));
            }
        }
    }
    for (position, _) in nodes.iter().enumerate() {
        if kinds.get(position) != Some(&CheckedNodeKind::Temporal(TemporalForm::TemporalClause))
            || super::temporal_binding::profile_law(position, meter)?
                .as_ref()
                .and_then(|law| TemporalProfile::from_wire(&law.identity))
                != Some(TemporalProfile::Timed)
        {
            continue;
        }
        let at = node_path(position).key("body");
        work(meter, at, 1)?;
        if !is_model_subject_clause(nodes, kinds, terms, index, position) {
            // A trace subject takes its clock from its `temporal_bindings` row.
            continue;
        }
        if super::temporal_binding::clock_name(meter, position, 1) != Some("model-time") {
            return Err(graph.issue(meter, position, Cause::TimedNodeReference, at));
        }
        let Some(subject) = clause_model_subject(&graph, position) else {
            continue;
        };
        let mut matched = false;
        for &root in &roots {
            work(meter, at, 1)?;
            let root_body = graph.body(meter, root)?;
            if matches_id(bound(root_body, 0).and_then(typed_target), subject, meter)?
                && bound(root_body, 2)
                    .and_then(typed_target)
                    .and_then(|source| index.get(source))
                    .is_some_and(|&source| {
                        kinds.get(source) == Some(&CheckedNodeKind::TimedModel(Form::Source))
                    })
            {
                matched = true;
                break;
            }
        }
        if !matched {
            return Err(graph.issue(meter, position, Cause::TimedNodeReference, at));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NativeJoinBudget;
    use ix_trace_rs::trace;
    use serde_json::{json, Value};
    use std::collections::BTreeSet;
    use std::path::Path as FilePath;

    fn published_timed_nodes() -> Vec<(usize, CheckedSemanticNodeV2, TimedModelForm)> {
        published_timed_nodes_from("fixtures/positive-tick-timed-model-nodes.json")
    }
    fn published_timed_nodes_from(
        relative: &str,
    ) -> Vec<(usize, CheckedSemanticNodeV2, TimedModelForm)> {
        let root = std::env::var("FILAMENT_SPECIFICATION_DIR").expect("published FSpec checkout");
        let bytes = std::fs::read(
            FilePath::new(&root)
                .join("proposals/checked-package-v2")
                .join(relative),
        )
        .expect("published tick timed model");
        let wire: super::super::RawCheckedPackageWireV2 =
            serde_json::from_slice(&bytes).expect("published wire");
        wire.semantic_graph
            .nodes
            .into_iter()
            .enumerate()
            .filter_map(|(position, node)| {
                let kind = super::super::CheckedNodeTag::from_wire(&node.node_tag)
                    .and_then(|tag| CheckedNodeKind::decode(tag, &node.semantic_form));
                match kind {
                    Some(CheckedNodeKind::TimedModel(form)) => Some((position, node, form)),
                    _ => None,
                }
            })
            .collect()
    }

    #[trace("TC-1721", "FR-322-AC-454")]
    #[test]
    fn point_anchor_must_be_final_and_match_the_clause_execution_point() {
        fn id(name: &str) -> CheckedNodeId {
            CheckedNodeId {
                package: "point-anchor-test".into(),
                path: vec![CheckedNodePathSegment::Name(name.into())],
                ordinal: 0,
            }
        }
        fn binding(name: &str, value: Value) -> CheckedTerm {
            let wire = json!({"term":"binding", "name":name, "value":value});
            CheckedTerm::decode_admitted(&wire).expect("typed binding")
        }
        fn anchor_body(context: &CheckedNodeId, point: Option<ExecutionPoint>) -> CheckedTerm {
            let frame = id("frame");
            let operation_type = id("text-type");
            CheckedTerm::OperationAnchorBody(Box::new(super::super::CheckedOperationAnchorBody {
                members: [
                    binding("context", json!({"term":"reference", "target":context})),
                    binding(
                        "operation",
                        json!({
                            "term":"literal", "type":operation_type,
                            "value_kind":"text", "value":"reply"
                        }),
                    ),
                    binding("frame", json!({"term":"reference", "target":frame})),
                ],
                execution_point: point,
            }))
        }
        fn node(
            node_id: &CheckedNodeId,
            node_tag: &str,
            semantic_form: &str,
            semantic_type: &CheckedNodeId,
        ) -> CheckedSemanticNodeV2 {
            serde_json::from_value(json!({
                "node_id":node_id,
                "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":node_tag,
                "semantic_form":semantic_form,
                "semantic_type":semantic_type,
                "dependencies":[],
                "occurrences":[],
                "body":{"term":"aggregate", "members":[]}
            }))
            .expect("test graph node")
        }

        let model_id = id("model");
        let base_id = id("base-anchor");
        let pre_id = id("pre-anchor");
        let post_id = id("post-anchor");
        let clause_id = id("guard");
        let nodes = vec![
            node(&model_id, "model", "object_type", &model_id),
            node(&base_id, "state", "operation_anchor", &model_id),
            node(&pre_id, "state", "operation_anchor", &model_id),
            node(&post_id, "state", "operation_anchor", &model_id),
            node(&clause_id, "timed_model", "clock_guard", &model_id),
            node(&id("reset-place"), "timed_model", "clock_reset", &model_id),
            node(
                &id("reset-parameter"),
                "timed_model",
                "clock_reset",
                &model_id,
            ),
        ];
        let kinds = vec![
            CheckedNodeKind::Model(super::super::ModelForm::ObjectType),
            CheckedNodeKind::State(super::super::StateForm::OperationAnchor),
            CheckedNodeKind::State(super::super::StateForm::OperationAnchor),
            CheckedNodeKind::State(super::super::StateForm::OperationAnchor),
            CheckedNodeKind::TimedModel(TimedModelForm::Guard),
            CheckedNodeKind::TimedModel(TimedModelForm::Reset),
            CheckedNodeKind::TimedModel(TimedModelForm::Reset),
        ];
        let pre = ExecutionPoint::Pre {
            operation: crate::ExecutionPointName::new("reply").expect("point name"),
        };
        let post = ExecutionPoint::Post {
            operation: crate::ExecutionPointName::new("reply").expect("point name"),
        };
        let terms = vec![
            None,
            Some(anchor_body(&model_id, None)),
            Some(anchor_body(&model_id, Some(pre))),
            Some(anchor_body(&model_id, Some(post))),
            None,
            None,
            None,
        ];
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let graph = Graph {
            nodes: &nodes,
            kinds: &kinds,
            terms: &terms,
            index: &index,
        };
        let clause_body = CheckedTerm::decode_admitted(&json!({
            "term":"aggregate",
            "members":[
                {"term":"binding", "name":"operation", "value":{"term":"reference", "target":base_id}},
                {"term":"binding", "name":"parts", "value":{"term":"aggregate", "members":[]}},
                {"term":"binding", "name":"point_anchor", "value":{"term":"reference", "target":pre_id}}
            ]
        }))
        .expect("guard body");
        assert_eq!(
            validate_point_anchor_placement(
                &graph,
                &mut WorkMeter::new(100),
                4,
                &clause_body,
                Some(2),
                Some(1),
                0,
                true,
            ),
            Ok(()),
            "a final pre anchor of the same operation is admitted"
        );
        assert!(matches!(
            validate_point_anchor_placement(
                &graph,
                &mut WorkMeter::new(100),
                4,
                &clause_body,
                Some(1),
                Some(1),
                0,
                true,
            ),
            Err(ValidationFailure::Refused(_))
        ));
        let reset_body = |names: &[&str]| {
            let members: Vec<Value> = names
                .iter()
                .map(|name| {
                    if *name == "point_anchor" {
                        json!({"term":"binding", "name":name, "value":{"term":"reference", "target":post_id}})
                    } else {
                        json!({"term":"binding", "name":name, "value":{"term":"aggregate", "members":[]}})
                    }
                })
                .collect();
            CheckedTerm::decode_admitted(&json!({"term":"aggregate", "members":members}))
                .expect("reset body")
        };
        for (position, names, expected_index) in [
            (
                5,
                &[
                    "kind",
                    "operation",
                    "place",
                    "owner",
                    "slots",
                    "binders",
                    "condition",
                    "value",
                    "point_anchor",
                ][..],
                8,
            ),
            (
                6,
                &["kind", "operation", "parameter", "value", "point_anchor"][..],
                4,
            ),
        ] {
            let body = reset_body(names);
            assert_eq!(
                validate_point_anchor_placement(
                    &graph,
                    &mut WorkMeter::new(100),
                    position,
                    &body,
                    Some(expected_index),
                    Some(1),
                    0,
                    false,
                ),
                Ok(()),
                "a final post anchor is admitted for both reset kinds"
            );
        }
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn published_timed_wire_allocations_are_prepaid_at_exact_and_short_allowances() {
        if !crate::checked_package::v2::test_support::specification_dir_present() {
            return;
        }
        let nodes = published_timed_nodes();
        assert!(!nodes.is_empty());
        let run = |limit| {
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let mut result = Ok(());
            let allocated = allocation_counter::measure(|| {
                for (position, node, form) in &nodes {
                    result = check_wire(node, *form, *position, &mut budget);
                    if result.is_err() {
                        break;
                    }
                }
            });
            (result, allocated.bytes_total, budget)
        };
        let (result, allocated, budget) = run(u64::MAX);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(allocated, budget.read_storage_consumed());
        assert!(allocated > 0);
        let (result, exact, _) = run(allocated);
        assert!(result.is_ok());
        assert_eq!(exact, allocated);
        for limit in [allocated - 1, 0] {
            let (result, actual, budget) = run(limit);
            assert!(matches!(result, Err(ValidationFailure::Budget(_))));
            assert_eq!(actual, budget.read_storage_consumed());
            assert!(budget.first_unpaid_read_storage().is_some());
        }
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn every_published_slot_wire_shape_prepays_its_actual_requests() {
        if !crate::checked_package::v2::test_support::specification_dir_present() {
            return;
        }
        let root = std::env::var("FILAMENT_SPECIFICATION_DIR").expect("published FSpec checkout");
        let vectors: Value = serde_json::from_slice(
            &std::fs::read(
                FilePath::new(&root)
                    .join("proposals/checked-package-v2/timed-slot-selector-vectors.json"),
            )
            .expect("published selector vectors"),
        )
        .expect("vector JSON");
        let nodes = published_timed_nodes_from(
            vectors["selected_package"]
                .as_str()
                .expect("published selected package reference"),
        );
        assert!(nodes
            .iter()
            .any(|(_, _, form)| *form == TimedModelForm::Place));
        assert!(nodes
            .iter()
            .any(|(_, _, form)| *form == TimedModelForm::Guard));
        for (position, node, form) in &nodes {
            let run = |limit| {
                let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
                let mut result = None;
                let allocated = allocation_counter::measure(|| {
                    result = Some(check_wire(node, *form, *position, &mut budget))
                });
                (result.expect("ran"), allocated.bytes_total, budget)
            };
            let (result, allocated, budget) = run(u64::MAX);
            assert!(
                result.is_ok(),
                "published node {position} {form:?}: {result:?}"
            );
            assert_eq!(
                allocated,
                budget.read_storage_consumed(),
                "wire node {position} {form:?}"
            );
            assert!(allocated > 0);
            assert!(run(allocated).0.is_ok(), "exact wire node {position}");
            for limit in [allocated - 1, 0] {
                let (result, actual, budget) = run(limit);
                assert!(
                    matches!(result, Err(ValidationFailure::Budget(_))),
                    "short wire node {position}"
                );
                assert_eq!(
                    actual,
                    budget.read_storage_consumed(),
                    "short wire node {position}"
                );
            }
        }
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn published_clock_place_semantic_paths_prepay_every_actual_request() {
        if !crate::checked_package::v2::test_support::specification_dir_present() {
            return;
        }
        let root = std::env::var("FILAMENT_SPECIFICATION_DIR").expect("published FSpec checkout");
        let proposal = FilePath::new(&root).join("proposals/checked-package-v2");
        let vectors: Value = serde_json::from_slice(
            &std::fs::read(proposal.join("timed-slot-selector-vectors.json"))
                .expect("published slot vectors"),
        )
        .expect("vector JSON");
        let mut wire: super::super::RawCheckedPackageWireV2 = serde_json::from_slice(
            &std::fs::read(
                proposal.join(
                    vectors["selected_package"]
                        .as_str()
                        .expect("published package reference"),
                ),
            )
            .expect("published slot package"),
        )
        .expect("wire JSON");
        let selected: Value = serde_json::from_slice(
            &std::fs::read(proposal.join("domain-package-acme-timed-slots.json"))
                .expect("original selected model"),
        )
        .expect("selected JSON");
        let models = [super::super::model_members::tests::read(&selected)
            .expect("original selected model intake")];
        let bodies: Vec<_> = wire
            .semantic_graph
            .nodes
            .iter()
            .map(|node| node.body.clone())
            .collect();
        let mut setup = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(u64::MAX);
        super::super::node_index::resolve_slots(&mut wire, &bodies, &mut setup)
            .expect("original wire slot resolution");
        let nodes = &wire.semantic_graph.nodes;
        let owners = ModelOwners::new(&models, nodes, |_| Ok(())).expect("actual model owners");
        let kinds: Vec<_> = nodes
            .iter()
            .map(|node| {
                super::super::CheckedNodeTag::from_wire(&node.node_tag)
                    .and_then(|tag| CheckedNodeKind::decode(tag, &node.semantic_form))
                    .expect("published node kind")
            })
            .collect();
        let terms: Vec<_> = nodes
            .iter()
            .enumerate()
            .map(|(position, _)| {
                super::super::decode_admitted_body(
                    kinds[position],
                    &bodies[position],
                    wire.semantic_graph
                        .operand_rows
                        .get(position)
                        .map_or(&[][..], Vec::as_slice),
                    position,
                    &mut WorkMeter::over(&mut setup),
                )
                .ok()
            })
            .collect();
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let graph = Graph {
            nodes,
            kinds: &kinds,
            terms: &terms,
            index: &index,
        };
        let mut checked = 0;
        for (position, kind) in kinds.iter().enumerate() {
            if *kind != CheckedNodeKind::TimedModel(TimedModelForm::Place) {
                continue;
            }
            checked += 1;
            let place = terms[position].as_ref().expect("published place body");
            let model = *index
                .get(
                    bound(place, 0)
                        .and_then(typed_target)
                        .expect("published model target"),
                )
                .expect("model node");
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(u64::MAX);
            let mut result = None;
            let allocated = allocation_counter::measure(|| {
                result = Some(check_resolved_path(
                    &graph,
                    position,
                    place,
                    model,
                    &owners,
                    &mut WorkMeter::over(&mut budget),
                ))
            });
            assert!(result.expect("ran").is_ok(), "published place {position}");
            assert_eq!(
                allocated.bytes_total,
                budget.read_storage_consumed(),
                "semantic clock place {position}"
            );
        }
        assert!(checked > 1, "published nested and optional places");
        // The published family holds no `clock_predicate`, so these are unread.
        let structural_keys: Vec<std::sync::Arc<CheckedNodeId>> = nodes
            .iter()
            .map(|node| std::sync::Arc::new(node.node_id.clone()))
            .collect();
        let run = |limit| {
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let mut result = None;
            let allocated = allocation_counter::measure(|| {
                let mut meter = WorkMeter::over(&mut budget);
                meter.attach_bodies(&bodies, &wire.semantic_graph.operand_rows);
                result = Some(validate_models(
                    nodes,
                    &kinds,
                    &terms,
                    &index,
                    &structural_keys,
                    &wire.source_map,
                    &owners,
                    &models,
                    &mut meter,
                ));
            });
            (result.expect("ran"), allocated.bytes_total, budget)
        };
        let (result, allocated, budget) = run(u64::MAX);
        assert!(result.is_ok(), "published timed Graph family: {result:?}");
        assert_eq!(
            allocated,
            budget.read_storage_consumed(),
            "complete timed Graph family"
        );
        assert!(allocated > 0);
        assert!(run(allocated).0.is_ok());
        for limit in [allocated - 1, 0] {
            let (result, allocated, budget) = run(limit);
            assert!(matches!(result, Err(ValidationFailure::Budget(_))));
            assert_eq!(allocated, budget.read_storage_consumed());
        }
    }

    /// Runs `check_resolved_path` over the published map-slot place with the
    /// package's `ClockMap` declaring `upper` and the place spelling
    /// `spelled` as its maximum (`None` spells `unbounded`).
    fn map_slot_place(upper: Option<u64>, spelled: Option<u64>) -> Result<(), ValidationFailure> {
        let root = std::env::var("FILAMENT_SPECIFICATION_DIR").expect("published FSpec checkout");
        let proposal = FilePath::new(&root).join("proposals/checked-package-v2");
        let vectors: Value = serde_json::from_slice(
            &std::fs::read(proposal.join("timed-slot-selector-vectors.json"))
                .expect("published slot vectors"),
        )
        .expect("vector JSON");
        let mut wire: Value = serde_json::from_slice(
            &std::fs::read(
                proposal.join(
                    vectors["selected_package"]
                        .as_str()
                        .expect("published package reference"),
                ),
            )
            .expect("published slot package"),
        )
        .expect("wire JSON");
        let mut selected: Value = serde_json::from_slice(
            &std::fs::read(proposal.join("domain-package-acme-timed-slots.json"))
                .expect("original selected model"),
        )
        .expect("selected JSON");
        let declared = selected["types"]
            .as_array_mut()
            .expect("types")
            .iter_mut()
            .find(|ty| ty["identity"] == "ix://acme/orders/ClockMap")
            .expect("ClockMap");
        declared["bound"] = match upper {
            Some(upper) => json!({"lower": 0, "upper": upper}),
            None => json!({"lower": 0}),
        };
        let at = wire["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| {
                node["semantic_form"] == "clock_place"
                    && node["body"]
                        .to_string()
                        .contains("Map<Text, ix://filament/native/Clock>")
            })
            .expect("the published map-slot place");
        let place = &mut wire["semantic_graph"]["nodes"][at];
        let member = |body: &mut Value, name: &str| -> usize {
            body["members"]
                .as_array()
                .expect("members")
                .iter()
                .position(|member| member["name"] == name)
                .unwrap_or_else(|| panic!("{name}"))
        };
        let body = &mut place["body"];
        let path = member(body, "path");
        let slot = &mut body["members"][path]["value"]["members"][1];
        let minimum = member(slot, "minimum");
        let maximum = member(slot, "maximum");
        let integer = slot["members"][minimum]["value"]["type"].clone();
        if let Some(spelled) = spelled {
            slot["members"][maximum]["value"] = json!({
                "term": "literal", "type": integer, "value": spelled, "value_kind": "integer"
            });
        }
        let resolved = member(body, "resolved_path");
        let row = &mut body["members"][resolved]["value"]["members"][0];
        let maximum = member(row, "maximum");
        row["members"][maximum]["value"]["value"] =
            json!(spelled.map_or_else(|| "unbounded".to_owned(), |text| text.to_string()));
        let mut wire: super::super::RawCheckedPackageWireV2 =
            serde_json::from_value(wire).expect("mutated wire");
        let models =
            [super::super::model_members::tests::read(&selected).expect("selected model intake")];
        let bodies: Vec<_> = wire
            .semantic_graph
            .nodes
            .iter()
            .map(|node| node.body.clone())
            .collect();
        let mut setup = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(u64::MAX);
        super::super::node_index::resolve_slots(&mut wire, &bodies, &mut setup)
            .expect("wire slot resolution");
        let nodes = &wire.semantic_graph.nodes;
        let owners = ModelOwners::new(&models, nodes, |_| Ok(())).expect("model owners");
        let kinds: Vec<_> = nodes
            .iter()
            .map(|node| {
                super::super::CheckedNodeTag::from_wire(&node.node_tag)
                    .and_then(|tag| CheckedNodeKind::decode(tag, &node.semantic_form))
                    .expect("published node kind")
            })
            .collect();
        let terms: Vec<_> = nodes
            .iter()
            .enumerate()
            .map(|(at, _)| {
                super::super::decode_admitted_body(
                    kinds[at],
                    &bodies[at],
                    wire.semantic_graph
                        .operand_rows
                        .get(at)
                        .map_or(&[][..], Vec::as_slice),
                    at,
                    &mut WorkMeter::over(&mut setup),
                )
                .ok()
            })
            .collect();
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(at, node)| (&node.node_id, at))
            .collect();
        let graph = Graph {
            nodes,
            kinds: &kinds,
            terms: &terms,
            index: &index,
        };
        let place = terms[at].as_ref().expect("place body");
        let model = *index
            .get(
                bound(place, 0)
                    .and_then(typed_target)
                    .expect("model target"),
            )
            .expect("model node");
        let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(u64::MAX);
        check_resolved_path(
            &graph,
            at,
            place,
            model,
            &owners,
            &mut WorkMeter::over(&mut budget),
        )
    }

    /// A map slot spells the declared bound of its map type, not an unbounded default.
    #[trace("TC-473", "FR-357-AC-24")]
    #[test]
    fn map_slot_spells_the_declared_bound_of_its_map_type() {
        if !crate::checked_package::v2::test_support::specification_dir_present() {
            return;
        }
        // The package as published: `{lower: 0}` is unbounded.
        assert!(map_slot_place(None, None).is_ok());
        // A declared upper of 2 is spelled `2`.
        assert!(map_slot_place(Some(2), Some(2)).is_ok());
        // A place that still spells `unbounded` contradicts it, and one that
        // spells a bound the map does not declare contradicts an unbounded map.
        assert!(map_slot_place(Some(2), None).is_err());
        assert!(map_slot_place(None, Some(2)).is_err());
        assert!(map_slot_place(Some(2), Some(3)).is_err());
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn timed_wire_first_defect_refusal_and_its_denial_are_paid() {
        if !crate::checked_package::v2::test_support::specification_dir_present() {
            return;
        }
        let (position, mut node, form) = published_timed_nodes()
            .into_iter()
            .find(|(_, _, form)| *form == TimedModelForm::Model)
            .expect("published timed root");
        // Missing ownership precedes missing occurrences and the body.
        node.owner = None;
        node.occurrences.clear();
        let run = |limit| {
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let mut outcome = None;
            let allocated = allocation_counter::measure(|| {
                outcome = Some(check_wire(&node, form, position, &mut budget))
            });
            (outcome.expect("ran"), allocated.bytes_total, budget)
        };
        let (outcome, bytes, budget) = run(u64::MAX);
        let Err(ValidationFailure::Refused(refusal)) = outcome else {
            panic!("missing owner refuses");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
        assert_eq!(
            refusal.loci[0]
                .path
                .as_ref()
                .map(crate::checked_package::shared::JsonPointer::as_str),
            Some("/semantic_graph/nodes/45")
        );
        assert_eq!(bytes, budget.read_storage_consumed());
        assert!(matches!(run(bytes).0, Err(ValidationFailure::Refused(_))));
        for limit in [bytes - 1, 0] {
            let (outcome, allocated, budget) = run(limit);
            assert!(matches!(outcome, Err(ValidationFailure::Budget(_))));
            assert_eq!(allocated, budget.read_storage_consumed());
        }
    }

    fn foreign_node(name: &str) -> CheckedNodeId {
        let mut id = node(name);
        for _ in 0..65 {
            id = CheckedNodeId {
                package: "dependency/orders".into(),
                path: vec![CheckedNodePathSegment::Node(std::sync::Arc::new(id))],
                ordinal: 0,
            };
        }
        id
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn timed_sort_scratch_prepays_foreign_identity_depth_without_a_graph_bound() {
        let left = foreign_node("a");
        let right = foreign_node("b");
        assert!(left.is_well_formed() && right.is_well_formed());
        let run = |limit| {
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let mut outcome = Ok(());
            let allocated = allocation_counter::measure(|| {
                let mut meter = WorkMeter::over(&mut budget);
                let mut ids = [&right, &left];
                outcome =
                    paid_id_order(ids.iter().copied(), ids.len(), &mut meter).map(|mut order| {
                        ids.sort_unstable_by(|left, right| order.compare_bounded(left, right));
                        assert!(std::ptr::eq(ids[0], &left));
                    });
            });
            (outcome, allocated.bytes_total, budget)
        };
        let (result, allocated, budget) = run(u64::MAX);
        assert!(result.is_ok());
        assert!(
            allocated > CheckedNodeIdOrder::bytes(65) as u64,
            "discovery scratch is also charged"
        );
        assert_eq!(allocated, budget.read_storage_consumed());
        assert!(run(allocated).0.is_ok());
        for limit in [allocated - 1, 0] {
            let (result, allocated, budget) = run(limit);
            assert!(matches!(result, Err(ValidationFailure::Budget(_))));
            assert_eq!(allocated, budget.read_storage_consumed());
        }
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn singleton_foreign_key_lookup_prepays_the_distinct_deep_needle() {
        let left = foreign_node("a");
        let needle = foreign_node("b");
        let rows = [&left];
        let run = |limit| {
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let mut result = None;
            let allocated = allocation_counter::measure(|| {
                result = Some(search_id_refs(
                    &rows,
                    &needle,
                    &mut WorkMeter::over(&mut budget),
                ))
            });
            (result.expect("ran"), allocated.bytes_total, budget)
        };
        let (result, allocated, budget) = run(u64::MAX);
        assert_eq!(result.unwrap(), Err(1), "the distinct deep key is absent");
        assert!(allocated > 0);
        assert_eq!(allocated, budget.read_storage_consumed());
        assert_eq!(run(allocated).0.unwrap(), Err(1));
        for limit in [allocated - 1, 0] {
            let (result, allocated, budget) = run(limit);
            assert!(matches!(result, Err(ValidationFailure::Budget(_))));
            assert_eq!(allocated, budget.read_storage_consumed());
        }
    }

    fn literal_handle(raw: &str) -> super::super::CheckedJson {
        let document = filament_canonical::read(raw.as_bytes(), 1 << 20).expect("literal document");
        let node = document.root().id();
        super::super::CheckedJson::new(std::sync::Arc::new(document), node)
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn borrowed_scalar_equality_matches_canonical_spelling_and_refusal() {
        for (left, right) in [
            ("1", "1.0"),
            ("0", "-0"),
            ("1.5", "1.50"),
            (r#""\u0061""#, r#""a""#),
            (r#""a""#, r#""b""#),
            ("true", "false"),
            ("null", "null"),
            ("9007199254740992", "9007199254740992.0"),
            ("9007199254740993", "9007199254740993"),
            ("-9007199254740993", "-9007199254740993"),
            ("1e300", "1e300"),
        ] {
            let left = literal_handle(left);
            let right = literal_handle(right);
            let expected = left == right;
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(0);
            let mut result = None;
            let allocated = allocation_counter::measure(|| {
                result = Some(same_literal_value(
                    &left,
                    &right,
                    &mut WorkMeter::over(&mut budget),
                    &node_path(17).key("body"),
                ))
            });
            assert_eq!(result.expect("ran").unwrap(), expected);
            assert_eq!(allocated.bytes_total, 0);
            assert_eq!(budget.read_storage_consumed(), 0);
        }
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn canonical_literal_fallback_prepays_arbitrary_depth_and_denials() {
        let raw = format!("{}1{}", "[".repeat(128), "]".repeat(128));
        let left = literal_handle(&raw);
        let right = literal_handle(&raw);
        assert!(left == right, "canonical oracle");
        let run = |limit| {
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let mut result = None;
            let allocated = allocation_counter::measure(|| {
                result = Some(same_literal_value(
                    &left,
                    &right,
                    &mut WorkMeter::over(&mut budget),
                    &node_path(17).key("body"),
                ))
            });
            (result.expect("ran"), allocated.bytes_total, budget)
        };
        let (result, allocated, budget) = run(u64::MAX);
        assert!(result.unwrap());
        assert!(allocated > 0);
        assert_eq!(allocated, budget.read_storage_consumed());
        assert!(run(allocated).0.unwrap());
        for limit in [allocated - 1, 0] {
            let (result, allocated, budget) = run(limit);
            assert!(matches!(result, Err(ValidationFailure::Budget(_))));
            assert_eq!(allocated, budget.read_storage_consumed());
        }
    }

    /// Trace: FR-038-AC-323, TC-367.
    #[trace("TC-367", "FR-038-AC-323")]
    #[test]
    fn selected_model_base_time_uses_fcd_identity_without_a_declaration() {
        let document = json!({
            "contractVersion":"2.0.0",
            "package":{"identity":"acme/rpc","version":"1.0.0"},
            "constructs":[], "types":[],
            "dimensions":[
                {"identity":"ix://acme/rpc/dimension/Time","name":"Time","base":true,"terms":[]},
                {"identity":"ix://acme/rpc/dimension/Length","name":"Length","base":true,"terms":[]}
            ]
        });
        let mut meter = WorkMeter::new(u64::MAX);
        let mut budget = Budget::new(&mut meter, 0, 1 << 20);
        let model = super::super::model_members::read_semantic_ir(
            super::super::model_members::view_of(&document),
            "example",
            &mut budget,
            &crate::checked_package::v2::model_members::UnitRefs::default(),
        )
        .expect("selected FCD dimensions");
        let models = SortedTable::from_vec(vec![(model.identity.as_ref(), &model)], |_, _| {
            Ordering::Equal
        });
        let dimension = |owner: &str| {
            serde_json::from_value::<CheckedSemanticNodeV2>(json!({
                "node_id":{"package":"acme/rpc","path":["scalar_type","dimension",owner],"ordinal":0},
                "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"scalar_type", "semantic_form":"dimension",
                "semantic_type":{"package":"acme/rpc","path":["scalar_type","dimension",owner],"ordinal":0},
                "dependencies":[], "occurrences":[],
                "owner":{"kind":"model","identity":"acme/rpc","node":owner},
                "body":{"term":"aggregate","members":[]}
            }))
            .expect("model-owned dimension node")
        };
        let time = dimension("ix://acme/rpc/dimension/Time");
        assert!(is_base_time_dimension(&time, None, &models));
        assert!(!is_base_time_dimension(
            &dimension("ix://acme/rpc/dimension/Length"),
            None,
            &models
        ));
        let mut wrong_package = time.clone();
        wrong_package.owner = Some(CheckedNodeOwner::Model {
            identity: "acme/other".into(),
            node: "ix://acme/rpc/dimension/Time".into(),
        });
        assert!(!is_base_time_dimension(&wrong_package, None, &models));
    }

    /// Provenance: IR-1083, FSpec STD-526 SL-01..08 and SR-01..04.
    #[test]
    fn ir1083_published_slot_selectors_match_their_type_nodes() {
        let Ok(root) = std::env::var("FILAMENT_SPECIFICATION_DIR") else {
            return;
        };
        let path = FilePath::new(&root)
            .join("proposals/checked-package-v2/timed-slot-selector-vectors.json");
        let bytes = std::fs::read(path).expect("published timed slot vectors");
        let vectors: Value = serde_json::from_slice(&bytes).expect("published vector JSON");
        let cases = vectors["cases"].as_array().expect("published slot cases");
        let expected: BTreeSet<_> = [
            "SL-01", "SL-02", "SL-03", "SL-04", "SL-05", "SL-06", "SL-07", "SR-01", "SR-02",
            "SR-03", "SR-04",
        ]
        .into_iter()
        .collect();
        let mut seen = BTreeSet::new();
        for case in cases {
            let id = case["id"].as_str().expect("case id");
            assert!(seen.insert(id));
            let steps = case["node"]["body"]["members"][1]["value"]["members"]
                .as_array()
                .expect("place path");
            let rows = case["node"]["body"]["members"][2]["value"]["members"]
                .as_array()
                .expect("resolved path");
            assert_eq!(steps.len(), rows.len(), "{id}: resolved row count");
            let mut checked = false;
            for (index, step) in steps.iter().enumerate() {
                if step["members"][0]["value"]["value"] != "slot" {
                    continue;
                }
                checked = true;
                let parent = rows[index - 1]["members"][3]["value"]["value"]
                    .as_str()
                    .expect("parent type");
                let collection = step["members"][1]["value"]["value"]
                    .as_str()
                    .expect("collection kind");
                let member = rows[index]["members"][3]["value"]["value"]
                    .as_str()
                    .expect("selected member type");
                let selector = &step["members"][2]["value"];
                let selector_kind = match selector.get("target") {
                    Some(target) if target == &vectors["type_nodes"]["integer"] => {
                        Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Integer))
                    }
                    Some(target) if target == &vectors["type_nodes"]["text"] => {
                        Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Text))
                    }
                    Some(_) => Some(CheckedNodeKind::Expression(
                        super::super::ExpressionForm::Query,
                    )),
                    None => None,
                };
                let fits = selector_fits(parent, collection, member, selector_kind);
                assert_eq!(fits, case["expected"] == "admitted", "{id}: selector fit");
                if id == "SL-07" {
                    let forged = format!("Option<{member}>");
                    assert!(
                        terminal_clock(&forged),
                        "mutant must retain a Clock terminal"
                    );
                    assert!(
                        !selector_fits(parent, collection, &forged, selector_kind),
                        "{id}: slot row must match the collection element type"
                    );
                }
            }
            assert!(checked, "{id}: slot case has a slot step");
        }
        assert_eq!(seen, expected, "published slot selector IDs");
    }

    #[test]
    fn ir1083_optional_clock_terminal_unwraps_once() {
        assert!(terminal_clock("Option<ix://filament/native/Clock>"));
        assert!(terminal_clock("ix://filament/native/Clock"));
        assert!(!terminal_clock(
            "Option<Option<ix://filament/native/Clock>>"
        ));
    }

    /// Trace: FR-038-AC-335.
    #[trace("FR-038-AC-335")]
    #[test]
    fn clock_map_slot_selectors_match_the_emitted_scalar_keys() {
        let clock = "ix://filament/native/Clock";
        let pairs = [
            ("Text", ScalarTypeForm::Text),
            ("String", ScalarTypeForm::Text),
            ("Integer", ScalarTypeForm::Integer),
            ("Boolean", ScalarTypeForm::Boolean),
            ("UUID", ScalarTypeForm::Uuid),
            ("Timestamp", ScalarTypeForm::Timestamp),
            ("Bytes", ScalarTypeForm::Bytes),
        ];
        for (key, form) in pairs {
            assert!(
                selector_fits(
                    &format!("Map<{key}, {clock}>"),
                    "map",
                    clock,
                    Some(CheckedNodeKind::ScalarType(form)),
                ),
                "{key} selector"
            );
            for (other_key, other_form) in pairs {
                if form != other_form {
                    assert!(
                        !selector_fits(
                            &format!("Map<{key}, {clock}>"),
                            "map",
                            clock,
                            Some(CheckedNodeKind::ScalarType(other_form)),
                        ),
                        "{other_key} selector must not fit Map<{key}, _>"
                    );
                }
            }
        }

        for (key, form) in [
            ("Float32", ScalarTypeForm::Float32),
            ("Float64", ScalarTypeForm::Float64),
            ("JsonObject", ScalarTypeForm::JsonObject),
            ("Rational", ScalarTypeForm::Rational),
            ("Enum", ScalarTypeForm::Enum),
            ("Unit", ScalarTypeForm::Unit),
        ] {
            assert!(
                !selector_fits(
                    &format!("Map<{key}, {clock}>"),
                    "map",
                    clock,
                    Some(CheckedNodeKind::ScalarType(form)),
                ),
                "FR-154-allowed but un-emitted {key} key remains unsupported"
            );
        }
        assert!(
            !selector_fits(
                &format!("Map<String, {clock}>"),
                "map",
                clock,
                Some(CheckedNodeKind::ScalarType(ScalarTypeForm::String)),
            ),
            "a String scalar selector does not replace FSL's Text selector"
        );
    }

    #[test]
    fn ir1083_selected_field_presence_and_multiplicity_render_the_clock_path_type() {
        use super::super::model_members::{Multiplicity, NativeTypeRef, TypedSlot};
        let mut field = FieldDecl {
            identity: "ix://acme/orders/Order/v".into(),
            slot: TypedSlot {
                name: Some("v".into()),
                optional: false,
                type_ref: Some(SelectedTypeRef::Native(NativeTypeRef::Clock)),
                decimal: None,
                multiplicity: Multiplicity {
                    lower: 1,
                    upper: Some(1),
                    ordered: false,
                    unique: true,
                },
            },
            optional: true,
            redefines: None,
        };
        assert_eq!(
            declared_field_type(
                &field,
                |reference| match reference {
                    SelectedTypeRef::Native(NativeTypeRef::Clock) => {
                        Some("ix://filament/native/Clock".to_owned())
                    }
                    _ => None,
                },
                &mut WorkMeter::new(u64::MAX)
            )
            .unwrap()
            .as_deref(),
            Some("Option<ix://filament/native/Clock>")
        );
        field.optional = false;
        field.slot.multiplicity = Multiplicity {
            lower: 0,
            upper: Some(3),
            ordered: true,
            unique: false,
        };
        assert_eq!(
            declared_field_type(
                &field,
                |reference| match reference {
                    SelectedTypeRef::Native(NativeTypeRef::Clock) => {
                        Some("ix://filament/native/Clock".to_owned())
                    }
                    _ => None,
                },
                &mut WorkMeter::new(u64::MAX)
            )
            .unwrap()
            .as_deref(),
            Some("Sequence<ix://filament/native/Clock>")
        );
    }

    fn node(name: &str) -> CheckedNodeId {
        CheckedNodeId {
            package: "p".into(),
            path: vec![crate::checked_package::shared::CheckedNodePathSegment::Name(name.into())],
            ordinal: 0,
        }
    }

    /// The structural key of a reference to a body holding a text and a
    /// numeric literal, read under `limit` bytes of read storage.
    fn key_under(limit: u64) -> (Option<Vec<String>>, Option<u128>, u64) {
        let (a, b) = (node("a"), node("b"));
        let nodes = [a.clone(), b.clone()];
        let index: GraphIndex<'_> = [(&nodes[0], 0), (&nodes[1], 1)].into_iter().collect();
        let kinds = [
            CheckedNodeKind::TimedModel(TimedModelForm::Constraint),
            CheckedNodeKind::TimedModel(TimedModelForm::Constraint),
        ];
        let terms = [
            Some(CheckedTerm::Reference { target: b.clone() }),
            Some(CheckedTerm::Aggregate {
                members: vec![
                    CheckedTerm::Binding {
                        name: "label".into(),
                        binder: None,
                        value: Box::new(CheckedTerm::Literal {
                            type_id: a.clone(),
                            value_kind: LiteralKind::Text,
                            value: crate::CheckedJson::from_serializable(&json!("on")).unwrap(),
                        }),
                    },
                    CheckedTerm::Literal {
                        type_id: a.clone(),
                        value_kind: LiteralKind::Text,
                        value: crate::CheckedJson::from_serializable(&json!(7)).unwrap(),
                    },
                ],
                temporal_profile: None,
            }),
        ];
        let graph = Graph {
            nodes: &[],
            kinds: &kinds,
            terms: &terms,
            index: &index,
        };
        let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
        let mut meter = WorkMeter::over(&mut budget);
        let mut active = vec![false; 2];
        let at = Path::root();
        let key = term_key(
            &graph,
            terms[0].as_ref(),
            &mut active,
            &mut meter,
            at.site().into(),
        );
        let words = key.ok().flatten().map(|key| {
            key.iter()
                .map(|part| match part {
                    OrderPart::Word(word) => word.as_str().to_owned(),
                    other => format!("{other:?}"),
                })
                .collect()
        });
        (
            words,
            budget.first_unpaid_read_storage(),
            budget.read_storage_consumed(),
        )
    }

    /// A structural term key is built in blocks charged before they are
    /// requested: it is admitted at exactly the storage it consumed and
    /// denied one byte short (FR-038-AC-504).
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn a_structural_term_key_charges_every_block_before_it_allocates() {
        let (words, unpaid, spent) = key_under(u64::MAX);
        let words = words.expect("key");
        assert!(unpaid.is_none());
        assert!(spent > 0, "the key's vectors and words are charged");
        assert!(words.iter().any(|word| word.contains("Constraint")));
        assert!(words.iter().any(|word| word == "label" || word == "on"));
        assert!(words.iter().any(|word| word == "7"));
        let (again, unpaid, _) = key_under(spent);
        assert_eq!(again.as_ref(), Some(&words));
        assert!(unpaid.is_none());
        let (short, unpaid, _) = key_under(spent - 1);
        assert!(short.is_none());
        assert!(unpaid.is_some(), "the short run was denied a request");
    }

    #[trace("TC-472", "FR-038-AC-516", "FR-038-AC-511")]
    #[test]
    fn timed_exact_magnitudes_use_reserved_reduction_and_keep_the_semantic_fault() {
        if !crate::checked_package::v2::test_support::specification_dir_present() {
            return;
        }
        let (_, node, _) = published_timed_nodes()
            .into_iter()
            .next()
            .expect("published timed node");
        let nodes = [node];
        let index: GraphIndex<'_> = [(&nodes[0].node_id, 0)].into_iter().collect();
        let graph = Graph {
            nodes: &nodes,
            kinds: &[],
            terms: &[],
            index: &index,
        };
        let run = |spelling: &str, limit| {
            let term = CheckedTerm::Literal {
                type_id: nodes[0].semantic_type.clone(),
                value_kind: LiteralKind::Rational,
                value: super::super::CheckedJson::from_value(&json!(spelling)).unwrap(),
            };
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let mut result = None;
            let allocated = allocation_counter::measure(|| {
                let mut meter = WorkMeter::over(&mut budget);
                meter.at_node(0, "timed_model");
                result =
                    Some(graph.exact(0, Some(&term), true, node_path(0).key("body"), &mut meter));
            });
            (result.unwrap(), allocated.bytes_total, budget)
        };
        let coprime =
            "340282366920938463463374607431768211457/340282366920938463463374607431768211459";
        let (result, allocated, budget) = run(coprime, u64::MAX);
        assert_eq!(result, Ok(()));
        assert_eq!(allocated, budget.read_storage_consumed());
        assert_eq!(run(coprime, allocated).0, Ok(()));
        for limit in [23, 47, 71, 95] {
            let (result, allocated, budget) = run(coprime, limit);
            assert!(matches!(result, Err(ValidationFailure::Budget(_))));
            assert_eq!(allocated, budget.read_storage_consumed());
            assert_eq!(budget.first_unpaid_read_storage(), Some(24));
            assert_eq!(budget.first_unpaid_locus().unwrap().form, "exact_number");
        }
        let noncoprime =
            "680564733841876926926749214863536422914/340282366920938463463374607431768211457";
        let (result, allocated, budget) = run(noncoprime, u64::MAX);
        let Err(ValidationFailure::Refused(refusal)) = result else {
            panic!("nonreduced quantity refuses")
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::InvalidTimeQuantity)
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            "/semantic_graph/nodes/0/body"
        );
        assert_eq!(allocated, budget.read_storage_consumed());
        assert!(matches!(
            run(noncoprime, allocated).0,
            Err(ValidationFailure::Refused(_))
        ));
        assert_eq!(
            run("0", u64::MAX).2.consumed().work,
            0,
            "positive-zero fault precedes parse and GCD work"
        );
    }

    fn ratio(meter: &mut WorkMeter, numerator: &str, denominator: &str) -> OrderPart<'static> {
        OrderPart::Ratio(
            meter.exact_integer(numerator).unwrap().unwrap(),
            meter.exact_integer(denominator).unwrap().unwrap(),
        )
    }

    /// Parses two ratios of `wide` digits and, when asked, compares them,
    /// under `limit` bytes of read storage; the storage consumed with it.
    fn compare_under(limit: u64, compare: bool) -> (Result<Ordering, ValidationFailure>, u64) {
        let wide = "9".repeat(80);
        let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
        let mut meter = WorkMeter::over(&mut budget);
        let outcome = {
            let big = ratio(&mut meter, &wide, "1");
            let bigger = ratio(&mut meter, &wide, "1");
            if compare {
                big.compare(&bigger, &mut meter)
            } else {
                Ok(Ordering::Equal)
            }
        };
        (outcome, budget.read_storage_consumed())
    }

    /// Two ratios compare by cross multiplication through the filament-exact
    /// reserved entries: equal fractions are equal, and the products' limb
    /// blocks are charged to the budget (FR-038-AC-504, FR-038-AC-516).
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn ratio_parts_compare_exactly_and_charge_the_products() {
        let mut budget = NativeJoinBudget::new(u64::MAX, 0);
        let mut meter = WorkMeter::over(&mut budget);
        let third = ratio(&mut meter, "1", "3");
        let two_sixths = ratio(&mut meter, "2", "6");
        let half = ratio(&mut meter, "1", "2");
        assert_eq!(
            third.compare(&two_sixths, &mut meter).unwrap(),
            Ordering::Equal
        );
        assert_eq!(third.compare(&half, &mut meter).unwrap(), Ordering::Less);
        assert_eq!(half.compare(&third, &mut meter).unwrap(), Ordering::Greater);

        let (parsed, parse_only) = compare_under(u64::MAX, false);
        assert!(parsed.is_ok());
        let (compared, spent) = compare_under(u64::MAX, true);
        assert_eq!(compared.unwrap(), Ordering::Equal);
        assert!(spent > parse_only, "the products are charged");
        assert!(compare_under(spent, true).0.is_ok());
        let (denied, _) = compare_under(spent - 1, true);
        assert!(matches!(denied, Err(ValidationFailure::Budget(_))));
    }

    /// The wrappers of a declared field's type are written into blocks
    /// charged first: denied one byte short, admitted at exactly what the
    /// run consumed (FR-038-AC-504).
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn declared_field_type_wrappers_are_charged_before_they_are_written() {
        use super::super::model_members::{Multiplicity, NativeTypeRef, TypedSlot};
        let field = FieldDecl {
            identity: "ix://acme/orders/Order/v".into(),
            slot: TypedSlot {
                name: Some("v".into()),
                optional: false,
                type_ref: Some(SelectedTypeRef::Native(NativeTypeRef::Clock)),
                decimal: None,
                multiplicity: Multiplicity {
                    lower: 0,
                    upper: Some(3),
                    ordered: true,
                    unique: false,
                },
            },
            optional: true,
            redefines: None,
        };
        let run = |limit: u64| {
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let mut meter = WorkMeter::over(&mut budget);
            let rendered = declared_field_type(
                &field,
                |_| Some("ix://filament/native/Clock".to_owned()),
                &mut meter,
            );
            (rendered, budget.read_storage_consumed())
        };
        let (rendered, spent) = run(u64::MAX);
        assert_eq!(
            rendered.unwrap().as_deref(),
            Some("Sequence<Option<ix://filament/native/Clock>>")
        );
        assert!(spent > 0);
        assert!(run(spent).0.is_ok());
        assert!(matches!(
            run(spent - 1).0,
            Err(ValidationFailure::Budget(_))
        ));
    }

    /// The comparisons that replaced rendering a string to compare with
    /// agree with the rendering they replaced.
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn unrendered_comparisons_agree_with_the_rendering_they_replace() {
        for number in [0_u64, 7, 10, 99, 100, 12345, u64::MAX] {
            assert!(decimal_is(&number.to_string(), number));
            assert!(!decimal_is(&(number / 2 + 1).to_string(), number) || number / 2 + 1 == number);
        }
        assert!(!decimal_is("", 0) && !decimal_is("00", 0) && !decimal_is("-1", 1));
        assert!(concat_is("a/b/c", &["a", "/", "b/c"]) && concat_is("", &[]));
        assert!(!concat_is("a/b", &["a", "/"]) && !concat_is("a", &["a", "b"]));
        let integer = |value| CheckedTerm::Literal {
            type_id: node("t"),
            value_kind: LiteralKind::Integer,
            value: crate::CheckedJson::from_serializable(&value).unwrap(),
        };
        assert!(scalar_matches(Some(&integer(json!(12))), Some("12")));
        assert!(!scalar_matches(Some(&integer(json!(12))), Some("012")));
        assert!(!scalar_matches(Some(&integer(json!(12))), None));
        assert!(scalar_matches(Some(&integer(json!("x"))), None));
        assert!(scalar_matches(None, None) && !scalar_matches(None, Some("")));
    }

    /// The predicate node decides, then the constraint nodes in turn, and a
    /// proper prefix sorts first.
    #[trace("TC-048", "FR-038-AC-650")]
    #[test]
    fn clock_predicate_parts_compare_their_key_nodes_in_turn() {
        let ids: Vec<CheckedNodeId> = ["a", "b", "c", "d"]
            .map(|name| CheckedNodeId {
                package: "p".into(),
                path: vec![crate::CheckedNodePathSegment::Name(name.into())],
                ordinal: 0,
            })
            .into();
        let order = |left: &[usize], right: &[usize]| {
            let key = |part: &[usize]| part.iter().map(|&at| &ids[at]).collect::<Vec<_>>();
            clock_predicate_part_order(&key(left), &key(right))
        };
        assert_eq!(order(&[0, 3], &[1, 2]), Ordering::Less);
        assert_eq!(order(&[1, 2], &[0, 3]), Ordering::Greater);
        assert_eq!(order(&[0, 1, 2], &[0, 2]), Ordering::Less);
        assert_eq!(order(&[0, 1], &[0, 1, 2]), Ordering::Less);
        assert_eq!(order(&[0, 1], &[0, 1]), Ordering::Equal);
    }
}
