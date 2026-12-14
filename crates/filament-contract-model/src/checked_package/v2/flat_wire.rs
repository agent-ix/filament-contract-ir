//! The flat wire: strict wire validation of every node `body` and every
//! diagnostic `details` term against the closed body grammar of merged FSpec
//! FR-322 "Body grammar" (FR-038 "The flat wire", FR-038-AC-114 through
//! FR-038-AC-116).
//!
//! The grammar has five strata, and no production names itself or a higher
//! one, so the JSON depth of every package is fixed whatever its node count:
//!
//! | Stratum | Productions |
//! | --- | --- |
//! | Leaf | `literal`, `reference`, `dependency_reference` |
//! | Group | an `aggregate` whose members are each a Leaf or a `binding` whose value is a Leaf |
//! | Tuple | an `aggregate` whose members are each a Leaf or a Group |
//! | Member | a Leaf, a Group, or a `binding` whose value is a Leaf, a Group or a Tuple |
//! | Body | a Leaf; an `application` whose `arguments` are each a Member; an `aggregate` whose members are each a Member; a frame body; an abstraction relation body; an extension form body |
//!
//! Each [`Place`] below is one of those positions, and [`Flat`] enters the
//! terms of a body in document pre-order, outermost first, on `filament-walk`'s
//! heap stack, refusing the first term the place it stands in does not admit.
//! A diagnostic's `details` are each a Member. The check runs over the decoded
//! document after the closed-schema decode and before any identity is
//! recomputed, so a body outside the grammar refuses at the term itself and
//! never at a stale identity (FR-038-AC-116).
//!
//! This module decides where an application may stand, and, after those
//! refusals, whether a `temporal_interval` bound is outside its form's pattern
//! (FR-038 "The timed interval form" stage 1); the term's own closed shape is
//! [`crate::checked_package::common::validate_term`]'s, later.

use super::budgeted_read::denial;
use super::checked_json::CheckedJson;
use super::native_join_budget::{NativeJoinBudget, PackageReadStage};
use super::read_charge::{self, Meter, Site, WalkReservation};
use super::stage_storage::{self, Refusal};
use super::temporal::{interval_bound_outside_pattern_node, timed_upper_is_null_node};
use super::TermNode;
use super::{
    body_grammar, BodyGrammar, CheckedNodeId, CheckedNodeKind, CheckedNodeTag, HybridForm,
    TemporalForm, ValueForm,
};
use super::{ApplicationOperator, BodyTerm, RawCheckedPackageWireV2 as CheckedPackageWireV2};
use crate::checked_package::common::TermField;
use crate::checked_package::common::{Step, Trail, ValidationFailure};
use crate::checked_package::shared::CheckedOperandEntry;
use crate::checked_package::shared::{CheckedPackageRefusalCause, CheckedPackageRefusalCode};
use crate::checked_package::terms::{At, Cursor, TermSource};
use filament_walk::{Children, Walk};
use ix_trace_rs::implements;
use std::ops::ControlFlow;

#[implements("FSpec-FR-341-AC-22")]
fn imported_operation_wire_shape(value: TermNode<'_>) -> bool {
    value.exact_members(&["position"]) && value.get("position").and_then(TermNode::as_u64).is_some()
}

/// The charge site of the flat-wire check at graph node `index`.
fn flat_site(index: usize) -> Site {
    Site::new(PackageReadStage::WireChecks, index, "flat_wire")
}

/// A refusal about `at`, its whole owned diagnostic charged to the read
/// before any of it is built.
fn flat_refusal<'a>(
    meter: &Meter<'_>,
    position: usize,
    code: CheckedPackageRefusalCode,
    at: impl Into<stage_storage::Position<'a>>,
) -> ValidationFailure {
    stage_storage::refuse_charged(meter, flat_site(position), Refusal::new(code, at))
}

/// [`flat_refusal`] located at `node`, with the `cause` this stage determined.
fn flat_refusal_at<'a>(
    meter: &Meter<'_>,
    position: usize,
    code: CheckedPackageRefusalCode,
    cause: Option<CheckedPackageRefusalCause>,
    at: impl Into<stage_storage::Position<'a>>,
    node: &'a crate::checked_package::shared::CheckedNodeId,
) -> ValidationFailure {
    flat_refusal_at_site(meter, flat_site(position), code, cause, at, node)
}

/// [`flat_refusal_at`] charged at `site`.
fn flat_refusal_at_site<'a>(
    meter: &Meter<'_>,
    site: Site,
    code: CheckedPackageRefusalCode,
    cause: Option<CheckedPackageRefusalCause>,
    at: impl Into<stage_storage::Position<'a>>,
    node: &'a crate::checked_package::shared::CheckedNodeId,
) -> ValidationFailure {
    let mut refusal = Refusal::new(code, at).at_node(node);
    refusal.cause = cause;
    stage_storage::refuse_charged(meter, site, refusal)
}

/// The charge site of the interval-bound checks at graph node `index`.
fn interval_site(index: usize) -> Site {
    Site::new(PackageReadStage::WireChecks, index, "interval_bounds")
}

/// Where a term stands, which fixes what it may be.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Place {
    /// A node's `body`: a Leaf, an `application` or an `aggregate`.
    BodyRoot,
    /// An application's argument, a body aggregate's member, a `details` term:
    /// a Leaf, a Group or a `binding`.
    Member,
    /// A member of a Group: a Leaf or a `binding` whose value is a Leaf.
    GroupMember,
    /// A member of a Tuple: a Leaf or a Group.
    TupleMember,
    /// The value of a Group's `binding`: a Leaf.
    LeafOnly,
    /// The value of a Member's `binding`: a Leaf, a Group or a Tuple.
    BindingValue,
    /// A term of a `claim`/`probabilistic_claim` body, whose `form`, `activation`
    /// and `confidence` bindings nest aggregates of bindings below the Tuple
    /// stratum (FSpec FR-640 "Probabilistic claim node"): a Leaf, an `aggregate`
    /// of such terms, or a `binding` of one.
    Claim,
}

/// Whether an application body has a `boundary` binding among its arguments.
#[ix_trace_rs::string_edge]
fn carries_boundary_binding(body: TermNode<'_>) -> bool {
    body.kind() == Some(BodyTerm::Application)
        && body
            .array(TermField::Arguments)
            .is_some_and(|mut arguments| {
                arguments.any(|argument| {
                    argument.kind() == Some(BodyTerm::Binding)
                        && argument.field(TermField::Name).and_then(TermNode::as_str)
                            == Some("boundary")
                })
            })
}

/// The member `name` of an optional term.
fn member_of<'d>(term: Option<TermNode<'d>>, name: &str) -> Option<TermNode<'d>> {
    term.and_then(|term| term.get(name))
}

/// Classify the two published profile identities at the wire intake boundary.
#[ix_trace_rs::string_edge]
fn wrong_profile_member(operation: Option<TermNode<'_>>) -> bool {
    let member_operator =
        member_of(member_of(operation, "member"), "operator").and_then(TermNode::as_str);
    match member_of(operation, "identity").and_then(TermNode::as_str) {
        Some("filament.op.state.transition") => {
            member_operator.is_some_and(|name| name != "transition")
        }
        Some("filament.op.protocol.control") => member_operator == Some("transition"),
        _ => false,
    }
}

/// Check the closed transition profile layout before semantic joins.
#[ix_trace_rs::string_edge]
fn transition_profile_wire_shape(operation: Option<TermNode<'_>>) -> bool {
    let member = member_of(operation, "member");
    member_of(operation, "laws")
        .and_then(TermNode::items)
        .is_some_and(|mut laws| {
            laws.len() == 1
                && laws
                    .next()
                    .and_then(|law| law.get("role"))
                    .and_then(TermNode::as_str)
                    == Some("protocol_profile")
        })
        && member_of(member, "kind").and_then(TermNode::as_str) == Some("profile_operator")
        && member_of(member, "operator").and_then(TermNode::as_str) == Some("transition")
        && member_of(operation, "mode").is_none_or(TermNode::is_null)
        && member_of(operation, "leaves")
            .and_then(TermNode::items)
            .is_some_and(|leaves| leaves.len() == 0)
}

