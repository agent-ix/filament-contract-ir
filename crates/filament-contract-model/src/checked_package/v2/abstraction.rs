//! FR-346: the abstraction relation body of FSpec FR-451, and the abstraction
//! step of the reader order.
//!
//! A `correspondence`/`abstraction_relation` node's `body` is the flat shape
//! `{term: "abstraction_relation", objects, populations, frames}`: node keys,
//! identifiers and Rust strings, no application, aggregate, binding or
//! literal term. The per-node body loop does not read it as a semantic term.
//! [`scan_body`] is that loop's strict wire validation of it: an application
//! standing as a member value refuses there, a `case` application at its
//! `operator` and any other at the application. The typed read itself is the
//! first check of the abstraction step.
//!
//! [`validate_abstraction`] is the abstraction step: after the frame, state
//! and temporal steps and before the operation step, over every abstraction
//! relation node in ascending structural node-id order. For one node the checks
//! run in this order and the first failing check is its defect:
//!
//! 0. **Shape.** The body root is not an application (`ill_typed`/
//!    `operator-ineligible` at the node, from the first step that reaches it)
//!    and the body is the closed shape; else `invalid_semantic_graph` at the
//!    offending array element, or at the body.
//! 1. **Identity.** `semantic_type` is the node itself and `dependencies`
//!    are exactly the body's targets; else `invalid_semantic_graph` at the node.
//! 2. **Order.** The canonical order of every array; else
//!    `invalid_semantic_graph` at the array.
//! 3. **Targets,** in body order: the join to a declared dependency of the
//!    admitted kind, then, for a `type` or `context`, the owner recovery of
//!    FR-322 "Model-owned members" step 2. Recursive view type targets follow
//!    the entry targets in field, parameter and result order.
//! 4. **Members,** in body order: field names, recursive value-view members,
//!    frame operations and their parameters, and the Rust spellings.
//!
//! Once every node's own checks hold, key uniqueness is checked over all
//! nodes, in ascending structural node-id order and body order.
//!
//! Every refusal of steps 3 and 4 and of the uniqueness check carries the
//! entry's path and, as its locus, the node key of the entry's `type`,
//! `population` or `context` target, as a frame or anchor refusal carries the
//! declaration it is about. A refusal carries one path and one locus, so a
//! duplicate does not carry the first entry it repeats.
//!
//! Names resolve through the selected domain package only when the target is
//! a model declaration node, the scope FR-038's "Model-owned members" gives
//! the resolution; a target that carries its own `declaration` is declared by
//! this package's source and is joined by kind alone.

use super::flat_wire::scan_members;
use super::frame::{join, StepGraph};
use super::graph_storage::GraphIndex;
use super::identity::is_identifier;
use super::model_members::{
    Budget, MemberKind, MemberType, ModelOwners, ModelRefusal, Owner, Resolved,
};
use super::native_join_budget::PackageReadStage;
use super::native_join_storage::{copy_node, Leased};
use super::rust_spelling::{is_rust_field, is_rust_identifier, is_rust_path, is_rust_receiver};
use super::stage_storage::{self, Path, Refusal, Site as ChargeSite};
use super::state::resolve_operation;
use super::term_view::TermNode;
use super::typed_terms::{
    CheckedAbstractionConstructor, CheckedAbstractionConversion,
    CheckedAbstractionFieldSelector as FieldSelector, CheckedAbstractionOutcome,
};
use super::{
    BodyTerm, BoundedDomainForm, CheckedNodeKind, CheckedSemanticNodeV2, CorrespondenceForm,
    ModelForm, ReadContext, RelationForm, ScalarTypeForm,
};
use crate::checked_package::common::{
    validate_term, Ids, ReferenceVisitor, TermGrammar, Trail, ValidationFailure,
};
use crate::checked_package::shared::CheckedOperandEntry;
use crate::checked_package::shared::{
    CheckedNodeId, CheckedNodePathSegment, CheckedPackageRefusalCause, CheckedPackageRefusalCode,
};
use crate::checked_package::terms::TermSource;
use ix_trace_rs::implements;

/// One named parameter and its checked view.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Binding {
    name: Box<str>,
    rust: Box<str>,
    view: ValueView,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct FieldEntry {
    name: Box<str>,
    selector: FieldSelector,
    conversion: Option<CheckedAbstractionConversion>,
    view: ValueView,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ValueView {
    type_id: CheckedNodeId,
    members: Vec<ValueViewMember>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ValueViewMember {
    name: Box<str>,
    rust_name: Box<str>,
    view: ValueView,
}

/// An `objects` entry.
#[derive(Clone, Debug, Eq, PartialEq)]
struct ObjectEntry {
    type_id: CheckedNodeId,
    rust_type: Vec<Box<str>>,
    identity_field: Option<Box<str>>,
    constructor: Option<CheckedAbstractionConstructor>,
    fields: Vec<FieldEntry>,
}

/// A `populations` entry.
#[derive(Clone, Debug, Eq, PartialEq)]
struct PopulationEntry {
    population: CheckedNodeId,
    collection: Vec<Box<str>>,
}

/// A `relationships` entry.
#[derive(Clone, Debug, Eq, PartialEq)]
struct RelationshipEntry {
    relationship: CheckedNodeId,
    collection: Vec<Box<str>>,
    source: Box<str>,
    target: Box<str>,
    source_position: Option<Box<str>>,
    target_position: Option<Box<str>>,
}

/// A `frames` entry.
#[derive(Clone, Debug, Eq, PartialEq)]
struct FrameEntry {
    context: CheckedNodeId,
    operation: Box<str>,
    function: Vec<Box<str>>,
    receiver: Box<str>,
    parameters: Vec<Binding>,
    result_view: Option<ValueView>,
    outcomes: Option<Vec<CheckedAbstractionOutcome>>,
    type_arguments: Option<Vec<Vec<Box<str>>>>,
    effects: Option<Vec<Box<str>>>,
    executor: Option<Vec<Box<str>>>,
}

/// An abstraction relation body as the wire carries it, entries in wire
/// order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct AbstractionBody {
    objects: Vec<ObjectEntry>,
    populations: Vec<PopulationEntry>,
    frames: Vec<FrameEntry>,
    relationships: Vec<RelationshipEntry>,
}

impl AbstractionBody {
    /// Every `type`, `population` and `context` target: the unique,
    /// structural-ID-ascending set a node's `dependencies` must equal.
    fn targets(&self, cx: &mut ReadContext) -> Result<Vec<&CheckedNodeId>, ValidationFailure> {
        let mut targets = cx.vec(
            self.objects.len()
                + self.populations.len()
                + self.frames.len()
                + self.relationships.len()
                + self.view_count(),
        )?;
        targets.extend(
            self.objects
                .iter()
                .map(|entry| &entry.type_id)
                .chain(self.populations.iter().map(|entry| &entry.population))
                .chain(self.frames.iter().map(|entry| &entry.context))
                .chain(self.relationships.iter().map(|entry| &entry.relationship)),
        );
        for view in self.views() {
            view.add_targets(&mut targets);
        }
        targets.sort_unstable();
        targets.dedup();
        Ok(cx.retained(targets))
    }

    fn view_count(&self) -> usize {
        self.views().map(ValueView::target_count).sum()
    }

    fn views(&self) -> impl Iterator<Item = &ValueView> {
        self.objects
            .iter()
            .flat_map(|object| object.fields.iter().map(|field| &field.view))
            .chain(self.frames.iter().flat_map(|frame| {
                frame
                    .parameters
                    .iter()
                    .map(|parameter| &parameter.view)
                    .chain(frame.result_view.iter())
            }))
    }
}

impl ValueView {
    fn target_count(&self) -> usize {
        self.members
            .iter()
            .map(|member| member.view.target_count())
            .sum::<usize>()
            + 1
    }

    fn add_targets<'a>(&'a self, targets: &mut Vec<&'a CheckedNodeId>) {
        targets.push(&self.type_id);
        for member in &self.members {
            member.view.add_targets(targets);
        }
    }
}

/// Strict wire validation of an abstraction relation node's body, run by the
/// per-node body loop: an application standing as a member value refuses, a
/// `case` application as `ill_typed`/`operator-ineligible` at its `operator`
/// and every other as `malformed_wire` at the application (FR-038 "The flat
/// wire"; the same refusal [`super::flat_wire`] makes ahead of every identity
/// check). An application at the body root is a term of the closed grammar and
/// is validated as one: the step that places it refuses it. Returns the work
/// done, one unit per value walked.
///
/// Implements: FR-346.
pub(super) fn scan_body<'a, V: TermSource<'a>>(
    body: V,
    at: &Trail<'a>,
    visit: &mut ReferenceVisitor<'_>,
    ids: Ids<'_, '_>,
) -> Result<u64, ValidationFailure> {
    if body.kind() == Some(BodyTerm::Application) {
        return validate_term(body, TermGrammar::V2, true, at, visit, ids);
    }
    let Ids { sink, site, .. } = ids;
    let cell = super::read_charge::SinkCell::new(sink);
    let mut reservation = cell.reservation(site);
    scan_members(body, at, &mut reservation)
}

/// The small marker propagated after the parser recorded its first fault.
pub(super) struct Defect;
/// A completed fault held on the stack, never boxed merely to propagate it.
pub(super) struct Fault {
    pub(super) code: CheckedPackageRefusalCode,
    pub(super) path: Path<'static>,
    pub(super) budget: Option<ValidationFailure>,
}
/// The original row and actual caller's read context used by every owned projection.
pub(super) struct Parse<'a, 'b> {
    pub(super) cx: std::cell::RefCell<&'a mut ReadContext<'b>>,
    pub(super) row: &'a [CheckedOperandEntry],
    pub(super) position: usize,
    locus: &'a CheckedNodeId,
    denied: std::cell::RefCell<Option<ValidationFailure>>,
    shape: std::cell::RefCell<Option<(CheckedPackageRefusalCode, Path<'static>)>>,
}
impl<'a, 'b> Parse<'a, 'b> {
    pub(super) fn new(
        cx: &'a mut ReadContext<'b>,
        row: &'a [CheckedOperandEntry],
        position: usize,
        locus: &'a CheckedNodeId,
    ) -> Self {
        Self {
            cx: std::cell::RefCell::new(cx),
            row,
            position,
            locus,
            denied: std::cell::RefCell::new(None),
            shape: std::cell::RefCell::new(None),
        }
    }
    pub(super) fn copy(&self, text: &str) -> Option<Box<str>> {
        if self.denied.borrow().is_some() {
            return None;
        }
        match self.cx.borrow_mut().boxed_str(text) {
            Ok(text) => Some(text),
            Err(stop) => {
                self.budget(stop);
                None
            }
        }
    }
    pub(super) fn invalid(&self, path: &Path<'static>) -> Defect {
        self.invalid_code(CheckedPackageRefusalCode::InvalidSemanticGraph, *path)
    }
    pub(super) fn malformed(&self, path: &Path<'static>) -> Defect {
        self.invalid_code(CheckedPackageRefusalCode::MalformedWire, *path)
    }
    fn invalid_code(&self, code: CheckedPackageRefusalCode, path: Path<'static>) -> Defect {
        if self.shape.borrow().is_none() {
            *self.shape.borrow_mut() = Some((code, path));
        }
        Defect
    }
    fn invalid_trail(&self, trail: &Trail<'_>) -> Defect {
        if self.denied.borrow().is_none() {
            let mut cx = self.cx.borrow_mut();
            cx.at_node(self.position, "correspondence");
            let site = ChargeSite::new(
                PackageReadStage::Graph,
                self.position,
                "correspondence",
                *trail,
            );
            let refusal = Refusal::new(CheckedPackageRefusalCode::InvalidSemanticGraph, *trail)
                .at_node(self.locus);
            *self.denied.borrow_mut() = Some(stage_storage::refuse(&mut cx, &site, refusal));
        }
        Defect
    }
    fn malformed_trail(&self, trail: &Trail<'_>) -> Defect {
        if self.denied.borrow().is_none() {
            let mut cx = self.cx.borrow_mut();
            cx.at_node(self.position, "correspondence");
            let site = ChargeSite::new(
                PackageReadStage::Graph,
                self.position,
                "correspondence",
                *trail,
            );
            let refusal =
                Refusal::new(CheckedPackageRefusalCode::MalformedWire, *trail).at_node(self.locus);
            *self.denied.borrow_mut() = Some(stage_storage::refuse(&mut cx, &site, refusal));
        }
        Defect
    }
    fn budget(&self, stop: ValidationFailure) -> Defect {
        if self.denied.borrow().is_none() {
            *self.denied.borrow_mut() = Some(stop);
        }
        Defect
    }
    pub(super) fn finish(&self, _marker: Defect) -> Fault {
        if let Some(stop) = self.denied.borrow_mut().take() {
            Fault {
                code: CheckedPackageRefusalCode::InvalidSemanticGraph,
                path: Path::root(),
                budget: Some(stop),
            }
        } else {
            let (code, path) = self
                .shape
                .borrow_mut()
                .take()
                .expect("shape marker has its recorded fault");
            Fault {
                code,
                path,
                budget: None,
            }
        }
    }
    fn vec<T>(&self, count: usize) -> Result<Vec<T>, Defect> {
        let mut cx = self.cx.borrow_mut();
        let items = cx.vec(count).map_err(|stop| self.budget(stop))?;
        Ok(cx.retained(items))
    }
}

pub(super) fn node_key(
    object: TermNode<'_>,
    key: &'static str,
    at: &Path<'static>,
    ctx: &Parse<'_, '_>,
) -> Result<CheckedNodeId, Defect> {
    let Some(value) = object.get(key).filter(|value| value.is_object()) else {
        return Err(ctx.invalid(at));
    };
    let mut cx = ctx.cx.borrow_mut();
    match value
        .node_id_in(
            &mut **cx,
            super::read_charge::Site::new(PackageReadStage::Graph, ctx.position, "correspondence"),
            ctx.row,
        )
        .map_err(|_| ctx.budget(super::read_charge::ReadStorage::denial(&**cx)))?
    {
        super::term_view::NodeIdRead::Id(id) => Ok(id),
        _ => Err(ctx.invalid_code(CheckedPackageRefusalCode::MalformedWire, at.key(key))),
    }
}
pub(super) fn text(object: TermNode<'_>, key: &str, ctx: &Parse<'_, '_>) -> Option<Box<str>> {
    ctx.copy(object.get(key)?.as_str().filter(|text| !text.is_empty())?)
}
pub(super) fn identifier(object: TermNode<'_>, key: &str, ctx: &Parse<'_, '_>) -> Option<Box<str>> {
    text(object, key, ctx).filter(|name| is_identifier(name))
}
pub(super) fn path(object: TermNode<'_>, key: &str, ctx: &Parse<'_, '_>) -> Option<Vec<Box<str>>> {
    rust_path(object.get(key)?, ctx)
}

fn rust_path(value: TermNode<'_>, ctx: &Parse<'_, '_>) -> Option<Vec<Box<str>>> {
    let items = value.items()?;
    items.clone().next()?;
    let mut result = match ctx.vec(items.clone().count()) {
        Ok(v) => v,
        Err(_) => return None,
    };
    for item in items {
        result.push(ctx.copy(item.as_str().filter(|text| !text.is_empty())?)?);
    }
    Some(result)
}

fn with_optional_members<'d>(
    value: TermNode<'d>,
    required: &[&str],
    optional: &[&str],
    at: &Path<'static>,
    ctx: &Parse<'_, '_>,
) -> Result<TermNode<'d>, Defect> {
    let members = value.members().ok_or_else(|| ctx.invalid(at))?;
    // The document reader has already checked uniqueness of object keys.
    for (name, _) in members {
        if !required.contains(&name) && !optional.contains(&name) {
            let base = Trail::Base(at.steps());
            return Err(ctx.invalid_trail(&base.key(name)));
        }
    }
    if required.iter().all(|member| value.get(member).is_some()) {
        Ok(value)
    } else {
        Err(ctx.invalid(at))
    }
}

