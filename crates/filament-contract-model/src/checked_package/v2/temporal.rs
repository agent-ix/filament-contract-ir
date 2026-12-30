//! The temporal step of the reader order (FSpec FR-370 "Reader order"): after
//! the state step and before any operation refusal, the reader checks
//!
//! 1. the placement of every application of the three temporal classes that
//!    stand only at one node form's body root (`temporal`, `temporal_formula`
//!    and `temporal_fairness`; `case` is placed by the operation step), and of every `reference` to a
//!    `temporal`/`formula` or `temporal`/`fairness` node, over the whole graph in
//!    ascending structural node-id order;
//! 2. forbidden references in diagnostic details, in entry and detail order;
//! 3. then each `temporal`/`temporal_clause` node in ascending structural node-id
//!    order, each taken through its checks before the next clause is read:
//!    the profile identity (`unknown_profile`), the `over` reference, each
//!    fairness member's resolution, the profile fit of every interval and of the
//!    fairness argument, the interval bounds, then reachable aggregate atoms
//!    in ascending formula identity order,
//!
//! and reports the first defect. Operand family and count and `result_type`
//! stay the operation step's. The step reads only a well-formed member: a
//! member the operation step refuses as `operation-member-mismatch` is skipped
//! here.
//!
//! The module also owns the `temporal_interval` and `fairness` member shapes
//! ([`member_is_well_formed_node`]), the unbounded-integer comparison of integer
//! interval bounds ([`IntegerString`]) and the exact rational comparison of the
//! timed form's bounds ([`Rational`]), which the operation step and the term
//! walk read, and the timed form's lowest-terms graph check
//! ([`validate_timed_bounds_reduced`]), which runs before the frame step.

use super::frame::StepGraph;
use super::graph_storage::{GraphIndex, Stamps};
use super::identity::is_identifier;
use super::model_members::{MemberKind, ModelOwners, ModelRefusal, Resolved};
use super::natural::{compare_rationals, coprime};
use super::operation_catalog::OperationCatalog;
use super::operations::resolve_family;
use super::stage_storage::ScratchVec;
// These validators consume the strict decoder's authenticated typed table.
use super::structural::typed_admitted_reference as typed_reference;
use super::{
    member_pointer, ApplicationOperator, BoundedDomainForm, CheckedDiagnosticV2, CheckedNodeKind,
    CheckedPackageLockV2, CheckedSelectionRole, CheckedTerm, ClockConfiguration, CompositeTypeForm,
    FairnessGranularity, FairnessKind, HybridForm, IntervalEnd, IntervalFit, LawRole, LiteralKind,
    ModelForm, OperationMemberKind, RawSemanticNodeV2 as CheckedSemanticNodeV2, ReadContext,
    TemporalBinding, TemporalForm, TemporalProfile, TermNode, TermView, ValueForm,
};
use crate::checked_package::common::{node_pointer, ValidationFailure};
use crate::checked_package::shared::{
    CheckedArtifactRef, CheckedNodeId, CheckedNodePathSegment, CheckedPackageRefusalCause,
    CheckedPackageRefusalCode, JsonPointer,
};
use filament_walk::{Children, Walk};
use ix_trace_rs::implements;
#[cfg(test)]
use serde_json::Value;
use std::cmp::Ordering;
use std::ops::ControlFlow;

/// The three temporal operator classes whose applications stand only at the
/// body root of one node form, and that form (FSpec FR-370 "Placement and
/// profile fit"). A `case` application is placed by the operation step (merged
/// FR-440), not by this table.
const PLACED: [(ApplicationOperator, CheckedNodeKind); 3] = [
    (
        ApplicationOperator::Temporal,
        CheckedNodeKind::Temporal(TemporalForm::TemporalClause),
    ),
    (
        ApplicationOperator::TemporalFormula,
        CheckedNodeKind::Temporal(TemporalForm::Formula),
    ),
    (
        ApplicationOperator::TemporalFairness,
        CheckedNodeKind::Temporal(TemporalForm::Fairness),
    ),
];

/// Whether an application of this temporal operator class stands only at the
/// body root of its node form.
fn is_placed_class(operator: ApplicationOperator) -> bool {
    PLACED.iter().any(|(class, _)| *class == operator)
}

/// Whether a diagnostics entry's `details` term holds a `reference` to a node
/// `refused_target` names (a `temporal`/`formula`, `temporal`/`fairness` or
/// `expression`/`case` node), which is refused at the `details` term. A
/// reference to a union or union value node is an ordinary one (merged FSpec
/// FR-370 and FR-440: a `details` term may reference a `composite_type`/`union`
/// or `value`/`union_value` node). An application in a `details` term is
/// outside the body grammar and is refused ahead of this check (`flat_wire`).
pub(in crate::checked_package) fn references_refused_node(
    term: TermNode<'_>,
    refused_target: impl Fn(&CheckedNodeId) -> bool,
    cx: &mut ReadContext,
) -> Result<bool, ValidationFailure> {
    let mut pending: ScratchVec<TermNode<'_>> = cx.vec(1)?;
    pending.push(term);
    while let Some(term) = pending.pop() {
        if let Some(TermView::Reference { target }) = term.view() {
            // The target ID's storage is reserved before it is allocated.
            let site = super::read_charge::Site::new(super::PackageReadStage::Graph, 0, "details");
            let id = target
                .node_id(cx, site)
                .map_err(|_| super::budgeted_read::denial(cx))?;
            if id.valid().is_some_and(|id| refused_target(&id)) {
                return Ok(true);
            }
        }
        let subterms = term.subterms();
        cx.room(&mut pending, subterms.size_hint().0)?;
        for subterm in subterms {
            cx.push(&mut pending, subterm.value)?;
        }
    }
    Ok(false)
}

/// An integer string: the schema's `IntegerString`, `^(0|-?[1-9][0-9]*)$`.
/// Ordered as the integer it spells, of unbounded size: by sign, then digit
/// count, then digits, never as text and never through a fixed-width integer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::checked_package) struct IntegerString {
    negative: bool,
    zero: bool,
    /// The magnitude's digits, with no leading zero unless the magnitude is `0`.
    digits: Box<str>,
}

impl IntegerString {
    fn parts(text: &str) -> Option<(bool, &str)> {
        let (negative, digits) = text
            .strip_prefix('-')
            .map_or((false, text), |digits| (true, digits));
        let spelled = match digits.as_bytes() {
            [b'0'] => !negative,
            [first, rest @ ..] => {
                (b'1'..=b'9').contains(first) && rest.iter().all(u8::is_ascii_digit)
            }
            [] => false,
        };
        spelled.then_some((negative, digits))
    }

    /// The integer `text` spells, outside a budgeted read.
    #[ix_trace_rs::string_edge]
    #[cfg(test)]
    pub(in crate::checked_package) fn parse(text: &str) -> Option<Self> {
        let (negative, digits) = Self::parts(text)?;
        Some(Self {
            negative,
            zero: digits == "0",
            digits: digits.into(),
        })
    }

    #[ix_trace_rs::string_edge]
    fn parse_charged(text: &str, cx: &mut ReadContext) -> Result<Option<Self>, ValidationFailure> {
        let Some((negative, digits)) = Self::parts(text) else {
            return Ok(None);
        };
        Ok(Some(Self {
            negative,
            zero: digits == "0",
            digits: cx.boxed_str(digits)?,
        }))
    }

    /// The magnitude's decimal digits.
    fn digits(&self) -> &str {
        &self.digits
    }

    /// Whether this is `0`.
    fn is_zero(&self) -> bool {
        self.zero
    }
}

/// Compare borrowed, canonical signed-decimal parts without numeric conversion.
/// Callers retain ownership and account for examining digits in their own read context.
#[ix_trace_rs::string_edge]
pub(super) fn compare_integer_parts(
    left_negative: bool,
    left_digits: &str,
    right_negative: bool,
    right_digits: &str,
) -> Ordering {
    match (left_negative, right_negative) {
        (false, true) => Ordering::Greater,
        (true, false) => Ordering::Less,
        _ => {
            let magnitude = left_digits
                .len()
                .cmp(&right_digits.len())
                .then_with(|| left_digits.cmp(right_digits));
            if left_negative {
                magnitude.reverse()
            } else {
                magnitude
            }
        }
    }
}

impl Ord for IntegerString {
    fn cmp(&self, other: &Self) -> Ordering {
        compare_integer_parts(self.negative, &self.digits, other.negative, &other.digits)
    }
}

impl PartialOrd for IntegerString {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The exact rational `{numerator, denominator}` of the schema's
/// `NonNegativeRational`: `numerator` matching `^(0|[1-9][0-9]*)$` and
/// `denominator` matching `^[1-9][0-9]*$`. Lowest terms is a later, graph check
/// ([`validate_timed_bounds_reduced`]), not part of the pattern.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::checked_package) struct Rational {
    numerator: IntegerString,
    denominator: IntegerString,
}

impl Rational {
    fn read_node(
        value: TermNode<'_>,
        cx: &mut ReadContext,
    ) -> Result<Option<Self>, ValidationFailure> {
        if !value.exact_members(&["numerator", "denominator"]) {
            return Ok(None);
        }
        let (Some(numerator), Some(denominator)) = (
            value.get("numerator").and_then(TermNode::as_str),
            value.get("denominator").and_then(TermNode::as_str),
        ) else {
            return Ok(None);
        };
        let (Some(numerator), Some(denominator)) = (
            IntegerString::parse_charged(numerator, cx)?,
            IntegerString::parse_charged(denominator, cx)?,
        ) else {
            return Ok(None);
        };
        Ok(
            (!numerator.negative && !denominator.negative && !denominator.is_zero()).then_some(
                Self {
                    numerator,
                    denominator,
                },
            ),
        )
    }

    /// The exact comparison of two rationals, charged to the work limit at `at`.
    fn compare(
        &self,
        other: &Self,
        cx: &mut ReadContext,
        at: super::stage_storage::Site<'_>,
    ) -> Result<Ordering, ValidationFailure> {
        compare_rationals(
            (self.numerator.digits(), self.denominator.digits()),
            (other.numerator.digits(), other.denominator.digits()),
            cx,
            at,
        )
    }
}

/// A well-formed `temporal_interval` member's interval (FSpec FR-370).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::checked_package) enum Interval {
    /// `null`: an unbounded operator.
    Unbounded,
    /// `{lower, upper: null}`: a lower-bounded operator.
    LowerBounded,
    /// `{lower, upper}`: an interval operator.
    Closed {
        lower: IntegerString,
        upper: IntegerString,
    },
    /// `{lower, upper, lower_end, upper_end}`: the timed form.
    Timed {
        lower: Rational,
        upper: Option<Rational>,
        lower_end: IntervalEnd,
        upper_end: IntervalEnd,
    },
}

/// The form of a non-`null` `interval` object, told apart by its member set
/// alone (FR-038 "The timed interval form").
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum IntervalForm {
    /// Exactly `lower` and `upper`.
    Integer,
    /// Exactly `lower`, `upper`, `lower_end` and `upper_end`.
    Timed,
}

impl IntervalForm {
    fn of_node(interval: TermNode<'_>) -> Option<Self> {
        if interval.exact_members(&["lower", "upper"]) {
            Some(Self::Integer)
        } else if interval.exact_members(&["lower", "upper", "lower_end", "upper_end"]) {
            Some(Self::Timed)
        } else {
            None
        }
    }
}

fn interval_object_node(operation: TermNode<'_>) -> Option<TermNode<'_>> {
    let member = operation.get("member")?;
    if OperationMemberKind::from_wire(member.get("kind")?.as_str()?)
        != Some(OperationMemberKind::TemporalInterval)
    {
        return None;
    }
    let interval = member.get("interval")?;
    interval.is_object().then_some(interval)
}

/// Document-backed counterpart used by the strict flat-wire pass.
#[ix_trace_rs::string_edge]
pub(super) fn interval_bound_outside_pattern_node(operation: TermNode<'_>) -> Option<&'static str> {
    let member = operation.get("member")?;
    if OperationMemberKind::from_wire(member.get("kind")?.as_str()?)
        != Some(OperationMemberKind::TemporalInterval)
    {
        return None;
    }
    let interval = member.get("interval")?;
    if !interval.is_object() {
        return None;
    }
    let timed = interval.exact_members(&["lower", "upper", "lower_end", "upper_end"]);
    ["lower", "upper"].into_iter().find(|bound| {
        let Some(value) = interval.get(bound) else {
            return false;
        };
        if timed {
            if *bound == "upper" && value.is_null() {
                return false;
            }
            let Some(rational) = value.is_object().then_some(value) else {
                return true;
            };
            if !rational.exact_members(&["numerator", "denominator"]) {
                return true;
            }
            let (Some(numerator), Some(denominator)) = (
                rational.get("numerator").and_then(TermNode::as_str),
                rational.get("denominator").and_then(TermNode::as_str),
            ) else {
                return true;
            };
            let Some((negative_n, _)) = IntegerString::parts(numerator) else {
                return true;
            };
            let Some((negative_d, digits_d)) = IntegerString::parts(denominator) else {
                return true;
            };
            negative_n || negative_d || digits_d == "0"
        } else {
            // An interval of any other member set has no form, so its bounds
            // are judged against the integer pattern.
            if *bound == "upper" && value.is_null() {
                return false;
            }
            value
                .as_str()
                .and_then(IntegerString::parts)
                .is_none_or(|(negative, _)| negative)
        }
    })
}

/// Whether a timed interval's null upper endpoint is explicitly closed.
#[implements("FR-038-AC-120")]
pub(super) fn timed_null_upper_is_closed_node(operation: TermNode<'_>) -> bool {
    let Some(member) = operation.get("member") else {
        return false;
    };
    if OperationMemberKind::from_wire(
        member
            .get("kind")
            .and_then(TermNode::as_str)
            .unwrap_or_default(),
    ) != Some(OperationMemberKind::TemporalInterval)
    {
        return false;
    }
    let Some(interval) = member.get("interval") else {
        return false;
    };
    interval.exact_members(&["lower", "upper", "lower_end", "upper_end"])
        && interval.get("upper").is_some_and(TermNode::is_null)
        && interval.get("upper_end").and_then(TermNode::as_str) == Some("closed")
}

/// FR-038 "The timed interval form" stage 2, a graph check: a bound of a
/// timed-form interval that matches the rational pattern and is not in lowest
/// terms refuses `invalid_semantic_graph` at that bound, the first in ascending
/// structural `node_id` order and then member order. Semantic refusals retain
/// the node's body locus.
pub(super) fn validate_timed_bounds_reduced(
    nodes: &[CheckedSemanticNodeV2],
    index: &GraphIndex<'_>,
    body_table: &super::graph_storage::BodyTable<'_>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    for &position in index.values() {
        let Some(node) = nodes.get(position) else {
            continue;
        };
        let Some((body, _row)) = body_table.body(position) else {
            continue;
        };
        let Some(super::TermView::Application { operation, .. }) = body.view() else {
            continue;
        };
        let Some(interval) = interval_object_node(operation) else {
            continue;
        };
        if IntervalForm::of_node(interval) != Some(IntervalForm::Timed) {
            continue;
        }
        for bound in ["lower", "upper"] {
            let Some(bound_node) = interval.get(bound) else {
                continue;
            };
            let Some(rational) = Rational::read_node(bound_node, cx)? else {
                continue;
            };
            if !coprime(
                rational.numerator.digits(),
                rational.denominator.digits(),
                cx,
                super::stage_storage::Site::new(
                    super::PackageReadStage::Graph,
                    position,
                    "temporal",
                    super::stage_storage::Path::root()
                        .key("semantic_graph")
                        .key("nodes")
                        .index(position)
                        .key("body"),
                ),
            )? {
                let at = super::stage_storage::Path::root()
                    .key("semantic_graph")
                    .key("nodes")
                    .index(position)
                    .key("body")
                    .key("operation")
                    .key("member")
                    .key("interval")
                    .key(bound);
                return Err(super::stage_storage::refuse(
                    cx,
                    &super::stage_storage::Site::new(
                        super::PackageReadStage::Graph,
                        position,
                        "temporal",
                        at,
                    ),
                    super::stage_storage::Refusal::new(
                        CheckedPackageRefusalCode::InvalidSemanticGraph,
                        at,
                    )
                    .at_node(&node.node_id),
                ));
            }
        }
    }
    Ok(())
}

/// A `{kind: fairness, fairness_kind, granularity, target}`
/// member (FSpec FR-370). The two vocabulary members are decoded for their
/// closed words and carried no further: nothing here evaluates fairness.
struct FairnessMember {
    _fairness_kind: FairnessKind,
    _granularity: FairnessGranularity,
    target: super::CheckedFairnessTarget,
}

/// Member grammar over the retained document, before typed admission views exist.
#[implements("FR-322-AC-482")]
pub(super) fn member_is_well_formed_node(
    kind: OperationMemberKind,
    member: TermNode<'_>,
    ids: &super::typed_terms::CheckedOperationMemberIds,
) -> bool {
    if member
        .get("kind")
        .and_then(TermNode::as_str)
        .and_then(OperationMemberKind::from_wire)
        != Some(kind)
    {
        return false;
    }
    #[ix_trace_rs::string_edge]
    fn integer(value: Option<TermNode<'_>>) -> bool {
        value.and_then(TermNode::as_str).is_some_and(|text| {
            let digits = text.strip_prefix('-').unwrap_or(text);
            match digits.as_bytes() {
                [b'0'] => text == "0",
                [first, rest @ ..] => {
                    (b'1'..=b'9').contains(first) && rest.iter().all(u8::is_ascii_digit)
                }
                [] => false,
            }
        })
    }
    #[ix_trace_rs::string_edge]
    fn rational(value: TermNode<'_>) -> bool {
        value.exact_members(&["numerator", "denominator"])
            && integer(value.get("numerator"))
            && integer(value.get("denominator"))
            && value
                .get("numerator")
                .and_then(TermNode::as_str)
                .is_some_and(|text| !text.starts_with('-'))
            && value
                .get("denominator")
                .and_then(TermNode::as_str)
                .is_some_and(|text| text != "0" && !text.starts_with('-'))
    }
    match kind {
        OperationMemberKind::TemporalInterval => {
            if !member.exact_members(&["kind", "interval"]) {
                return false;
            }
            let Some(interval) = member.get("interval") else {
                return false;
            };
            if interval.is_null() {
                return true;
            }
            let upper = interval.get("upper");
            if interval.exact_members(&["lower", "upper"]) {
                return integer(interval.get("lower"))
                    && upper.is_some_and(|value| value.is_null() || integer(Some(value)));
            }
            interval.exact_members(&["lower", "upper", "lower_end", "upper_end"])
                && interval.get("lower").is_some_and(rational)
                && upper.is_some_and(|value| value.is_null() || rational(value))
                && ["lower_end", "upper_end"].iter().all(|field| {
                    interval
                        .get(field)
                        .and_then(TermNode::as_str)
                        .and_then(IntervalEnd::from_wire)
                        .is_some()
                })
        }
        OperationMemberKind::Fairness => {
            if !member.exact_members(&["kind", "fairness_kind", "granularity", "target"])
                || member
                    .get("fairness_kind")
                    .and_then(TermNode::as_str)
                    .and_then(FairnessKind::from_wire)
                    .is_none()
                || member
                    .get("granularity")
                    .and_then(TermNode::as_str)
                    .and_then(FairnessGranularity::from_wire)
                    .is_none()
            {
                return false;
            }
            let Some(target) = member.get("target") else {
                return false;
            };
            match target.get("kind").and_then(TermNode::as_str) {
                Some("operation" | "hybrid_transition") => {
                    target.exact_members(&["kind", "declaration", "name"])
                        && ids.target_declaration.is_some()
                        && target
                            .get("name")
                            .and_then(TermNode::as_str)
                            .is_some_and(is_identifier)
                }
                Some("protocol_root" | "attempt_node" | "compensation_template") => {
                    target.exact_members(&["kind", "node"]) && ids.target_node.is_some()
                }
                Some("parallel_branch") => {
                    target.exact_members(&["kind", "parallel", "branch"])
                        && ids.target_parallel.is_some()
                        && target
                            .get("branch")
                            .and_then(TermNode::as_str)
                            .is_some_and(is_identifier)
                }
                _ => false,
            }
        }
        // The optional `alias` label is shaped by the wire-validation stage
        // (FSpec FR-322 "Named type arguments", rule 1).
        OperationMemberKind::TypeArgument => {
            (member.exact_members(&["kind", "declaration"])
                || member.exact_members(&["kind", "declaration", "alias"]))
                && ids.declaration.is_some()
        }
        OperationMemberKind::Field => {
            member.get("name").and_then(TermNode::as_str).is_some() && ids.declaration.is_some()
        }
        OperationMemberKind::History => {
            member.exact_members(&["kind", "declaration", "name"])
                && ids.declaration.is_some()
                && member
                    .get("name")
                    .and_then(TermNode::as_str)
                    .is_some_and(is_identifier)
        }
        // FSpec FR-322 "Delivery shape": the member is exactly its kind and
        // the component name; whether the name is `message` or `index` and
        // what the operand is are the application's checks.
        OperationMemberKind::StepIdentityComponent => {
            member.exact_members(&["kind", "name"])
                && member.get("name").and_then(TermNode::as_str).is_some()
        }
        _ => true,
    }
}

/// The clause context shared by the temporal checks.
pub(super) struct TemporalContext<'a> {
    pub(super) catalog: &'a OperationCatalog,
    pub(super) lock: &'a CheckedPackageLockV2,
    pub(super) diagnostics: &'a [CheckedDiagnosticV2],
    pub(super) bindings: Option<&'a [TemporalBinding]>,
    pub(super) bindings_validated: bool,
    pub(super) claim_names: Option<&'a [super::ClaimNameRow]>,
}