/// Checks every node body and every `details` term of `wire` against the flat
/// grammar, nodes first, in document order, then the diagnostics' `details`.
/// Closed node headers refuse before checking the single shipped graph, using
/// the same header decoder as the graph stage.
#[implements("FSpec-FR-341-AC-22")]
pub(super) fn check(
    wire: &CheckedPackageWireV2,
    bodies: &[CheckedJson],
    budget: &mut NativeJoinBudget,
) -> Result<Vec<CheckedNodeKind>, ValidationFailure> {
    let meter = Meter::new(budget);
    let mut kinds = read_charge::with_capacity(
        &mut meter.budget(),
        flat_site(0),
        wire.semantic_graph.nodes.len(),
    )?;
    for (position, node) in wire.semantic_graph.nodes.iter().enumerate() {
        let kind = super::node_kind_or_fault(node).map_err(|(code, member)| {
            // These families' malformed forms precede even a bad schema
            // version. Decode the successful header only once; inspect the
            // typed vocabulary again solely to preserve that refusal order.
            let malformed_form = CheckedNodeTag::from_wire(&node.node_tag).is_some_and(|tag| {
                matches!(
                    tag,
                    CheckedNodeTag::Extension | CheckedNodeTag::Hybrid | CheckedNodeTag::TimedModel
                ) && CheckedNodeKind::decode(tag, &node.semantic_form).is_none()
            });
            if malformed_form {
                flat_refusal(
                    &meter,
                    position,
                    CheckedPackageRefusalCode::MalformedWire,
                    stage_storage::node_path(position).key("semantic_form"),
                )
            } else {
                flat_refusal(
                    &meter,
                    position,
                    code,
                    stage_storage::node_path(position).key(member),
                )
            }
        })?;
        if let CheckedNodeKind::Protocol(form) = kind {
            if !matches!(
                form,
                super::ProtocolForm::ProtocolReference
                    | super::ProtocolForm::StepRead
                    | super::ProtocolForm::StepIdentityType
            ) {
                let expected_role = if form == super::ProtocolForm::Queue {
                    crate::checked_package::shared::CheckedOccurrenceRole::Generated
                } else {
                    crate::checked_package::shared::CheckedOccurrenceRole::Declaration
                };
                // Empty occurrences are diagnosed by the source-map pass;
                // a present occurrence with the wrong role is a wire defect.
                if node
                    .occurrences
                    .iter()
                    .any(|occurrence| occurrence.role != expected_role)
                    || node.declaration.is_some() != (form != super::ProtocolForm::Queue)
                {
                    return Err(flat_refusal(
                        &meter,
                        position,
                        CheckedPackageRefusalCode::MalformedWire,
                        stage_storage::node_path(position),
                    ));
                }
            }
        }
        let steps = [
            Step::Key("semantic_graph"),
            Step::Key("nodes"),
            Step::Index(position),
            Step::Key("body"),
        ];
        let at = Trail::Base(&steps);
        let json = &bodies[position];
        let body = TermNode::of(json);
        let checked = match body_grammar(kind) {
            BodyGrammar::Literal => {
                if body.kind() != Some(BodyTerm::Literal) {
                    Err(flat_refusal(
                        &meter,
                        position,
                        CheckedPackageRefusalCode::MalformedWire,
                        at,
                    ))
                } else {
                    check_term(
                        body,
                        &at,
                        Place::BodyRoot,
                        false,
                        Some(&node.node_id),
                        &mut meter.reservation(flat_site(position)),
                    )
                }
            }
            BodyGrammar::Extension => {
                if node.declaration.is_none() || node.owner.is_none() {
                    Err(flat_refusal(
                        &meter,
                        position,
                        CheckedPackageRefusalCode::MalformedWire,
                        stage_storage::node_path(position),
                    ))
                } else if node.occurrences.len() != 1
                    || node.occurrences[0].role
                        != crate::checked_package::shared::CheckedOccurrenceRole::Declaration
                    || node.occurrences[0].ordinal != 0
                {
                    Err(flat_refusal(
                        &meter,
                        position,
                        CheckedPackageRefusalCode::MalformedWire,
                        stage_storage::node_path(position).key("occurrences"),
                    ))
                } else {
                    super::extension::read_body(
                        body,
                        super::stage_storage::Position::Trail(at),
                        crate::checked_package::common::Ids {
                            sink: &mut **meter.budget(),
                            site: flat_site(position),
                            row: &wire.semantic_graph.operand_rows[position],
                        },
                    )
                    .map(|_| ())
                }
            }
            // A frame body and an abstraction relation body are closed shapes
            // of their own, and no application stands in either; an
            // application at the root of an abstraction relation body is a
            // term of the closed grammar, placed by the abstraction step.
            BodyGrammar::Frame => scan_members_at_node(
                body,
                &at,
                Some(&node.node_id),
                &mut meter.reservation(flat_site(position)),
            )
            .map(|_| ()),
            BodyGrammar::Term => {
                if kind == CheckedNodeKind::Claim(super::ClaimForm::StepRelation) {
                    scan_members_at_node(
                        body,
                        &at,
                        Some(&node.node_id),
                        &mut meter.reservation(flat_site(position)),
                    )
                    .map(|_| ())
                } else if kind == CheckedNodeKind::Claim(super::ClaimForm::ProbabilisticClaim) {
                    check_term(
                        body,
                        &at,
                        Place::Claim,
                        false,
                        Some(&node.node_id),
                        &mut meter.reservation(flat_site(position)),
                    )
                } else if matches!(
                    kind,
                    CheckedNodeKind::Claim(
                        super::ClaimForm::Schedulability | super::ClaimForm::OperationContract
                    )
                ) {
                    check_term_with_empty_leaf(
                        body,
                        &at,
                        Place::BodyRoot,
                        false,
                        true,
                        Some(&node.node_id),
                        &mut meter.reservation(flat_site(position)),
                    )
                } else if kind == CheckedNodeKind::State(super::StateForm::OperationAnchor) {
                    check_anchor_flat_wire(
                        body,
                        &at,
                        Some(&node.node_id),
                        &mut meter.reservation(flat_site(position)),
                    )
                } else if kind == CheckedNodeKind::Protocol(super::ProtocolForm::ProtocolReference)
                    && body.kind() == Some(BodyTerm::Application)
                    && body.operator() == Some(ApplicationOperator::ProtocolControl)
                {
                    Err(flat_refusal(
                        &meter,
                        position,
                        CheckedPackageRefusalCode::MalformedWire,
                        at,
                    ))
                } else if kind == CheckedNodeKind::Expression(super::ExpressionForm::ClockPredicate)
                {
                    // The shape's borrow of the budget ends with this statement.
                    let shape = super::timed_model::check_clock_predicate_wire(
                        node,
                        position,
                        &mut meter.budget(),
                    );
                    shape.and_then(|()| {
                        check_term(
                            body,
                            &at,
                            Place::BodyRoot,
                            false,
                            Some(&node.node_id),
                            &mut meter.reservation(flat_site(position)),
                        )
                        .map(|_| ())
                    })
                } else {
                    check_term(
                        body,
                        &at,
                        Place::BodyRoot,
                        false,
                        Some(&node.node_id),
                        &mut meter.reservation(flat_site(position)),
                    )
                    .and_then(|_| {
                        // FSpec FR-341-AC-19 fixes these two profile-member
                        // pairs in the published schema. Reject them during
                        // wire validation, before a stale application key or
                        // the operation step can decide the outcome.
                        let operation = body.get("operation");
                        if wrong_profile_member(operation) {
                            return Err(flat_refusal(&meter, position, CheckedPackageRefusalCode::MalformedWire, at.key("operation").key("member").key("operator")));
                        }
                        let member = member_of(operation, "member");
                        if let Some(imported) = member_of(member, "imported_operation") {
                            if !imported_operation_wire_shape(imported) {
                                return Err(flat_refusal(&meter, position,
                                    CheckedPackageRefusalCode::MalformedWire,
                                    at.key("operation").key("member").key("imported_operation")));
                            }
                        }
                        // FSpec FR-322 "Named type arguments", rule 1: the
                        // optional `alias` label of a `type_argument` member
                        // is `{package, node}`, two nonempty strings, and
                        // appears on no other member kind.
                        if let Some(alias) = member_of(member, "alias") {
                            let operation_at = at.key("operation");
                            let member_at = operation_at.key("member");
                            let alias_at = member_at.key("alias");
                            let on_type_argument = member_of(member, "kind")
                                .and_then(TermNode::as_str)
                                == Some("type_argument");
                            if !on_type_argument || !alias.exact_members(&["package", "node"]) {
                                return Err(flat_refusal(&meter, position, CheckedPackageRefusalCode::MalformedWire, alias_at));
                            }
                            for name in ["package", "node"] {
                                if !member_of(Some(alias), name)
                                    .and_then(TermNode::as_str)
                                    .is_some_and(|text| !text.is_empty())
                                {
                                    return Err(flat_refusal(&meter, position, CheckedPackageRefusalCode::MalformedWire, alias_at.key(name)));
                                }
                            }
                        }
                        let relationship_end = member_of(member, "kind")
                            .and_then(TermNode::as_str)
                            == Some("relationship_end");
                        // The read's borrow of the budget ends with this
                        // statement, so a denial can borrow it again.
                        let destination_read = relationship_end
                            .then(|| member_of(member, "destination_type"))
                            .flatten()
                            .map(|destination| {
                                destination.node_id(&mut **meter.budget(), flat_site(position))
                            });
                        let destination_missing = match destination_read {
                            Some(read) => read
                                .map_err(|_| denial(&meter.budget()))?
                                .valid()
                                .is_none(),
                            None => true,
                        };
                        if relationship_end && destination_missing {
                            return Err(flat_refusal(&meter, position, CheckedPackageRefusalCode::MalformedWire, at.key("operation")
                                    .key("member")
                                    .key("destination_type")
                                    ));
                        }
                        if kind == CheckedNodeKind::State(super::StateForm::Transition) {
                            let decoded = body
                                .decode(json.document(), &mut meter.budget(), flat_site(position))?
                                .ok();
                            let transition_shape = decoded
                                .as_ref()
                                .and_then(super::structural::typed_transition_body)
                                .is_some()
                                && transition_profile_wire_shape(operation);
                            if !transition_shape {
                                return Err(flat_refusal(&meter, position, CheckedPackageRefusalCode::MalformedWire, at));
                            }
                            if let Some(ordinal) = node.occurrences.iter().position(|occurrence| {
                                occurrence.role
                                    != crate::checked_package::shared::CheckedOccurrenceRole::Claim
                            }) {
                                return Err(flat_refusal(&meter, position, CheckedPackageRefusalCode::MalformedWire, stage_storage::node_path(position)
                                        .key("occurrences")
                                        .index(ordinal)
                                        .key("role")));
                            }
                        }
                        // FSpec FR-322-AC-462: a `boundary` member on a node that
                        // is not a `protocol`/`role` or `protocol`/`control` node.
                        if !matches!(
                            kind,
                            CheckedNodeKind::Protocol(
                                super::ProtocolForm::Role | super::ProtocolForm::Control
                            )
                        ) && carries_boundary_binding(body)
                        {
                            return Err(flat_refusal(
                                &meter,
                                position,
                                CheckedPackageRefusalCode::MalformedWire,
                                stage_storage::node_path(position),
                            ));
                        }
                        let CheckedNodeKind::Protocol(form) = kind else {
                            return Ok(());
                        };
                        let Some(decoded) = body
                            .decode(json.document(), &mut meter.budget(), flat_site(position))?
                            .ok()
                        else {
                            return Ok(());
                        };
                        if let Some(defect) =
                            super::protocol_body::wire_layout_defect(form, &decoded)
                        {
                            let invalid = Some(CheckedPackageRefusalCause::InvalidValue);
                            Err(match defect {
                                super::protocol_body::ProtocolLayoutWireDefect::Body
                                | super::protocol_body::ProtocolLayoutWireDefect::EnumValue => {
                                    flat_refusal(
                                        &meter,
                                        position,
                                        CheckedPackageRefusalCode::MalformedWire,
                                        stage_storage::node_path(position),
                                    )
                                }
                                super::protocol_body::ProtocolLayoutWireDefect::NegativeQueueCapacity => {
                                    flat_refusal_at(
                                        &meter,
                                        position,
                                        CheckedPackageRefusalCode::InvalidPackage,
                                        invalid,
                                        at.key("arguments")
                                            .index(1)
                                            .key("value")
                                            .key("members")
                                            .index(1)
                                            .key("value"),
                                        &node.node_id,
                                    )
                                }
                                super::protocol_body::ProtocolLayoutWireDefect::NegativeBound {
                                    argument,
                                    member,
                                    binding,
                                } => {
                                    let arguments = at.key("arguments");
                                    let argument_at = arguments.index(argument);
                                    let value_at = argument_at.key("value");
                                    let members_at = value_at.key("members");
                                    let member_at = members_at.index(member);
                                    if binding {
                                        flat_refusal_at(
                                            &meter,
                                            position,
                                            CheckedPackageRefusalCode::InvalidPackage,
                                            invalid,
                                            member_at.key("value"),
                                            &node.node_id,
                                        )
                                    } else {
                                        flat_refusal_at(
                                            &meter,
                                            position,
                                            CheckedPackageRefusalCode::InvalidPackage,
                                            invalid,
                                            member_at,
                                            &node.node_id,
                                        )
                                    }
                                }
                            })
                        } else {
                            Ok(())
                        }
                    })
                }
            }
            BodyGrammar::TimedModel => {
                let CheckedNodeKind::TimedModel(form) = kind else {
                    unreachable!("timed grammar requires a timed kind")
                };
                super::timed_model::check_wire(node, form, position, &mut meter.budget())
            }
            BodyGrammar::Probabilistic => {
                let CheckedNodeKind::Probabilistic(form) = kind else {
                    unreachable!("probabilistic grammar requires a probabilistic kind")
                };
                super::probabilistic::check_wire(node, form, position, &mut meter.budget())
            }
            BodyGrammar::Hybrid => {
                let super::CheckedNodeKind::Hybrid(form) = kind else {
                    unreachable!("hybrid grammar is selected only for hybrid nodes")
                };
                super::hybrid::check_wire(node, form, position, &mut meter.budget())
            }
            BodyGrammar::AbstractionRelation
            | BodyGrammar::FlatCorrespondence
            | BodyGrammar::ModelCorrespondence => {
                if body.kind() == Some(BodyTerm::Application) {
                    check_term(
                        body,
                        &at,
                        Place::BodyRoot,
                        false,
                        Some(&node.node_id),
                        &mut meter.reservation(flat_site(position)),
                    )
                } else {
                    scan_members_at_node(
                        body,
                        &at,
                        Some(&node.node_id),
                        &mut meter.reservation(flat_site(position)),
                    )
                    .map(|_| ())
                }
            }
            BodyGrammar::Refinement => {
                let decoded =
                    body.decode(json.document(), &mut meter.budget(), flat_site(position))?;
                super::refinement::check_wire(
                    body,
                    decoded.as_ref().ok(),
                    &at,
                    &mut meter.reservation(flat_site(position)),
                )
            }
        };
        checked.map_err(|failure| super::with_node_locus(failure, &node.node_id))?;
        kinds.push(kind);
    }
    for (entry_index, entry) in wire.diagnostics.entries.iter().enumerate() {
        for (detail_index, detail) in entry.details.iter().enumerate() {
            let steps = [
                Step::Key("diagnostics"),
                Step::Key("entries"),
                Step::Index(entry_index),
                Step::Key("details"),
                Step::Index(detail_index),
            ];
            check_term(
                TermNode::of(detail),
                &Trail::Base(&steps),
                Place::Member,
                true,
                None,
                &mut meter.reservation(flat_site(0)),
            )?;
        }
    }
    read_charge::end_stage(&mut meter.budget());
    Ok(kinds)
}

