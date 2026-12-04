//! FR-322 operand-index checks before semantic-graph admission.
//!
//! The package document the shared reader built is walked on a heap stack, so
//! an index in any node reference has a source pointer (found only when a
//! refusal asks for it) without a second document tree and without native
//! recursion at deep sibling terms. Every table, worklist and key of the
//! stage is charged to the read's budget before it is made
//! (FR-038 "Budget-charged strict read", stage `NodeIndex`).

use super::native_join_budget::{NativeJoinBudget, PackageReadStage};
use super::read_charge::{self, Site};
use super::CheckedNodeId;
use super::TermNode;
use super::{CheckedNodePathSegment, RawCheckedPackageWireV2, ValidationFailure};
use crate::checked_package::common::Step;
use crate::checked_package::evidence::CheckedPackageEvidence;
use crate::checked_package::shared::CheckedOperandEntry;
use crate::checked_package::shared::{
    push_index, push_key, CheckedPackageRefusal, CheckedPackageRefusalCode,
    CheckedPackageRefusalLocation, JsonPointer,
};
use filament_canonical::{Document, Items, Members, Node, NodeRef};
use filament_exact::{NodeRankTable, RankError, RankRequest, RankReservation};
use ix_trace_rs::implements;
use std::sync::Arc;

/// One reservation of a structural rank build, presented before it is made.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum StructuralRankRequest {
    /// A reservation of the shared rank table's `kind` list, with the full
    /// size of the block the list grows to.
    Table {
        /// The rank-table list the reservation grows.
        kind: RankReservation,
        /// The full size in bytes of the list's new block.
        block: usize,
    },
    /// The listed-operand check's flags, one byte per distinct identity.
    Listed {
        /// The size in bytes of the flag block.
        block: usize,
    },
}

impl StructuralRankRequest {
    /// The full size in bytes of the block the request makes.
    pub(super) fn block(self) -> usize {
        match self {
            Self::Table { block, .. } | Self::Listed { block } => block,
        }
    }
}

/// The bytes each list of one rank-table build or probe holds. A list grows
/// by the additional bytes the table requests, so its new block is what it
/// held plus that request.
#[derive(Default)]
struct HeldBlocks {
    entries: usize,
    addresses: usize,
    worklist: usize,
}

impl HeldBlocks {
    fn held(&mut self, kind: RankReservation) -> &mut usize {
        match kind {
            RankReservation::Entries => &mut self.entries,
            RankReservation::Addresses => &mut self.addresses,
            RankReservation::Worklist => &mut self.worklist,
        }
    }

    /// The request as the full block its list grows to.
    fn request(&mut self, request: RankRequest) -> StructuralRankRequest {
        let held = self.held(request.kind);
        *held = held.saturating_add(request.bytes);
        StructuralRankRequest::Table {
            kind: request.kind,
            block: *held,
        }
    }
}

/// The structural ranks of every key of `lists` and every operand reachable
/// from them, in `CheckedNodeId::cmp` order, from filament-exact's shared
/// rank table: equal keys, whichever document built them, share one rank.
///
/// The address index and entry list are reserved for every listed key up
/// front, so `policy` then sees only worklist growth and, last, the
/// listed-operand flags, each with the full block size before it is made.
/// `Ok(None)` when an operand is not itself a listed key: when the reachable
/// nodes outnumber the listed keys (the table would grow past its up-front
/// lists, and that request is not presented) or an operand equals no listed
/// key.
#[implements("FR-038-AC-673")]
pub(super) fn structural_ranks<'k, E>(
    lists: &[&'k [Arc<CheckedNodeId>]],
    policy: &mut impl FnMut(StructuralRankRequest) -> Result<(), E>,
) -> Result<Option<NodeRankTable<'k, CheckedNodeId>>, RankError<E>> {
    let listed = lists.iter().map(|list| list.len()).sum();
    let mut blocks = HeldBlocks::default();
    // `None`: the table would grow past the listed keys.
    let built = NodeRankTable::build(
        lists
            .iter()
            .copied()
            .flat_map(|list| list.iter().map(|key| &**key)),
        listed,
        &mut |request: RankRequest| {
            let past_listed =
                request.kind != RankReservation::Worklist && *blocks.held(request.kind) > 0;
            if past_listed {
                return Err(None);
            }
            policy(blocks.request(request)).map_err(Some)
        },
    );
    let table = match built {
        Ok(table) => table,
        Err(RankError::Policy(None)) => return Ok(None),
        Err(RankError::Policy(Some(refusal))) => return Err(RankError::Policy(refusal)),
        Err(RankError::Allocation { requested }) => {
            return Err(RankError::Allocation { requested })
        }
        Err(RankError::Capacity { requested }) => return Err(RankError::Capacity { requested }),
    };
    let block = table.len();
    policy(StructuralRankRequest::Listed { block }).map_err(RankError::Policy)?;
    let mut flags: Vec<bool> = Vec::new();
    flags
        .try_reserve_exact(block)
        .map_err(|_| RankError::Allocation { requested: block })?;
    flags.resize(block, false);
    for key in lists.iter().copied().flatten() {
        if let Some(flag) = table.rank_index(key).and_then(|rank| flags.get_mut(rank)) {
            *flag = true;
        }
    }
    Ok(flags.iter().all(|listed| *listed).then_some(table))
}

/// [`structural_ranks`] charged to `budget`'s read storage at `site`.
#[implements("FR-038-AC-673")]
pub(super) fn charged_structural_ranks<'k>(
    lists: &[&'k [Arc<CheckedNodeId>]],
    budget: &mut NativeJoinBudget,
    site: Site,
) -> Result<Option<NodeRankTable<'k, CheckedNodeId>>, ValidationFailure> {
    let built = structural_ranks(lists, &mut |request| {
        read_charge::charge(budget, site, request.block() as u128)
    });
    built.map_err(|error| rank_failure(error, budget))
}

/// [`structural_ranks`] with every request admitted, for readers that hold
/// no caller budget.
pub(in crate::checked_package) fn unmetered_structural_ranks<'k>(
    lists: &[&'k [Arc<CheckedNodeId>]],
) -> Option<NodeRankTable<'k, CheckedNodeId>> {
    structural_ranks(lists, &mut |_| Ok::<(), std::convert::Infallible>(()))
        .ok()
        .flatten()
}

/// The rank of the identity of `ranks` equal to `id`, which need not share a
/// listed key's storage: its nodes outside the table are ranked as a probe,
/// each request presented to `policy` with its full block size first.
#[implements("FR-038-AC-673")]
pub(super) fn probe_rank<E>(
    ranks: &NodeRankTable<'_, CheckedNodeId>,
    id: &CheckedNodeId,
    policy: &mut impl FnMut(StructuralRankRequest) -> Result<(), E>,
) -> Result<Option<usize>, RankError<E>> {
    let mut blocks = HeldBlocks::default();
    ranks.rank_probe_index(id, &mut |request| policy(blocks.request(request)))
}

/// A rank-table failure as the read's outcome: the budget's own denial, or
/// for a native allocation failure the budget's denial record.
pub(super) fn rank_failure(
    error: RankError<ValidationFailure>,
    budget: &NativeJoinBudget,
) -> ValidationFailure {
    match error {
        RankError::Policy(failure) => failure,
        RankError::Allocation { .. } | RankError::Capacity { .. } => {
            super::budgeted_read::denial(budget)
        }
    }
}

/// The charge site of the node-index stage at graph node `index`.
fn site(index: usize) -> Site {
    Site::new(PackageReadStage::NodeIndex, index, "node_index")
}

/// Walk the target's path without owning it. A document numbers children
/// before their container, so the first child not below the target holds it.
/// The same traversal counts the pointer first and writes it only after payment.
fn locate<'d>(document: &'d Document, target: NodeRef<'d>, mut step: impl FnMut(Step<'d>)) {
    let mut value = document.root();
    let target = target.id();
    while value.id() != target {
        match value.node() {
            Node::Object(mut members) => {
                let Some((name, child)) = members.find(|(_, child)| child.id() >= target) else {
                    break;
                };
                step(Step::Key(name));
                value = child;
            }
            Node::Array(items) => {
                let Some((position, child)) =
                    items.enumerate().find(|(_, child)| child.id() >= target)
                else {
                    break;
                };
                step(Step::Index(position));
                value = child;
            }
            Node::Null | Node::Bool(_) | Node::Number(_) | Node::String(_) => break,
        }
    }
}

fn step_bytes(step: Step<'_>) -> usize {
    match step {
        Step::Key(key) => key.bytes().fold(1usize, |bytes, byte| {
            bytes.saturating_add(if matches!(byte, b'~' | b'/') { 2 } else { 1 })
        }),
        Step::Index(mut index) => {
            let mut bytes = 2;
            while index >= 10 {
                index /= 10;
                bytes += 1;
            }
            bytes
        }
    }
}

/// Pay for the complete diagnostic before requesting its pointer, location
/// vector or boxed record. The graph holder comes from the document path,
/// including the row holder of `semantic_graph.operand_rows`.
fn malformed_at(
    document: &Document,
    target: NodeRef<'_>,
    budget: &mut NativeJoinBudget,
) -> ValidationFailure {
    use super::read_charge::ReadStorage;
    let mut length = 0usize;
    let mut depth = 0usize;
    let mut graph = false;
    let mut node_list = false;
    let mut index = 0;
    locate(document, target, |step| {
        length = length.saturating_add(step_bytes(step));
        match (depth, step) {
            (0, Step::Key("semantic_graph")) => graph = true,
            (1, Step::Key("nodes" | "operand_rows")) if graph => node_list = true,
            (2, Step::Index(holder)) if node_list => index = holder,
            _ => {}
        }
        depth += 1;
    });
    let bytes = (std::mem::size_of::<CheckedPackageRefusal>() as u128)
        .saturating_add(std::mem::size_of::<CheckedPackageRefusalLocation>() as u128)
        .saturating_add(length as u128);
    if budget
        .reserve_diagnostic(
            bytes,
            site(index),
            super::CheckedPackagePendingOutcome::Refused(CheckedPackageRefusalCode::MalformedWire),
        )
        .is_err()
    {
        return budget.denial();
    }
    let mut pointer = String::with_capacity(length);
    locate(document, target, |step| match step {
        Step::Key(key) => push_key(&mut pointer, key),
        Step::Index(index) => push_index(&mut pointer, index),
    });
    debug_assert_eq!(pointer.len(), length);
    ValidationFailure::refused(
        CheckedPackageRefusalCode::MalformedWire,
        JsonPointer::from_escaped(pointer),
    )
}

/// A closed node-index position is already a borrowed path; use the same
/// caller budget and diagnostic policy as the document locator.
fn malformed_path(
    budget: &mut NativeJoinBudget,
    index: usize,
    path: super::stage_storage::Path<'_>,
) -> ValidationFailure {
    super::stage_storage::refuse(
        &mut super::WorkMeter::over(budget),
        &super::stage_storage::Site::new(PackageReadStage::NodeIndex, index, "node_index", path),
        super::stage_storage::Refusal::new(CheckedPackageRefusalCode::MalformedWire, path),
    )
}

/// One operand segment of the document, in document order by `id`.
struct SegmentSite<'d> {
    /// The segment's number, whose id orders the sites and names its pointer.
    id: NodeRef<'d>,
    value: u64,
    /// An operand slot (`{"operand": k}`) rather than an index segment.
    slot: bool,
    /// The node whose members hold this segment; `None` in a document-held id.
    holder: Option<usize>,
    /// The segment belongs to this node's own `node_id`, not a body reference.
    node_id: bool,
    /// Inside a foreign `{package, node}` key, which names a dependency's
    /// graph of this many nodes and takes no part in the placement check.
    foreign_graph: Option<usize>,
}

/// One entry of an operand row.
struct RowSite<'d> {
    id: NodeRef<'d>,
    holder: usize,
    entry: RowEntry<'d>,
}

