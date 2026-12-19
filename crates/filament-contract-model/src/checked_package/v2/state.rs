//! The state step of the reader order (FSpec FR-341 and FR-342): after the
//! frame step and before the operation step, the reader checks, each in
//! ascending structural node-id order,
//!
//! 1. the placement of every `filament.op.state.clause` and
//!    `filament.op.state.transition` application: the body root of its matching
//!    state node and nowhere else, else
//!    `ill_typed`/`operator-ineligible` at the node that holds it;
//! 2. every `state`/`operation_anchor` node: its `context` and `frame`
//!    targets, the three `semantic_type`s, its operation name, and any scoped
//!    deletion parameters; then, once every anchor's own joins hold, that no
//!    two anchors share a (`context`, `operation`) pair;
//! 3. every `state`/`state_clause` node: its anchor, its parameters, then its
//!    signature;
//! 4. every `state`/`transition` node: anchor, subject, inputs, clauses and
//!    uniqueness,
//!
//! and reports the first defect.
//!
//! An operation name resolves through the selected domain package when the
//! anchor's context is a model declaration node, the scope FR-038's
//! "Model-owned members" gives the resolution, and the clause signature is
//! then checked against the resolved operation's parameters and result. A
//! context that carries its own `declaration` is declared by this package's
//! source and names no member in its body: its operation name and the
//! parameters past `self` are not resolved against any domain package.
//!
//! The body shapes themselves were checked by the graph-shape stage
//! (`structural`); a body that no longer parses here refuses as that stage
//! would.

use super::frame::{join, read_frame_body, DeletesScopedEntry, ModifiesEntry, StepGraph};
use super::graph_storage::{first_repeat, GraphIndex};
use super::model_members::{
    MemberKind, MemberType, ModelOwners, ModelRefusal, OperationDecl, Owner, Resolved,
};
use super::read_charge::{ReadStorage as _, WalkScratch};
use super::stage_storage::{node_path, refuse_at, Path, Position};
use super::structural::{
    reference_type_target_ref, typed_anchor_body, typed_clause_body, typed_parameter_binding,
    typed_reference, typed_transition_body, AnchorBody, TransitionBody,
};
use super::{
    ApplicationOperator, CheckedNodeKind, CheckedTerm, CompositeTypeForm, ExecutionPoint,
    ExpressionForm, ModelForm, RawSemanticNodeV2 as CheckedSemanticNodeV2, ReadContext,
    ScalarTypeForm, StateClauseKind, StateForm, TermNode, ValueForm,
};
use crate::checked_package::common::{Step, Trail, ValidationFailure};
use crate::checked_package::shared::{
    CheckedNodeId, CheckedPackageRefusalCause, CheckedPackageRefusalCode,
};
use crate::checked_package::terms::{At, Cursor};
use filament_walk::{Children, Walk};
use ix_trace_rs::implements;
use std::ops::ControlFlow;

pub(super) struct ImportedSource {
    pub(super) position: usize,
    authority: Box<str>,
    clause: Box<str>,
    bytes: u64,
}

pub(super) fn release_imported_sources(sources: Vec<ImportedSource>, cx: &mut ReadContext) {
    let bytes = sources.iter().fold(
        sources
            .capacity()
            .saturating_mul(std::mem::size_of::<ImportedSource>()),
        |bytes, source| {
            bytes
                .saturating_add(source.authority.len())
                .saturating_add(source.clause.len())
        },
    );
    drop(sources);
    super::read_charge::ReadStorage::release(cx, bytes as u64);
}

fn frame_work(
    cx: &mut ReadContext,
    frame_position: usize,
    amount: u64,
) -> Result<(), ValidationFailure> {
    let path = super::stage_storage::Path::root()
        .key("semantic_graph")
        .key("nodes")
        .index(frame_position)
        .key("body");
    let site = super::natural::site(cx, path);
    super::natural::work_at(cx, site, amount)
}

