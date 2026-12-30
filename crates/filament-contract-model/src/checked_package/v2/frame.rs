//! FSpec FR-340 frame bodies: the closed `{term: "frame", modifies, creates,
//! deletes, deletes_scoped}` body of a `state`/`frame` node, and the frame step of the
//! reader order.
//!
//! [`read_frame_body`] is the shape check the per-node body loop runs: each
//! member an array of distinct entries, `creates` and `deletes` of node keys
//! and `modifies` of `FrameModifiesEntry` values, `{kind: "relationship",
//! declaration}` or `{kind: "field", declaration, name, scope}`, and
//! `deletes_scoped` of receiver or named parameter entries. A shape defect
//! refuses as `invalid_semantic_graph` at the entry, a repeated entry at its second
//! occurrence.
//!
//! [`validate_frame_semantics`] is the frame step, run after every
//! graph-shape and declaration refusal. For each frame node, in
//! ascending structural node-id order, it collects every meaning-join defect:
//!
//! - the frame's `semantic_type` names no node (`missing-name`) or a node
//!   that is not an operation-bearing object type, process or state machine
//!   (`malformed-declaration`);
//! - an entry whose node key is not among the frame's `dependencies` or
//!   names no node (`missing-name`), or names a node its kind or member
//!   cannot carry (`malformed-declaration`);
//! - a field entry whose name does not resolve among the fields of its
//!   declaring node (FR-322 "Model-owned members" steps 2 and 3): the owner
//!   refusal, `missing-name` for no field of that name, `ambiguous-name` for
//!   two.
//! - a receiver-scoped field or deletion on a process or state-machine frame
//!   (`malformed-declaration`), after member joins and before order checks.
//!
//! A field entry's name resolves through the selected domain package only
//! when its declaring node is a model declaration node (the scope FR-038's
//! "Model-owned members" gives the resolution). A declaring node that carries
//! its own `declaration` is declared by this package's source, names no
//! member in its body, and is not resolved against any domain package.
//!
//! The reported meaning defect is the least by (position, entry declaration id,
//! field name), positions ordered `semantic_type`, `modifies`, `creates`,
//! `deletes`. A conflicting pair of field scopes follows other meaning defects
//! and precedes order checks. With no meaning defect, a member not strictly ascending by
//! its order key refuses as `invalid_semantic_graph` at the frame body,
//! located at the frame node. The first frame carrying a defect is reported.

use super::graph_storage::GraphIndex;
use super::identity::is_identifier;
use super::model_members::{MemberKind, ModelOwners, ModelRefusal};
use super::stage_storage::{self, Path, Refusal, Site};
use super::PackageReadStage;
use super::{
    BodyTerm, CheckedFieldScope, CheckedFrameModification, CheckedNodeKind, CheckedScopedDeletion,
    CheckedTerm, FrameEntryKind, ModelForm, RawSemanticNodeV2 as CheckedSemanticNodeV2,
    ReadContext, RelationForm, TermNode,
};
use crate::checked_package::common::{Trail, ValidationFailure};
use crate::checked_package::shared::CheckedOperandEntry;
use crate::checked_package::shared::CheckedPackageRefusalCause;
use crate::checked_package::shared::{CheckedNodeId, CheckedPackageRefusalCode};

/// One `modifies` entry.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum ModifiesEntry {
    /// `{kind: "relationship", declaration}`.
    Relationship { declaration: CheckedNodeId },
    /// `{kind: "field", declaration, name, scope}`.
    Field {
        declaration: CheckedNodeId,
        name: Box<str>,
        scope: FieldScope,
    },
}

/// Scope of a field write grant.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum FieldScope {
    EveryObject,
    Receiver,
}

impl FieldScope {
    #[ix_trace_rs::string_edge]
    fn from_wire(value: &str) -> Option<Self> {
        match value {
            "every-object" => Some(Self::EveryObject),
            "receiver" => Some(Self::Receiver),
            _ => None,
        }
    }
}

/// One scoped deletion grant.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum DeletesScopedEntry {
    Receiver,
    Parameter { name: Box<str> },
}

impl ModifiesEntry {
    fn declaration(&self) -> &CheckedNodeId {
        match self {
            Self::Relationship { declaration } | Self::Field { declaration, .. } => declaration,
        }
    }

    /// The field name, empty for a relationship entry.
    fn name(&self) -> &str {
        match self {
            Self::Relationship { .. } => "",
            Self::Field { name, .. } => name,
        }
    }

    /// FR-340's order key: the declaration id, field name, then scope.
    fn order_key(&self) -> (&CheckedNodeId, &str, Option<FieldScope>) {
        let scope = match self {
            Self::Relationship { .. } => None,
            Self::Field { scope, .. } => Some(*scope),
        };
        (self.declaration(), self.name(), scope)
    }
}

/// A frame body as the wire carries it, entries in wire order.
#[derive(Debug, Default)]
pub(super) struct FrameBody {
    pub(super) modifies: Vec<ModifiesEntry>,
    pub(super) creates: Vec<CheckedNodeId>,
    pub(super) deletes: Vec<CheckedNodeId>,
    pub(super) deletes_scoped: Vec<DeletesScopedEntry>,
    _storage: Option<filament_exact::StorageLease>,
}