#[derive(Clone, Copy)]
enum RowEntry<'d> {
    Node(u64),
    Dependency { package: &'d str, node: u64 },
}

/// Where the walk is in the package, to tell node-held ids from document-held.
#[derive(Clone, Copy)]
enum Scope {
    Root,
    Graph,
    Nodes,
    Node(usize),
    NodeId(usize),
    Rows,
    Row(usize),
    Other,
}

#[derive(Clone, Copy)]
struct Walk {
    graph_nodes: usize,
    scope: Scope,
    foreign_graph: Option<usize>,
}

impl Walk {
    /// The graph node index the walk's charges are made at.
    fn index(self) -> usize {
        match self.scope {
            Scope::Node(holder) | Scope::NodeId(holder) => holder,
            Scope::Root
            | Scope::Graph
            | Scope::Nodes
            | Scope::Rows
            | Scope::Row(_)
            | Scope::Other => 0,
        }
    }
}

/// Detect a structural operand embedded in an encoded checked-package path.
/// The generic `CheckedNodeId` encoder still writes such values for FR-201
/// structural preimages; the V2 package envelope has the stricter index wire.
pub(super) fn contains_inline_node_path(bytes: &[u8]) -> bool {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Key {
        Other,
        Package,
        Path,
        Ordinal,
        Node,
        Operand,
        Term,
    }
    enum Frame {
        Object {
            start: usize,
            members: usize,
            keys: u8,
            current: Key,
            path_bad: bool,
            path_index: bool,
            term_dependency_reference: bool,
            node_index: bool,
        },
        Array {
            path: bool,
            bad: bool,
            index: bool,
        },
    }

    let mut stack = Vec::<Frame>::new();
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'{' => stack.push(Frame::Object {
                start: at,
                members: 0,
                keys: 0,
                current: Key::Other,
                path_bad: false,
                path_index: false,
                term_dependency_reference: false,
                node_index: false,
            }),
            b'[' => {
                if let Some(Frame::Array {
                    path: true, bad, ..
                }) = stack.last_mut()
                {
                    *bad = true;
                }
                let path = matches!(
                    stack.last(),
                    Some(Frame::Object {
                        current: Key::Path,
                        ..
                    })
                );
                stack.push(Frame::Array {
                    path,
                    bad: false,
                    index: false,
                });
            }
            b'"' => {
                let start = at + 1;
                at = start;
                while let Some(&part) = bytes.get(at) {
                    if part == b'\\' {
                        at += 2;
                    } else if part == b'"' {
                        break;
                    } else {
                        at += 1;
                    }
                }
                if bytes.get(at + 1) == Some(&b':') {
                    if let Some(Frame::Object {
                        members,
                        keys,
                        current,
                        ..
                    }) = stack.last_mut()
                    {
                        *members += 1;
                        *current = match bytes.get(start..at) {
                            Some(b"package") => Key::Package,
                            Some(b"path") => Key::Path,
                            Some(b"ordinal") => Key::Ordinal,
                            Some(b"node") => Key::Node,
                            Some(b"operand") => Key::Operand,
                            Some(b"term") => Key::Term,
                            _ => Key::Other,
                        };
                        *keys |= match current {
                            Key::Package => 1,
                            Key::Path => 2,
                            Key::Ordinal => 4,
                            Key::Node => 8,
                            Key::Operand => 16,
                            Key::Term => 0,
                            Key::Other => 0,
                        };
                    }
                } else if let Some(Frame::Object {
                    current: Key::Term,
                    term_dependency_reference,
                    ..
                }) = stack.last_mut()
                {
                    if bytes.get(start..at) == Some(b"dependency_reference") {
                        *term_dependency_reference = true;
                    }
                }
            }
            b'}' => {
                let Some(Frame::Object {
                    start,
                    members,
                    keys,
                    path_bad,
                    path_index,
                    term_dependency_reference,
                    node_index,
                    ..
                }) = stack.pop()
                else {
                    return true;
                };
                if members == 3 && keys == 7 && path_bad {
                    return true;
                }
                if term_dependency_reference && node_index {
                    return true;
                }
                let is_node_id = members == 3 && keys == 7;
                if let Some(Frame::Object {
                    current: Key::Node,
                    node_index,
                    ..
                }) = stack.last_mut()
                {
                    if is_node_id {
                        *node_index = path_index;
                    }
                }
                if let Some(Frame::Array {
                    path: true,
                    bad,
                    index,
                }) = stack.last_mut()
                {
                    let prefix: &[u8] = if keys == 16 {
                        b"{\"operand\":"
                    } else {
                        b"{\"node\":"
                    };
                    let is_index = members == 1
                        && (keys == 8 || keys == 16)
                        && bytes
                            .get(start + prefix.len()..at)
                            .and_then(|raw| std::str::from_utf8(raw).ok())
                            .and_then(|raw| raw.parse::<u64>().ok())
                            .is_some_and(|index| index <= 9_007_199_254_740_991);
                    *bad |= !is_index;
                    *index |= is_index;
                }
            }
            b']' => {
                let Some(Frame::Array { bad, index, .. }) = stack.pop() else {
                    return true;
                };
                if let Some(Frame::Object {
                    current: Key::Path,
                    path_bad,
                    path_index,
                    ..
                }) = stack.last_mut()
                {
                    *path_bad |= bad;
                    *path_index |= index;
                }
            }
            b't' | b'f' | b'n' | b'-' | b'0'..=b'9' => {
                if let Some(Frame::Array {
                    path: true, bad, ..
                }) = stack.last_mut()
                {
                    *bad = true;
                }
            }
            _ => {}
        }
        at += 1;
    }
    !stack.is_empty()
}

/// Where a node id is held, which fixes the segments it may write (FSpec
/// FR-322 "Operand index segments").
#[derive(Clone, Copy, Debug)]
pub enum HeldIn<'a> {
    /// An in-memory structural id: names and resolved node segments only.
    Structural,
    /// A document-held id: operands are index segments naming `keys`.
    Document {
        /// The resolved key of each node of the document's graph, in order.
        keys: &'a [Arc<CheckedNodeId>],
    },
    /// A node-held id: operands are slots of the holding node's `row`, whose
    /// graph indices name `keys`.
    Node {
        /// The holding node's operand row.
        row: &'a [CheckedOperandEntry],
        /// The resolved key of each node of the holding document's graph.
        keys: &'a [Arc<CheckedNodeId>],
    },
    /// A node-held id read to its structural key in the form
    /// `CheckedPackageV2::graph` and `resolved_graph` show it: operands are
    /// slots of `row` or index segments, both naming `keys`, and a dependency
    /// position is kept as its dependency segment.
    NodeKey {
        /// The holding node's operand row.
        row: &'a [CheckedOperandEntry],
        /// The resolved key of each node of the holding document's graph.
        keys: &'a [Arc<CheckedNodeId>],
    },
    /// A node-held id read to its index form, the form a document view shows:
    /// operands are slots of `row` or index segments, both naming a node of
    /// the holding document's graph, and each is written as the index segment
    /// of that graph position; a dependency position is kept as its
    /// dependency segment.
    NodeIndex {
        /// The holding node's operand row.
        row: &'a [CheckedOperandEntry],
        /// The number of nodes in the holding document's graph.
        nodes: usize,
    },
}

impl<'a> HeldIn<'a> {
    /// The segment naming position `index` of the holder's graph: the index
    /// segment in the index form, otherwise the node segment of its key.
    /// `None` when the graph has no such position.
    fn graph_segment(self, index: u64) -> Option<CheckedNodePathSegment> {
        let at = usize::try_from(index).ok()?;
        match self {
            Self::NodeIndex { nodes, .. } => {
                (at < nodes).then_some(CheckedNodePathSegment::Index(index))
            }
            Self::Structural => None,
            Self::Document { keys } | Self::Node { keys, .. } | Self::NodeKey { keys, .. } => keys
                .get(at)
                .map(|key| CheckedNodePathSegment::Node(Arc::clone(key))),
        }
    }

    fn row(self) -> Option<&'a [CheckedOperandEntry]> {
        match self {
            Self::Node { row, .. } | Self::NodeKey { row, .. } | Self::NodeIndex { row, .. } => {
                Some(row)
            }
            Self::Structural | Self::Document { .. } => None,
        }
    }

    /// Whether an index segment is held here.
    fn holds_index(self) -> bool {
        matches!(
            self,
            Self::Document { .. } | Self::NodeKey { .. } | Self::NodeIndex { .. }
        )
    }

    /// Whether a dependency position is kept rather than refused.
    fn keeps_foreign(self) -> bool {
        matches!(self, Self::NodeKey { .. } | Self::NodeIndex { .. })
    }
}

/// Why [`resolve_held_id`] refused an id. `slot` is the position of the
/// refused segment in the id's path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HeldIdRefusal {
    /// A dependency position, written as a segment or named by a row entry:
    /// a node of another package's graph, which needs that graph to resolve.
    Foreign {
        /// The selected dependency whose graph `node` indexes.
        package: Arc<str>,
        /// The position in that dependency's graph.
        node: u64,
    },
    /// The segment is not one this holder writes.
    NotHeldHere {
        /// The refused segment's position in the path.
        slot: usize,
    },
    /// The segment names no node: a row slot past the row, or a graph index
    /// past the graph.
    OutOfRange {
        /// The refused segment's position in the path.
        slot: usize,
    },
}

/// What one accepted segment names.
enum Held<'s> {
    Name(&'s Arc<str>),
    Node(&'s Arc<CheckedNodeId>),
    /// A position in the holding document's own graph.
    Graph(u64),
    /// A position in a dependency's graph.
    Foreign(&'s Arc<str>, u64),
}

/// The FR-322 acceptance table, the one place that decides which segment a
/// holder may write. Index and row-entry positions are not range-checked
/// against a graph here.
fn held_segment<'s>(
    segment: &'s CheckedNodePathSegment,
    row: Option<&'s [CheckedOperandEntry]>,
    document: bool,
) -> Result<Held<'s>, SegmentRefusal> {
    match segment {
        CheckedNodePathSegment::Name(name) => Ok(Held::Name(name)),
        CheckedNodePathSegment::Node(node) => Ok(Held::Node(node)),
        CheckedNodePathSegment::Dependency { package, node } => Ok(Held::Foreign(package, *node)),
        CheckedNodePathSegment::Index(index) if document => Ok(Held::Graph(*index)),
        CheckedNodePathSegment::Operand(slot) => {
            let Some(row) = row else {
                return Err(SegmentRefusal::NotHeldHere);
            };
            match usize::try_from(*slot).ok().and_then(|slot| row.get(slot)) {
                Some(CheckedOperandEntry::Node(index)) => Ok(Held::Graph(*index)),
                Some(CheckedOperandEntry::Dependency(operand)) => {
                    Ok(Held::Foreign(&operand.package, operand.node))
                }
                None => Err(SegmentRefusal::OutOfRange),
            }
        }
        CheckedNodePathSegment::Index(_) => Err(SegmentRefusal::NotHeldHere),
    }
}

enum SegmentRefusal {
    NotHeldHere,
    OutOfRange,
}

/// Rebuilds `id` with every operand resolved to the node segment naming its
/// key, or in [`HeldIn::NodeIndex`] to the index segment of its position.
/// With `keep_foreign` a dependency position, written or named by a row
/// entry, becomes its dependency segment, the resolved form of a foreign
/// operand; without it the position is refused.
fn rebuild_held_id(
    id: &CheckedNodeId,
    held: HeldIn<'_>,
    keep_foreign: bool,
) -> Result<CheckedNodeId, HeldIdRefusal> {
    let mut path = Vec::with_capacity(id.path.len());
    for (slot, segment) in id.path.iter().enumerate() {
        let resolved = match held_segment(segment, held.row(), held.holds_index()) {
            Ok(Held::Name(name)) => CheckedNodePathSegment::Name(Arc::clone(name)),
            Ok(Held::Node(node)) => CheckedNodePathSegment::Node(Arc::clone(node)),
            Ok(Held::Graph(index)) => held
                .graph_segment(index)
                .ok_or(HeldIdRefusal::OutOfRange { slot })?,
            Ok(Held::Foreign(package, node)) if keep_foreign => {
                CheckedNodePathSegment::Dependency {
                    package: Arc::clone(package),
                    node,
                }
            }
            Ok(Held::Foreign(package, node)) => {
                return Err(HeldIdRefusal::Foreign {
                    package: Arc::clone(package),
                    node,
                });
            }
            Err(SegmentRefusal::NotHeldHere) => return Err(HeldIdRefusal::NotHeldHere { slot }),
            Err(SegmentRefusal::OutOfRange) => return Err(HeldIdRefusal::OutOfRange { slot }),
        };
        path.push(resolved);
    }
    Ok(CheckedNodeId {
        package: id.package.clone(),
        path,
        ordinal: id.ordinal,
    })
}