/// The state step. See the module documentation for the order.
#[implements("FSpec-FR-341-AC-23", "FSpec-FR-341-AC-24")]
pub(super) fn validate_state(
    nodes: &[CheckedSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    terms: &[Option<CheckedTerm>],
    index: &GraphIndex<'_>,
    structural_keys: &[std::sync::Arc<CheckedNodeId>],
    owners: &ModelOwners<'_>,
    cx: &mut ReadContext,
) -> Result<Vec<ImportedSource>, ValidationFailure> {
    let graph = StepGraph {
        nodes,
        kinds,
        index,
        owners,
        structural_keys: &[],
    };
    validate_placement(&graph, cx)?;
    let anchor_count = graph
        .each(CheckedNodeKind::State(StateForm::OperationAnchor))
        .count();
    cx.at_node(0, "state");
    let mut anchors = cx.vec(anchor_count)?;
    for (position, node) in graph.each(CheckedNodeKind::State(StateForm::OperationAnchor)) {
        cx.at_node(position, "state");
        let body = terms
            .get(position)
            .and_then(Option::as_ref)
            .and_then(typed_anchor_body)
            .ok_or_else(|| shape_refusal(cx, node, position))?;
        check_anchor(node, position, &body, &graph, cx)?;
        anchors.push((position, node, body));
    }
    cx.at_node(0, "state");
    if let Some(repeat) = first_repeat(
        anchors
            .iter()
            .map(|(_, _, body)| (body.context, body.operation, body.execution_point)),
        cx,
    )? {
        let (position, node, _) = &anchors[repeat];
        return Err(refuse_at(
            cx,
            CheckedPackageRefusalCode::AmbiguousDeclaration,
            Some(CheckedPackageRefusalCause::AmbiguousName),
            node_path(*position),
            &node.node_id,
        ));
    }
    for (position, node) in graph.each(CheckedNodeKind::State(StateForm::StateClause)) {
        cx.at_node(position, "state");
        check_clause(node, position, terms, &graph, structural_keys, cx)?;
    }
    let imported_sources = validate_imported_clauses(terms, &graph, cx)?;
    // A transition whose anchor and subject repeat an earlier one's refuses
    // after its own checks and before the next transition's: the repeat is
    // found over the keys of the transitions that read, then met in order.
    let transition_count = graph
        .each(CheckedNodeKind::State(StateForm::Transition))
        .count();
    cx.at_node(0, "state");
    let mut keys = cx.vec(transition_count)?;
    for (position, _) in graph.each(CheckedNodeKind::State(StateForm::Transition)) {
        let Some(body) = terms
            .get(position)
            .and_then(Option::as_ref)
            .and_then(typed_transition_body)
        else {
            break;
        };
        keys.push((body.anchor, body.subject, position));
    }
    let repeated = first_repeat(
        keys.iter().map(|&(anchor, subject, _)| (anchor, subject)),
        cx,
    )?
    .map(|repeat| keys[repeat].2);
    for (position, node) in graph.each(CheckedNodeKind::State(StateForm::Transition)) {
        cx.at_node(position, "state");
        let body = terms
            .get(position)
            .and_then(Option::as_ref)
            .and_then(typed_transition_body)
            .ok_or_else(|| shape_refusal(cx, node, position))?;
        check_transition(node, position, &body, terms, &graph, cx)?;
        if repeated == Some(position) {
            return Err(refuse_at(
                cx,
                CheckedPackageRefusalCode::AmbiguousDeclaration,
                Some(CheckedPackageRefusalCause::AmbiguousName),
                node_path(position),
                &node.node_id,
            ));
        }
    }
    Ok(imported_sources)
}

/// Imported clauses share the ordinary clause/anchor joins and add only
/// selected-model membership at original kind-local authored positions.
#[implements("FSpec-FR-341-AC-23", "FSpec-FR-341-AC-24")]
fn validate_imported_clauses(
    terms: &[Option<CheckedTerm>],
    graph: &StepGraph<'_, '_>,
    cx: &mut ReadContext,
) -> Result<Vec<ImportedSource>, ValidationFailure> {
    let count = graph
        .each(CheckedNodeKind::State(StateForm::StateClause))
        .count();
    let mut rows = cx.vec(count)?;
    let mut sources = cx.vec(0)?;
    for (position, clause) in graph.each(CheckedNodeKind::State(StateForm::StateClause)) {
        cx.at_node(position, "state");
        let Some(body) = terms
            .get(position)
            .and_then(Option::as_ref)
            .and_then(typed_clause_body)
        else {
            continue;
        };
        let Some(authored) = body.imported_position else {
            continue;
        };
        let malformed = |cx: &mut ReadContext| {
            model_refusal(
                cx,
                ModelRefusal::malformed(),
                node_path(position),
                &clause.node_id,
            )
        };
        if !matches!(
            body.clause,
            StateClauseKind::Precondition | StateClauseKind::Postcondition
        ) || body.execution_point.is_some()
        {
            return Err(malformed(cx));
        }
        let Some(anchor) = graph
            .index
            .get(body.anchor)
            .and_then(|&at| terms.get(at))
            .and_then(Option::as_ref)
            .and_then(typed_anchor_body)
        else {
            return Err(malformed(cx));
        };
        if anchor.execution_point.is_some() || graph.owners.owner_by_key(anchor.context).is_none() {
            return Err(malformed(cx));
        }
        if clause.occurrences.len() != 1 || clause.occurrences[0].ordinal != 0 {
            return Err(malformed(cx));
        }
        let Some((context, kind)) = graph.node(anchor.context) else {
            return Err(malformed(cx));
        };
        let Ok(Some((owner, operation))) =
            resolve_operation(context, kind, anchor.operation, graph, cx)?
        else {
            return Err(malformed(cx));
        };
        rows.push((
            (
                owner.package.identity.as_ref(),
                operation.identity.as_ref(),
                body.clause,
            ),
            authored,
            position,
        ));
        let expected = match body.clause {
            StateClauseKind::Precondition => &operation.imported_preconditions,
            StateClauseKind::Postcondition => &operation.imported_postconditions,
            StateClauseKind::Invariant | StateClauseKind::Constraint => {
                return Err(malformed(cx));
            }
        };
        for source in expected {
            frame_work(cx, position, 1)?;
            if source.position == authored {
                frame_work(
                    cx,
                    position,
                    (owner.package.identity.len() as u64)
                        .saturating_add(source.clause.len() as u64),
                )?;
                let retained = ImportedSource {
                    position,
                    authority: cx.boxed_str(&owner.package.identity)?,
                    clause: cx.boxed_str(&source.clause)?,
                    bytes: source.bytes,
                };
                cx.push(&mut sources, retained)?;
                break;
            }
        }
    }
    if let Some(repeat) = first_repeat(rows.iter().map(|row| (row.0, row.1)), cx)? {
        let position = rows[repeat].2;
        return Err(refuse_at(
            cx,
            CheckedPackageRefusalCode::AmbiguousDeclaration,
            Some(CheckedPackageRefusalCause::AmbiguousName),
            node_path(position),
            &graph.nodes[position].node_id,
        ));
    }
    let expected_count = graph
        .owners
        .selected_models()
        .flat_map(|(_, model)| model.object_types.iter())
        .flat_map(|(_, declaring)| &declaring.operations)
        .map(|operation| {
            operation
                .imported_preconditions
                .len()
                .saturating_add(operation.imported_postconditions.len())
        })
        .fold(0_usize, usize::saturating_add);
    let mut expected = cx.vec(expected_count)?;
    for (_, model) in graph.owners.selected_models() {
        for (_, declaring) in model.object_types.iter() {
            for operation in &declaring.operations {
                for (kind, positions) in [
                    (
                        StateClauseKind::Precondition,
                        &operation.imported_preconditions,
                    ),
                    (
                        StateClauseKind::Postcondition,
                        &operation.imported_postconditions,
                    ),
                ] {
                    for source in positions {
                        frame_work(cx, model.root, 1)?;
                        expected.push((
                            (model.identity.as_ref(), operation.identity.as_ref(), kind),
                            source.position,
                            model.root,
                        ));
                    }
                }
            }
        }
    }
    expected.sort_unstable();
    for &(key, authored, position) in &rows {
        frame_work(cx, position, 1)?;
        if expected
            .binary_search_by_key(&(key, authored), |row| (row.0, row.1))
            .is_err()
        {
            return Err(model_refusal(
                cx,
                ModelRefusal::malformed(),
                node_path(position),
                &graph.nodes[position].node_id,
            ));
        }
    }
    rows.sort_unstable_by_key(|row| (row.0, row.1));
    for &(key, authored, model_root) in &expected {
        if rows
            .binary_search_by_key(&(key, authored), |row| (row.0, row.1))
            .is_err()
        {
            return Err(model_refusal(
                cx,
                ModelRefusal::malformed(),
                node_path(model_root),
                &graph.nodes[model_root].node_id,
            ));
        }
    }
    Ok(cx.retained(sources))
}

/// Check imported root coordinates against the actual selected clause text.
/// Generic source-map validation and imported operation joins ran earlier.
#[implements("FSpec-FR-341-AC-25", "FSpec-FR-341-AC-26")]
pub(super) fn validate_imported_sources(
    nodes: &[CheckedSemanticNodeV2],
    sources: &[super::CheckedSourceMapEntry],
    source_index: &super::source_map::ValidatedSources<'_>,
    imported: &[ImportedSource],
    uses: &[super::CheckedUseSemanticLocation],
    index: &GraphIndex<'_>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    use super::use_location_walk::{self as walk, Charge, CheckedUseLocationLocus as Locus};
    if imported.is_empty() {
        return Ok(());
    }
    let mut selected = cx.vec(0)?;
    let mut cost = super::use_locations::Admission { cx };
    for (expected_index, expected) in imported.iter().enumerate() {
        let key = &nodes[expected.position].node_id;
        let original = source_index.find_using(|(id, role, ordinal), original| {
            let at = Locus::Source(original);
            cost.visit(at, 3)?;
            Ok(walk::cmp_ids(id, key, at, &mut cost)?
                .then(role.cmp(&super::CheckedOccurrenceRole::Claim))
                .then(ordinal.cmp(&0)))
        })?;
        if let Some(original) = original {
            for region in 0..sources[original].regions.len() {
                cost.cx
                    .push(&mut selected, (original, region, expected_index))?;
            }
        }
    }
    for row in uses {
        cost.visit(Locus::Root, 1)?;
        if row.root.occurrence != 0
            || row.root.slot != super::CheckedUseLocationSlot::StateCondition
        {
            continue;
        }
        let Some(position) = index.find_using(&row.root.declaration, |position, left, right| {
            walk::cmp_ids(left, right, Locus::Node(position), &mut cost)
        })?
        else {
            continue;
        };
        let mut expected_index = None;
        for (candidate, expected) in imported.iter().enumerate() {
            cost.visit(Locus::Root, 1)?;
            if expected.position == position {
                expected_index = Some(candidate);
                break;
            }
        }
        let Some(expected_index) = expected_index else {
            continue;
        };
        let original = source_index.find_using(|(id, role, ordinal), original| {
            let at = Locus::Source(original);
            cost.visit(at, 3)?;
            Ok(walk::cmp_ids(id, &row.application, at, &mut cost)?
                .then(role.cmp(&row.occurrence.role))
                .then(ordinal.cmp(&row.occurrence.ordinal)))
        })?;
        if let Some(original) = original {
            for (region_index, region) in sources[original].regions.iter().enumerate() {
                if super::temporal_intervals::same(
                    region,
                    &row.region,
                    Locus::Source(original),
                    &mut cost,
                )? {
                    cost.cx
                        .push(&mut selected, (original, region_index, expected_index))?;
                }
            }
        }
    }
    selected.sort_unstable();
    for (source_index, region_index, expected_index) in selected {
        let expected = &imported[expected_index];
        let region = &sources[source_index].regions[region_index];
        let position = expected.position;
        frame_work(
            cost.cx,
            position,
            1_u64
                .saturating_add(region.source.authority.len() as u64)
                .saturating_add(expected.authority.len() as u64)
                .saturating_add(region.source.identity.len() as u64)
                .saturating_add(expected.clause.len() as u64),
        )?;
        if region.source.authority.as_ref() != expected.authority.as_ref()
            || region.source.identity.as_ref() != expected.clause.as_ref()
            || region.end > expected.bytes
        {
            let at = Path::root()
                .key("source_map")
                .index(source_index)
                .key("regions")
                .index(region_index);
            let site = super::stage_storage::Site::new(
                super::PackageReadStage::Graph,
                source_index,
                "imported_operation_source",
                at,
            );
            return Err(super::stage_storage::refuse(
                cost.cx,
                &site,
                super::stage_storage::Refusal::new(CheckedPackageRefusalCode::InvalidPackage, at)
                    .because(CheckedPackageRefusalCause::InvalidValue)
                    .at_node(&nodes[position].node_id),
            ));
        }
    }
    Ok(())
}

/// The graph-shape refusal of a body that is not its form's closed shape.
fn shape_refusal(
    cx: &mut ReadContext,
    node: &CheckedSemanticNodeV2,
    position: usize,
) -> ValidationFailure {
    refuse_at(
        cx,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        node_path(position).key("body"),
        &node.node_id,
    )
}

/// `ill_typed`/`operator-ineligible` at `path`, located at `node`.
fn ineligible<'a>(
    cx: &mut ReadContext,
    node: &'a CheckedSemanticNodeV2,
    path: impl Into<Position<'a>>,
) -> ValidationFailure {
    refuse_at(
        cx,
        CheckedPackageRefusalCode::IllTyped,
        Some(CheckedPackageRefusalCause::OperatorIneligible),
        path,
        &node.node_id,
    )
}