fn optional_path(
    object: TermNode<'_>,
    key: &'static str,
    at: &Path<'static>,
    ctx: &Parse<'_, '_>,
) -> Result<Option<Vec<Box<str>>>, Defect> {
    object
        .get(key)
        .map(|value| rust_path(value, ctx).ok_or_else(|| ctx.invalid(&at.key(key))))
        .transpose()
}

fn read_identifier(
    value: TermNode<'_>,
    at: &Path<'static>,
    ctx: &Parse<'_, '_>,
) -> Result<Box<str>, Defect> {
    value
        .as_str()
        .filter(|name| is_identifier(name))
        .and_then(|name| ctx.copy(name))
        .ok_or_else(|| ctx.invalid(at))
}

fn optional_entries<'d, T>(
    object: TermNode<'d>,
    key: &'static str,
    at: &Path<'static>,
    read: impl Fn(TermNode<'d>, &Path<'static>, &Parse<'_, '_>) -> Result<T, Defect>,
    allow_empty: bool,
    ctx: &Parse<'_, '_>,
) -> Result<Option<Vec<T>>, Defect> {
    let Some(value) = object.get(key) else {
        return Ok(None);
    };
    let items = value.items().ok_or_else(|| ctx.invalid(&at.key(key)))?;
    if !allow_empty && items.len() == 0 {
        return Err(ctx.invalid(&at.key(key)));
    }
    entries(object, key, at, read, ctx).map(Some)
}
pub(super) fn closed<'d>(
    value: TermNode<'d>,
    members: &[&str],
    at: &Path<'static>,
    ctx: &Parse<'_, '_>,
) -> Result<TermNode<'d>, Defect> {
    if value.exact_members(members) {
        Ok(value)
    } else {
        Err(ctx.invalid(at))
    }
}
pub(super) fn array<'d>(
    object: TermNode<'d>,
    key: &str,
    at: &Path<'static>,
    ctx: &Parse<'_, '_>,
) -> Result<super::term_view::TermItems<'d>, Defect> {
    object
        .get(key)
        .and_then(TermNode::items)
        .ok_or_else(|| ctx.invalid(at))
}
pub(super) fn entries<'d, T>(
    object: TermNode<'d>,
    key: &'static str,
    at: &Path<'static>,
    read: impl Fn(TermNode<'d>, &Path<'static>, &Parse<'_, '_>) -> Result<T, Defect>,
    ctx: &Parse<'_, '_>,
) -> Result<Vec<T>, Defect> {
    let items = array(object, key, at, ctx)?;
    let mut result = ctx.vec(items.clone().count())?;
    for (index, item) in items.enumerate() {
        result.push(read(item, &at.key(key).index(index), ctx)?);
    }
    Ok(result)
}

/// One `{name, <rust>}` entry of `fields` or `parameters`.
#[implements("FR-346-AC-10", "FR-451-AC-1")]
fn read_binding(
    value: TermNode<'_>,
    rust: &str,
    at: &Path<'static>,
    ctx: &Parse<'_, '_>,
) -> Result<Binding, Defect> {
    let object = closed(value, &["name", rust, "view"], at, ctx)?;
    match (identifier(object, "name", ctx), text(object, rust, ctx)) {
        (Some(name), Some(rust)) => Ok(Binding {
            name,
            rust,
            view: {
                let view = object.get("view").ok_or_else(|| ctx.invalid(at))?;
                let base = Trail::Base(at.steps());
                let view_at = base.key("view");
                read_value_view(view, &view_at, ctx)?
            },
        }),
        _ => Err(ctx.invalid(at)),
    }
}

#[implements("FR-451-AC-13")]
fn read_field(
    value: TermNode<'_>,
    at: &Path<'static>,
    ctx: &Parse<'_, '_>,
) -> Result<FieldEntry, Defect> {
    let object = with_optional_members(
        value,
        &["name", "view"],
        &["rust_field", "getter", "conversion"],
        at,
        ctx,
    )?;
    let selector = match (object.get("rust_field"), object.get("getter")) {
        (Some(_), None) => FieldSelector::Field(
            text(object, "rust_field", ctx).ok_or_else(|| ctx.invalid(&at.key("rust_field")))?,
        ),
        (None, Some(getter)) => FieldSelector::Getter(
            rust_path(getter, ctx).ok_or_else(|| ctx.invalid(&at.key("getter")))?,
        ),
        _ => return Err(ctx.invalid(at)),
    };
    let conversion = if let Some(conversion) = object.get("conversion") {
        let at = at.key("conversion");
        let conversion = with_optional_members(conversion, &["forward", "inverse"], &[], &at, ctx)?;
        Some(CheckedAbstractionConversion {
            forward: path(conversion, "forward", ctx)
                .ok_or_else(|| ctx.invalid(&at.key("forward")))?,
            inverse: path(conversion, "inverse", ctx)
                .ok_or_else(|| ctx.invalid(&at.key("inverse")))?,
        })
    } else {
        None
    };
    let view = object.get("view").ok_or_else(|| ctx.invalid(at))?;
    let base = Trail::Base(at.steps());
    Ok(FieldEntry {
        name: identifier(object, "name", ctx).ok_or_else(|| ctx.invalid(&at.key("name")))?,
        selector,
        conversion,
        view: read_value_view(view, &base.key("view"), ctx)?,
    })
}

fn closed_trail<'d>(
    value: TermNode<'d>,
    members: &[&str],
    at: &Trail<'_>,
    ctx: &Parse<'_, '_>,
) -> Result<TermNode<'d>, Defect> {
    if value.exact_members(members) {
        Ok(value)
    } else {
        Err(ctx.invalid_trail(at))
    }
}

fn node_key_trail(
    object: TermNode<'_>,
    key: &'static str,
    at: &Trail<'_>,
    ctx: &Parse<'_, '_>,
) -> Result<CheckedNodeId, Defect> {
    let Some(value) = object.get(key) else {
        return Err(ctx.invalid_trail(at));
    };
    if !value.is_object() {
        return Err(ctx.malformed_trail(&at.key(key)));
    }
    let result = {
        let mut cx = ctx.cx.borrow_mut();
        value
            .node_id_in(
                &mut **cx,
                super::read_charge::Site::new(
                    PackageReadStage::Graph,
                    ctx.position,
                    "correspondence",
                ),
                ctx.row,
            )
            .map_err(|_| ctx.budget(super::read_charge::ReadStorage::denial(&**cx)))?
    };
    match result {
        super::term_view::NodeIdRead::Id(id) => Ok(id),
        _ => Err(ctx.malformed_trail(&at.key(key))),
    }
}

fn entries_trail<'d, T>(
    object: TermNode<'d>,
    key: &'static str,
    at: &Trail<'_>,
    read: impl Fn(TermNode<'d>, &Trail<'_>, &Parse<'_, '_>) -> Result<T, Defect>,
    ctx: &Parse<'_, '_>,
) -> Result<Vec<T>, Defect> {
    let Some(items) = object.get(key).and_then(TermNode::items) else {
        return Err(ctx.invalid_trail(at));
    };
    let mut result = ctx.vec(items.clone().count())?;
    for (index, item) in items.enumerate() {
        let array_at = at.key(key);
        let entry_at = array_at.index(index);
        result.push(read(item, &entry_at, ctx)?);
    }
    Ok(result)
}

#[implements("FR-346-AC-10", "FR-451-AC-1")]
fn read_value_view(
    value: TermNode<'_>,
    at: &Trail<'_>,
    ctx: &Parse<'_, '_>,
) -> Result<ValueView, Defect> {
    let object = closed_trail(value, &["members", "type"], at, ctx)?;
    Ok(ValueView {
        type_id: node_key_trail(object, "type", at, ctx)?,
        members: entries_trail(object, "members", at, read_value_view_member, ctx)?,
    })
}

#[implements("FR-346-AC-10", "FR-451-AC-1")]
fn read_value_view_member(
    value: TermNode<'_>,
    at: &Trail<'_>,
    ctx: &Parse<'_, '_>,
) -> Result<ValueViewMember, Defect> {
    let object = closed_trail(value, &["name", "rust_name", "view"], at, ctx)?;
    let Some(name) = text(object, "name", ctx).filter(|name| !name.is_empty()) else {
        return Err(ctx.invalid_trail(at));
    };
    let Some(rust_name) = text(object, "rust_name", ctx) else {
        return Err(ctx.invalid_trail(at));
    };
    let value = object.get("view").ok_or_else(|| ctx.invalid_trail(at))?;
    let at = at.key("view");
    let view = read_value_view(value, &at, ctx)?;
    Ok(ValueViewMember {
        name,
        rust_name,
        view,
    })
}

#[implements("FR-346-AC-10")]
fn read_object(
    value: TermNode<'_>,
    at: &Path<'static>,
    ctx: &Parse<'_, '_>,
) -> Result<ObjectEntry, Defect> {
    let object = with_optional_members(
        value,
        &["type", "rust_type", "fields"],
        &["identity", "constructor"],
        at,
        ctx,
    )?;
    let fail = || ctx.invalid(at);
    let identity_field = match object.get("identity") {
        None => None,
        Some(identity) => {
            let base_at = Trail::Base(at.steps());
            let identity_at = base_at.key("identity");
            let identity = closed_trail(identity, &["field"], &identity_at, ctx)?;
            Some(text(identity, "field", ctx).ok_or_else(|| ctx.invalid_trail(&identity_at))?)
        }
    };
    let constructor = if let Some(constructor) = object.get("constructor") {
        let at = at.key("constructor");
        let constructor =
            with_optional_members(constructor, &["path", "arguments"], &[], &at, ctx)?;
        let arguments = entries(constructor, "arguments", &at, read_identifier, ctx)?;
        if arguments.is_empty() {
            return Err(ctx.invalid(&at.key("arguments")));
        }
        Some(CheckedAbstractionConstructor {
            path: path(constructor, "path", ctx).ok_or_else(|| ctx.invalid(&at.key("path")))?,
            arguments,
        })
    } else {
        None
    };
    Ok(ObjectEntry {
        type_id: node_key(object, "type", at, ctx)?,
        rust_type: path(object, "rust_type", ctx).ok_or_else(fail)?,
        identity_field,
        constructor,
        fields: entries(object, "fields", at, read_field, ctx)?,
    })
}

fn read_relationship(
    value: TermNode<'_>,
    at: &Path<'static>,
    ctx: &Parse<'_, '_>,
) -> Result<RelationshipEntry, Defect> {
    let object = closed(
        value,
        &[
            "relationship",
            "collection",
            "source",
            "target",
            "source_position",
            "target_position",
        ],
        at,
        ctx,
    )?;
    let fail = || ctx.invalid(at);
    let nullable_field = |key: &'static str| {
        object.get(key).ok_or_else(fail).and_then(|value| {
            if value.is_null() {
                Ok(None)
            } else {
                text(object, key, ctx)
                    .map(Some)
                    .ok_or_else(|| ctx.invalid(&at.key(key)))
            }
        })
    };
    Ok(RelationshipEntry {
        relationship: node_key(object, "relationship", at, ctx)?,
        collection: path(object, "collection", ctx).ok_or_else(fail)?,
        source: text(object, "source", ctx).ok_or_else(fail)?,
        target: text(object, "target", ctx).ok_or_else(fail)?,
        source_position: nullable_field("source_position")?,
        target_position: nullable_field("target_position")?,
    })
}

fn read_population(
    value: TermNode<'_>,
    at: &Path<'static>,
    ctx: &Parse<'_, '_>,
) -> Result<PopulationEntry, Defect> {
    let object = closed(value, &["population", "collection"], at, ctx)?;
    let fail = || ctx.invalid(at);
    Ok(PopulationEntry {
        population: node_key(object, "population", at, ctx)?,
        collection: path(object, "collection", ctx).ok_or_else(fail)?,
    })
}