/// The fourth anchor binding is a bare point object, outside the term grammar.
/// The graph-shape stage owns its closed binding and value refusals.
fn check_anchor_flat_wire<'a, V: TermSource<'a>>(
    body: V,
    at: &Trail<'a>,
    locus: Option<&CheckedNodeId>,
    reservation: &mut WalkReservation<'_>,
) -> Result<(), ValidationFailure> {
    fn is_point<'a, V: TermSource<'a>>(member: V) -> bool {
        member.member("name").and_then(TermSource::text) == Some("execution_point")
    }
    let members = || body.member("members").and_then(TermSource::items);
    if members().is_none() || body.kind() != Some(BodyTerm::Aggregate) {
        return check_term(body, at, Place::BodyRoot, false, locus, reservation);
    }
    let count = members().map_or(0, Iterator::count);
    if count < 4 && !members().is_some_and(|mut items| items.any(is_point)) {
        return check_term(body, at, Place::BodyRoot, false, locus, reservation);
    }
    for (index, member) in members().into_iter().flatten().enumerate() {
        if is_point(member) {
            continue;
        }
        let members_at = at.key("members");
        let member_at = members_at.index(index);
        check_term(
            member.shorter(),
            &member_at,
            Place::Member,
            false,
            locus,
            reservation,
        )?;
    }
    Ok(())
}