/// Resolves the operand segments of `id`, held as `held` says, against the
/// holder's graph: its keys, or in [`HeldIn::NodeIndex`] its node count.
/// [`HeldIn::NodeIndex`] writes each local operand as the index segment of its
/// graph position; the other holders write the node segment of its key, which
/// shares the holder's key. A dependency position, written or named by a row
/// entry, is a [`HeldIdRefusal::Foreign`] (it needs the dependency's graph)
/// except in [`HeldIn::NodeKey`] and [`HeldIn::NodeIndex`], which keep it as
/// its dependency segment.
#[implements("FR-038-AC-654", "FR-038-AC-661", "FR-038-AC-671")]
pub fn resolve_held_id(
    id: &CheckedNodeId,
    held: HeldIn<'_>,
) -> Result<CheckedNodeId, HeldIdRefusal> {
    rebuild_held_id(id, held, held.keeps_foreign())
}

/// `resolve_id` with the copy's blocks (path, package, names) charged first.
pub(super) fn resolve_id_charged(
    wire: &super::CheckedNodeId,
    keys: &[Arc<super::CheckedNodeId>],
    meter: &mut super::WorkMeter,
) -> Result<Option<super::CheckedNodeId>, ValidationFailure> {
    // Only the path is new: the texts are shared with `wire`.
    let bytes = wire
        .path
        .len()
        .saturating_mul(std::mem::size_of::<CheckedNodePathSegment>());
    meter.reserve(bytes)?;
    Ok(resolve_id(wire, keys))
}

/// Rebuild an ID written in one package document against that document's
/// graph. The returned operands share the already rebuilt graph keys. The
/// ID must be in the reader's resolved form, whose operands are index segments.
/// A dependency position names a node of another graph and stays as written,
/// the resolved form of a foreign operand.
pub(super) fn resolve_id(
    wire: &super::CheckedNodeId,
    keys: &[Arc<super::CheckedNodeId>],
) -> Option<super::CheckedNodeId> {
    rebuild_held_id(wire, HeldIn::Document { keys }, true).ok()
}

/// Compare two body values from distinct package documents, resolving every
/// node ID against the graph of the document that contains it.
pub(super) fn equivalent_values(
    left: super::TermNode<'_>,
    right: super::TermNode<'_>,
    left_keys: &[Arc<super::CheckedNodeId>],
    right_keys: &[Arc<super::CheckedNodeId>],
    left_row: &[CheckedOperandEntry],
    right_row: &[CheckedOperandEntry],
    meter: &mut super::WorkMeter,
) -> Result<bool, ValidationFailure> {
    use filament_canonical::Node;
    let site = super::read_charge::Site::new(super::PackageReadStage::Graph, 0, "import_body");
    let mut pending = meter.vec(1)?;
    pending.push((left, right));
    while let Some((left, right)) = pending.pop() {
        if left.is_object() && right.is_object() {
            // FR-375 external keys are the exception to document-local
            // index scope: their `node` is scoped by the outer package.
            // Both documents select that dependency under the same key,
            // so compare its wire ID directly instead of resolving it in
            // either containing document's graph.
            if left.exact_members(&["package", "node"]) && right.exact_members(&["package", "node"])
            {
                if left.get("package").and_then(super::TermNode::as_str)
                    != right.get("package").and_then(super::TermNode::as_str)
                {
                    return Ok(false);
                }
                let (Some(a), Some(b)) = (left.get("node"), right.get("node")) else {
                    return Ok(false);
                };
                super::read_charge::push_charged(meter, site, &mut pending, (a, b))?;
                continue;
            }
            let a_shape = left.exact_members(&["package", "path", "ordinal"]);
            let b_shape = right.exact_members(&["package", "path", "ordinal"]);
            if a_shape || b_shape {
                let a = left
                    .node_id_in(&mut *meter, site, left_row)
                    .map_err(|_| super::read_charge::ReadStorage::denial(meter))?
                    .valid();
                let b = right
                    .node_id_in(&mut *meter, site, right_row)
                    .map_err(|_| super::read_charge::ReadStorage::denial(meter))?
                    .valid();
                let (Some(a), Some(b)) = (a, b) else {
                    return Ok(false);
                };
                let same = match (
                    resolve_id_charged(&a, left_keys, meter)?,
                    resolve_id_charged(&b, right_keys, meter)?,
                ) {
                    (Some(a), Some(b)) => meter.compare_ids(&a, &b)?.is_eq(),
                    (None, None) => true,
                    _ => false,
                };
                if !same {
                    return Ok(false);
                }
            } else {
                let (Some(a), Some(b)) = (left.members(), right.members()) else {
                    return Ok(false);
                };
                if a.len() != b.len() {
                    return Ok(false);
                }
                for (name, value) in a {
                    let Some(other) = right.get(name) else {
                        return Ok(false);
                    };
                    super::read_charge::push_charged(meter, site, &mut pending, (value, other))?;
                }
            }
        } else if left.is_array() && right.is_array() {
            let (Some(a), Some(b)) = (left.items(), right.items()) else {
                return Ok(false);
            };
            if a.len() != b.len() {
                return Ok(false);
            }
            for pair in a.zip(b) {
                super::read_charge::push_charged(meter, site, &mut pending, pair)?;
            }
        } else {
            let same = match (left.node_ref().node(), right.node_ref().node()) {
                (Node::Null, Node::Null) => true,
                (Node::Bool(a), Node::Bool(b)) => a == b,
                (Node::String(a), Node::String(b)) => a == b,
                (Node::Number(a), Node::Number(b)) => a.text() == b.text(),
                _ => false,
            };
            if !same {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Resolve graph-local node operands of the FR-035 ContractPackage projection.
/// The caller owns refusal coding.
#[ix_trace_rs::string_edge]
pub(super) fn rebuild_graph_keys(
    nodes: &[super::RawSemanticNodeV2],
    refuse: impl Fn(JsonPointer) -> ValidationFailure,
    budget: &mut NativeJoinBudget,
) -> Result<Vec<Arc<super::CheckedNodeId>>, ValidationFailure> {
    rebuild_keys(
        nodes.len(),
        |position| &nodes[position].node_id,
        |position, slot| {
            JsonPointer::root()
                .key("semantic_graph")
                .key("nodes")
                .index(position)
                .key("node_id")
                .key("path")
                .index(slot)
                .key("node")
        },
        refuse,
        budget,
    )
}

/// Resolve one document-local table of `count` IDs, each holding index
/// segments, without recursive key construction. The caller supplies the
/// table-specific pointer for an operand.
///
/// Every table, worklist and key is charged to the budget's read storage
/// before it is made: the edge tables and the reverse table at node 0, and
/// each node's key (its package, names, path and `Arc` block) at that node.
pub(super) fn rebuild_keys<'a>(
    count: usize,
    id_of: impl Fn(usize) -> &'a super::CheckedNodeId,
    pointer: impl Fn(usize, usize) -> JsonPointer,
    refuse: impl Fn(JsonPointer) -> ValidationFailure,
    budget: &mut NativeJoinBudget,
) -> Result<Vec<Arc<super::CheckedNodeId>>, ValidationFailure> {
    rebuild_keys_with_failure(
        count,
        id_of,
        |position, slot, _budget| refuse(pointer(position, slot)),
        budget,
    )
}

/// One key-building implementation; the strict document caller supplies a
/// borrowed, caller-paid fault and other callers retain their own policy.
fn rebuild_keys_with_failure<'a>(
    count: usize,
    id_of: impl Fn(usize) -> &'a super::CheckedNodeId,
    mut refuse: impl FnMut(usize, usize, &mut NativeJoinBudget) -> ValidationFailure,
    budget: &mut NativeJoinBudget,
) -> Result<Vec<Arc<super::CheckedNodeId>>, ValidationFailure> {
    // The graph position a segment names, or `None` for a segment that is
    // not an operand reference of this table.
    let target_of = |segment: &CheckedNodePathSegment| -> Option<Option<usize>> {
        match held_segment(segment, None, true) {
            Ok(Held::Name(_) | Held::Node(_)) => Some(None),
            Ok(Held::Graph(index)) => Some(Some(usize::try_from(index).ok()?)),
            Ok(Held::Foreign(..)) | Err(_) => None,
        }
    };
    // The edges as one table: the first pass finds the first bad operand in
    // node and slot order and counts the edges; the second fills the rows.
    let mut edge_count = 0usize;
    for position in 0..count {
        for (slot, segment) in id_of(position).path.iter().enumerate() {
            match target_of(segment) {
                Some(None) => {}
                Some(Some(target)) if target < count => edge_count += 1,
                Some(Some(_)) | None => return Err(refuse(position, slot, budget)),
            }
        }
    }
    let tables = site(0);
    let mut starts: Vec<usize> = read_charge::with_capacity(budget, tables, count + 1)?;
    let mut edges: Vec<(usize, usize)> = read_charge::with_capacity(budget, tables, edge_count)?;
    for position in 0..count {
        starts.push(edges.len());
        for (slot, segment) in id_of(position).path.iter().enumerate() {
            if let Some(Some(target)) = target_of(segment) {
                edges.push((slot, target));
            }
        }
    }
    starts.push(edges.len());
    let outgoing = |node: usize| -> &[(usize, usize)] {
        match (starts.get(node), starts.get(node + 1)) {
            (Some(&from), Some(&to)) => edges.get(from..to).unwrap_or_default(),
            _ => &[],
        }
    };
    // Kosaraju's two heap-backed passes make the cycle decision linear in
    // nodes plus operand segments, independent of graph order and chain depth.
    let mut seen = read_charge::filled(budget, tables, count, false)?;
    let mut order: Vec<usize> = read_charge::with_capacity(budget, tables, count)?;
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for start in 0..count {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        read_charge::push(budget, tables, &mut stack, (start, 0))?;
        while let Some((node, cursor)) = stack.pop() {
            if let Some((_, target)) = outgoing(node).get(cursor) {
                // The node's frame is replaced in place: a pop then a push
                // never grows the list.
                stack.push((node, cursor + 1));
                if !seen[*target] {
                    seen[*target] = true;
                    read_charge::push(budget, tables, &mut stack, (*target, 0))?;
                }
            } else {
                order.push(node);
            }
        }
    }
    // The reverse table, by counting sort over the edge targets.
    let mut reverse_starts = read_charge::filled(budget, tables, count + 1, 0usize)?;
    for &(_, target) in &edges {
        reverse_starts[target] += 1;
    }
    for node in 1..count {
        reverse_starts[node] += reverse_starts[node - 1];
    }
    reverse_starts[count] = edges.len();
    let mut reverse = read_charge::filled(budget, tables, edges.len(), 0usize)?;
    for node in (0..count).rev() {
        for &(_, target) in outgoing(node) {
            reverse_starts[target] -= 1;
            reverse[reverse_starts[target]] = node;
        }
    }
    let mut component = read_charge::filled(budget, tables, count, usize::MAX)?;
    for &start in order.iter().rev() {
        if component[start] != usize::MAX {
            continue;
        }
        component[start] = start;
        stack.clear();
        read_charge::push(budget, tables, &mut stack, (start, 0))?;
        while let Some((node, _)) = stack.pop() {
            let from = reverse_starts[node];
            let to = reverse_starts[node + 1];
            for &previous in &reverse[from..to] {
                if component[previous] == usize::MAX {
                    component[previous] = start;
                    read_charge::push(budget, tables, &mut stack, (previous, 0))?;
                }
            }
        }
    }
    for node in 0..count {
        for &(slot, target) in outgoing(node) {
            if component[node] == component[target] {
                return Err(refuse(node, slot, budget));
            }
        }
    }
    let mut keys: Vec<Option<Arc<super::CheckedNodeId>>> =
        read_charge::filled(budget, tables, count, None)?;
    for node in order {
        let source = id_of(node);
        let at = site(node);
        let mut path = read_charge::with_capacity(budget, at, source.path.len())?;
        for segment in &source.path {
            path.push(match segment {
                CheckedNodePathSegment::Name(name) => {
                    CheckedNodePathSegment::Name(Arc::clone(name))
                }
                CheckedNodePathSegment::Node(key) => CheckedNodePathSegment::Node(Arc::clone(key)),
                CheckedNodePathSegment::Index(_)
                | CheckedNodePathSegment::Operand(_)
                | CheckedNodePathSegment::Dependency { .. } => {
                    let target = target_of(segment)
                        .flatten()
                        .expect("operand was checked in bounds");
                    CheckedNodePathSegment::Node(Arc::clone(
                        keys[target].as_ref().expect("target key built first"),
                    ))
                }
            });
        }
        let package = Arc::clone(&source.package);
        keys[node] = Some(read_charge::new_arc(
            budget,
            at,
            super::CheckedNodeId {
                package,
                path,
                ordinal: source.ordinal,
            },
        )?);
    }
    let mut output = read_charge::with_capacity(budget, tables, count)?;
    for key in keys {
        output.push(key.expect("each graph node key built"));
    }
    Ok(output)
}

/// The cursor over a container's children.
enum Children<'d> {
    /// An object's members; `external` is the node count of the dependency
    /// graph the value of `node` is scoped by, when this is a foreign key.
    Members(Members<'d>, Option<usize>),
    /// An array's items and the position of the next.
    Items(Items<'d>, usize),
}

/// A container being walked and its position in the package.
struct Frame<'d> {
    children: Children<'d>,
    walk: Walk,
}

/// The number a value holds as a `u64`, when it is one.
fn as_u64(value: NodeRef<'_>) -> Option<u64> {
    match value.node() {
        Node::Number(number) => number.text().parse().ok(),
        Node::Null | Node::Bool(_) | Node::String(_) | Node::Array(_) | Node::Object(_) => None,
    }
}

/// The walk of [`collect_sites`].
struct Collector<'d, 'e, 'b> {
    document: &'d Document,
    evidence: &'e CheckedPackageEvidence,
    budget: &'b mut NativeJoinBudget,
    sites: Vec<SegmentSite<'d>>,
    row_sites: Vec<RowSite<'d>>,
}

impl<'d> Collector<'d, '_, '_> {
    /// Enters one value: records the operand segments an ID object holds and
    /// returns the frame of a container, which the caller walks.
    #[ix_trace_rs::string_edge]
    fn enter(
        &mut self,
        value: NodeRef<'d>,
        walk: Walk,
    ) -> Result<Option<Frame<'d>>, ValidationFailure> {
        match value.node() {
            Node::Object(members) => {
                self.check_dependency_reference(&members)?;
                self.record_segments(&members, walk)?;
                // FR-375's external key is scoped by its outer package,
                // regardless of the package named inside its node ID.
                let is_external_key = members.len() == 2
                    && members.clone().any(|(name, _)| name == "node")
                    && members.clone().any(|(name, _)| name == "package");
                let external = is_external_key.then(|| {
                    members
                        .clone()
                        .find(|(name, _)| *name == "package")
                        .and_then(|(_, package)| match package.node() {
                            Node::String(package) => Some(package),
                            _ => None,
                        })
                        .and_then(|package| self.evidence.dependency_package(package))
                        .map_or(usize::MAX, |package| package.resolved_graph().nodes.len())
                });
                Ok(Some(Frame {
                    children: Children::Members(members, external),
                    walk,
                }))
            }
            Node::Array(items) => Ok(Some(Frame {
                children: Children::Items(items, 0),
                walk,
            })),
            Node::Null | Node::Bool(_) | Node::Number(_) | Node::String(_) => Ok(None),
        }
    }

    /// A `dependency_reference` term names its target with a document-held
    /// ID whose path holds no operand object.
    #[ix_trace_rs::string_edge]
    fn check_dependency_reference(
        &mut self,
        members: &Members<'d>,
    ) -> Result<(), ValidationFailure> {
        let is_reference = members.clone().any(|(name, value)| {
            name == "term" && matches!(value.node(), Node::String("dependency_reference"))
        });
        if !is_reference {
            return Ok(());
        }
        let Some((_, node)) = members.clone().find(|(name, _)| *name == "node") else {
            return Ok(());
        };
        let Node::Object(node_members) = node.node() else {
            return Err(malformed_at(self.document, node, self.budget));
        };
        let Some((_, path)) = node_members.clone().find(|(name, _)| *name == "path") else {
            return Ok(());
        };
        let Node::Array(segments) = path.node() else {
            return Err(malformed_at(self.document, path, self.budget));
        };
        for segment in segments {
            if matches!(segment.node(), Node::Object(_)) {
                return Err(malformed_at(self.document, segment, self.budget));
            }
        }
        Ok(())
    }

    /// Records the `{"operand": k}` and `{"node": i}` segments of an ID object.
    #[ix_trace_rs::string_edge]
    fn record_segments(
        &mut self,
        members: &Members<'d>,
        walk: Walk,
    ) -> Result<(), ValidationFailure> {
        if members.len() != 3
            || !["package", "path", "ordinal"]
                .iter()
                .all(|wanted| members.clone().any(|(name, _)| name == *wanted))
        {
            return Ok(());
        }
        let Some((_, path)) = members.clone().find(|(name, _)| *name == "path") else {
            return Ok(());
        };
        let Node::Array(segments) = path.node() else {
            return Err(malformed_at(self.document, path, self.budget));
        };
        let holder = match walk.scope {
            Scope::Node(holder) | Scope::NodeId(holder) => Some(holder),
            _ => None,
        };
        for segment in segments {
            let Node::Object(mut object) = segment.node() else {
                continue;
            };
            if object.len() == 2
                && object.clone().any(|(key, _)| key == "package")
                && object.clone().any(|(key, _)| key == "node")
            {
                return Err(malformed_at(self.document, segment, self.budget));
            }
            if object.len() != 1 {
                continue;
            }
            let Some((name, member)) = object.next() else {
                continue;
            };
            if !matches!(name, "node" | "operand") {
                continue;
            }
            let Some(value) = as_u64(member) else {
                return Err(malformed_at(self.document, segment, self.budget));
            };
            read_charge::push(
                self.budget,
                site(walk.index()),
                &mut self.sites,
                SegmentSite {
                    id: member,
                    value,
                    slot: name == "operand",
                    holder,
                    node_id: matches!(walk.scope, Scope::NodeId(_)),
                    foreign_graph: walk.foreign_graph,
                },
            )?;
        }
        Ok(())
    }
}