#[implements("FR-346-AC-10")]
fn read_frame(
    value: TermNode<'_>,
    at: &Path<'static>,
    ctx: &Parse<'_, '_>,
) -> Result<FrameEntry, Defect> {
    let object = with_optional_members(
        value,
        &[
            "context",
            "operation",
            "function",
            "receiver",
            "parameters",
            "result_view",
        ],
        &["outcomes", "type_arguments", "effects", "executor"],
        at,
        ctx,
    )?;
    let fail = || ctx.invalid(at);
    Ok(FrameEntry {
        context: node_key(object, "context", at, ctx)?,
        operation: identifier(object, "operation", ctx).ok_or_else(fail)?,
        function: path(object, "function", ctx).ok_or_else(fail)?,
        receiver: text(object, "receiver", ctx).ok_or_else(fail)?,
        parameters: entries(
            object,
            "parameters",
            at,
            |parameter, parameter_at, ctx| {
                read_binding(parameter, "rust_parameter", parameter_at, ctx)
            },
            ctx,
        )?,
        result_view: {
            let Some(value) = object.get("result_view") else {
                return Err(ctx.invalid(at));
            };
            if value.is_null() {
                None
            } else {
                let base = Trail::Base(at.steps());
                let result_at = base.key("result_view");
                Some(read_value_view(value, &result_at, ctx)?)
            }
        },
        outcomes: optional_entries(object, "outcomes", at, read_outcome, false, ctx)?,
        type_arguments: optional_entries(
            object,
            "type_arguments",
            at,
            |value, at, ctx| rust_path(value, ctx).ok_or_else(|| ctx.invalid(at)),
            false,
            ctx,
        )?,
        effects: optional_entries(object, "effects", at, read_identifier, true, ctx)?,
        executor: optional_path(object, "executor", at, ctx)?,
    })
}

fn read_outcome(
    value: TermNode<'_>,
    at: &Path<'static>,
    ctx: &Parse<'_, '_>,
) -> Result<CheckedAbstractionOutcome, Defect> {
    let object = with_optional_members(value, &["path", "tag"], &[], at, ctx)?;
    Ok(CheckedAbstractionOutcome {
        path: path(object, "path", ctx).ok_or_else(|| ctx.invalid(&at.key("path")))?,
        tag: identifier(object, "tag", ctx).ok_or_else(|| ctx.invalid(&at.key("tag")))?,
    })
}

/// Reads the closed body shape of FR-346 at `at`; an `Err` is the defect and
/// the path of the value at fault: the array element of `objects`, `fields`,
/// `populations`, `frames` or `parameters`, else the body, or a node key
/// outside the node-identity domain at the key.
fn read_body(
    body: TermNode<'_>,
    at: &Path<'static>,
    ctx: &Parse<'_, '_>,
) -> Result<AbstractionBody, Defect> {
    if !body.exact_members(&["term", "objects", "populations", "frames"])
        && !body.exact_members(&["term", "objects", "populations", "frames", "relationships"])
    {
        return Err(ctx.invalid(at));
    }
    let object = body;
    if body.kind() != Some(BodyTerm::AbstractionRelation) {
        return Err(ctx.invalid(at));
    }
    Ok(AbstractionBody {
        objects: entries(object, "objects", at, read_object, ctx)?,
        populations: entries(object, "populations", at, read_population, ctx)?,
        frames: entries(object, "frames", at, read_frame, ctx)?,
        relationships: match object.get("relationships") {
            Some(_) => entries(object, "relationships", at, read_relationship, ctx)?,
            None => ctx.vec(0)?,
        },
    })
}

pub(super) fn failure(
    cx: &mut ReadContext,
    code: CheckedPackageRefusalCode,
    path: Path<'static>,
    cause: Option<CheckedPackageRefusalCause>,
    locus: &CheckedNodeId,
) -> ValidationFailure {
    // Every strict caller builds this prefix from its graph holder, never
    // from document keys. A missing prefix is a programming-contract error.
    let position = path
        .graph_node_index()
        .expect("flat-reader diagnostic names its graph holder");
    let mut refusal = Refusal::new(code, path).at_node(locus);
    refusal.cause = cause;
    stage_storage::refuse(
        cx,
        &ChargeSite::new(PackageReadStage::Graph, position, "correspondence", path),
        refusal,
    )
}
fn failure_trail(
    cx: &mut ReadContext,
    position: usize,
    code: CheckedPackageRefusalCode,
    path: &Trail<'_>,
    cause: Option<CheckedPackageRefusalCause>,
    locus: &CheckedNodeId,
) -> ValidationFailure {
    cx.at_node(position, "correspondence");
    let mut refusal = Refusal::new(code, *path).at_node(locus);
    refusal.cause = cause;
    let site = ChargeSite::new(PackageReadStage::Graph, position, "correspondence", *path);
    stage_storage::refuse(cx, &site, refusal)
}
pub(super) fn model_refusal(
    refusal: ModelRefusal,
    path: Path<'static>,
    locus: &CheckedNodeId,
    cx: &mut ReadContext,
) -> ValidationFailure {
    failure(cx, refusal.code, path, Some(refusal.cause), locus)
}
fn model_refusal_trail<Body>(
    refusal: ModelRefusal,
    path: &Trail<'_>,
    locus: &CheckedNodeId,
    site: &Site<'_, Body>,
    cx: &mut ReadContext,
) -> ValidationFailure {
    failure_trail(
        cx,
        site.position,
        refusal.code,
        path,
        Some(refusal.cause),
        locus,
    )
}
pub(super) fn conflict(
    path: Path<'static>,
    locus: &CheckedNodeId,
    cx: &mut ReadContext,
) -> ValidationFailure {
    failure(
        cx,
        CheckedPackageRefusalCode::InvalidModelBinding,
        path,
        Some(CheckedPackageRefusalCause::ConflictingBinding),
        locus,
    )
}
fn conflict_trail<Body>(
    path: &Trail<'_>,
    locus: &CheckedNodeId,
    site: &Site<'_, Body>,
    cx: &mut ReadContext,
) -> ValidationFailure {
    failure_trail(
        cx,
        site.position,
        CheckedPackageRefusalCode::InvalidModelBinding,
        path,
        Some(CheckedPackageRefusalCause::ConflictingBinding),
        locus,
    )
}
pub(super) struct Site<'a, Body> {
    pub(super) node: &'a CheckedSemanticNodeV2<Body>,
    pub(super) position: usize,
}
impl<Body> Site<'_, Body> {
    pub(super) fn node_at(&self) -> Path<'static> {
        Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(self.position)
    }
    pub(super) fn body_at(&self) -> Path<'static> {
        self.node_at().key("body")
    }
    pub(super) fn invalid(&self, path: Path<'static>, cx: &mut ReadContext) -> ValidationFailure {
        cx.at_node(self.position, "correspondence");
        failure(
            cx,
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            path,
            None,
            &self.node.node_id,
        )
    }
    fn invalid_trail(&self, path: &Trail<'_>, cx: &mut ReadContext) -> ValidationFailure {
        failure_trail(
            cx,
            self.position,
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            path,
            None,
            &self.node.node_id,
        )
    }
}
pub(super) fn defect_failure<Body>(
    defect: Fault,
    site: &Site<'_, Body>,
    cx: &mut ReadContext,
) -> ValidationFailure {
    if let Some(stop) = defect.budget {
        stop
    } else {
        cx.at_node(site.position, "correspondence");
        failure(cx, defect.code, defect.path, None, &site.node.node_id)
    }
}

/// The abstraction step. See the module documentation for the order.
///
/// Implements: FR-346.
#[implements("FR-451-AC-1")]
pub(super) fn validate_abstraction<Body: super::model_members::EmptyAggregateBody>(
    nodes: &[CheckedSemanticNodeV2<Body>],
    kinds: &[CheckedNodeKind],
    structural_keys: &[std::sync::Arc<CheckedNodeId>],
    index: &GraphIndex<'_>,
    owners: &ModelOwners<'_>,
    body_table: &super::graph_storage::BodyTable<'_>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let graph = StepGraph {
        nodes,
        kinds,
        index,
        owners,
        structural_keys,
    };
    cx.at_node(0, "correspondence");
    let mut admitted = cx.vec(
        graph
            .each(CheckedNodeKind::Correspondence(
                CorrespondenceForm::AbstractionRelation,
            ))
            .count(),
    )?;
    for (position, node) in graph.each(CheckedNodeKind::Correspondence(
        CorrespondenceForm::AbstractionRelation,
    )) {
        cx.at_node(position, "correspondence");
        let site = Site { node, position };
        let body = check_node(&site, &graph, body_table, cx)?;
        admitted.push((position, body));
    }
    check_keys(&admitted, cx)
}

/// One node's own checks, shape through members, returning its body.
fn check_node<Body: super::model_members::EmptyAggregateBody>(
    site: &Site<'_, Body>,
    graph: &StepGraph<'_, '_, Body>,
    body_table: &super::graph_storage::BodyTable<'_>,
    cx: &mut ReadContext,
) -> Result<AbstractionBody, ValidationFailure> {
    let node = site.node;
    // An application at the body root is the closed term grammar's, not this
    // body's: the temporal and state steps refused it already where they place
    // it, and the shape check opening this step refuses the rest.
    let Some((document, row)) = body_table.body(site.position) else {
        return Err(site.invalid(site.body_at(), cx));
    };
    if document.kind() == Some(BodyTerm::Application) {
        return Err(failure(
            cx,
            CheckedPackageRefusalCode::IllTyped,
            site.node_at(),
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            &node.node_id,
        ));
    }
    let result = {
        let ctx = Parse::new(cx, row, site.position, &site.node.node_id);
        read_body(document, &site.body_at(), &ctx).map_err(|defect| ctx.finish(defect))
    };
    let body = result.map_err(|defect| defect_failure(defect, site, cx))?;
    check_identity(site, &body, cx)?;
    check_order(site, &body, cx)?;
    check_targets(site, &body, graph, cx)?;
    check_members(site, &body, graph, cx)?;
    Ok(body)
}

/// Step 1: the node is its own semantic type and its dependencies are the
/// body's targets.
fn check_identity<Body>(
    site: &Site<'_, Body>,
    body: &AbstractionBody,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let node = site.node;
    if node.semantic_type == node.node_id && node.dependencies.iter().eq(body.targets(cx)?) {
        Ok(())
    } else {
        Err(site.invalid(site.node_at(), cx))
    }
}

/// Whether `keys` ascend, equal keys in order.
pub(super) fn ascending<K: Ord>(keys: impl Iterator<Item = K>) -> bool {
    let mut keys = keys;
    let Some(mut previous) = keys.next() else {
        return true;
    };
    keys.all(|next| {
        let ascending = previous <= next;
        previous = next;
        ascending
    })
}

/// Step 2: every array in its canonical order. A non-strict order: equal keys
/// are in order, and the member and uniqueness checks refuse them.
#[implements("FR-346-AC-10", "FR-451-AC-1")]
fn check_order<Body>(
    site: &Site<'_, Body>,
    body: &AbstractionBody,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let body_at = site.body_at();
    let out_of_order =
        |array_at: Path<'static>, cx: &mut ReadContext| Err(site.invalid(array_at, cx));
    let objects_at = body_at.key("objects");
    if !ascending(body.objects.iter().map(|entry| &entry.type_id)) {
        return out_of_order(objects_at, cx);
    }
    for (index, entry) in body.objects.iter().enumerate() {
        if !ascending(entry.fields.iter().map(|field| field.name.as_ref())) {
            return out_of_order(objects_at.index(index).key("fields"), cx);
        }
        for (field_index, field) in entry.fields.iter().enumerate() {
            let path = objects_at
                .index(index)
                .key("fields")
                .index(field_index)
                .key("view");
            let at = Trail::Base(path.steps());
            view_ordered(&field.view, &at, site, cx)?;
        }
    }
    if !ascending(body.populations.iter().map(|entry| &entry.population)) {
        return out_of_order(body_at.key("populations"), cx);
    }
    if !ascending(body.relationships.iter().map(|entry| &entry.relationship)) {
        return out_of_order(body_at.key("relationships"), cx);
    }
    let frames_at = body_at.key("frames");
    fn frame_key(entry: &FrameEntry) -> (&CheckedNodeId, &str) {
        (&entry.context, entry.operation.as_ref())
    }
    if !ascending(body.frames.iter().map(frame_key)) {
        return out_of_order(frames_at, cx);
    }
    for (index, entry) in body.frames.iter().enumerate() {
        let at = frames_at.index(index);
        if let Some(outcomes) = &entry.outcomes {
            if let Some(offset) = outcomes
                .windows(2)
                .position(|pair| (&pair[0].path, &pair[0].tag) > (&pair[1].path, &pair[1].tag))
            {
                return out_of_order(at.key("outcomes").index(offset + 1), cx);
            }
        }
        if let Some(effects) = &entry.effects {
            if let Some(offset) = effects.windows(2).position(|pair| pair[0] > pair[1]) {
                return out_of_order(at.key("effects").index(offset + 1), cx);
            }
        }
        if !ascending(
            entry
                .parameters
                .iter()
                .map(|parameter| parameter.name.as_ref()),
        ) {
            return out_of_order(frames_at.index(index).key("parameters"), cx);
        }
        for (parameter_index, parameter) in entry.parameters.iter().enumerate() {
            let path = frames_at
                .index(index)
                .key("parameters")
                .index(parameter_index)
                .key("view");
            let at = Trail::Base(path.steps());
            view_ordered(&parameter.view, &at, site, cx)?;
        }
        if let Some(view) = entry.result_view.as_ref() {
            let path = frames_at.index(index).key("result_view");
            let at = Trail::Base(path.steps());
            view_ordered(view, &at, site, cx)?;
        }
    }
    Ok(())
}

/// A relationship entry: selected declaration and authored Rust projection.
fn check_relationship<Body: super::model_members::EmptyAggregateBody>(
    entry: &RelationshipEntry,
    at: &Path<'static>,
    graph: &StepGraph<'_, '_, Body>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let malformed = |path: Path<'static>, cx: &mut ReadContext| {
        model_refusal(ModelRefusal::malformed(), path, &entry.relationship, cx)
    };
    if !is_rust_path(&entry.collection) {
        return Err(malformed(at.key("collection"), cx));
    }
    for (name, path) in [
        (entry.source.as_ref(), at.key("source")),
        (entry.target.as_ref(), at.key("target")),
    ] {
        if !is_rust_field(name) {
            return Err(malformed(path, cx));
        }
    }
    for (field, path) in [
        (entry.source_position.as_deref(), at.key("source_position")),
        (entry.target_position.as_deref(), at.key("target_position")),
    ] {
        if field.is_some_and(|field| !is_rust_field(field)) {
            return Err(malformed(path, cx));
        }
    }
    let Some(owner) = graph.owners.owner_by_key(&entry.relationship) else {
        return Err(malformed(*at, cx));
    };
    let Some(declaration) = owner.package.relationships.get(owner.node) else {
        return Err(malformed(*at, cx));
    };
    if declaration.source.multiplicity.ordered != entry.source_position.is_some() {
        return Err(malformed(at.key("source_position"), cx));
    }
    if declaration.target.multiplicity.ordered != entry.target_position.is_some() {
        return Err(malformed(at.key("target_position"), cx));
    }
    Ok(())
}