impl FrameBody {
    /// Retains the already validated frame as the public typed term. This
    /// avoids a second generic JSON decode of nested structural node IDs.
    /// Copies the retained typed representation using the same caller's read context.
    pub(super) fn checked_term(
        &self,
        cx: &mut ReadContext,
    ) -> Result<CheckedTerm, ValidationFailure> {
        let mut modifies = cx.vec(self.modifies.len())?;
        for entry in &self.modifies {
            modifies.push(match entry {
                ModifiesEntry::Relationship { declaration } => {
                    CheckedFrameModification::Relationship {
                        declaration: cx.clone_id(declaration)?,
                    }
                }
                ModifiesEntry::Field {
                    declaration,
                    name,
                    scope,
                } => CheckedFrameModification::Field {
                    declaration: cx.clone_id(declaration)?,
                    name: cx.boxed_str(name)?,
                    scope: match scope {
                        FieldScope::EveryObject => CheckedFieldScope::EveryObject,
                        FieldScope::Receiver => CheckedFieldScope::Receiver,
                    },
                },
            });
        }
        let mut creates = cx.vec(self.creates.len())?;
        for id in &self.creates {
            creates.push(cx.clone_id(id)?);
        }
        let mut deletes = cx.vec(self.deletes.len())?;
        for id in &self.deletes {
            deletes.push(cx.clone_id(id)?);
        }
        let mut deletes_scoped = cx.vec(self.deletes_scoped.len())?;
        for entry in &self.deletes_scoped {
            deletes_scoped.push(match entry {
                DeletesScopedEntry::Receiver => CheckedScopedDeletion::Receiver,
                DeletesScopedEntry::Parameter { name } => CheckedScopedDeletion::Parameter {
                    name: cx.boxed_str(name)?,
                },
            });
        }
        Ok(CheckedTerm::Frame {
            modifies: cx.retained(modifies),
            creates: cx.retained(creates),
            deletes: cx.retained(deletes),
            deletes_scoped: cx.retained(deletes_scoped),
        })
    }
}

/// Reads a `state`/`frame` node's body at `at`, returning it and its work:
/// one unit for the body and one per entry.
pub(super) fn read_frame_body(
    body: TermNode<'_>,
    row: &[CheckedOperandEntry],
    cx: &mut ReadContext,
    at: &Trail<'_>,
) -> Result<(FrameBody, u64), ValidationFailure> {
    let allocation_start = cx.read_allocation_mark();
    let invalid = |position: &Trail<'_>| {
        ValidationFailure::refused(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            position.pointer(),
        )
    };
    if !body.is_object() {
        return Err(invalid(at));
    }
    if !body.exact_members(&["term", "modifies", "creates", "deletes", "deletes_scoped"]) {
        return Err(invalid(at));
    }
    if body.kind() != Some(BodyTerm::Frame) {
        return Err(invalid(&at.key("term")));
    }
    let entries =
        |key: &str| -> Result<crate::checked_package::v2::TermItems<'_>, ValidationFailure> {
            body.get(key)
                .and_then(TermNode::items)
                .ok_or_else(|| invalid(&at.key(key)))
        };
    let modifies_at = at.key("modifies");
    let modifies_items = entries("modifies")?;
    let mut modifies = cx.vec(modifies_items.len())?;
    for (index, entry) in modifies_items.enumerate() {
        let parsed = read_modifies_entry(entry, row, cx, &modifies_at.index(index))?;
        cx.push(&mut modifies, parsed)?;
    }
    reject_repeat(&modifies, &modifies_at)?;
    let creates_at = at.key("creates");
    let creates = read_node_keys(entries("creates")?, row, cx, &creates_at)?;
    reject_repeat(&creates, &creates_at)?;
    let deletes_at = at.key("deletes");
    let deletes = read_node_keys(entries("deletes")?, row, cx, &deletes_at)?;
    reject_repeat(&deletes, &deletes_at)?;
    let deletes_scoped_at = at.key("deletes_scoped");
    let deletes_items = entries("deletes_scoped")?;
    let mut deletes_scoped = cx.vec(deletes_items.len())?;
    for (index, entry) in deletes_items.enumerate() {
        let parsed = read_deletes_scoped_entry(entry, cx, &deletes_scoped_at.index(index))?;
        cx.push(&mut deletes_scoped, parsed)?;
    }
    reject_repeat(&deletes_scoped, &deletes_scoped_at)?;
    let count = |len: usize| u64::try_from(len).unwrap_or(u64::MAX);
    let work = 1_u64
        .saturating_add(count(modifies.len()))
        .saturating_add(count(creates.len()))
        .saturating_add(count(deletes.len()));
    let work = work.saturating_add(count(deletes_scoped.len()));
    let modifies = cx.retained(modifies);
    let deletes_scoped = cx.retained(deletes_scoped);
    let allocation_end = cx.read_allocation_mark();
    let frame_storage = cx.take_read_allocation(allocation_end.saturating_sub(allocation_start));
    Ok((
        FrameBody {
            modifies,
            creates,
            deletes,
            deletes_scoped,
            _storage: Some(frame_storage),
        },
        work,
    ))
}

/// A repeated entry refuses at its second occurrence.
fn reject_repeat<T: Ord>(entries: &[T], at: &Trail<'_>) -> Result<(), ValidationFailure> {
    match entries
        .iter()
        .enumerate()
        .find_map(|(index, entry)| entries.get(..index)?.contains(entry).then_some(index))
    {
        Some(index) => Err(ValidationFailure::refused(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            at.index(index).pointer(),
        )),
        None => Ok(()),
    }
}