/// The temporal step. See the module documentation for the order.
pub(super) fn validate_temporal(
    terms: &[Option<CheckedTerm>],
    nodes: &[CheckedSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
    owners: &ModelOwners<'_>,
    context: TemporalContext<'_>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let graph = StepGraph {
        nodes,
        kinds,
        index,
        owners,
        structural_keys: &[],
    };
    for &position in index.values() {
        if let Some(failure) = placement_defect(position, &graph, terms, cx)? {
            return Err(failure);
        }
    }
    validate_diagnostic_references(kinds, index, context.diagnostics, cx)?;
    cx.at_node(0, "temporal");
    let clock_units = aggregate_clock_units(context.bindings, cx)?;
    let mut stamps = Stamps::new(nodes.len(), cx)?;
    let mut scratch = ClauseScratch::build(&graph, terms, nodes.len(), cx)?;
    // FR-322 "Hyper clause source unit": each hyper clause's units resolve in
    // the unit its `claim_names` row states, after those rows pass (the
    // `claim_names` step ran earlier), and a body wrapper reads the clock of
    // the clause that references it.
    let mut wrapper_clocks: ScratchVec<(&CheckedNodeId, ClauseClock<'_>)> = cx.vec(0)?;
    for &position in index.values() {
        if graph.kinds.get(position)
            != Some(&CheckedNodeKind::Claim(super::ClaimForm::Hyperproperty))
        {
            continue;
        }
        let hyper = &graph.nodes[position].node_id;
        let Some(source) = context
            .claim_names
            .into_iter()
            .flatten()
            .find(|row| &row.declaration == hyper)
            .and_then(|row| row.source_unit.as_ref())
        else {
            continue;
        };
        validate_source_clock_unit(&context, position, hyper, &graph, terms, Some(source), cx)?;
        let unit = clock_units
            .binary_search_by(|(declaration, _)| (*declaration).cmp(hyper))
            .ok()
            .and_then(|at| clock_units[at].1.unit);
        let wrapper = match terms.get(position).and_then(Option::as_ref) {
            Some(CheckedTerm::Aggregate { members, .. }) => member_binding(members, "body")
                .and_then(typed_reference)
                .filter(|target| {
                    graph.node(target).is_some_and(|(_, kind)| {
                        kind == CheckedNodeKind::Temporal(TemporalForm::TemporalClause)
                    })
                }),
            _ => None,
        };
        if let Some(wrapper) = wrapper {
            cx.push(
                &mut wrapper_clocks,
                (
                    wrapper,
                    ClauseClock {
                        unit,
                        source: Some(source),
                        event_position: false,
                    },
                ),
            )?;
        }
    }
    for &position in index.values() {
        if graph.kinds.get(position)
            == Some(&CheckedNodeKind::Temporal(TemporalForm::TemporalClause))
        {
            let id = &graph.nodes[position].node_id;
            let mut clocks = wrapper_clocks
                .iter()
                .filter(|(wrapper, _)| *wrapper == id)
                .map(|(_, clock)| *clock)
                .peekable();
            let own_clock = clocks.peek().is_none().then(|| {
                clock_units
                    .binary_search_by(|(declaration, _)| (*declaration).cmp(id))
                    .ok()
                    .map(|at| clock_units[at].1)
                    .unwrap_or(ClauseClock {
                        unit: None,
                        source: None,
                        event_position: false,
                    })
            });
            for clock in clocks.chain(own_clock) {
                check_clause(
                    &context,
                    position,
                    &graph,
                    terms,
                    clock,
                    cx,
                    &mut scratch,
                    &mut stamps,
                )?;
            }
        }
    }
    // A formula node no clause reaches is no clause's to fit, but its
    // interval is an interval all the same.
    for &position in index.values() {
        if graph.kinds.get(position) == Some(&CheckedNodeKind::Temporal(TemporalForm::Formula))
            && !scratch.covered.get(position).copied().unwrap_or(false)
        {
            if let Some(interval) = interval_of(context.catalog, position, terms, cx)? {
                check_bounds(position, &interval, &graph, cx)?;
            }
        }
    }
    Ok(())
}

/// Only forbidden reference placement belongs to the temporal step; other
/// diagnostic validation remains at the diagnostics stage.
fn validate_diagnostic_references(
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
    diagnostics: &[CheckedDiagnosticV2],
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    for (entry_index, entry) in diagnostics.iter().enumerate() {
        for (detail_index, detail) in entry.details.iter().enumerate() {
            cx.at_row("diagnostic_details", entry_index);
            if references_refused_node(
                TermNode::of(detail),
                |target| {
                    index
                        .get(target)
                        .and_then(|&position| kinds.get(position))
                        .is_some_and(|kind| {
                            matches!(
                                kind,
                                CheckedNodeKind::Temporal(
                                    TemporalForm::Formula | TemporalForm::Fairness
                                ) | CheckedNodeKind::Expression(super::ExpressionForm::Case)
                            )
                        })
                },
                cx,
            )? {
                return Err(ValidationFailure::refused_because(
                    CheckedPackageRefusalCode::IllTyped,
                    member_pointer(&["diagnostics", "entries"])
                        .index(entry_index)
                        .key("details")
                        .index(detail_index),
                    CheckedPackageRefusalCause::OperatorIneligible,
                ));
            }
        }
    }
    Ok(())
}

/// `ill_typed`/`operator-ineligible` at the node.
fn ineligible(
    graph: &StepGraph<'_, '_>,
    position: usize,
    cx: &mut ReadContext,
) -> ValidationFailure {
    temporal_fault(
        cx,
        position,
        CheckedPackageRefusalCode::IllTyped,
        CheckedPackageRefusalCause::OperatorIneligible,
        super::stage_storage::Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(position),
        &graph.nodes[position].node_id,
    )
}

/// What a `reference` at one place of a node's body may name.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Slot {
    /// Neither a formula nor a fairness node.
    Other,
    /// A `temporal`/`formula` node: a clause's formula argument or an operand
    /// of a `temporal_formula` application.
    Formula,
    /// The members of a clause's fairness argument.
    FairnessList,
    /// A `temporal`/`fairness` node: a member of a clause's fairness argument.
    Fairness,
    /// The `quantifiers` binding of a `claim`/`hyperproperty` body.
    HyperQuantifiers,
    /// The Tuple a `quantifiers` binding holds.
    QuantifierTuple,
    /// One quantifier Group of that Tuple.
    QuantifierGroup,
    /// A direct member of a quantifier Group: where a fairness reference
    /// stands (FSpec FR-370-AC-21).
    GroupMember,
    /// The `form` binding of a `claim`/`probabilistic_claim` body.
    ClaimForm,
    /// The aggregate a claim's `form` holds.
    ClaimFormBody,
    /// The `event` binding of a claim's `form`.
    ClaimEvent,
    /// The aggregate a claim's `event` holds.
    ClaimEventBody,
    /// The `formula` binding of a claim's `event`, whose reference is a formula.
    ClaimFormula,
}

/// Whether `term` is the binding `name`.
fn binding_named(term: &CheckedTerm, name: &str) -> bool {
    matches!(term, CheckedTerm::Binding { name: held, .. }
        if held.kind() == super::typed_terms::CheckedBindingNameKind::Other(name))
}

/// The slot of argument `index` of the application at the root of a node of
/// this kind.
fn argument_slot(kind: CheckedNodeKind, index: usize) -> Slot {
    match (kind, index) {
        (CheckedNodeKind::Temporal(TemporalForm::TemporalClause), 4) => Slot::FairnessList,
        (CheckedNodeKind::Temporal(TemporalForm::TemporalClause), 5)
        | (CheckedNodeKind::Temporal(TemporalForm::Formula), _) => Slot::Formula,
        _ => Slot::Other,
    }
}

/// The placement defect of one node: its body root against its form, and any
/// `reference` to a formula or fairness node from a place that may not name one.
/// An application nested in the body was refused ahead of every identity check.
fn placement_defect<'a>(
    position: usize,
    graph: &StepGraph<'a, '_>,
    terms: &'a [Option<CheckedTerm>],
    cx: &mut ReadContext,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let Some(kind) = graph.kinds.get(position).copied() else {
        return Ok(None);
    };
    let root = terms.get(position).and_then(Option::as_ref);
    let root_class = match root {
        Some(CheckedTerm::Application { operator, .. }) => Some(*operator),
        _ => None,
    };
    let required = PLACED
        .iter()
        .find(|(_, form)| *form == kind)
        .map(|(class, _)| *class);
    match (required, root_class) {
        (Some(required), Some(root)) if root == required => {}
        (Some(_), _) => return Ok(Some(ineligible(graph, position, cx))),
        (None, Some(root)) if is_placed_class(root) => {
            return Ok(Some(ineligible(graph, position, cx)));
        }
        (None, _) => {}
    }
    // The closed plan step owns its formula references, including malformed
    // binding placement, so its binding-specific refusal keeps precedence.
    if kind == CheckedNodeKind::Temporal(TemporalForm::MonitorPlan) {
        return Ok(None);
    }
    let Some(root) = root else {
        return Ok(None);
    };
    cx.at_node(
        position,
        super::graph_storage::node_form(&graph.nodes[position].node_tag),
    );
    Ok(
        match cx.walk(&mut Placement { graph, kind }, (root, true, Slot::Other))? {
            ControlFlow::Continue(()) => None,
            ControlFlow::Break(()) => Some(ineligible(graph, position, cx)),
        },
    )
}

/// The walk of [`placement_defect`] over a node's body: each term with whether
/// it is the body root and the slot it stands in.
struct Placement<'g, 'a, 'm> {
    graph: &'g StepGraph<'a, 'm>,
    kind: CheckedNodeKind,
}