/// Collect the operand segments and operand row entries of the package
/// `document` in document order. A segment object is `{"operand": k}` or
/// `{"node": i}` as the sole member of a path item of a node ID.
fn collect_sites<'d>(
    document: &'d Document,
    node_count: usize,
    evidence: &CheckedPackageEvidence,
    budget: &mut NativeJoinBudget,
) -> Result<(Vec<SegmentSite<'d>>, Vec<RowSite<'d>>), ValidationFailure> {
    let mut collector = Collector {
        document,
        evidence,
        budget,
        sites: Vec::new(),
        row_sites: Vec::new(),
    };
    let root = Walk {
        graph_nodes: node_count,
        scope: Scope::Root,
        foreign_graph: None,
    };
    let mut stack: Vec<Frame<'_>> = Vec::new();
    if let Some(frame) = collector.enter(document.root(), root)? {
        read_charge::push(collector.budget, site(0), &mut stack, frame)?;
    }
    while let Some(frame) = stack.last_mut() {
        let walk = frame.walk;
        let in_items = matches!(frame.children, Children::Items(..));
        let next = match &mut frame.children {
            Children::Members(members, external) => members.next().map(|(name, child)| {
                let mut child_walk = walk;
                child_walk.scope = match (walk.scope, name) {
                    (Scope::Root, "semantic_graph") => Scope::Graph,
                    (Scope::Graph, "nodes") => Scope::Nodes,
                    (Scope::Graph, "operand_rows") => Scope::Rows,
                    (Scope::Node(holder), "node_id") => Scope::NodeId(holder),
                    (Scope::Node(holder), _) => Scope::Node(holder),
                    (Scope::NodeId(holder), _) => Scope::NodeId(holder),
                    _ => Scope::Other,
                };
                if let (Some(nodes), "node") = (*external, name) {
                    child_walk.graph_nodes = nodes;
                    child_walk.foreign_graph = Some(nodes);
                }
                (child, child_walk)
            }),
            Children::Items(items, position) => items.next().map(|child| {
                let mut child_walk = walk;
                child_walk.scope = match walk.scope {
                    Scope::Nodes => Scope::Node(*position),
                    Scope::NodeId(holder) => Scope::NodeId(holder),
                    Scope::Rows => Scope::Row(*position),
                    Scope::Node(holder) => Scope::Node(holder),
                    _ => Scope::Other,
                };
                *position += 1;
                (child, child_walk)
            }),
        };
        let Some((child, child_walk)) = next else {
            stack.pop();
            continue;
        };
        if let (Scope::Row(holder), true) = (walk.scope, in_items) {
            let entry = if let Some(value) = as_u64(child) {
                RowEntry::Node(value)
            } else {
                let value = super::TermNode::from_ref(child);
                if !value.exact_members(&["package", "node"]) {
                    return Err(malformed_at(document, child, collector.budget));
                }
                let (Some(package), Some(node)) = (
                    value.get("package").and_then(super::TermNode::as_str),
                    value.get("node").and_then(super::TermNode::as_u64),
                ) else {
                    return Err(malformed_at(document, child, collector.budget));
                };
                RowEntry::Dependency { package, node }
            };
            read_charge::push(
                collector.budget,
                site(0),
                &mut collector.row_sites,
                RowSite {
                    id: child,
                    holder,
                    entry,
                },
            )?;
            continue;
        }
        if let Some(frame) = collector.enter(child, child_walk)? {
            read_charge::push(
                collector.budget,
                site(child_walk.index()),
                &mut stack,
                frame,
            )?;
        }
    }
    let Collector {
        mut sites,
        mut row_sites,
        ..
    } = collector;
    sites.sort_unstable_by_key(|site| site.id.id());
    row_sites.sort_unstable_by_key(|site| site.id.id());
    Ok((sites, row_sites))
}