/// One node key, located at the entry that holds it.
fn read_node_key(
    value: TermNode<'_>,
    row: &[CheckedOperandEntry],
    cx: &mut ReadContext,
    at: &Trail<'_>,
) -> Result<CheckedNodeId, ValidationFailure> {
    cx.read_id(value, row)?.valid().ok_or_else(|| {
        ValidationFailure::refused(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            at.pointer(),
        )
    })
}

fn read_node_keys(
    values: crate::checked_package::v2::TermItems<'_>,
    row: &[CheckedOperandEntry],
    cx: &mut ReadContext,
    at: &Trail<'_>,
) -> Result<Vec<CheckedNodeId>, ValidationFailure> {
    let count = values.len();
    let mut keys = cx.vec(count)?;
    for (index, value) in values.enumerate() {
        let key = read_node_key(value, row, cx, &at.index(index))?;
        cx.push(&mut keys, key)?;
    }
    Ok(cx.retained(keys))
}

/// One `FrameModifiesEntry` at `at`; any other shape refuses at the entry.
// Decodes a modifies entry's `kind`.
fn read_modifies_entry(
    entry: TermNode<'_>,
    row: &[CheckedOperandEntry],
    cx: &mut ReadContext,
    at: &Trail<'_>,
) -> Result<ModifiesEntry, ValidationFailure> {
    let invalid = || {
        ValidationFailure::refused(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            at.pointer(),
        )
    };
    if !entry.is_object() {
        return Err(invalid());
    }
    let kind = entry
        .get("kind")
        .and_then(TermNode::as_str)
        .unwrap_or_default();
    let kind = FrameEntryKind::from_wire(kind).ok_or_else(invalid)?;
    let members: &[&str] = match kind {
        FrameEntryKind::Relationship => &["kind", "declaration"],
        FrameEntryKind::Field => &["kind", "declaration", "name", "scope"],
    };
    if !entry.exact_members(members) {
        return Err(invalid());
    }
    let declaration = read_node_key(entry.get("declaration").ok_or_else(invalid)?, row, cx, at)?;
    Ok(match kind {
        FrameEntryKind::Relationship => ModifiesEntry::Relationship { declaration },
        FrameEntryKind::Field => {
            let name = entry
                .get("name")
                .and_then(TermNode::as_str)
                .filter(|name| is_identifier(name))
                .ok_or_else(invalid)?;
            let scope = entry
                .get("scope")
                .and_then(TermNode::as_str)
                .and_then(FieldScope::from_wire)
                .ok_or_else(invalid)?;
            ModifiesEntry::Field {
                declaration,
                name: cx.boxed_str(name)?,
                scope,
            }
        }
    })
}

/// One closed scoped-deletion entry at `at`.
fn read_deletes_scoped_entry(
    entry: TermNode<'_>,
    cx: &mut ReadContext,
    at: &Trail<'_>,
) -> Result<DeletesScopedEntry, ValidationFailure> {
    let invalid = || {
        ValidationFailure::refused(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            at.pointer(),
        )
    };
    if !entry.is_object() {
        return Err(invalid());
    }
    match entry.get("kind").and_then(TermNode::as_str) {
        Some("receiver") if entry.exact_members(&["kind"]) => Ok(DeletesScopedEntry::Receiver),
        Some("parameter") if entry.exact_members(&["kind", "name"]) => {
            let name = entry
                .get("name")
                .and_then(TermNode::as_str)
                .filter(|name| is_identifier(name))
                .ok_or_else(invalid)?;
            Ok(DeletesScopedEntry::Parameter {
                name: cx.boxed_str(name)?,
            })
        }
        _ => Err(invalid()),
    }
}

/// A frame body position, in FR-340's tie-break order.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Position {
    SemanticType,
    Modifies,
    Creates,
    Deletes,
    DeletesScoped,
}

impl Position {
    const fn wire_key(self) -> &'static str {
        match self {
            Self::SemanticType => "semantic_type",
            Self::Modifies => "modifies",
            Self::Creates => "creates",
            Self::Deletes => "deletes",
            Self::DeletesScoped => "deletes_scoped",
        }
    }
}

/// One meaning-join defect of a frame node; [`MeaningDefect::rank`] selects
/// the reported one.
#[derive(Clone, Debug)]
struct MeaningDefect<'a> {
    position: Position,
    node_id: &'a CheckedNodeId,
    name: &'a str,
    /// The entry's index in its member array; `None` for `semantic_type`.
    entry: Option<usize>,
    refusal: ModelRefusal,
}

impl<'a> MeaningDefect<'a> {
    /// Position, then entry declaration id, then field name.
    fn rank(&self) -> (Position, &CheckedNodeId, &str) {
        (self.position, self.node_id, self.name)
    }

    fn keep_least(self, held: &mut Option<Self>) {
        if held.as_ref().is_none_or(|best| self.rank() < best.rank()) {
            *held = Some(self);
        }
    }
}

/// The graph the frame and state steps read.
pub(super) struct StepGraph<'a, 'm, Body = super::CheckedJson> {
    pub(super) nodes: &'a [super::CheckedSemanticNodeV2<Body>],
    pub(super) kinds: &'a [CheckedNodeKind],
    pub(super) index: &'a GraphIndex<'a>,
    pub(super) owners: &'a ModelOwners<'m>,
    /// Structural graph IDs rebuilt by the NodeIndex step for resolving flat
    /// operand indices retained in value views.
    pub(super) structural_keys: &'a [std::sync::Arc<CheckedNodeId>],
}