/// A model refusal at `path`, located at `locus`.
fn model_refusal(
    cx: &mut ReadContext,
    refusal: ModelRefusal,
    path: Path<'_>,
    locus: &CheckedNodeId,
) -> ValidationFailure {
    refuse_at(cx, refusal.code, Some(refusal.cause), path, locus)
}

/// Every `filament.op.state.clause` application stands as the body root of a
/// `state`/`state_clause` node.
fn validate_placement(
    graph: &StepGraph<'_, '_>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    for transition in [false, true] {
        for &position in graph.index.values() {
            let (Some(node), Some(&kind)) = (graph.nodes.get(position), graph.kinds.get(position))
            else {
                continue;
            };
            cx.at_node(position, super::graph_storage::node_form(&node.node_tag));
            let steps = [
                Step::Key("semantic_graph"),
                Step::Key("nodes"),
                Step::Index(position),
                Step::Key("body"),
            ];
            let (body, _) = cx.body(position).expect("graph bodies are attached");
            let cx = std::cell::RefCell::new(&mut *cx);
            let release = |bytes| cx.borrow_mut().release(bytes);
            let scratch = WalkScratch::new(&release);
            let charge = |bytes: usize| {
                scratch.charged(bytes, || cx.borrow_mut().reserve_as(bytes as u128, None))
            };
            let cursor = Cursor::charged(&Trail::Base(&steps), &charge)?;
            let root = cursor.root(body, true);
            let mut placement = StateApplicationPlacement {
                node,
                position,
                root_admitted: kind
                    == CheckedNodeKind::State(if transition {
                        StateForm::Transition
                    } else {
                        StateForm::StateClause
                    }),
                transition,
                cursor,
                charge: &charge,
                cx: &cx,
            };
            let mut reservation = PlacementReservation {
                cx: &cx,
                scratch: &scratch,
                failure: None,
            };
            let flow = filament_walk::walk_reserved(&mut placement, root, &mut reservation)
                .map_err(|refusal| {
                    reservation.failure.unwrap_or_else(|| {
                        ValidationFailure::Stopped(filament_exact::Stop::Physical(match refusal {
                            filament_walk::Refusal::Denied { requested } => {
                                filament_exact::PhysicalStop::Capacity {
                                    requested: filament_exact::Needed::from_size(requested as u128),
                                }
                            }
                            filament_walk::Refusal::Allocation { requested } => {
                                filament_exact::PhysicalStop::Allocation {
                                    requested_bytes: requested,
                                }
                            }
                        }))
                    })
                })?;
            if let ControlFlow::Break(failure) = flow {
                return Err(failure);
            }
        }
    }
    Ok(())
}