#[implements("FR-346-AC-10", "FR-451-AC-1")]
fn view_ordered<Body>(
    root: &ValueView,
    at: &Trail<'_>,
    site: &Site<'_, Body>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    if !ascending(root.members.iter().map(|member| member.name.as_ref())) {
        return Err(site.invalid_trail(&at.key("members"), cx));
    }
    for (index, member) in root.members.iter().enumerate() {
        let members_at = at.key("members");
        let member_at = members_at.index(index);
        let view_at = member_at.key("view");
        view_ordered(&member.view, &view_at, site, cx)?;
    }
    Ok(())
}

/// A `type` or `context` target: a `model`/`object_type` node.
pub(super) fn is_object_type(kind: CheckedNodeKind) -> bool {
    kind == CheckedNodeKind::Model(ModelForm::ObjectType)
}

/// A `population` target: a `relation`/`population` node.
fn is_population(kind: CheckedNodeKind) -> bool {
    kind == CheckedNodeKind::Relation(RelationForm::Population)
}

/// A relationship binding target: a declared FR-322 relationship node.
fn is_relationship(kind: CheckedNodeKind) -> bool {
    kind == CheckedNodeKind::Relation(RelationForm::Relationship)
}

/// Step 3: every target joins a declared dependency of its admitted kind and,
/// for an object type that is a model declaration node, recovers its owner.
fn check_targets<Body: super::model_members::EmptyAggregateBody>(
    site: &Site<'_, Body>,
    body: &AbstractionBody,
    graph: &StepGraph<'_, '_, Body>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let body_at = site.body_at();
    let mut target = |entry_at: Path<'static>,
                      id: &CheckedNodeId,
                      admits: fn(CheckedNodeKind) -> bool,
                      owned: bool| {
        let (declaring, kind) = join(site.node, id, admits, graph)
            .map_err(|refusal| model_refusal(refusal, entry_at, id, cx))?;
        if owned
            && graph
                .owners
                .is_model_declaration_node(declaring, kind.tag())
        {
            graph
                .owners
                .recover(declaring)
                .map_err(|refusal| model_refusal(refusal, entry_at, id, cx))?;
        }
        Ok(())
    };
    for (index, entry) in body.objects.iter().enumerate() {
        let at = body_at.key("objects").index(index);
        target(at, &entry.type_id, is_object_type, true)?;
    }
    for (index, entry) in body.populations.iter().enumerate() {
        let at = body_at.key("populations").index(index);
        target(at, &entry.population, is_population, false)?;
    }
    for (index, entry) in body.relationships.iter().enumerate() {
        let at = body_at.key("relationships").index(index);
        target(at, &entry.relationship, is_relationship, false)?;
    }
    for (index, entry) in body.frames.iter().enumerate() {
        let at = body_at.key("frames").index(index);
        target(at, &entry.context, is_object_type, true)?;
    }
    for (object_index, object) in body.objects.iter().enumerate() {
        for (field_index, field) in object.fields.iter().enumerate() {
            let path = body_at
                .key("objects")
                .index(object_index)
                .key("fields")
                .index(field_index)
                .key("view");
            let at = Trail::Base(path.steps());
            check_view_targets(&field.view, &at, site, graph, cx)?;
        }
    }
    for (frame_index, frame) in body.frames.iter().enumerate() {
        for (parameter_index, parameter) in frame.parameters.iter().enumerate() {
            let path = body_at
                .key("frames")
                .index(frame_index)
                .key("parameters")
                .index(parameter_index)
                .key("view");
            let at = Trail::Base(path.steps());
            check_view_targets(&parameter.view, &at, site, graph, cx)?;
        }
        if let Some(view) = &frame.result_view {
            let path = body_at.key("frames").index(frame_index).key("result_view");
            let at = Trail::Base(path.steps());
            check_view_targets(view, &at, site, graph, cx)?;
        }
    }
    for (index, entry) in body.relationships.iter().enumerate() {
        let at = body_at.key("relationships").index(index);
        check_relationship(entry, &at, graph, cx)?;
    }
    Ok(())
}

#[implements("FR-346-AC-10", "FR-451-AC-1")]
pub(super) fn is_value_type(kind: CheckedNodeKind) -> bool {
    matches!(
        kind,
        CheckedNodeKind::ScalarType(_)
            | CheckedNodeKind::CompositeType(_)
            | CheckedNodeKind::BoundedDomain(
                BoundedDomainForm::IntegerRange
                    | BoundedDomainForm::RationalRange
                    | BoundedDomainForm::DecimalRange
                    | BoundedDomainForm::TextBounds
                    | BoundedDomainForm::CollectionBounds
            )
            | CheckedNodeKind::Model(
                ModelForm::ObjectType
                    | ModelForm::ValueType
                    | ModelForm::VariantType
                    | ModelForm::TupleValueType
                    | ModelForm::RecordValueType
                    | ModelForm::EventType
            )
    )
}

#[implements("FR-346-AC-10", "FR-451-AC-1")]
fn check_view_targets<Body: super::model_members::EmptyAggregateBody>(
    root: &ValueView,
    at: &Trail<'_>,
    site: &Site<'_, Body>,
    graph: &StepGraph<'_, '_, Body>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let (declaring, kind) =
        join(site.node, &root.type_id, is_value_type, graph).map_err(|refusal| {
            model_refusal_trail(refusal, &at.key("type"), &root.type_id, site, cx)
        })?;
    if graph
        .owners
        .is_model_declaration_node(declaring, kind.tag())
    {
        graph.owners.recover(declaring).map_err(|refusal| {
            model_refusal_trail(refusal, &at.key("type"), &root.type_id, site, cx)
        })?;
    }
    for (index, member) in root.members.iter().enumerate() {
        let members_at = at.key("members");
        let member_at = members_at.index(index);
        let view_at = member_at.key("view");
        check_view_targets(&member.view, &view_at, site, graph, cx)?;
    }
    Ok(())
}

fn member_type_id(
    owner: Owner<'_>,
    member_type: &MemberType,
    cx: &mut ReadContext,
) -> Result<Option<CheckedNodeId>, ValidationFailure> {
    member_type.node_id_in(
        &owner.package.checked_package,
        &mut Budget::new(cx, owner.package.root, owner.package.bytes),
    )
}

/// Resolves a value view's wire ID against the graph before comparing it with
/// the structural member type. The view body retains graph operands as
/// indices, while member types use structural node operands.
#[implements("FR-451-AC-1")]
fn resolved_value_view_type_id(
    view: &ValueView,
    structural_keys: &[std::sync::Arc<CheckedNodeId>],
    cx: &mut ReadContext,
) -> Result<Option<CheckedNodeId>, ValidationFailure> {
    super::node_index::resolve_id_charged(&view.type_id, structural_keys, cx)
}

#[implements("FR-346-AC-10")]
fn matches_scalar_type(expected: &CheckedNodeId, actual: CheckedNodeKind) -> bool {
    let CheckedNodeKind::ScalarType(actual) = actual else {
        return false;
    };
    let [CheckedNodePathSegment::Name(family), CheckedNodePathSegment::Name(form)] =
        expected.path.as_slice()
    else {
        return false;
    };
    if family.as_ref() != "scalar_type" {
        return false;
    }
    matches!(
        (actual, form.as_ref()),
        (ScalarTypeForm::Boolean, "boolean")
            | (ScalarTypeForm::Integer, "integer")
            | (ScalarTypeForm::Rational, "rational")
            | (ScalarTypeForm::Decimal, "decimal")
            | (ScalarTypeForm::Float32, "float32")
            | (ScalarTypeForm::Float64, "float64")
            | (ScalarTypeForm::Text, "text")
    )
}

// The selected bounds and the exact scalar semantic type identify the range.
#[implements("FR-451-AC-10", "FR-322-AC-380")]
fn rational_range_matches(
    expected: &CheckedNodeId,
    actual: &CheckedNodeId,
    base: &CheckedNodeId,
) -> bool {
    let Some(CheckedNodePathSegment::Node(last)) = actual.path.last() else {
        return false;
    };
    actual == expected
        && last.as_ref() == base
        && matches_scalar_type(base, CheckedNodeKind::ScalarType(ScalarTypeForm::Rational))
}

#[implements("FR-346-AC-10", "FR-451-AC-1")]
fn value_view_type_matches<Body: super::model_members::EmptyAggregateBody>(
    expected: Option<&CheckedNodeId>,
    view: &ValueView,
    graph: &StepGraph<'_, '_, Body>,
    cx: &mut ReadContext,
) -> Result<bool, ValidationFailure> {
    let resolved_view = resolved_value_view_type_id(view, graph.structural_keys, cx)?;
    let node = graph.node(&view.type_id);
    let resolved_semantic_type = match node {
        Some((declaration, _)) => super::node_index::resolve_id_charged(
            &declaration.semantic_type,
            graph.structural_keys,
            cx,
        )?,
        None => None,
    };
    let scalar_matches =
        node.is_some_and(|(_, kind)| expected.is_some_and(|id| matches_scalar_type(id, kind)));
    Ok(expected.is_some_and(|id| {
        let rational_range = matches!(id.path.as_slice(), [CheckedNodePathSegment::Name(tag), CheckedNodePathSegment::Name(form), ..]
            if tag.as_ref() == "bounded_domain" && form.as_ref() == "rational_range");
        match (node, rational_range) {
            (Some((decl, CheckedNodeKind::BoundedDomain(BoundedDomainForm::RationalRange))), true) =>
                matches!((resolved_view.as_ref(), resolved_semantic_type.as_ref()), (Some(actual), Some(base))
                    if matches!(graph.node(&decl.semantic_type), Some((_, CheckedNodeKind::ScalarType(ScalarTypeForm::Rational))))
                        && rational_range_matches(id, actual, base)),
            _ => Some(id) == resolved_semantic_type.as_ref()
                || Some(id) == resolved_view.as_ref()
                || scalar_matches,
        }
    }))
}

#[implements("FR-346-AC-10", "FR-451-AC-1")]
fn require_view_type<Body: super::model_members::EmptyAggregateBody>(
    owner: Owner<'_>,
    member_type: Option<&MemberType>,
    view: Option<&ValueView>,
    graph: &StepGraph<'_, '_, Body>,
    at: &Path<'static>,
    locus: &CheckedNodeId,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    match (member_type, view) {
        (None, None) => Ok(()),
        (Some(member_type), Some(view)) => {
            let expected = member_type_id(owner, member_type, cx)?;
            if value_view_type_matches(expected.as_ref(), view, graph, cx)? {
                Ok(())
            } else {
                Err(model_refusal(ModelRefusal::malformed(), *at, locus, cx))
            }
        }
        _ => Err(model_refusal(ModelRefusal::malformed(), *at, locus, cx)),
    }
}

#[implements("FR-346-AC-10", "FR-451-AC-1")]
fn require_view_type_trail<Body: super::model_members::EmptyAggregateBody>(
    owner: Owner<'_>,
    member_type: Option<&MemberType>,
    view: Option<&ValueView>,
    graph: &StepGraph<'_, '_, Body>,
    at: &Trail<'_>,
    locus: &CheckedNodeId,
    site: &Site<'_, Body>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    match (member_type, view) {
        (None, None) => Ok(()),
        (Some(member_type), Some(view)) => {
            let expected = member_type_id(owner, member_type, cx)?;
            if value_view_type_matches(expected.as_ref(), view, graph, cx)? {
                Ok(())
            } else {
                Err(model_refusal_trail(
                    ModelRefusal::malformed(),
                    at,
                    locus,
                    site,
                    cx,
                ))
            }
        }
        _ => Err(model_refusal_trail(
            ModelRefusal::malformed(),
            at,
            locus,
            site,
            cx,
        )),
    }
}

/// Step 4: the members of every entry, entries in body order.
fn check_members<Body: super::model_members::EmptyAggregateBody>(
    site: &Site<'_, Body>,
    body: &AbstractionBody,
    graph: &StepGraph<'_, '_, Body>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let body_at = site.body_at();
    let malformed = |at: Path<'static>, locus: &CheckedNodeId, cx: &mut ReadContext| {
        model_refusal(ModelRefusal::malformed(), at, locus, cx)
    };
    for (index, entry) in body.objects.iter().enumerate() {
        let at = body_at.key("objects").index(index);
        check_object(entry, &at, graph, cx)?;
        for (field_index, field) in entry.fields.iter().enumerate() {
            let path = at.key("fields").index(field_index).key("view");
            let view_at = Trail::Base(path.steps());
            check_value_view_members(&field.view, &view_at, site, graph, cx)?;
        }
    }
    for (index, entry) in body.populations.iter().enumerate() {
        if !is_rust_path(&entry.collection) {
            let at = body_at.key("populations").index(index);
            return Err(malformed(at, &entry.population, cx));
        }
    }
    for (index, entry) in body.frames.iter().enumerate() {
        let at = body_at.key("frames").index(index);
        check_frame(entry, &at, graph, cx)?;
        for (parameter_index, parameter) in entry.parameters.iter().enumerate() {
            let path = at.key("parameters").index(parameter_index).key("view");
            let view_at = Trail::Base(path.steps());
            check_value_view_members(&parameter.view, &view_at, site, graph, cx)?;
        }
        if let Some(view) = &entry.result_view {
            let path = at.key("result_view");
            let view_at = Trail::Base(path.steps());
            check_value_view_members(view, &view_at, site, graph, cx)?;
        }
    }
    for (index, entry) in body.relationships.iter().enumerate() {
        let at = body_at.key("relationships").index(index);
        check_relationship(entry, &at, graph, cx)?;
    }
    Ok(())
}