/// A `temporal_interval` bound outside its form's pattern (FR-038 "The timed
/// interval form" stage 1; merged FSpec FR-370: "during strict wire validation,
/// before any step"), refused `invalid_package`/`invalid-value` at the bound,
/// first in member order and in node position order, after the nested-application
/// refusals above (the spec is silent on the order of the two wire checks, an IR
/// reading). One flat loop over the nodes: no recursion.
pub(super) fn check_interval_bounds(
    wire: &CheckedPackageWireV2,
    bodies: &[CheckedJson],
    kinds: &[CheckedNodeKind],
    budget: &mut NativeJoinBudget,
) -> Result<(), ValidationFailure> {
    let mut hybrid_formulas = None;
    for (position, (node, &kind)) in wire.semantic_graph.nodes.iter().zip(kinds).enumerate() {
        let body = TermNode::of(&node.body);
        if matches!(
            body_grammar(kind),
            BodyGrammar::Frame
                | BodyGrammar::Extension
                | BodyGrammar::TimedModel
                | BodyGrammar::Probabilistic
                | BodyGrammar::Hybrid
        ) || body.kind() != Some(BodyTerm::Application)
        {
            continue;
        }
        let operation = match body.view() {
            Some(super::TermView::Application { operation, .. }) => Some(operation),
            _ => body.get("operation").filter(|value| !value.is_null()),
        };
        let Some(operation) = operation else {
            continue;
        };
        let outside_pattern = interval_bound_outside_pattern_node(operation);
        let mut nonhybrid_open_upper = false;
        if timed_upper_is_null_node(operation) {
            if hybrid_formulas.is_none() {
                hybrid_formulas = Some(hybrid_formula_nodes(wire, bodies, kinds, budget)?);
            }
            nonhybrid_open_upper = hybrid_formulas
                .as_ref()
                .is_none_or(|formulas| !formulas.contains(&node.node_id));
        }
        if let Some(bound) = outside_pattern.or(nonhybrid_open_upper.then_some("upper")) {
            let interval = stage_storage::node_path(position)
                .key("body")
                .key("operation")
                .key("member")
                .key("interval")
                .key(bound);
            let meter = Meter::new(&mut *budget);
            return Err(flat_refusal_at_site(
                &meter,
                interval_site(position),
                CheckedPackageRefusalCode::InvalidPackage,
                Some(CheckedPackageRefusalCause::InvalidValue),
                interval,
                &node.node_id,
            ));
        }
    }
    read_charge::end_stage(budget);
    Ok(())
}

/// A member of an application body that is present and not `null`.
fn member<'d>(body: TermNode<'d>, name: &str) -> Option<TermNode<'d>> {
    body.get(name).filter(|value| !value.is_null())
}

/// Calls `visit` with the target of each argument of the application `body`,
/// in order, and returns whether `body` has arguments to visit.
///
/// A malformed application still exposes its independent arguments to the
/// early interval exception check, so this reads the `arguments` member and
/// each argument's `target` directly; later shape checks own the refusal. A
/// well-formed application's reference arguments name the same targets. Each
/// target is built by a charged read at `site`, through the operand `row` of
/// the node holding the body.
fn application_targets(
    body: TermNode<'_>,
    row: &[CheckedOperandEntry],
    budget: &mut NativeJoinBudget,
    site: Site,
    mut visit: impl FnMut(
        &mut NativeJoinBudget,
        Option<&CheckedNodeId>,
    ) -> Result<(), ValidationFailure>,
) -> Result<bool, ValidationFailure> {
    let Some(arguments) = member(body, "arguments").and_then(TermNode::items) else {
        return Ok(false);
    };
    for argument in arguments {
        let target = match member(argument, "target") {
            Some(target) => target
                .node_id_in(&mut *budget, site, row)
                .map_err(|_| super::budgeted_read::denial(budget))?
                .spelled(),
            None => None,
        };
        visit(budget, target.as_ref())?;
    }
    Ok(true)
}

/// The formula nodes a hybrid claim reaches, as a flag per graph position,
/// beside the position table that finds a node by its ID.
struct HybridFormulas<'w> {
    /// Graph positions by node ID, sorted by ID then position. A duplicate ID
    /// resolves to its last position, as the raw lookup does until identity
    /// validation reports it.
    positions: Vec<(&'w CheckedNodeId, usize)>,
    formulas: Vec<bool>,
}

impl HybridFormulas<'_> {
    fn position(&self, id: &CheckedNodeId) -> Option<usize> {
        let upper = self.positions.partition_point(|(key, _)| *key <= id);
        self.positions
            .get(upper.checked_sub(1)?)
            .filter(|(key, _)| *key == id)
            .map(|&(_, position)| position)
    }

    fn contains(&self, id: &CheckedNodeId) -> bool {
        self.position(id)
            .is_some_and(|position| self.formulas.get(position) == Some(&true))
    }
}