impl<'a> Walk for Placement<'_, 'a, '_> {
    type Node = (&'a CheckedTerm, bool, Slot);
    type Frame = ();
    type Stop = ();

    fn enter(
        &mut self,
        (term, is_root, slot): (&'a CheckedTerm, bool, Slot),
        children: &mut Children<'_, (&'a CheckedTerm, bool, Slot)>,
    ) -> ControlFlow<()> {
        match term {
            // Only the body root is an application: a nested one is refused
            // `malformed_wire` ahead of this step (`flat_wire`).
            CheckedTerm::Application { arguments, .. } => {
                children.extend(arguments.iter().enumerate().map(|(at, argument)| {
                    let slot = if is_root {
                        argument_slot(self.kind, at)
                    } else {
                        Slot::Other
                    };
                    (argument, false, slot)
                }));
            }
            CheckedTerm::Aggregate { members, .. } => {
                let hyper_root =
                    is_root && self.kind == CheckedNodeKind::Claim(super::ClaimForm::Hyperproperty);
                let claim_root = is_root
                    && self.kind == CheckedNodeKind::Claim(super::ClaimForm::ProbabilisticClaim);
                children.extend(members.iter().enumerate().map(|(at, member_term)| {
                    let member = match slot {
                        Slot::FairnessList => Slot::Fairness,
                        Slot::QuantifierTuple => Slot::QuantifierGroup,
                        Slot::QuantifierGroup => Slot::GroupMember,
                        _ if hyper_root && at == 3 => Slot::HyperQuantifiers,
                        _ if claim_root && binding_named(member_term, "form") => Slot::ClaimForm,
                        Slot::ClaimFormBody if binding_named(member_term, "event") => {
                            Slot::ClaimEvent
                        }
                        Slot::ClaimEventBody if binding_named(member_term, "formula") => {
                            Slot::ClaimFormula
                        }
                        _ => Slot::Other,
                    };
                    (member_term, false, member)
                }));
            }
            CheckedTerm::Binding { name, value, .. } => {
                let value_slot = if slot == Slot::HyperQuantifiers
                    && name.kind()
                        == super::typed_terms::CheckedBindingNameKind::Other("quantifiers")
                {
                    Slot::QuantifierTuple
                } else {
                    match slot {
                        Slot::ClaimForm => Slot::ClaimFormBody,
                        Slot::ClaimEvent => Slot::ClaimEventBody,
                        Slot::ClaimFormula => Slot::Formula,
                        _ => Slot::Other,
                    }
                };
                children.extend(std::iter::once((value.as_ref(), false, value_slot)));
            }
            CheckedTerm::Reference { target } => {
                let target = self.graph.node(target);
                let misplaced = match target {
                    Some((_, CheckedNodeKind::Temporal(TemporalForm::Formula))) => {
                        slot != Slot::Formula
                    }
                    Some((_, CheckedNodeKind::Temporal(TemporalForm::Fairness))) => {
                        !matches!(slot, Slot::Fairness | Slot::GroupMember)
                    }
                    _ => false,
                };
                if misplaced {
                    return ControlFlow::Break(());
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }

    fn exit(&mut self, (): ()) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }
}

/// The retained typed operation of an application body.
fn operation_of(
    term: Option<&CheckedTerm>,
) -> Option<&super::typed_terms::CheckedApplicationOperationRecord> {
    let CheckedTerm::Application { operation, .. } = term? else {
        return None;
    };
    Some(operation.record())
}

fn read_interval_member_node(
    member: TermNode<'_>,
    cx: &mut ReadContext,
) -> Result<Option<Interval>, ValidationFailure> {
    macro_rules! need {
        ($value:expr) => {
            match $value {
                Some(value) => value,
                None => return Ok(None),
            }
        };
    }
    fn integer(
        value: TermNode<'_>,
        cx: &mut ReadContext,
    ) -> Result<Option<IntegerString>, ValidationFailure> {
        let Some(text) = value.as_str() else {
            return Ok(None);
        };
        IntegerString::parse_charged(text, cx)
    }
    fn rational(
        value: TermNode<'_>,
        cx: &mut ReadContext,
    ) -> Result<Option<Rational>, ValidationFailure> {
        let numerator = need!(integer(need!(value.get("numerator")), cx)?);
        let denominator = need!(integer(need!(value.get("denominator")), cx)?);
        Ok(Some(Rational {
            numerator,
            denominator,
        }))
    }
    if !member_is_well_formed_node(
        OperationMemberKind::TemporalInterval,
        member,
        &Default::default(),
    ) {
        return Ok(None);
    }
    let interval = need!(member.get("interval"));
    if interval.is_null() {
        return Ok(Some(Interval::Unbounded));
    }
    let lower = need!(interval.get("lower"));
    let upper = need!(interval.get("upper"));
    if interval.exact_members(&["lower", "upper"]) {
        let lower = need!(integer(lower, cx)?);
        return Ok(Some(if upper.is_null() {
            Interval::LowerBounded
        } else {
            Interval::Closed {
                lower,
                upper: need!(integer(upper, cx)?),
            }
        }));
    }
    Ok(Some(Interval::Timed {
        lower: need!(rational(lower, cx)?),
        upper: if upper.is_null() {
            None
        } else {
            Some(need!(rational(upper, cx)?))
        },
        lower_end: need!(interval
            .get("lower_end")
            .and_then(TermNode::as_str)
            .and_then(IntervalEnd::from_wire)),
        upper_end: need!(interval
            .get("upper_end")
            .and_then(TermNode::as_str)
            .and_then(IntervalEnd::from_wire)),
    }))
}

/// The interval of a catalogued interval operator, read from its retained member.
fn interval_of(
    catalog: &OperationCatalog,
    position: usize,
    terms: &[Option<CheckedTerm>],
    cx: &mut ReadContext,
) -> Result<Option<Interval>, ValidationFailure> {
    let Some(operation) = operation_of(terms.get(position).and_then(Option::as_ref)) else {
        return Ok(None);
    };
    let Some(entry) = operation
        .identity
        .as_deref()
        .and_then(|identity| catalog.entry(identity))
    else {
        return Ok(None);
    };
    if entry.operator != ApplicationOperator::TemporalFormula
        || entry.member != Some(OperationMemberKind::TemporalInterval)
    {
        return Ok(None);
    }
    let Some(member) = operation.member.as_ref().map(TermNode::of) else {
        return Ok(None);
    };
    read_interval_member_node(member, cx)
}

/// `invalid_package`/`invalid-value` at the application when a closed integer
/// interval has `lower > upper`, or a timed one has `lower > upper` or an open
/// end with `lower = upper` (merged FSpec FR-370). The timed bounds compare
/// exactly by cross-multiplication, with semantic refusals reported at the body.
fn check_bounds(
    position: usize,
    interval: &Interval,
    graph: &StepGraph<'_, '_>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let at_body = super::stage_storage::Path::root()
        .key("semantic_graph")
        .key("nodes")
        .index(position)
        .key("body");
    let defective = match interval {
        Interval::Unbounded | Interval::LowerBounded => false,
        Interval::Closed { lower, upper } => lower > upper,
        Interval::Timed {
            lower,
            upper,
            lower_end,
            upper_end,
        } => match upper {
            Some(upper) => match lower.compare(
                upper,
                cx,
                super::stage_storage::Site::new(
                    super::PackageReadStage::Graph,
                    position,
                    "temporal",
                    super::stage_storage::Path::root()
                        .key("semantic_graph")
                        .key("nodes")
                        .index(position)
                        .key("body"),
                ),
            )? {
                Ordering::Greater => true,
                Ordering::Equal => {
                    *lower_end == IntervalEnd::Open || *upper_end == IntervalEnd::Open
                }
                Ordering::Less => false,
            },
            None => *upper_end != IntervalEnd::Open,
        },
    };
    if defective {
        Err(super::stage_storage::refuse(
            cx,
            &super::stage_storage::Site::new(
                super::PackageReadStage::Graph,
                position,
                "temporal",
                at_body,
            ),
            super::stage_storage::Refusal::new(CheckedPackageRefusalCode::InvalidPackage, at_body)
                .because(CheckedPackageRefusalCause::InvalidValue)
                .at_node(&graph.nodes[position].node_id),
        ))
    } else {
        Ok(())
    }
}

/// Whether the package's own lock selects `definition` under a role other than
/// `temporal_profile`: in `profile_selections`, or as the edition.
fn selected_under_another_role(
    lock: &CheckedPackageLockV2,
    definition: &CheckedArtifactRef,
) -> bool {
    lock.edition.definition == *definition
        || lock.profile_selections.iter().any(|selection| {
            selection.role != CheckedSelectionRole::TemporalProfile
                && selection.definition == *definition
        })
}

/// An owned temporal fault, reserved at its original holder before materialization.
fn temporal_fault(
    cx: &mut ReadContext,
    position: usize,
    code: CheckedPackageRefusalCode,
    cause: CheckedPackageRefusalCause,
    at: super::stage_storage::Path<'_>,
    locus: &CheckedNodeId,
) -> ValidationFailure {
    super::stage_storage::refuse(
        cx,
        &super::stage_storage::Site::new(super::PackageReadStage::Graph, position, "temporal", at),
        super::stage_storage::Refusal::new(code, at)
            .because(cause)
            .at_node(locus),
    )
}

/// The value of the aggregate binding `wanted` among `members`.
fn member_binding<'a>(members: &'a [CheckedTerm], wanted: &str) -> Option<&'a CheckedTerm> {
    members.iter().find_map(|member| match member {
        CheckedTerm::Binding { name, value, .. } if AsRef::<str>::as_ref(name) == wanted => {
            Some(value.as_ref())
        }
        _ => None,
    })
}

/// What the `over` check of a body wrapper (FSpec FR-402 "Body wrapper") reads,
/// built once per read: which nodes are body wrappers, and which nodes are
/// already known to reach no slot parameter, so the walks of all clauses share
/// one visit of each node and edge.
struct ClauseScratch {
    /// The formula nodes some clause has reached.
    covered: ScratchVec<bool>,
    wrapper: Vec<bool>,
    clean: Vec<bool>,
}

impl ClauseScratch {
    fn build(
        graph: &StepGraph<'_, '_>,
        terms: &[Option<CheckedTerm>],
        nodes: usize,
        cx: &mut ReadContext,
    ) -> Result<Self, ValidationFailure> {
        let mut wrapper = cx.filled(graph.nodes.len(), false)?;
        let clean = cx.filled(graph.nodes.len(), false)?;
        for (position, _) in graph.each(CheckedNodeKind::Claim(super::ClaimForm::Hyperproperty)) {
            if let Some(CheckedTerm::Aggregate { members, .. }) =
                terms.get(position).and_then(Option::as_ref)
            {
                if let Some(at) = member_binding(members, "body")
                    .and_then(typed_reference)
                    .and_then(|body| graph.index.get(body).copied())
                {
                    wrapper[at] = true;
                }
            }
        }
        Ok(Self {
            covered: cx.filled(nodes, false)?,
            wrapper: cx.retained(wrapper),
            clean: cx.retained(clean),
        })
    }
}

/// Whether `name` is in the reserved slot form, a `value`/`parameter` name
/// FSpec FR-402 "Reserved slot names" (FR-402-AC-12) reserves for a
/// `behaviours` clause's per-trace state and step labels.
///
/// The form is a tag, then `_s` and one field for each of the tag's fields:
/// `slot` takes 2 (`slot_s<p>_s<t>`), `op` and `rcv` take 1 (`op_s<t>`,
/// `rcv_s<t>`) and `arg` takes 4 (`arg_s<t>_s<T>_s<n>_s<p>`). A field is one
/// or more units: an ASCII letter or digit, `__`, or `_x` and two uppercase
/// hexadecimal digits, the bytes the units decode to forming valid UTF-8.
///
/// This decides the decoder's accepted set, which is wider than the names the
/// encoder writes: a non-canonical escape such as `op_s_x41` (the field `A`)
/// is reserved too. `slot_sv_sa`, `op_sa`, `arg_sa_sVault_sstep_si` and
/// `op_s_x41` are in the form; `slot_sv`, `op_sa_sb`, `op_sa_x4a` and
/// `slotted` are not.
///
/// A source identifier in this form collides with a producer-written slot
/// parameter, so a checker refuses one by this rule, the reader's own.
#[ix_trace_rs::string_edge]
pub fn is_slot_parameter_name(name: &str) -> bool {
    let Some((tag, rest)) = name.split_once('_') else {
        return false;
    };
    let fields = match tag {
        "slot" => 2,
        "op" | "rcv" => 1,
        "arg" => 4,
        _ => return false,
    };
    // `rest` begins after the first `_`, which must start `_s`.
    let Some(mut rest) = rest.strip_prefix('s') else {
        return false;
    };
    let mut count = 0;
    loop {
        // One field: bytes up to the next `_s` or the end.
        let mut bytes = Vec::new();
        let mut chars = rest.char_indices();
        let mut end = rest.len();
        let mut next_field = false;
        while let Some((at, ch)) = chars.next() {
            if ch.is_ascii_alphanumeric() {
                bytes.push(ch as u8);
            } else if ch == '_' {
                let tail = &rest[at + 1..];
                if tail.starts_with('_') {
                    bytes.push(b'_');
                    chars.next();
                } else if let Some(hex) = tail
                    .strip_prefix('x')
                    .and_then(|hex| hex.get(..2))
                    .filter(|hex| {
                        hex.bytes()
                            .all(|byte| byte.is_ascii_digit() || (b'A'..=b'F').contains(&byte))
                    })
                {
                    bytes.push(u8::from_str_radix(hex, 16).unwrap_or(0));
                    chars.next();
                    chars.next();
                    chars.next();
                } else if tail.starts_with('s') {
                    end = at;
                    next_field = true;
                    break;
                } else {
                    return false;
                }
            } else {
                return false;
            }
        }
        // A field is a source name, never empty.
        if bytes.is_empty() || std::str::from_utf8(&bytes).is_err() {
            return false;
        }
        count += 1;
        if !next_field {
            return count == fields;
        }
        rest = &rest[end + 2..];
    }
}

/// The `name` and `level` of a `value`/`parameter` node whose name is in the
/// reserved slot form with tag `slot` (FSpec FR-402 "Wrapper slot scope"); the
/// level is `None` when the node's `level` binding is not a non-negative
/// integer.
#[ix_trace_rs::string_edge]
fn slot_parameter_of<'a>(
    kind: Option<&CheckedNodeKind>,
    term: Option<&'a CheckedTerm>,
) -> Option<(&'a str, Option<usize>)> {
    if kind != Some(&CheckedNodeKind::Value(ValueForm::Parameter)) {
        return None;
    }
    let Some(CheckedTerm::Aggregate { members, .. }) = term else {
        return None;
    };
    let name = member_binding(members, "name")
        .and_then(|name| aggregate_literal(name, LiteralKind::Text))?;
    if !name.starts_with("slot_") || !is_slot_parameter_name(name) {
        return None;
    }
    let level = member_binding(members, "level")
        .and_then(|level| aggregate_literal(level, LiteralKind::Integer))
        .and_then(|text| text.parse().ok());
    Some((name, level))
}

/// The slot-form name of a `value`/`parameter` node, if it has one.
pub(super) fn slot_name<'a>(
    kind: Option<&CheckedNodeKind>,
    term: Option<&'a Option<CheckedTerm>>,
) -> Option<&'a str> {
    slot_parameter_of(kind, term.and_then(Option::as_ref)).map(|(name, _)| name)
}

/// The slot scope of the body wrapper whose formula argument is at `formula`
/// (FSpec FR-402 "Wrapper slot scope"): the positions of the slot parameter
/// nodes the formula reaches through `dependencies`, in ascending byte order
/// of `name`, then level, then node id. Two nodes of one name are both listed
/// here; step 3.5 of the reader refuses the second.
#[ix_trace_rs::string_edge]
pub(super) fn wrapper_slot_scope<B>(
    formula: usize,
    nodes: &[super::CheckedSemanticNodeV2<B>],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
    terms: &[Option<CheckedTerm>],
    stamps: &mut Stamps,
    cx: &mut ReadContext,
) -> Result<Vec<usize>, ValidationFailure> {
    stamps.next();
    let mut pending = cx.vec(1)?;
    let mut slots: ScratchVec<(&str, Option<usize>, usize)> = cx.vec(1)?;
    stamps.insert(formula);
    cx.push(&mut pending, formula)?;
    while let Some(position) = pending.pop() {
        if let Some((name, level)) = slot_parameter_of(
            kinds.get(position),
            terms.get(position).and_then(Option::as_ref),
        ) {
            cx.push(&mut slots, (name, level, position))?;
        }
        let Some(node) = nodes.get(position) else {
            continue;
        };
        cx.room(&mut pending, node.dependencies.len())?;
        for dependency in &node.dependencies {
            if let Some(&next) = index.get(dependency) {
                if stamps.insert(next) {
                    pending.push(next);
                }
            }
        }
    }
    slots.sort_unstable_by(|left, right| {
        left.0
            .cmp(right.0)
            .then(left.1.cmp(&right.1))
            .then_with(|| nodes[left.2].node_id.cmp(&nodes[right.2].node_id))
    });
    let mut scope = cx.vec(slots.len())?;
    for (_, _, position) in slots {
        scope.push(position);
    }
    Ok(cx.retained(scope))
}

/// Whether the formula `reference` reaches, through `dependencies`, a slot
/// parameter. Every node and edge is visited once across all calls: a node
/// reached without finding one is recorded as clean, and a find ends the read.
fn formula_reads_slot_parameter(
    reference: Option<&CheckedTerm>,
    graph: &StepGraph<'_, '_>,
    terms: &[Option<CheckedTerm>],
    state: &mut ClauseScratch,
    cx: &mut ReadContext,
) -> Result<bool, ValidationFailure> {
    let Some(start) = reference
        .and_then(typed_reference)
        .and_then(|target| graph.index.get(target).copied())
    else {
        return Ok(false);
    };
    if state.clean[start] {
        return Ok(false);
    }
    state.clean[start] = true;
    let mut pending = cx.vec(1)?;
    cx.push(&mut pending, start)?;
    while let Some(position) = pending.pop() {
        if graph.kinds.get(position) == Some(&CheckedNodeKind::Value(ValueForm::Parameter)) {
            let named = match terms.get(position).and_then(Option::as_ref) {
                Some(CheckedTerm::Aggregate { members, .. }) => member_binding(members, "name")
                    .and_then(|name| aggregate_literal(name, LiteralKind::Text)),
                _ => None,
            };
            if named.is_some_and(is_slot_parameter_name) {
                return Ok(true);
            }
        }
        let dependencies = &graph.nodes[position].dependencies;
        cx.room(&mut pending, dependencies.len())?;
        for dependency in dependencies {
            if let Some(&next) = graph.index.get(dependency) {
                if !state.clean[next] {
                    state.clean[next] = true;
                    pending.push(next);
                }
            }
        }
    }
    Ok(false)
}