// Target existence and declared dependencies were checked by check_view_targets.
// The two raw parts share one builtin Integer node even for a bounded quotient.
#[implements("FR-451-AC-10")]
fn rational_parts<Body: super::model_members::EmptyAggregateBody>(
    members: &[ValueViewMember],
    graph: &StepGraph<'_, '_, Body>,
) -> bool {
    let [d, n] = members else { return false };
    d.name.as_ref() == "denominator"
        && n.name.as_ref() == "numerator"
        && is_rust_field(&d.rust_name)
        && is_rust_field(&n.rust_name)
        && d.rust_name != n.rust_name
        && d.view.members.is_empty()
        && n.view.members.is_empty()
        && d.view.type_id == n.view.type_id
        && matches!(
            graph.node(&d.view.type_id),
            Some((_, CheckedNodeKind::ScalarType(ScalarTypeForm::Integer)))
        )
}

#[implements("FR-346-AC-10", "FR-451-AC-1", "FR-451-AC-10")]
fn check_value_view_members<Body: super::model_members::EmptyAggregateBody>(
    root: &ValueView,
    at: &Trail<'_>,
    site: &Site<'_, Body>,
    graph: &StepGraph<'_, '_, Body>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let Some((declaring, kind)) = graph.node(&root.type_id) else {
        return Err(model_refusal_trail(
            ModelRefusal::malformed(),
            &at.key("type"),
            &root.type_id,
            site,
            cx,
        ));
    };
    if matches!(
        kind,
        CheckedNodeKind::ScalarType(ScalarTypeForm::Rational)
            | CheckedNodeKind::BoundedDomain(BoundedDomainForm::RationalRange)
    ) {
        if root.members.is_empty() || rational_parts(&root.members, graph) {
            return Ok(());
        }
        return Err(model_refusal_trail(
            ModelRefusal::malformed(),
            at,
            &root.type_id,
            site,
            cx,
        ));
    }
    if !graph
        .owners
        .is_model_declaration_node(declaring, kind.tag())
    {
        if !root.members.is_empty() {
            return Err(model_refusal_trail(
                ModelRefusal::malformed(),
                &at.key("members"),
                &root.type_id,
                site,
                cx,
            ));
        }
        return Ok(());
    }
    if let Some(repeat) = super::graph_storage::first_repeat(
        root.members.iter().map(|member| member.name.as_ref()),
        cx,
    )? {
        let members_at = at.key("members");
        return Err(conflict_trail(
            &members_at.index(repeat),
            &root.type_id,
            site,
            cx,
        ));
    }
    if let Some(repeat) = super::graph_storage::first_repeat(
        root.members.iter().map(|member| member.rust_name.as_ref()),
        cx,
    )? {
        let members_at = at.key("members");
        return Err(conflict_trail(
            &members_at.index(repeat),
            &root.type_id,
            site,
            cx,
        ));
    }
    if kind == CheckedNodeKind::Model(ModelForm::VariantType) {
        let Some(owner) = graph.owners.owner_by_key(&root.type_id) else {
            return Err(model_refusal_trail(
                ModelRefusal::malformed(),
                &at.key("members"),
                &root.type_id,
                site,
                cx,
            ));
        };
        for (member_index, member) in root.members.iter().enumerate() {
            let members_at = at.key("members");
            let member_at = members_at.index(member_index);
            if !is_identifier(&member.name) || !is_rust_identifier(&member.rust_name) {
                return Err(model_refusal_trail(
                    ModelRefusal::malformed(),
                    &member_at,
                    &root.type_id,
                    site,
                    cx,
                ));
            }
            let Some(expected) =
                selected_variant_member_type(owner, &root.type_id, &member.name, cx)?
            else {
                return Err(model_refusal_trail(
                    ModelRefusal::malformed(),
                    &member_at,
                    &root.type_id,
                    site,
                    cx,
                ));
            };
            let view_at = member_at.key("view");
            require_view_type_trail(
                owner,
                Some(&expected),
                Some(&member.view),
                graph,
                &view_at,
                &root.type_id,
                site,
                cx,
            )?;
            check_value_view_members(&member.view, &view_at, site, graph, cx)?;
        }
        return Ok(());
    }
    if kind == CheckedNodeKind::Model(ModelForm::TupleValueType) {
        let Some(owner) = graph.owners.owner_by_key(&root.type_id) else {
            return Err(model_refusal_trail(
                ModelRefusal::malformed(),
                &at.key("members"),
                &root.type_id,
                site,
                cx,
            ));
        };
        for (member_index, member) in root.members.iter().enumerate() {
            let members_at = at.key("members");
            let member_at = members_at.index(member_index);
            if !is_rust_field(&member.rust_name) {
                return Err(model_refusal_trail(
                    ModelRefusal::malformed(),
                    &member_at,
                    &root.type_id,
                    site,
                    cx,
                ));
            }
            let Some(expected) = selected_tuple_member_type(owner, &member.name, cx)? else {
                return Err(model_refusal_trail(
                    ModelRefusal::malformed(),
                    &member_at,
                    &root.type_id,
                    site,
                    cx,
                ));
            };
            let view_at = member_at.key("view");
            require_view_type_trail(
                owner,
                Some(&expected),
                Some(&member.view),
                graph,
                &view_at,
                &root.type_id,
                site,
                cx,
            )?;
            check_value_view_members(&member.view, &view_at, site, graph, cx)?;
        }
        return Ok(());
    }
    for (member_index, member) in root.members.iter().enumerate() {
        let members_at = at.key("members");
        let member_at = members_at.index(member_index);
        if !is_identifier(&member.name) || !is_rust_identifier(&member.rust_name) {
            return Err(model_refusal_trail(
                ModelRefusal::malformed(),
                &member_at,
                &root.type_id,
                site,
                cx,
            ));
        }
        let (field_owner, resolved) =
            match graph
                .owners
                .resolve_member(declaring, MemberKind::Field, &member.name, cx)
            {
                Ok(Ok((owner, resolved))) => (owner, resolved),
                Ok(Err(refusal)) => {
                    return Err(model_refusal_trail(
                        refusal,
                        &member_at,
                        &root.type_id,
                        site,
                        cx,
                    ));
                }
                Err(stop) => return Err(stop),
            };
        let Resolved::Field(field) = resolved else {
            return Err(model_refusal_trail(
                ModelRefusal::malformed(),
                &member_at,
                &root.type_id,
                site,
                cx,
            ));
        };
        let view_at = member_at.key("view");
        require_view_type_trail(
            field_owner,
            field.member_type,
            Some(&member.view),
            graph,
            &view_at,
            &root.type_id,
            site,
            cx,
        )?;
        check_value_view_members(&member.view, &view_at, site, graph, cx)?;
    }
    Ok(())
}

#[implements("FR-451-AC-1")]
fn selected_variant_member_type(
    owner: Owner<'_>,
    type_id: &CheckedNodeId,
    case_name: &str,
    cx: &mut ReadContext,
) -> Result<Option<Leased<MemberType>>, ValidationFailure> {
    let case = owner
        .package
        .variant_types
        .get(owner.node)
        .and_then(|cases| cases.get(case_name));
    let Some(case) = case else {
        return Ok(None);
    };
    match case.payload.as_ref() {
        Some(payload) => {
            let mut budget = Budget::new(cx, owner.package.root, owner.package.bytes);
            let reader = budget.reader_budget("member_type");
            owner
                .package
                .element_type_runtime_bounded(payload, reader.bounds(), reader.storage())
                .map_err(ValidationFailure::Stopped)
        }
        None => {
            let mut budget = Budget::new(cx, owner.package.root, owner.package.bytes);
            let reader = budget.reader_budget("member_type");
            reader.bounds().poll().map_err(ValidationFailure::Stopped)?;
            let (id, lease) =
                copy_node(type_id, reader.storage()).map_err(ValidationFailure::Stopped)?;
            Ok(Some(Leased::new((MemberType::Variant(id), lease))))
        }
    }
}

#[implements("FR-451-AC-1")]
fn selected_tuple_member_type(
    owner: Owner<'_>,
    position_name: &str,
    cx: &mut ReadContext,
) -> Result<Option<Leased<MemberType>>, ValidationFailure> {
    let position_bytes = position_name.as_bytes();
    if position_bytes.is_empty()
        || (position_bytes.len() > 1 && position_bytes[0] == b'0')
        || !position_bytes.iter().all(u8::is_ascii_digit)
    {
        return Ok(None);
    }
    let Some(position) = position_name.parse::<usize>().ok() else {
        return Ok(None);
    };
    let Some(type_ref) = owner
        .package
        .tuple_types
        .get(owner.node)
        .and_then(|positions| positions.get(position))
    else {
        return Ok(None);
    };
    let mut budget = Budget::new(cx, owner.package.root, owner.package.bytes);
    let reader = budget.reader_budget("member_type");
    owner
        .package
        .element_type_runtime_bounded(type_ref, reader.bounds(), reader.storage())
        .map_err(ValidationFailure::Stopped)
}

/// An object entry: a repeated field name, a name the object type does not
/// expose, then the Rust spellings.
fn check_object<Body: super::model_members::EmptyAggregateBody>(
    entry: &ObjectEntry,
    at: &Path<'static>,
    graph: &StepGraph<'_, '_, Body>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let fields_at = at.key("fields");
    if let Some(repeat) = super::graph_storage::first_repeat(
        entry.fields.iter().map(|field| field.name.as_ref()),
        cx,
    )? {
        return Err(conflict(fields_at.index(repeat), &entry.type_id, cx));
    }
    if let Some((declaring, kind)) = graph.node(&entry.type_id) {
        if graph
            .owners
            .is_model_declaration_node(declaring, kind.tag())
        {
            for (index, field) in entry.fields.iter().enumerate() {
                let resolved =
                    graph
                        .owners
                        .resolve_member(declaring, MemberKind::Field, &field.name, cx)?;
                let (owner, resolved) = match resolved {
                    Ok(resolved) => resolved,
                    Err(refusal) => {
                        // A name no field of the type carries is a malformed
                        // binding here, where an anchor's operation is a missing
                        // one; two exposed fields of one name stay ambiguous.
                        let refusal = if refusal == ModelRefusal::ineligible() {
                            ModelRefusal::malformed()
                        } else {
                            refusal
                        };
                        return Err(model_refusal(
                            refusal,
                            fields_at.index(index),
                            &entry.type_id,
                            cx,
                        ));
                    }
                };
                let Resolved::Field(resolved) = resolved else {
                    return Err(model_refusal(
                        ModelRefusal::malformed(),
                        fields_at.index(index),
                        &entry.type_id,
                        cx,
                    ));
                };
                let member_type = resolved.member_type.map_or_else(
                    || {
                        owner.package.field_type_charged(
                            resolved.declaration,
                            &mut Budget::new(cx, owner.package.root, owner.package.bytes),
                            "member_type",
                        )
                    },
                    |member_type| Ok(Some(member_type.clone())),
                )?;
                require_view_type(
                    owner,
                    member_type.as_ref(),
                    Some(&field.view),
                    graph,
                    &fields_at.index(index).key("view"),
                    &entry.type_id,
                    cx,
                )?;
            }
        }
    }
    let malformed = |at: Path<'static>, cx: &mut ReadContext| {
        model_refusal(ModelRefusal::malformed(), at, &entry.type_id, cx)
    };
    if !is_rust_path(&entry.rust_type) {
        return Err(malformed(*at, cx));
    }
    if entry
        .identity_field
        .as_deref()
        .is_some_and(|field| !is_rust_field(field))
    {
        return Err(malformed(at.key("identity").key("field"), cx));
    }
    for (index, field) in entry.fields.iter().enumerate() {
        let at = fields_at.index(index);
        match &field.selector {
            FieldSelector::Field(field) if !is_rust_field(field) => {
                return Err(malformed(at, cx));
            }
            FieldSelector::Getter(getter) if !is_rust_path(getter) => {
                return Err(malformed(at.key("getter"), cx));
            }
            _ => {}
        }
        if let Some(conversion) = &field.conversion {
            for (component, path) in [
                ("forward", &conversion.forward),
                ("inverse", &conversion.inverse),
            ] {
                if !is_rust_path(path) {
                    return Err(malformed(at.key("conversion").key(component), cx));
                }
            }
        }
    }
    if let Some(constructor) = &entry.constructor {
        let constructor_at = at.key("constructor");
        let arguments_at = constructor_at.key("arguments");
        let invalid = |at, cx: &mut ReadContext| adapter_failure(at, &entry.type_id, cx);
        let repeat = super::graph_storage::first_repeat(constructor.arguments.iter(), cx)?;
        for (index, argument) in constructor.arguments.iter().enumerate() {
            if repeat == Some(index)
                || entry
                    .fields
                    .binary_search_by(|field| field.name.cmp(argument))
                    .is_err()
            {
                return Err(invalid(arguments_at.index(index), cx));
            }
        }
        let expected = graph.owners.refinement_object_fields(&entry.type_id);
        if constructor.arguments.len() != entry.fields.len()
            || !expected.is_some_and(|names| {
                names
                    .iter()
                    .map(Box::as_ref)
                    .eq(entry.fields.iter().map(|field| field.name.as_ref()))
            })
        {
            return Err(invalid(arguments_at, cx));
        }
        if !is_rust_path(&constructor.path) {
            return Err(malformed(constructor_at.key("path"), cx));
        }
    }
    Ok(())
}