/// Formula nodes reached by a claim whose over parameter is typed by a
/// hybrid model. This classification uses the raw graph only to decide the
/// timed-null wire exception; authenticated identity and joins run later.
/// Its position table, flags and worklist are charged at `interval_bounds`.
fn hybrid_formula_nodes<'w>(
    wire: &'w CheckedPackageWireV2,
    bodies: &[CheckedJson],
    kinds: &[CheckedNodeKind],
    budget: &mut NativeJoinBudget,
) -> Result<HybridFormulas<'w>, ValidationFailure> {
    let site = interval_site(0);
    let nodes = &wire.semantic_graph.nodes;
    let mut positions: Vec<(&CheckedNodeId, usize)> =
        read_charge::with_capacity(budget, site, nodes.len())?;
    positions.extend(
        nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position)),
    );
    positions.sort_unstable();
    let mut found = HybridFormulas {
        positions,
        formulas: read_charge::filled(budget, site, nodes.len(), false)?,
    };
    let mut pending: Vec<usize> = Vec::new();
    for (position, body) in bodies.iter().enumerate().take(nodes.len()) {
        if kinds.get(position) != Some(&CheckedNodeKind::Temporal(TemporalForm::TemporalClause)) {
            continue;
        }
        let (mut over, mut formula) = (None, None);
        let mut index = 0usize;
        application_targets(
            TermNode::of(body),
            &wire.semantic_graph.operand_rows[position],
            budget,
            interval_site(position),
            |_, target| {
                match index {
                    0 => over = target.and_then(|id| found.position(id)),
                    5 => formula = target.and_then(|id| found.position(id)),
                    _ => {}
                }
                index += 1;
                Ok(())
            },
        )?;
        let Some(over_position) = over else {
            continue;
        };
        if kinds.get(over_position) != Some(&CheckedNodeKind::Value(ValueForm::Parameter)) {
            continue;
        }
        let Some(over_node) = nodes.get(over_position) else {
            continue;
        };
        let Some(model_position) = found.position(&over_node.semantic_type) else {
            continue;
        };
        if kinds.get(model_position) == Some(&CheckedNodeKind::Hybrid(HybridForm::Model)) {
            if let Some(formula) = formula {
                read_charge::push(budget, site, &mut pending, formula)?;
            }
        }
    }
    let mut seen = read_charge::filled(budget, site, nodes.len(), false)?;
    while let Some(position) = pending.pop() {
        if std::mem::replace(&mut seen[position], true) {
            continue;
        }
        if kinds.get(position) != Some(&CheckedNodeKind::Temporal(TemporalForm::Formula)) {
            continue;
        }
        found.formulas[position] = true;
        application_targets(
            TermNode::of(&bodies[position]),
            &wire.semantic_graph.operand_rows[position],
            budget,
            interval_site(position),
            |budget, target| {
                if let Some(reached) = target.and_then(|id| found.position(id)) {
                    read_charge::push(budget, site, &mut pending, reached)?;
                }
                Ok(())
            },
        )?;
    }
    Ok(found)
}

/// Checks the term `root` at `at`, standing in `place`, and every term below
/// it. `details` is whether the term belongs to a diagnostic's `details`,
/// which refuses an application of the temporal formula and fairness classes as
/// it refuses a `case` one.
fn check_term<'a, V: TermSource<'a>>(
    root: V,
    at: &Trail<'a>,
    place: Place,
    details: bool,
    locus: Option<&CheckedNodeId>,
    reservation: &mut WalkReservation<'_>,
) -> Result<(), ValidationFailure> {
    check_term_with_empty_leaf(root, at, place, details, false, locus, reservation)
}

// FR-482 task records additionally use an empty aggregate for absent HI work
// and priority. It is a terminal leaf here, so the ordinary flat bound remains.
fn check_term_with_empty_leaf<'a, V: TermSource<'a>>(
    root: V,
    at: &Trail<'a>,
    place: Place,
    details: bool,
    empty_leaf: bool,
    locus: Option<&CheckedNodeId>,
    reservation: &mut WalkReservation<'_>,
) -> Result<(), ValidationFailure> {
    let (meter, site) = (reservation.meter, reservation.check);
    let charge = move |bytes: usize| meter.charge(site, bytes as u128);
    let cursor = Cursor::charged(at, &charge)?;
    let node = cursor.root(root, place);
    match read_charge::walk(
        &mut Flat {
            cursor,
            charge: &charge,
            meter,
            site,
            locus,
            _terms: std::marker::PhantomData,
            details,
            empty_leaf,
        },
        node,
        reservation,
    )? {
        ControlFlow::Continue(()) => Ok(()),
        ControlFlow::Break(failure) => Err(failure),
    }
}

/// A row expression stands at the root of its own SemanticTerm grammar.
pub(super) fn check_refinement_term<'a, 'b, V: TermSource<'a>>(
    root: V,
    at: &Trail<'b>,
    reservation: &mut WalkReservation<'_>,
) -> Result<(), ValidationFailure>
where
    'a: 'b,
{
    check_term(
        root.shorter(),
        at,
        Place::BodyRoot,
        false,
        None,
        reservation,
    )
}

/// Walks the values below the root of a frame or abstraction relation body,
/// each an object member or array element, in document pre-order, outermost
/// first, on `filament-walk`'s heap stack, and refuses the first application: a
/// `case` one `ill_typed`/`operator-ineligible` at its `operator`, any other
/// `malformed_wire` at the application. Charges one unit of work per value
/// entered, the work the abstraction relation step's body read is charged. A
/// pointer is built only for the application that refuses.
pub(super) fn scan_members<'a, V: TermSource<'a>>(
    body: V,
    at: &Trail<'a>,
    reservation: &mut WalkReservation<'_>,
) -> Result<u64, ValidationFailure> {
    scan_members_at_node(body, at, None, reservation)
}

fn scan_members_at_node<'a, V: TermSource<'a>>(
    body: V,
    at: &Trail<'a>,
    locus: Option<&CheckedNodeId>,
    reservation: &mut WalkReservation<'_>,
) -> Result<u64, ValidationFailure> {
    let (meter, site) = (reservation.meter, reservation.check);
    let charge = move |bytes: usize| meter.charge(site, bytes as u128);
    let cursor = Cursor::charged(at, &charge)?;
    let root = cursor.root(body, true);
    let mut scan = Scan {
        cursor,
        charge: &charge,
        meter,
        site,
        locus,
        _terms: std::marker::PhantomData,
        work: 0,
    };
    match read_charge::walk(&mut scan, root, reservation)? {
        ControlFlow::Continue(()) => Ok(scan.work),
        ControlFlow::Break(failure) => Err(failure),
    }
}

/// The walk of [`scan_members`]: every JSON value below the body root, an
/// object's members and an array's elements alike.
struct Scan<'a, 'c, V> {
    cursor: Cursor<'a>,
    charge: &'c dyn Fn(usize) -> Result<(), ValidationFailure>,
    meter: &'c dyn read_charge::ChargeAt,
    site: Site,
    locus: Option<&'c CheckedNodeId>,
    _terms: std::marker::PhantomData<V>,
    work: u64,
}

impl<'a, V: TermSource<'a>> Walk for Scan<'a, '_, V> {
    /// A value, and whether it is the body root.
    type Node = At<'a, bool, V>;
    type Frame = ();
    type Stop = ValidationFailure;

    fn enter(
        &mut self,
        node: At<'a, bool, V>,
        children: &mut Children<'_, At<'a, bool, V>>,
    ) -> ControlFlow<ValidationFailure> {
        if let Err(failure) = self.cursor.enter_charged(&node, self.charge) {
            return ControlFlow::Break(failure);
        }
        self.work = self.work.saturating_add(1);
        let is_root = node.extra;
        if !is_root && node.value.kind() == Some(BodyTerm::Application) {
            return ControlFlow::Break(nested_application_refusal(
                node.value,
                &self.cursor.trail(),
                false,
                self.locus,
                self.meter,
                self.site,
            ));
        }
        children.extend(
            node.value
                .children()
                .map(|(child, key, index)| self.cursor.child(child, key, index, false)),
        );
        ControlFlow::Continue(())
    }

    fn exit(&mut self, (): ()) -> ControlFlow<ValidationFailure> {
        ControlFlow::Continue(())
    }
}

/// The walk of [`check_term`].
struct Flat<'a, 'c, V> {
    cursor: Cursor<'a>,
    charge: &'c dyn Fn(usize) -> Result<(), ValidationFailure>,
    meter: &'c dyn read_charge::ChargeAt,
    site: Site,
    locus: Option<&'c CheckedNodeId>,
    _terms: std::marker::PhantomData<V>,
    details: bool,
    empty_leaf: bool,
}

impl<'a, V: TermSource<'a>> Walk for Flat<'a, '_, V> {
    type Node = At<'a, Place, V>;
    type Frame = ();
    type Stop = ValidationFailure;