/// One clause's checks, in order: profile identity, `over`, fairness
/// resolution, profile fit, interval bounds, aggregate arguments. A part of the clause the
/// operation step refuses (an unreadable `operation`, a missing law, a
/// missing argument) is skipped here.
#[implements("FR-038-AC-104")]
#[ix_trace_rs::string_edge]
fn check_clause(
    context: &TemporalContext<'_>,
    position: usize,
    graph: &StepGraph<'_, '_>,
    terms: &[Option<CheckedTerm>],
    clock: ClauseClock<'_>,
    cx: &mut ReadContext,
    scratch: &mut ClauseScratch,
    stamps: &mut Stamps,
) -> Result<(), ValidationFailure> {
    let catalog = context.catalog;
    let lock = context.lock;
    let node = &graph.nodes[position];
    cx.at_node(position, super::graph_storage::node_form(&node.node_tag));
    let Some(operation) = operation_of(terms.get(position).and_then(Option::as_ref)) else {
        return Ok(());
    };
    if catalog
        .entry(operation.identity.as_deref().unwrap_or_default())
        .map(|entry| entry.operator)
        != Some(ApplicationOperator::Temporal)
    {
        return Ok(());
    }
    let at_node = super::stage_storage::Path::root()
        .key("semantic_graph")
        .key("nodes")
        .index(position);
    let at_body = at_node.key("body");
    let arguments: &[CheckedTerm] = match terms.get(position).and_then(Option::as_ref) {
        Some(CheckedTerm::Application { arguments, .. }) => arguments,
        _ => &[],
    };
    let hybrid_claim = arguments
        .first()
        .and_then(typed_reference)
        .is_some_and(|over| {
            graph.node(over).is_some_and(|(parameter, kind)| {
                kind == CheckedNodeKind::Value(ValueForm::Parameter)
                    && graph
                        .node(&parameter.semantic_type)
                        .is_some_and(|(_, kind)| kind == CheckedNodeKind::Hybrid(HybridForm::Model))
            })
        });

    // The profile identity, first: it decides the interval fit. Only a clause
    // whose `laws` is exactly one `temporal_profile` law has a profile to
    // check; any other law list is the operation step's defect (FR-038-AC-108).
    let mut profile = None;
    let sole_profile_law = match operation.laws.as_slice() {
        [law] if law.role_class() == Some(LawRole::TemporalProfile) => Some(law),
        _ => None,
    };
    if let Some(law) = sole_profile_law {
        match TemporalProfile::from_wire(&law.definition.identity) {
            Some(known) => profile = Some(known),
            None => {
                let cause = if selected_under_another_role(lock, &law.definition) {
                    CheckedPackageRefusalCause::WrongSelectionRole
                } else {
                    CheckedPackageRefusalCause::UnsupportedSelection
                };
                return Err(temporal_fault(
                    cx,
                    position,
                    CheckedPackageRefusalCode::UnknownProfile,
                    cause,
                    at_body
                        .key("operation")
                        .key("laws")
                        .index(0)
                        .key("definition"),
                    &node.node_id,
                ));
            }
        }
    }

    // `over`: a declared `value`/`parameter` dependency, as a frame entry's
    // reference is (FR-040), refused with the path on the argument and, as a
    // frame entry's refusal is, the target's key as locus; a target that is no
    // node has none, so the clause's key stands.
    if let Some(over) = arguments.first().and_then(typed_reference) {
        let refusal = match graph.node(over) {
            None => Some((ModelRefusal::missing_name(), &node.node_id)),
            Some(_) if !node.dependencies.contains(over) => {
                Some((ModelRefusal::missing_name(), over))
            }
            // FR-370 "Temporal clause" step `over`: a declared `model`/`model_root`
            // dependency is the target of a body wrapper (FR-402 "Body wrapper")
            // whose formula reads no slot parameter, and of no other clause.
            Some((_, CheckedNodeKind::Model(ModelForm::ModelRoot))) => {
                if scratch.wrapper[position]
                    && !formula_reads_slot_parameter(arguments.get(5), graph, terms, scratch, cx)?
                {
                    None
                } else {
                    Some((ModelRefusal::malformed(), over))
                }
            }
            Some((_, kind)) if kind != CheckedNodeKind::Value(ValueForm::Parameter) => {
                Some((ModelRefusal::malformed(), over))
            }
            Some(_) => None,
        };
        if let Some((refusal, locus)) = refusal {
            return Err(temporal_fault(
                cx,
                position,
                refusal.code,
                refusal.cause,
                at_body.key("arguments").index(0),
                locus,
            ));
        }
    }

    // Each fairness member resolves on its declaring node.
    let fairness: &[CheckedTerm] = arguments
        .get(4)
        .and_then(|term| match term {
            CheckedTerm::Aggregate { members, .. } => Some(members.as_slice()),
            _ => None,
        })
        .unwrap_or(&[]);
    for reference in fairness {
        let Some((fair, member)) = fairness_member(reference, graph, terms, cx)? else {
            continue;
        };
        let super::CheckedFairnessTarget::Operation { declaration, name } = &member.target else {
            if !matches!(
                member.target,
                super::CheckedFairnessTarget::HybridTransition { .. }
            ) {
                super::protocol_body::validate_temporal_fairness(
                    position,
                    fair,
                    &member.target,
                    graph,
                    terms,
                    lock,
                    cx,
                )?;
            }
            if !hybrid_claim
                && matches!(
                    member.target,
                    super::CheckedFairnessTarget::HybridTransition { .. }
                )
            {
                return Err(temporal_fault(
                    cx,
                    fair,
                    CheckedPackageRefusalCode::InvalidModelBinding,
                    CheckedPackageRefusalCause::MalformedDeclaration,
                    super::stage_storage::Path::root()
                        .key("semantic_graph")
                        .key("nodes")
                        .index(fair)
                        .key("body")
                        .key("operation")
                        .key("member")
                        .key("target")
                        .key("declaration"),
                    &graph.nodes[fair].node_id,
                ));
            }
            continue;
        };
        if let Err(failure) = resolve_fairness(declaration, name, graph, cx)? {
            return Err(temporal_fault(
                cx,
                fair,
                failure.refusal.code,
                failure.refusal.cause,
                super::stage_storage::Path::root()
                    .key("semantic_graph")
                    .key("nodes")
                    .index(fair)
                    .key("body")
                    .key("operation")
                    .key("member")
                    .key("target")
                    .key(failure.member),
                if failure.locus_is_target {
                    declaration
                } else {
                    &graph.nodes[fair].node_id
                },
            ));
        }
    }

    // Profile fit of every interval, then of the fairness argument, then the
    // bounds of every interval.
    let FormulaReach { intervals, reached } = formula_intervals(
        catalog,
        arguments.get(5),
        graph,
        terms,
        cx,
        super::stage_storage::Site::new(
            super::PackageReadStage::Graph,
            position,
            "temporal",
            at_node,
        ),
        &mut scratch.covered,
        stamps,
    )?;
    if let Some(profile) = profile {
        let fit = profile.interval_fit();
        for (formula, interval) in &intervals {
            if !interval_fits(fit, interval)
                && !(matches!(interval, Interval::Unbounded)
                    && profile == TemporalProfile::EventPositionFalseExtension
                    && context.bindings_validated
                    && clock.event_position
                    && observed_position_root(arguments, graph, terms) == Some(*formula))
            {
                return Err(temporal_fault(
                    cx,
                    *formula,
                    CheckedPackageRefusalCode::InvalidPackage,
                    CheckedPackageRefusalCause::OperationMemberMismatch,
                    super::stage_storage::Path::root()
                        .key("semantic_graph")
                        .key("nodes")
                        .index(*formula)
                        .key("body"),
                    &graph.nodes[*formula].node_id,
                ));
            }
        }
        if !fairness.is_empty() && !profile.admits_fairness() {
            return Err(temporal_fault(
                cx,
                position,
                CheckedPackageRefusalCode::InvalidPackage,
                CheckedPackageRefusalCause::OperationMemberMismatch,
                at_body,
                &node.node_id,
            ));
        }
    }
    for (formula, interval) in &intervals {
        check_bounds(*formula, interval, graph, cx)?;
    }
    let mut aggregates = reached;
    aggregates.retain(|&formula| {
        operation_of(terms.get(formula).and_then(Option::as_ref)).is_some_and(|operation| {
            operation.identity.as_deref() == Some("filament.op.temporal.aggregate")
        })
    });
    // Equal ids keep position order, as the stable sort did.
    aggregates.sort_unstable_by(|&left, &right| {
        graph.nodes[left]
            .node_id
            .cmp(&graph.nodes[right].node_id)
            .then(left.cmp(&right))
    });
    if profile == Some(TemporalProfile::TimestampedEventFiniteWindow)
        && aggregates
            .iter()
            .any(|&formula| aggregate_declares_duration_window(formula, terms))
    {
        validate_source_clock_unit(context, position, &node.node_id, graph, terms, None, cx)?;
    }
    let source_owner = clock.source.filter(|_| !aggregates.is_empty()).map(|unit| {
        super::CheckedNodeOwner::Source {
            authority: unit.authority.clone(),
            identity: unit.identity.clone(),
        }
    });
    for formula in aggregates {
        check_aggregate(
            formula,
            profile,
            clock.unit,
            source_owner.as_ref(),
            graph,
            terms,
            cx,
        )?;
    }
    Ok(())
}

/// The contextual exception applies to the clause's own root formula only.
#[implements("FR-038-AC-104")]
#[ix_trace_rs::string_edge]
fn observed_position_root(
    arguments: &[CheckedTerm],
    graph: &StepGraph<'_, '_>,
    terms: &[Option<CheckedTerm>],
) -> Option<usize> {
    let [over, _, CheckedTerm::Aggregate {
        members: activation,
        ..
    }, CheckedTerm::Aggregate {
        members: captures, ..
    }, _, root] = arguments
    else {
        return None;
    };
    let [CheckedTerm::Binding {
        name,
        value,
        binder: None,
    }] = activation.as_slice()
    else {
        return None;
    };
    if !captures.is_empty()
        || name.as_ref() != "kind"
        || !matches!(value.as_ref(), CheckedTerm::Literal { value_kind: LiteralKind::Text, value, .. }
            if value.as_str() == Some("origin"))
    {
        return None;
    }
    let (parameter, CheckedNodeKind::Value(ValueForm::Parameter)) =
        graph.node(typed_reference(over)?)?
    else {
        return None;
    };
    let (_, CheckedNodeKind::CompositeType(CompositeTypeForm::Record)) =
        graph.node(&parameter.semantic_type)?
    else {
        return None;
    };
    let position = *graph.index.get(typed_reference(root)?)?;
    let Some(CheckedTerm::Application {
        operator: ApplicationOperator::TemporalFormula,
        operation,
        arguments,
        ..
    }) = terms.get(position).and_then(Option::as_ref)
    else {
        return None;
    };
    let [operand] = arguments.as_slice() else {
        return None;
    };
    if operation.record().identity.as_deref() != Some("filament.op.temporal.always") {
        return None;
    }
    let holds = *graph.index.get(typed_reference(operand)?)?;
    if graph.kinds.get(holds) != Some(&CheckedNodeKind::Temporal(TemporalForm::Formula)) {
        return None;
    }
    match terms.get(holds).and_then(Option::as_ref) {
        Some(CheckedTerm::Application {
            operator: ApplicationOperator::TemporalFormula,
            operation,
            arguments,
            ..
        }) if operation.record().identity.as_deref() == Some("filament.op.temporal.holds")
            && operation.record().member.is_none()
            && arguments.len() == 1 =>
        {
            Some(position)
        }
        _ => None,
    }
}

#[implements("FR-038-AC-104", "FR-038-AC-119", "FR-038-AC-122")]
fn interval_fits(fit: IntervalFit, interval: &Interval) -> bool {
    match (fit, interval) {
        (
            IntervalFit::IntegerForms,
            Interval::Unbounded | Interval::LowerBounded | Interval::Closed { .. },
        )
        | (IntervalFit::NullOrTimed, Interval::Unbounded | Interval::Timed { .. })
        | (IntervalFit::ClosedOnly, Interval::Closed { .. }) => true,
        (IntervalFit::IntegerForms, Interval::Timed { .. })
        | (IntervalFit::NullOrTimed, Interval::LowerBounded | Interval::Closed { .. })
        | (
            IntervalFit::ClosedOnly,
            Interval::Unbounded | Interval::LowerBounded | Interval::Timed { .. },
        ) => false,
    }
}

/// Where each aggregate member is held: one slot per name of the closed set,
/// so the table needs no heap.
#[derive(Default)]
struct Held([Option<usize>; AGGREGATE_NAMES.len()]);

impl Held {
    fn slot(name: &str) -> Option<usize> {
        AGGREGATE_NAMES.iter().position(|known| *known == name)
    }

    fn contains_key(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    fn get(&self, name: &str) -> Option<&usize> {
        self.0.get(Self::slot(name)?)?.as_ref()
    }

    fn insert(&mut self, name: &str, at: usize) {
        if let Some(slot) = Self::slot(name).and_then(|slot| self.0.get_mut(slot)) {
            *slot = Some(at);
        }
    }
}

impl std::ops::Index<&str> for Held {
    type Output = usize;