/// The walk of [`validate_placement`] over one node's body: each term with
/// whether it is the body root. A state clause application nested in a body is
/// refused `malformed_wire` ahead of this step (`flat_wire`); the check here is
/// the body root's.
struct StateApplicationPlacement<'a, 'c, 'b, 'f> {
    node: &'a CheckedSemanticNodeV2,
    position: usize,
    root_admitted: bool,
    transition: bool,
    cursor: Cursor<'a>,
    charge: &'f dyn Fn(usize) -> Result<(), ValidationFailure>,
    cx: &'c std::cell::RefCell<&'c mut ReadContext<'b>>,
}

/// Shares the node's read context with its cursor while reserving walker growth.
struct PlacementReservation<'m, 'b, 's> {
    cx: &'m std::cell::RefCell<&'m mut ReadContext<'b>>,
    scratch: &'s WalkScratch<'s>,
    failure: Option<ValidationFailure>,
}

impl filament_walk::Reservation for PlacementReservation<'_, '_, '_> {
    fn reserve(&mut self, bytes: usize) -> Result<(), filament_walk::Denied> {
        let cx = self.cx;
        self.scratch
            .charged(bytes, || {
                cx.borrow_mut().reserve_as(bytes as u128, Some("walk"))
            })
            .map_err(|failure| {
                self.failure = Some(failure);
                filament_walk::Denied
            })
    }
}

impl<'a> Walk for StateApplicationPlacement<'a, '_, '_, '_> {
    type Node = At<'a, bool, TermNode<'a>>;
    type Frame = ();
    type Stop = ValidationFailure;

    fn enter(
        &mut self,
        node: At<'a, bool, TermNode<'a>>,
        children: &mut Children<'_, At<'a, bool, TermNode<'a>>>,
    ) -> ControlFlow<ValidationFailure> {
        if let Err(failure) = self.cursor.enter_charged(&node, self.charge) {
            return ControlFlow::Break(failure);
        }
        let application = node.value.view().is_some_and(|view| {
            let super::TermView::Application { operation, .. } = view else {
                return false;
            };
            let identity = operation.get("identity").and_then(TermNode::as_str);
            identity
                == Some(if self.transition {
                    "filament.op.state.transition"
                } else {
                    "filament.op.state.clause"
                })
        });
        if application && !(node.extra && self.root_admitted) {
            let mut cx = self.cx.borrow_mut();
            let failure = if node.extra {
                ineligible(&mut cx, self.node, node_path(self.position))
            } else {
                ineligible(&mut cx, self.node, self.cursor.trail())
            };
            return ControlFlow::Break(failure);
        }
        children.extend(node.value.subterms().map(|subterm| {
            self.cursor
                .term_subterm(subterm.value, subterm.key, subterm.index, false)
        }));
        ControlFlow::Continue(())
    }

    fn exit(&mut self, (): ()) -> ControlFlow<ValidationFailure> {
        ControlFlow::Continue(())
    }
}

fn is_operation_context(kind: CheckedNodeKind) -> bool {
    matches!(
        kind,
        CheckedNodeKind::Model(
            ModelForm::ObjectType | ModelForm::StateMachine | ModelForm::Process
        )
    )
}

/// A resolved operation and its owner, `None` for a context that is not a
/// model declaration node, or the refusal FR-342's operation check
/// determines.
pub(super) type OperationResolution<'m> =
    Result<Option<(Owner<'m>, &'m OperationDecl)>, ModelRefusal>;

/// The operation a model-owned context declares under `name`: `Ok(None)`
/// when the context is not a model declaration node, else the owner and
/// the operation, or the refusal FR-342's operation check determines.
#[implements("FR-040-AC-7", "FR-040-AC-40")]
pub(super) fn resolve_operation<'m, Body: super::model_members::EmptyAggregateBody>(
    context: &super::CheckedSemanticNodeV2<Body>,
    context_kind: CheckedNodeKind,
    name: &str,
    graph: &StepGraph<'_, 'm, Body>,
    cx: &mut ReadContext,
) -> Result<OperationResolution<'m>, ValidationFailure> {
    if !graph
        .owners
        .is_model_declaration_node(context, context_kind.tag())
    {
        return Ok(Ok(None));
    }
    Ok(
        match graph
            .owners
            .resolve_member(context, MemberKind::Operation, name, cx)?
        {
            Ok((owner, Resolved::Operation(operation))) => {
                let declared = owner.object_type().is_some_and(|object| {
                    object
                        .operations
                        .iter()
                        .any(|own| std::ptr::eq(own, operation))
                });
                if declared {
                    Ok(Some((owner, operation)))
                } else {
                    Err(ModelRefusal::malformed())
                }
            }
            Ok((_, Resolved::Field(_))) => Err(ModelRefusal::missing_name()),
            Err(refusal) if refusal == ModelRefusal::ineligible() => {
                Err(ModelRefusal::missing_name())
            }
            Err(refusal) => Err(refusal),
        },
    )
}

