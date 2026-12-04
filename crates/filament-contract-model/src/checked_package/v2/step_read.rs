// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The FR-828 step identity read carrier (FSpec FR-322 "Protocol step
//! identity reads").
//!
//! A `protocol`/`step_read` node is the one carrier of a read of a protocol
//! step's message, delivery or effect identity. Its body is
//! `{term: "step-read", field, target}`; the field and the target are its
//! identity, so every read of one field of one node shares one carrier. The
//! reader joins each carrier to its target node and identity type, and
//! [`CheckedPackageV2::step_reads_of_clause`] answers which nodes a temporal
//! clause reads, by syntactic reachability from the clause's read roots.

use super::{
    CheckedNodeKind, CheckedPackageV2, CheckedTerm, CompositeTypeForm, GraphIndex, ProtocolForm,
    RawSemanticNodeV2, StepIdentityField, StepIdentityKind, TemporalForm,
};
use crate::JsonPointer;
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::{
    CheckedNodeId, CheckedNodePathSegment, CheckedPackageRefusalCause, CheckedPackageRefusalCode,
};
use ix_trace_rs::implements;
use std::collections::BTreeSet;
use std::sync::Arc;

/// The control operators a step read of `field` may target.
fn admitted_operators(field: StepIdentityField) -> &'static [&'static str] {
    match field {
        StepIdentityField::Message => &["send", "receive"],
        StepIdentityField::Delivery => &["receive"],
        StepIdentityField::Effect => &["effect"],
    }
}

/// The identity type a read of `field` yields an option over.
fn identity_kind(field: StepIdentityField) -> StepIdentityKind {
    match field {
        StepIdentityField::Message => StepIdentityKind::Message,
        StepIdentityField::Delivery => StepIdentityKind::Delivery,
        StepIdentityField::Effect => StepIdentityKind::EffectOccurrence,
    }
}

/// The `operator` of a `protocol`/`control` node's application body.
fn control_operator(term: Option<&CheckedTerm>) -> Option<&str> {
    match term? {
        CheckedTerm::Application { operation, .. } => operation.member_text("operator"),
        _ => None,
    }
}

/// The derived id of a node of the step identity read forms: the package of
/// `key`, the fixed `segments` and ordinal 0.
fn derived_id(key: &CheckedNodeId, segments: Vec<CheckedNodePathSegment>) -> CheckedNodeId {
    CheckedNodeId {
        package: key.package.clone(),
        path: segments,
        ordinal: 0,
    }
}

fn name(text: &str) -> CheckedNodePathSegment {
    CheckedNodePathSegment::Name(Arc::from(text))
}

fn node_pointer(position: usize) -> JsonPointer {
    JsonPointer::root()
        .key("semantic_graph")
        .key("nodes")
        .index(position)
}

fn refuse(
    code: CheckedPackageRefusalCode,
    cause: Option<CheckedPackageRefusalCause>,
    at: JsonPointer,
    locus: &CheckedNodeId,
) -> ValidationFailure {
    ValidationFailure::refused_at(code, at, cause, locus.clone())
}

/// The identity type kind the `semantic_type` node `type_id` is an option
/// over, when it is one.
fn option_over_identity(
    type_id: &CheckedNodeId,
    kinds: &[CheckedNodeKind],
    terms: &[Option<CheckedTerm>],
    index: &GraphIndex<'_>,
) -> Option<StepIdentityKind> {
    let &option = index.get(type_id)?;
    if kinds.get(option) != Some(&CheckedNodeKind::CompositeType(CompositeTypeForm::Option)) {
        return None;
    }
    let Some(CheckedTerm::Aggregate { members, .. }) = terms.get(option)?.as_ref() else {
        return None;
    };
    let [CheckedTerm::Reference { target }] = members.as_slice() else {
        return None;
    };
    let &inner = index.get(target)?;
    match (kinds.get(inner)?, terms.get(inner)?.as_ref()?) {
        (
            CheckedNodeKind::Protocol(ProtocolForm::StepIdentityType),
            CheckedTerm::StepIdentityType { kind },
        ) => Some(*kind),
        _ => None,
    }
}