    fn index(&self, name: &str) -> &usize {
        self.get(name).expect("a held aggregate member")
    }
}

const AGGREGATE_NAMES: [&str; 11] = [
    "kind",
    "q",
    "predicate",
    "value",
    "filter",
    "window_kind",
    "lower",
    "upper",
    "min_count",
    "comparison",
    "threshold",
];

/// The payload text of a literal of exactly the `expected` kind. A rational
/// or quantity payload is `numerator/denominator` text; an integer payload is
/// decimal text or a JSON number.
fn aggregate_literal(term: &CheckedTerm, expected: LiteralKind) -> Option<&str> {
    match term {
        CheckedTerm::Literal {
            value_kind, value, ..
        } if *value_kind == expected => match expected {
            LiteralKind::Integer => value.as_str().or_else(|| value.number_text()),
            LiteralKind::Text | LiteralKind::Rational | LiteralKind::Quantity => value.as_str(),
            _ => None,
        },
        _ => None,
    }
}

fn magnitude(text: &str) -> (&str, &str) {
    text.split_once('/').unwrap_or((text, "1"))
}

#[derive(Clone, Eq, PartialEq)]
struct AggregateFamily {
    kind: AggregateFamilyKind,
    unit: Option<CheckedNodeId>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum AggregateFamilyKind {
    Boolean,
    Integer,
    Rational,
    Quantity,
}

impl AggregateFamilyKind {
    #[ix_trace_rs::string_edge]
    fn from_wire(text: &str) -> Option<Self> {
        match text {
            "boolean" => Some(Self::Boolean),
            "integer" => Some(Self::Integer),
            "rational" => Some(Self::Rational),
            "quantity" => Some(Self::Quantity),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum AggregateKind {
    Count,
    Sum,
    Min,
    Max,
    Fraction,
    Quantile,
}

impl AggregateKind {
    #[ix_trace_rs::string_edge]
    fn from_wire(text: &str) -> Option<Self> {
        match text {
            "count" => Some(Self::Count),
            "sum" => Some(Self::Sum),
            "min" => Some(Self::Min),
            "max" => Some(Self::Max),
            "fraction" => Some(Self::Fraction),
            "quantile" => Some(Self::Quantile),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum AggregateWindow {
    Positions,
    Duration,
}

impl AggregateWindow {
    #[ix_trace_rs::string_edge]
    fn from_wire(text: &str) -> Option<Self> {
        match text {
            "positions" => Some(Self::Positions),
            "duration" => Some(Self::Duration),
            _ => None,
        }
    }
}

#[ix_trace_rs::string_edge]
fn aggregate_family(term: &CheckedTerm, graph: &StepGraph<'_, '_>) -> Option<AggregateFamily> {
    let (family, type_id) = match term {
        CheckedTerm::Literal {
            value_kind,
            type_id,
            ..
        } => {
            let spelling = match value_kind {
                LiteralKind::Integer => "integer",
                LiteralKind::Rational => "rational",
                LiteralKind::Quantity => "quantity",
                _ => return None,
            };
            (AggregateFamilyKind::from_wire(spelling)?, type_id.clone())
        }
        CheckedTerm::Reference { target } => {
            let (node, _) = graph.node(target)?;
            let type_id = node.semantic_type.clone();
            let family = AggregateFamilyKind::from_wire(resolve_family(
                &type_id,
                graph.nodes,
                graph.kinds,
                graph.index,
            )?)?;
            (family, type_id)
        }
        _ => return None,
    };
    Some(AggregateFamily {
        kind: family,
        unit: (family == AggregateFamilyKind::Quantity).then_some(type_id),
    })
}

#[ix_trace_rs::string_edge]
fn aggregate_presence(kind: AggregateKind, name: &str) -> (bool, bool) {
    match name {
        "q" => (
            kind == AggregateKind::Quantile,
            kind == AggregateKind::Quantile,
        ),
        "predicate" => (
            kind == AggregateKind::Fraction,
            kind == AggregateKind::Fraction,
        ),
        "value" => (
            matches!(
                kind,
                AggregateKind::Sum
                    | AggregateKind::Min
                    | AggregateKind::Max
                    | AggregateKind::Quantile
            ),
            matches!(
                kind,
                AggregateKind::Sum
                    | AggregateKind::Min
                    | AggregateKind::Max
                    | AggregateKind::Quantile
            ),
        ),
        "filter" => (true, false),
        _ => (true, true),
    }
}

/// The clock of one clause as its occurrence rows share it.
#[derive(Clone, Copy)]
struct ClauseClock<'b> {
    /// The timestamp unit every row names.
    unit: Option<&'b str>,
    /// The `source_unit` of the clause's first row (FR-322 "Clause source unit").
    source: Option<&'b super::CheckedSourceRef>,
    /// Every occurrence row configures an event-position clock.
    event_position: bool,
}

/// One scan of the occurrence rows records a clock only if every row for a
/// clause names the same timestamp unit. A mixed clock has no single duration
/// encoding and its aggregate bounds must refuse. The rows of one clause all
/// name one `source_unit` (checked with the rows), so the first row's stands.
fn aggregate_clock_units<'b>(
    bindings: Option<&'b [TemporalBinding]>,
    cx: &mut ReadContext,
) -> Result<Vec<(&'b CheckedNodeId, ClauseClock<'b>)>, ValidationFailure> {
    let rows = bindings.unwrap_or(&[]);
    let mut keyed: ScratchVec<(&CheckedNodeId, ClauseClock<'_>, usize)> = cx.vec(rows.len())?;
    for (at, row) in rows.iter().enumerate() {
        let unit = match &row.clock {
            ClockConfiguration::TimestampedEvent { timestamp_unit } => {
                Some(timestamp_unit.as_ref())
            }
            _ => None,
        };
        keyed.push((
            &row.declaration,
            ClauseClock {
                unit,
                source: row.source_unit.as_ref(),
                event_position: matches!(row.clock, ClockConfiguration::EventPosition { .. }),
            },
            at,
        ));
    }
    keyed.sort_unstable_by(|left, right| left.0.cmp(right.0).then(left.2.cmp(&right.2)));
    let clauses = keyed
        .iter()
        .enumerate()
        .filter(|(at, row)| *at == 0 || keyed[*at - 1].0 != row.0)
        .count();
    // One entry per clause, in id order: the clock its rows share, else none.
    let mut units: ScratchVec<(&CheckedNodeId, ClauseClock<'_>)> = cx.vec(clauses)?;
    for (declaration, clock, _) in keyed {
        match units.last_mut() {
            Some((last, shared)) if *last == declaration => {
                if shared.unit != clock.unit {
                    shared.unit = None;
                }
                shared.event_position &= clock.event_position;
            }
            _ => units.push((declaration, clock)),
        }
    }
    Ok(cx.retained(units))
}

/// Whether a bound's type path is the clock's timestamp unit
/// (`scalar_type/unit/<name>`), or both are absent.
#[ix_trace_rs::string_edge]
fn is_clock_unit_path(
    id: Option<&CheckedNodeId>,
    unit: Option<&str>,
    source_owner: Option<&super::CheckedNodeOwner>,
    graph: &StepGraph<'_, '_>,
) -> bool {
    use CheckedNodePathSegment::Name;
    match (id, unit) {
        (None, None) => true,
        (Some(id), Some(unit)) => {
            let Some((node, kind)) = graph.node(id) else {
                return false;
            };
            if kind != CheckedNodeKind::ScalarType(super::ScalarTypeForm::Unit)
                || node.semantic_form.as_ref() != "unit"
            {
                return false;
            }
            if matches!(
                node.owner.as_ref(),
                Some(super::CheckedNodeOwner::Source { .. })
            ) {
                source_owner.is_some_and(|source_owner| {
                    node.owner.as_ref() == Some(source_owner)
                        && node.declaration.as_ref().is_some_and(|declaration| {
                            matches!(declaration.qualified_name.as_slice(), [name] if name.as_ref() == unit)
                        })
                        && matches!(node.node_id.path.as_slice(), [Name(name)] if name.as_ref() == unit)
                })
            } else {
                matches!(node.node_id.path.as_slice(),
                    [Name(kind), Name(form), Name(name)]
                        if kind.as_ref() == "scalar_type"
                            && form.as_ref() == "unit"
                            && name.as_ref() == unit
                )
            }
        }
        _ => false,
    }
}

/// The source owner a binding row names (FR-322 "Clause source unit"): the
/// unit that declares the clause, stated by the producer and never inferred
/// from the clause's subject.
fn row_source_owner(row: &TemporalBinding) -> Option<super::CheckedNodeOwner> {
    row.source_unit
        .as_ref()
        .map(|unit| super::CheckedNodeOwner::Source {
            authority: unit.authority.clone(),
            identity: unit.identity.clone(),
        })
}

fn aggregate_declares_duration_window(formula: usize, terms: &[Option<CheckedTerm>]) -> bool {
    let Some(CheckedTerm::Application { arguments, .. }) =
        terms.get(formula).and_then(Option::as_ref)
    else {
        return false;
    };
    let Some(CheckedTerm::Aggregate { members, .. }) = arguments.first() else {
        return false;
    };
    members.iter().any(|member| match member {
        CheckedTerm::Binding { name, value, .. } if is_window_kind_binding(name) => {
            aggregate_literal(value, LiteralKind::Text) == Some("duration")
        }
        _ => false,
    })
}

#[ix_trace_rs::string_edge]
fn is_window_kind_binding(name: &str) -> bool {
    name == "window_kind"
}

#[ix_trace_rs::string_edge]
fn is_scalar_type_unit(node_tag: &str, semantic_form: &str) -> bool {
    node_tag == "scalar_type" && semantic_form == "unit"
}

fn validate_source_clock_unit(
    context: &TemporalContext<'_>,
    position: usize,
    clause: &CheckedNodeId,
    graph: &StepGraph<'_, '_>,
    terms: &[Option<CheckedTerm>],
    stated: Option<&super::CheckedSourceRef>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let Some(bindings) = context.bindings else {
        return Ok(());
    };
    for (row_index, row) in bindings
        .iter()
        .enumerate()
        .filter(|(_, row)| &row.declaration == clause)
    {
        let ClockConfiguration::TimestampedEvent { timestamp_unit } = &row.clock else {
            continue;
        };
        let source_owner = match stated {
            Some(unit) => Some(super::CheckedNodeOwner::Source {
                authority: unit.authority.clone(),
                identity: unit.identity.clone(),
            }),
            None => row_source_owner(row),
        };
        let source_unit = source_owner.as_ref().is_some_and(|source_owner| {
            graph.nodes.iter().any(|node| {
                is_scalar_type_unit(&node.node_tag, &node.semantic_form)
                    && node.owner.as_ref() == Some(source_owner)
                    && node.declaration.as_ref().is_some_and(|declaration| {
                        matches!(declaration.qualified_name.as_slice(), [name]
                            if name.as_ref() == timestamp_unit.as_ref())
                    })
                    && matches!(node.node_id.path.as_slice(),
                        [CheckedNodePathSegment::Name(name)]
                            if name.as_ref() == timestamp_unit.as_ref())
            })
        });
        let model_unit = graph.nodes.iter().any(|node| {
            is_scalar_type_unit(&node.node_tag, &node.semantic_form)
                && matches!(node.node_id.path.as_slice(),
                    [CheckedNodePathSegment::Name(kind), CheckedNodePathSegment::Name(form), CheckedNodePathSegment::Name(name)]
                        if kind.as_ref() == "scalar_type"
                            && form.as_ref() == "unit"
                            && name.as_ref() == timestamp_unit.as_ref()
                )
        });
        let at = super::stage_storage::Path::root()
            .key("temporal_bindings")
            .index(row_index)
            .key("clock")
            .key("timestamp_unit");
        if !source_unit && !model_unit {
            return Err(temporal_fault(
                cx,
                position,
                CheckedPackageRefusalCode::MissingDeclaration,
                CheckedPackageRefusalCause::MissingName,
                at,
                clause,
            ));
        }
        if source_unit {
            if let Some(source_owner) = source_owner.as_ref() {
                if !super::identity::source_clock_unit_is_linear_time(
                    graph.nodes,
                    terms,
                    timestamp_unit,
                    source_owner,
                    cx,
                )? {
                    return Err(temporal_fault(
                        cx,
                        position,
                        CheckedPackageRefusalCode::IllTyped,
                        CheckedPackageRefusalCause::UnitMismatch,
                        at,
                        clause,
                    ));
                }
            }
        }
    }
    Ok(())
}

#[ix_trace_rs::string_edge]
fn check_aggregate(
    formula: usize,
    profile: Option<TemporalProfile>,
    clock_unit: Option<&str>,
    source_owner: Option<&super::CheckedNodeOwner>,
    graph: &StepGraph<'_, '_>,
    terms: &[Option<CheckedTerm>],
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    use CheckedPackageRefusalCause as Cause;
    use CheckedPackageRefusalCode as Code;

    let body = super::stage_storage::Path::root()
        .key("semantic_graph")
        .key("nodes")
        .index(formula)
        .key("body");
    let argument = body.key("arguments").index(0);
    let fail = |cx: &mut ReadContext, code, cause, at: super::stage_storage::Path<'_>| {
        super::stage_storage::refuse(
            cx,
            &super::stage_storage::Site::new(
                super::PackageReadStage::Graph,
                formula,
                "temporal",
                at,
            ),
            super::stage_storage::Refusal::new(code, at)
                .because(cause)
                .at_node(&graph.nodes[formula].node_id),
        )
    };
    let window = match profile {
        Some(TemporalProfile::EventPositionFalseExtension) => AggregateWindow::Positions,
        Some(TemporalProfile::TimestampedEventFiniteWindow) => AggregateWindow::Duration,
        _ => return Err(fail(cx, Code::InvalidPackage, Cause::InvalidValue, body)),
    };
    let Some(CheckedTerm::Application { arguments, .. }) =
        terms.get(formula).and_then(Option::as_ref)
    else {
        return Ok(());
    };
    let Some(CheckedTerm::Aggregate { members, .. }) = arguments.first() else {
        return Ok(());
    };

    let mut held = Held::default();
    let mut last_rank = None;
    for (at, candidate) in members.iter().enumerate() {
        let rank = match candidate {
            CheckedTerm::Binding { name, .. } => match name.kind() {
                super::typed_terms::CheckedBindingNameKind::Other(name) => {
                    AGGREGATE_NAMES.iter().position(|known| *known == name)
                }
                _ => None,
            },
            _ => None,
        };
        let pointer = argument.key("members").index(at);
        let Some(rank) = rank else {
            return Err(fail(
                cx,
                Code::InvalidPackage,
                Cause::UnknownMember,
                pointer,
            ));
        };
        let name = AGGREGATE_NAMES[rank];
        if held.contains_key(name) {
            return Err(fail(
                cx,
                Code::InvalidPackage,
                Cause::DuplicateMember,
                pointer,
            ));
        }
        if last_rank.is_some_and(|last| rank < last) {
            return Err(fail(cx, Code::InvalidPackage, Cause::InvalidValue, pointer));
        }
        held.insert(name, at);
        last_rank = Some(rank);
    }
    let Some(&kind_at) = held.get("kind") else {
        return Err(fail(
            cx,
            Code::InvalidPackage,
            Cause::MissingMember,
            argument,
        ));
    };
    let value_of = |name: &str| match &members[held[name]] {
        CheckedTerm::Binding { value, .. } => value.as_ref(),
        _ => unreachable!("the aggregate member was checked as a binding"),
    };
    let value_pointer = |at: usize| argument.key("members").index(at).key("value");
    let Some(kind_text) = aggregate_literal(value_of("kind"), LiteralKind::Text) else {
        return Err(fail(
            cx,
            Code::InvalidPackage,
            Cause::WrongValueKind,
            value_pointer(kind_at),
        ));
    };
    let Some(kind) = AggregateKind::from_wire(kind_text) else {
        return Err(fail(
            cx,
            Code::InvalidPackage,
            Cause::InvalidValue,
            value_pointer(kind_at),
        ));
    };
    for (at, candidate) in members.iter().enumerate() {
        let name = match candidate {
            CheckedTerm::Binding { name, .. } => match name.kind() {
                super::typed_terms::CheckedBindingNameKind::Other(name) => name,
                _ => "",
            },
            _ => "",
        };
        if !aggregate_presence(kind, name).0 {
            return Err(fail(
                cx,
                Code::InvalidPackage,
                Cause::UnknownMember,
                argument.key("members").index(at),
            ));
        }
    }
    for name in AGGREGATE_NAMES {
        if aggregate_presence(kind, name).1 && !held.contains_key(name) {
            return Err(fail(
                cx,
                Code::InvalidPackage,
                Cause::MissingMember,
                argument,
            ));
        }
    }

    let value_family = held
        .get("value")
        .and_then(|_| aggregate_family(value_of("value"), graph));
    for name in AGGREGATE_NAMES {
        let Some(&at) = held.get(name) else { continue };
        let term = value_of(name);
        let pointer = value_pointer(at);
        match name {
            "q" => {
                let Some(text) = aggregate_literal(term, LiteralKind::Rational) else {
                    return Err(fail(
                        cx,
                        Code::InvalidPackage,
                        Cause::WrongValueKind,
                        pointer,
                    ));
                };
                let (numerator, denominator) = magnitude(text);
                if numerator == "0"
                    || numerator.starts_with('-')
                    || compare_rationals(
                        (numerator, denominator),
                        ("1", "1"),
                        cx,
                        super::stage_storage::Site::new(
                            super::PackageReadStage::Graph,
                            formula,
                            "temporal",
                            pointer,
                        ),
                    )? != Ordering::Less
                {
                    return Err(fail(cx, Code::InvalidPackage, Cause::InvalidValue, pointer));
                }
            }
            "predicate" | "filter" => {
                if aggregate_family(term, graph)
                    .as_ref()
                    .map(|family| family.kind)
                    != Some(AggregateFamilyKind::Boolean)
                {
                    return Err(fail(cx, Code::IllTyped, Cause::TypeMismatch, pointer));
                }
            }
            "value" => {
                if !aggregate_family(term, graph)
                    .as_ref()
                    .is_some_and(|family| {
                        matches!(
                            family.kind,
                            AggregateFamilyKind::Integer
                                | AggregateFamilyKind::Rational
                                | AggregateFamilyKind::Quantity
                        )
                    })
                {
                    return Err(fail(cx, Code::IllTyped, Cause::TypeMismatch, pointer));
                }
            }
            "window_kind" | "comparison" => {
                let Some(text) = aggregate_literal(term, LiteralKind::Text) else {
                    return Err(fail(
                        cx,
                        Code::InvalidPackage,
                        Cause::WrongValueKind,
                        pointer,
                    ));
                };
                let parsed_window = (name == "window_kind")
                    .then(|| AggregateWindow::from_wire(text))
                    .flatten();
                let valid = if name == "window_kind" {
                    parsed_window.is_some()
                } else {
                    matches!(text, "<" | "<=" | "=" | ">=" | ">")
                };
                if !valid {
                    return Err(fail(cx, Code::InvalidPackage, Cause::InvalidValue, pointer));
                }
                if name == "window_kind" && parsed_window != Some(window) {
                    return Err(fail(cx, Code::IllTyped, Cause::UnitMismatch, pointer));
                }
            }
            "lower" | "upper" => {
                let required = if window == AggregateWindow::Positions {
                    LiteralKind::Integer
                } else {
                    LiteralKind::Quantity
                };
                let Some(text) = aggregate_literal(term, required) else {
                    return Err(fail(
                        cx,
                        Code::InvalidPackage,
                        Cause::WrongValueKind,
                        pointer,
                    ));
                };
                let bound_type = match term {
                    CheckedTerm::Literal { type_id, .. } => Some(type_id),
                    _ => None,
                };
                if window == AggregateWindow::Duration
                    && !is_clock_unit_path(bound_type, clock_unit, source_owner, graph)
                {
                    return Err(fail(cx, Code::IllTyped, Cause::UnitMismatch, pointer));
                }
                if text.starts_with('-') {
                    return Err(fail(cx, Code::InvalidPackage, Cause::InvalidValue, pointer));
                }
                if name == "upper" {
                    let Some(lower) = aggregate_literal(value_of("lower"), required) else {
                        return Err(fail(
                            cx,
                            Code::InvalidPackage,
                            Cause::WrongValueKind,
                            value_pointer(held["lower"]),
                        ));
                    };
                    if compare_rationals(
                        magnitude(lower),
                        magnitude(text),
                        cx,
                        super::stage_storage::Site::new(
                            super::PackageReadStage::Graph,
                            formula,
                            "temporal",
                            argument,
                        ),
                    )? == Ordering::Greater
                    {
                        return Err(fail(
                            cx,
                            Code::InvalidPackage,
                            Cause::InvalidValue,
                            argument,
                        ));
                    }
                }
            }
            "min_count" => {
                let Some(text) = aggregate_literal(term, LiteralKind::Integer) else {
                    return Err(fail(
                        cx,
                        Code::InvalidPackage,
                        Cause::WrongValueKind,
                        pointer,
                    ));
                };
                if text.starts_with('-')
                    || (text == "0" && !matches!(kind, AggregateKind::Count | AggregateKind::Sum))
                {
                    return Err(fail(cx, Code::InvalidPackage, Cause::InvalidValue, pointer));
                }
            }
            "threshold" => {
                let expected = match kind {
                    AggregateKind::Count => Some(AggregateFamily {
                        kind: AggregateFamilyKind::Integer,
                        unit: None,
                    }),
                    AggregateKind::Fraction => Some(AggregateFamily {
                        kind: AggregateFamilyKind::Rational,
                        unit: None,
                    }),
                    _ => value_family.clone(),
                };
                let actual = aggregate_family(term, graph);
                if expected
                    .as_ref()
                    .is_some_and(|family| family.kind == AggregateFamilyKind::Quantity)
                    && actual
                        .as_ref()
                        .is_some_and(|family| family.kind == AggregateFamilyKind::Quantity)
                    && expected != actual
                {
                    return Err(fail(cx, Code::IllTyped, Cause::UnitMismatch, pointer));
                }
                if expected != actual {
                    return Err(fail(cx, Code::IllTyped, Cause::TypeMismatch, pointer));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The well-formed fairness member of the `temporal`/`fairness` node a clause's
/// fairness argument entry references, with that node's position.
fn fairness_member(
    entry: &CheckedTerm,
    graph: &StepGraph<'_, '_>,
    terms: &[Option<CheckedTerm>],
    cx: &mut ReadContext,
) -> Result<Option<(usize, FairnessMember)>, ValidationFailure> {
    let Some(target) = typed_reference(entry) else {
        return Ok(None);
    };
    let Some(&position) = graph.index.get(target) else {
        return Ok(None);
    };
    if graph.kinds.get(position) != Some(&CheckedNodeKind::Temporal(TemporalForm::Fairness)) {
        return Ok(None);
    }
    let Some(operation) = operation_of(terms.get(position).and_then(Option::as_ref)) else {
        return Ok(None);
    };
    let Some(member) = operation.member.as_ref().map(TermNode::of) else {
        return Ok(None);
    };
    if !member_is_well_formed_node(OperationMemberKind::Fairness, member, &operation.member_ids) {
        return Ok(None);
    }
    let Some(target_node) = member.get("target") else {
        return Ok(None);
    };
    let Some(target) =
        super::CheckedFairnessTarget::from_validated_node(target_node, &operation.member_ids, cx)?
    else {
        return Ok(None);
    };
    let Some(fairness_kind) = member
        .get("fairness_kind")
        .and_then(TermNode::as_str)
        .and_then(FairnessKind::from_wire)
    else {
        return Ok(None);
    };
    let Some(granularity) = member
        .get("granularity")
        .and_then(TermNode::as_str)
        .and_then(FairnessGranularity::from_wire)
    else {
        return Ok(None);
    };
    Ok(Some((
        position,
        FairnessMember {
            _fairness_kind: fairness_kind,
            _granularity: granularity,
            target,
        },
    )))
}

/// A fairness resolution refusal and where it is located (the "Path and locus"
/// table of FR-038): the path is on the fairness node's `member` (`declaration`
/// or `name`), the locus the `declaration` target's key or the fairness node's.
struct FairnessRefusal {
    refusal: ModelRefusal,
    /// The member of the fairness member the path ends in.
    member: &'static str,
    /// Whether the locus is the `declaration` target rather than the fairness node.
    locus_is_target: bool,
}

impl FairnessRefusal {
    fn at_declaration(refusal: ModelRefusal, locus_is_target: bool) -> Self {
        Self {
            refusal,
            member: "declaration",
            locus_is_target,
        }
    }

    fn at_name(refusal: ModelRefusal) -> Self {
        Self {
            refusal,
            member: "name",
            locus_is_target: true,
        }
    }
}

/// Resolves a fairness member's operation on its declaring node, as an
/// operation anchor's `operation` name resolves (FR-040), except that an
/// operation the node only inherits is admitted: a `declaration` naming no node
/// is `missing-name` at the `declaration`, one that is no `model`/`object_type`
/// declaration node is `malformed-declaration` there with the target as locus
/// (as FR-342 step 1 refuses an anchor's context), an owner not recovered
/// refuses with its own refusal at the `declaration`, and a name no effective
/// operation matches is `missing-name` and two matches `ambiguous-name`, at the
/// `name`.
fn resolve_fairness(
    declaration: &CheckedNodeId,
    name: &str,
    graph: &StepGraph<'_, '_>,
    cx: &mut ReadContext,
) -> Result<Result<(), FairnessRefusal>, ValidationFailure> {
    // A `declaration` that names no node is a target that is no
    // `model`/`object_type` node (merged FR-370 "Fairness resolution" step 1),
    // located at the key as named.
    let Some((declaring, kind)) = graph.node(declaration) else {
        return Ok(Err(FairnessRefusal::at_declaration(
            ModelRefusal::malformed(),
            true,
        )));
    };
    if kind != CheckedNodeKind::Model(ModelForm::ObjectType)
        || !graph
            .owners
            .is_model_declaration_node(declaring, kind.tag())
    {
        return Ok(Err(FairnessRefusal::at_declaration(
            ModelRefusal::malformed(),
            true,
        )));
    }
    if let Err(refusal) = graph.owners.recover(declaring) {
        return Ok(Err(FairnessRefusal::at_declaration(refusal, false)));
    }
    Ok(
        match graph
            .owners
            .resolve_member(declaring, MemberKind::Operation, name, cx)?
        {
            Ok((_, Resolved::Operation(_))) => Ok(()),
            Ok((_, Resolved::Field(_))) => {
                Err(FairnessRefusal::at_name(ModelRefusal::missing_name()))
            }
            Err(refusal) if refusal == ModelRefusal::ineligible() => {
                Err(FairnessRefusal::at_name(ModelRefusal::missing_name()))
            }
            Err(refusal) => Err(FairnessRefusal::at_name(refusal)),
        },
    )
}

/// FSpec FR-402 "Reader order" for every `claim`/`hyperproperty` node in
/// ascending node-id order: steps 1 (shape), 2 (subjects), 3 (body) and 4
/// (fairness) run per node, each node's first defect the package's. The step runs after
/// the step-relation step and before the hybrid step.
pub(super) fn validate_hyperproperties(
    nodes: &[CheckedSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
    owners: &ModelOwners<'_>,
    terms: &[Option<CheckedTerm>],
    body_table: &super::graph_storage::BodyTable<'_>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let graph = StepGraph {
        nodes,
        kinds,
        index,
        owners,
        structural_keys: &[],
    };
    let mut stamps = Stamps::new(nodes.len(), cx)?;
    for &position in index.values() {
        if graph.kinds.get(position)
            == Some(&CheckedNodeKind::Claim(super::ClaimForm::Hyperproperty))
        {
            let decoded = cx.decode_body(position, body_table)?.map_err(|_| {
                ValidationFailure::refused(
                    CheckedPackageRefusalCode::InvalidSemanticGraph,
                    node_pointer(position).key("body"),
                )
            })?;
            check_hyper_shape(
                position,
                &graph,
                &decoded,
                terms,
                body_table,
                &mut stamps,
                cx,
            )?;
            check_hyper_fairness(position, &graph, &decoded, terms, cx)?;
        }
    }
    Ok(())
}

/// FR-402 steps 1 and 2 of one node with a `behaviours` domain.
#[implements("FR-038-AC-530")]
#[implements("FR-038-AC-658")]
fn check_hyper_shape(
    position: usize,
    graph: &StepGraph<'_, '_>,
    body: &CheckedTerm,
    terms: &[Option<CheckedTerm>],
    body_table: &super::graph_storage::BodyTable<'_>,
    stamps: &mut Stamps,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    const NAMES: [&str; 7] = [
        "domain",
        "subjects",
        "parameters",
        "quantifiers",
        "match",
        "align_skip",
        "body",
    ];
    let node = &graph.nodes[position];
    let at_body = || node_pointer(position).key("body");
    let graph_defect = |at: JsonPointer| {
        ValidationFailure::refused_at(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            at,
            None,
            node.node_id.clone(),
        )
    };
    let CheckedTerm::Aggregate { members, .. } = body else {
        return Err(graph_defect(at_body()));
    };
    fn binding(term: &CheckedTerm) -> Option<(&str, &CheckedTerm)> {
        match term {
            // `parameters` and `body` are contextual kinds, not `Other`: the
            // shape is keyed on the raw wire name.
            CheckedTerm::Binding { name, value, .. } => Some((name.as_ref(), value)),
            _ => None,
        }
    }
    fn text_literal(term: &CheckedTerm) -> Option<&str> {
        match term {
            CheckedTerm::Literal {
                value_kind: LiteralKind::Text,
                value,
                ..
            } => value.as_str(),
            _ => None,
        }
    }
    for (at, member) in members.iter().enumerate().take(NAMES.len()) {
        if binding(member).map(|(name, _)| name) != Some(NAMES[at]) {
            return Err(graph_defect(at_body().key("members").index(at)));
        }
    }
    if members.len() != NAMES.len() {
        let at = members.len().min(NAMES.len());
        let pointer = if members.len() < NAMES.len() {
            at_body()
        } else {
            at_body().key("members").index(at)
        };
        return Err(graph_defect(pointer));
    }
    let value_of = |at: usize| binding(&members[at]).map(|(_, value)| value);
    let at_value = |at: usize| at_body().key("members").index(at).key("value");
    let domain = value_of(0).ok_or_else(|| graph_defect(at_value(0)))?;
    let finite = typed_reference(domain)
        .and_then(|target| graph.node(target))
        .is_some_and(|(_, kind)| {
            kind == CheckedNodeKind::BoundedDomain(BoundedDomainForm::FiniteTracePopulation)
        });
    let finite_domain = finite.then(|| typed_reference(domain).cloned()).flatten();
    if !finite && text_literal(domain) != Some("behaviours") {
        return Err(graph_defect(at_value(0)));
    }
    let Some(CheckedTerm::Aggregate {
        members: parameters,
        ..
    }) = value_of(2)
    else {
        return Err(graph_defect(at_value(2)));
    };
    let Some(CheckedTerm::Aggregate {
        members: subjects, ..
    }) = value_of(1)
    else {
        return Err(graph_defect(at_value(1)));
    };
    let Some(CheckedTerm::Aggregate {
        members: quantifiers,
        ..
    }) = value_of(3)
    else {
        return Err(graph_defect(at_value(3)));
    };
    let Some(CheckedTerm::Aggregate {
        members: matched, ..
    }) = value_of(4)
    else {
        return Err(graph_defect(at_value(4)));
    };
    let Some(CheckedTerm::Aggregate {
        members: align_skip,
        ..
    }) = value_of(5)
    else {
        return Err(graph_defect(at_value(5)));
    };
    // Step 1: a finite domain has no subjects; each quantifier Group.
    if finite && !subjects.is_empty() {
        return Err(graph_defect(at_value(1).key("members").index(0)));
    }
    if finite {
        for (at, terms) in [(2, parameters), (5, align_skip)] {
            if !terms.is_empty() {
                return Err(graph_defect(at_value(at).key("members").index(0)));
            }
        }
    }
    let bindings_in_group: usize = if finite { 2 } else { 3 };
    let mut aliases = cx.vec(quantifiers.len())?;
    // The variable texts of the Groups read so far, in ascending order.
    let mut variables = cx.vec(quantifiers.len())?;
    for (group_at, group) in quantifiers.iter().enumerate() {
        let at_group = || at_value(3).key("members").index(group_at);
        let CheckedTerm::Aggregate {
            members: group_members,
            ..
        } = group
        else {
            return Err(graph_defect(at_group()));
        };
        for (at, member) in group_members.iter().enumerate() {
            let expected = ["variable", "quantifier", "alias"]
                .get(at)
                .copied()
                .filter(|_| at < bindings_in_group);
            let layout_ok = match (expected, binding(member)) {
                (Some(name), Some((found, _))) => name == found,
                // A finite domain holds no fairness reference.
                (None, None) => !finite && typed_reference(member).is_some(),
                _ => false,
            };
            if !layout_ok {
                return Err(graph_defect(at_group().key("members").index(at)));
            }
        }
        if group_members.len() < bindings_in_group {
            return Err(graph_defect(at_group()));
        }
        let quantifier = binding(&group_members[1]).and_then(|(_, value)| text_literal(value));
        if quantifier.is_none_or(|word| !matches!(word, "forall" | "exists")) {
            return Err(ValidationFailure::refused_at(
                CheckedPackageRefusalCode::InvalidPackage,
                at_group().key("members").index(1).key("value"),
                Some(CheckedPackageRefusalCause::InvalidValue),
                node.node_id.clone(),
            ));
        }
        // Each trace variable is one Group: the later of two Groups binding one
        // text is refused at its `variable` binding.
        if let Some(variable) =
            binding(&group_members[0]).and_then(|(_, value)| text_literal(value))
        {
            match variables.binary_search(&variable) {
                Ok(_) => {
                    return Err(ValidationFailure::refused_at(
                        CheckedPackageRefusalCode::AmbiguousDeclaration,
                        at_group().key("members").index(0),
                        Some(CheckedPackageRefusalCause::AmbiguousName),
                        node.node_id.clone(),
                    ));
                }
                // Within the capacity charged for one entry per Group.
                Err(at) => variables.insert(at, variable),
            }
        }
        if !finite {
            let alias = binding(&group_members[2])
                .and_then(|(_, value)| text_literal(value))
                .unwrap_or_default();
            cx.push(&mut aliases, alias)?;
        }
    }
    let match_work = super::natural::site(
        cx,
        super::stage_storage::Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(position),
    );
    let mut match_targets = cx.vec(matched.len())?;
    for (entry, term) in matched.iter().enumerate() {
        super::natural::work_at(cx, match_work, 1)?;
        let Some(target) = typed_reference(term) else {
            return Err(graph_defect(at_value(4).key("members").index(entry)));
        };
        cx.push(&mut match_targets, (entry, target))?;
    }
    // Step 2: subjects.
    let mut subject_names = cx.vec(subjects.len())?;
    for (subject_at, subject) in subjects.iter().enumerate() {
        let Some((name, value)) = binding(subject) else {
            return Err(graph_defect(at_value(1).key("members").index(subject_at)));
        };
        let target = typed_reference(value);
        let is_root = target
            .and_then(|target| graph.node(target))
            .is_some_and(|(_, kind)| kind == CheckedNodeKind::Model(ModelForm::ModelRoot));
        if !is_root {
            return Err(ValidationFailure::refused_at(
                CheckedPackageRefusalCode::InvalidModelBinding,
                at_value(1)
                    .key("members")
                    .index(subject_at)
                    .key("value")
                    .key("target"),
                Some(CheckedPackageRefusalCause::MalformedDeclaration),
                target.unwrap_or(&node.node_id).clone(),
            ));
        }
        cx.push(&mut subject_names, name)?;
    }
    if let Some(group_at) = aliases
        .iter()
        .position(|alias| !subject_names.contains(alias))
    {
        return Err(ValidationFailure::refused_at(
            CheckedPackageRefusalCode::MissingDeclaration,
            at_value(3)
                .key("members")
                .index(group_at)
                .key("members")
                .index(2),
            Some(CheckedPackageRefusalCause::MissingName),
            node.node_id.clone(),
        ));
    }
    if let Some(subject_at) = subject_names
        .iter()
        .position(|name| !aliases.contains(name))
    {
        return Err(graph_defect(at_value(1).key("members").index(subject_at)));
    }
    let mut match_positions = cx.vec(match_targets.len())?;
    for (entry, target) in match_targets {
        super::natural::work_at(cx, match_work, 1)?;
        let boolean = graph.node(target).is_some_and(|(target, kind)| {
            matches!(
                kind,
                CheckedNodeKind::Expression(_) | CheckedNodeKind::Value(super::ValueForm::Literal)
            ) && graph.node(&target.semantic_type).is_some_and(|(_, kind)| {
                kind == CheckedNodeKind::ScalarType(super::ScalarTypeForm::Boolean)
            })
        });
        if !boolean {
            return Err(ValidationFailure::refused_at(
                CheckedPackageRefusalCode::IllTyped,
                at_value(4).key("members").index(entry).key("target"),
                Some(CheckedPackageRefusalCause::NonBooleanRoot),
                target.clone(),
            ));
        }
        let Some(&target) = graph.index.get(target) else {
            return Err(graph_defect(
                at_value(4).key("members").index(entry).key("target"),
            ));
        };
        cx.push(&mut match_positions, target)?;
    }
    // Step 3: the body.
    let body_target = value_of(6).and_then(typed_reference).cloned();
    let body_node = body_target.as_ref().and_then(|target| graph.node(target));
    if finite {
        let boolean_expression = body_node.is_some_and(|(target, kind)| {
            matches!(kind, CheckedNodeKind::Expression(_))
                && graph.node(&target.semantic_type).is_some_and(|(_, kind)| {
                    kind == CheckedNodeKind::ScalarType(super::ScalarTypeForm::Boolean)
                })
        });
        if !boolean_expression {
            return Err(ValidationFailure::refused_at(
                CheckedPackageRefusalCode::IllTyped,
                at_value(6).key("target"),
                Some(CheckedPackageRefusalCause::NonBooleanRoot),
                body_target.clone().unwrap_or_else(|| node.node_id.clone()),
            ));
        }
        // Graph admission owns dependency order. This pass checks membership
        // by retained graph positions without changing either wire order or IDs.
        let mut expected_dependencies = cx.vec(2_usize.saturating_add(match_positions.len()))?;
        for target in [finite_domain.as_ref(), body_target.as_ref()] {
            let target = target
                .and_then(|target| graph.index.get(target))
                .copied()
                .ok_or_else(|| graph_defect(node_pointer(position).key("dependencies")))?;
            cx.push(&mut expected_dependencies, target)?;
        }
        for target in match_positions {
            cx.push(&mut expected_dependencies, target)?;
        }
        let count = u64::try_from(expected_dependencies.len()).unwrap_or(u64::MAX);
        super::natural::work_at(
            cx,
            match_work,
            count.saturating_mul(u64::from(count.checked_ilog2().unwrap_or(0)) + 1),
        )?;
        expected_dependencies.sort_unstable();
        expected_dependencies.dedup();
        let mut actual_dependencies = cx.vec(node.dependencies.len())?;
        for target in &node.dependencies {
            super::natural::work_at(cx, match_work, 1)?;
            let Some(&target) = graph.index.get(target) else {
                return Err(graph_defect(node_pointer(position).key("dependencies")));
            };
            cx.push(&mut actual_dependencies, target)?;
        }
        let count = u64::try_from(actual_dependencies.len()).unwrap_or(u64::MAX);
        super::natural::work_at(
            cx,
            match_work,
            count.saturating_mul(u64::from(count.checked_ilog2().unwrap_or(0)) + 1),
        )?;
        actual_dependencies.sort_unstable();
        if actual_dependencies != expected_dependencies {
            return Err(graph_defect(node_pointer(position).key("dependencies")));
        }
    } else {
        let Some((wrapper, CheckedNodeKind::Temporal(TemporalForm::TemporalClause))) = body_node
        else {
            return Err(ineligible(graph, position, cx));
        };
        let wrapper_position = body_target
            .as_ref()
            .and_then(|target| graph.index.get(target).copied());
        let wrapper_body = match wrapper_position {
            Some(position) => cx.decode_body(position, body_table)?.ok(),
            None => None,
        };
        let wrapper_arguments: &[CheckedTerm] = match &wrapper_body {
            Some(CheckedTerm::Application { arguments, .. }) => arguments,
            _ => &[],
        };
        let fairness_nonempty = match wrapper_arguments.get(4) {
            Some(CheckedTerm::Aggregate { members, .. }) => !members.is_empty(),
            _ => false,
        };
        let wrapper_at = wrapper_position.unwrap_or(position);
        // FSpec FR-402 "Reader order" step 3: the fairness refusal, then a
        // wrapper over a model root has the first `subjects` binding's root.
        if fairness_nonempty {
            return Err(ValidationFailure::refused_at(
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                node_pointer(wrapper_at)
                    .key("body")
                    .key("arguments")
                    .index(4),
                None,
                wrapper.node_id.clone(),
            ));
        }
        let first_subject = subjects
            .first()
            .and_then(binding)
            .and_then(|(_, value)| typed_reference(value));
        if let Some(over) = wrapper_arguments.first().and_then(typed_reference) {
            let over_root = graph
                .node(over)
                .is_some_and(|(_, kind)| kind == CheckedNodeKind::Model(ModelForm::ModelRoot));
            if over_root && first_subject != Some(over) {
                return Err(ValidationFailure::refused_at(
                    CheckedPackageRefusalCode::InvalidModelBinding,
                    node_pointer(wrapper_at)
                        .key("body")
                        .key("arguments")
                        .index(0),
                    Some(CheckedPackageRefusalCause::MalformedDeclaration),
                    over.clone(),
                ));
            }
        }
        // Step 3.5: the wrapper's slot scope has one node per name, each at
        // the level of its position, and `over` is its first slot.
        let formula = wrapper_arguments
            .get(5)
            .and_then(typed_reference)
            .and_then(|target| graph.index.get(target).copied());
        let scope = match formula {
            Some(formula) => wrapper_slot_scope(
                formula,
                graph.nodes,
                graph.kinds,
                graph.index,
                terms,
                stamps,
                cx,
            )?,
            None => Vec::new(),
        };
        let level_defect = |slot: usize| {
            ValidationFailure::refused_at(
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                node_pointer(slot).key("body").key("members").index(1),
                None,
                graph.nodes[slot].node_id.clone(),
            )
        };
        let name_of = |slot: usize| {
            slot_parameter_of(
                graph.kinds.get(slot),
                terms.get(slot).and_then(Option::as_ref),
            )
            .map(|(name, _)| name)
        };
        for (at, &slot) in scope.iter().enumerate() {
            if at > 0 && name_of(scope[at - 1]) == name_of(slot) {
                return Err(level_defect(slot));
            }
        }
        for (at, &slot) in scope.iter().enumerate() {
            let level = slot_parameter_of(
                graph.kinds.get(slot),
                terms.get(slot).and_then(Option::as_ref),
            )
            .and_then(|(_, level)| level);
            if level != Some(at) {
                return Err(level_defect(slot));
            }
        }
        if let Some(over) = wrapper_arguments.first().and_then(typed_reference) {
            let over_slot = graph.index.get(over).copied().is_some_and(|slot| {
                slot_parameter_of(
                    graph.kinds.get(slot),
                    terms.get(slot).and_then(Option::as_ref),
                )
                .is_some()
            });
            let first = scope.first().map(|&slot| &graph.nodes[slot].node_id);
            if (first.is_some() || over_slot) && first != Some(over) {
                return Err(ValidationFailure::refused_at(
                    CheckedPackageRefusalCode::InvalidModelBinding,
                    node_pointer(wrapper_at)
                        .key("body")
                        .key("arguments")
                        .index(0),
                    Some(CheckedPackageRefusalCause::MalformedDeclaration),
                    over.clone(),
                ));
            }
        }
    }
    Ok(())
}

/// FSpec FR-402 "Reader order" step 4, for a `claim`/`hyperproperty` node: each
/// fairness reference of a quantifier Group resolves as a clause's fairness
/// member does, located at the reference. Layout defects are not this check's;
/// a body it cannot read is skipped.
fn check_hyper_fairness(
    position: usize,
    graph: &StepGraph<'_, '_>,
    body: &CheckedTerm,
    terms: &[Option<CheckedTerm>],
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let CheckedTerm::Aggregate { members, .. } = body else {
        return Ok(());
    };
    let binding_value = |at: usize, wanted: &str| match members.get(at) {
        Some(CheckedTerm::Binding { name, value, .. }) if AsRef::<str>::as_ref(name) == wanted => {
            Some(value.as_ref())
        }
        _ => None,
    };
    let (Some(quantifiers), Some(subjects)) = (
        binding_value(3, "quantifiers").and_then(|term| match term {
            CheckedTerm::Aggregate { members, .. } => Some(members.as_slice()),
            _ => None,
        }),
        binding_value(1, "subjects").and_then(|term| match term {
            CheckedTerm::Aggregate { members, .. } => Some(members.as_slice()),
            _ => None,
        }),
    ) else {
        return Ok(());
    };
    let profile = binding_value(6, "body")
        .and_then(typed_reference)
        .and_then(|body| {
            graph
                .index
                .get(body)
                .and_then(|position| operation_of(terms.get(*position).and_then(Option::as_ref)))
        })
        .and_then(|operation| match operation.laws.as_slice() {
            [law] if law.role_class() == Some(LawRole::TemporalProfile) => {
                TemporalProfile::from_wire(&law.definition.identity)
            }
            _ => None,
        });
    let reference_pointer = |group: usize, member: usize| {
        node_pointer(position)
            .key("body")
            .key("members")
            .index(3)
            .key("value")
            .key("members")
            .index(group)
            .key("members")
            .index(member)
    };
    let malformed = |group: usize, member: usize, fair: &CheckedNodeId| {
        ValidationFailure::refused_at(
            CheckedPackageRefusalCode::InvalidModelBinding,
            reference_pointer(group, member),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            fair.clone(),
        )
    };
    for (group_at, group) in quantifiers.iter().enumerate() {
        let CheckedTerm::Aggregate {
            members: group_members,
            ..
        } = group
        else {
            continue;
        };
        let alias = group_members.iter().find_map(|member| match member {
            CheckedTerm::Binding { name, value, .. }
                if name.kind() == super::typed_terms::CheckedBindingNameKind::Other("alias") =>
            {
                match value.as_ref() {
                    CheckedTerm::Literal {
                        value_kind: LiteralKind::Text,
                        value,
                        ..
                    } => value.as_str(),
                    _ => None,
                }
            }
            _ => None,
        });
        let alias_root = alias.and_then(|alias| {
            subjects.iter().find_map(|subject| match subject {
                CheckedTerm::Binding { name, value, .. } if AsRef::<str>::as_ref(name) == alias => {
                    typed_reference(value)
                }
                _ => None,
            })
        });
        let alias_package = alias_root.and_then(|root| match graph.node(root)? {
            (node, CheckedNodeKind::Model(ModelForm::ModelRoot)) => match node.owner.as_ref()? {
                super::CheckedNodeOwner::ModelRoot { identity } => Some(identity),
                _ => None,
            },
            _ => None,
        });
        for (member_at, member) in group_members.iter().enumerate() {
            // Check 1: a reference to any node form but a fairness node (a formula
            // node is the temporal step's, already refused) is ineligible.
            let fair_id = &graph.nodes[position].node_id;
            if let Some((_, kind)) = typed_reference(member).and_then(|target| graph.node(target)) {
                if !matches!(
                    kind,
                    CheckedNodeKind::Temporal(TemporalForm::Fairness | TemporalForm::Formula)
                ) {
                    return Err(ValidationFailure::refused_at(
                        CheckedPackageRefusalCode::IllTyped,
                        reference_pointer(group_at, member_at),
                        Some(CheckedPackageRefusalCause::OperatorIneligible),
                        fair_id.clone(),
                    ));
                }
            }
            let Some((_, fairness)) = fairness_member(member, graph, terms, cx)? else {
                continue;
            };
            let super::CheckedFairnessTarget::Operation { declaration, name } = &fairness.target
            else {
                return Err(malformed(group_at, member_at, fair_id));
            };
            if let Err(failure) = resolve_fairness(declaration, name, graph, cx)? {
                return Err(ValidationFailure::refused_at(
                    failure.refusal.code,
                    reference_pointer(group_at, member_at),
                    Some(failure.refusal.cause),
                    if failure.locus_is_target {
                        declaration.clone()
                    } else {
                        fair_id.clone()
                    },
                ));
            }
            let declaring_package = graph
                .node(declaration)
                .and_then(|(declaring, _)| graph.owners.recover(declaring).ok())
                .map(|owner| &owner.package.identity);
            if alias_package.is_some() && declaring_package != alias_package {
                return Err(malformed(group_at, member_at, fair_id));
            }
            if profile.is_some_and(|profile| !profile.admits_fairness()) {
                return Err(ValidationFailure::refused_at(
                    CheckedPackageRefusalCode::InvalidPackage,
                    reference_pointer(group_at, member_at),
                    Some(CheckedPackageRefusalCause::OperationMemberMismatch),
                    fair_id.clone(),
                ));
            }
        }
    }
    Ok(())
}

/// The interval of every interval operator of the formula tree under `root`,
/// in pre-order, each with its formula node's position: the `temporal`/`formula`
/// nodes reachable from the clause's formula argument by operand references,
/// each visited once and admitted as one visit. A node that is no formula
/// node ends its branch.
struct FormulaReach {
    intervals: ScratchVec<(usize, Interval)>,
    /// The positions reached, ascending.
    reached: ScratchVec<usize>,
}

fn formula_intervals(
    catalog: &OperationCatalog,
    root: Option<&CheckedTerm>,
    graph: &StepGraph<'_, '_>,
    terms: &[Option<CheckedTerm>],
    cx: &mut ReadContext,
    at: super::stage_storage::Site<'_>,
    covered: &mut [bool],
    stamps: &mut Stamps,
) -> Result<FormulaReach, ValidationFailure> {
    stamps.next();
    let mut pending: ScratchVec<usize> = cx.vec(graph.nodes.len())?;
    if let Some(start) = root
        .and_then(typed_reference)
        .and_then(|target| graph.index.get(target).copied())
    {
        cx.push(&mut pending, start)?;
    }
    let mut reached: ScratchVec<usize> = cx.vec(graph.nodes.len())?;
    let mut intervals = cx.vec(graph.nodes.len())?;
    while let Some(position) = pending.pop() {
        if graph.kinds.get(position) != Some(&CheckedNodeKind::Temporal(TemporalForm::Formula))
            || !stamps.insert(position)
        {
            continue;
        }
        super::natural::work_at(cx, at, 1)?;
        cx.push(&mut reached, position)?;
        if let Some(mark) = covered.get_mut(position) {
            *mark = true;
        }
        if let Some(interval) = interval_of(catalog, position, terms, cx)? {
            cx.push(&mut intervals, (position, interval))?;
        }
        let operands = || {
            terms
                .get(position)
                .and_then(Option::as_ref)
                .and_then(|term| match term {
                    CheckedTerm::Application { arguments, .. } => Some(arguments.as_slice()),
                    _ => None,
                })
                .into_iter()
                .flatten()
                .filter_map(typed_reference)
                .filter_map(|target| graph.index.get(target).copied())
        };
        // The operands are pushed last-first so the first is visited first.
        cx.room(&mut pending, operands().count())?;
        let first = pending.len();
        pending.extend(operands());
        pending[first..].reverse();
    }
    reached.sort_unstable();
    // Scratch of the clause's check: released when the check drops them.
    Ok(FormulaReach { intervals, reached })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked_package::common::storage_probe::{is_storage_failure, smallest_unstopped};
    use crate::checked_package::shared::CheckedSelection;
    use crate::checked_package::v2::CheckedJson;
    use crate::checked_package::v2::CheckedNodeTag;
    use ix_trace_rs::trace;
    use serde_json::json;

    fn unbounded_context() -> ReadContext<'static> {
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        ReadContext::bounded(&bounds, &storage)
    }

    /// FR-322-AC-17: the history member is a closed identity with a local
    /// declaration node and an identifier field name.
    #[trace("FR-322-AC-17")]
    #[test]
    fn history_member_requires_its_exact_identity_shape() {
        let declaration = serde_json::from_value(json!({
            "package": "fixture",
            "path": ["model", "Counter"],
            "ordinal": 0
        }))
        .expect("a checked declaration node");
        let ids = super::super::typed_terms::CheckedOperationMemberIds {
            declaration: Some(declaration),
            ..Default::default()
        };
        let member = CheckedJson::from_value(&json!({
            "kind": "history",
            "declaration": {"package":"fixture","path":["model","Counter"],"ordinal":0},
            "name": "last"
        }))
        .expect("history member");
        assert!(member_is_well_formed_node(
            OperationMemberKind::History,
            TermNode::of(&member),
            &ids
        ));

        for malformed in [
            json!({"kind":"history","declaration":{"package":"fixture","path":["model","Counter"],"ordinal":0},"name":"last","extra":true}),
            json!({"kind":"history","declaration":{"package":"fixture","path":["model","Counter"],"ordinal":0},"name":"not an identifier"}),
        ] {
            let member = CheckedJson::from_value(&malformed).expect("a JSON member");
            assert!(!member_is_well_formed_node(
                OperationMemberKind::History,
                TermNode::of(&member),
                &ids
            ));
        }
    }

    #[trace("TC-472", "FR-038-AC-516", "FR-038-AC-5")]
    #[test]
    fn invalid_reference_id_refuses_in_the_graph_term_pass_before_temporal_views() {
        use crate::checked_package::common::{validate_term, Step, TermGrammar, Trail};
        let body = CheckedJson::from_value(&json!({"term":"reference","target":{
            "package":"", "path":[], "ordinal":0
        }}))
        .unwrap();
        let steps = [
            Step::Key("semantic_graph"),
            Step::Key("nodes"),
            Step::Index(7),
            Step::Key("body"),
        ];
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let mut visited = 0;
        let result = validate_term(
            TermNode::of(&body),
            TermGrammar::V2,
            true,
            &Trail::Base(&steps),
            &mut |_, _, _, _, _| {
                visited += 1;
                Ok(())
            },
            super::super::read_charge::ids(
                &mut super::super::ReadContext::bounded(&bounds, &storage),
                super::super::PackageReadStage::Graph,
                7,
                "temporal",
                &[],
            ),
        );
        let Err(ValidationFailure::Refused(refusal)) = result else {
            panic!("invalid target must refuse before temporal interpretation")
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            "/semantic_graph/nodes/7/body/target"
        );
        assert_eq!(
            visited, 0,
            "invalid IDs never enter the authenticated target table"
        );
    }

    #[trace("TC-472", "FR-038-AC-510", "FR-038-AC-511")]
    #[test]
    fn profile_fault_contexts_are_reserved_or_stopped_by_the_storage_bound() {
        use super::super::stage_storage::Path;
        let node: CheckedNodeId = serde_json::from_value(id('a')).unwrap();
        let body = Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(7)
            .key("body");
        for (code, cause, at) in [
            (
                CheckedPackageRefusalCode::UnknownProfile,
                CheckedPackageRefusalCause::UnsupportedSelection,
                body.key("operation").key("laws").index(0).key("definition"),
            ),
            (
                CheckedPackageRefusalCode::UnknownProfile,
                CheckedPackageRefusalCause::WrongSelectionRole,
                body.key("operation").key("laws").index(0).key("definition"),
            ),
            (
                CheckedPackageRefusalCode::InvalidPackage,
                CheckedPackageRefusalCause::OperationMemberMismatch,
                body,
            ),
        ] {
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let run = |limit| {
                let storage = filament_exact::StorageBudget::new(
                    filament_exact::StorageClass::Workspace,
                    limit,
                );
                let result = temporal_fault(
                    &mut ReadContext::bounded(&bounds, &storage),
                    7,
                    code,
                    cause,
                    at,
                    &node,
                );
                (result, storage)
            };
            let (result, storage) = run(u64::MAX);
            let ValidationFailure::Refused(refusal) = &result else {
                panic!("profile fault")
            };
            assert_eq!(refusal.code, code);
            assert_eq!(refusal.cause, Some(cause));
            assert_eq!(refusal.loci[0].path.as_ref().unwrap(), &at.build());
            // The refusal holds its diagnostic's live storage until dropped.
            assert!(storage.live() > 0);
            let needed = smallest_unstopped(|limit| is_storage_failure(&run(limit).0));
            assert!(needed > 0);
            assert_eq!(run(needed).0, result);
            drop(result);
            assert_eq!(storage.live(), 0);
            let (short, storage) = run(needed - 1);
            assert!(is_storage_failure(&short), "{short:?}");
            assert_eq!(storage.live(), 0);
        }
    }

    fn id(fill: char) -> Value {
        json!({ "package": "test/temporal", "path": [fill.to_string()], "ordinal": 0 })
    }

    #[trace("TC-048", "FR-038-AC-22")]
    #[test]
    fn tc_048_diagnostic_reference_requires_a_closed_term() {
        let target: CheckedNodeId = serde_json::from_value(id('a')).expect("target");
        let refused = |value: &Value| {
            let json = CheckedJson::from_serializable(value).expect("document");
            references_refused_node(
                TermNode::of(&json),
                |node| node == &target,
                &mut unbounded_context(),
            )
            .ok()
        };
        let reference = json!({"term": "reference", "target": id('a')});
        assert_eq!(refused(&reference), Some(true));

        let extra = json!({"term": "reference", "target": id('a'), "members": []});
        assert_eq!(refused(&extra), Some(false));
        // Below an aggregate and a binding, and a different target.
        let nested = json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "n", "value": reference}
        ]});
        assert_eq!(refused(&nested), Some(true));
        assert_eq!(
            refused(&json!({"term": "reference", "target": id('b')})),
            Some(false)
        );
    }

    /// The diagnostic reference walk reserves its stack and each target ID
    /// before making them: the smallest sufficient bound admits and one byte
    /// below stops with the storage bound, leaving nothing live
    /// (FR-038-AC-504).
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn diagnostic_reference_walk_reserves_live_storage_before_allocating() {
        let reference = json!({"term": "reference", "target": id('a')});
        let value = json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "n", "value": reference.clone()},
            reference,
            {"term": "reference", "target": id('b')},
        ]});
        let json = CheckedJson::from_serializable(&value).expect("document");
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let run = |limit: u64| {
            let storage =
                filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, limit);
            let walked = {
                let mut cx = ReadContext::bounded(&bounds, &storage);
                references_refused_node(TermNode::of(&json), |_| false, &mut cx)
            };
            (walked, storage.live())
        };
        let (walked, live_after) = run(u64::MAX);
        assert_eq!(walked.ok(), Some(false));
        assert_eq!(live_after, 0, "the walk's stack and IDs are scratch");
        let needed =
            smallest_unstopped(|limit| run(limit).0.as_ref().is_err_and(is_storage_failure));
        assert!(needed > 0);
        assert_eq!(
            run(needed).0.ok(),
            Some(false),
            "the smallest sufficient bound admits"
        );
        let (short, live_after) = run(needed - 1);
        assert!(short.as_ref().is_err_and(is_storage_failure), "{short:?}");
        assert_eq!(live_after, 0);
    }