/// FR-342's checks over one anchor: context, frame, types, operation, scoped deletes.
#[implements("FR-040-AC-7", "FR-040-AC-40")]
fn check_anchor(
    anchor: &CheckedSemanticNodeV2,
    position: usize,
    body: &AnchorBody<'_>,
    graph: &StepGraph<'_, '_>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let target_at = |member: usize| node_path(position).key("body").key("members").index(member);
    let (context, context_kind) =
        join(anchor, body.context, is_operation_context, graph).map_err(|refusal| {
            model_refusal(
                cx,
                refusal,
                target_at(0).key("value").key("target"),
                body.context,
            )
        })?;
    let (frame, _) = join(
        anchor,
        body.frame,
        |kind| kind == CheckedNodeKind::State(StateForm::Frame),
        graph,
    )
    .map_err(|refusal| {
        model_refusal(
            cx,
            refusal,
            target_at(2).key("value").key("target"),
            body.frame,
        )
    })?;
    if anchor.semantic_type != *body.context || frame.semantic_type != *body.context {
        return Err(model_refusal(
            cx,
            ModelRefusal::malformed(),
            node_path(position),
            &anchor.node_id,
        ));
    }
    match resolve_operation(context, context_kind, body.operation, graph, cx)? {
        Ok(None) => {}
        Ok(Some((owner, operation))) => {
            let frame_position = *graph
                .index
                .get(body.frame)
                .ok_or_else(|| shape_refusal(cx, frame, position))?;
            let steps = [
                Step::Key("semantic_graph"),
                Step::Key("nodes"),
                Step::Index(frame_position),
                Step::Key("body"),
            ];
            let (frame_node, row) = cx
                .body(frame_position)
                .ok_or_else(|| shape_refusal(cx, frame, position))?;
            let (frame_body, work) = read_frame_body(frame_node, row, cx, &Trail::Base(&steps))?;
            frame_work(cx, frame_position, work)?;
            for entry in &frame_body.deletes_scoped {
                let name = match entry {
                    DeletesScopedEntry::Receiver => continue,
                    DeletesScopedEntry::Parameter { name } => name,
                };
                let mut present = false;
                for slot in &operation.parameters {
                    frame_work(cx, frame_position, 1)?;
                    if slot.name.as_deref() == Some(name.as_ref())
                        && matches!(
                            owner.package.slot_type_charged(
                                slot,
                                false,
                                &mut super::model_members::Budget::new(
                                    cx,
                                    owner.package.root,
                                    owner.package.bytes
                                ),
                                "member_type"
                            )?,
                            Some(MemberType::Reference(_))
                        )
                    {
                        present = true;
                        break;
                    }
                }
                if !present {
                    return Err(model_refusal(
                        cx,
                        ModelRefusal::missing_name(),
                        node_path(frame_position),
                        &frame.node_id,
                    ));
                }
            }
        }
        Err(refusal) => return Err(model_refusal(cx, refusal, target_at(1), &anchor.node_id)),
    }
    if let Some(point) = &body.execution_point {
        let matches_operation = match point {
            ExecutionPoint::Pre { operation } | ExecutionPoint::Post { operation } => {
                operation.as_ref() == body.operation
            }
            ExecutionPoint::Initialization { .. } | ExecutionPoint::Handler { .. } => false,
        };
        if !matches_operation {
            return Err(model_refusal(
                cx,
                ModelRefusal::malformed(),
                node_path(position),
                &anchor.node_id,
            ));
        }
    }
    Ok(())
}

/// FR-341's checks over one clause: anchor, parameters, signature.
#[implements(
    "FR-040-AC-9",
    "FR-040-AC-40",
    "FSpec-FR-341-AC-5",
    "FSpec-FR-341-AC-27",
    "FSpec-FR-341-AC-28"
)]
fn check_clause(
    clause: &CheckedSemanticNodeV2,
    position: usize,
    terms: &[Option<CheckedTerm>],
    graph: &StepGraph<'_, '_>,
    structural_keys: &[std::sync::Arc<CheckedNodeId>],
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let body = terms
        .get(position)
        .and_then(Option::as_ref)
        .and_then(typed_clause_body)
        .ok_or_else(|| shape_refusal(cx, clause, position))?;
    let arguments_at = node_path(position).key("body").key("arguments");
    let model_clause = matches!(
        body.clause,
        StateClauseKind::Invariant | StateClauseKind::Constraint
    );
    let (anchor, _) = join(
        clause,
        body.anchor,
        |kind| {
            if model_clause {
                is_operation_context(kind)
            } else {
                kind == CheckedNodeKind::State(StateForm::OperationAnchor)
            }
        },
        graph,
    )
    .map_err(|refusal| {
        model_refusal(
            cx,
            refusal,
            arguments_at.index(1).key("target"),
            body.anchor,
        )
    })?;
    let mut parameters = cx.vec(body.parameter_count())?;
    for (index, target) in body.parameters().enumerate() {
        let (parameter, _) = join(
            clause,
            target,
            |kind| kind == CheckedNodeKind::Value(ValueForm::Parameter),
            graph,
        )
        .map_err(|refusal| {
            model_refusal(
                cx,
                refusal,
                arguments_at
                    .index(0)
                    .key("members")
                    .index(index)
                    .key("target"),
                target,
            )
        })?;
        parameters.push(parameter);
    }
    let signature_refusal = |cx: &mut ReadContext| ineligible(cx, clause, arguments_at.index(0));
    // The anchor's context: the anchor itself for an invariant, else the
    // operation anchor's `context`.
    let anchor_body = if model_clause {
        None
    } else {
        let anchor_position = *graph
            .index
            .get(&anchor.node_id)
            .ok_or_else(|| signature_refusal(cx))?;
        Some(
            terms
                .get(anchor_position)
                .and_then(Option::as_ref)
                .and_then(typed_anchor_body)
                .ok_or_else(|| signature_refusal(cx))?,
        )
    };
    let context_id = anchor_body
        .as_ref()
        .map_or(body.anchor, |anchor| anchor.context);
    let self_is_reference = parameters.first().is_some_and(|parameter| {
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
            .and_then(reference_type_target_ref)
            == Some(context_id)
    });
    if !self_is_reference {
        return Err(signature_refusal(cx));
    }
    let Some(anchor_body) = &anchor_body else {
        if parameters.len() != 1 {
            return Err(signature_refusal(cx));
        }
        return check_clause_point(cx, clause, position, &body, None);
    };
    let Some((context, context_kind)) = graph.node(context_id) else {
        return Err(signature_refusal(cx));
    };
    let (owner, operation) =
        match resolve_operation(context, context_kind, anchor_body.operation, graph, cx)? {
            Ok(Some(resolved)) => resolved,
            // A context that is not a model declaration node: nothing past
            // `self` is resolved.
            Ok(None) => {
                return check_clause_point(cx, clause, position, &body, Some(anchor_body));
            }
            Err(_) => return Err(signature_refusal(cx)),
        };
    let result = operation
        .result
        .as_ref()
        .filter(|_| body.clause == StateClauseKind::Postcondition);
    let expected = result.into_iter().chain(&operation.parameters);
    let mut bound = parameters.get(1..).unwrap_or_default().iter();
    for slot in expected {
        let Some(slot_type) = owner.package.slot_type_charged(
            slot,
            false,
            &mut super::model_members::Budget::new(cx, owner.package.root, owner.package.bytes),
            "member_type",
        )?
        else {
            return Err(signature_refusal(cx));
        };
        if slot_type.is_clock_only(&mut super::model_members::Budget::new(
            cx,
            owner.package.root,
            owner.package.bytes,
        ))? {
            continue;
        }
        let parameter = bound.next().ok_or_else(|| signature_refusal(cx))?;
        let expected = slot_type
            .node_id_in(
                &clause.node_id.package,
                &mut super::model_members::Budget::new(cx, owner.package.root, owner.package.bytes),
            )?
            .ok_or_else(|| {
                refuse_at(
                    cx,
                    CheckedPackageRefusalCode::InvalidSemanticGraph,
                    None,
                    arguments_at.index(0),
                    &clause.node_id,
                )
            })?;
        let actual = graph
            .index
            .get(&parameter.semantic_type)
            .and_then(|&position| structural_keys.get(position))
            .map(std::sync::Arc::as_ref);
        let same = match actual {
            Some(actual) => cx.compare_ids(actual, &expected)? == std::cmp::Ordering::Equal,
            None => false,
        };
        if !same {
            return Err(signature_refusal(cx));
        }
    }
    if bound.next().is_some() {
        return Err(signature_refusal(cx));
    }
    check_clause_point(cx, clause, position, &body, Some(anchor_body))
}