/// Run the FR-322 operand checks in their order, before any graph meaning
/// check, then rebuild every node's structural key. The first defect of the
/// first step that has one is refused as `malformed_wire`.
///
/// `wire` is the resolved graph: each node-held operand slot already reads as
/// the index segment of the node its row names (see [`resolve_slots`]).
/// Every table and worklist is charged at the `NodeIndex` stage.
#[ix_trace_rs::string_edge]
pub(super) fn check(
    document: &Document,
    wire: &RawCheckedPackageWireV2,
    evidence: &CheckedPackageEvidence,
    budget: &mut NativeJoinBudget,
) -> Result<Vec<Arc<super::CheckedNodeId>>, ValidationFailure> {
    let node_count = wire.semantic_graph.nodes.len();
    let rows = &wire.semantic_graph.operand_rows;
    let graph_at = super::stage_storage::Path::root().key("semantic_graph");
    // 1. Rows.
    if rows.len() != node_count {
        return Err(malformed_path(budget, 0, graph_at.key("operand_rows")));
    }
    let (sites, row_sites) = collect_sites(document, node_count, evidence, budget)?;
    // 2. Placement. A foreign key's segments name its dependency's graph.
    if let Some(site) = sites.iter().find(|site| {
        let invalid_scope = site.foreign_graph.is_none() && site.slot != site.holder.is_some();
        let node_id_names_dependency_position = site.node_id
            && site.slot
            && site.holder.is_some_and(|holder| {
                usize::try_from(site.value)
                    .ok()
                    .and_then(|position| rows[holder].get(position))
                    .is_some_and(|entry| matches!(entry, CheckedOperandEntry::Dependency(_)))
            });
        invalid_scope || node_id_names_dependency_position
    }) {
        return Err(malformed_at(document, site.id, budget));
    }
    // 3. Range.
    let out_of_range = sites.iter().find_map(|site| {
        let limit = match (site.slot, site.holder, site.foreign_graph) {
            (true, Some(holder), None) => rows[holder].len(),
            (false, _, Some(graph)) => graph,
            (false, _, None) => node_count,
            (true, _, _) => 0,
        };
        usize::try_from(site.value)
            .ok()
            .is_none_or(|value| value >= limit)
            .then_some(site.id)
    });
    // A row entry names a node of this graph, or of a supplied dependency's.
    let bad_entry = row_sites.iter().find_map(|site| {
        let (value, limit) = match site.entry {
            RowEntry::Node(value) => (value, node_count),
            RowEntry::Dependency { package, node } => {
                let holder = &wire.semantic_graph.nodes[site.holder];
                let composition = holder.node_tag.as_ref() == "correspondence"
                    && holder.semantic_form.as_ref() == "component_composition";
                let directly_selected = wire
                    .lock
                    .dependency_selections
                    .iter()
                    .any(|selection| selection.identity.as_ref() == package);
                if !composition || !directly_selected {
                    return Some(site.id);
                }
                (
                    node,
                    evidence
                        .dependency_package(package)
                        .map_or(0, |package| package.resolved_graph().nodes.len()),
                )
            }
        };
        usize::try_from(value)
            .ok()
            .is_none_or(|value| value >= limit)
            .then_some(site.id)
    });
    if let Some(at) = [out_of_range, bad_entry]
        .into_iter()
        .flatten()
        .min_by_key(|at| at.id())
    {
        return Err(malformed_at(document, at, budget));
    }
    // 4. Numbering by first occurrence, node by node in graph order. The
    // sites are in document order, so a node's slots are consecutive and in
    // ascending node order.
    let longest_row = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut entries: Vec<(&CheckedOperandEntry, usize)> =
        read_charge::with_capacity(budget, site(0), longest_row)?;
    let mut slots = sites
        .iter()
        .filter(|site| site.slot && site.holder.is_some() && site.foreign_graph.is_none())
        .peekable();
    for (node, row) in rows.iter().enumerate() {
        let mut named = 0u64;
        while let Some(site) = slots.next_if(|site| site.holder == Some(node)) {
            if site.value > named {
                return Err(malformed_at(document, site.id, budget));
            }
            named = named.max(site.value + 1);
        }
        // The first row position that is unnamed or repeats an earlier entry.
        entries.clear();
        entries.extend(row.iter().zip(0..));
        entries.sort_unstable();
        let repeated = entries
            .windows(2)
            .filter(|pair| pair[0].0 == pair[1].0)
            .map(|pair| pair[1].1)
            .min();
        let unnamed = usize::try_from(named)
            .ok()
            .filter(|&named| named < row.len());
        if let Some(position) = [unnamed, repeated].into_iter().flatten().min() {
            return Err(malformed_path(
                budget,
                node,
                graph_at.key("operand_rows").index(node).index(position),
            ));
        }
    }
    drop(entries);
    drop(sites);
    drop(row_sites);
    // 5. Cycle, then the keys themselves.
    let keys = rebuild_keys_with_failure(
        node_count,
        |position| &wire.semantic_graph.nodes[position].node_id,
        |position, slot, budget| {
            malformed_path(
                budget,
                position,
                graph_at
                    .key("nodes")
                    .index(position)
                    .key("node_id")
                    .key("path")
                    .index(slot)
                    .key("operand"),
            )
        },
        budget,
    )?;
    read_charge::end_stage(budget);
    Ok(keys)
}

/// Rewrite every node-held operand slot of the checked nodes to the document
/// index segment of the node its row names. The rest of the reader compares
/// operands by graph index, so a slot is read through its row once, here.
/// Every slot was range-checked by [`check`].
///
/// The worklist of each body is charged at the `owner_schema` form of the
/// wire checks, which this rewrite prepares; a rewritten segment reuses its
/// own key text and allocates nothing.
pub(super) fn resolve_slots(
    wire: &mut RawCheckedPackageWireV2,
    bodies: &[super::CheckedJson],
    budget: &mut NativeJoinBudget,
) -> Result<(), ValidationFailure> {
    let graph = &mut wire.semantic_graph;
    let rows = &graph.operand_rows;
    for (position, ((node, row), body)) in graph.nodes.iter_mut().zip(rows).zip(bodies).enumerate()
    {
        let to_index = |id: &mut super::CheckedNodeId| {
            let Ok(()) = resolve_id_operand_slots(id, row, |package| {
                Ok::<_, std::convert::Infallible>(Arc::clone(package))
            });
        };
        to_index(&mut node.node_id);
        to_index(&mut node.semantic_type);
        for id in &mut node.dependencies {
            to_index(id);
        }
        if let Some(id) = node.owner_model.as_mut() {
            to_index(id);
        }
        // Walk the document-backed body with the same charged worklist the
        // slot rewrite used. IDs stay in the shared document and resolve
        // through `row` when a reader consumes them.
        let site = Site::new(PackageReadStage::WireChecks, position, "owner_schema");
        resolve_document_body(TermNode::of(body), budget, site)?;
    }
    Ok(())
}

/// Rewrites operand-slot path segments through the holder's row. The caller
/// supplies the dependency-package copy, which shares the row's string.
pub(super) fn resolve_id_operand_slots<E>(
    id: &mut super::CheckedNodeId,
    row: &[CheckedOperandEntry],
    mut dependency_package: impl FnMut(&Arc<str>) -> Result<Arc<str>, E>,
) -> Result<(), E> {
    for segment in &mut id.path {
        if let Some(resolved) = resolve_operand_segment(segment, row, &mut dependency_package)? {
            *segment = resolved;
        }
    }
    Ok(())
}

/// Resolves one operand-slot segment through its holder row, if the row names
/// that slot. An unnamed slot remains unresolved for the caller to retain.
#[implements("FR-322-AC-521")]
pub(super) fn resolve_operand_segment<E>(
    segment: &CheckedNodePathSegment,
    row: &[CheckedOperandEntry],
    mut dependency_package: impl FnMut(&Arc<str>) -> Result<Arc<str>, E>,
) -> Result<Option<CheckedNodePathSegment>, E> {
    if !matches!(segment, CheckedNodePathSegment::Operand(_)) {
        return Ok(None);
    }
    let resolved = match held_segment(segment, Some(row), false) {
        Ok(Held::Graph(index)) => CheckedNodePathSegment::Index(index),
        Ok(Held::Foreign(package, node)) => CheckedNodePathSegment::Dependency {
            package: dependency_package(package)?,
            node,
        },
        Ok(Held::Name(_) | Held::Node(_)) | Err(_) => return Ok(None),
    };
    Ok(Some(resolved))
}