/// Joins the step read carriers and the identity type nodes at the
/// declaration step, carriers in ascending node-id order, the first failure
/// reported: an absent target refuses `missing_declaration`/`missing-name`; a
/// target of a kind the field does not admit, or a `semantic_type` that is not
/// the option over the field's identity type node, refuses
/// `ill_typed`/`operator-ineligible`, each at the carrier's `/body/target` or
/// `/semantic_type`; a node id that is not the derived id refuses
/// `invalid_package`/`invalid-derived-shape` at `/node_id`.
#[implements("FR-322-AC-480")]
pub(super) fn validate(
    nodes: &[RawSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    terms: &[Option<CheckedTerm>],
    index: &GraphIndex<'_>,
    keys: &[Arc<CheckedNodeId>],
) -> Result<(), ValidationFailure> {
    for (&carrier_id, &position) in index {
        let Some(CheckedNodeKind::Protocol(form)) = kinds.get(position).copied() else {
            continue;
        };
        let Some(node) = nodes.get(position) else {
            continue;
        };
        let Some(key) = keys.get(position) else {
            continue;
        };
        match (form, terms.get(position).and_then(Option::as_ref)) {
            (ProtocolForm::StepRead, Some(CheckedTerm::StepRead { field, target })) => {
                let at = || node_pointer(position).key("body").key("target");
                let Some(&target_position) = index.get(target) else {
                    return Err(refuse(
                        CheckedPackageRefusalCode::MissingDeclaration,
                        Some(CheckedPackageRefusalCause::MissingName),
                        at(),
                        carrier_id,
                    ));
                };
                let admitted = kinds.get(target_position)
                    == Some(&CheckedNodeKind::Protocol(ProtocolForm::Control))
                    && control_operator(terms.get(target_position).and_then(Option::as_ref))
                        .is_some_and(|operator| admitted_operators(*field).contains(&operator));
                if !admitted {
                    return Err(refuse(
                        CheckedPackageRefusalCode::IllTyped,
                        Some(CheckedPackageRefusalCause::OperatorIneligible),
                        at(),
                        carrier_id,
                    ));
                }
                if option_over_identity(&node.semantic_type, kinds, terms, index)
                    != Some(identity_kind(*field))
                {
                    return Err(refuse(
                        CheckedPackageRefusalCode::IllTyped,
                        Some(CheckedPackageRefusalCause::OperatorIneligible),
                        node_pointer(position).key("semantic_type"),
                        carrier_id,
                    ));
                }
                let target_key = keys
                    .get(target_position)
                    .map(Arc::clone)
                    .expect("a key stands at every graph position");
                let expected = derived_id(
                    key,
                    vec![
                        name("protocol"),
                        name("step_read"),
                        name(field.as_wire()),
                        CheckedNodePathSegment::Node(target_key),
                    ],
                );
                if **key != expected {
                    return Err(refuse(
                        CheckedPackageRefusalCode::InvalidPackage,
                        Some(CheckedPackageRefusalCause::InvalidDerivedShape),
                        node_pointer(position).key("node_id"),
                        carrier_id,
                    ));
                }
            }
            (ProtocolForm::StepIdentityType, Some(CheckedTerm::StepIdentityType { kind })) => {
                let expected = derived_id(
                    key,
                    vec![
                        name("protocol"),
                        name("step_identity_type"),
                        name(kind.as_wire()),
                    ],
                );
                if **key != expected {
                    return Err(refuse(
                        CheckedPackageRefusalCode::InvalidPackage,
                        Some(CheckedPackageRefusalCause::InvalidDerivedShape),
                        node_pointer(position).key("node_id"),
                        carrier_id,
                    ));
                }
            }
            (ProtocolForm::StepRead | ProtocolForm::StepIdentityType, _) => {
                return Err(refuse(
                    CheckedPackageRefusalCode::MalformedWire,
                    None,
                    node_pointer(position).key("body"),
                    carrier_id,
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

/// What a temporal clause reads of protocol steps: the target nodes of the
/// step read carriers its read roots reach.
///
/// When a reference of a read root cannot be resolved, the set is not exact
/// and every send, receive and effect node of the package stands in its
/// field's set, so no read is dropped.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StepReadSet {
    message: BTreeSet<CheckedNodeId>,
    delivery: BTreeSet<CheckedNodeId>,
    effect: BTreeSet<CheckedNodeId>,
    exact: bool,
}

impl StepReadSet {
    /// The `send` and `receive` nodes whose message identity is read.
    pub fn message_targets(&self) -> &BTreeSet<CheckedNodeId> {
        &self.message
    }

    /// The `receive` nodes whose delivery identity is read.
    pub fn delivery_targets(&self) -> &BTreeSet<CheckedNodeId> {
        &self.delivery
    }

    /// The `effect` nodes whose effect occurrence identity is read.
    pub fn effect_targets(&self) -> &BTreeSet<CheckedNodeId> {
        &self.effect
    }

    /// Whether every read was resolved to its carrier. `false` means the sets
    /// are the conservative fallback: every node of each field's kinds.
    pub fn is_exact(&self) -> bool {
        self.exact
    }

    fn of_field(&mut self, field: StepIdentityField) -> &mut BTreeSet<CheckedNodeId> {
        match field {
            StepIdentityField::Message => &mut self.message,
            StepIdentityField::Delivery => &mut self.delivery,
            StepIdentityField::Effect => &mut self.effect,
        }
    }
}

impl CheckedPackageV2 {
    /// The protocol steps the temporal clause `clause` reads (FR-828).
    ///
    /// A clause has three kinds of read roots: its formula, each capture's
    /// value term and its activation guard. The set holds the target of every
    /// `step_read` carrier reachable from a root through references
    /// (FR-322 "Where a carrier may be reached"); targets are the structural
    /// node ids of this package. The walk follows the references of every node kind it reaches, so the set
    /// over-approximates the reads of the clause. A clause that reads nothing
    /// yields empty sets.
    ///
    /// A clause that is absent, is no temporal clause, or whose references do
    /// not resolve yields the conservative fallback of
    /// [`StepReadSet::is_exact`]: every `send`/`receive` node for `message`,
    /// every `receive` node for `delivery` and every `effect` node for
    /// `effect`.
    pub fn step_reads_of_clause(&self, clause: &CheckedNodeId) -> StepReadSet {
        self.reads_of(clause)
            .unwrap_or_else(|| self.every_step_read())
    }

    fn reads_of(&self, clause: &CheckedNodeId) -> Option<StepReadSet> {
        let start = self.position_of(clause)?;
        if self.kinds.get(start) != Some(&CheckedNodeKind::Temporal(TemporalForm::TemporalClause)) {
            return None;
        }
        let Some(CheckedTerm::Application { arguments, .. }) = self.term_at(start) else {
            return None;
        };
        // over, clock, activation, captures, fairness, formula (FR-370).
        let [_, _, activation, captures, _, formula] = arguments.as_slice() else {
            return None;
        };
        let mut roots: Vec<&CheckedTerm> = vec![formula];
        match captures {
            CheckedTerm::Aggregate { members, .. } => {
                for member in members {
                    let CheckedTerm::Binding { value, .. } = member else {
                        return None;
                    };
                    roots.push(value);
                }
            }
            _ => return None,
        }
        let CheckedTerm::Aggregate { members, .. } = activation else {
            return None;
        };
        for member in members {
            if let CheckedTerm::Binding { name, value, .. } = member {
                if is_guard_member(name) {
                    roots.push(value);
                }
            }
        }

        let mut set = StepReadSet {
            exact: true,
            ..StepReadSet::default()
        };
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        let mut pending: Vec<usize> = Vec::new();
        let mut unresolved = false;
        let mut reach = |term: &CheckedTerm, pending: &mut Vec<usize>| {
            term.visit_reference_targets(&mut |target| match self.position_of(target) {
                Some(position) => pending.push(position),
                None => unresolved = true,
            });
        };
        for root in roots {
            reach(root, &mut pending);
        }
        while let Some(position) = pending.pop() {
            if !seen.insert(position) {
                continue;
            }
            let kind = *self.kinds.get(position)?;
            match kind {
                CheckedNodeKind::Protocol(ProtocolForm::StepRead) => {
                    let Some(CheckedTerm::StepRead { field, target }) = self.term_at(position)
                    else {
                        return None;
                    };
                    let key = self.structural_key(target)?;
                    set.of_field(*field).insert(key.clone());
                }
                // Every other node reached is followed through its references,
                // whatever its kind: a read can sit behind a function body, a
                // temporal term or a protocol node, and an over-wide set is only
                // incompleteness.
                _ => {
                    if let Some(term) = self.term_at(position) {
                        reach(term, &mut pending);
                    }
                }
            }
        }
        if unresolved {
            return None;
        }
        Some(set)
    }

    /// Every step node of the package in the set of each field it can be read
    /// through, the fallback of an unreadable clause.
    fn every_step_read(&self) -> StepReadSet {
        let mut set = StepReadSet::default();
        for (position, kind) in self.kinds.iter().enumerate() {
            if *kind != CheckedNodeKind::Protocol(ProtocolForm::Control) {
                continue;
            }
            let Some(key) = self.structural_key_at(position) else {
                continue;
            };
            match control_operator(self.term_at(position)) {
                Some("send") => {
                    set.message.insert(key.clone());
                }
                Some("receive") => {
                    set.message.insert(key.clone());
                    set.delivery.insert(key.clone());
                }
                Some("effect") => {
                    set.effect.insert(key.clone());
                }
                _ => {}
            }
        }
        set
    }
}

/// Intake of the activation member name: whether the binding is the state
/// machine guard member.
#[ix_trace_rs::string_edge]
fn is_guard_member(name: &str) -> bool {
    name == "guard"
}