    /// FR-038-AC-97: an interval bound is an integer string of unbounded size,
    /// ordered as the integer it spells and never as text.
    #[trace("TC-048", "FR-038-AC-97")]
    #[test]
    fn tc_048_interval_bounds_are_integer_strings_ordered_as_unbounded_integers() {
        for admitted in ["0", "3", "10", "-1", "18446744073709551617"] {
            assert!(IntegerString::parse(admitted).is_some(), "{admitted}");
        }
        for refused in ["1.5", "01", "+1", "", "3x", "-0", "--1", "-", " 1", "1 "] {
            assert!(IntegerString::parse(refused).is_none(), "{refused:?}");
        }
        let int = |text: &str| IntegerString::parse(text).expect("an integer string");
        for (lower, upper) in [
            ("9", "10"),
            ("0", "3"),
            ("-1", "0"),
            ("-10", "-9"),
            ("-5", "-2"),
            ("18446744073709551616", "18446744073709551617"),
            ("99999999999999999999", "100000000000000000000"),
        ] {
            assert!(int(lower) < int(upper), "{lower} < {upper}");
            assert!(int(upper) > int(lower), "{upper} > {lower}");
        }
        assert!(int("3") == int("3"));
    }

    fn lock() -> CheckedPackageLockV2 {
        CheckedPackageLockV2 {
            sources: Vec::new(),
            edition: CheckedSelection {
                role: CheckedSelectionRole::Edition,
                definition: CheckedArtifactRef {
                    authority: Box::from("test"),
                    identity: Box::from("test"),
                },
            },
            profile_selections: Vec::new(),
            definition_selections: Vec::new(),
            required_features: Vec::new(),
            dependency_selections: Vec::new(),
            refinement_internals: None,
            dependency_clock_selections: None,
        }
    }