    fn enter(
        &mut self,
        node: At<'a, Place, V>,
        children: &mut Children<'_, At<'a, Place, V>>,
    ) -> ControlFlow<ValidationFailure> {
        if let Err(failure) = self.cursor.enter_charged(&node, self.charge) {
            return ControlFlow::Break(failure);
        }
        let value = node.value;
        let place = node.extra;
        let below = match value.kind() {
            // An application stands only at a body root; its arguments are
            // each a Member.
            Some(BodyTerm::Application) if place == Place::BodyRoot => Place::Member,
            Some(BodyTerm::Application) => {
                return ControlFlow::Break(nested_application_refusal(
                    value,
                    &self.cursor.trail(),
                    self.details,
                    self.locus,
                    self.meter,
                    self.site,
                ));
            }
            Some(BodyTerm::Aggregate) => match place {
                Place::Claim => Place::Claim,
                Place::BodyRoot => Place::Member,
                Place::Member | Place::TupleMember => Place::GroupMember,
                Place::BindingValue => aggregate_stratum(value),
                Place::LeafOnly if self.empty_leaf && value.has_empty_members() => {
                    return ControlFlow::Continue(());
                }
                Place::GroupMember | Place::LeafOnly => {
                    return ControlFlow::Break(self.outside_grammar());
                }
            },
            Some(BodyTerm::Binding) => match place {
                Place::Claim => Place::Claim,
                Place::Member => Place::BindingValue,
                Place::GroupMember => Place::LeafOnly,
                Place::BodyRoot | Place::TupleMember | Place::LeafOnly | Place::BindingValue => {
                    return ControlFlow::Break(self.outside_grammar());
                }
            },
            // A Leaf has no subterm. A term of another shape is the closed
            // shape check's to refuse, later, and a frame or abstraction
            // relation term is no subterm.
            Some(
                BodyTerm::Literal
                | BodyTerm::Reference
                | BodyTerm::DependencyReference
                | BodyTerm::Frame
                | BodyTerm::AbstractionRelation
                | BodyTerm::ModelCorrespondence
                | BodyTerm::ImplementationGuarantee
                | BodyTerm::ComponentComposition
                | BodyTerm::StepRead
                | BodyTerm::StepIdentityType,
            )
            | None => return ControlFlow::Continue(()),
        };
        children.extend(
            value
                .subterms()
                .map(|(child, key, index)| self.cursor.child(child, Some(key), index, below)),
        );
        ControlFlow::Continue(())
    }

    fn exit(&mut self, (): ()) -> ControlFlow<ValidationFailure> {
        ControlFlow::Continue(())
    }
}

impl<'a, V: TermSource<'a>> Flat<'a, '_, V> {
    /// `malformed_wire` at the entered term: it stands where its stratum is
    /// not admitted.
    fn outside_grammar(&self) -> ValidationFailure {
        stage_storage::refuse_charged(
            self.meter,
            self.site,
            Refusal::new(
                CheckedPackageRefusalCode::MalformedWire,
                self.cursor.trail(),
            ),
        )
    }
}

/// The place of the members of an `aggregate` that stands as the value of a
/// Member's `binding`, where it may be a Group or a Tuple. The first member
/// that is not a Leaf decides: a `binding` makes it a Group, an `aggregate`
/// makes it a Tuple. An aggregate of Leaves is both, and its members need no
/// further place; a first non-Leaf member of another kind is refused by its own
/// place whichever stratum the aggregate is read as.
fn aggregate_stratum<'a>(aggregate: impl TermSource<'a>) -> Place {
    aggregate
        .subterms()
        .find_map(|(subterm, _, _)| match subterm.kind() {
            Some(BodyTerm::Aggregate) => Some(Place::TupleMember),
            Some(BodyTerm::Binding) => Some(Place::GroupMember),
            Some(
                BodyTerm::Literal
                | BodyTerm::Reference
                | BodyTerm::DependencyReference
                | BodyTerm::Application
                | BodyTerm::Frame
                | BodyTerm::AbstractionRelation
                | BodyTerm::ModelCorrespondence
                | BodyTerm::ImplementationGuarantee
                | BodyTerm::ComponentComposition
                | BodyTerm::StepRead
                | BodyTerm::StepIdentityType,
            )
            | None => None,
        })
        .unwrap_or(Place::GroupMember)
}