/// Applicability and clause-anchor agreement follow signature validation.
fn check_clause_point(
    cx: &mut ReadContext,
    clause: &CheckedSemanticNodeV2,
    position: usize,
    body: &super::structural::ClauseBody,
    anchor: Option<&AnchorBody<'_>>,
) -> Result<(), ValidationFailure> {
    let valid = match (&body.execution_point, anchor) {
        (None, None) => true,
        (Some(ExecutionPoint::Initialization { .. } | ExecutionPoint::Handler { .. }), None) => {
            true
        }
        (Some(_), None) => false,
        (point, Some(anchor)) => {
            let applicable = match point {
                None => true,
                Some(ExecutionPoint::Pre { operation } | ExecutionPoint::Post { operation }) => {
                    operation.as_ref() == anchor.operation
                }
                Some(ExecutionPoint::Initialization { .. } | ExecutionPoint::Handler { .. }) => {
                    false
                }
            };
            applicable && point == &anchor.execution_point
        }
    };
    if valid {
        Ok(())
    } else {
        Err(model_refusal(
            cx,
            ModelRefusal::malformed(),
            node_path(position),
            &clause.node_id,
        ))
    }
}

/// The target locus of one transition input.
fn input_at(position: usize, index: usize) -> Path<'static> {
    node_path(position)
        .key("body")
        .key("arguments")
        .index(2)
        .key("value")
        .key("members")
        .index(index)
        .key("target")
}

/// Recognize the receiver parameter's exact wire spelling at the state intake boundary.
#[ix_trace_rs::string_edge]
fn is_self_parameter(name: &str, level: &str) -> bool {
    name == "self" && level == "0"
}