    /// The clause graph: node 0 the clause over node 1 (a parameter) and node 2
    /// (a formula), with `dependencies` as its wire names them.
    fn clause_graph(dependencies: &[char]) -> Vec<CheckedSemanticNodeV2> {
        let node = |fill: char, tag: &str, form: &str, dependencies: &[char], body: Value| {
            serde_json::from_value::<CheckedSemanticNodeV2>(json!({
                "node_id": id(fill),
                "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": tag, "semantic_form": form, "semantic_type": id('9'),
                "dependencies": dependencies.iter().map(|fill| id(*fill)).collect::<Vec<_>>(),
                "occurrences": [], "body": body,
            }))
            .expect("a well-formed test node")
        };
        let application = |operator: &str, identity: &str, laws: Value, arguments: Value| {
            json!({
                "term": "application", "operator": operator,
                "operation": {"identity": identity, "laws": laws, "mode": null,
                              "member": null, "leaves": []},
                "result_type": id('9'), "arguments": arguments,
            })
        };
        let empty = json!({"term": "aggregate", "members": []});
        let reference = |fill: char| json!({"term": "reference", "target": id(fill)});
        vec![
            node(
                '0',
                "temporal",
                "temporal_clause",
                dependencies,
                application(
                    "temporal",
                    "filament.op.temporal.clause",
                    json!([{"role": "temporal_profile", "definition": {
                        "authority": "agent-ix",
                        "identity": "filament.temporal.event-position.false-extension/v1"}}]),
                    json!([
                        reference('1'),
                        {"term": "literal", "type": id('3'), "value_kind": "text", "value": "c"},
                        empty, empty, empty,
                        reference('2'),
                    ]),
                ),
            ),
            node(
                '1',
                "value",
                "parameter",
                &[],
                json!({"term": "aggregate", "members": []}),
            ),
            node(
                '2',
                "temporal",
                "formula",
                &[],
                application(
                    "temporal_formula",
                    "filament.op.temporal.true",
                    json!([]),
                    json!([]),
                ),
            ),
        ]
    }