/// A frame entry: the operation's resolution, its parameter list, the
/// Rust parameters against each other and the receiver, then the Rust
/// spellings.
fn check_frame<Body: super::model_members::EmptyAggregateBody>(
    entry: &FrameEntry,
    at: &Path<'static>,
    graph: &StepGraph<'_, '_, Body>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let parameters_at = at.key("parameters");
    let malformed = |at: Path<'static>, cx: &mut ReadContext| {
        model_refusal(ModelRefusal::malformed(), at, &entry.context, cx)
    };
    if let Some((context, kind)) = graph.node(&entry.context) {
        match resolve_operation(context, kind, &entry.operation, graph, cx)? {
            Err(refusal) => return Err(model_refusal(refusal, *at, &entry.context, cx)),
            Ok(Some((owner, operation))) => {
                // Domain selection validated the declared names (FR-154-AC-14);
                // compare the frame's list with that admitted declaration.
                let mut declared = cx.vec(operation.parameters.len())?;
                let mut present = true;
                for slot in &operation.parameters {
                    if let Some(name) = slot.name.as_deref() {
                        declared.push(name);
                    } else {
                        present = false;
                    }
                }
                declared.sort_unstable();
                let exact = present
                    && declared.windows(2).all(|pair| pair[0] != pair[1])
                    && declared.iter().copied().eq(entry
                        .parameters
                        .iter()
                        .map(|parameter| parameter.name.as_ref()));
                if !exact {
                    return Err(malformed(*at, cx));
                }
                for (index, parameter) in entry.parameters.iter().enumerate() {
                    let Some(slot) = operation
                        .parameters
                        .iter()
                        .find(|slot| slot.name.as_deref() == Some(parameter.name.as_ref()))
                    else {
                        return Err(malformed(parameters_at.index(index), cx));
                    };
                    let member_type = owner.package.slot_type_charged(
                        slot,
                        false,
                        &mut Budget::new(cx, owner.package.root, owner.package.bytes),
                        "member_type",
                    )?;
                    require_view_type(
                        owner,
                        member_type.as_ref(),
                        Some(&parameter.view),
                        graph,
                        &parameters_at.index(index).key("view"),
                        &entry.context,
                        cx,
                    )?;
                }
                let result_type = match (&operation.result, &entry.result_view) {
                    (Some(slot), Some(_)) => owner.package.slot_type_charged(
                        slot,
                        false,
                        &mut Budget::new(cx, owner.package.root, owner.package.bytes),
                        "member_type",
                    )?,
                    (None, None) => None,
                    _ => {
                        return Err(malformed(at.key("result_view"), cx));
                    }
                };
                require_view_type(
                    owner,
                    result_type.as_ref(),
                    entry.result_view.as_ref(),
                    graph,
                    &at.key("result_view"),
                    &entry.context,
                    cx,
                )?;
            }
            // A context that is not a model declaration node: its operation
            // is not resolved against any domain package.
            Ok(None) => {}
        }
    }
    if let Some(repeat) = super::graph_storage::first_repeat(
        entry
            .parameters
            .iter()
            .map(|parameter| parameter.rust.as_ref()),
        cx,
    )? {
        return Err(malformed(parameters_at.index(repeat), cx));
    }
    if let Some(clash) = entry
        .parameters
        .iter()
        .position(|parameter| parameter.rust == entry.receiver)
    {
        return Err(malformed(parameters_at.index(clash), cx));
    }
    if !is_rust_path(&entry.function) || !is_rust_receiver(&entry.receiver) {
        return Err(malformed(*at, cx));
    }
    if let Some(index) = entry
        .parameters
        .iter()
        .position(|parameter| !is_rust_identifier(&parameter.rust))
    {
        return Err(malformed(parameters_at.index(index), cx));
    }
    check_frame_adapters(entry, at, graph, cx)
}

#[implements("FR-451-AC-13")]
fn check_frame_adapters<Body: super::model_members::EmptyAggregateBody>(
    entry: &FrameEntry,
    at: &Path<'static>,
    graph: &StepGraph<'_, '_, Body>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let malformed =
        |at: Path<'static>, cx: &mut ReadContext| adapter_failure(at, &entry.context, cx);
    if let Some(outcomes) = &entry.outcomes {
        let at = at.key("outcomes");
        let Some(view) = &entry.result_view else {
            return Err(malformed(at, cx));
        };
        let Some(owner) = graph.owners.owner_by_key(&view.type_id) else {
            return Err(malformed(at, cx));
        };
        let Some(cases) = owner.package.variant_types.get(owner.node) else {
            return Err(malformed(at, cx));
        };
        if graph.owners.variant_family(&view.type_id) != Some("union") {
            return Err(malformed(at, cx));
        }
        let repeat = super::graph_storage::first_repeat(outcomes.iter().map(|item| &item.tag), cx)?;
        let mut previous: Option<&[Box<str>]> = None;
        for (index, outcome) in outcomes.iter().enumerate() {
            let path_at = at.index(index).key("path");
            if !is_rust_path(&outcome.path)
                || previous.is_some_and(|path| outcome.path.starts_with(path))
            {
                return Err(malformed(path_at, cx));
            }
            previous = Some(&outcome.path);
            if repeat == Some(index) {
                return Err(malformed(at.index(index).key("tag"), cx));
            }
            let Some(case) = cases.get(&outcome.tag) else {
                return Err(malformed(at.index(index).key("tag"), cx));
            };
            let Some(arm) = view
                .members
                .binary_search_by(|member| member.name.cmp(&outcome.tag))
                .ok()
            else {
                return Err(malformed(at.index(index).key("tag"), cx));
            };
            // The regular recursive view pass checks each arm's admitted
            // payload type. A nullary arm can only carry an empty child view.
            if case.payload.is_none() && !view.members[arm].view.members.is_empty() {
                return Err(malformed(at.index(index).key("tag"), cx));
            }
        }
        if outcomes.len() != cases.len() || outcomes.len() != view.members.len() {
            return Err(malformed(at, cx));
        }
    }
    if let Some(arguments) = &entry.type_arguments {
        for (index, path) in arguments.iter().enumerate() {
            if !is_rust_path(path) {
                return Err(malformed(at.key("type_arguments").index(index), cx));
            }
        }
    }
    if let Some(effects) = &entry.effects {
        // The checked context supplies receiver fields. No checked carrier
        // maps this operation's effects to declared environment channels.
        let fields = graph.owners.refinement_object_fields(&entry.context);
        for (index, effect) in effects.iter().enumerate() {
            let repeated = index != 0 && effects[index - 1] == *effect;
            if repeated || !fields.is_some_and(|fields| fields.binary_search(effect).is_ok()) {
                return Err(malformed(at.key("effects").index(index), cx));
            }
        }
    }
    if entry
        .executor
        .as_ref()
        .is_some_and(|path| !is_rust_path(path))
    {
        return Err(malformed(at.key("executor"), cx));
    }
    Ok(())
}

fn adapter_failure(
    at: Path<'static>,
    locus: &CheckedNodeId,
    cx: &mut ReadContext,
) -> ValidationFailure {
    failure(
        cx,
        CheckedPackageRefusalCode::InvalidModelBinding,
        at,
        Some(CheckedPackageRefusalCause::UnpreservedModelMeaning),
        locus,
    )
}