/// The refusal of an application that stands nested inside a node body or
/// another term, at `at`, where only a body root may hold one: a `case`
/// application refuses `ill_typed` with cause `operator-ineligible` at its
/// `operator` (merged FR-322 "Body grammar", FR-440 "Case placement"), and so
/// does an application of the `temporal_formula` or `temporal_fairness` class in
/// a diagnostic's `details` term (merged FR-370-AC-12); an application of any
/// other class refuses `malformed_wire` at the application itself.
pub(super) fn nested_application_refusal<'a>(
    application: impl TermSource<'a>,
    at: &Trail<'_>,
    details: bool,
    locus: Option<&CheckedNodeId>,
    meter: &dyn read_charge::ChargeAt,
    site: Site,
) -> ValidationFailure {
    let operator = application.operator();
    let operator_ineligible = match operator {
        Some(ApplicationOperator::Case) => true,
        Some(ApplicationOperator::TemporalFormula | ApplicationOperator::TemporalFairness) => {
            details
        }
        Some(
            ApplicationOperator::Call
            | ApplicationOperator::Unary
            | ApplicationOperator::Binary
            | ApplicationOperator::Conditional
            | ApplicationOperator::Let
            | ApplicationOperator::Quantify
            | ApplicationOperator::Collection
            | ApplicationOperator::Query
            | ApplicationOperator::Convert
            | ApplicationOperator::Pre
            | ApplicationOperator::Present
            | ApplicationOperator::Value
            | ApplicationOperator::Deref
            | ApplicationOperator::Reaches
            | ApplicationOperator::Temporal
            | ApplicationOperator::ProtocolControl
            | ApplicationOperator::StateTransition
            | ApplicationOperator::Claim
            | ApplicationOperator::StateClause
            | ApplicationOperator::Slots
            | ApplicationOperator::PlaceRef,
        )
        | None => false,
    };
    if operator_ineligible {
        let refusal = Refusal::new(CheckedPackageRefusalCode::IllTyped, at.key("operator"))
            .because(CheckedPackageRefusalCause::OperatorIneligible);
        let refusal = if let Some(locus) = locus {
            refusal.at_node(locus)
        } else {
            refusal
        };
        stage_storage::refuse_charged(meter, site, refusal)
    } else {
        stage_storage::refuse_charged(
            meter,
            site,
            Refusal::new(CheckedPackageRefusalCode::MalformedWire, *at),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{check, check_term, scan_members, Place};
    use crate::checked_package::common::Trail;
    use crate::checked_package::shared::{CheckedPackageRefusalCode, JsonPointer};
    use crate::checked_package::v2::read_charge::with_unmetered_walk as unmetered;
    use crate::checked_package::v2::NativeJoinBudget;
    use crate::checked_package::v2::{
        CheckedNodeTag, ExtensionForm, HybridForm, RawCheckedPackageWireV2, TimedModelForm,
    };
    use ix_trace_rs::trace;
    use serde_json::{json, Map, Value};

    /// `value` nested in `levels` arrays, each moved into the next: `json!`
    /// would copy the value below it, recursively.
    fn nested_in_arrays(value: Value, levels: usize) -> Value {
        (0..levels).fold(value, |inner, _| Value::Array(vec![inner]))
    }

    fn application() -> Value {
        json!({"term": "application", "operator": "call", "arguments": []})
    }

    /// Private wire-shape inputs only: check does not authenticate identity
    /// or admit a package. These inputs deliberately combine header defects.
    fn header_node(tag: &str, form: &str, schema: &str, body: Value) -> Value {
        let id = json!({"package": "test/header", "path": [tag, form], "ordinal": 0});
        json!({
            "schema_version": schema, "node_id": id.clone(), "semantic_type": id,
            "node_tag": tag, "semantic_form": form, "dependencies": [],
            "occurrences": [], "body": body,
        })
    }

    fn header_wire(nodes: Vec<Value>) -> RawCheckedPackageWireV2 {
        serde_json::from_value(json!({
            "contract_version": "filament.checked-package/v2",
            "name": "test/header",
            "lock": {
                "sources": [], "edition": {"role": "edition", "definition": {"authority": "test", "identity": "edition"}},
                "profile_selections": [], "definition_selections": [],
                "required_features": [], "dependency_selections": [],
            },
            "semantic_graph": {"graph_version": "filament.checked-semantic-graph/v2", "nodes": nodes, "operand_rows": vec![Vec::<u64>::new(); nodes.len()]},
            "source_map": [], "capability_report": [],
            "diagnostics": {"catalog": {"authority": "test", "identity": "diagnostics"}, "entries": []},
        })).expect("private flat-wire input")
    }

    fn header_refusal(nodes: Vec<Value>, code: CheckedPackageRefusalCode, path: &str) {
        let wire = header_wire(nodes);
        let bodies = wire
            .semantic_graph
            .nodes
            .iter()
            .map(|node| node.body.clone())
            .collect::<Vec<_>>();
        let failure = check(&wire, &bodies, &mut NativeJoinBudget::unlimited())
            .expect_err("damaged wire refuses");
        let crate::checked_package::common::ValidationFailure::Refused(refusal) = failure else {
            panic!("a refusal, not an incomplete result");
        };
        assert_eq!(refusal.code, code);
        assert_eq!(refusal.loci[0].path.clone(), JsonPointer::parse(path));
        assert_eq!(refusal.cause, None);
    }

    #[trace("TC-048")]
    #[test]
    fn flat_header_special_form_refusal_precedes_schema_and_body_defects() {
        for tag in [
            CheckedNodeTag::Extension,
            CheckedNodeTag::Hybrid,
            CheckedNodeTag::TimedModel,
        ] {
            for schema in [super::super::GRAPH_V2, "unsupported-schema"] {
                header_refusal(
                    vec![header_node(
                        tag.as_wire(),
                        "unknown-form",
                        schema,
                        application(),
                    )],
                    CheckedPackageRefusalCode::MalformedWire,
                    "/semantic_graph/nodes/0/semantic_form",
                );
            }
        }
    }

    /// FSpec TC-946 V6: a carrier cannot become a protocol declaration.
    #[trace("TC-048")]
    #[test]
    fn protocol_reference_rejects_protocol_application_at_wire_boundary() {
        header_refusal(
            vec![header_node(
                "protocol",
                "protocol_reference",
                super::super::GRAPH_V2,
                json!({"term": "application", "operator": "protocol_control", "arguments": []}),
            )],
            CheckedPackageRefusalCode::MalformedWire,
            "/semantic_graph/nodes/0/body",
        );
    }

    /// FSpec FR-825: an operation-contract record writes an absent population
    /// `maximum` as an empty aggregate, which the flat wire admits as a
    /// terminal leaf in that claim's body, as it does for a schedulability one.
    #[trace("TC-2053", "FR-825-AC-3")]
    #[test]
    fn operation_contract_population_without_a_maximum_is_wire_admitted() {
        let none = json!({"term": "aggregate", "members": []});
        let population = json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "maximum", "value": none}
        ]});
        let body = json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "populations", "value": {
                "term": "aggregate", "members": [population]
            }}
        ]});
        let wire = header_wire(vec![header_node(
            "claim",
            "operation_contract",
            super::super::GRAPH_V2,
            body,
        )]);
        let bodies = wire
            .semantic_graph
            .nodes
            .iter()
            .map(|node| node.body.clone())
            .collect::<Vec<_>>();
        let checked = check(&wire, &bodies, &mut NativeJoinBudget::unlimited());
        assert!(checked.is_ok(), "{checked:?}");
    }

    /// FSpec FR-464 step 1 rejects a known operator's damaged fixed layout
    /// before semantic graph validation can report a later defect.
    #[trace("TC-048", "FR-038-AC-453")]
    #[test]
    fn protocol_clause_rejects_short_layout_at_wire_boundary() {
        let mut node = header_node(
            "protocol",
            "protocol_clause",
            super::super::GRAPH_V2,
            json!({
                "term": "application", "operator": "protocol_control",
                "operation": {
                    "identity": "filament.op.protocol.control", "laws": [], "mode": null,
                    "member": {"kind": "profile_operator", "operator": "protocol"},
                    "leaves": []
                },
                "result_type": {"package": "test/header", "path": ["protocol", "protocol_clause"], "ordinal": 0},
                "arguments": []
            }),
        );
        node["declaration"] = json!({"qualified_name": ["Main"]});
        header_refusal(
            vec![node],
            CheckedPackageRefusalCode::MalformedWire,
            "/semantic_graph/nodes/0",
        );
    }

    #[trace("TC-048")]
    #[test]
    fn flat_header_known_special_forms_preserve_schema_priority() {
        let forms = ExtensionForm::ALL
            .iter()
            .map(|form| (CheckedNodeTag::Extension, form.as_wire()))
            .chain(
                HybridForm::ALL
                    .iter()
                    .map(|form| (CheckedNodeTag::Hybrid, form.as_wire())),
            )
            .chain(
                TimedModelForm::ALL
                    .iter()
                    .map(|form| (CheckedNodeTag::TimedModel, form.as_wire())),
            );
        for (tag, form) in forms {
            header_refusal(
                vec![header_node(
                    tag.as_wire(),
                    form,
                    "unsupported-schema",
                    application(),
                )],
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                "/semantic_graph/nodes/0/schema_version",
            );
        }
    }

    #[trace("TC-048")]
    #[test]
    fn flat_header_ordinary_unknown_tag_and_form_keep_decoder_dispositions() {
        for (tag, form, schema, code, member) in [
            (
                "unknown-tag",
                "integer",
                "unsupported-schema",
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                "schema_version",
            ),
            (
                "unknown-tag",
                "integer",
                super::super::GRAPH_V2,
                CheckedPackageRefusalCode::UnsupportedNodeTag,
                "node_tag",
            ),
            (
                "scalar_type",
                "unknown-form",
                "unsupported-schema",
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                "schema_version",
            ),
            (
                "scalar_type",
                "unknown-form",
                super::super::GRAPH_V2,
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                "semantic_form",
            ),
        ] {
            header_refusal(
                vec![header_node(tag, form, schema, application())],
                code,
                &format!("/semantic_graph/nodes/0/{member}"),
            );
        }
    }

    #[trace("TC-048")]
    #[test]
    fn flat_header_checks_keep_body_and_later_header_in_document_order() {
        let first = header_node(
            "scalar_type",
            "integer",
            super::super::GRAPH_V2,
            json!({"term": "aggregate", "members": [application()]}),
        );
        let second = header_node(
            "unknown-tag",
            "integer",
            super::super::GRAPH_V2,
            application(),
        );
        header_refusal(
            vec![first.clone(), second.clone()],
            CheckedPackageRefusalCode::MalformedWire,
            "/semantic_graph/nodes/0/body/members/0",
        );
        header_refusal(
            vec![second, first],
            CheckedPackageRefusalCode::UnsupportedNodeTag,
            "/semantic_graph/nodes/0/node_tag",
        );
    }

    /// The scan of a frame or abstraction relation body reaches an application
    /// at any depth without native recursion: one 200000 arrays deep is found,
    /// at a pointer of 200000 steps, on a thread whose stack is 256 KiB; the same
    /// body with none is charged one unit per value.
    #[trace("TC-048", "FR-038-AC-117")]
    #[test]
    fn tc_048_the_member_scan_reaches_a_deep_application_on_a_small_stack() {
        const LEVELS: usize = 200_000;
        let outcome = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                let mut body = Map::new();
                body.insert("term".to_owned(), json!("frame"));
                body.insert(
                    "creates".to_owned(),
                    nested_in_arrays(application(), LEVELS),
                );
                let body = Value::Object(body);
                let found = unmetered(|walk| scan_members(&body, &Trail::Base(&[]), walk));
                let mut clean = Map::new();
                clean.insert("term".to_owned(), json!("frame"));
                clean.insert("creates".to_owned(), nested_in_arrays(json!(1), LEVELS));
                let clean = Value::Object(clean);
                let worked = unmetered(|walk| scan_members(&clean, &Trail::Base(&[]), walk));
                filament_canonical::drop_value(body);
                filament_canonical::drop_value(clean);
                (found, worked)
            })
            .expect("spawns")
            .join()
            .expect("the scan ran to completion");
        let (found, worked) = outcome;
        let crate::checked_package::common::ValidationFailure::Refused(refusal) =
            found.expect_err("the application is found")
        else {
            panic!("a refusal");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
        let expected = format!("/creates{}", "/0".repeat(LEVELS));
        assert_eq!(refusal.loci[0].path.clone(), JsonPointer::parse(&expected));
        // The frame object, its `creates` array levels and the scalar at the
        // bottom, and the `term` member: LEVELS + 3 values.
        assert_eq!(worked, Ok(u64::try_from(LEVELS + 3).expect("count")));
    }

    #[trace("TC-472", "FR-038-AC-510", "FR-038-AC-511")]
    #[test]
    fn flat_faults_prepay_the_complete_final_diagnostic() {
        use crate::checked_package::common::{Step, ValidationFailure};
        use crate::checked_package::shared::CheckedPackageRefusalCause as Cause;
        use crate::checked_package::v2::read_charge::{Meter, SinkCell, Site};
        use crate::checked_package::v2::{
            CheckedPackagePendingOutcome, PackageReadStage, TermNode,
        };

        let id = serde_json::from_value(json!({
            "package": "test/flat", "path": ["value", "x/~é"], "ordinal": 0
        }))
        .unwrap();
        let steps = [
            Step::Key("semantic_graph"),
            Step::Key("nodes"),
            Step::Index(7),
            Step::Key("body"),
        ];
        let at = Trail::Base(&steps);
        for (bytes, place, details, located, code, suffix, cause) in [
            (br#"{"term":"application","operator":"call","arguments":[{"term":"application","operator":"unknown","arguments":[]}]}"#.as_slice(), Place::BodyRoot, false, false, CheckedPackageRefusalCode::MalformedWire, "/arguments/0", None),
            (br#"{"term":"application","operator":"call","arguments":[{"term":"application","operator":"case","arguments":[]}]}"#.as_slice(), Place::BodyRoot, false, true, CheckedPackageRefusalCode::IllTyped, "/arguments/0/operator", Some(Cause::OperatorIneligible)),
            (br#"{"term":"application","operator":"temporal_formula","arguments":[]}"#.as_slice(), Place::Member, true, false, CheckedPackageRefusalCode::IllTyped, "/operator", Some(Cause::OperatorIneligible)),
            (br#"{"term":"binding","name":"x","value":{"term":"literal","value":true}}"#.as_slice(), Place::BodyRoot, false, false, CheckedPackageRefusalCode::MalformedWire, "", None),
        ] {
            let document = filament_canonical::read(bytes, u64::MAX).unwrap();
            let expected_path = format!("/semantic_graph/nodes/7/body{suffix}");
            for shared_sink in [false, true] {
                let run = |budget: &mut NativeJoinBudget| {
                    let mut result = None;
                    let allocated = allocation_counter::measure(|| {
                        if shared_sink {
                            let cell = SinkCell::new(budget);
                            result = Some(super::check_term(TermNode::from_ref(document.root()), &at, place, details, located.then_some(&id), &mut cell.reservation(Site::new(PackageReadStage::WireChecks, 7, "flat_wire"))));
                        } else {
                            let meter = Meter::new(budget);
                            result = Some(super::check_term(TermNode::from_ref(document.root()), &at, place, details, located.then_some(&id), &mut meter.reservation(Site::new(PackageReadStage::WireChecks, 7, "flat_wire"))));
                        }
                    }).bytes_total;
                    (result.unwrap(), allocated)
                };
                let budget = |limit| NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
                let mut ample = budget(u64::MAX);
                let (expected, allocated) = run(&mut ample);
                let Err(ValidationFailure::Refused(refusal)) = &expected else { panic!("a grammar refusal") };
                assert_eq!(refusal.code, code);
                assert_eq!(refusal.cause, cause);
                assert_eq!(refusal.primary_path().unwrap().as_str(), expected_path);
                assert_eq!(refusal.locus.as_ref(), located.then_some(&id));
                assert_eq!(ample.take_paid(), Some(CheckedPackagePendingOutcome::Refused(code)));
                let required = ample.read_storage_consumed();
                assert_eq!(allocated, required);
                let mut exact = budget(required);
                assert_eq!(run(&mut exact), (expected.clone(), required));
                for limit in [0, required - 1] {
                    let mut short = budget(limit);
                    let (result, allocated) = run(&mut short);
                    assert!(matches!(result, Err(ValidationFailure::Budget(_))));
                    assert_eq!(allocated, short.read_storage_consumed());
                    assert!(short.first_unpaid_read_storage().is_some());
                    if limit != 0 {
                        assert_eq!(short.first_unpaid_locus().unwrap().form, "diagnostic");
                        assert_eq!(short.take_pending(), Some(CheckedPackagePendingOutcome::Refused(code)));
                    }
                }
                let mut repeated = budget(2 * required);
                assert_eq!(run(&mut repeated), (expected.clone(), required));
                assert_eq!(run(&mut repeated), (expected, required));
                assert_eq!(repeated.read_storage_consumed(), 2 * required);
            }
        }
    }

    /// A term's stratum is the place it stands in: a binding stands at no body
    /// root, a Group's member is no aggregate, and a Tuple's member is no binding.
    #[trace("TC-048", "FR-038-AC-114")]
    #[test]
    fn tc_048_a_term_is_checked_against_the_place_it_stands_in() {
        let leaf = json!({"term": "reference", "target": {}});
        let binding = |value: Value| json!({"term": "binding", "name": "n", "value": value});
        let aggregate = |members: Vec<Value>| json!({"term": "aggregate", "members": members});
        let refused_at = |term: Value, place: Place| {
            unmetered(|walk| check_term(&term, &Trail::Base(&[]), place, false, None, walk))
                .err()
                .map(|failure| match failure {
                    crate::checked_package::common::ValidationFailure::Refused(refusal) => refusal
                        .loci[0]
                        .path
                        .clone()
                        .map_or_else(|| "<none>".to_owned(), |path| path.as_str().to_owned()),
                    crate::checked_package::common::ValidationFailure::Incomplete(_)
                    | crate::checked_package::common::ValidationFailure::Budget(_) => {
                        "incomplete".to_owned()
                    }
                    other => panic!("unexpected term validation failure: {other:?}"),
                })
        };
        for (term, place, expected) in [
            (leaf.clone(), Place::BodyRoot, None),
            (binding(leaf.clone()), Place::BodyRoot, Some("")),
            (binding(leaf.clone()), Place::Member, None),
            (
                binding(binding(leaf.clone())),
                Place::Member,
                Some("/value"),
            ),
            (
                aggregate(vec![aggregate(vec![leaf.clone()])]),
                Place::Member,
                Some("/members/0"),
            ),
            (
                aggregate(vec![aggregate(vec![leaf.clone()])]),
                Place::BodyRoot,
                None,
            ),
            (
                binding(aggregate(vec![binding(leaf.clone())])),
                Place::Member,
                None,
            ),
            (
                binding(aggregate(vec![
                    aggregate(vec![leaf.clone()]),
                    binding(leaf.clone()),
                ])),
                Place::Member,
                Some("/value/members/1"),
            ),
            (
                binding(aggregate(vec![
                    binding(leaf.clone()),
                    aggregate(vec![leaf.clone()]),
                ])),
                Place::Member,
                Some("/value/members/1"),
            ),
        ] {
            assert_eq!(
                refused_at(term.clone(), place),
                expected.map(str::to_owned),
                "{term}"
            );
        }
    }
}