    fn step(nodes: &[CheckedSemanticNodeV2]) -> Result<(), ValidationFailure> {
        let package_lock = lock();
        let kinds: Vec<CheckedNodeKind> = nodes
            .iter()
            .map(|node| {
                let tag = CheckedNodeTag::from_wire(&node.node_tag).expect("test node tag");
                CheckedNodeKind::decode(tag, &node.semantic_form).expect("test node form")
            })
            .collect();
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let terms: Vec<_> = nodes
            .iter()
            .map(|node| {
                Some(
                    CheckedTerm::decode_admitted(&node.body.to_value())
                        .expect("closed temporal fixture"),
                )
            })
            .collect();
        validate_temporal(
            &terms,
            nodes,
            &kinds,
            &index,
            &ModelOwners::default(),
            TemporalContext {
                catalog: crate::checked_package::v2::operation_catalog::operation_catalog(),
                lock: &package_lock,
                diagnostics: &[],
                bindings: None,
                bindings_validated: true,
                claim_names: None,
            },
            &mut unbounded_context(),
        )
    }

    /// Placement borrows terms and reserves the walker's storage before growth.
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn temporal_placement_reserves_only_walker_storage() {
        let nodes = clause_graph(&['1', '2']);
        let kinds: Vec<_> = nodes
            .iter()
            .map(|node| {
                let tag = CheckedNodeTag::from_wire(&node.node_tag).expect("node tag");
                CheckedNodeKind::decode(tag, &node.semantic_form).expect("node form")
            })
            .collect();
        let terms: Vec<_> = nodes
            .iter()
            .map(|node| {
                Some(
                    CheckedTerm::decode_admitted(&node.body.to_value())
                        .expect("closed temporal fixture"),
                )
            })
            .collect();
        let index: GraphIndex<'_> = nodes
            .iter()
            .enumerate()
            .map(|(at, node)| (&node.node_id, at))
            .collect();
        let owners = ModelOwners::default();
        let graph = StepGraph {
            nodes: &nodes,
            kinds: &kinds,
            index: &index,
            owners: &owners,
            structural_keys: &[],
        };
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let run = |limit| {
            let storage =
                filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, limit);
            let result = placement_defect(
                0,
                &graph,
                &terms,
                &mut ReadContext::bounded(&bounds, &storage),
            );
            (result, storage.live())
        };
        let (result, live_after) = run(u64::MAX);
        assert!(
            matches!(result, Ok(None)),
            "valid clause has no placement defect"
        );
        assert_eq!(live_after, 0, "the walker's storage is released");
        let needed =
            smallest_unstopped(|limit| run(limit).0.as_ref().is_err_and(is_storage_failure));
        assert!(needed > 0, "placement reserves walker storage");
        assert!(matches!(run(needed).0, Ok(None)));
        assert!(
            run(needed - 1).0.as_ref().is_err_and(is_storage_failure),
            "denied walker storage stops placement"
        );
    }

    /// Placement faults reserve their complete owned diagnostic after the walk
    /// releases the caller's read context, before building either pointer or node clone.
    #[trace("TC-472", "FR-038-AC-510", "FR-038-AC-511")]
    #[test]
    fn placement_faults_reserve_diagnostics_at_sufficient_short_zero_and_repeated_limits() {
        for route in 0..5 {
            let mut nodes = clause_graph(&['1', '2']);
            match route {
                // A placed class at an ordinary node's root.
                0 => {
                    nodes[0].node_tag = "function".into();
                    nodes[0].semantic_form = "pure_function".into();
                }
                // A temporal node with no application at its root.
                1 => {
                    nodes[0].body = CheckedJson::from_serializable(
                        &json!({"term": "aggregate", "members": []}),
                    )
                    .expect("closed aggregate body");
                }
                // A temporal node holding a different placed class.
                2 => nodes[0].semantic_form = "formula".into(),
                // A forbidden formula or fairness reference reaches Placement::enter.
                3 | 4 => {
                    nodes[0].node_tag = "function".into();
                    nodes[0].semantic_form = "pure_function".into();
                    nodes[0].body = CheckedJson::from_serializable(
                        &json!({"term": "reference", "target": id('2')}),
                    )
                    .expect("closed reference body");
                    if route == 4 {
                        nodes[2].semantic_form = "fairness".into();
                    }
                }
                _ => unreachable!("five placement routes"),
            }
            let kinds: Vec<_> = nodes
                .iter()
                .map(|node| {
                    let tag = CheckedNodeTag::from_wire(&node.node_tag).expect("node tag");
                    CheckedNodeKind::decode(tag, &node.semantic_form).expect("node form")
                })
                .collect();
            let terms: Vec<_> = nodes
                .iter()
                .map(|node| {
                    Some(
                        CheckedTerm::decode_admitted(&node.body.to_value())
                            .expect("closed temporal fixture"),
                    )
                })
                .collect();
            let index: GraphIndex<'_> = nodes
                .iter()
                .enumerate()
                .map(|(position, node)| (&node.node_id, position))
                .collect();
            let owners = ModelOwners::default();
            let graph = StepGraph {
                nodes: &nodes,
                kinds: &kinds,
                index: &index,
                owners: &owners,
                structural_keys: &[],
            };
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let run = |limit| {
                let storage = filament_exact::StorageBudget::new(
                    filament_exact::StorageClass::Workspace,
                    limit,
                );
                let result = placement_defect(
                    0,
                    &graph,
                    &terms,
                    &mut ReadContext::bounded(&bounds, &storage),
                );
                (result, storage)
            };
            let stopped =
                |result: &Result<Option<ValidationFailure>, ValidationFailure>| match result {
                    Err(failure) | Ok(Some(failure)) => is_storage_failure(failure),
                    Ok(None) => false,
                };
            let (result, storage) = run(u64::MAX);
            let Ok(Some(ValidationFailure::Refused(refusal))) = &result else {
                panic!("route {route} must refuse operator placement")
            };
            assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
            assert_eq!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::OperatorIneligible)
            );
            assert_eq!(refusal.locus.as_ref(), Some(&nodes[0].node_id));
            assert_eq!(refusal.loci.len(), 1);
            assert_eq!(
                refusal.loci[0].path.as_ref().unwrap().as_str(),
                "/semantic_graph/nodes/0"
            );
            assert!(
                storage.live() > 0,
                "route {route} holds its diagnostic's live storage"
            );
            let needed = smallest_unstopped(|limit| stopped(&run(limit).0));
            assert!(needed > 0);
            assert_eq!(
                run(needed).0,
                result,
                "the smallest sufficient bound retains the complete fault"
            );
            drop(result);
            assert_eq!(storage.live(), 0);
            for limit in [needed - 1, 0] {
                let (stopped_result, storage) = run(limit);
                assert!(stopped(&stopped_result), "{stopped_result:?}");
                assert_eq!(storage.live(), 0);
                let (repeated, repeated_storage) = run(limit);
                assert_eq!(
                    repeated, stopped_result,
                    "the same allowance retains its first stop"
                );
                assert_eq!(repeated_storage.live(), 0);
            }
        }
    }

    /// FR-038-AC-103: an `over` that names no declared dependency of its clause
    /// refuses `missing_declaration`/`missing-name` at the clause node, and one
    /// that does admits. (A package read cannot reach this: the application
    /// dependency join makes every referenced node a dependency first.)
    #[trace("TC-048", "FR-038-AC-103")]
    #[test]
    fn tc_048_an_over_outside_the_clauses_dependencies_is_a_missing_name() {
        assert!(step(&clause_graph(&['1', '2'])).is_ok());
        let nodes = clause_graph(&['2']);
        let Err(ValidationFailure::Refused(refusal)) = step(&nodes) else {
            panic!("an over outside the dependencies refuses");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
        assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
        assert_eq!(
            refusal.loci[0].path.as_ref().map(JsonPointer::as_str),
            Some("/semantic_graph/nodes/0/body/arguments/0")
        );
        // The path is on the argument and the locus is the target (a node that
        // is no declared dependency).
        assert_eq!(refusal.locus.as_ref(), Some(&nodes[1].node_id));
    }
}