/// Package-wide key uniqueness over every admitted node, in ascending
/// structural node-id order and body order: the second entry to claim an object,
/// population or operation key refuses `invalid_model_binding`/
/// `conflicting-binding`.
fn check_keys(
    admitted: &[(usize, AbstractionBody)],
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    #[derive(Eq, PartialEq, Ord, PartialOrd)]
    enum Key<'a> {
        Object(&'a CheckedNodeId),
        Population(&'a CheckedNodeId),
        Relationship(&'a CheckedNodeId),
        Operation(&'a CheckedNodeId, &'a str),
    }
    let count = admitted
        .iter()
        .map(|(_, body)| {
            body.objects.len()
                + body.populations.len()
                + body.relationships.len()
                + body.frames.len()
        })
        .sum();
    let mut rows = cx.vec(count)?;
    for (position, body) in admitted {
        let at = Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(*position)
            .key("body");
        rows.extend(body.objects.iter().enumerate().map(|(i, entry)| {
            (
                Key::Object(&entry.type_id),
                at.key("objects").index(i),
                &entry.type_id,
                *position,
            )
        }));
        rows.extend(body.populations.iter().enumerate().map(|(i, entry)| {
            (
                Key::Population(&entry.population),
                at.key("populations").index(i),
                &entry.population,
                *position,
            )
        }));
        rows.extend(body.relationships.iter().enumerate().map(|(i, entry)| {
            (
                Key::Relationship(&entry.relationship),
                at.key("relationships").index(i),
                &entry.relationship,
                *position,
            )
        }));
        rows.extend(body.frames.iter().enumerate().map(|(i, entry)| {
            (
                Key::Operation(&entry.context, &entry.operation),
                at.key("frames").index(i),
                &entry.context,
                *position,
            )
        }));
    }
    if let Some(repeat) = super::graph_storage::first_repeat(rows.iter().map(|row| &row.0), cx)? {
        let (_, at, id, position) = &rows[repeat];
        cx.at_node(*position, "correspondence");
        return Err(conflict(*at, id, cx));
    }
    Ok(())
}

#[cfg(test)]
mod document_storage_tests {
    use super::super::{test_support::node_id, CheckedJson, CheckedNodeOwner};
    use super::*;
    use crate::checked_package::common::storage_probe::{is_storage_failure, smallest_unstopped};
    use filament_exact::{Bounds, StorageBudget, StorageClass};
    use ix_trace_rs::trace;
    use serde_json::json;

    /// Trace: FR-451-AC-1
    #[trace("FR-346-AC-10", "FR-451-AC-1")]
    #[test]
    fn value_view_targets_admit_checked_types_and_exclude_domain_metadata() {
        assert!(is_value_type(CheckedNodeKind::ScalarType(
            ScalarTypeForm::CarriedQuantity
        )));
        assert!(is_value_type(CheckedNodeKind::CompositeType(
            super::super::CompositeTypeForm::Record
        )));
        assert!(is_value_type(CheckedNodeKind::BoundedDomain(
            BoundedDomainForm::IntegerRange
        )));
        assert!(is_value_type(CheckedNodeKind::BoundedDomain(
            BoundedDomainForm::CollectionBounds
        )));
        assert!(!is_value_type(CheckedNodeKind::BoundedDomain(
            BoundedDomainForm::FloatRounding
        )));
        assert!(!is_value_type(CheckedNodeKind::BoundedDomain(
            BoundedDomainForm::ModelPopulation
        )));
        assert!(!is_value_type(CheckedNodeKind::Relation(
            RelationForm::Population
        )));
    }

    #[trace("FR-346-AC-10", "FR-451-AC-1")]
    #[test]
    fn value_view_members_resolve_enum_union_and_tuple_members_by_kind() {
        use super::super::model_members::tests::{document, read};
        use super::super::model_members::{declaration_id, DeclarationForm};

        const PAIR: &str = "ix://acme/orders/Pair";
        const STATUS: &str = "ix://acme/orders/Status";
        const RESULT: &str = "ix://acme/orders/Result";
        let tuple = json!({
            "identity": PAIR,
            "kind": {"module": "acme/orders", "name": "tuple"},
            "positions": [
                {"identity": format!("{PAIR}/p0"), "typeRef": "ix://filament/native/Boolean"},
                {"identity": format!("{PAIR}/p1"), "typeRef": "ix://filament/native/Integer"},
            ]
        });
        let status = json!({
            "identity": STATUS,
            "kind": {"module": "acme/orders", "name": "variant"},
            "variants": [
                {"identity": format!("{STATUS}/Ready"), "name": "Ready"},
                {"identity": format!("{STATUS}/Idle"), "name": "Idle"},
            ]
        });
        let result = json!({
            "identity": RESULT,
            "kind": {"module": "acme/orders", "name": "variant"},
            "variants": [
                {"identity": format!("{RESULT}/Pair"), "name": "Pair", "payloadType": PAIR},
                {"identity": format!("{RESULT}/Empty"), "name": "Empty"},
            ]
        });
        let mut selected = document(vec![tuple, status, result]);
        selected["constructs"]
            .as_array_mut()
            .expect("constructs")
            .extend([
                json!({"kind":{"module":"acme/orders","name":"tuple"},
                    "construct":{"meaning":"filament.meaning.model.tuple-value-type/v1"}}),
                json!({"kind":{"module":"acme/orders","name":"variant"},
                    "construct":{"meaning":"filament.meaning.model.variant-type/v1"}}),
            ]);
        let model = read(&selected).expect("selected tuple and variants");
        let status_owner = Owner {
            package: &model,
            form: DeclarationForm::VariantType,
            node: STATUS,
            selection: 0,
        };
        let result_owner = Owner {
            package: &model,
            form: DeclarationForm::VariantType,
            node: RESULT,
            selection: 0,
        };
        let tuple_owner = Owner {
            package: &model,
            form: DeclarationForm::TupleValueType,
            node: PAIR,
            selection: 0,
        };
        let status_id = declaration_id("acme/orders", DeclarationForm::VariantType, STATUS);
        let result_id = declaration_id("acme/orders", DeclarationForm::VariantType, RESULT);
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
        let mut cx = ReadContext::bounded(&bounds, &storage);

        assert_eq!(
            selected_variant_member_type(status_owner, &status_id, "Ready", &mut cx)
                .expect("enum case type derivation is admitted")
                .as_deref(),
            Some(&MemberType::Variant(status_id.clone()))
        );
        assert_eq!(
            selected_variant_member_type(result_owner, &result_id, "Pair", &mut cx)
                .expect("union payload type derivation is admitted")
                .as_deref(),
            Some(&MemberType::Tuple(declaration_id(
                "acme/orders",
                DeclarationForm::TupleValueType,
                PAIR,
            )))
        );
        assert_eq!(
            selected_tuple_member_type(tuple_owner, "0", &mut cx)
                .expect("tuple position type derivation is admitted")
                .as_deref(),
            Some(&MemberType::Boolean)
        );
        assert_eq!(
            selected_tuple_member_type(tuple_owner, "1", &mut cx)
                .expect("tuple position type derivation is admitted")
                .as_deref(),
            Some(&MemberType::Integer)
        );
        assert!(
            selected_variant_member_type(status_owner, &status_id, "Missing", &mut cx)
                .expect("unknown enum case is a normal refusal")
                .is_none()
        );
        for invalid in ["01", "+1", "", "1a", "٩"] {
            assert!(
                selected_tuple_member_type(tuple_owner, invalid, &mut cx)
                    .expect("noncanonical tuple position is a normal refusal")
                    .is_none(),
                "{invalid:?} is not a canonical tuple index"
            );
        }
    }

    #[trace("FR-346-AC-10", "FR-451-AC-1")]
    #[test]
    fn value_view_wire_reader_accepts_numeric_tuple_position_names() {
        let node = node(json!({
            "term": "abstraction_relation",
            "objects": [{
                "type": node_id('a'),
                "rust_type": ["Tuple"],
                "fields": [{
                    "name": "value",
                    "rust_field": "value",
                    "view": {
                        "type": node_id('b'),
                        "members": [{
                            "name": "0",
                            "rust_name": "first",
                            "view": {"type": node_id('c'), "members": []}
                        }]
                    }
                }]
            }],
            "populations": [],
            "frames": []
        }));
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
        let mut cx = ReadContext::bounded(&bounds, &storage);
        let context = Parse::new(&mut cx, &[], 0, &node.node_id);
        let body = match read_body(TermNode::of(&node.body), &Path::root(), &context) {
            Ok(body) => body,
            Err(_) => panic!("numeric tuple position passes value-view wire parsing"),
        };
        assert_eq!(body.objects[0].fields[0].view.members[0].name.as_ref(), "0");
    }

    #[trace("FR-451-AC-13")]
    #[test]
    fn binding_suffixes_are_retained_and_encoded_canonically() {
        let body = json!({
            "term": "abstraction_relation",
            "objects": [{
                "type": node_id('a'),
                "rust_type": ["Wallet"],
                "constructor": {"path": ["Wallet", "new"], "arguments": ["balance", "account"]},
                "fields": [
                    {"name": "account", "rust_field": "account", "view": {"type": node_id('b'), "members": []}},
                    {
                        "name": "balance", "getter": ["Wallet", "balance"],
                        "conversion": {"forward": ["into_model"], "inverse": ["from_model"]},
                        "view": {"type": node_id('b'), "members": []}
                    }
                ]
            }],
            "populations": [],
            "frames": [{
                "context": node_id('a'), "operation": "debit",
                "function": ["Wallet", "debit"], "receiver": "self",
                "parameters": [], "result_view": {"type": node_id('c'), "members": []},
                "outcomes": [{"path": ["Err", "Short"], "tag": "short"}, {"path": ["Ok"], "tag": "success"}],
                "type_arguments": [["Currency"], ["Unit"]],
                "effects": ["account", "balance"],
                "executor": ["run"]
            }]
        });
        let limits = filament_canonical::Limits::new(4096);
        let typed: super::super::typed_terms::CheckedTerm =
            serde_json::from_value(body.clone()).unwrap();
        assert_eq!(serde_json::to_value(&typed).unwrap(), body);
        assert_eq!(
            filament_canonical::to_vec(&typed, limits).unwrap(),
            filament_canonical::to_vec(&body, limits).unwrap()
        );
        let mut permutation = body.clone();
        permutation["objects"][0]["constructor"]["arguments"]
            .as_array_mut()
            .unwrap()
            .swap(0, 1);
        let permuted: super::super::typed_terms::CheckedTerm =
            serde_json::from_value(permutation).unwrap();
        assert_ne!(
            filament_canonical::to_vec(&typed, limits).unwrap(),
            filament_canonical::to_vec(&permuted, limits).unwrap(),
        );

        let parse = |wire: serde_json::Value| {
            let node = node(wire);
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
            let mut cx = ReadContext::bounded(&bounds, &storage);
            let ctx = Parse::new(&mut cx, &[], 0, &node.node_id);
            let site = Site {
                node: &node,
                position: 0,
            };
            read_body(TermNode::of(&node.body), &site.body_at(), &ctx)
                .map_err(|defect| ctx.finish(defect))
        };
        let parsed = parse(body.clone()).unwrap_or_else(|_| panic!("valid binding suffix wire"));
        let constructor = parsed.objects[0].constructor.as_ref().unwrap();
        assert_eq!(constructor.arguments[0].as_ref(), "balance");
        assert!(
            matches!(&parsed.objects[0].fields[1].selector, FieldSelector::Getter(path) if path[1].as_ref() == "balance")
        );
        assert_eq!(parsed.frames[0].effects.as_ref().unwrap().len(), 2);
        assert_eq!(
            parsed.frames[0].outcomes.as_ref().unwrap()[0].tag.as_ref(),
            "short"
        );

        let mut both = body.clone();
        both["objects"][0]["fields"][1]["rust_field"] = json!("balance");
        let mut neither = body.clone();
        neither["objects"][0]["fields"][1]
            .as_object_mut()
            .unwrap()
            .remove("getter");
        let mut null_executor = body.clone();
        null_executor["frames"][0]["executor"] = serde_json::Value::Null;
        for invalid in [both, neither, null_executor] {
            assert!(
                serde_json::from_value::<super::super::typed_terms::CheckedTerm>(invalid.clone())
                    .is_err()
            );
            assert!(parse(invalid).is_err());
        }

        let mut unordered = body;
        unordered["frames"][0]["effects"] = json!(["balance", "account"]);
        let node = node(unordered.clone());
        let site = Site {
            node: &node,
            position: 0,
        };
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
        let mut cx = ReadContext::bounded(&bounds, &storage);
        let parsed = parse(unordered).unwrap_or_else(|_| panic!("order is checked after shape"));
        let Err(ValidationFailure::Refused(refusal)) = check_order(&site, &parsed, &mut cx) else {
            panic!("noncanonical effects must refuse");
        };
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            "/semantic_graph/nodes/0/body/frames/0/effects/1"
        );
    }

    #[trace("FR-451-AC-13")]
    #[test]
    fn binding_outcomes_refuse_a_repeated_path_with_distinct_model_tags() {
        use super::super::model_members::tests::{document, object_type, read, WIDGET};
        use super::super::model_members::{declaration_id, DeclarationForm};

        const RESULT: &str = "ix://acme/orders/Result";
        let mut context = object_type(WIDGET, &[], vec![]);
        context["operations"] = json!([{
            "identity": format!("{WIDGET}/act"),
            "name": "act",
            "params": [],
            "returns": {
                "typeRef": RESULT,
                "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true}
            }
        }]);
        let result = json!({
            "identity": RESULT,
            "kind": {"module": "acme/orders", "name": "variant"},
            "variants": [
                {"identity": format!("{RESULT}/Success"), "name": "Success", "payloadType": "ix://filament/native/Integer"},
                {"identity": format!("{RESULT}/Short"), "name": "Short"}
            ]
        });
        let mut selected = document(vec![context, result]);
        selected["constructs"].as_array_mut().unwrap().push(json!({
            "kind": {"module": "acme/orders", "name": "variant"},
            "construct": {"meaning": "filament.meaning.model.variant-type/v1"}
        }));
        let models = [read(&selected).expect("selected object, operation and result union")];
        let owned = |semantic_form: &str, form: DeclarationForm, declaration: &str| {
            let mut owned = node(json!({"term": "aggregate", "members": []}));
            owned.node_tag = "model".into();
            owned.semantic_form = semantic_form.into();
            owned.node_id = declaration_id("acme/orders", form, declaration);
            owned.semantic_type = owned.node_id.clone();
            owned.owner = Some(CheckedNodeOwner::Model {
                identity: "acme/orders".into(),
                node: declaration.into(),
            });
            owned
        };
        let context = owned("object_type", DeclarationForm::ObjectType, WIDGET);
        let result = owned("variant_type", DeclarationForm::VariantType, RESULT);
        let mut integer = node(json!({"term": "aggregate", "members": []}));
        integer.node_tag = "scalar_type".into();
        integer.semantic_form = "integer".into();
        integer.node_id = CheckedNodeId {
            package: "fixture".into(),
            path: vec![
                CheckedNodePathSegment::Name("scalar_type".into()),
                CheckedNodePathSegment::Name("integer".into()),
            ],
            ordinal: 0,
        };
        integer.semantic_type = integer.node_id.clone();

        let verify = |objects: serde_json::Value, outcomes: serde_json::Value| {
            let mut relation = node(json!({
                "term": "abstraction_relation",
                "objects": objects, "populations": [],
                "frames": [{
                    "context": context.node_id, "operation": "act",
                    "function": ["Widget", "act"], "receiver": "self", "parameters": [],
                    "result_view": {"type": result.node_id, "members": [
                        {"name": "Short", "rust_name": "Short", "view": {"type": result.node_id, "members": []}},
                        {"name": "Success", "rust_name": "Ok", "view": {"type": integer.node_id, "members": []}}
                    ]},
                    "outcomes": outcomes
                }]
            }));
            relation.dependencies = vec![
                context.node_id.clone(),
                result.node_id.clone(),
                integer.node_id.clone(),
            ];
            relation.dependencies.sort_unstable();
            let nodes = [relation, context.clone(), result.clone(), integer.clone()];
            let kinds = [
                CheckedNodeKind::Correspondence(CorrespondenceForm::AbstractionRelation),
                CheckedNodeKind::Model(ModelForm::ObjectType),
                CheckedNodeKind::Model(ModelForm::VariantType),
                CheckedNodeKind::ScalarType(ScalarTypeForm::Integer),
            ];
            let owners = ModelOwners::new(&models, &nodes, |_| Ok(())).unwrap();
            let index = nodes
                .iter()
                .enumerate()
                .map(|(p, n)| (&n.node_id, p))
                .collect::<GraphIndex<'_>>();
            let structural_keys = nodes
                .iter()
                .map(|node| std::sync::Arc::new(node.node_id.clone()))
                .collect::<Vec<_>>();
            let handles = nodes.each_ref().map(|node| node.body.clone());
            let rows = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
            let body_table = super::super::graph_storage::BodyTable::new(&handles, &rows);
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
            let mut cx = ReadContext::bounded(&bounds, &storage);
            cx.attach_bodies(&handles, &rows);
            validate_abstraction(
                &nodes,
                &kinds,
                &structural_keys,
                &index,
                &owners,
                &body_table,
                &mut cx,
            )
        };
        let outcomes =
            json!([{"path": ["Err", "Short"], "tag": "Short"}, {"path": ["Ok"], "tag": "Success"}]);
        verify(json!([]), outcomes.clone()).expect("the complete mapping of the admitted union");
        let mut duplicate_path = outcomes.clone();
        duplicate_path[1]["path"] = duplicate_path[0]["path"].clone();
        let Err(ValidationFailure::Refused(refusal)) = verify(json!([]), duplicate_path) else {
            panic!("repeated constructor path must refuse");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::UnpreservedModelMeaning)
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            "/semantic_graph/nodes/0/body/frames/0/outcomes/1/path"
        );

        let duplicate_tag_with_later_foreign_tag = json!([
            {"path": ["Err", "Short"], "tag": "Short"},
            {"path": ["Ok"], "tag": "Short"},
            {"path": ["Outside"], "tag": "Unlisted"}
        ]);
        let Err(ValidationFailure::Refused(refusal)) =
            verify(json!([]), duplicate_tag_with_later_foreign_tag)
        else {
            panic!("repeated and undeclared tags must refuse");
        };
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            "/semantic_graph/nodes/0/body/frames/0/outcomes/1/tag"
        );

        let constructor_with_earlier_foreign_argument = json!([{
            "type": context.node_id,
            "rust_type": ["Widget"],
            "constructor": {"path": ["Widget", "new"], "arguments": ["unknown", "repeat", "repeat"]},
            "fields": []
        }]);
        let Err(ValidationFailure::Refused(refusal)) =
            verify(constructor_with_earlier_foreign_argument, outcomes)
        else {
            panic!("undeclared and repeated constructor arguments must refuse");
        };
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            "/semantic_graph/nodes/0/body/objects/0/constructor/arguments/0"
        );
    }

    #[trace("FR-346-AC-10", "FR-451-AC-1")]
    #[test]
    fn value_view_type_resolves_flat_graph_operand_indices_before_comparison() {
        let scalar = |form: &str| {
            let id = CheckedNodeId {
                package: "pkg".into(),
                path: vec![
                    CheckedNodePathSegment::Name("scalar_type".into()),
                    CheckedNodePathSegment::Name(form.into()),
                ],
                ordinal: 0,
            };
            let mut node = node(json!({"term":"aggregate","members":[]}));
            node.node_id = id.clone();
            node.semantic_type = id;
            node.node_tag = "scalar_type".into();
            node.semantic_form = form.into();
            node
        };
        let integer = scalar("integer");
        let mut sequence = node(json!({"term":"aggregate","members":[]}));
        sequence.node_id = CheckedNodeId {
            package: "pkg".into(),
            path: vec![
                CheckedNodePathSegment::Name("composite_type".into()),
                CheckedNodePathSegment::Name("sequence".into()),
                CheckedNodePathSegment::Index(0),
            ],
            ordinal: 0,
        };
        sequence.semantic_type = sequence.node_id.clone();
        let mut wrapper = node(json!({"term":"aggregate","members":[]}));
        wrapper.node_id = CheckedNodeId {
            package: "pkg".into(),
            path: vec![
                CheckedNodePathSegment::Name("model".into()),
                CheckedNodePathSegment::Name("value_type".into()),
                CheckedNodePathSegment::Name("wrapper".into()),
            ],
            ordinal: 0,
        };
        wrapper.semantic_type = sequence.node_id.clone();
        let nodes = vec![
            integer,
            scalar("text"),
            scalar("decimal"),
            sequence,
            wrapper,
        ];
        let mut structural_keys: Vec<std::sync::Arc<CheckedNodeId>> = nodes
            .iter()
            .map(|node| std::sync::Arc::new(node.node_id.clone()))
            .collect();
        structural_keys[3] = std::sync::Arc::new(CheckedNodeId {
            package: "pkg".into(),
            path: vec![
                CheckedNodePathSegment::Name("composite_type".into()),
                CheckedNodePathSegment::Name("sequence".into()),
                CheckedNodePathSegment::Node(std::sync::Arc::new(nodes[0].node_id.clone())),
            ],
            ordinal: 0,
        });
        let expected = MemberType::DecimalRange(super::super::model_members::DecimalBounds {
            coefficient_min: -99999,
            coefficient_max: 99999,
            scale_min: 2,
            scale_max: 2,
        })
        .node_id("pkg")
        .expect("decimal range has a structural ID");
        let path = expected
            .path
            .iter()
            .map(|segment| match segment {
                CheckedNodePathSegment::Node(operand) => {
                    let index = nodes
                        .iter()
                        .position(|node| node.node_id == **operand)
                        .expect("decimal operands are graph nodes");
                    CheckedNodePathSegment::Index(
                        u64::try_from(index).expect("graph index fits wire segment"),
                    )
                }
                segment => segment.clone(),
            })
            .collect();
        let view = ValueView {
            type_id: CheckedNodeId {
                package: expected.package.clone(),
                path,
                ordinal: expected.ordinal,
            },
            members: Vec::new(),
        };
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
        let mut cx = ReadContext::bounded(&bounds, &storage);
        let resolved = resolved_value_view_type_id(&view, &structural_keys, &mut cx)
            .expect("graph operands resolve")
            .expect("all graph indices are present");
        assert_eq!(resolved, expected);

        let expected = MemberType::Collection {
            kind: super::super::model_members::CollectionKind::Sequence,
            element: Box::new(MemberType::Integer),
            bounds: Some((0, 8)),
        }
        .node_id("pkg")
        .expect("bounded sequence has a structural ID");
        let view = ValueView {
            type_id: CheckedNodeId {
                package: "pkg".into(),
                path: vec![
                    CheckedNodePathSegment::Name("bounded_domain".into()),
                    CheckedNodePathSegment::Name("collection_bounds".into()),
                    CheckedNodePathSegment::Name("min".into()),
                    CheckedNodePathSegment::Index(0),
                    CheckedNodePathSegment::Name("0".into()),
                    CheckedNodePathSegment::Name("max".into()),
                    CheckedNodePathSegment::Name("8".into()),
                    CheckedNodePathSegment::Index(3),
                ],
                ordinal: 0,
            },
            members: Vec::new(),
        };
        let resolved = resolved_value_view_type_id(&view, &structural_keys, &mut cx)
            .expect("nested graph operands resolve")
            .expect("all nested graph indices are present");
        assert_eq!(resolved, expected);

        let kinds = [
            CheckedNodeKind::ScalarType(ScalarTypeForm::Integer),
            CheckedNodeKind::ScalarType(ScalarTypeForm::Text),
            CheckedNodeKind::ScalarType(ScalarTypeForm::Decimal),
            CheckedNodeKind::CompositeType(super::super::CompositeTypeForm::Sequence),
            CheckedNodeKind::Model(ModelForm::ValueType),
        ];
        let index = GraphIndex::build(nodes.iter().map(|node| &node.node_id), &mut cx)
            .expect("graph index");
        let owners = ModelOwners::default();
        let graph = StepGraph {
            nodes: &nodes,
            kinds: &kinds,
            index: &index,
            owners: &owners,
            structural_keys: &structural_keys,
        };
        let wrapper_view = ValueView {
            type_id: nodes[4].node_id.clone(),
            members: Vec::new(),
        };
        assert!(
            value_view_type_matches(Some(&structural_keys[3]), &wrapper_view, &graph, &mut cx,)
                .expect("semantic type operand resolves through structural keys")
        );
    }

    #[trace("FR-451-AC-10", "FR-322-AC-380")]
    #[test]
    fn rational_range_tail_must_name_the_matching_base_and_keep_every_bound() {
        use CheckedNodePathSegment::{Name, Node};
        let key = |parts: &[&str]| CheckedNodeId {
            package: "pkg".into(),
            path: parts.iter().map(|part| Name((*part).into())).collect(),
            ordinal: 0,
        };
        let mut expected = key(&[
            "bounded_domain",
            "rational_range",
            "numerator_min",
            "-3",
            "numerator_max",
            "7",
            "denominator_min",
            "1",
            "denominator_max",
            "12",
        ]);
        let rational = key(&["scalar_type", "rational"]);
        let integer = key(&["scalar_type", "integer"]);
        expected
            .path
            .insert(3, Node(std::sync::Arc::new(integer.clone())));
        expected
            .path
            .push(Node(std::sync::Arc::new(rational.clone())));
        let mut actual = expected.clone();
        assert!(rational_range_matches(&expected, &actual, &rational));
        assert!(!rational_range_matches(&expected, &actual, &integer));
        assert!(!rational_range_matches(&integer, &actual, &rational));
        let mut wrong_bounds = expected.clone();
        wrong_bounds.path[10] = Name("13".into());
        assert!(!rational_range_matches(&wrong_bounds, &actual, &rational));
        actual
            .path
            .push(Node(std::sync::Arc::new(rational.clone())));
        assert!(!rational_range_matches(&expected, &actual, &rational));
        actual.path.pop();
        actual.path.pop();
        assert!(!rational_range_matches(&expected, &actual, &rational));
        actual.path.push(Node(std::sync::Arc::new(integer.clone())));
        assert!(!rational_range_matches(&expected, &actual, &integer));
        assert!(!rational_range_matches(&expected, &actual, &rational));
    }

    #[trace("FR-451-AC-10")]
    #[test]
    fn rational_views_require_two_distinct_fields_and_one_integer_target() {
        let nodes = ['a', 'b', 'c', 'd'].map(|digit| {
            let mut n = node(json!({}));
            n.node_id = node_id(digit);
            n
        });
        let kinds = [
            CheckedNodeKind::ScalarType(ScalarTypeForm::Integer),
            CheckedNodeKind::ScalarType(ScalarTypeForm::Rational),
            CheckedNodeKind::BoundedDomain(BoundedDomainForm::RationalRange),
            CheckedNodeKind::ScalarType(ScalarTypeForm::Integer),
        ];
        let index = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (&n.node_id, i))
            .collect::<GraphIndex<'_>>();
        let owners = ModelOwners::default();
        let graph = StepGraph {
            nodes: &nodes,
            kinds: &kinds,
            index: &index,
            owners: &owners,
            structural_keys: &[],
        };
        let relation = node(json!({}));
        let site = Site {
            node: &relation,
            position: 4,
        };
        let part = |name: &str, rust: &str| ValueViewMember {
            name: name.into(),
            rust_name: rust.into(),
            view: ValueView {
                type_id: nodes[0].node_id.clone(),
                members: vec![],
            },
        };
        let run = |view: &ValueView| {
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
            let mut cx = ReadContext::bounded(&bounds, &storage);
            cx.at_node(4, "correspondence");
            let path = Path::root().key("view");
            let at = Trail::Base(path.steps());
            view_ordered(view, &at, &site, &mut cx)?;
            check_value_view_members(view, &at, &site, &graph, &mut cx)
        };
        for parent in [1, 2] {
            let mut view = ValueView {
                type_id: nodes[parent].node_id.clone(),
                members: vec![],
            };
            run(&view).unwrap();
            let d = part("denominator", "d");
            let n = part("numerator", "n");
            view.members = vec![d.clone(), n.clone()];
            run(&view).unwrap();
            view.members.reverse();
            let Err(ValidationFailure::Refused(order)) = run(&view) else {
                panic!("noncanonical order")
            };
            assert_eq!(order.code, CheckedPackageRefusalCode::InvalidSemanticGraph);
            let mut wrong = n.clone();
            wrong.view.type_id = view.type_id.clone();
            let mut other = n.clone();
            other.view.type_id = nodes[3].node_id.clone();
            let mut nested = n.clone();
            nested.view.members.push(d.clone());
            for members in [
                vec![n.clone()],
                vec![d.clone(), part("denominator", "n")],
                vec![d.clone(), part("other", "n")],
                vec![d.clone(), part("numerator", "d")],
                vec![d.clone(), part("numerator", "bad field")],
                vec![d.clone(), wrong],
                vec![d.clone(), other],
                vec![d.clone(), nested],
                vec![d.clone(), n.clone(), part("other", "x")],
            ] {
                view.members = members;
                let Err(ValidationFailure::Refused(refusal)) = run(&view) else {
                    panic!("malformed Rational view")
                };
                assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
                assert_eq!(
                    refusal.cause,
                    Some(CheckedPackageRefusalCause::MalformedDeclaration)
                );
                assert_eq!(refusal.loci[0].path.as_ref().unwrap().as_str(), "/view");
            }
        }
    }

    fn node(body: serde_json::Value) -> CheckedSemanticNodeV2<CheckedJson> {
        serde_json::from_value(json!({"node_id":node_id('a'),"schema_version":"filament.checked-semantic-graph/v2","node_tag":"correspondence","semantic_form":"abstraction_relation","semantic_type":node_id('a'),"dependencies":[],"occurrences":[],"body":body})).unwrap()
    }

    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn abstraction_document_projects_original_rows_with_live_storage_and_target_fault() {
        for target in [false, true] {
            let body = if target {
                json!({"term":"abstraction_relation","objects":[{"type":{"package":"pkg","path":[{"operand":0}],"ordinal":0},"rust_type":["Thing"],"fields":[]}],"populations":[],"frames":[]})
            } else {
                json!({"term":"abstraction_relation","objects":[],"populations":[],"frames":[]})
            };
            let mut nodes = [node(body)];
            if target {
                nodes[0].dependencies = vec![CheckedNodeId {
                    package: "pkg".into(),
                    path: vec![crate::checked_package::shared::CheckedNodePathSegment::Index(42)],
                    ordinal: 0,
                }];
            }
            let kinds = [CheckedNodeKind::Correspondence(
                CorrespondenceForm::AbstractionRelation,
            )];
            let index = nodes
                .iter()
                .enumerate()
                .map(|(p, n)| (&n.node_id, p))
                .collect::<GraphIndex<'_>>();
            let structural_keys = nodes
                .iter()
                .map(|node| std::sync::Arc::new(node.node_id.clone()))
                .collect::<Vec<_>>();
            let handles = [nodes[0].body.clone()];
            let rows = [vec![crate::CheckedOperandEntry::Node(42)]];
            let body_table = super::super::graph_storage::BodyTable::new(&handles, &rows);
            let owners = ModelOwners::default();
            let run = |limit| {
                let bounds = crate::checked_package::v2::test_unbounded_bounds();
                let storage = StorageBudget::new(StorageClass::Workspace, limit);
                let mut result = None;
                let measured = allocation_counter::measure(|| {
                    let mut cx = ReadContext::bounded(&bounds, &storage);
                    cx.attach_bodies(&handles, &rows);
                    result = Some(validate_abstraction(
                        &nodes,
                        &kinds,
                        &structural_keys,
                        &index,
                        &owners,
                        &body_table,
                        &mut cx,
                    ));
                });
                (result.unwrap(), measured.bytes_total, storage)
            };
            let (result, _, budget) = run(u64::MAX);
            if target {
                let Err(ValidationFailure::Refused(refusal)) = result else {
                    panic!("missing resolved target");
                };
                assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
                assert_eq!(
                    refusal.loci[0].path.as_ref().unwrap().as_str(),
                    "/semantic_graph/nodes/0/body/objects/0"
                );
            } else {
                result.unwrap();
            }
            drop(budget);
            let needed =
                smallest_unstopped(|limit| run(limit).0.as_ref().is_err_and(is_storage_failure));
            assert!(needed > 0);
            assert_eq!(run(needed).0.is_ok(), !target);
            let (short, _, budget) = run(needed - 1);
            assert!(short.as_ref().is_err_and(is_storage_failure), "{short:?}");
            drop(short);
            assert_eq!(budget.live(), 0);
        }
    }

    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn abstraction_model_resolution_drift_keeps_diagnostic_and_one_short_storage_stop() {
        use super::super::model_members::tests::{document, object_type, read, WIDGET};
        let models = [read(&document(vec![object_type(WIDGET, &[], vec![])])).unwrap()];
        let mut declaring = node(json!({"term":"aggregate","members":[]}));
        declaring.node_tag = "model".into();
        declaring.semantic_form = "object_type".into();
        declaring.node_id = super::super::model_members::declaration_id(
            "acme/orders",
            super::super::model_members::DeclarationForm::ObjectType,
            WIDGET,
        );
        declaring.semantic_type = declaring.node_id.clone();
        declaring.owner = Some(CheckedNodeOwner::Model {
            identity: "acme/orders".into(),
            node: WIDGET.into(),
        });
        let nodes = [declaring];
        let kinds = [CheckedNodeKind::Model(ModelForm::ObjectType)];
        let owners = ModelOwners::new(&models, &nodes, |_| Ok(())).unwrap();
        let index = nodes
            .iter()
            .enumerate()
            .map(|(p, n)| (&n.node_id, p))
            .collect::<GraphIndex<'_>>();
        let graph = StepGraph {
            nodes: &nodes,
            kinds: &kinds,
            index: &index,
            owners: &owners,
            structural_keys: &[],
        };
        let entry = ObjectEntry {
            type_id: nodes[0].node_id.clone(),
            rust_type: vec!["Widget".into()],
            identity_field: None,
            constructor: None,
            fields: vec![FieldEntry {
                name: "absent".into(),
                selector: FieldSelector::Field("field".into()),
                conversion: None,
                view: ValueView {
                    type_id: nodes[0].node_id.clone(),
                    members: Vec::new(),
                },
            }],
        };
        let at = Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(7)
            .key("body")
            .key("objects")
            .index(0);
        let run = |limit| {
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let storage = StorageBudget::new(StorageClass::Workspace, limit);
            let mut result = None;
            let measured = allocation_counter::measure(|| {
                let mut cx = ReadContext::bounded(&bounds, &storage);
                cx.at_node(7, "correspondence");
                result = Some(check_object(&entry, &at, &graph, &mut cx));
            });
            (result.unwrap(), measured.bytes_total, storage)
        };
        let (result, _, budget) = run(u64::MAX);
        let Err(ValidationFailure::Refused(refusal)) = result else {
            panic!("unexposed field");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            "/semantic_graph/nodes/7/body/objects/0/fields/0"
        );
        drop(budget);
        let needed =
            smallest_unstopped(|limit| run(limit).0.as_ref().is_err_and(is_storage_failure));
        assert!(needed > 0);
        assert!(matches!(run(needed).0, Err(ValidationFailure::Refused(_))));
        let (short, _, short_budget) = run(needed - 1);
        assert!(short.as_ref().is_err_and(is_storage_failure), "{short:?}");
        drop(short);
        assert_eq!(short_budget.live(), 0);
    }
}