impl<Body> StepGraph<'_, '_, Body> {
    pub(super) fn node(
        &self,
        id: &CheckedNodeId,
    ) -> Option<(&super::CheckedSemanticNodeV2<Body>, CheckedNodeKind)> {
        let position = *self.index.get(id)?;
        Some((self.nodes.get(position)?, *self.kinds.get(position)?))
    }

    /// Every node of `kind`, as `(position, node)`, in ascending node-id order.
    pub(super) fn each(
        &self,
        kind: CheckedNodeKind,
    ) -> impl Iterator<Item = (usize, &super::CheckedSemanticNodeV2<Body>)> + '_ {
        self.index.values().filter_map(move |&position| {
            (self.kinds.get(position) == Some(&kind))
                .then(|| self.nodes.get(position).map(|node| (position, node)))
                .flatten()
        })
    }
}

/// Joins a reference `target` held by `holder` to a declared dependency of
/// the admitted kind: `missing-name` when it is not among `holder`'s
/// `dependencies` or names no node, `malformed-declaration` for another kind.
pub(super) fn join<'g, Body>(
    holder: &super::CheckedSemanticNodeV2<Body>,
    target: &CheckedNodeId,
    admits: impl Fn(CheckedNodeKind) -> bool,
    graph: &'g StepGraph<'_, '_, Body>,
) -> Result<(&'g super::CheckedSemanticNodeV2<Body>, CheckedNodeKind), ModelRefusal> {
    let (node, kind) = graph
        .node(target)
        .filter(|_| holder.dependencies.contains(target))
        .ok_or(ModelRefusal::missing_name())?;
    if admits(kind) {
        Ok((node, kind))
    } else {
        Err(ModelRefusal::malformed())
    }
}

/// Which node kinds an entry of one member may name.
fn creates_or_deletes(kind: CheckedNodeKind) -> bool {
    matches!(
        kind,
        CheckedNodeKind::Model(ModelForm::ObjectType | ModelForm::Process)
    )
}

fn relationship_entry(kind: CheckedNodeKind) -> bool {
    kind == CheckedNodeKind::Relation(RelationForm::Relationship)
}

fn field_entry(kind: CheckedNodeKind) -> bool {
    matches!(
        kind,
        CheckedNodeKind::Model(
            ModelForm::ObjectType
                | ModelForm::RecordValueType
                | ModelForm::Process
                | ModelForm::StateMachine
        )
    )
}