/// FR-341's ordered transition joins, after every anchor and clause has passed.
fn check_transition(
    transition: &CheckedSemanticNodeV2,
    position: usize,
    body: &TransitionBody,
    terms: &[Option<CheckedTerm>],
    graph: &StepGraph<'_, '_>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let target_at = |index: usize| {
        node_path(position)
            .key("body")
            .key("arguments")
            .index(index)
            .key("value")
            .key("target")
    };
    let (anchor, _) = join(
        transition,
        body.anchor,
        |kind| kind == CheckedNodeKind::State(StateForm::OperationAnchor),
        graph,
    )
    .map_err(|refusal| model_refusal(cx, refusal, target_at(0), body.anchor))?;
    let anchor_position = *graph
        .index
        .get(body.anchor)
        .ok_or_else(|| shape_refusal(cx, anchor, position))?;
    let anchor_body = terms
        .get(anchor_position)
        .and_then(Option::as_ref)
        .and_then(typed_anchor_body)
        .ok_or_else(|| shape_refusal(cx, anchor, anchor_position))?;
    if anchor_body.execution_point.is_some() {
        return Err(model_refusal(
            cx,
            ModelRefusal::malformed(),
            target_at(0),
            body.anchor,
        ));
    }

    let (subject, _) = join(
        transition,
        body.subject,
        |kind| kind == CheckedNodeKind::Expression(ExpressionForm::Query),
        graph,
    )
    .map_err(|refusal| model_refusal(cx, refusal, target_at(1), body.subject))?;
    let subject_position = *graph
        .index
        .get(body.subject)
        .ok_or_else(|| shape_refusal(cx, subject, position))?;
    let malformed_subject = |cx: &mut ReadContext| {
        model_refusal(cx, ModelRefusal::malformed(), target_at(1), body.subject)
    };
    let Some(CheckedTerm::Application {
        operator: ApplicationOperator::Query,
        operation: project,
        result_type: subject_result,
        arguments,
        ..
    }) = terms.get(subject_position).and_then(Option::as_ref)
    else {
        return Err(malformed_subject(cx));
    };
    if project.identity() != Some("filament.op.record.project")
        || project.member_text("kind") != Some("field")
    {
        return Err(malformed_subject(cx));
    }
    let Some(field_name) = project.member_text("name") else {
        return Err(malformed_subject(cx));
    };
    let Some(declaring) = project.member_key("declaration") else {
        return Err(malformed_subject(cx));
    };
    let [receiver] = arguments.as_slice() else {
        return Err(malformed_subject(cx));
    };
    let Some(deref_id) = typed_reference(receiver) else {
        return Err(malformed_subject(cx));
    };
    let Some((deref, CheckedNodeKind::Expression(ExpressionForm::Deref))) = graph.node(deref_id)
    else {
        return Err(malformed_subject(cx));
    };
    let Some(deref_position) = graph.index.get(deref_id).copied() else {
        return Err(malformed_subject(cx));
    };
    let Some(CheckedTerm::Application {
        operator: ApplicationOperator::Deref,
        operation: deref_operation,
        arguments: deref_arguments,
        ..
    }) = terms.get(deref_position).and_then(Option::as_ref)
    else {
        return Err(malformed_subject(cx));
    };
    if deref_operation.identity() != Some("filament.op.model.deref")
        || deref.semantic_type != *anchor_body.context
    {
        return Err(malformed_subject(cx));
    }
    let [receiver] = deref_arguments.as_slice() else {
        return Err(malformed_subject(cx));
    };
    let Some(self_id) = typed_reference(receiver) else {
        return Err(malformed_subject(cx));
    };
    let Some((self_node, CheckedNodeKind::Value(ValueForm::Parameter))) = graph.node(self_id)
    else {
        return Err(malformed_subject(cx));
    };
    let self_position = *graph
        .index
        .get(self_id)
        .ok_or_else(|| malformed_subject(cx))?;
    let is_self = terms
        .get(self_position)
        .and_then(Option::as_ref)
        .and_then(|term| typed_parameter_binding(term, &|id| graph.node(id).map(|(_, kind)| kind)))
        .is_some_and(|(name, level)| is_self_parameter(name, level));
    if !is_self
        || graph
            .index
            .get(&self_node.semantic_type)
            .filter(|&&at| {
                graph.kinds.get(at)
                    == Some(&CheckedNodeKind::CompositeType(
                        CompositeTypeForm::Reference,
                    ))
            })
            .and_then(|&at| terms.get(at))
            .and_then(Option::as_ref)
            .and_then(reference_type_target_ref)
            != Some(anchor_body.context)
    {
        return Err(malformed_subject(cx));
    }
    let Some((context, context_kind)) = graph.node(anchor_body.context) else {
        return Err(malformed_subject(cx));
    };
    let (owner, operation) =
        match resolve_operation(context, context_kind, anchor_body.operation, graph, cx)? {
            Ok(Some(value)) => value,
            _ => return Err(malformed_subject(cx)),
        };
    let field_type =
        match graph
            .owners
            .resolve_member(context, MemberKind::Field, field_name, cx)?
        {
            Ok((field_owner, Resolved::Field(field))) => {
                let declared = graph
                    .node(declaring)
                    .and_then(|(node, _)| graph.owners.recover(node).ok())
                    .is_some_and(|declaring_owner| {
                        declaring_owner.package.identity == field_owner.package.identity
                            && field
                                .identity
                                .strip_prefix(declaring_owner.node)
                                .and_then(|rest| rest.strip_prefix('/'))
                                == Some(field_name)
                    });
                if !declared {
                    return Err(malformed_subject(cx));
                }
                field_owner.package.field_type_charged(
                    field.declaration,
                    &mut super::model_members::Budget::new(
                        cx,
                        field_owner.package.root,
                        field_owner.package.bytes,
                    ),
                    "member_type",
                )?
            }
            _ => return Err(malformed_subject(cx)),
        };
    if field_type != Some(MemberType::Boolean) {
        return Err(ineligible(cx, transition, node_path(position)));
    }
    let frame_position = *graph
        .index
        .get(anchor_body.frame)
        .ok_or_else(|| malformed_subject(cx))?;
    graph
        .nodes
        .get(frame_position)
        .ok_or_else(|| malformed_subject(cx))?;
    let steps = [
        Step::Key("semantic_graph"),
        Step::Key("nodes"),
        Step::Index(frame_position),
        Step::Key("body"),
    ];
    let (frame_node, row) = cx
        .body(frame_position)
        .ok_or_else(|| malformed_subject(cx))?;
    let (frame_body, work) = read_frame_body(frame_node, row, cx, &Trail::Base(&steps))?;
    frame_work(cx, frame_position, work)?;
    if !frame_body.modifies.iter().any(|entry| matches!(entry, ModifiesEntry::Field { declaration, name, .. } if declaration == declaring && name.as_ref() == field_name)) {
        return Err(malformed_subject(cx));
    }
    if subject_result != &subject.semantic_type
        || graph.node(&subject.semantic_type).map(|(_, kind)| kind)
            != Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean))
    {
        return Err(ineligible(cx, transition, node_path(position)));
    }

    let mut actual_inputs = cx.vec(body.input_count())?;
    for (slot, target) in body.inputs().enumerate() {
        let (parameter, _) = join(
            transition,
            target,
            |kind| kind == CheckedNodeKind::Value(ValueForm::Parameter),
            graph,
        )
        .map_err(|refusal| model_refusal(cx, refusal, input_at(position, slot), target))?;
        actual_inputs.push(parameter);
    }
    for (index, parameter) in actual_inputs.iter().enumerate() {
        let parameter_position = *graph.index.get(&parameter.node_id).ok_or_else(|| {
            model_refusal(
                cx,
                ModelRefusal::malformed(),
                input_at(position, index),
                &parameter.node_id,
            )
        })?;
        let name = terms
            .get(parameter_position)
            .and_then(Option::as_ref)
            .and_then(|term| {
                typed_parameter_binding(term, &|id| graph.node(id).map(|(_, kind)| kind))
            })
            .map(|(name, _)| name);
        if !name.is_some_and(|name| {
            operation
                .parameters
                .iter()
                .any(|slot| slot.name.as_deref() == Some(name))
        }) {
            return Err(model_refusal(
                cx,
                ModelRefusal::malformed(),
                input_at(position, index),
                &parameter.node_id,
            ));
        }
    }
    if actual_inputs.len() != operation.parameters.len() {
        return Err(ineligible(cx, transition, node_path(position)));
    }
    for (parameter, slot) in actual_inputs.iter().zip(&operation.parameters) {
        let Some(parameter_position) = graph.index.get(&parameter.node_id).copied() else {
            return Err(ineligible(cx, transition, node_path(position)));
        };
        let name = terms
            .get(parameter_position)
            .and_then(Option::as_ref)
            .and_then(|term| {
                typed_parameter_binding(term, &|id| graph.node(id).map(|(_, kind)| kind))
            })
            .map(|(name, _)| name);
        if name != slot.name.as_deref()
            || owner.package.slot_type_charged(
                slot,
                false,
                &mut super::model_members::Budget::new(cx, owner.package.root, owner.package.bytes),
                "member_type",
            )? != Some(MemberType::Boolean)
            || graph.node(&parameter.semantic_type).map(|(_, kind)| kind)
                != Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean))
        {
            return Err(ineligible(cx, transition, node_path(position)));
        }
    }
    for (slot, target, expected) in [
        (3, body.pre.as_ref(), StateClauseKind::Precondition),
        (4, Some(&body.post), StateClauseKind::Postcondition),
    ] {
        let Some(target) = target else {
            continue;
        };
        let target_path = || {
            if slot == 3 {
                node_path(position)
                    .key("body")
                    .key("arguments")
                    .index(3)
                    .key("value")
                    .key("members")
                    .index(0)
                    .key("target")
            } else {
                target_at(4)
            }
        };
        let (clause, _) = join(
            transition,
            target,
            |kind| kind == CheckedNodeKind::State(StateForm::StateClause),
            graph,
        )
        .map_err(|refusal| model_refusal(cx, refusal, target_path(), target))?;
        let clause_position = *graph
            .index
            .get(target)
            .ok_or_else(|| shape_refusal(cx, clause, position))?;
        let clause_body = terms
            .get(clause_position)
            .and_then(Option::as_ref)
            .and_then(typed_clause_body)
            .ok_or_else(|| model_refusal(cx, ModelRefusal::malformed(), target_path(), target))?;
        let matched_anchor = graph
            .node(clause_body.anchor)
            .and_then(|_| graph.index.get(clause_body.anchor).copied())
            .and_then(|clause_anchor_position| {
                terms
                    .get(clause_anchor_position)
                    .and_then(Option::as_ref)
                    .and_then(typed_anchor_body)
            });
        if clause_body.clause != expected
            || !matched_anchor.is_some_and(|other| {
                other.context == anchor_body.context && other.operation == anchor_body.operation
            })
        {
            return Err(model_refusal(
                cx,
                ModelRefusal::malformed(),
                target_path(),
                target,
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod placement_budget_tests {
    use super::super::{CheckedJson, NativeJoinBudget};
    use super::*;
    use crate::checked_package::common::storage_probe::{is_storage_failure, smallest_unstopped};
    use ix_trace_rs::trace;
    use serde_json::json;

    #[trace("TC-472", "FR-038-AC-511", "FR-038-AC-504")]
    #[test]
    fn placement_cursor_growth_is_reserved_before_allocation() {
        let wire = json!({"term":"aggregate","members":[
            {"term":"aggregate","members":[{"term":"literal","value":null}]}
        ]});
        let body = CheckedJson::from_value(&wire).expect("document");
        let node = CheckedSemanticNodeV2 {
            node_id: super::super::test_support::node_id('a'),
            schema_version: "filament.checked-semantic-graph/v2".into(),
            node_tag: "value".into(),
            semantic_form: "literal".into(),
            semantic_type: super::super::test_support::node_id('b'),
            dependencies: Vec::new(),
            occurrences: Vec::new(),
            recursion_group: None,
            declaration: None,
            owner: None,
            owner_model: None,
            check_mode: None,
            body: body.clone(),
        };
        let run = |limit| {
            let mut budget = NativeJoinBudget::new(u64::MAX, limit);
            let outcome = {
                let mut cx = ReadContext::over(&mut budget);
                cx.at_node(3, "value");
                let cx = std::cell::RefCell::new(&mut cx);
                let release = |bytes| cx.borrow_mut().release(bytes);
                let scratch = WalkScratch::new(&release);
                let charge = |bytes: usize| {
                    scratch.charged(bytes, || cx.borrow_mut().reserve_as(bytes as u128, None))
                };
                let walked = (|| {
                    let steps = [
                        Step::Key("semantic_graph"),
                        Step::Key("nodes"),
                        Step::Index(3),
                        Step::Key("body"),
                    ];
                    let cursor = Cursor::charged(&Trail::Base(&steps), &charge)?;
                    let root = cursor.root(TermNode::of(&body), true);
                    let mut placement = StateApplicationPlacement {
                        node: &node,
                        position: 3,
                        root_admitted: false,
                        transition: false,
                        cursor,
                        charge: &charge,
                        cx: &cx,
                    };
                    let mut reservation = PlacementReservation {
                        cx: &cx,
                        scratch: &scratch,
                        failure: None,
                    };
                    match filament_walk::walk_reserved(&mut placement, root, &mut reservation) {
                        Ok(ControlFlow::Continue(())) => Ok(()),
                        Ok(ControlFlow::Break(failure)) => Err(failure),
                        Err(_) => Err(reservation.failure.expect("storage denial")),
                    }
                })();
                walked
            };
            // The walk's scratch is released when the walk ends, not when the
            // read's storage is dropped.
            let held = budget.read_allocation_mark();
            let storage = budget.storage().clone();
            drop(budget);
            (outcome, storage.live(), held)
        };
        let (outcome, live_after, held) = run(u64::MAX);
        outcome.expect("placement admitted");
        assert_eq!(held, 0, "the walk holds no storage once it ends");
        assert_eq!(live_after, 0, "the cursor's storage is released");
        let needed =
            smallest_unstopped(|limit| run(limit).0.as_ref().is_err_and(is_storage_failure));
        assert!(needed > 0);
        assert!(run(needed).0.is_ok());
        let (short, live_after, _) = run(needed - 1);
        assert!(short.as_ref().is_err_and(is_storage_failure), "{short:?}");
        assert_eq!(live_after, 0);
    }
}

#[cfg(test)]
mod frame_work_storage_tests {
    use super::super::stage_storage::Path;
    use super::super::{
        NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource, PackageReadStage,
    };
    use super::*;
    use ix_trace_rs::trace;

    #[trace("TC-472", "FR-038-AC-508", "FR-038-AC-511")]
    #[test]
    fn frame_work_denials_preserve_amount_path_and_inherited_locus() {
        for (position, amount) in [(0, 1), (23, 1), (23, 7), (1000, 43)] {
            let path = Path::root()
                .key("semantic_graph")
                .key("nodes")
                .index(position)
                .key("body");
            let expected_path = path.build();
            let locus = NativeJoinLocus {
                source: NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, 25),
                form: "declarations",
            };
            let run = |budget: &mut NativeJoinBudget| {
                budget.set_active_locus(Some(locus));
                let mut cx = ReadContext::over(budget);
                cx.at_node(position, "state");
                frame_work(&mut cx, position, amount)
            };
            let mut admitted = NativeJoinBudget::new(amount, 0);
            assert_eq!(run(&mut admitted), Ok(()));
            assert_eq!(admitted.visits(), amount);
            assert_eq!(admitted.storage().live(), 0);
            let mut denied = NativeJoinBudget::new(amount - 1, u64::MAX);
            let expected = run(&mut denied);
            let Err(ValidationFailure::Incomplete(incomplete)) = &expected else {
                panic!("visit denial")
            };
            assert_eq!(
                incomplete.limit_kind,
                crate::checked_package::shared::CheckedPackageLimit::Work
            );
            assert_eq!(incomplete.limit, amount - 1);
            assert_eq!(incomplete.consumed, amount);
            assert_eq!(incomplete.path.as_ref(), Some(&expected_path));
            assert_eq!(denied.visits(), 0, "a denied visit is not counted");
            assert_eq!(
                denied.visit_denial(),
                Some(super::super::NativeJoinVisitDenial {
                    visits: u128::from(amount)
                })
            );
            assert_eq!(denied.denial_locus(), Some(locus));
            // The first denial is kept: a repeated request is denied alike.
            assert_eq!(run(&mut denied), expected);
            assert_eq!(denied.visits(), 0);
            assert_eq!(denied.denial_locus(), Some(locus));
        }
    }
}