fn resolve_document_body(
    body: super::TermNode<'_>,
    budget: &mut NativeJoinBudget,
    site: Site,
) -> Result<(), ValidationFailure> {
    let mut pending = Vec::new();
    read_charge::push(budget, site, &mut pending, body)?;
    while let Some(value) = pending.pop() {
        if let Some(items) = value.items() {
            read_charge::reserve(budget, site, &mut pending, items.len())?;
            pending.extend(items);
        } else if let Some(members) = value.members() {
            read_charge::reserve(budget, site, &mut pending, members.len())?;
            pending.extend(members.map(|(_, value)| value));
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn resolve_value_slots(
    body: &mut serde_json::Value,
    row: &[CheckedOperandEntry],
    budget: &mut NativeJoinBudget,
    site: Site,
) -> Result<(), ValidationFailure> {
    let mut pending = Vec::new();
    read_charge::push(budget, site, &mut pending, body)?;
    while let Some(value) = pending.pop() {
        match value {
            serde_json::Value::Array(items) => {
                read_charge::reserve(budget, site, &mut pending, items.len())?;
                pending.extend(items.iter_mut());
            }
            serde_json::Value::Object(object) => {
                let is_node_id = object.len() == 3
                    && object.contains_key("package")
                    && object.contains_key("ordinal");
                if is_node_id {
                    if let Some(serde_json::Value::Array(path)) = object.get_mut("path") {
                        for segment in path.iter_mut() {
                            let slot = match segment {
                                serde_json::Value::Object(map) if map.len() == 1 => {
                                    map.get("operand").and_then(serde_json::Value::as_u64)
                                }
                                _ => None,
                            };
                            if let (Some(entry), serde_json::Value::Object(map)) = (
                                slot.and_then(|slot| usize::try_from(slot).ok())
                                    .and_then(|slot| row.get(slot)),
                                &mut *segment,
                            ) {
                                // `{"operand": k}` becomes `{"node": entry}` by
                                // renaming the key in the text it already owns.
                                if let Some((mut key, _)) = map.remove_entry("operand") {
                                    key.clear();
                                    key.push_str("node");
                                    match entry {
                                        CheckedOperandEntry::Node(index) => {
                                            map.insert(key, serde_json::Value::from(*index));
                                        }
                                        CheckedOperandEntry::Dependency(operand) => {
                                            map.insert(key, serde_json::Value::from(operand.node));
                                            map.insert(
                                                "package".into(),
                                                serde_json::Value::from(
                                                    operand.package.to_string(),
                                                ),
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                read_charge::reserve(budget, site, &mut pending, object.len())?;
                pending.extend(object.values_mut());
            }
            _ => {}
        }
    }
    Ok(())
}

/// Whether `id` names an operand by slot.
pub(super) fn holds_slot(id: &super::CheckedNodeId) -> bool {
    id.path
        .iter()
        .any(|segment| matches!(segment, CheckedNodePathSegment::Operand(_)))
}

/// The wire form of one resolved node: each node-held ID is written with the
/// operand slot its row names. Callers should project only nodes they own or
/// serialize, rather than clone the complete graph.
pub(super) fn slot_node(
    node: &super::CheckedSemanticNodeV2,
    row: &[super::CheckedOperandEntry],
) -> super::CheckedSemanticNodeV2 {
    let mut out = node.clone();
    out.map_node_ids(|id| {
        let held = id.path.iter().any(|segment| {
            matches!(
                segment,
                CheckedNodePathSegment::Index(_) | CheckedNodePathSegment::Dependency { .. }
            )
        });
        held.then(|| {
            let mut restored = id.clone();
            restore_slots(&mut restored, row);
            restored
        })
    });
    out
}

/// The inverse of [`resolve_slots`] for one node: write each document index
/// segment of a node-held id as the slot the node's row names it by.
pub(super) fn restore_slots(id: &mut super::CheckedNodeId, row: &[CheckedOperandEntry]) {
    for segment in &mut id.path {
        let slot = crate::checked_package::shared::restored_segment_slot(segment, row, |_| {
            Ok::<(), std::convert::Infallible>(())
        })
        .unwrap_or_else(|never| match never {});
        if let Some(slot) = slot {
            *segment = CheckedNodePathSegment::Operand(slot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        charged_structural_ranks, contains_inline_node_path, malformed_at, probe_rank,
        structural_ranks, unmetered_structural_ranks, StructuralRankRequest,
    };
    use crate::checked_package::v2::native_join_budget::{
        NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource, PackageReadStage,
    };
    use crate::checked_package::v2::read_charge::Site;
    use crate::checked_package::v2::structural_order_oracle::{OracleTable, StructuralOrder};
    use crate::checked_package::v2::{CheckedNodeId, CheckedNodePathSegment};
    use filament_canonical::Node;
    use filament_exact::RankReservation;
    use ix_trace_rs::trace;
    use std::sync::Arc;

    fn key(name: &str, operand: Option<&Arc<CheckedNodeId>>, ordinal: u64) -> Arc<CheckedNodeId> {
        let mut path = vec![CheckedNodePathSegment::Name(name.into())];
        path.extend(operand.map(|operand| CheckedNodePathSegment::Node(Arc::clone(operand))));
        Arc::new(CheckedNodeId {
            package: "p".into(),
            path,
            ordinal,
        })
    }

    /// `length` keys, each naming the one before it, with `salt` as the last
    /// ordinal so that two chains differ only at their tops.
    fn chain(length: usize, salt: u64) -> Vec<Arc<CheckedNodeId>> {
        let mut keys: Vec<Arc<CheckedNodeId>> = Vec::with_capacity(length);
        for position in 0..length {
            let ordinal = if position + 1 == length { salt } else { 0 };
            let next = key("n", keys.last(), ordinal);
            keys.push(next);
        }
        keys
    }

    fn node_index_site() -> Site {
        Site::new(PackageReadStage::NodeIndex, 0, "node_index")
    }

    /// The ranks order keys as `CheckedNodeId::cmp` does, give equal keys of
    /// two documents one rank, and rank an independently built ID as a probe.
    #[test]
    #[trace("TC-472", "FR-038-AC-673")]
    fn structural_ranks_rank_like_cmp_and_share_ranks_across_documents() {
        let first = chain(3000, 1);
        let second = chain(3000, 1);
        let other = chain(3000, 2);
        let ranks = unmetered_structural_ranks(&[&first, &second, &other])
            .expect("every operand is a listed key");
        for (a, b) in first.iter().zip(&second) {
            assert!(!Arc::ptr_eq(a, b));
            assert_eq!(ranks.rank_index(a), ranks.rank_index(b));
        }
        for left in first.iter().step_by(97) {
            for right in other.iter().step_by(211) {
                assert_eq!(
                    left.as_ref().cmp(right.as_ref()),
                    ranks.rank_index(left).cmp(&ranks.rank_index(right))
                );
            }
        }
        // The two tops differ only in ordinal, deep below the equal spine.
        let (top, rival) = (first.last().unwrap(), other.last().unwrap());
        assert_eq!(
            top.cmp(rival),
            ranks.rank_index(top).cmp(&ranks.rank_index(rival))
        );
        assert_ne!(ranks.rank_index(top), ranks.rank_index(rival));
        let accept = &mut |_| Ok::<(), ()>(());
        let copy = CheckedNodeId::clone(&second[10]);
        assert_eq!(
            probe_rank(&ranks, &copy, accept),
            Ok(ranks.rank_index(&first[10]))
        );
        let absent = CheckedNodeId {
            package: "q".into(),
            path: vec![CheckedNodePathSegment::Name("n".into())],
            ordinal: 0,
        };
        assert_eq!(probe_rank(&ranks, &absent, accept), Ok(None));
    }

    /// The ranks' tables are charged exactly: the measured requirement admits
    /// and one byte below is denied at the calling locus.
    #[test]
    #[trace("TC-472", "FR-038-AC-673", "FR-358-AC-13")]
    fn structural_ranks_are_charged_to_the_byte_at_the_calling_locus() {
        let keys = chain(200, 0);
        let mut measure = NativeJoinBudget::unlimited();
        assert!(
            charged_structural_ranks(&[&keys], &mut measure, node_index_site())
                .expect("charged")
                .is_some()
        );
        let required = measure.read_storage_consumed();
        let mut exact = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(required);
        assert!(
            charged_structural_ranks(&[&keys], &mut exact, node_index_site())
                .expect("exact allowance admits")
                .is_some()
        );
        assert_eq!(exact.read_storage_consumed(), required);
        let mut short = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(required - 1);
        assert!(charged_structural_ranks(&[&keys], &mut short, node_index_site()).is_err());
        assert_eq!(
            short.first_unpaid_locus(),
            Some(NativeJoinLocus {
                source: NativeJoinLocusSource::PackageRead(PackageReadStage::NodeIndex, 0),
                form: "node_index",
            })
        );
    }

    /// A deep chain, the same chain built again, keys sharing its operands,
    /// flat keys of every leaf segment kind, and a second list repeating some
    /// keys of the first.
    fn parity_corpus() -> (Vec<Arc<CheckedNodeId>>, Vec<Arc<CheckedNodeId>>) {
        let mut keys = chain(64, 3);
        keys.extend(chain(32, 0));
        let spine = keys[..64].to_vec();
        for (at, operand) in spine.iter().enumerate().step_by(5) {
            for ordinal in 0..2 {
                keys.push(key("shared", Some(operand), ordinal + at as u64));
            }
        }
        for number in 0..8_u64 {
            for segment in [
                CheckedNodePathSegment::Index(number),
                CheckedNodePathSegment::Operand(number),
                CheckedNodePathSegment::Dependency {
                    package: "dep".into(),
                    node: number,
                },
            ] {
                keys.push(Arc::new(CheckedNodeId {
                    package: "p".into(),
                    path: vec![CheckedNodePathSegment::Name("flat".into()), segment],
                    ordinal: 0,
                }));
            }
        }
        let repeated = keys.iter().step_by(9).cloned().collect();
        (keys, repeated)
    }

    /// The old order's table for a rank-table request kind.
    fn oracle_table(request: StructuralRankRequest) -> OracleTable {
        match request {
            StructuralRankRequest::Table { kind, .. } => match kind {
                RankReservation::Addresses => OracleTable::Pointers,
                RankReservation::Entries => OracleTable::Entries,
                RankReservation::Worklist => OracleTable::Worklist,
            },
            StructuralRankRequest::Listed { .. } => OracleTable::Positions,
        }
    }

    /// Cumulative-charge parity with the per-graph structural order the
    /// reader used before: the same ranks, the same calling site, a request
    /// kind sequence that is a subsequence of the old one, a total at most
    /// the old one, and at every read-storage limit from zero to the larger
    /// total a first denial at the first request whose cumulative charge
    /// exceeds the limit.
    #[test]
    #[trace("TC-472", "FR-038-AC-673")]
    fn structural_ranks_keep_charge_sites_and_first_denial() {
        let (keys, repeated) = parity_corpus();
        let lists: [&[Arc<CheckedNodeId>]; 2] = [&keys, &repeated];
        let site = Site::new(PackageReadStage::Graph, 7, "graph_ranks");
        let mut kernel: Vec<(OracleTable, usize)> = Vec::new();
        let ranks = structural_ranks(&lists, &mut |request| {
            kernel.push((oracle_table(request), request.block()));
            Ok::<(), ()>(())
        })
        .expect("admitted")
        .expect("every operand is listed");
        let mut oracle: Vec<(OracleTable, usize)> = Vec::new();
        let order = StructuralOrder::build(&lists, &mut |table, bytes| {
            oracle.push((table, bytes));
            Ok(())
        })
        .expect("admitted")
        .expect("every operand is listed");
        for key in keys.iter().chain(&repeated) {
            assert_eq!(ranks.rank_index(key), order.rank(key));
        }
        let mut rest = oracle.iter().map(|(table, _)| *table);
        for (table, _) in &kernel {
            assert!(
                rest.any(|old| old == *table),
                "{table:?} out of the old order's sequence: {kernel:?} against {oracle:?}"
            );
        }
        let total = |requests: &[(OracleTable, usize)]| -> u64 {
            requests.iter().map(|(_, bytes)| *bytes as u64).sum()
        };
        let (kernel_total, oracle_total) = (total(&kernel), total(&oracle));
        assert!(
            kernel_total <= oracle_total,
            "ranks charge {kernel_total} bytes, the old order {oracle_total}"
        );
        println!(
            "structural ranks: {kernel_total} bytes in {} requests; old order: {oracle_total} bytes in {} requests",
            kernel.len(),
            oracle.len()
        );
        let mut prefix = Vec::with_capacity(kernel.len());
        let mut sum = 0_u64;
        for (_, bytes) in &kernel {
            sum += *bytes as u64;
            prefix.push(sum);
        }
        for limit in 0..=oracle_total.max(kernel_total) {
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let built = charged_structural_ranks(&lists, &mut budget, site);
            match prefix.iter().position(|cumulative| *cumulative > limit) {
                None => {
                    assert!(matches!(built, Ok(Some(_))), "limit {limit} admits");
                    assert_eq!(budget.read_storage_consumed(), kernel_total);
                }
                Some(first) => {
                    assert!(built.is_err(), "limit {limit} refuses");
                    assert_eq!(budget.first_unpaid_locus(), Some(site.locus()));
                    assert_eq!(
                        budget.first_unpaid_resource().map(|(_, amount)| amount),
                        Some(kernel[first].1 as u128),
                        "limit {limit}: the first overrun is request {first}"
                    );
                    let paid = first.checked_sub(1).map_or(0, |before| prefix[before]);
                    assert_eq!(budget.read_storage_consumed(), paid);
                }
            }
        }
    }

    /// An operand that is not a listed key gives no ranks, whether the
    /// reachable nodes outnumber the listed keys or repeated keys leave room.
    #[test]
    #[trace("TC-472", "FR-038-AC-673")]
    fn an_unlisted_operand_gives_no_structural_ranks() {
        let keys = chain(6, 0);
        let top = &keys[5..];
        assert!(StructuralOrder::build_unmetered(&[top]).is_none());
        assert!(unmetered_structural_ranks(&[top]).is_none());
        // Three listed handles of one key leave room for its one operand.
        let pair = chain(2, 0);
        let repeated = [
            Arc::clone(&pair[1]),
            Arc::clone(&pair[1]),
            Arc::clone(&pair[1]),
        ];
        let lists: [&[Arc<CheckedNodeId>]; 1] = [&repeated];
        assert!(StructuralOrder::build_unmetered(&lists).is_none());
        assert!(unmetered_structural_ranks(&lists).is_none());
        let mut budget = NativeJoinBudget::unlimited();
        assert!(matches!(
            charged_structural_ranks(&lists, &mut budget, node_index_site()),
            Ok(None)
        ));
        assert!(unmetered_structural_ranks(&[&keys]).is_some());
        // The listed check is by value: an unlisted operand equal to a listed
        // key is ranked with it, where the old order, which found operands by
        // address, gave no order. The ranks are still `CheckedNodeId` order.
        let unlisted = key("a", None, 0);
        let holder = key("k", Some(&unlisted), 0);
        let equal = key("a", None, 0);
        let listed = [Arc::clone(&holder), Arc::clone(&holder), Arc::clone(&equal)];
        assert!(StructuralOrder::build_unmetered(&[&listed]).is_none());
        let ranks = unmetered_structural_ranks(&[&listed]).expect("every operand equals a key");
        assert_eq!(ranks.rank_index(&unlisted), ranks.rank_index(&equal));
        assert_eq!(
            ranks.rank_index(&equal).cmp(&ranks.rank_index(&holder)),
            equal.cmp(&holder)
        );
    }

    fn pointer_document() -> filament_canonical::Document {
        filament_canonical::read(br#"{"a":[1,{"b":2,"c~":[]}],"d":{"e":3}}"#, 1 << 20)
            .expect("document")
    }

    #[trace("TC-472", "FR-038-AC-501", "FR-038-AC-510", "FR-038-AC-511")]
    #[test]
    fn located_faults_pay_exact_pointer_record_and_location_before_allocating() {
        use super::super::super::common::ValidationFailure;
        use super::super::CheckedPackagePendingOutcome;
        let document = pointer_document();
        let mut pending = vec![document.root()];
        while let Some(value) = pending.pop() {
            let run = |limit| {
                let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
                let mut result = None;
                let actual = allocation_counter::measure(|| {
                    result = Some(malformed_at(&document, value, &mut budget));
                });
                (result.unwrap(), actual.bytes_total, budget)
            };
            let (result, actual, mut budget) = run(u64::MAX);
            let ValidationFailure::Refused(refusal) = &result else {
                panic!("located fault")
            };
            assert_eq!(
                refusal.code,
                super::CheckedPackageRefusalCode::MalformedWire
            );
            assert_eq!(refusal.cause, None);
            assert_eq!(refusal.locus, None);
            let required = budget.read_storage_consumed();
            assert_eq!(actual, required);
            assert_eq!(
                budget.take_paid(),
                Some(CheckedPackagePendingOutcome::Refused(
                    super::CheckedPackageRefusalCode::MalformedWire
                ))
            );
            assert_eq!(run(required).0, result);
            for limit in [0, required - 1] {
                let (result, actual, budget) = run(limit);
                assert!(matches!(result, ValidationFailure::Budget(_)));
                assert_eq!(actual, 0, "no part of a denied diagnostic is allocated");
                assert_eq!(budget.read_storage_consumed(), 0);
                assert_eq!(budget.first_unpaid_read_storage(), Some(required as u128));
                assert_eq!(
                    budget.first_unpaid_locus(),
                    Some(NativeJoinLocus {
                        source: NativeJoinLocusSource::PackageRead(PackageReadStage::NodeIndex, 0),
                        form: "diagnostic",
                    })
                );
            }
            match value.node() {
                Node::Object(members) => pending.extend(members.map(|(_, child)| child)),
                Node::Array(items) => pending.extend(items),
                _ => {}
            }
        }
    }

    #[cfg(feature = "test-support")]
    #[trace("TC-472", "FR-038-AC-496", "FR-038-AC-501")]
    #[test]
    fn located_fault_replays_keep_all_prior_caller_counters_and_first_denial() {
        use super::super::native_join_budget::NativeJoinChargeKind;
        let document = pointer_document();
        let Node::Object(mut root) = document.root().node() else {
            panic!("object fixture")
        };
        let array = root.find(|(name, _)| *name == "a").unwrap().1;
        let Node::Array(mut items) = array.node() else {
            panic!("array fixture")
        };
        let target = items.next().unwrap();
        let mut measured = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(u64::MAX);
        let _ = malformed_at(&document, target, &mut measured);
        let required = measured.read_storage_consumed();
        let mut caller = NativeJoinBudget::new(100, 100).with_read_storage_limit(7 + 2 * required);
        let before = caller.begin();
        assert!(caller.charge(NativeJoinChargeKind::Work, 3));
        assert!(caller.charge(NativeJoinChargeKind::Storage, 2));
        super::read_charge::charge(&mut caller, super::site(9), 7).unwrap();
        caller.finish_read(before, 0);
        let original_work_storage = caller.consumed();
        let original_delta = caller.last_success_delta();
        let original_read_delta = caller.last_success_read_storage_delta();
        let mut replay = caller.read_proof_snapshot();
        for step in 1..=2 {
            let mut result = None;
            let actual = allocation_counter::measure(|| {
                result = Some(malformed_at(&document, target, &mut caller));
            });
            let other = malformed_at(&document, target, &mut replay);
            assert_eq!(result.unwrap(), other);
            assert_eq!(
                caller, replay,
                "every captured budget field replays equally"
            );
            assert_eq!(actual.bytes_total, required);
            assert_eq!(caller.read_storage_consumed(), 7 + step * required);
            assert_eq!(caller.consumed(), original_work_storage);
            assert_eq!(caller.last_success_delta(), original_delta);
            assert_eq!(
                caller.last_success_read_storage_delta(),
                original_read_delta
            );
            assert_eq!(caller.first_unpaid_read_storage(), None);
            assert_eq!(caller.take_paid(), replay.take_paid());
        }
        let mut result = None;
        let actual = allocation_counter::measure(|| {
            result = Some(malformed_at(&document, target, &mut caller));
        });
        assert!(matches!(
            result.unwrap(),
            super::ValidationFailure::Budget(_)
        ));
        assert_eq!(actual.bytes_total, 0);
        assert_eq!(caller.first_unpaid_read_storage(), Some(required as u128));
        let denied = caller.read_proof_snapshot();
        let _ = malformed_at(&document, target, &mut caller);
        assert_eq!(
            caller, denied,
            "retry cannot replace the first unpaid charge or clear counters"
        );
    }

    #[trace("TC-472", "FR-038-AC-501", "FR-038-AC-511")]
    #[test]
    fn key_range_and_cycle_faults_keep_the_first_operand_and_pay_their_diagnostic() {
        use super::super::stage_storage::Path;
        for paths in [
            vec![vec![CheckedNodePathSegment::Index(1)]],
            vec![
                vec![CheckedNodePathSegment::Index(1)],
                vec![CheckedNodePathSegment::Index(0)],
            ],
        ] {
            let ids: Vec<_> = paths
                .into_iter()
                .map(|path| CheckedNodeId {
                    package: "p".into(),
                    path,
                    ordinal: 0,
                })
                .collect();
            let run = |limit| {
                let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
                let mut result = None;
                let actual = allocation_counter::measure(|| {
                    result = Some(super::rebuild_keys_with_failure(
                        ids.len(),
                        |position| &ids[position],
                        |position, slot, budget| {
                            super::malformed_path(
                                budget,
                                position,
                                Path::root()
                                    .key("semantic_graph")
                                    .key("nodes")
                                    .index(position)
                                    .key("node_id")
                                    .key("path")
                                    .index(slot)
                                    .key("operand"),
                            )
                        },
                        &mut budget,
                    ));
                });
                (result.unwrap(), actual.bytes_total, budget)
            };
            let (result, actual, budget) = run(u64::MAX);
            let Err(super::ValidationFailure::Refused(refusal)) = &result else {
                panic!("bad operand")
            };
            assert_eq!(
                refusal.code,
                super::CheckedPackageRefusalCode::MalformedWire
            );
            assert_eq!(
                refusal.loci[0].path.as_ref().unwrap().as_str(),
                "/semantic_graph/nodes/0/node_id/path/0/operand"
            );
            assert_eq!(actual, budget.read_storage_consumed());
            assert_eq!(run(actual).0, result);
            let (result, actual, budget) = run(actual - 1);
            assert!(matches!(result, Err(super::ValidationFailure::Budget(_))));
            assert_eq!(actual, budget.read_storage_consumed());
            assert_eq!(budget.first_unpaid_locus().unwrap().form, "diagnostic");
        }
    }

    /// The pointer to every value of a document is found from its id alone.
    ///
    /// Trace: TC-472, FR-038-AC-500.
    #[test]
    fn locate_finds_every_value_by_id() {
        let document = pointer_document();
        let mut found = Vec::new();
        let mut pending = vec![document.root()];
        while let Some(value) = pending.pop() {
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(u64::MAX);
            let super::ValidationFailure::Refused(refusal) =
                malformed_at(&document, value, &mut budget)
            else {
                panic!("affordable located refusal")
            };
            found.push(refusal.loci[0].path.as_ref().unwrap().as_str().to_owned());
            match value.node() {
                Node::Object(members) => pending.extend(members.map(|(_, child)| child)),
                Node::Array(items) => pending.extend(items),
                _ => {}
            }
        }
        found.sort();
        assert_eq!(
            found,
            ["", "/a", "/a/0", "/a/1", "/a/1/b", "/a/1/c~0", "/d", "/d/e"]
        );
    }

    /// Trace: TC-048, FR-038-AC-74, FR-038-AC-377.
    #[test]
    fn envelope_scan_distinguishes_index_from_inline_and_declared_reference() {
        assert!(!contains_inline_node_path(
            br#"{"node_id":{"ordinal":0,"package":"p","path":["x",{"node":1}]}}"#
        ));
        assert!(contains_inline_node_path(
            br#"{"node_id":{"ordinal":0,"package":"p","path":["x",{"ordinal":0,"package":"p","path":["y"]}]}}"#
        ));
        assert!(contains_inline_node_path(
            br#"{"body":{"node":{"ordinal":0,"package":"p","path":[{"node":1}]},"package":"q","term":"dependency_reference"}}"#
        ));
        assert!(!contains_inline_node_path(
            br#"{"details":{"ordinal":0,"package":"p","path":["x"]}}"#
        ));
    }
}

#[cfg(test)]
mod imported_body_storage_tests {
    use super::*;
    use crate::checked_package::v2::{CheckedJson, NativeJoinBudget, TermNode, WorkMeter};
    use ix_trace_rs::trace;
    #[test]
    #[trace("TC-472", "FR-038-AC-511")]
    fn imported_document_comparison_prepays_operand_and_scratch_storage() {
        let body = serde_json::json!({"term":"aggregate","members":[{"term":"reference","target":{"package":"p","path":[{"operand":0}],"ordinal":0}}]});
        let left = CheckedJson::from_value(&body).expect("document");
        let right = CheckedJson::from_value(&body).expect("document");
        let make_keys = || {
            let mut node = Arc::new(super::super::CheckedNodeId {
                package: "p".into(),
                path: vec![CheckedNodePathSegment::Name("target".into())],
                ordinal: 0,
            });
            for _ in 0..512 {
                node = Arc::new(super::super::CheckedNodeId {
                    package: "p".into(),
                    path: vec![CheckedNodePathSegment::Node(node)],
                    ordinal: 0,
                });
            }
            [node]
        };
        let left_keys = make_keys();
        let right_keys = make_keys();
        assert!(!Arc::ptr_eq(&left_keys[0], &right_keys[0]));
        let run = |limit| {
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let mut result = None;
            let allocated = allocation_counter::measure(|| {
                let mut meter = WorkMeter::over(&mut budget);
                meter.at_node(0, "import_body");
                result = Some(equivalent_values(
                    TermNode::of(&left),
                    TermNode::of(&right),
                    &left_keys,
                    &right_keys,
                    &[crate::CheckedOperandEntry::Node(0)],
                    &[crate::CheckedOperandEntry::Node(0)],
                    &mut meter,
                ));
            });
            (result.expect("comparison"), budget, allocated.bytes_total)
        };
        let (result, budget, allocated) = run(u64::MAX);
        assert_eq!(result.ok(), Some(true));
        assert_eq!(allocated, budget.read_storage_consumed());
        let exact = budget.read_storage_consumed();
        let (result, budget, allocated) = run(exact);
        assert_eq!(result.ok(), Some(true));
        assert_eq!(allocated, exact);
        assert_eq!(budget.read_storage_consumed(), exact);
        let (result, budget, allocated) = run(exact - 1);
        assert!(result.is_err());
        assert!(budget.first_unpaid_read_storage().is_some());
        assert_eq!(allocated, budget.read_storage_consumed());
    }
}

#[cfg(test)]
mod held_id_tests {
    use super::*;
    use crate::checked_package::shared::CheckedDependencyOperand;
    use crate::checked_package::v2::CheckedNodeId;
    use ix_trace_rs::trace;

    fn id(path: Vec<CheckedNodePathSegment>) -> CheckedNodeId {
        CheckedNodeId {
            package: "pkg".into(),
            path,
            ordinal: 3,
        }
    }

    fn keys() -> Vec<Arc<CheckedNodeId>> {
        ["k0", "k1"]
            .into_iter()
            .map(|name| Arc::new(id(vec![CheckedNodePathSegment::Name(name.into())])))
            .collect()
    }

    fn row() -> Vec<CheckedOperandEntry> {
        vec![
            CheckedOperandEntry::Node(1),
            CheckedOperandEntry::Dependency(CheckedDependencyOperand {
                package: "lib".into(),
                node: 7,
            }),
            CheckedOperandEntry::Node(5),
        ]
    }

    fn name() -> CheckedNodePathSegment {
        CheckedNodePathSegment::Name("n".into())
    }

    fn resolved(
        segment: CheckedNodePathSegment,
        held: HeldIn<'_>,
    ) -> Result<CheckedNodeId, HeldIdRefusal> {
        resolve_held_id(&id(vec![name(), segment]), held)
    }

    #[test]
    #[trace("FR-038-AC-654")]
    fn a_name_is_accepted_in_every_context() {
        let keys = keys();
        let row = row();
        for held in [
            HeldIn::Structural,
            HeldIn::Document { keys: &keys },
            HeldIn::Node {
                row: &row,
                keys: &keys,
            },
        ] {
            let out = resolve_held_id(&id(vec![name()]), held).expect("name");
            assert_eq!(out, id(vec![name()]));
        }
    }

    #[test]
    #[trace("FR-038-AC-654")]
    fn a_node_segment_is_accepted_in_memory_in_every_context() {
        let keys = keys();
        let row = row();
        let node = CheckedNodePathSegment::Node(Arc::clone(&keys[0]));
        for held in [
            HeldIn::Structural,
            HeldIn::Document { keys: &keys },
            HeldIn::Node {
                row: &row,
                keys: &keys,
            },
        ] {
            let out = resolved(node.clone(), held).expect("node");
            assert_eq!(out.path[1], node);
            assert_eq!(out.package.as_ref(), "pkg");
            assert_eq!(out.ordinal, 3);
        }
    }

    #[test]
    #[trace("FR-038-AC-654", "FR-038-AC-520")]
    fn an_index_segment_resolves_only_in_a_document_held_id() {
        let keys = keys();
        let row = row();
        let out = resolved(
            CheckedNodePathSegment::Index(1),
            HeldIn::Document { keys: &keys },
        )
        .expect("index");
        let CheckedNodePathSegment::Node(held) = &out.path[1] else {
            panic!("an index resolves to a node segment");
        };
        assert!(Arc::ptr_eq(held, &keys[1]));
        assert_eq!(
            resolved(
                CheckedNodePathSegment::Index(2),
                HeldIn::Document { keys: &keys }
            ),
            Err(HeldIdRefusal::OutOfRange { slot: 1 })
        );
        for held in [
            HeldIn::Structural,
            HeldIn::Node {
                row: &row,
                keys: &keys,
            },
        ] {
            assert_eq!(
                resolved(CheckedNodePathSegment::Index(0), held),
                Err(HeldIdRefusal::NotHeldHere { slot: 1 })
            );
        }
    }

    #[test]
    #[trace("FR-038-AC-654", "FR-038-AC-520")]
    fn an_operand_segment_resolves_only_through_a_row() {
        let keys = keys();
        let row = row();
        let out = resolved(
            CheckedNodePathSegment::Operand(0),
            HeldIn::Node {
                row: &row,
                keys: &keys,
            },
        )
        .expect("operand");
        let CheckedNodePathSegment::Node(held) = &out.path[1] else {
            panic!("an operand resolves to a node segment");
        };
        assert!(Arc::ptr_eq(held, &keys[1]));
        // Past the row, and a row entry past the graph.
        for slot in [3, 2] {
            assert_eq!(
                resolved(
                    CheckedNodePathSegment::Operand(slot),
                    HeldIn::Node {
                        row: &row,
                        keys: &keys
                    }
                ),
                Err(HeldIdRefusal::OutOfRange { slot: 1 })
            );
        }
        for held in [HeldIn::Structural, HeldIn::Document { keys: &keys }] {
            assert_eq!(
                resolved(CheckedNodePathSegment::Operand(0), held),
                Err(HeldIdRefusal::NotHeldHere { slot: 1 })
            );
        }
    }

    #[test]
    #[trace("FR-038-AC-654")]
    fn a_dependency_position_is_a_foreign_refusal_in_every_context() {
        let keys = keys();
        let row = row();
        let foreign = HeldIdRefusal::Foreign {
            package: "lib".into(),
            node: 7,
        };
        let written = CheckedNodePathSegment::Dependency {
            package: "lib".into(),
            node: 7,
        };
        for held in [
            HeldIn::Structural,
            HeldIn::Document { keys: &keys },
            HeldIn::Node {
                row: &row,
                keys: &keys,
            },
        ] {
            assert_eq!(resolved(written.clone(), held), Err(foreign.clone()));
        }
        // A row entry that is a dependency position resolves the same way.
        assert_eq!(
            resolved(
                CheckedNodePathSegment::Operand(1),
                HeldIn::Node {
                    row: &row,
                    keys: &keys
                }
            ),
            Err(foreign)
        );
    }

    #[test]
    #[trace("FR-038-AC-654")]
    fn the_slot_of_the_refused_segment_is_reported() {
        let keys = keys();
        let long = id(vec![
            name(),
            name(),
            CheckedNodePathSegment::Index(9),
            CheckedNodePathSegment::Operand(0),
        ]);
        assert_eq!(
            resolve_held_id(&long, HeldIn::Document { keys: &keys }),
            Err(HeldIdRefusal::OutOfRange { slot: 2 })
        );
    }

    /// The body `CheckedPackageV2::resolve_node_held` had before it called
    /// the one resolver, over its operand row and structural keys.
    fn node_held_oracle(
        row: &[CheckedOperandEntry],
        keys: &[Arc<CheckedNodeId>],
        id: &CheckedNodeId,
    ) -> Option<CheckedNodeId> {
        let mut path = Vec::with_capacity(id.path.len());
        for segment in &id.path {
            path.push(match segment {
                CheckedNodePathSegment::Operand(slot) => {
                    let entry = row.get(usize::try_from(*slot).ok()?)?;
                    match entry {
                        CheckedOperandEntry::Node(index) => CheckedNodePathSegment::Node(
                            Arc::clone(keys.get(usize::try_from(*index).ok()?)?),
                        ),
                        CheckedOperandEntry::Dependency(operand) => {
                            CheckedNodePathSegment::Dependency {
                                package: operand.package.clone(),
                                node: operand.node,
                            }
                        }
                    }
                }
                CheckedNodePathSegment::Index(index) => CheckedNodePathSegment::Node(Arc::clone(
                    keys.get(usize::try_from(*index).ok()?)?,
                )),
                other => other.clone(),
            });
        }
        Some(CheckedNodeId {
            package: id.package.clone(),
            path,
            ordinal: id.ordinal,
        })
    }

    #[test]
    #[trace("FR-038-AC-661")]
    fn the_node_key_holder_returns_what_resolve_node_held_returned() {
        let keys = keys();
        let row = row();
        let dependency = CheckedNodePathSegment::Dependency {
            package: "lib".into(),
            node: 7,
        };
        let node = CheckedNodePathSegment::Node(Arc::clone(&keys[0]));
        let rows: Vec<(Vec<CheckedNodePathSegment>, Result<(), HeldIdRefusal>)> = vec![
            (vec![name()], Ok(())),
            (vec![name(), node.clone()], Ok(())),
            (vec![name(), dependency.clone()], Ok(())),
            (vec![name(), CheckedNodePathSegment::Operand(0)], Ok(())),
            (vec![name(), CheckedNodePathSegment::Operand(1)], Ok(())),
            (vec![name(), CheckedNodePathSegment::Index(1)], Ok(())),
            (
                vec![
                    name(),
                    CheckedNodePathSegment::Index(0),
                    CheckedNodePathSegment::Operand(1),
                    dependency,
                    node,
                ],
                Ok(()),
            ),
            (
                vec![name(), CheckedNodePathSegment::Operand(3)],
                Err(HeldIdRefusal::OutOfRange { slot: 1 }),
            ),
            (
                vec![name(), CheckedNodePathSegment::Operand(2)],
                Err(HeldIdRefusal::OutOfRange { slot: 1 }),
            ),
            (
                vec![name(), CheckedNodePathSegment::Index(2)],
                Err(HeldIdRefusal::OutOfRange { slot: 1 }),
            ),
            (
                vec![name(), name(), CheckedNodePathSegment::Operand(u64::MAX)],
                Err(HeldIdRefusal::OutOfRange { slot: 2 }),
            ),
            (
                vec![name(), CheckedNodePathSegment::Index(u64::MAX)],
                Err(HeldIdRefusal::OutOfRange { slot: 1 }),
            ),
        ];
        for (path, expected) in rows {
            let id = id(path);
            let held = HeldIn::NodeKey {
                row: &row,
                keys: &keys,
            };
            let out = resolve_held_id(&id, held);
            assert_eq!(
                out.clone().ok(),
                node_held_oracle(&row, &keys, &id),
                "{id:?}"
            );
            assert_eq!(out.map(|_| ()), expected, "{id:?}");
        }
        let out = resolve_held_id(
            &id(vec![name(), CheckedNodePathSegment::Operand(0)]),
            HeldIn::NodeKey {
                row: &row,
                keys: &keys,
            },
        )
        .expect("operand");
        let CheckedNodePathSegment::Node(held) = &out.path[1] else {
            panic!("an operand resolves to a node segment");
        };
        assert!(Arc::ptr_eq(held, &keys[1]));
    }

    #[test]
    #[trace("FR-038-AC-671")]
    fn the_node_index_holder_writes_index_segments_and_agrees_with_node_key() {
        let keys = keys();
        let row = row();
        let dependency = CheckedNodePathSegment::Dependency {
            package: "lib".into(),
            node: 7,
        };
        let node = CheckedNodePathSegment::Node(Arc::clone(&keys[0]));
        let index = CheckedNodePathSegment::Index;
        let operand = CheckedNodePathSegment::Operand;
        type Row = (
            Vec<CheckedNodePathSegment>,
            Result<Vec<CheckedNodePathSegment>, HeldIdRefusal>,
        );
        let rows: Vec<Row> = vec![
            // Kept as written.
            (vec![name()], Ok(vec![name()])),
            (vec![name(), node.clone()], Ok(vec![name(), node.clone()])),
            (vec![name(), index(1)], Ok(vec![name(), index(1)])),
            // A local slot in range becomes the index segment of its entry.
            (vec![name(), operand(0)], Ok(vec![name(), index(1)])),
            // A dependency position, written or named by the row, is kept.
            (
                vec![name(), dependency.clone()],
                Ok(vec![name(), dependency.clone()]),
            ),
            (
                vec![name(), operand(1)],
                Ok(vec![name(), dependency.clone()]),
            ),
            (
                vec![
                    name(),
                    index(0),
                    operand(1),
                    dependency.clone(),
                    node.clone(),
                ],
                Ok(vec![name(), index(0), dependency.clone(), dependency, node]),
            ),
            // Past the row, a row entry past the graph, an index past the graph.
            (
                vec![name(), operand(3)],
                Err(HeldIdRefusal::OutOfRange { slot: 1 }),
            ),
            (
                vec![name(), operand(2)],
                Err(HeldIdRefusal::OutOfRange { slot: 1 }),
            ),
            (
                vec![name(), index(2)],
                Err(HeldIdRefusal::OutOfRange { slot: 1 }),
            ),
            (
                vec![name(), name(), operand(u64::MAX)],
                Err(HeldIdRefusal::OutOfRange { slot: 2 }),
            ),
            (
                vec![name(), index(u64::MAX)],
                Err(HeldIdRefusal::OutOfRange { slot: 1 }),
            ),
        ];
        let node_index = HeldIn::NodeIndex {
            row: &row,
            nodes: keys.len(),
        };
        let node_key = HeldIn::NodeKey {
            row: &row,
            keys: &keys,
        };
        for (path, expected) in rows {
            let held = id(path);
            let out = resolve_held_id(&held, node_index);
            assert_eq!(out, expected.map(id), "{held:?}");
            let by_key = resolve_held_id(&held, node_key);
            match out {
                Ok(index_form) => {
                    assert_eq!(resolve_held_id(&index_form, node_key), by_key, "{held:?}");
                }
                Err(refusal) => assert_eq!(by_key, Err(refusal), "{held:?}"),
            }
        }
    }
}