/// The frame step: every `state`/`frame` node, in ascending node-id
/// order, reporting the first one carrying a defect. `frames` holds each
/// frame node's key, position and body as [`read_frame_body`] read them.
pub(super) fn validate_frame_semantics(
    frames: &mut [(&CheckedNodeId, usize, FrameBody)],
    nodes: &[CheckedSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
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
    frames.sort_unstable_by(|a, b| a.0.cmp(b.0));
    for (node_id, position, body) in frames.iter() {
        let Some(node) = nodes.get(*position) else {
            continue;
        };
        if let Some(failure) = frame_defect(node_id, node, *position, body, &graph, cx)? {
            return Err(failure);
        }
    }
    Ok(())
}

/// The one refusal FR-340 selects for a frame node, or `None`.
fn frame_defect(
    frame_id: &CheckedNodeId,
    frame: &CheckedSemanticNodeV2,
    frame_position: usize,
    body: &FrameBody,
    graph: &StepGraph<'_, '_>,
    cx: &mut ReadContext,
) -> Result<Option<ValidationFailure>, ValidationFailure> {
    let mut defect = None;
    let receiver_scoped = matches!(
        graph.node(&frame.semantic_type),
        Some((
            _,
            CheckedNodeKind::Model(ModelForm::Process | ModelForm::StateMachine)
        ))
    );
    match graph.node(&frame.semantic_type) {
        Some((
            _,
            CheckedNodeKind::Model(
                ModelForm::ObjectType | ModelForm::Process | ModelForm::StateMachine,
            ),
        )) => {}
        found => MeaningDefect {
            position: Position::SemanticType,
            node_id: &frame.semantic_type,
            name: "",
            entry: None,
            refusal: if found.is_some() {
                ModelRefusal::malformed()
            } else {
                ModelRefusal::missing_name()
            },
        }
        .keep_least(&mut defect),
    }
    for (entry_index, entry) in body.modifies.iter().enumerate() {
        let admits = match entry {
            ModifiesEntry::Relationship { .. } => relationship_entry,
            ModifiesEntry::Field { .. } => field_entry,
        };
        let refusal = match join(frame, entry.declaration(), admits, graph) {
            Err(refusal) => Some(refusal),
            Ok((node, kind)) => match entry {
                ModifiesEntry::Relationship { .. } => None,
                ModifiesEntry::Field { name, scope, .. } => {
                    match resolve_field(node, kind, name, graph, cx)? {
                        Some(refusal) => Some(refusal),
                        None if receiver_scoped && *scope == FieldScope::Receiver => {
                            Some(ModelRefusal::malformed())
                        }
                        None => None,
                    }
                }
            },
        };
        if let Some(refusal) = refusal {
            MeaningDefect {
                position: Position::Modifies,
                node_id: entry.declaration(),
                name: entry.name(),
                entry: Some(entry_index),
                refusal,
            }
            .keep_least(&mut defect);
        }
    }
    for (position, entries) in [
        (Position::Creates, &body.creates),
        (Position::Deletes, &body.deletes),
    ] {
        for (entry_index, entry) in entries.iter().enumerate() {
            if let Err(refusal) = join(frame, entry, creates_or_deletes, graph) {
                MeaningDefect {
                    position,
                    node_id: entry,
                    name: "",
                    entry: Some(entry_index),
                    refusal,
                }
                .keep_least(&mut defect);
            }
        }
    }
    if receiver_scoped && body.deletes_scoped.contains(&DeletesScopedEntry::Receiver) {
        MeaningDefect {
            position: Position::DeletesScoped,
            node_id: frame_id,
            name: "",
            entry: None,
            refusal: ModelRefusal::malformed(),
        }
        .keep_least(&mut defect);
    }
    if let Some(defect) = defect {
        let at = Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(frame_position);
        let path = match defect.entry {
            _ if defect.position == Position::DeletesScoped => at,
            None => at.key(defect.position.wire_key()),
            Some(entry) => at.key("body").key(defect.position.wire_key()).index(entry),
        };
        return Ok(Some(stage_storage::refuse(
            cx,
            &Site::new(PackageReadStage::Graph, frame_position, "state", path),
            Refusal::new(defect.refusal.code, path)
                .because(defect.refusal.cause)
                .at_node(defect.node_id),
        )));
    }
    let modifies_at = Path::root()
        .key("semantic_graph")
        .key("nodes")
        .index(frame_position)
        .key("body")
        .key("modifies");
    let field_count = body
        .modifies
        .iter()
        .filter(|entry| matches!(entry, ModifiesEntry::Field { .. }))
        .count();
    let mut scopes: stage_storage::ScratchVec<(&CheckedNodeId, &str, FieldScope, usize)> =
        stage_storage::scratch_vec(
            cx,
            &Site::new(
                PackageReadStage::Graph,
                frame_position,
                "state",
                modifies_at,
            ),
            field_count,
        )?;
    for (entry_index, entry) in body.modifies.iter().enumerate() {
        if let ModifiesEntry::Field {
            declaration,
            name,
            scope,
        } = entry
        {
            scopes.push((declaration, name, *scope, entry_index));
        }
    }
    // Repeated keys follow wire position, preserving the last-seen scope
    // and the first conflicting pair for the least declaration/name key.
    scopes
        .sort_unstable_by(|left, right| (left.0, left.1, left.3).cmp(&(right.0, right.1, right.3)));
    let conflict = scopes.windows(2).find_map(|pair| {
        let (earlier, current) = (pair[0], pair[1]);
        (earlier.0 == current.0 && earlier.1 == current.1 && earlier.2 != current.2).then_some((
            current.0,
            if current.2 == FieldScope::Receiver {
                current.3
            } else {
                earlier.3
            },
        ))
    });
    if let Some((declaration, receiver_index)) = conflict {
        let path = modifies_at.index(receiver_index);
        return Ok(Some(stage_storage::refuse(
            cx,
            &Site::new(PackageReadStage::Graph, frame_position, "state", path),
            Refusal::new(CheckedPackageRefusalCode::InvalidModelBinding, path)
                .because(CheckedPackageRefusalCause::ConflictingBinding)
                .at_node(declaration),
        )));
    }
    let modifies_ordered = body
        .modifies
        .windows(2)
        .all(|pair| pair[0].order_key() < pair[1].order_key());
    let scoped_ordered = body.deletes_scoped.windows(2).all(|pair| pair[0] < pair[1]);
    let in_order = modifies_ordered
        && scoped_ordered
        && body.creates.windows(2).all(|pair| pair[0] < pair[1])
        && body.deletes.windows(2).all(|pair| pair[0] < pair[1]);
    if in_order {
        Ok(None)
    } else {
        let path = Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(frame_position)
            .key("body");
        Ok(Some(stage_storage::refuse(
            cx,
            &Site::new(PackageReadStage::Graph, frame_position, "state", path),
            Refusal::new(CheckedPackageRefusalCode::InvalidSemanticGraph, path).at_node(frame_id),
        )))
    }
}

/// A field entry's name among the fields of its declaring node.
///
/// A selected object or record declaration resolves through its effective
/// fields. Anonymous and source-declared records carry no selected fields.
fn resolve_field(
    declaring: &CheckedSemanticNodeV2,
    kind: CheckedNodeKind,
    name: &str,
    graph: &StepGraph<'_, '_>,
    cx: &mut ReadContext,
) -> Result<Option<ModelRefusal>, ValidationFailure> {
    if (kind == CheckedNodeKind::Model(ModelForm::RecordValueType)
        && !matches!(
            declaring.owner.as_ref(),
            Some(super::CheckedNodeOwner::Model { .. })
        ))
        || !graph
            .owners
            .is_model_declaration_node(declaring, kind.tag())
    {
        return Ok(None);
    }
    Ok(
        match graph
            .owners
            .resolve_member(declaring, MemberKind::Field, name, cx)?
        {
            Ok(_) => None,
            Err(refusal) if refusal == ModelRefusal::ineligible() => {
                Some(ModelRefusal::missing_name())
            }
            Err(refusal) => Some(refusal),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::{creates_or_deletes, field_entry, is_identifier, relationship_entry};
    use crate::checked_package::v2::{CheckedNodeKind, ModelForm, RelationForm};
    use ix_trace_rs::trace;

    fn admitted(admits: fn(CheckedNodeKind) -> bool) -> Vec<CheckedNodeKind> {
        CheckedNodeKind::all()
            .into_iter()
            .filter(|kind| admits(*kind))
            .collect()
    }

    /// A `creates` or `deletes` entry names exactly a `model`/`object_type`
    /// or `model`/`process` node, over every kind the closed vocabularies
    /// produce.
    #[trace("TC-053", "FR-038-AC-12")]
    #[test]
    fn tc_053_creates_and_deletes_admit_exactly_object_types_and_processes() {
        assert_eq!(
            admitted(creates_or_deletes),
            [
                CheckedNodeKind::Model(ModelForm::ObjectType),
                CheckedNodeKind::Model(ModelForm::Process),
            ]
        );
    }

    /// A relationship entry names exactly a `relation`/`relationship` node
    /// and a field entry exactly a field-bearing model declaration; no
    /// systems form is a declaring node.
    #[trace("TC-056", "FR-040-AC-2")]
    #[test]
    fn tc_056_modifies_entries_admit_exactly_their_declaring_kinds() {
        assert_eq!(
            admitted(relationship_entry),
            [CheckedNodeKind::Relation(RelationForm::Relationship)]
        );
        assert_eq!(
            admitted(field_entry),
            [
                CheckedNodeKind::Model(ModelForm::ObjectType),
                CheckedNodeKind::Model(ModelForm::RecordValueType),
                CheckedNodeKind::Model(ModelForm::StateMachine),
                CheckedNodeKind::Model(ModelForm::Process),
            ]
        );
    }

    #[trace("TC-056")]
    #[test]
    fn tc_056_field_names_are_identifiers() {
        for name in ["total", "_x", "a1", "A_b"] {
            assert!(is_identifier(name), "{name}");
        }
        for name in ["", "1a", "a-b", "a b", "é"] {
            assert!(!is_identifier(name), "{name}");
        }
    }
}

#[cfg(test)]
mod document_storage_tests {
    use super::super::{CheckedJson, ReadContext};
    use super::*;
    use crate::checked_package::common::storage_probe::{is_storage_failure, smallest_unstopped};
    use ix_trace_rs::trace;
    use serde_json::json;

    fn unbounded_context() -> ReadContext<'static> {
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        ReadContext::bounded(&bounds, &storage)
    }

    fn document() -> CheckedJson {
        let id = json!({"package":"pkg", "path":[{"operand":0}], "ordinal":0});
        serde_json::from_value(json!({"term":"frame", "modifies":[{"kind":"field", "declaration":id, "name":"field", "scope":"receiver"}], "creates":[id], "deletes":[], "deletes_scoped":[{"kind":"parameter", "name":"argument"}]})).unwrap()
    }

    fn fixture_frame_storage_bytes() -> u64 {
        use crate::checked_package::shared::CheckedNodePathSegment;
        // The decoded body has one field declaration and one `creates` key;
        // the typed copy retains those same two IDs plus each vector slot.
        // `deletes` is empty, so it contributes no `CheckedNodeId` slot.
        (std::mem::size_of::<ModifiesEntry>()
            + std::mem::size_of::<CheckedNodeId>()
            + std::mem::size_of::<CheckedNodePathSegment>()
            + "field".len()
            + std::mem::size_of::<CheckedNodeId>()
            + std::mem::size_of::<CheckedNodePathSegment>()
            + std::mem::size_of::<DeletesScopedEntry>()
            + "argument".len()
            + std::mem::size_of::<CheckedFrameModification>()
            + std::mem::size_of::<CheckedNodeId>()
            + std::mem::size_of::<CheckedNodePathSegment>()
            + "field".len()
            + std::mem::size_of::<CheckedNodePathSegment>()
            + std::mem::size_of::<CheckedScopedDeletion>()
            + "argument".len()) as u64
    }

    fn fixture_frame_copy_bytes() -> u64 {
        use crate::checked_package::shared::CheckedNodePathSegment;
        (std::mem::size_of::<CheckedFrameModification>()
            + std::mem::size_of::<CheckedNodeId>()
            + std::mem::size_of::<CheckedNodePathSegment>()
            + "field".len()
            + std::mem::size_of::<CheckedNodePathSegment>()
            + std::mem::size_of::<CheckedScopedDeletion>()
            + "argument".len()) as u64
    }

    #[trace("TC-472", "FR-038-AC-504", "FR-038-AC-511")]
    #[test]
    fn frame_document_and_retained_term_reserve_live_blocks_before_allocation() {
        let body = document();
        let run = |limit| {
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let storage =
                filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, limit);
            let mut cx = ReadContext::bounded(&bounds, &storage);
            cx.at_node(7, "state");
            let result = read_frame_body(
                TermNode::of(&body),
                &[crate::CheckedOperandEntry::Node(42)],
                &mut cx,
                &Trail::Base(&[]),
            )
            .and_then(|(frame, work)| frame.checked_term(&mut cx).map(|term| (frame, term, work)));
            let retained = cx.take_read_storage();
            (
                result.map(|(frame, term, work)| (frame, term, work, retained)),
                storage,
            )
        };
        let expected_bytes = fixture_frame_storage_bytes();
        let (result, budget) = run(expected_bytes);
        let (frame, term, work, retained) = result.expect("fixture storage bound is exact");
        assert_eq!(work, 4);
        assert_eq!(
            frame.creates[0].path,
            vec![crate::checked_package::shared::CheckedNodePathSegment::Index(42)]
        );
        assert_eq!(term, frame.checked_term(&mut unbounded_context()).unwrap());
        let retained = retained.expect("package-owned frame storage");
        assert_eq!(
            retained.bytes(),
            fixture_frame_copy_bytes(),
            "only the typed copy outlives FrameBody"
        );
        assert_eq!(budget.live(), expected_bytes);
        let storage = budget.clone();
        drop(budget);
        assert_eq!(storage.live(), expected_bytes);
        drop(frame);
        assert_eq!(storage.live(), fixture_frame_copy_bytes());
        drop(term);
        drop(retained);
        assert_eq!(storage.live(), 0);
        let (short, budget) = run(expected_bytes - 1);
        assert!(
            matches!(
                short.as_ref(),
                Err(ValidationFailure::Stopped(filament_exact::Stop::Physical(
                    filament_exact::PhysicalStop::WorkspaceLimit { bound, .. }
                ))) if *bound == expected_bytes - 1
            ),
            "the below-peak assertion is the typed WorkspaceLimit"
        );
        let storage = budget.clone();
        drop(short);
        drop(budget);
        assert_eq!(storage.live(), 0);
        assert!(run(0).0.as_ref().is_err_and(is_storage_failure));
    }

    #[trace("TC-472", "FR-038-AC-504", "FR-038-AC-511")]
    #[test]
    fn borrowed_frame_copy_keeps_its_source_and_stops_before_unreserved_storage() {
        let body = document();
        let (frame, _) = read_frame_body(
            TermNode::of(&body),
            &[crate::CheckedOperandEntry::Node(42)],
            &mut unbounded_context(),
            &Trail::Base(&[]),
        )
        .unwrap();
        let run = |limit| {
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let storage =
                filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, limit);
            let mut cx = ReadContext::bounded(&bounds, &storage);
            cx.at_node(7, "state");
            let result = frame.checked_term(&mut cx);
            let retained = cx.take_read_storage();
            (result, storage, retained)
        };
        let expected_bytes = fixture_frame_copy_bytes();
        let (result, budget, retained) = run(expected_bytes);
        let expected = result.unwrap();
        let retained = retained.expect("package-owned frame copy storage");
        assert_eq!(retained.bytes(), expected_bytes);
        assert_eq!(budget.live(), expected_bytes);
        drop(budget);
        assert_eq!(run(expected_bytes).0.unwrap(), expected);
        let (result, budget, _) = run(expected_bytes - 1);
        assert!(result.as_ref().is_err_and(is_storage_failure), "{result:?}");
        let storage = budget.clone();
        drop(result);
        drop(budget);
        assert_eq!(storage.live(), 0);
        assert_eq!(run(u64::MAX).0.unwrap(), expected);
    }

    fn semantic_id(position: usize) -> CheckedNodeId {
        CheckedNodeId {
            package: "frame-fixture".into(),
            path: vec![
                crate::checked_package::shared::CheckedNodePathSegment::Index(position as u64),
            ],
            ordinal: 0,
        }
    }

    fn fixture_body_copy(body: &FrameBody) -> FrameBody {
        FrameBody {
            modifies: body.modifies.clone(),
            creates: body.creates.clone(),
            deletes: body.deletes.clone(),
            deletes_scoped: body.deletes_scoped.clone(),
            _storage: None,
        }
    }

    type SemanticFixture = (
        Vec<CheckedSemanticNodeV2>,
        Vec<CheckedNodeKind>,
        Vec<(usize, FrameBody)>,
    );

    fn semantic_fixture() -> SemanticFixture {
        let mut nodes: Vec<CheckedSemanticNodeV2> = (0..72)
            .map(|position| CheckedSemanticNodeV2 {
                node_id: semantic_id(position),
                schema_version: "filament.checked-semantic-graph/v2".into(),
                node_tag: "model".into(),
                semantic_form: "object_type".into(),
                semantic_type: semantic_id(0),
                dependencies: vec![],
                occurrences: vec![],
                recursion_group: None,
                declaration: Some(super::super::CheckedDeclaration {
                    qualified_name: vec![format!("Object{position}").into()],
                }),
                owner: Some(super::super::CheckedNodeOwner::Source {
                    authority: "fixture".into(),
                    identity: "source".into(),
                }),
                owner_model: None,
                check_mode: None,
                body: serde_json::from_value(json!({})).unwrap(),
            })
            .collect();
        let field = |position, name: &str, scope| ModifiesEntry::Field {
            declaration: semantic_id(position),
            name: name.into(),
            scope,
        };
        let bodies = vec![
            (
                15,
                FrameBody {
                    modifies: vec![
                        field(0, "alpha", FieldScope::EveryObject),
                        field(1, "beta", FieldScope::Receiver),
                    ],
                    creates: vec![semantic_id(0)],
                    deletes: vec![semantic_id(1)],
                    deletes_scoped: vec![],
                    ..FrameBody::default()
                },
            ),
            (
                71,
                FrameBody {
                    modifies: vec![field(0, "alpha", FieldScope::EveryObject)],
                    ..FrameBody::default()
                },
            ),
        ];
        let mut kinds = vec![CheckedNodeKind::Model(ModelForm::ObjectType); nodes.len()];
        for &(position, _) in &bodies {
            nodes[position].node_tag = "state".into();
            nodes[position].semantic_form = "frame".into();
            nodes[position].declaration = None;
            nodes[position].owner = None;
            nodes[position].dependencies = vec![semantic_id(0), semantic_id(1)];
            kinds[position] = CheckedNodeKind::State(super::super::StateForm::Frame);
        }
        (nodes, kinds, bodies)
    }

    fn bounded_semantics(
        nodes: &[CheckedSemanticNodeV2],
        kinds: &[CheckedNodeKind],
        bodies: &[(usize, FrameBody)],
        limit: u64,
    ) -> (Result<(), ValidationFailure>, filament_exact::StorageBudget) {
        let mut setup = unbounded_context();
        let index = GraphIndex::build(nodes.iter().map(|node| &node.node_id), &mut setup).unwrap();
        let owners = ModelOwners::build(
            &[],
            nodes,
            &mut super::super::model_members::Budget::node(&mut setup, 0),
            |_, _| Ok(()),
        )
        .unwrap();
        let mut frames: Vec<_> = bodies
            .iter()
            .map(|(position, body)| {
                (
                    &nodes[*position].node_id,
                    *position,
                    fixture_body_copy(body),
                )
            })
            .collect();
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, limit);
        let result = {
            let mut cx = ReadContext::bounded(&bounds, &storage);
            cx.at_node(7, "relation");
            validate_frame_semantics(&mut frames, nodes, kinds, &index, &owners, &mut cx)
        };
        (result, storage)
    }

    #[trace("TC-472", "FR-038-AC-504", "FR-038-AC-511", "FR-038-AC-513")]
    #[test]
    fn nonempty_frame_semantics_reserve_each_scope_table_at_its_own_node() {
        let (nodes, kinds, bodies) = semantic_fixture();
        let (result, budget) = bounded_semantics(&nodes, &kinds, &bodies, u64::MAX);
        assert!(result.is_ok(), "{result:?}");
        let storage = budget.clone();
        drop(budget);
        assert_eq!(storage.live(), 0, "the scope tables are released");
        // The larger frame at node 15 sets the live peak; alone, the frame at
        // node 71 is denied at its own node.
        for frames in [&bodies[..], &bodies[1..]] {
            let needed = smallest_unstopped(|limit| {
                bounded_semantics(&nodes, &kinds, frames, limit)
                    .0
                    .as_ref()
                    .is_err_and(is_storage_failure)
            });
            assert!(needed > 0);
            assert!(bounded_semantics(&nodes, &kinds, frames, needed).0.is_ok());
            let (result, budget) = bounded_semantics(&nodes, &kinds, frames, needed - 1);
            assert!(result.as_ref().is_err_and(is_storage_failure), "{result:?}");
            let storage = budget.clone();
            drop(budget);
            assert_eq!(storage.live(), 0);
        }
        assert!(bounded_semantics(&nodes, &kinds, &bodies, 0)
            .0
            .as_ref()
            .is_err_and(is_storage_failure));
    }

    #[trace("TC-472", "FR-038-AC-504", "FR-038-AC-511", "TC-053", "TC-056")]
    #[test]
    fn frame_meaning_precedes_scope_conflicts_and_reserves_only_the_selected_diagnostic() {
        let (nodes, kinds, mut bodies) = semantic_fixture();
        bodies[0].1.modifies.push(ModifiesEntry::Field {
            declaration: semantic_id(0),
            name: "alpha".into(),
            scope: FieldScope::Receiver,
        });
        bodies[0].1.creates = vec![semantic_id(999)];
        let (result, budget) = bounded_semantics(&nodes, &kinds, &bodies, u64::MAX);
        let Err(ValidationFailure::Refused(ref refusal)) = result else {
            panic!("expected meaning refusal: {result:?}")
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
        assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            "/semantic_graph/nodes/15/body/creates/0"
        );
        assert_eq!(refusal.locus.as_ref(), Some(&semantic_id(999)));
        drop(budget);
        let needed = smallest_unstopped(|limit| {
            bounded_semantics(&nodes, &kinds, &bodies, limit)
                .0
                .as_ref()
                .is_err_and(is_storage_failure)
        });
        assert!(needed > 0);
        assert!(matches!(
            bounded_semantics(&nodes, &kinds, &bodies, needed).0,
            Err(ValidationFailure::Refused(_))
        ));
        let (short, short_budget) = bounded_semantics(&nodes, &kinds, &bodies, needed - 1);
        assert!(short.as_ref().is_err_and(is_storage_failure), "{short:?}");
        let storage = short_budget.clone();
        drop(short);
        drop(short_budget);
        assert_eq!(storage.live(), 0);
    }

    #[trace("TC-472", "FR-038-AC-504", "FR-038-AC-511", "TC-056")]
    #[test]
    fn frame_scope_conflict_keeps_the_least_key_and_original_receiver_position() {
        let (nodes, kinds, mut bodies) = semantic_fixture();
        bodies[0].1.modifies = [
            (1, "beta", FieldScope::Receiver),
            (0, "alpha", FieldScope::EveryObject),
            (1, "beta", FieldScope::EveryObject),
            (0, "alpha", FieldScope::Receiver),
        ]
        .into_iter()
        .map(|(position, name, scope)| ModifiesEntry::Field {
            declaration: semantic_id(position),
            name: name.into(),
            scope,
        })
        .collect();
        let (result, budget) = bounded_semantics(&nodes, &kinds, &bodies, u64::MAX);
        let Err(ValidationFailure::Refused(ref refusal)) = result else {
            panic!("expected conflict refusal: {result:?}")
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::ConflictingBinding)
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            "/semantic_graph/nodes/15/body/modifies/3"
        );
        assert_eq!(refusal.locus.as_ref(), Some(&semantic_id(0)));
        let storage = budget.clone();
        drop(budget);
        assert!(storage.live() > 0, "the refusal retains its diagnostic");
        drop(result);
        assert_eq!(storage.live(), 0);
    }
}
