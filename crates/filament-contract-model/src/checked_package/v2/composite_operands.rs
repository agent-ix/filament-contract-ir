// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! FR-038: bounded, package-authored domains of structural comparison operands.

use super::native_join_storage::{check_text_bytes, copy_node, copy_text, LeasedVec};
use super::retained_index::NodePositions;
use super::structural::{
    is_integer_bound, is_non_negative_integer, typed_aggregate, typed_binding, typed_reference,
};
use super::{
    BoundedDomainForm, CheckedCollectionKind, CheckedNodeId, CheckedNodeKind, CheckedOccurrence,
    CheckedPackageV2, CheckedScalarOperandChild, CheckedSemanticNodeV2, CheckedTerm,
    CompositeTypeForm, LiteralKind, ScalarTypeForm, ValueForm,
};
use filament_exact::{Bounds, Needed, PhysicalStop, Stop, StorageBox, StorageBudget, StorageLease};
#[cfg(test)]
use serde_json::Value;
use thiserror::Error;

/// The authentic operands of one selected application occurrence.
///
/// The retained paths, texts and vectors stay reserved in the caller's storage
/// owner until the last clone of the result drops.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedCompositeOperands {
    /// The selected application node.
    pub application: CheckedNodeId,
    /// The selected occurrence belonging to that node.
    pub occurrence: CheckedOccurrence,
    /// The admitted structural comparison operation.
    pub operator: CheckedCompositeOperator,
    /// One entry per argument, without deduplication.
    pub operands: Vec<CheckedCompositeOperand>,
    /// The reservation covering every retained allocation of this result.
    storage: StorageBox<RetainedStorage>,
}

/// A live reservation carried by a result; it takes no part in equality.
#[derive(Debug)]
struct RetainedStorage {
    _lease: StorageLease,
}

impl PartialEq for RetainedStorage {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for RetainedStorage {}

/// The closed structural comparison operators supported by composite operand projection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedCompositeOperator {
    /// Structural equality.
    Eq,
    /// Structural inequality.
    Ne,
}

impl CheckedCompositeOperator {
    #[ix_trace_rs::string_edge]
    fn from_identity(identity: &str) -> Option<Self> {
        match identity {
            "filament.op.structural.eq" => Some(Self::Eq),
            "filament.op.structural.ne" => Some(Self::Ne),
            _ => None,
        }
    }
}

/// One authentic positional operand.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedCompositeOperand {
    /// Zero-based argument position.
    pub ordinal: u64,
    /// The original graph child identity.
    pub child: CheckedScalarOperandChild,
    /// The operand's admitted semantic type.
    pub semantic_type: CheckedNodeId,
    /// Closed literal or authored parameter domain.
    pub domain: CheckedCompositeOperandDomain,
}

/// The authored domain of an operand, without harness draw values.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckedCompositeOperandDomain {
    /// A finite closed graph value; no free introduced positions.
    Literal,
    /// A parameter's retained type structure and introduced positions.
    Parameter {
        /// Type nodes in depth-first child order.
        shape: Vec<CheckedCompositeShapeEntry>,
        /// Unique introduced positions, rooted at the parameter.
        positions: Vec<CheckedCompositeDomainPosition>,
    },
}

/// One type node at one authentic child path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedCompositeShapeEntry {
    /// Original source type node.
    pub type_node: CheckedNodeId,
    /// Closed source kind.
    pub kind: CheckedNodeKind,
    /// Child-index path from the parameter root.
    pub path: Vec<u32>,
    /// Original child edges in source order.
    pub edges: Vec<CheckedCompositeChildEdge>,
}

/// One declared child edge, including path-neutral forwarding.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedCompositeChildEdge {
    /// Original target type identity.
    pub target: CheckedNodeId,
    /// Field/tuple/inner position; absent only for forwarding.
    pub ordinal: Option<u32>,
    /// Record-field name, absent on all other edges.
    pub name: Option<Box<str>>,
    /// Whether the record field uses the optional-presence wrapper.
    pub optional_presence: bool,
}

/// The key and authored descriptor of one introduced position.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedCompositeDomainPosition {
    /// Parameter-rooted child path.
    pub key: CheckedCompositeDomainKey,
    /// Original descriptor source type.
    pub type_node: CheckedNodeId,
    /// Authored constraints, never harness substitutions.
    pub authored: CheckedAuthoredCompositeDomain,
}

/// A position introduced by a package-authored operand type.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum CheckedCompositeDomainKey {
    /// The original parameter node and its child-index path.
    Node {
        /// Original parameter identity.
        node: CheckedNodeId,
        /// Authentic child-index path.
        path: Vec<u32>,
    },
}

/// An admitted canonical decimal endpoint, without fixed-width narrowing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedCanonicalIntegerBound(Box<str>);

impl CheckedCanonicalIntegerBound {
    /// Returns the exact admitted canonical decimal spelling.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The closed authored descriptor vocabulary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckedAuthoredCompositeDomain {
    /// Exact authored inclusive integer endpoints.
    IntegerRange {
        /// Inclusive lower endpoint.
        lower: CheckedCanonicalIntegerBound,
        /// Inclusive upper endpoint.
        upper: CheckedCanonicalIntegerBound,
    },
    /// Integer with no authored finite range.
    UnboundedInteger,
    /// Exact authored collection cardinality endpoints.
    Collection {
        /// Original collection form.
        kind: CheckedCollectionKind,
        /// Inclusive minimum cardinality.
        minimum: CheckedCanonicalIntegerBound,
        /// Inclusive maximum cardinality.
        maximum: CheckedCanonicalIntegerBound,
    },
    /// Collection with no authored finite cardinality maximum.
    UnboundedCollection {
        /// Original collection form.
        kind: CheckedCollectionKind,
    },
    /// Original nominal enum order and identifiers.
    Enum {
        /// Whether authored member order is semantically ordered.
        ordered: bool,
        /// Admitted member order, byte-ascending when unordered.
        members: Vec<Box<str>>,
    },
    /// Recursion at a record/tuple's first-entry path.
    UnboundedDepth {
        /// Actual recursive declaration node.
        declaration: CheckedNodeId,
        /// All distinct actual reentry paths, lexicographically sorted.
        reentry_paths: Vec<Vec<u32>>,
    },
    /// An authored leaf whose downstream coverage is owned by its consumer.
    Whole {
        /// Original source kind, including bounded wrappers.
        kind: CheckedNodeKind,
    },
}

/// The exact unsupported operand condition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedUnsupportedCompositeOperand {
    /// Defensive integer-inline case excluded by catalog admission.
    InlineInteger,
    /// Any other top-level inline literal, including none.
    InlineNonInteger,
    /// An application subterm rather than a parameter or closed graph value.
    ApplicationSubterm,
    /// A semantic type outside the structural-kind family.
    NonStructuralType,
    /// A graph subtree containing a free parameter, application or value cycle.
    NonliteralGraphValue,
}

/// Why the authored projection cannot return a complete result.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum CheckedCompositeOperandError {
    /// Requested application identity is absent.
    #[error("unknown checked node")]
    UnknownNode { node: CheckedNodeId },
    /// Requested node has no application term.
    #[error("checked node is not an application")]
    NotApplication { node: CheckedNodeId },
    /// Supplied occurrence is absent from that application.
    #[error("application occurrence is absent")]
    MissingOccurrence {
        application: CheckedNodeId,
        occurrence: CheckedOccurrence,
    },
    /// Catalog identity is missing or unknown.
    #[error("unknown application operation")]
    UnknownOperator { application: CheckedNodeId },
    /// Catalog operation is neither structural.eq nor structural.ne.
    #[error("ineligible application operation")]
    IneligibleOperator { application: CheckedNodeId },
    /// Valid typed target names an absent graph value.
    #[error("referenced operand child is absent")]
    MissingChild { ordinal: u64, child: CheckedNodeId },
    /// Target is absent or cannot decode as a checked identity.
    #[error("operand reference target is malformed")]
    MalformedChild { ordinal: u64 },
    /// The exact unsupported operand and its available type locus.
    #[error("unsupported composite operand")]
    UnsupportedOperand {
        ordinal: u64,
        type_node: Option<CheckedNodeId>,
        reason: CheckedUnsupportedCompositeOperand,
    },
    /// Missing/malformed type structure or unanchored cycle.
    #[error("malformed authored domain")]
    MalformedDomain {
        ordinal: u64,
        type_node: Option<CheckedNodeId>,
    },
    /// Union payload projection is outside this accessor.
    #[error("unsupported authored domain")]
    UnsupportedDomain {
        ordinal: u64,
        type_node: CheckedNodeId,
    },
    /// Actual positional width conversion failed.
    #[error("composite position cannot fit its wire width")]
    PositionOutOfRange {
        ordinal: Option<u64>,
        type_node: Option<CheckedNodeId>,
    },
    /// The first visit past the limit, including counter overflow.
    #[error("composite accessor work limit exhausted")]
    WorkLimit { limit: u64 },
    /// A storage bound denial, allocator failure, cancellation or value limit.
    #[error("composite accessor stopped")]
    Stopped { stop: Stop },
}

type Error = CheckedCompositeOperandError;
type Result<T> = std::result::Result<T, Error>;

/// Discrete visits against the caller's limit, with the storage owner every
/// retained allocation of one projection is reserved from.
struct Walk<'b> {
    limit: u64,
    visits: u64,
    bounds: &'b Bounds,
    storage: &'b StorageBudget,
    /// The one growing reservation of everything the result retains.
    retained: StorageLease,
}

fn stopped(stop: Stop) -> Error {
    Error::Stopped { stop }
}

fn allocation_bytes<T>(capacity: usize) -> Result<u64> {
    std::alloc::Layout::array::<T>(capacity)
        .ok()
        .and_then(|layout| u64::try_from(layout.size()).ok())
        .ok_or(stopped(Stop::Physical(PhysicalStop::Capacity {
            requested: Needed::Unrepresentable,
        })))
}

impl<'b> Walk<'b> {
    fn new(limit: u64, bounds: &'b Bounds, storage: &'b StorageBudget) -> Result<Self> {
        Ok(Self {
            limit,
            visits: 0,
            bounds,
            storage,
            retained: storage.reserve(0).map_err(stopped)?,
        })
    }

    /// Count one visit; cancellation and an exhausted limit stop it.
    fn visit(&mut self) -> Result<()> {
        self.visits(1)
    }

    fn visits(&mut self, amount: u64) -> Result<()> {
        self.bounds.poll().map_err(stopped)?;
        match self.visits.checked_add(amount) {
            Some(next) if next <= self.limit => {
                self.visits = next;
                Ok(())
            }
            _ => Err(Error::WorkLimit { limit: self.limit }),
        }
    }

    /// Text examined in place is admitted by the caller's text limit alone.
    fn examine(&self, text: &str) -> Result<()> {
        check_text_bytes(self.bounds, text.len()).map_err(stopped)
    }

    /// Grow the result reservation before the allocation it covers.
    fn reserve(&mut self, bytes: u64) -> Result<()> {
        let total = self
            .retained
            .bytes()
            .checked_add(bytes)
            .ok_or(stopped(Stop::Physical(PhysicalStop::Capacity {
                requested: Needed::Unrepresentable,
            })))?;
        self.retained.resize(total).map_err(stopped)
    }

    fn release(&mut self, bytes: u64) {
        let total = self.retained.bytes().saturating_sub(bytes);
        self.retained
            .resize(total)
            .expect("shrinking an admitted reservation is infallible");
    }

    fn adopt(&mut self, lease: StorageLease) {
        self.retained
            .merge(lease)
            .expect("one storage owner backs the whole projection");
    }

    /// A retained vector with exactly `capacity` reserved and allocated.
    fn vec<T>(&mut self, capacity: usize) -> Result<Vec<T>> {
        self.bounds.poll().map_err(stopped)?;
        let bytes = allocation_bytes::<T>(capacity)?;
        self.reserve(bytes)?;
        let mut items = Vec::new();
        items.try_reserve_exact(capacity).map_err(|_| {
            stopped(Stop::Physical(PhysicalStop::Allocation {
                requested_bytes: usize::try_from(bytes).unwrap_or(usize::MAX),
            }))
        })?;
        Ok(items)
    }

    /// Push onto a retained vector, reserving its grown allocation first.
    fn push<T>(&mut self, items: &mut Vec<T>, item: T) -> Result<()> {
        self.bounds.poll().map_err(stopped)?;
        if items.len() == items.capacity() {
            let old = allocation_bytes::<T>(items.capacity())?;
            let capacity = items
                .capacity()
                .checked_mul(2)
                .map(|doubled| doubled.max(4))
                .ok_or(stopped(Stop::Physical(PhysicalStop::Capacity {
                    requested: Needed::Unrepresentable,
                })))?;
            let new = allocation_bytes::<T>(capacity)?;
            self.reserve(new)?;
            items
                .try_reserve_exact(capacity - items.len())
                .map_err(|_| {
                    stopped(Stop::Physical(PhysicalStop::Allocation {
                        requested_bytes: usize::try_from(new).unwrap_or(usize::MAX),
                    }))
                })?;
            self.release(old);
        }
        items.push(item);
        Ok(())
    }

    /// A retained path of `prefix` followed by `last`; one visit per element.
    fn path(&mut self, prefix: &[u32], last: Option<u32>) -> Result<Vec<u32>> {
        let length = prefix.len() + usize::from(last.is_some());
        self.visits(u64::try_from(length).unwrap_or(u64::MAX))?;
        let mut path = self.vec(length)?;
        path.extend_from_slice(prefix);
        path.extend(last);
        Ok(path)
    }

    fn text(&mut self, text: &str) -> Result<Box<str>> {
        self.examine(text)?;
        let (text, lease) = copy_text(text, self.storage).map_err(stopped)?;
        self.adopt(lease);
        Ok(text)
    }

    fn node(&mut self, id: &CheckedNodeId) -> Result<CheckedNodeId> {
        self.bounds.poll().map_err(stopped)?;
        let (id, lease) = copy_node(id, self.storage).map_err(stopped)?;
        self.adopt(lease);
        Ok(id)
    }

    /// Scratch that releases its reservation when it drops.
    fn scratch<T>(&self) -> Result<LeasedVec<T>> {
        self.bounds.poll().map_err(stopped)?;
        LeasedVec::with_capacity(self.storage, 0).map_err(stopped)
    }

    /// Move the accumulated reservation into the result.
    fn finish(self) -> Result<StorageBox<RetainedStorage>> {
        StorageBox::admitted(
            RetainedStorage {
                _lease: self.retained,
            },
            self.bounds,
            self.storage,
        )
        .map_err(stopped)
    }
}

struct Graph<'a> {
    nodes: &'a [CheckedSemanticNodeV2],
    kinds: &'a [CheckedNodeKind],
    index: &'a dyn NodePositions,
}

impl<'a> Graph<'a> {
    fn node(
        &self,
        id: &CheckedNodeId,
        walk: &mut Walk<'_>,
    ) -> Result<Option<&'a CheckedSemanticNodeV2>> {
        walk.visit()?;
        Ok(self
            .position(id)
            .and_then(|position| self.nodes.get(position)))
    }

    fn position(&self, id: &CheckedNodeId) -> Option<usize> {
        self.index
            .position(id, &|position| &self.nodes[position].node_id)
    }

    fn kind(&self, node: &CheckedSemanticNodeV2) -> Option<CheckedNodeKind> {
        self.position(&node.node_id)
            .and_then(|position| self.kinds.get(position))
            .copied()
    }

    fn term(&self, node: &CheckedSemanticNodeV2) -> Option<&'a CheckedTerm> {
        self.position(&node.node_id)
            .and_then(|position| self.nodes.get(position))
            .map(|node| &node.body)
    }
}

fn type_error(ordinal: u64, node: Option<CheckedNodeId>) -> Error {
    Error::MalformedDomain {
        ordinal,
        type_node: node,
    }
}

fn unsupported(
    ordinal: u64,
    node: Option<CheckedNodeId>,
    reason: CheckedUnsupportedCompositeOperand,
) -> Error {
    Error::UnsupportedOperand {
        ordinal,
        type_node: node,
        reason,
    }
}

fn collection(kind: CheckedNodeKind) -> Option<CheckedCollectionKind> {
    match kind {
        CheckedNodeKind::CompositeType(CompositeTypeForm::Sequence) => {
            Some(CheckedCollectionKind::Sequence)
        }
        CheckedNodeKind::CompositeType(CompositeTypeForm::Set) => Some(CheckedCollectionKind::Set),
        CheckedNodeKind::CompositeType(CompositeTypeForm::Bag) => Some(CheckedCollectionKind::Bag),
        CheckedNodeKind::CompositeType(CompositeTypeForm::OrderedSet) => {
            Some(CheckedCollectionKind::OrderedSet)
        }
        _ => None,
    }
}

impl CheckedPackageV2 {
    /// Returns authored domains in argument order with their typed operator:
    /// `Eq` for `structural.eq` or `Ne` for `structural.ne`.
    ///
    /// The supplied occurrence must belong to the application. `work_limit`
    /// bounds discrete visits: graph-node resolutions, visited shapes and
    /// positions, traversed edges and retained path elements. Every retained
    /// path, text and vector is reserved from `storage` before it is allocated
    /// and stays reserved until the result and its clones drop. No partial
    /// result or harness-bound substitution is returned on refusal.
    pub fn composite_application_operands(
        &self,
        application: &CheckedNodeId,
        occurrence: &CheckedOccurrence,
        work_limit: u64,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<CheckedCompositeOperands> {
        let graph = Graph {
            nodes: &self.wire.semantic_graph.nodes,
            kinds: &self.kinds,
            index: self.node_index.as_ref(),
        };
        let mut walk = Walk::new(work_limit, bounds, storage)?;
        let node = graph
            .node(application, &mut walk)?
            .ok_or_else(|| Error::UnknownNode {
                node: application.clone(),
            })?;
        let Some(CheckedTerm::Application {
            operation,
            arguments,
            ..
        }) = self.term(application)
        else {
            return Err(Error::NotApplication {
                node: application.clone(),
            });
        };
        if !node.occurrences.contains(occurrence) {
            return Err(Error::MissingOccurrence {
                application: application.clone(),
                occurrence: occurrence.clone(),
            });
        }
        let identity = operation
            .identity()
            .filter(|id| self.catalog.entry(id).is_some())
            .ok_or_else(|| Error::UnknownOperator {
                application: application.clone(),
            })?;
        let operator = CheckedCompositeOperator::from_identity(identity).ok_or_else(|| {
            Error::IneligibleOperator {
                application: application.clone(),
            }
        })?;
        let mut operands = walk.vec(arguments.len())?;
        for (index, argument) in arguments.iter().enumerate() {
            let ordinal = argument_ordinal(index)?;
            walk.visit()?;
            if let CheckedTerm::Literal {
                type_id,
                value_kind,
                ..
            } = argument
            {
                let reason = if *value_kind == LiteralKind::Integer {
                    CheckedUnsupportedCompositeOperand::InlineInteger
                } else {
                    CheckedUnsupportedCompositeOperand::InlineNonInteger
                };
                return Err(unsupported(ordinal, Some(type_id.clone()), reason));
            }
            if let CheckedTerm::Application { result_type, .. } = argument {
                return Err(unsupported(
                    ordinal,
                    Some(result_type.clone()),
                    CheckedUnsupportedCompositeOperand::ApplicationSubterm,
                ));
            }
            let CheckedTerm::Reference { target: id } = argument else {
                return Err(Error::MalformedChild { ordinal });
            };
            let child = graph
                .node(id, &mut walk)?
                .ok_or_else(|| Error::MissingChild {
                    ordinal,
                    child: id.clone(),
                })?;
            if let Some(CheckedTerm::Application { result_type, .. }) = self.term(id) {
                return Err(unsupported(
                    ordinal,
                    Some(result_type.clone()),
                    CheckedUnsupportedCompositeOperand::ApplicationSubterm,
                ));
            }
            // An accessor of the admitted package, outside the read: its
            // visited set is its own, and releases with the call.
            let mut seen = walk.scratch::<usize>()?;
            let mut denied = None;
            let resolution = super::operations::resolve_family_with_selected(
                &child.semantic_type,
                |visit| match visit {
                    super::operations::FamilyVisit::Node(id) => {
                        graph.node(id, &mut walk).map(|node| {
                            node.and_then(|node| graph.kind(node).map(|kind| (node, kind)))
                        })
                    }
                    super::operations::FamilyVisit::Forward => {
                        walk.visit()?;
                        Ok(None)
                    }
                },
                |id| self.models.variant_family(id),
                &mut |id| match graph.position(id) {
                    Some(position) => seen.insert_unique(position).unwrap_or_else(|stop| {
                        denied = Some(stop);
                        false
                    }),
                    None => false,
                },
            )?;
            if let Some(stop) = denied {
                return Err(stopped(stop));
            }
            let family = match resolution {
                super::operations::FamilyResolution::Family(family) => Some(family),
                super::operations::FamilyResolution::NoFamily => None,
                super::operations::FamilyResolution::Malformed(type_node) => {
                    return Err(type_error(ordinal, Some(type_node)));
                }
            };
            if !family.is_some_and(|family| self.catalog.family_fits(family, "structural_kind")) {
                return Err(unsupported(
                    ordinal,
                    Some(child.semantic_type.clone()),
                    CheckedUnsupportedCompositeOperand::NonStructuralType,
                ));
            }
            let domain = if graph.kind(child) == Some(CheckedNodeKind::Value(ValueForm::Parameter))
            {
                let (shape, positions) =
                    project_type(&graph, id, &child.semantic_type, ordinal, &mut walk)?;
                CheckedCompositeOperandDomain::Parameter { shape, positions }
            } else {
                closed_literal(&graph, child, ordinal, &mut walk)?;
                CheckedCompositeOperandDomain::Literal
            };
            let operand = CheckedCompositeOperand {
                ordinal,
                child: CheckedScalarOperandChild::GraphChild(walk.node(id)?),
                semantic_type: walk.node(&child.semantic_type)?,
                domain,
            };
            walk.push(&mut operands, operand)?;
        }
        let retained_application = walk.node(application)?;
        Ok(CheckedCompositeOperands {
            application: retained_application,
            occurrence: occurrence.clone(),
            operator,
            operands,
            storage: walk.finish()?,
        })
    }
}

fn argument_ordinal(index: usize) -> Result<u64> {
    u64::try_from(index).map_err(|_| Error::PositionOutOfRange {
        ordinal: None,
        type_node: None,
    })
}

fn child_ordinal(index: usize, ordinal: u64, node: &CheckedNodeId) -> Result<u32> {
    u32::try_from(index).map_err(|_| Error::PositionOutOfRange {
        ordinal: Some(ordinal),
        type_node: Some(node.clone()),
    })
}

fn forwarding_target<'a>(
    graph: &Graph<'a>,
    node: &'a CheckedSemanticNodeV2,
    kind: CheckedNodeKind,
) -> Option<&'a CheckedNodeId> {
    match kind {
        CheckedNodeKind::CompositeType(CompositeTypeForm::Alias) => {
            let [inner] = typed_aggregate(graph.term(node)?)? else {
                return None;
            };
            typed_reference(inner)
        }
        CheckedNodeKind::BoundedDomain(form)
            if !matches!(
                form,
                BoundedDomainForm::ModelPopulation | BoundedDomainForm::FiniteTracePopulation
            ) =>
        {
            Some(&node.semantic_type)
        }
        _ => None,
    }
}

fn descriptor_kind<'a>(
    graph: &Graph<'a>,
    id: &'a CheckedNodeId,
    ordinal: u64,
    walk: &mut Walk<'_>,
) -> Result<CheckedNodeKind> {
    let mut current = id;
    let mut seen = walk.scratch::<&CheckedNodeId>()?;
    loop {
        let node = graph
            .node(current, walk)?
            .ok_or_else(|| type_error(ordinal, Some(current.clone())))?;
        let kind = graph
            .kind(node)
            .ok_or_else(|| type_error(ordinal, Some(current.clone())))?;
        if seen.contains(&current) {
            return Err(type_error(ordinal, Some(current.clone())));
        }
        if let Some(next) = forwarding_target(graph, node, kind) {
            walk.visit()?;
            seen.push(current).map_err(stopped)?;
            current = next;
        } else if matches!(
            kind,
            CheckedNodeKind::CompositeType(CompositeTypeForm::Alias)
        ) {
            return Err(type_error(ordinal, Some(current.clone())));
        } else {
            return Ok(kind);
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Suppression {
    None,
    Integer,
    Collection,
    Whole,
}

struct TypeFrame<'a> {
    node: &'a CheckedSemanticNodeV2,
    kind: CheckedNodeKind,
    suppression: Suppression,
    next: usize,
    /// Index of this frame's entry, whose path is the frame's path.
    shape: usize,
}

fn anchor(kind: CheckedNodeKind) -> bool {
    matches!(
        kind,
        CheckedNodeKind::CompositeType(CompositeTypeForm::Record | CompositeTypeForm::Tuple)
    )
}

fn position(
    positions: &mut Vec<CheckedCompositeDomainPosition>,
    root: &CheckedNodeId,
    source: &CheckedNodeId,
    path: &[u32],
    authored: CheckedAuthoredCompositeDomain,
    walk: &mut Walk<'_>,
) -> Result<()> {
    let key = CheckedCompositeDomainKey::Node {
        node: walk.node(root)?,
        path: walk.path(path, None)?,
    };
    let position = CheckedCompositeDomainPosition {
        key,
        type_node: walk.node(source)?,
        authored,
    };
    walk.push(positions, position)
}

fn depth_position(
    positions: &mut Vec<CheckedCompositeDomainPosition>,
    root: &CheckedNodeId,
    declaration: &CheckedNodeId,
    entered: &[u32],
    reentry: &[u32],
    ordinal: u64,
    walk: &mut Walk<'_>,
) -> Result<()> {
    walk.visit()?;
    if let Some(found) = positions.iter_mut().find(|entry| {
        matches!(&entry.key, CheckedCompositeDomainKey::Node { node, path } if node == root && path == entered)
    }) {
        let CheckedAuthoredCompositeDomain::UnboundedDepth { reentry_paths, .. } = &mut found.authored else {
            return Err(Error::MalformedDomain { ordinal, type_node: Some(declaration.clone()) });
        };
        if !reentry_paths.iter().any(|path| path == reentry) {
            let reentry = walk.path(reentry, None)?;
            walk.push(reentry_paths, reentry)?;
            reentry_paths.sort();
        }
        Ok(())
    } else {
        let key = CheckedCompositeDomainKey::Node {
            node: walk.node(root)?,
            path: walk.path(entered, None)?,
        };
        let mut reentry_paths = walk.vec(1)?;
        let reentry = walk.path(reentry, None)?;
        walk.push(&mut reentry_paths, reentry)?;
        let position = CheckedCompositeDomainPosition {
            key,
            type_node: walk.node(declaration)?,
            authored: CheckedAuthoredCompositeDomain::UnboundedDepth {
                declaration: walk.node(declaration)?,
                reentry_paths,
            },
        };
        walk.push(positions, position)
    }
}

fn bound(
    graph: &Graph<'_>,
    node: &CheckedSemanticNodeV2,
    name: &str,
    ordinal: u64,
    natural: bool,
    walk: &mut Walk<'_>,
) -> Result<CheckedCanonicalIntegerBound> {
    let malformed = || type_error(ordinal, Some(node.node_id.clone()));
    let Some(CheckedTerm::Aggregate { members, .. }) = graph.term(node) else {
        return Err(malformed());
    };
    let term = members
        .iter()
        .find_map(|member| match member {
            CheckedTerm::Binding {
                name: found, value, ..
            } if found.as_ref() == name => Some(value),
            _ => None,
        })
        .ok_or_else(malformed)?;
    let CheckedTerm::Literal {
        value_kind: LiteralKind::Integer,
        value,
        ..
    } = term.as_ref()
    else {
        return Err(malformed());
    };
    let text = value.as_str().ok_or_else(malformed)?;
    walk.examine(text)?;
    let valid = if natural {
        is_non_negative_integer(text)
    } else {
        is_integer_bound(text)
    };
    if !valid {
        return Err(malformed());
    }
    Ok(CheckedCanonicalIntegerBound(walk.text(text)?))
}

fn descriptor<'a>(
    graph: &Graph<'a>,
    frame: &TypeFrame<'a>,
    ordinal: u64,
    walk: &mut Walk<'_>,
) -> Result<(Option<CheckedAuthoredCompositeDomain>, Suppression)> {
    use CheckedAuthoredCompositeDomain as D;
    use CheckedNodeKind as K;
    let node = frame.node;
    let inherited = frame.suppression;
    let malformed = || type_error(ordinal, Some(node.node_id.clone()));
    let suppress = |required| {
        if inherited == Suppression::None {
            Ok(false)
        } else if inherited == required {
            Ok(true)
        } else {
            Err(malformed())
        }
    };
    if matches!(
        frame.kind,
        K::ScalarType(_)
            | K::BoundedDomain(_)
            | K::CompositeType(
                CompositeTypeForm::Reference
                    | CompositeTypeForm::Sequence
                    | CompositeTypeForm::Set
                    | CompositeTypeForm::Bag
                    | CompositeTypeForm::OrderedSet
            )
    ) && frame.kind != K::ScalarType(ScalarTypeForm::Boolean)
        && inherited == Suppression::None
    {
        walk.visit()?;
    }
    let value = match frame.kind {
        K::ScalarType(ScalarTypeForm::Boolean) => (None, Suppression::None),
        K::ScalarType(ScalarTypeForm::Integer) => (
            (!suppress(Suppression::Integer)?).then_some(D::UnboundedInteger),
            inherited,
        ),
        K::ScalarType(ScalarTypeForm::Enum) => {
            if inherited != Suppression::None {
                return Err(malformed());
            }
            let CheckedTerm::NominalBody(body) = &node.body else {
                return Err(malformed());
            };
            let super::identity::NominalBodyKind::Enum {
                ordered,
                members: names,
            } = body.kind()
            else {
                return Err(malformed());
            };
            let mut members = walk.vec(names.len())?;
            for member in names {
                let member = walk.text(member)?;
                walk.push(&mut members, member)?;
            }
            (
                Some(D::Enum {
                    ordered: *ordered,
                    members,
                }),
                Suppression::None,
            )
        }
        K::ScalarType(
            ScalarTypeForm::Rational
            | ScalarTypeForm::Decimal
            | ScalarTypeForm::Float32
            | ScalarTypeForm::Float64
            | ScalarTypeForm::Text
            | ScalarTypeForm::Dimension
            | ScalarTypeForm::Unit
            | ScalarTypeForm::CompoundUnit
            | ScalarTypeForm::CarriedQuantity
            | ScalarTypeForm::BoundedQuantity
            | ScalarTypeForm::ClockReference,
        ) => (
            (!suppress(Suppression::Whole)?).then_some(D::Whole { kind: frame.kind }),
            inherited,
        ),
        K::BoundedDomain(BoundedDomainForm::IntegerRange) => {
            let source = descriptor_kind(graph, &node.semantic_type, ordinal, walk)?;
            if source != K::ScalarType(ScalarTypeForm::Integer) {
                return Err(malformed());
            }
            if suppress(Suppression::Integer)? {
                (None, inherited)
            } else {
                (
                    Some(D::IntegerRange {
                        lower: bound(graph, node, "min", ordinal, false, walk)?,
                        upper: bound(graph, node, "max", ordinal, false, walk)?,
                    }),
                    Suppression::Integer,
                )
            }
        }
        K::BoundedDomain(BoundedDomainForm::CollectionBounds) => {
            let source = descriptor_kind(graph, &node.semantic_type, ordinal, walk)?;
            let kind = collection(source).ok_or_else(malformed)?;
            if suppress(Suppression::Collection)? {
                (None, inherited)
            } else {
                (
                    Some(D::Collection {
                        kind,
                        minimum: bound(graph, node, "min", ordinal, true, walk)?,
                        maximum: bound(graph, node, "max", ordinal, true, walk)?,
                    }),
                    Suppression::Collection,
                )
            }
        }
        K::BoundedDomain(
            BoundedDomainForm::RationalRange
            | BoundedDomainForm::DecimalRange
            | BoundedDomainForm::FloatRounding
            | BoundedDomainForm::TextBounds,
        ) => {
            let source = descriptor_kind(graph, &node.semantic_type, ordinal, walk)?;
            let valid = matches!(
                (frame.kind, source),
                (
                    K::BoundedDomain(BoundedDomainForm::RationalRange),
                    K::ScalarType(ScalarTypeForm::Rational)
                ) | (
                    K::BoundedDomain(BoundedDomainForm::DecimalRange),
                    K::ScalarType(ScalarTypeForm::Decimal)
                ) | (
                    K::BoundedDomain(BoundedDomainForm::FloatRounding),
                    K::ScalarType(ScalarTypeForm::Float32 | ScalarTypeForm::Float64)
                ) | (
                    K::BoundedDomain(BoundedDomainForm::TextBounds),
                    K::ScalarType(ScalarTypeForm::Text)
                )
            );
            if !valid {
                return Err(malformed());
            }
            (
                (!suppress(Suppression::Whole)?).then_some(D::Whole { kind: frame.kind }),
                Suppression::Whole,
            )
        }
        K::BoundedDomain(BoundedDomainForm::ModelPopulation) => (
            (!suppress(Suppression::Whole)?).then_some(D::Whole { kind: frame.kind }),
            inherited,
        ),
        K::BoundedDomain(BoundedDomainForm::FiniteTracePopulation) => (
            (!suppress(Suppression::Whole)?).then_some(D::Whole { kind: frame.kind }),
            inherited,
        ),
        K::CompositeType(
            CompositeTypeForm::Sequence
            | CompositeTypeForm::Set
            | CompositeTypeForm::Bag
            | CompositeTypeForm::OrderedSet,
        ) => {
            let kind = collection(frame.kind).ok_or_else(malformed)?;
            (
                (!suppress(Suppression::Collection)?).then_some(D::UnboundedCollection { kind }),
                inherited,
            )
        }
        K::CompositeType(CompositeTypeForm::Reference) => (
            (!suppress(Suppression::Whole)?).then_some(D::Whole { kind: frame.kind }),
            inherited,
        ),
        K::CompositeType(CompositeTypeForm::Union) => {
            return Err(Error::UnsupportedDomain {
                ordinal,
                type_node: node.node_id.clone(),
            });
        }
        K::CompositeType(CompositeTypeForm::Alias) => (None, inherited),
        K::CompositeType(
            CompositeTypeForm::Record | CompositeTypeForm::Tuple | CompositeTypeForm::Option,
        ) => {
            if inherited != Suppression::None {
                return Err(malformed());
            }
            (None, inherited)
        }
        _ => return Err(malformed()),
    };
    Ok(value)
}

/// The next retained edge of `frame` and the type node it targets.
fn next_edge<'a>(
    graph: &Graph<'a>,
    frame: &mut TypeFrame<'a>,
    ordinal: u64,
    walk: &mut Walk<'_>,
) -> Result<Option<(CheckedCompositeChildEdge, &'a CheckedNodeId)>> {
    use CheckedNodeKind as K;
    let node = frame.node;
    let malformed = || type_error(ordinal, Some(node.node_id.clone()));
    let index = frame.next;
    let indexed = match frame.kind {
        K::CompositeType(
            CompositeTypeForm::Record
            | CompositeTypeForm::Tuple
            | CompositeTypeForm::Option
            | CompositeTypeForm::Sequence
            | CompositeTypeForm::Set
            | CompositeTypeForm::Bag
            | CompositeTypeForm::OrderedSet,
        ) => true,
        K::CompositeType(CompositeTypeForm::Alias) => false,
        K::BoundedDomain(
            BoundedDomainForm::IntegerRange
            | BoundedDomainForm::CollectionBounds
            | BoundedDomainForm::RationalRange
            | BoundedDomainForm::DecimalRange
            | BoundedDomainForm::FloatRounding
            | BoundedDomainForm::TextBounds
            | BoundedDomainForm::FiniteTracePopulation,
        ) => false,
        _ => return Ok(None),
    };
    let members = if indexed || frame.kind == K::CompositeType(CompositeTypeForm::Alias) {
        Some(
            graph
                .term(node)
                .and_then(typed_aggregate)
                .ok_or_else(malformed)?,
        )
    } else {
        None
    };
    let many = matches!(
        frame.kind,
        K::CompositeType(CompositeTypeForm::Record | CompositeTypeForm::Tuple)
    );
    if many && members.is_some_and(|m| index >= m.len()) || !many && index != 0 {
        return Ok(None);
    }
    walk.visit()?;
    let edge_ordinal = indexed
        .then(|| child_ordinal(index, ordinal, &node.node_id))
        .transpose()?;
    let (target, name, optional_presence) = match frame.kind {
        K::CompositeType(CompositeTypeForm::Record) => {
            let member = members.and_then(|m| m.get(index)).ok_or_else(malformed)?;
            let CheckedTerm::Binding { name, value, .. } = member else {
                return Err(malformed());
            };
            let name = walk.text(name.as_ref())?;
            if let CheckedTerm::Aggregate { members, .. } = value.as_ref() {
                let [optional] = members.as_slice() else {
                    return Err(malformed());
                };
                let inner = typed_binding(optional, "optional").ok_or_else(malformed)?;
                let target = typed_reference(inner).ok_or_else(malformed)?;
                (target, Some(name), true)
            } else {
                (
                    typed_reference(value).ok_or_else(malformed)?,
                    Some(name),
                    false,
                )
            }
        }
        K::CompositeType(_) => {
            let members = members.ok_or_else(malformed)?;
            if !many && members.len() != 1 {
                return Err(malformed());
            }
            (
                typed_reference(members.get(index).ok_or_else(malformed)?).ok_or_else(malformed)?,
                None,
                false,
            )
        }
        K::BoundedDomain(_) => (&node.semantic_type, None, false),
        _ => return Err(malformed()),
    };
    frame.next = index
        .checked_add(1)
        .ok_or_else(|| Error::PositionOutOfRange {
            ordinal: Some(ordinal),
            type_node: Some(node.node_id.clone()),
        })?;
    let edge = CheckedCompositeChildEdge {
        target: walk.node(target)?,
        ordinal: edge_ordinal,
        name,
        optional_presence,
    };
    Ok(Some((edge, target)))
}

/// A type node awaiting entry, with the parent entry its path extends.
struct Pending<'a> {
    id: &'a CheckedNodeId,
    parent: Option<usize>,
    index: Option<u32>,
    suppression: Suppression,
    optional_presence: bool,
}

fn project_type<'a>(
    graph: &Graph<'a>,
    root: &CheckedNodeId,
    ty: &'a CheckedNodeId,
    ordinal: u64,
    walk: &mut Walk<'_>,
) -> Result<(
    Vec<CheckedCompositeShapeEntry>,
    Vec<CheckedCompositeDomainPosition>,
)> {
    let mut shape = Vec::new();
    let mut positions = Vec::new();
    let mut stack = walk.scratch::<TypeFrame<'a>>()?;
    let mut pending = Some(Pending {
        id: ty,
        parent: None,
        index: None,
        suppression: Suppression::None,
        optional_presence: false,
    });
    loop {
        if let Some(entering) = pending.take() {
            let id = entering.id;
            let node = graph
                .node(id, walk)?
                .ok_or_else(|| type_error(ordinal, Some(id.clone())))?;
            walk.visit()?;
            let kind = graph
                .kind(node)
                .ok_or_else(|| type_error(ordinal, Some(id.clone())))?;
            if entering.optional_presence
                && kind != CheckedNodeKind::CompositeType(CompositeTypeForm::Option)
            {
                return Err(type_error(ordinal, Some(id.clone())));
            }
            let shape_index = shape.len();
            let parent_path: &[u32] = match entering.parent {
                Some(parent) => {
                    let parent: &CheckedCompositeShapeEntry = shape
                        .get(parent)
                        .ok_or_else(|| type_error(ordinal, Some(id.clone())))?;
                    &parent.path
                }
                None => &[],
            };
            let path = walk.path(parent_path, entering.index)?;
            let entry = CheckedCompositeShapeEntry {
                type_node: walk.node(id)?,
                kind,
                path,
                edges: Vec::new(),
            };
            walk.push(&mut shape, entry)?;
            if let Some(reentered) = stack.iter().position(|frame| frame.node.node_id == *id) {
                let original = stack
                    .get(reentered)
                    .ok_or_else(|| type_error(ordinal, Some(id.clone())))?;
                if anchor(kind) {
                    depth_position(
                        &mut positions,
                        root,
                        id,
                        &shape[original.shape].path,
                        &shape[shape_index].path,
                        ordinal,
                        walk,
                    )?;
                    continue;
                }
                if !stack.iter().skip(reentered).any(|frame| anchor(frame.kind)) {
                    return Err(type_error(ordinal, Some(id.clone())));
                }
            }
            let mut frame = TypeFrame {
                node,
                kind,
                suppression: entering.suppression,
                next: 0,
                shape: shape_index,
            };
            let (authored, suppression) = descriptor(graph, &frame, ordinal, walk)?;
            frame.suppression = suppression;
            if let Some(authored) = authored {
                position(
                    &mut positions,
                    root,
                    id,
                    &shape[shape_index].path,
                    authored,
                    walk,
                )?;
            }
            stack.push(frame).map_err(stopped)?;
        }
        let top = stack.len().checked_sub(1);
        let Some(frame) = top.and_then(|top| stack.get_mut(top)) else {
            break;
        };
        match next_edge(graph, frame, ordinal, walk)? {
            Some((edge, target)) => {
                let index = edge.ordinal;
                let suppression = if index.is_some() {
                    Suppression::None
                } else {
                    frame.suppression
                };
                let optional_presence = edge.optional_presence;
                let entry = shape
                    .get_mut(frame.shape)
                    .ok_or_else(|| type_error(ordinal, Some(frame.node.node_id.clone())))?;
                walk.push(&mut entry.edges, edge)?;
                pending = Some(Pending {
                    id: target,
                    parent: Some(frame.shape),
                    index,
                    suppression,
                    optional_presence,
                });
            }
            None => {
                stack.pop();
            }
        }
    }
    Ok((shape, positions))
}

/// Compare already validated canonical signed decimal strings without narrowing.
#[ix_trace_rs::string_edge]
fn decimal_order(left: &str, right: &str) -> std::cmp::Ordering {
    let (left_negative, left_digits) = left.strip_prefix('-').map_or((false, left), |s| (true, s));
    let (right_negative, right_digits) = right
        .strip_prefix('-')
        .map_or((false, right), |s| (true, s));
    super::temporal::compare_integer_parts(left_negative, left_digits, right_negative, right_digits)
}

/// The one closed-value conversion exception. No value is evaluated or copied.
#[ix_trace_rs::string_edge]
fn closed_narrow(
    graph: &Graph<'_>,
    node: &CheckedSemanticNodeV2,
    ordinal: u64,
    walk: &mut Walk<'_>,
) -> Result<bool> {
    let Some(CheckedTerm::Application {
        operator,
        operation,
        result_type,
        arguments,
        ..
    }) = graph.term(node)
    else {
        return Ok(false);
    };
    if operation.identity() != Some("filament.op.numeric.narrow") {
        return Ok(false);
    }
    walk.visit()?;
    let malformed = || type_error(ordinal, Some(node.semantic_type.clone()));
    let record = operation.record();
    if graph.kind(node)
        != Some(CheckedNodeKind::Expression(
            super::ExpressionForm::Conversion,
        ))
        || *operator != super::ApplicationOperator::Convert
        || record.malformed.is_some()
        || !record.laws.is_empty()
        || !record.leaves.is_empty()
        || record.mode.is_some()
        || operation.member_kind() != Some(super::OperationMemberKind::TypeArgument)
        || operation.member_key("declaration") != Some(result_type)
        || result_type != &node.semantic_type
        || arguments.len() != 1
    {
        return Err(malformed());
    }
    let range = graph.node(result_type, walk)?.ok_or_else(malformed)?;
    walk.visit()?;
    if graph.kind(range)
        != Some(CheckedNodeKind::BoundedDomain(
            BoundedDomainForm::IntegerRange,
        ))
    {
        return Err(malformed());
    }
    let range_error = || type_error(ordinal, Some(range.node_id.clone()));
    let integer = graph
        .node(&range.semantic_type, walk)?
        .ok_or_else(range_error)?;
    walk.visit()?;
    if graph.kind(integer) != Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Integer)) {
        return Err(range_error());
    }
    let Some(CheckedTerm::Aggregate { members, .. }) = graph.term(range) else {
        return Err(range_error());
    };
    if members.len() != 2 {
        return Err(range_error());
    }
    let mut endpoints = [""; 2];
    for ((term, expected), endpoint) in members.iter().zip(["min", "max"]).zip(&mut endpoints) {
        walk.visit()?;
        let CheckedTerm::Binding { name, value, .. } = term else {
            return Err(range_error());
        };
        walk.visit()?;
        let CheckedTerm::Literal {
            type_id,
            value_kind,
            value,
        } = value.as_ref()
        else {
            return Err(range_error());
        };
        let Some(text) = value.as_str() else {
            return Err(range_error());
        };
        walk.examine(text)?;
        if name.as_ref() != expected
            || *value_kind != LiteralKind::Integer
            || type_id != &integer.node_id
            || !is_integer_bound(text)
        {
            return Err(range_error());
        }
        *endpoint = text;
    }
    if decimal_order(endpoints[0], endpoints[1]).is_gt() {
        return Err(range_error());
    }
    walk.visit()?;
    let CheckedTerm::Reference { target } = &arguments[0] else {
        return Err(malformed());
    };
    let literal = graph.node(target, walk)?.ok_or_else(malformed)?;
    walk.visit()?;
    let nonliteral = || {
        unsupported(
            ordinal,
            Some(literal.semantic_type.clone()),
            CheckedUnsupportedCompositeOperand::NonliteralGraphValue,
        )
    };
    if graph.kind(literal) != Some(CheckedNodeKind::Value(ValueForm::Literal)) {
        return Err(nonliteral());
    }
    let Some(CheckedTerm::Literal {
        type_id,
        value_kind,
        value,
    }) = graph.term(literal)
    else {
        return Err(type_error(ordinal, Some(literal.semantic_type.clone())));
    };
    let literal_error = || type_error(ordinal, Some(type_id.clone()));
    let Some(text) = value.as_str() else {
        return Err(literal_error());
    };
    walk.examine(text)?;
    if *value_kind != LiteralKind::Integer
        || type_id != &integer.node_id
        || literal.semantic_type != integer.node_id
        || !is_integer_bound(text)
    {
        return Err(literal_error());
    }
    if decimal_order(text, endpoints[0]).is_lt() || decimal_order(text, endpoints[1]).is_gt() {
        return Err(range_error());
    }
    Ok(true)
}

fn closed_literal<'a>(
    graph: &Graph<'a>,
    root: &'a CheckedSemanticNodeV2,
    ordinal: u64,
    walk: &mut Walk<'_>,
) -> Result<()> {
    if !matches!(
        graph.kind(root),
        Some(CheckedNodeKind::Value(
            ValueForm::RecordValue
                | ValueForm::TupleValue
                | ValueForm::CollectionValue
                | ValueForm::MapValue
                | ValueForm::OptionValue
                | ValueForm::UnionValue
        ))
    ) {
        return Err(unsupported(
            ordinal,
            Some(root.semantic_type.clone()),
            CheckedUnsupportedCompositeOperand::NonliteralGraphValue,
        ));
    }
    enum Step<'a> {
        Node(&'a CheckedNodeId),
        Term(&'a CheckedTerm, &'a CheckedSemanticNodeV2),
        Members(std::slice::Iter<'a, CheckedTerm>, &'a CheckedSemanticNodeV2),
        Leave,
    }
    let mut stack = walk.scratch::<Step<'a>>()?;
    stack.push(Step::Node(&root.node_id)).map_err(stopped)?;
    let mut ancestors = walk.scratch::<&'a CheckedNodeId>()?;
    while let Some(step) = stack.pop() {
        match step {
            Step::Node(id) => {
                let node = graph.node(id, walk)?.ok_or_else(|| Error::MissingChild {
                    ordinal,
                    child: id.clone(),
                })?;
                walk.visit()?;
                let nonliteral = || {
                    unsupported(
                        ordinal,
                        Some(node.semantic_type.clone()),
                        CheckedUnsupportedCompositeOperand::NonliteralGraphValue,
                    )
                };
                if ancestors.contains(&&node.node_id) {
                    return Err(nonliteral());
                }
                if closed_narrow(graph, node, ordinal, walk)? {
                    continue;
                }
                match graph.kind(node) {
                    Some(CheckedNodeKind::Value(ValueForm::UnionValue)) => {
                        let ty = graph
                            .node(&node.semantic_type, walk)?
                            .ok_or_else(|| type_error(ordinal, Some(node.semantic_type.clone())))?;
                        if graph.kind(ty)
                            != Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Union))
                        {
                            return Err(type_error(ordinal, Some(node.semantic_type.clone())));
                        }
                        return Err(Error::UnsupportedDomain {
                            ordinal,
                            type_node: node.semantic_type.clone(),
                        });
                    }
                    Some(CheckedNodeKind::Value(
                        ValueForm::Literal
                        | ValueForm::EnumValue
                        | ValueForm::RecordValue
                        | ValueForm::TupleValue
                        | ValueForm::CollectionValue
                        | ValueForm::MapValue
                        | ValueForm::OptionValue,
                    )) => {}
                    _ => return Err(nonliteral()),
                }
                ancestors.push(&node.node_id).map_err(stopped)?;
                stack.push(Step::Leave).map_err(stopped)?;
                stack
                    .push(Step::Term(graph.term(node).ok_or_else(nonliteral)?, node))
                    .map_err(stopped)?;
            }
            Step::Term(term, owner) => {
                let nonliteral = || {
                    unsupported(
                        ordinal,
                        Some(owner.semantic_type.clone()),
                        CheckedUnsupportedCompositeOperand::NonliteralGraphValue,
                    )
                };
                match term {
                    CheckedTerm::Literal { .. } => {}
                    CheckedTerm::Reference { target } => {
                        walk.visit()?;
                        stack.push(Step::Node(target)).map_err(stopped)?;
                    }
                    CheckedTerm::Aggregate { members, .. } => {
                        stack
                            .push(Step::Members(members.iter(), owner))
                            .map_err(stopped)?;
                    }
                    CheckedTerm::Binding { value, .. } => {
                        walk.visit()?;
                        stack.push(Step::Term(value, owner)).map_err(stopped)?;
                    }
                    _ => return Err(nonliteral()),
                }
            }
            Step::Members(mut members, owner) => {
                if let Some(member) = members.next() {
                    walk.visit()?;
                    stack.push(Step::Members(members, owner)).map_err(stopped)?;
                    stack.push(Step::Term(member, owner)).map_err(stopped)?;
                }
            }
            Step::Leave => {
                ancestors.pop();
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(in crate::checked_package::v2) mod tests {
    use super::super::{smallest_allowance, CheckedOccurrenceRole};
    use super::*;
    use crate::{
        CheckedPackageEvidence, CheckedPackageReadLimits, CheckedPackageRefusalCode,
        CheckedPackageV2, CheckedPackageV2ReadResult,
    };
    use ix_trace_rs::trace;
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::sync::OnceLock;

    /// The visit limit stopped the read: the selection's own visit or the
    /// equality read's.
    fn is_visit_stop(error: &super::super::SelectedFactsError) -> bool {
        match error.code {
            super::super::SelectedFactsErrorCode::ExhaustedWork => true,
            super::super::SelectedFactsErrorCode::Equality => {
                error.equality.as_ref().is_some_and(|equality| {
                    equality.code == super::super::AdmittedEqualityReadErrorCode::WorkLimit
                })
            }
            _ => false,
        }
    }

    /// The live storage bound stopped the equality read.
    fn is_workspace_stop(stop: &Option<filament_exact::Stop>) -> bool {
        matches!(
            stop,
            Some(filament_exact::Stop::Physical(
                filament_exact::PhysicalStop::WorkspaceLimit { .. }
            ))
        )
    }

    fn raw_id(digit: char) -> CheckedNodeId {
        CheckedNodeId {
            package: "placeholder".into(),
            path: vec![super::super::CheckedNodePathSegment::Name(
                digit.to_string().into(),
            )],
            ordinal: 0,
        }
    }

    fn fixture() -> &'static (Value, BTreeMap<char, CheckedNodeId>) {
        static FIXTURE: OnceLock<(Value, BTreeMap<char, CheckedNodeId>)> = OnceLock::new();
        FIXTURE.get_or_init(|| {
            let node = |digit, tag, form, ty, body| {
                json!({"node_id":raw_id(digit),"schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":tag,"semantic_form":form,"semantic_type":raw_id(ty),"dependencies":[],
                "occurrences":[{"role":if matches!(tag,"value"|"expression") {"expression"} else {"type"},"ordinal":0}],"body":body})
            };
            let parameter_body = |name| json!({"term":"aggregate","members":[
                {"term":"binding","name":"name","value":{"term":"literal","type":raw_id('3'),"value_kind":"text","value":name}},
                {"term":"binding","name":"level","value":{"term":"literal","type":raw_id('2'),"value_kind":"integer","value":"0"}}]});
            let empty = json!({"term":"aggregate","members":[]});
            let mut wire = json!({
            "contract_version":"filament.checked-package/v2",
            "name":"composite",
            "lock":{"sources":[],"edition":{"role":"edition","definition":{"authority":"test","identity":"edition"}},
                "profile_selections":[],"definition_selections":[],"required_features":[],"dependency_selections":[]},
            "semantic_graph":{"graph_version":"filament.checked-semantic-graph/v2","nodes":[
                node('1',"scalar_type","boolean",'1',empty.clone()),
                node('2',"scalar_type","integer",'2',empty.clone()),
                node('3',"scalar_type","text",'3',empty.clone()),
                node('4',"composite_type","record",'4',json!({"term":"aggregate","members":[
                    {"term":"binding","name":"ready","value":{"term":"reference","target":raw_id('1')}}]})),
                node('5',"value","parameter",'4',parameter_body("left")),
                node('6',"expression","binary",'1',json!({"term":"application","operator":"binary",
                    "operation":{"identity":"filament.op.structural.eq","laws":[],"mode":null,"member":null,"leaves":[]},
                    "result_type":raw_id('1'),"arguments":[{"term":"reference","target":raw_id('5')},{"term":"reference","target":raw_id('8')}]})),
                node('7',"composite_type","option",'7',json!({"term":"aggregate","members":[{"term":"reference","target":raw_id('1')}]})),
                node('8',"value","parameter",'4',parameter_body("right")),
                node('a',"scalar_type","compound_unit",'a',empty.clone()),
            ]},"source_map":[],"capability_report":[],
            "diagnostics":{"catalog":{"authority":"test","identity":"diagnostics"},"entries":[]}
        });
            // Author canonical node identities in dependency order. This is a
            // test producer; public assertions use independently named paths.
            let mut ids = BTreeMap::new();
            for (_, digit) in [(0,'1'),(1,'2'),(2,'3'),(3,'4'),(4,'5'),(6,'7'),(7,'8'),(8,'a'),(5,'6')] {
                let fresh = match digit {
                    '1' => CheckedNodeId { package:"composite".into(), path:vec![super::super::CheckedNodePathSegment::Name("scalar_type".into()),super::super::CheckedNodePathSegment::Name("boolean".into())],ordinal:0 },
                    '2' => CheckedNodeId { package:"composite".into(), path:vec![super::super::CheckedNodePathSegment::Name("scalar_type".into()),super::super::CheckedNodePathSegment::Name("integer".into())],ordinal:0 },
                    '3' => CheckedNodeId { package:"composite".into(), path:vec![super::super::CheckedNodePathSegment::Name("scalar_type".into()),super::super::CheckedNodePathSegment::Name("text".into())],ordinal:0 },
                    _ => CheckedNodeId { package:"composite".into(), path:vec![super::super::CheckedNodePathSegment::Name("fixture".into()),super::super::CheckedNodePathSegment::Name(digit.to_string().into())],ordinal:0 },
                };
                replace_id(&mut wire, &raw_id(digit), &fresh);
                ids.insert(digit,fresh);
            }
            let source = json!({"authority":"test","identity":"composite"});
            wire["lock"]["sources"] = json!([source]);
            wire["semantic_graph"]["nodes"][3]["dependencies"] = json!([ids[&'1']]);
            wire["semantic_graph"]["nodes"][6]["dependencies"] = json!([ids[&'1']]);
            let mut application_dependencies = vec![ids[&'5'].clone(),ids[&'8'].clone()];
            application_dependencies.sort();
            wire["semantic_graph"]["nodes"][5]["dependencies"] = json!(application_dependencies);
            let nodes = wire["semantic_graph"]["nodes"].as_array().expect("nodes");
            wire["source_map"] = json!(nodes.iter().enumerate().map(|(position,node)| json!({
                "node_id":node["node_id"],"role":node["occurrences"][0]["role"],"ordinal":0,
                "regions":[{"source":source,"start":position,"end":position+1}]})).collect::<Vec<_>>());
            (wire,ids)
        })
    }

    fn replace_id(value: &mut Value, old: &CheckedNodeId, new: &CheckedNodeId) {
        if *value == json!(old) {
            *value = json!(new);
            return;
        }
        match value {
            Value::Array(members) => {
                for member in members {
                    replace_id(member, old, new);
                }
            }
            Value::Object(members) => {
                for member in members.values_mut() {
                    replace_id(member, old, new);
                }
            }
            _ => {}
        }
    }

    fn id(digit: char) -> CheckedNodeId {
        fixture()
            .1
            .get(&digit)
            .cloned()
            .unwrap_or_else(|| raw_id(digit))
    }

    /// Every corruption below starts from a genuinely reader-admitted package.
    pub(in crate::checked_package::v2) fn package() -> CheckedPackageV2 {
        match CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&fixture().0),
            CheckedPackageReadLimits::bounded(),
            &CheckedPackageEvidence::new(),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => *package,
            other => panic!("defensive fixture must admit before mutation: {other:?}"),
        }
    }

    // Defensive probes below mutate only after the original eq fixture admits.
    fn ne_package() -> CheckedPackageV2 {
        let mut package = package();
        application_operation(&mut package)["identity"] = json!("filament.op.structural.ne");
        package
    }

    fn expression_occurrence() -> CheckedOccurrence {
        CheckedOccurrence {
            role: CheckedOccurrenceRole::Expression,
            ordinal: 0,
        }
    }

    fn read_with(package: &CheckedPackageV2, work_limit: u64) -> Result<CheckedCompositeOperands> {
        package.composite_application_operands(
            &id('6'),
            &expression_occurrence(),
            work_limit,
            &crate::exact_fixture::bounds(),
            &crate::exact_fixture::storage(),
        )
    }

    fn read(package: &CheckedPackageV2) -> Result<CheckedCompositeOperands> {
        read_with(package, 100_000)
    }

    /// The least visit limit that does not refuse with `WorkLimit`, by bisection.
    fn least_limit(package: &CheckedPackageV2) -> u64 {
        let refused = |limit| matches!(read_with(package, limit), Err(Error::WorkLimit { .. }));
        let (mut low, mut high) = (0, 100_000);
        assert!(!refused(high), "a generous limit must not refuse");
        while low < high {
            let middle = low + (high - low) / 2;
            if refused(middle) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    fn boolean_equality_wire() -> Value {
        let (original, ids) = fixture();
        let mut wire = original.clone();
        wire["semantic_graph"]["nodes"][5]["body"]["operation"]["identity"] =
            json!("filament.op.boolean.eq");
        wire["semantic_graph"]["nodes"][5]["body"]["arguments"] = json!([
            {"term":"reference","target":ids[&'1']},
            {"term":"reference","target":ids[&'1']}
        ]);
        wire["semantic_graph"]["nodes"][5]["dependencies"] = json!([ids[&'1']]);
        wire["checked_term_data"] = json!({
            "equality_decisions":[{
                "application":ids[&'6'],
                "occurrence":{"role":"expression","ordinal":0},
                "term_path":[],"operator":"equal","schedule":"plan",
                "left":{"operand":0,"source_type":ids[&'1'],"conversion_target":null},
                "right":{"operand":1,"source_type":ids[&'1'],"conversion_target":null},
                "units":[],"enum_members":[]
            }],
            "protocol_locations":[],"dispatch_tables":[],"clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims":[]
        });
        wire
    }

    fn selected_model_dimension_equivalence_wire(
    ) -> (Value, CheckedNodeId, CheckedNodeId, Vec<(String, Value)>) {
        use super::super::CheckedNodePathSegment as Segment;

        let models = [
            (
                "acme/rpc",
                "ix://acme/rpc/dimension/Time",
                "ix://acme/rpc/unit/s",
                "s",
                "1",
            ),
            (
                "acme/flow",
                "ix://acme/flow/dimension/Time",
                "ix://acme/flow/unit/ms",
                "ms",
                "1",
            ),
            (
                "acme/clock",
                "ix://acme/clock/dimension/Time",
                "ix://acme/clock/unit/ms",
                "ms",
                "1",
            ),
        ];
        let model_node_id = |package: &str, form: &str, identity: &str| CheckedNodeId {
            package: package.into(),
            path: vec![
                Segment::Name("scalar_type".into()),
                Segment::Name(form.into()),
                Segment::Name(identity.into()),
            ],
            ordinal: 0,
        };
        let model_root_id = |identity: &str| CheckedNodeId {
            package: identity.into(),
            path: vec![
                Segment::Name("model".into()),
                Segment::Name("model_root".into()),
                Segment::Name(identity.into()),
            ],
            ordinal: 0,
        };
        let mut wire = boolean_equality_wire();
        let source = wire["lock"]["sources"][0].clone();
        let mut nodes = Vec::new();
        let mut source_map = Vec::new();
        let mut documents = Vec::new();
        let mut dimensions = Vec::new();

        for (package, dimension_identity, unit_identity, unit_name, unit_scale) in models {
            let root_id = model_root_id(package);
            let dimension_id = model_node_id(package, "dimension", dimension_identity);
            let unit_id = model_node_id(package, "unit", unit_identity);
            let dimension_node = json!({
                "node_id":dimension_id,
                "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"scalar_type","semantic_form":"dimension",
                "semantic_type":dimension_id,"dependencies":[],
                "occurrences":[{"role":"generated","ordinal":0}],
                "owner":{"kind":"model","identity":package,"node":dimension_identity},
                "body":{"term":"aggregate","members":[]}
            });
            let unit_node = json!({
                "node_id":unit_id,
                "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"scalar_type","semantic_form":"unit",
                "semantic_type":dimension_id,"dependencies":[dimension_id],
                "occurrences":[{"role":"generated","ordinal":0}],
                "owner":{"kind":"model","identity":package,"node":unit_identity},
                "body":{"term":"aggregate","members":[]}
            });
            let root_node = json!({
                "node_id":root_id,"schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"model","semantic_form":"model_root","semantic_type":root_id,
                "dependencies":[],"occurrences":[{"role":"generated","ordinal":0}],
                "owner":{"kind":"model_root","identity":package},
                "body":{"term":"aggregate","members":[]}
            });
            for (node, role) in [
                (root_node, "generated"),
                (dimension_node, "generated"),
                (unit_node, "generated"),
            ] {
                let position = wire["semantic_graph"]["nodes"]
                    .as_array()
                    .expect("base graph nodes")
                    .len()
                    + nodes.len();
                source_map.push(json!({
                    "node_id":node["node_id"],"role":role,"ordinal":0,
                    "regions":[{"source":source,"start":position,"end":position+1}]
                }));
                nodes.push(node);
            }
            documents.push((
                package.to_owned(),
                json!({
                    "contractVersion":"2.0.0",
                    "package":{"identity":package,"version":"1.0.0"},
                    "constructs":[],"types":[],
                    "dimensions":[{"identity":dimension_identity,"name":"Time","base":true,"terms":[]}],
                    "units":[{"identity":unit_identity,"name":unit_name,
                        "dimension":dimension_identity,"scale":unit_scale,"offset":"0"}]
                }),
            ));
            dimensions.push((package.to_owned(), dimension_id));
        }
        dimensions.sort_by(|left, right| left.1.cmp(&right.1));
        let dimension = |package: &str| {
            dimensions
                .iter()
                .find(|(identity, _)| identity == package)
                .expect("selected package dimension")
        };
        let mut make_equivalence = |left: &(String, CheckedNodeId),
                                    right: &(String, CheckedNodeId),
                                    ordinal: u64,
                                    scale: &str| {
            let pair = if left.1 < right.1 {
                [left, right]
            } else {
                [right, left]
            };
            let mut path = vec![
                Segment::Name("scalar_type".into()),
                Segment::Name("dimension_equivalence".into()),
            ];
            for (_, id) in pair {
                path.push(Segment::Name(id.package.clone()));
                path.extend(id.path.iter().cloned());
                path.push(Segment::Name(id.ordinal.to_string().into()));
            }
            let id = CheckedNodeId {
                package: "composite".into(),
                path,
                ordinal,
            };
            let operands = pair.map(|(package, node)| json!({"package":package,"node":node}));
            let position = wire["semantic_graph"]["nodes"]
                .as_array()
                .expect("base graph nodes")
                .len()
                + nodes.len();
            nodes.push(json!({
                "node_id":id,"schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"scalar_type","semantic_form":"dimension_equivalence",
                "semantic_type":id,"dependencies":[],
                "occurrences":[{"role":"anchor","ordinal":ordinal}],
                "owner":{"kind":"source","authority":"test","identity":"composite"},
                "body":{"term":"dimension_equivalence","dimension_node_ids":operands,
                    "root_scale":{"numerator":scale,"denominator":"1"}}
            }));
            source_map.push(json!({
                "node_id":id,"role":"anchor","ordinal":ordinal,
                "regions":[{"source":source,"start":position,"end":position+1}]
            }));
            id
        };
        let first_equivalence =
            make_equivalence(dimension("acme/rpc"), dimension("acme/flow"), 0, "1");
        let third_package_equivalence =
            make_equivalence(dimension("acme/rpc"), dimension("acme/clock"), 1, "1000");
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("base graph nodes")
            .extend(nodes);
        wire["source_map"]
            .as_array_mut()
            .expect("base source map")
            .extend(source_map);
        (
            wire,
            first_equivalence,
            third_package_equivalence,
            documents,
        )
    }

    /// Dimension operands resolve through selected domain-package evidence
    /// without adding those packages to library dependency selections. A
    /// non-positive or omitted root scale refuses at wire validation, an
    /// unreduced one at graph admission.
    #[trace("TC-048", "FR-063-AC-7", "FR-063-AC-8")]
    #[test]
    fn dimension_equivalence_resolves_selected_model_package_operands() {
        use super::super::{CheckedDimensionOperand, CheckedTerm};

        let (wire, equivalence_id, third_package_equivalence, documents) =
            selected_model_dimension_equivalence_wire();
        let equivalence_position = wire["semantic_graph"]["nodes"]
            .as_array()
            .expect("semantic graph nodes")
            .iter()
            .position(|node| node["node_id"] == json!(equivalence_id))
            .expect("first equivalence node");
        let mut evidence = CheckedPackageEvidence::new();
        for (identity, document) in &documents {
            evidence
                .insert_domain_package_document(
                    identity.as_str(),
                    serde_json::to_vec(document).expect("domain package bytes"),
                )
                .expect("selected model evidence");
        }
        let result = CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        );
        let CheckedPackageV2ReadResult::Admitted(package) = result else {
            panic!("selected model dimensions must admit: {result:?}");
        };
        assert!(package.lock().dependency_selections.is_empty());
        let Some(CheckedTerm::NominalBody(body)) = package.term(&equivalence_id) else {
            panic!("the admitted dimension equivalence body");
        };
        let (operands, root_scale) = body
            .dimension_equivalence_details()
            .expect("the admitted dimension equivalence");
        let selected = operands
            .iter()
            .map(|operand| match operand {
                CheckedDimensionOperand::Package(reference) => {
                    (reference.package.as_ref(), reference.node.node_id())
                }
                CheckedDimensionOperand::Local(_) => panic!("model operands retain package form"),
            })
            .collect::<Vec<_>>();
        assert_eq!(selected.len(), 2);
        assert_eq!(selected[0].0, "acme/flow");
        assert_eq!(selected[1].0, "acme/rpc");
        assert!(
            selected[0].1 < selected[1].1,
            "operands use structural order"
        );
        assert_eq!(
            (&*root_scale.numerator, &*root_scale.denominator),
            ("1", "1")
        );
        let Some(CheckedTerm::NominalBody(third_body)) = package.term(&third_package_equivalence)
        else {
            panic!("the admitted third-package dimension equivalence body");
        };
        let (third_operands, third_scale) = third_body
            .dimension_equivalence_details()
            .expect("the admitted third-package dimension equivalence");
        let third_packages = third_operands
            .iter()
            .map(|operand| match operand {
                CheckedDimensionOperand::Package(reference) => reference.package.as_ref(),
                CheckedDimensionOperand::Local(_) => panic!("model operands retain package form"),
            })
            .collect::<Vec<_>>();
        assert_eq!(third_packages, ["acme/clock", "acme/rpc"]);
        assert_eq!(
            (&*third_scale.numerator, &*third_scale.denominator),
            ("1000", "1")
        );

        // A non-positive component is a wire-shape refusal; an unreduced
        // positive scale is refused by graph admission (FR-063-AC-7, AC-8).
        let equivalence_pointer = format!("/semantic_graph/nodes/{equivalence_position}");
        for (numerator, denominator, code) in [
            ("0", "1", CheckedPackageRefusalCode::MalformedWire),
            ("-1", "1", CheckedPackageRefusalCode::MalformedWire),
            ("1", "0", CheckedPackageRefusalCode::MalformedWire),
            ("1", "-1", CheckedPackageRefusalCode::MalformedWire),
            ("2000", "2", CheckedPackageRefusalCode::InvalidSemanticGraph),
        ] {
            let mut invalid = wire.clone();
            invalid["semantic_graph"]["nodes"][equivalence_position]["body"]["root_scale"] =
                json!({"numerator":numerator,"denominator":denominator});
            let refused = CheckedPackageV2::read(
                &crate::checked_package::v2::test_support::canonical(&invalid),
                CheckedPackageReadLimits::bounded(),
                &evidence,
            );
            let CheckedPackageV2ReadResult::Refused(refusal) = refused else {
                panic!("invalid dimension root scale must refuse: {numerator}/{denominator}");
            };
            assert_eq!(refusal.code, code, "{numerator}/{denominator}");
            assert_eq!(
                refusal.loci[0]
                    .path
                    .as_ref()
                    .map(ToString::to_string)
                    .as_deref(),
                Some(equivalence_pointer.as_str()),
                "{numerator}/{denominator}"
            );
        }

        let mut missing_scale = wire.clone();
        missing_scale["semantic_graph"]["nodes"][equivalence_position]["body"]
            .as_object_mut()
            .expect("equivalence body")
            .remove("root_scale");
        let refused = CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&missing_scale),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        );
        let refusal = match refused {
            CheckedPackageV2ReadResult::Refused(refusal) => refusal,
            other => panic!("missing root scale must refuse: {other:?}"),
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
        assert_eq!(
            refusal.loci[0]
                .path
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
            Some(equivalence_pointer.as_str())
        );

        for (package, node) in [
            ("acme/missing", selected[0].1),
            ("acme/flow", selected[1].1),
        ] {
            let mut invalid = wire.clone();
            invalid["semantic_graph"]["nodes"][equivalence_position]["body"]
                ["dimension_node_ids"][0] = json!({"package":package,"node":node});
            let refused = CheckedPackageV2::read(
                &crate::checked_package::v2::test_support::canonical(&invalid),
                CheckedPackageReadLimits::bounded(),
                &evidence,
            );
            assert!(matches!(
                refused,
                CheckedPackageV2ReadResult::Refused(refusal)
                    if refusal.code == CheckedPackageRefusalCode::MissingDeclaration
            ));
        }

        let mut no_selection = CheckedPackageEvidence::new();
        for (identity, document) in &documents[1..] {
            no_selection
                .insert_domain_package_document(
                    identity.as_str(),
                    serde_json::to_vec(document).expect("domain package bytes"),
                )
                .expect("selected model evidence");
        }
        let refused = CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &no_selection,
        );
        assert!(matches!(refused, CheckedPackageV2ReadResult::Refused(_)));

        // A third edge closes the triangle over a new pair, (clock, flow).
        // (clock, rpc) is 1000 and (flow, rpc) is 1, so the cycle product is
        // one only at 1000. Its node id sorts after both other edges.
        let third_position = wire["semantic_graph"]["nodes"]
            .as_array()
            .expect("semantic graph nodes")
            .iter()
            .position(|node| node["node_id"] == json!(third_package_equivalence))
            .expect("third-package equivalence node");
        let operand = |position: usize| {
            wire["semantic_graph"]["nodes"][position]["body"]["dimension_node_ids"][0].clone()
        };
        let closing_pair = [operand(third_position), operand(equivalence_position)];
        assert_eq!(closing_pair[0]["package"], "acme/clock");
        assert_eq!(closing_pair[1]["package"], "acme/flow");
        let read_closed_by = |numerator: &str| {
            let mut closed = wire.clone();
            let id = json!({"package":"composite",
                "path":["scalar_type","dimension_equivalence","closing"],"ordinal":0});
            let mut closing = closed["semantic_graph"]["nodes"][equivalence_position].clone();
            closing["node_id"] = id.clone();
            closing["semantic_type"] = id.clone();
            closing["occurrences"][0]["ordinal"] = json!(2);
            closing["body"]["dimension_node_ids"] = json!(closing_pair);
            closing["body"]["root_scale"] = json!({"numerator":numerator,"denominator":"1"});
            let nodes = closed["semantic_graph"]["nodes"]
                .as_array_mut()
                .expect("semantic graph nodes");
            let position = nodes.len();
            nodes.push(closing);
            let source = closed["lock"]["sources"][0].clone();
            closed["source_map"]
                .as_array_mut()
                .expect("source map")
                .push(json!({
                    "node_id":id,"role":"anchor","ordinal":2,
                    "regions":[{"source":source,"start":position,"end":position+1}]
                }));
            CheckedPackageV2::read(
                &crate::checked_package::v2::test_support::canonical(&closed),
                CheckedPackageReadLimits::bounded(),
                &evidence,
            )
        };
        let consistent = read_closed_by("1000");
        assert!(
            matches!(consistent, CheckedPackageV2ReadResult::Admitted(_)),
            "consistent dimension equivalence cycle must admit: {consistent:?}"
        );
        let inconsistent = read_closed_by("2");
        let refusal = match inconsistent {
            CheckedPackageV2ReadResult::Refused(refusal) => refusal,
            other => panic!("inconsistent dimension equivalence cycle must refuse: {other:?}"),
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph
        );
        assert_eq!(refusal.cause, None);
        assert_eq!(
            refusal.loci[0]
                .path
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
            Some("/semantic_graph/nodes/20")
        );
    }

    fn converted_integer_equality_wire() -> Value {
        let mut wire = boolean_equality_wire();
        let ids = &fixture().1;
        let converted = json!({"package":"composite","path":["fixture","converted"],"ordinal":0});
        for position in [4, 7] {
            wire["semantic_graph"]["nodes"][position]["semantic_type"] = json!(ids[&'2']);
        }
        wire["semantic_graph"]["nodes"][5]["body"]["operation"]["identity"] =
            json!("filament.op.integer.eq");
        wire["semantic_graph"]["nodes"][5]["body"]["arguments"][0] =
            json!({"term":"reference","target":converted});
        wire["semantic_graph"]["nodes"][5]["body"]["arguments"][1] =
            json!({"term":"reference","target":ids[&'8']});
        let converted_id: CheckedNodeId =
            serde_json::from_value(converted.clone()).expect("conversion id");
        let mut dependencies = vec![converted_id, ids[&'8'].clone()];
        dependencies.sort();
        wire["semantic_graph"]["nodes"][5]["dependencies"] = json!(dependencies);
        wire["checked_term_data"]["equality_decisions"][0]["left"]["source_type"] =
            json!(ids[&'2']);
        wire["checked_term_data"]["equality_decisions"][0]["left"]["conversion_target"] =
            json!(ids[&'2']);
        wire["checked_term_data"]["equality_decisions"][0]["right"]["source_type"] =
            json!(ids[&'2']);
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id":converted,"schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"expression","semantic_form":"unary","semantic_type":ids[&'2'],
                "dependencies":[ids[&'5'],ids[&'2']],
                "occurrences":[{"role":"expression","ordinal":0}],
                "body":{"term":"application","operator":"convert",
                    "operation":{"identity":"filament.op.numeric.convert","laws":[],"mode":null,
                        "member":{"kind":"type_argument","declaration":ids[&'2']},"leaves":[]},
                    "result_type":ids[&'2'],
                    "arguments":[{"term":"reference","target":ids[&'5']}]}
            }));
        let source = wire["lock"]["sources"][0].clone();
        wire["source_map"]
            .as_array_mut()
            .expect("source map")
            .push(json!({
                "node_id":converted,"role":"expression","ordinal":0,
                "regions":[{"source":source,"start":9,"end":10}]
            }));
        wire
    }

    fn converted_decimal_equality_wire() -> Value {
        let mut wire = converted_integer_equality_wire();
        let integer = json!(fixture().1[&'2']);
        let text = json!(fixture().1[&'3']);
        let decimal = json!({"package":"composite","path":["scalar_type","decimal"],"ordinal":0});
        let bounded =
            json!({"package":"composite","path":["bounded_domain","decimal_range"],"ordinal":0});
        let empty = json!({"term":"aggregate","members":[]});
        let bound = |name: &str, ty: &Value, kind: &str, value: &str| {
            json!({
                "term":"binding","name":name,
                "value":{"term":"literal","type":ty,"value_kind":kind,"value":value}
            })
        };
        let nodes = wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes");
        nodes.push(json!({
            "node_id":decimal,"schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"scalar_type","semantic_form":"decimal","semantic_type":decimal,
            "dependencies":[],"occurrences":[{"role":"type","ordinal":0}],"body":empty
        }));
        nodes.push(json!({
            "node_id":bounded,"schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"bounded_domain","semantic_form":"decimal_range","semantic_type":decimal,
            "dependencies":[],"occurrences":[{"role":"type","ordinal":0}],
            "body":{"term":"aggregate","members":[
                bound("coefficient_min",&integer,"integer","-100"),
                bound("coefficient_max",&integer,"integer","100"),
                bound("scale_min",&integer,"integer","0"),
                bound("scale_max",&integer,"integer","0"),
                bound("rounding",&text,"text","nearest-even")
            ]}
        }));
        nodes[7]["semantic_type"] = bounded.clone();
        nodes[9]["semantic_type"] = bounded.clone();
        nodes[9]["body"]["result_type"] = bounded.clone();
        nodes[9]["body"]["operation"]["member"]["declaration"] = bounded.clone();
        nodes[9]["dependencies"] = json!([bounded, fixture().1[&'5']]);
        nodes[5]["body"]["operation"]["identity"] = json!("filament.op.decimal.eq");
        wire["checked_term_data"]["equality_decisions"][0]["left"]["conversion_target"] =
            bounded.clone();
        wire["checked_term_data"]["equality_decisions"][0]["right"]["source_type"] =
            bounded.clone();
        let source = wire["lock"]["sources"][0].clone();
        for (position, id) in [(10, decimal), (11, bounded)] {
            wire["source_map"]
                .as_array_mut()
                .expect("source map")
                .push(json!({
                    "node_id":id,"role":"type","ordinal":0,
                    "regions":[{"source":source,"start":position,"end":position+1}]
                }));
        }
        wire
    }

    fn bounded_text_equality_wire() -> Value {
        use super::super::operation_catalog::operation_catalog;
        use super::super::LawRole;

        let mut wire = boolean_equality_wire();
        let ids = &fixture().1;
        let bounded =
            json!({"package":"composite","path":["bounded_domain","text_bounds"],"ordinal":0});
        let definition = serde_json::to_value(
            &operation_catalog()
                .law_role_definitions(LawRole::TextProfile)
                .expect("text profile law")[0],
        )
        .expect("law definition");
        wire["lock"]["definition_selections"] = json!([definition]);
        let literal = |ty: &CheckedNodeId, kind: &str, value: &str| {
            json!({
                "term":"literal","type":ty,"value_kind":kind,"value":value
            })
        };
        let binding =
            |name: &str, value: Value| json!({"term":"binding","name":name,"value":value});
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id":bounded,"schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"bounded_domain","semantic_form":"text_bounds","semantic_type":ids[&'3'],
                "dependencies":[],"occurrences":[{"role":"type","ordinal":0}],
                "body":{"term":"aggregate","members":[
                    binding("min",literal(&ids[&'2'],"integer","0")),
                    binding("max",literal(&ids[&'2'],"integer","8")),
                    binding("text_profile",literal(&ids[&'3'],"text","nfc"))
                ]}
            }));
        for position in [4, 7] {
            wire["semantic_graph"]["nodes"][position]["semantic_type"] = bounded.clone();
        }
        wire["semantic_graph"]["nodes"][5]["body"]["operation"] = json!({
            "identity":"filament.op.text.eq",
            "laws":[{"role":"text_profile","definition":definition}],
            "mode":{"kind":"text_profile","value":"nfc"},"member":null,"leaves":[]
        });
        wire["semantic_graph"]["nodes"][5]["body"]["arguments"] = json!([
            {"term":"reference","target":ids[&'5']},
            {"term":"reference","target":ids[&'8']}
        ]);
        wire["semantic_graph"]["nodes"][5]["dependencies"] = json!([ids[&'5'], ids[&'8']]);
        for side in ["left", "right"] {
            wire["checked_term_data"]["equality_decisions"][0][side]["source_type"] =
                bounded.clone();
        }
        wire["checked_term_data"]["equality_decisions"][0]["schedule"] = json!("text");
        let source = wire["lock"]["sources"][0].clone();
        wire["source_map"]
            .as_array_mut()
            .expect("source map")
            .push(json!({
                "node_id":bounded,"role":"type","ordinal":0,
                "regions":[{"source":source,"start":9,"end":10}]
            }));
        wire
    }

    fn float_equality_wire() -> (
        Value,
        CheckedNodeId,
        CheckedNodeId,
        CheckedNodeId,
        CheckedNodeId,
    ) {
        use super::super::operation_catalog::operation_catalog;
        use super::super::LawRole;

        let mut wire = boolean_equality_wire();
        let ids = &fixture().1;
        let float64 = json!({
            "package":"composite",
            "path":["scalar_type","float64"],
            "ordinal":0
        });
        let exact = json!({
            "package":"composite",
            "path":["bounded_domain","float_rounding","exact"],
            "ordinal":0
        });
        let float32 = json!({
            "package":"composite",
            "path":["scalar_type","float32"],
            "ordinal":0
        });
        let nearest = json!({
            "package":"composite",
            "path":["bounded_domain","float_rounding","nearest-even"],
            "ordinal":0
        });
        let definition = serde_json::to_value(
            &operation_catalog()
                .law_role_definitions(LawRole::IeeeProfile)
                .expect("IEEE profile law")[0],
        )
        .expect("law definition");
        wire["lock"]["definition_selections"] = json!([definition]);
        wire["semantic_graph"]["nodes"][4]["semantic_type"] = float64.clone();
        wire["semantic_graph"]["nodes"][7]["semantic_type"] = exact.clone();
        wire["semantic_graph"]["nodes"][5]["semantic_form"] = json!("call");
        wire["semantic_graph"]["nodes"][5]["body"]["operator"] = json!("call");
        wire["semantic_graph"]["nodes"][5]["body"]["operation"] = json!({
            "identity":"filament.op.ieee.numeric_equal",
            "laws":[{"role":"ieee_profile","definition":definition}],
            "mode":null,"member":null,"leaves":[]
        });
        wire["semantic_graph"]["nodes"][5]["body"]["arguments"] = json!([
            {"term":"reference","target":ids[&'5']},
            {"term":"reference","target":ids[&'8']}
        ]);
        let mut dependencies = vec![ids[&'5'].clone(), ids[&'8'].clone()];
        dependencies.sort();
        wire["semantic_graph"]["nodes"][5]["dependencies"] = json!(dependencies);
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .extend([
                json!({
                    "node_id":float64,
                    "schema_version":"filament.checked-semantic-graph/v2",
                    "node_tag":"scalar_type","semantic_form":"float64",
                    "semantic_type":float64,"dependencies":[],
                    "occurrences":[{"role":"generated","ordinal":0}],
                    "body":{"term":"aggregate","members":[]}
                }),
                json!({
                    "node_id":exact,
                    "schema_version":"filament.checked-semantic-graph/v2",
                    "node_tag":"bounded_domain","semantic_form":"float_rounding",
                    "semantic_type":float64,"dependencies":[float64],
                    "occurrences":[{"role":"generated","ordinal":0}],
                    "body":{"term":"aggregate","members":[{
                        "term":"binding","name":"rounding","value":{
                            "term":"literal","type":ids[&'3'],
                            "value_kind":"text","value":"exact"
                        }
                    }]}
                }),
                json!({
                    "node_id":float32,
                    "schema_version":"filament.checked-semantic-graph/v2",
                    "node_tag":"scalar_type","semantic_form":"float32",
                    "semantic_type":float32,"dependencies":[],
                    "occurrences":[{"role":"generated","ordinal":0}],
                    "body":{"term":"aggregate","members":[]}
                }),
                json!({
                    "node_id":nearest,
                    "schema_version":"filament.checked-semantic-graph/v2",
                    "node_tag":"bounded_domain","semantic_form":"float_rounding",
                    "semantic_type":float64,"dependencies":[float64],
                    "occurrences":[{"role":"generated","ordinal":0}],
                    "body":{"term":"aggregate","members":[{
                        "term":"binding","name":"rounding","value":{
                            "term":"literal","type":ids[&'3'],
                            "value_kind":"text","value":"nearest-even"
                        }
                    }]}
                }),
            ]);
        let source = wire["lock"]["sources"][0].clone();
        wire["source_map"]
            .as_array_mut()
            .expect("source map")
            .extend([
                json!({"node_id":float64,"role":"generated","ordinal":0,
                    "regions":[{"source":source,"start":9,"end":10}]}),
                json!({"node_id":exact,"role":"generated","ordinal":0,
                    "regions":[{"source":source,"start":10,"end":11}]}),
                json!({"node_id":float32,"role":"generated","ordinal":0,
                    "regions":[{"source":source,"start":11,"end":12}]}),
                json!({"node_id":nearest,"role":"generated","ordinal":0,
                    "regions":[{"source":source,"start":12,"end":13}]}),
            ]);
        wire["checked_term_data"]["equality_decisions"][0] = json!({
            "application":ids[&'6'],
            "occurrence":{"role":"expression","ordinal":0},
            "term_path":[],"operator":"equal","schedule":"float",
            "left":{"operand":0,"source_type":float64,"conversion_target":null},
            "right":{"operand":1,"source_type":exact,"conversion_target":null},
            "units":[],"enum_members":[]
        });
        (
            wire,
            serde_json::from_value(float64).expect("scalar float type id"),
            serde_json::from_value(exact).expect("rounded float type id"),
            serde_json::from_value(float32).expect("scalar binary32 type id"),
            serde_json::from_value(nearest).expect("nearest-even type id"),
        )
    }

    /// Trace: FR-353-AC-2.
    #[trace("TC-048", "FR-353-AC-2", "FR-353-AC-4")]
    #[test]
    fn float_equality_reads_distinct_source_refs_as_one_typed_witness() {
        use filament_exact::PathSegment;
        use filament_semantic_value::declaration::EqualitySchedule;

        let (wire, scalar, rounded, _, _) = float_equality_wire();
        let package = match CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &CheckedPackageEvidence::new(),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => *package,
            other => panic!("mixed-reference exact Float equality must admit: {other:?}"),
        };
        let application = id('6');
        let occurrence = CheckedOccurrence {
            role: CheckedOccurrenceRole::Expression,
            ordinal: 0,
        };
        let original = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("float-equality".into())],
            0,
        )
        .expect("producer key");
        let application_row = super::super::SelectedEqualityApplicationRow::new(
            application.clone(),
            occurrence.clone(),
            serde_json::from_value(wire["source_map"][5].clone()).expect("source row"),
            original.clone(),
            crate::exact_fixture::location(
                original.clone(),
                crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
            ),
        );
        let retained = package
            .checked_term_data()
            .expect("retained equality sidecar")
            .equality_decisions
            .first()
            .expect("one equality decision");
        assert_eq!(retained.left.source_type, scalar);
        assert_eq!(retained.right.source_type, rounded);
        let mut ample = super::super::NativeJoinBudget::new(u64::MAX, u64::MAX);
        let admitted = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&application_row),
                &[],
                &[],
                &mut ample,
            )
            .expect("float witness is reconstructed from each retained source type");
        assert_eq!(admitted.schedule(), EqualitySchedule::Float);
        let expected_type = filament_exact::ValueType::Float(filament_exact::FloatType::exact(
            filament_exact::IeeeWidth::Binary64,
        ));
        assert_eq!(admitted.left().source(), &expected_type);
        assert_eq!(admitted.right().source(), &expected_type);
        let measured = ample.visits();
        assert!(measured > 0);
        let mut exact_budget = super::super::NativeJoinBudget::new(measured, u64::MAX);
        assert_eq!(
            package.admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&application_row),
                &[],
                &[],
                &mut exact_budget,
            ),
            Ok(admitted)
        );
        assert_eq!(exact_budget.visits(), measured);
        let mut one_less = super::super::NativeJoinBudget::new(measured - 1, u64::MAX);
        let refused = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&application_row),
                &[],
                &[],
                &mut one_less,
            )
            .expect_err("one less than the charged float witness read refuses");
        assert_eq!(
            refused.code,
            super::super::AdmittedEqualityReadErrorCode::WorkLimit
        );
        assert!(refused.attempted_work > 0);
        assert_eq!(refused.consumed_work, measured - 1);
    }

    /// Trace: FR-353-AC-2.
    #[trace("TC-048", "FR-353-AC-2")]
    #[test]
    fn float_equality_refuses_width_and_rounding_mismatches() {
        use crate::{CheckedPackageV2, CheckedPackageV2ReadResult};
        use filament_exact::{FloatType, IeeeWidth, PathSegment, RoundingMode, ValueType};

        let (wire, scalar, rounded, _, _) = float_equality_wire();
        let package = match CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &CheckedPackageEvidence::new(),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => *package,
            other => panic!("the exact mixed-reference package must admit: {other:?}"),
        };
        let application = id('6');
        let occurrence = CheckedOccurrence {
            role: CheckedOccurrenceRole::Expression,
            ordinal: 0,
        };
        let original = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("float-equality-mismatch".into())],
            0,
        )
        .expect("producer key");
        let application_row = super::super::SelectedEqualityApplicationRow::new(
            application.clone(),
            occurrence.clone(),
            serde_json::from_value(wire["source_map"][5].clone()).expect("source row"),
            original.clone(),
            crate::exact_fixture::location(
                original.clone(),
                crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
            ),
        );
        let retained = package
            .checked_term_data()
            .expect("retained equality sidecar")
            .equality_decisions
            .first()
            .expect("one equality decision");
        assert_eq!(retained.left.source_type, scalar);
        assert_eq!(retained.right.source_type, rounded);
        for (name, right_type) in [
            ("width", FloatType::exact(IeeeWidth::Binary32)),
            (
                "rounding",
                FloatType::new(IeeeWidth::Binary64, RoundingMode::NearestEven),
            ),
        ] {
            let facts = [
                (0, scalar.clone(), FloatType::exact(IeeeWidth::Binary64)),
                (1, rounded.clone(), right_type),
            ]
            .into_iter()
            .map(
                |(position, structural_node, float_type)| super::super::SelectedEqualityFactRow {
                    application: original.clone(),
                    checked_application: application.clone(),
                    occurrence: occurrence.clone(),
                    source_map_entry: application_row.source_map_entry.clone(),
                    structural_key: crate::exact_fixture::node_key(
                        "composite",
                        vec![PathSegment::Text(format!("float-source-{position}"))],
                        0,
                    )
                    .expect("source type key"),
                    owner: package
                        .node(&structural_node)
                        .expect("source type node")
                        .owner
                        .clone(),
                    structural_node,
                    value_type: Some(ValueType::Float(float_type).into()),
                    fact: super::super::EqualityFactWitness::OperandType {
                        position,
                        role: super::super::EqualityOperandTypeRole::Source,
                    },
                },
            )
            .collect::<Vec<_>>();
            let refused = package
                .admitted_equality(
                    &application,
                    &occurrence,
                    std::slice::from_ref(&application_row),
                    &facts,
                    &[],
                    &mut super::super::NativeJoinBudget::new(u64::MAX, u64::MAX),
                )
                .expect_err("a conflicting typed source row must refuse");
            assert_eq!(
                refused.code,
                super::super::AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                "{name}"
            );
            assert_eq!(
                refused.at.as_deref(),
                Some(&rounded),
                "{name} mismatch is located at the right retained source type"
            );
        }
    }

    /// Trace: FR-353-AC-7, FR-357-AC-6.
    #[test]
    fn bounded_text_equality_names_missing_text_identity() {
        use filament_exact::PathSegment;

        let wire = bounded_text_equality_wire();
        let package = match CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &CheckedPackageEvidence::new(),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("bounded Text equality must admit: {other:?}"),
        };
        let application = id('6');
        let occurrence = super::super::CheckedOccurrence {
            role: CheckedOccurrenceRole::Expression,
            ordinal: 0,
        };
        let original = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("text-equality".into())],
            0,
        )
        .expect("original key");
        let row = super::super::SelectedEqualityApplicationRow::new(
            application.clone(),
            occurrence.clone(),
            serde_json::from_value(wire["source_map"][5].clone()).expect("source row"),
            original.clone(),
            crate::exact_fixture::location(
                original,
                crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
            ),
        );
        let missing = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&row),
                &[],
                &[],
                &mut super::super::NativeJoinBudget::new(1000, u64::MAX),
            )
            .expect_err("Text identity row remains required");
        assert_eq!(
            missing.code,
            super::super::AdmittedEqualityReadErrorCode::UnavailableEqualityWitness
        );
        assert_eq!(
            missing.witness,
            Some(super::super::EqualityWitnessKind::TextType)
        );
        assert_eq!(
            missing.at.as_deref().expect("leased diagnostic").clone(),
            serde_json::from_value(
                wire["checked_term_data"]["equality_decisions"][0]["left"]["source_type"].clone()
            )
            .expect("Text node")
        );
        let selected = super::super::SelectedFactEqualityId {
            application: application.clone(),
            occurrence: occurrence.clone(),
        };
        let selected_error = package
            .project_selected_facts(
                super::super::SelectedFactIds {
                    declarations: &[],
                    fields: &[],
                    equalities: std::slice::from_ref(&selected),
                },
                super::super::SelectedFactRows {
                    declarations: &[],
                    fields: &[],
                    source_units: &[],
                    equality_applications: &[row],
                    equality_facts: &[],
                },
                &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            )
            .expect_err("selected-fact read preserves the native Text witness refusal");
        assert_eq!(
            selected_error.code,
            super::super::SelectedFactsErrorCode::Equality
        );
        assert_eq!(selected_error.at.as_deref(), missing.at.as_deref());
        // The selected-fact read visits its own rows first, so only the
        // caller-relative visit count differs from the direct read.
        let mut nested = selected_error
            .equality
            .as_deref()
            .expect("equality refusal")
            .clone();
        assert!(nested.consumed_work > missing.consumed_work);
        nested.consumed_work = missing.consumed_work;
        assert_eq!(nested, missing);
    }

    /// Trace: FR-353-AC-1, FR-353-AC-7, FR-357-AC-5, FR-357-AC-6, FR-357-AC-7.
    /// Provenance: IR-1209 FSL per-fact Text type rows.
    #[test]
    fn bounded_text_equality_reads_joined_type_rows() {
        use filament_exact::{PathSegment, ValueType};
        use filament_semantic_value::declaration::EqualitySchedule;

        let wire = bounded_text_equality_wire();
        let package = match CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &CheckedPackageEvidence::new(),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("bounded Text package must admit: {other:?}"),
        };
        let application = id('6');
        let occurrence = CheckedOccurrence {
            role: CheckedOccurrenceRole::Expression,
            ordinal: 0,
        };
        let original = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("text-equality".into())],
            0,
        )
        .expect("producer key");
        let application_row = super::super::SelectedEqualityApplicationRow::new(
            application.clone(),
            occurrence.clone(),
            serde_json::from_value(wire["source_map"][5].clone()).expect("source row"),
            original.clone(),
            crate::exact_fixture::location(
                original.clone(),
                crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
            ),
        );
        let type_id: CheckedNodeId = serde_json::from_value(
            wire["checked_term_data"]["equality_decisions"][0]["left"]["source_type"].clone(),
        )
        .expect("Text type id");
        let type_key = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("bounded-text".into())],
            0,
        )
        .expect("producer type key");
        let mut facts = Vec::new();
        for position in 0..2 {
            for fact in [
                super::super::EqualityFactWitness::OperandType {
                    position,
                    role: super::super::EqualityOperandTypeRole::Source,
                },
                super::super::EqualityFactWitness::TextPlanType {
                    position,
                    role: super::super::EqualityOperandTypeRole::Source,
                },
            ] {
                facts.push(super::super::SelectedEqualityFactRow {
                    application: original.clone(),
                    checked_application: application.clone(),
                    occurrence: occurrence.clone(),
                    source_map_entry: application_row.source_map_entry.clone(),
                    structural_key: type_key.clone(),
                    structural_node: type_id.clone(),
                    owner: package.node(&type_id).expect("type node").owner.clone(),
                    value_type: Some(
                        ValueType::Text(
                            filament_exact::TextType::new(0, 8, filament_exact::TextProfile::Nfc)
                                .expect("Text bounds"),
                        )
                        .into(),
                    ),
                    fact,
                });
            }
        }
        let admitted = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&application_row),
                &facts,
                &[],
                &mut super::super::NativeJoinBudget::new(1000, u64::MAX),
            )
            .expect("joined bounded Text decision");
        assert_eq!(admitted.schedule(), EqualitySchedule::Text);
        assert!(matches!(admitted.left().source(), ValueType::Text(_)));
        assert_eq!(admitted.left().source(), admitted.right().source());

        let selected = super::super::SelectedFactEqualityId {
            application: application.clone(),
            occurrence: occurrence.clone(),
        };
        let selected_read_with =
            |fact_rows: &[super::super::SelectedEqualityFactRow],
             budget: &mut crate::NativeJoinBudget| {
                package.project_selected_facts(
                    super::super::SelectedFactIds {
                        declarations: &[],
                        fields: &[],
                        equalities: std::slice::from_ref(&selected),
                    },
                    super::super::SelectedFactRows {
                        declarations: &[],
                        fields: &[],
                        source_units: &[],
                        equality_applications: std::slice::from_ref(&application_row),
                        equality_facts: fact_rows,
                    },
                    budget,
                )
            };
        let selected_read = |fact_rows: &[super::super::SelectedEqualityFactRow]| {
            selected_read_with(
                fact_rows,
                &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            )
        };
        let mut measured = crate::NativeJoinBudget::new(u64::MAX, u64::MAX);
        let complete = selected_read_with(&facts, &mut measured).expect("selected Text facts join");
        assert_eq!(complete.equalities.len(), 1);
        assert_eq!(complete.equalities[0].decision, admitted);
        let needed = measured.visits();
        assert!(needed > 0);
        let mut one_less = crate::NativeJoinBudget::new(needed - 1, u64::MAX);
        let denied = selected_read_with(&facts, &mut one_less)
            .expect_err("one visit below the joined read refuses");
        assert!(is_visit_stop(&denied), "{denied:?}");
        assert!(denied.at.is_some());

        facts.push(facts[0].clone());
        let duplicate_selected =
            selected_read(&facts).expect_err("selected duplicate fact refuses");
        assert_eq!(
            duplicate_selected.code,
            super::super::SelectedFactsErrorCode::Equality
        );
        assert_eq!(
            duplicate_selected.equality.as_ref().unwrap().code,
            super::super::AdmittedEqualityReadErrorCode::DuplicateEqualityWitness
        );
        assert_eq!(duplicate_selected.at.as_deref(), Some(&type_id));
        let duplicate = package
            .admitted_equality(
                &application,
                &occurrence,
                &[application_row],
                &facts,
                &[],
                &mut super::super::NativeJoinBudget::new(1000, u64::MAX),
            )
            .expect_err("competing fact rows refuse");
        assert_eq!(
            duplicate.code,
            super::super::AdmittedEqualityReadErrorCode::DuplicateEqualityWitness
        );
        assert_eq!(
            duplicate.at.as_deref().expect("leased diagnostic").clone(),
            type_id
        );
    }

    /// Trace: FR-353-AC-1, FR-353-AC-7.
    /// Provenance: IR-1209 checker-held Plan type and exact declaration key.
    #[test]
    fn declaration_plan_equality_reads_typed_rows() {
        use filament_exact::{PathSegment, ValueType};
        use filament_semantic_value::declaration::EqualitySchedule;

        let mut wire = boolean_equality_wire();
        let ids = &fixture().1;
        wire["semantic_graph"]["nodes"][5]["body"]["operation"]["identity"] =
            json!("filament.op.structural.eq");
        wire["semantic_graph"]["nodes"][5]["body"]["arguments"] = json!([
            {"term":"reference","target":ids[&'5']},
            {"term":"reference","target":ids[&'8']}
        ]);
        let mut dependencies = vec![ids[&'5'].clone(), ids[&'8'].clone()];
        dependencies.sort();
        wire["semantic_graph"]["nodes"][5]["dependencies"] = json!(dependencies);
        for side in ["left", "right"] {
            wire["checked_term_data"]["equality_decisions"][0][side]["source_type"] =
                json!(ids[&'4']);
        }
        let package = match CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &CheckedPackageEvidence::new(),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("declaration Plan package must admit: {other:?}"),
        };
        let application = id('6');
        let occurrence = CheckedOccurrence {
            role: CheckedOccurrenceRole::Expression,
            ordinal: 0,
        };
        let original = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("plan-equality".into())],
            0,
        )
        .expect("application key");
        let declaration = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("record".into())],
            0,
        )
        .expect("declaration key");
        let application_row = super::super::SelectedEqualityApplicationRow::new(
            application.clone(),
            occurrence.clone(),
            serde_json::from_value(wire["source_map"][5].clone()).expect("source row"),
            original.clone(),
            crate::exact_fixture::location(
                original.clone(),
                crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
            ),
        );
        let mut facts = Vec::new();
        for position in 0..2 {
            for fact in [
                super::super::EqualityFactWitness::OperandType {
                    position,
                    role: super::super::EqualityOperandTypeRole::Source,
                },
                super::super::EqualityFactWitness::TextPlanType {
                    position,
                    role: super::super::EqualityOperandTypeRole::Source,
                },
            ] {
                facts.push(super::super::SelectedEqualityFactRow {
                    application: original.clone(),
                    checked_application: application.clone(),
                    occurrence: occurrence.clone(),
                    source_map_entry: application_row.source_map_entry.clone(),
                    structural_key: declaration.clone(),
                    structural_node: ids[&'4'].clone(),
                    owner: package
                        .node(&ids[&'4'])
                        .expect("declaration node")
                        .owner
                        .clone(),
                    value_type: Some(ValueType::Composite(declaration.clone()).into()),
                    fact,
                });
            }
        }
        let admitted = package
            .admitted_equality(
                &application,
                &occurrence,
                &[application_row],
                &facts,
                &[],
                &mut super::super::NativeJoinBudget::new(1000, u64::MAX),
            )
            .expect("typed declaration Plan decision");
        assert_eq!(admitted.schedule(), EqualitySchedule::Plan);
        assert_eq!(admitted.left().source(), &ValueType::Composite(declaration));
    }

    /// Trace: FR-353-AC-1, FR-353-AC-3, FR-353-AC-6.
    /// Provenance: IR-1209 compound quantity UnitId per-fact rows.
    #[test]
    fn compound_quantity_equality_reads_unit_rows() {
        use filament_exact::{PathSegment, UnitId, ValueType};
        use filament_semantic_value::declaration::EqualitySchedule;

        let mut wire = boolean_equality_wire();
        let ids = &fixture().1;
        let source_dimension =
            json!({"package":"composite","path":["fixture","source_dimension"],"ordinal":0});
        let source_root =
            json!({"package":"composite","path":["fixture","source_root"],"ordinal":0});
        let model_dimension_identity = "ix://composite/dimension/Area";
        let model_unit_identity = "ix://composite/unit/Area";
        let model_dimension = json!({"package":"composite","path":["scalar_type","dimension",model_dimension_identity],"ordinal":0});
        let model_root = json!({"package":"composite","path":["scalar_type","unit",model_unit_identity],"ordinal":0});
        let selected_model = json!({
            "contractVersion":"2.0.0",
            "package":{"identity":"composite","version":"1.0.0"},
            "constructs":[],"types":[],
            "dimensions":[{"identity":model_dimension_identity,"name":"Area","base":true,"terms":[]}],
            "units":[{"identity":model_unit_identity,"name":"Area","dimension":model_dimension_identity,
                "scale":"1","offset":"0"}]
        });
        let source = wire["lock"]["sources"][0].clone();
        let nodes = wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes");
        nodes.extend([
            json!({"node_id":{"package":"composite","path":["model","model_root","composite"],"ordinal":0},
                "schema_version":"filament.checked-semantic-graph/v2","node_tag":"model","semantic_form":"model_root",
                "semantic_type":{"package":"composite","path":["model","model_root","composite"],"ordinal":0},
                "dependencies":[],"occurrences":[{"role":"generated","ordinal":0}],
                "owner":{"kind":"model_root","identity":"composite"},"body":{"term":"aggregate","members":[]}}),
            json!({"node_id":source_dimension,"schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"scalar_type","semantic_form":"dimension","semantic_type":source_dimension,
                "dependencies":[],"occurrences":[{"role":"declaration","ordinal":0}],
                "owner":{"kind":"source","authority":"test","identity":"composite"},
                "declaration":{"qualified_name":["fixture","source_dimension"]},
                "body":{"term":"dimension","base":true,"terms":[]}}),
            json!({"node_id":model_dimension,"schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"scalar_type","semantic_form":"dimension","semantic_type":model_dimension,
                "dependencies":[],"occurrences":[{"role":"generated","ordinal":0}],
                "owner":{"kind":"model","identity":"composite","node":model_dimension_identity},
                "body":{"term":"aggregate","members":[]}}),
            json!({"node_id":source_root,"schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"scalar_type","semantic_form":"unit","semantic_type":source_dimension,
                "dependencies":[source_dimension],"occurrences":[{"role":"declaration","ordinal":0}],
                "owner":{"kind":"source","authority":"test","identity":"composite"},
                "declaration":{"qualified_name":["fixture","source_root"]},
                "body":{"term":"unit","dimension_node_id":source_dimension,"target_unit_node_id":null,
                    "scale":{"numerator":"1","denominator":"1"},"offset":{"numerator":"0","denominator":"1"}}}),
            json!({"node_id":model_root,"schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"scalar_type","semantic_form":"unit","semantic_type":model_dimension,
                "dependencies":[model_dimension],"occurrences":[{"role":"generated","ordinal":0}],
                "owner":{"kind":"model","identity":"composite","node":model_unit_identity},
                "body":{"term":"aggregate","members":[]}})
        ]);
        for (node, at, role) in [
            (&source_dimension, 10, "declaration"),
            (&source_root, 13, "declaration"),
        ] {
            wire["source_map"]
                .as_array_mut()
                .expect("source map")
                .push(json!({
                    "node_id":node,"role":role,"ordinal":0,
                    "regions":[{"source":source,"start":at,"end":at+1}]
                }));
        }
        wire["source_map"].as_array_mut().expect("source map").push(json!({
            "node_id":{"package":"composite","path":["model","model_root","composite"],"ordinal":0},
            "role":"generated","ordinal":0,
            "regions":[{"source":source,"start":9,"end":10}]
        }));
        for (node, at) in [(&model_dimension, 11), (&model_root, 14)] {
            wire["source_map"]
                .as_array_mut()
                .expect("source map")
                .push(json!({
                    "node_id":node,"role":"generated","ordinal":0,
                    "regions":[{"source":source,"start":at,"end":at+1}]
                }));
        }
        let mut roots: Vec<CheckedNodeId> = [source_root.clone(), model_root.clone()]
            .into_iter()
            .map(|value| serde_json::from_value(value).expect("root id"))
            .collect();
        roots.sort();
        wire["semantic_graph"]["nodes"][8]["dependencies"] = json!(roots);
        wire["semantic_graph"]["nodes"][8]["body"] = json!({"term":"aggregate","members":[
            {"term":"aggregate","members":[
                {"term":"binding","name":"unit","value":{"term":"reference","target":source_root}},
                {"term":"binding","name":"exponent","value":{"term":"literal","type":ids[&'2'],"value_kind":"integer","value":"2"}}]},
            {"term":"aggregate","members":[
                {"term":"binding","name":"unit","value":{"term":"reference","target":model_root}},
                {"term":"binding","name":"exponent","value":{"term":"literal","type":ids[&'2'],"value_kind":"integer","value":"-1"}}]}
        ]});
        wire["semantic_graph"]["nodes"][5]["body"]["operation"]["identity"] =
            json!("filament.op.quantity.eq");
        wire["semantic_graph"]["nodes"][5]["body"]["arguments"] = json!([
            {"term":"reference","target":ids[&'a']},
            {"term":"reference","target":ids[&'a']}
        ]);
        wire["semantic_graph"]["nodes"][5]["dependencies"] = json!([ids[&'a']]);
        wire["checked_term_data"]["equality_decisions"][0]["schedule"] = json!("quantity");
        for side in ["left", "right"] {
            wire["checked_term_data"]["equality_decisions"][0][side]["source_type"] =
                json!(ids[&'a']);
        }
        wire["checked_term_data"]["equality_decisions"][0]["units"] = json!([{
            "quantity_type":ids[&'a'], "unit":ids[&'a'],
            "form":{"kind":"compound","dimension_terms":[],"terms":[
                {"root_unit":source_root,"exponent":"2"},
                {"root_unit":model_root,"exponent":"-1"}]}
        }]);
        let mut evidence = CheckedPackageEvidence::new();
        evidence
            .insert_domain_package_document(
                "composite",
                serde_json::to_vec(&selected_model).expect("model bytes"),
            )
            .expect("selected model evidence");
        let package = match CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("compound quantity package must admit: {other:?}"),
        };
        let application = id('6');
        let occurrence = CheckedOccurrence {
            role: CheckedOccurrenceRole::Expression,
            ordinal: 0,
        };
        let original = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("quantity-equality".into())],
            0,
        )
        .expect("application key");
        let unit_key = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("dimensionless-unit".into())],
            0,
        )
        .expect("unit key");
        let application_row = super::super::SelectedEqualityApplicationRow::new(
            application.clone(),
            occurrence.clone(),
            serde_json::from_value(wire["source_map"][5].clone()).expect("source row"),
            original.clone(),
            crate::exact_fixture::location(
                original.clone(),
                crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
            ),
        );
        let source_key = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("a-source-root".into())],
            0,
        )
        .expect("source key");
        let model_key = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("b-model-root".into())],
            0,
        )
        .expect("model key");
        let unit_id = crate::exact_fixture::compound(vec![
            (source_key.clone(), crate::exact_fixture::integer("2")),
            (model_key.clone(), crate::exact_fixture::integer("-1")),
        ]);
        let mut facts = Vec::new();
        for position in 0..2 {
            for (fact, value_type) in [
                (
                    super::super::EqualityFactWitness::OperandType {
                        position,
                        role: super::super::EqualityOperandTypeRole::Source,
                    },
                    Some(ValueType::Quantity(unit_id.clone())),
                ),
                (
                    super::super::EqualityFactWitness::Unit {
                        unit_id: unit_id.clone(),
                        quantity_type: ids[&'a'].clone(),
                        operand_position: position,
                        role: super::super::EqualityUnitRole::Source,
                    },
                    None,
                ),
            ] {
                facts.push(super::super::SelectedEqualityFactRow {
                    application: original.clone(),
                    checked_application: application.clone(),
                    occurrence: occurrence.clone(),
                    source_map_entry: application_row.source_map_entry.clone(),
                    structural_key: unit_key.clone(),
                    structural_node: ids[&'a'].clone(),
                    owner: package.node(&ids[&'a']).expect("unit node").owner.clone(),
                    value_type: value_type.map(Into::into),
                    fact,
                });
            }
        }
        let source_row = super::super::SelectedSourceUnitRow::new(
            serde_json::from_value(source_root.clone()).expect("source root id"),
            "test",
            "composite",
            vec!["fixture".into(), "source_root".into()],
            UnitId::Declared(source_key.clone()),
        );
        let admitted = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&application_row),
                &facts,
                std::slice::from_ref(&source_row),
                &mut super::super::NativeJoinBudget::new(1000, u64::MAX),
            )
            .expect("joined compound quantity decision");
        assert_eq!(admitted.schedule(), EqualitySchedule::Quantity);
        assert_eq!(admitted.left().source(), &ValueType::Quantity(unit_id));
        assert_eq!(admitted.units().len(), 1);
        assert_eq!(
            admitted.units()[0]
                .id
                .compound_terms()
                .expect("compound roots")
                .len(),
            2
        );
        let missing_source = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&application_row),
                &facts,
                &[],
                &mut super::super::NativeJoinBudget::new(1000, u64::MAX),
            )
            .expect_err("source-owned root requires its selected source row");
        assert_eq!(
            missing_source.witness,
            Some(super::super::EqualityWitnessKind::SourceUnit)
        );
        assert_eq!(
            missing_source
                .at
                .as_deref()
                .expect("leased diagnostic")
                .clone(),
            serde_json::from_value(source_root.clone()).expect("source root id")
        );
        let mut reversed = facts.clone();
        for row in &mut reversed {
            if let super::super::EqualityFactWitness::Unit { unit_id, .. } = &mut row.fact {
                *unit_id = crate::exact_fixture::compound(vec![
                    (model_key.clone(), crate::exact_fixture::integer("-1")),
                    (source_key.clone(), crate::exact_fixture::integer("2")),
                ]);
            }
        }
        let wrong_order = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&application_row),
                &reversed,
                std::slice::from_ref(&source_row),
                &mut super::super::NativeJoinBudget::new(1000, u64::MAX),
            )
            .expect_err("wrong ordered root identities refuse");
        assert_eq!(
            wrong_order.code,
            super::super::AdmittedEqualityReadErrorCode::MismatchedEqualityWitness
        );
        assert_eq!(
            wrong_order
                .at
                .as_deref()
                .expect("leased diagnostic")
                .clone(),
            serde_json::from_value(source_root).expect("source root id")
        );
    }

    /// Trace: FR-353-AC-1, FR-353-AC-3, FR-353-AC-7, FR-353-AC-8.
    /// Provenance: IR-1209 declared unit and dimension identity rows.
    #[test]
    fn declared_quantity_equality_reads_dimension_rows() {
        use filament_exact::{PathSegment, UnitId, ValueType};
        use filament_semantic_value::declaration::EqualitySchedule;

        let mut wire = boolean_equality_wire();
        let ids = &fixture().1;
        let root_node = ids[&'a'].clone();
        let unit_node: CheckedNodeId = serde_json::from_value(json!({
            "package":"composite","path":["fixture","source"],"ordinal":0
        }))
        .expect("source unit id");
        let dimension_node: CheckedNodeId = serde_json::from_value(json!({
            "package":"composite","path":["fixture","dimension"],"ordinal":0
        }))
        .expect("dimension id");
        let base_node: CheckedNodeId = serde_json::from_value(json!({
            "package":"composite","path":["fixture","base"],"ordinal":0
        }))
        .expect("base dimension id");
        let source = wire["lock"]["sources"][0].clone();
        wire["semantic_graph"]["nodes"].as_array_mut().expect("nodes").insert(8, json!({
            "node_id":dimension_node,"schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"scalar_type","semantic_form":"dimension","semantic_type":dimension_node,
            "dependencies":[],"occurrences":[{"role":"declaration","ordinal":0}],
            "owner":{"kind":"source","authority":"test","identity":"composite"},
            "declaration":{"qualified_name":["fixture","dimension"]},
                "body":{"term":"dimension","base":true,"terms":[]}
        }));
        wire["source_map"]
            .as_array_mut()
            .expect("source map")
            .insert(
                8,
                json!({
                    "node_id":dimension_node,"role":"declaration","ordinal":0,
                    "regions":[{"source":source,"start":8,"end":9}]
                }),
            );
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .insert(
                8,
                json!({
                    "node_id":base_node,"schema_version":"filament.checked-semantic-graph/v2",
                    "node_tag":"scalar_type","semantic_form":"dimension","semantic_type":base_node,
                    "dependencies":[],"occurrences":[{"role":"declaration","ordinal":0}],
                    "owner":{"kind":"source","authority":"test","identity":"composite"},
                    "declaration":{"qualified_name":["fixture","base"]},
                    "body":{"term":"dimension","base":true,"terms":[]}
                }),
            );
        wire["source_map"]
            .as_array_mut()
            .expect("source map")
            .insert(
                8,
                json!({
                    "node_id":base_node,"role":"declaration","ordinal":0,
                    "regions":[{"source":source,"start":10,"end":11}]
                }),
            );
        wire["semantic_graph"]["nodes"][9]["dependencies"] = json!([base_node]);
        wire["semantic_graph"]["nodes"][9]["body"] = json!({
            "term":"dimension","base":false,"terms":[{"dimension_node_id":base_node,"exponent":"1"}]
        });
        wire["semantic_graph"]["nodes"][10]["semantic_form"] = json!("unit");
        wire["semantic_graph"]["nodes"][10]["semantic_type"] = json!(dimension_node);
        wire["semantic_graph"]["nodes"][10]["dependencies"] = json!([dimension_node]);
        wire["semantic_graph"]["nodes"][10]["occurrences"][0]["role"] = json!("declaration");
        wire["semantic_graph"]["nodes"][10]["owner"] = json!({
            "kind":"source","authority":"test","identity":"composite"
        });
        wire["semantic_graph"]["nodes"][10]["declaration"] = json!({
            "qualified_name":["fixture","a"]
        });
        wire["semantic_graph"]["nodes"][10]["body"] = json!({
            "term":"unit","dimension_node_id":dimension_node,
            "target_unit_node_id":null,
            "scale":{"numerator":"1","denominator":"1"},
            "offset":{"numerator":"0","denominator":"1"}
        });
        wire["source_map"][10]["role"] = json!("declaration");
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id":unit_node,"schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"scalar_type","semantic_form":"unit","semantic_type":dimension_node,
                "dependencies":[dimension_node,root_node],
                "occurrences":[{"role":"declaration","ordinal":0}],
                "owner":{"kind":"source","authority":"test","identity":"composite"},
                "declaration":{"qualified_name":["fixture","source"]},
                "body":{"term":"unit","dimension_node_id":dimension_node,
                    "target_unit_node_id":root_node,
                    "scale":{"numerator":"2","denominator":"1"},
                    "offset":{"numerator":"1","denominator":"1"}}
            }));
        let mut source_dependencies = vec![dimension_node.clone(), root_node.clone()];
        source_dependencies.sort();
        wire["semantic_graph"]["nodes"][11]["dependencies"] = json!(source_dependencies);
        wire["source_map"]
            .as_array_mut()
            .expect("source map")
            .push(json!({
                "node_id":unit_node,"role":"declaration","ordinal":0,
                "regions":[{"source":source,"start":11,"end":12}]
            }));
        wire["semantic_graph"]["nodes"][5]["body"]["operation"]["identity"] =
            json!("filament.op.quantity.eq");
        wire["semantic_graph"]["nodes"][5]["body"]["arguments"] = json!([
            {"term":"reference","target":unit_node},
            {"term":"reference","target":unit_node}
        ]);
        wire["semantic_graph"]["nodes"][5]["dependencies"] = json!([unit_node]);
        wire["checked_term_data"]["equality_decisions"][0]["schedule"] = json!("quantity");
        for side in ["left", "right"] {
            wire["checked_term_data"]["equality_decisions"][0][side]["source_type"] =
                json!(unit_node);
        }
        wire["checked_term_data"]["equality_decisions"][0]["units"] = json!([{
            "quantity_type":unit_node,"unit":unit_node,
            "form":{"kind":"declared","dimension_node":dimension_node,
                "dimension_terms":[{"dimension":base_node,"exponent":"1"}],
                "root_unit":root_node,
                "path":[{"target":root_node,
                    "scale":{"numerator":"2","denominator":"1"},
                    "offset":{"numerator":"1","denominator":"1"}}]}
        }]);
        let package = match CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &CheckedPackageEvidence::new(),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("declared quantity package must admit: {other:?}"),
        };
        let application = id('6');
        let occurrence = CheckedOccurrence {
            role: CheckedOccurrenceRole::Expression,
            ordinal: 0,
        };
        let original = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("declared-quantity-equality".into())],
            0,
        )
        .expect("app key");
        let unit_key =
            crate::exact_fixture::node_key("composite", vec![PathSegment::Text("unit".into())], 0)
                .expect("unit key");
        let root_key =
            crate::exact_fixture::node_key("composite", vec![PathSegment::Text("root".into())], 0)
                .expect("root unit key");
        let dimension_key = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("dimension".into())],
            0,
        )
        .expect("dimension key");
        let base_key =
            crate::exact_fixture::node_key("composite", vec![PathSegment::Text("base".into())], 0)
                .expect("base dimension key");
        let unit_id = UnitId::Declared(unit_key.clone());
        let application_row = super::super::SelectedEqualityApplicationRow::new(
            application.clone(),
            occurrence.clone(),
            serde_json::from_value(wire["source_map"][5].clone()).expect("source row"),
            original.clone(),
            crate::exact_fixture::location(
                original.clone(),
                crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
            ),
        );
        let mut facts = Vec::new();
        for position in 0..2 {
            for (fact, key, node, value_type) in [
                (
                    super::super::EqualityFactWitness::OperandType {
                        position,
                        role: super::super::EqualityOperandTypeRole::Source,
                    },
                    unit_key.clone(),
                    unit_node.clone(),
                    Some(ValueType::Quantity(unit_id.clone())),
                ),
                (
                    super::super::EqualityFactWitness::Unit {
                        unit_id: unit_id.clone(),
                        quantity_type: unit_node.clone(),
                        operand_position: position,
                        role: super::super::EqualityUnitRole::Source,
                    },
                    unit_key.clone(),
                    unit_node.clone(),
                    None,
                ),
                (
                    super::super::EqualityFactWitness::DimensionDeclaration {
                        unit_id: unit_id.clone(),
                        operand_position: position,
                        role: super::super::EqualityDimensionRole::UnitDimension,
                        ordinal: 0,
                    },
                    dimension_key.clone(),
                    dimension_node.clone(),
                    None,
                ),
                (
                    super::super::EqualityFactWitness::DimensionDeclaration {
                        unit_id: unit_id.clone(),
                        operand_position: position,
                        role: super::super::EqualityDimensionRole::ConversionDimension,
                        ordinal: 1,
                    },
                    dimension_key.clone(),
                    dimension_node.clone(),
                    None,
                ),
                (
                    super::super::EqualityFactWitness::DimensionDeclaration {
                        unit_id: unit_id.clone(),
                        operand_position: position,
                        role: super::super::EqualityDimensionRole::BaseDimension,
                        ordinal: 1,
                    },
                    base_key.clone(),
                    base_node.clone(),
                    None,
                ),
                (
                    super::super::EqualityFactWitness::DimensionTerm {
                        unit_id: unit_id.clone(),
                        operand_position: position,
                        ordinal: 0,
                        base: base_key.clone(),
                        base_node: base_node.clone(),
                        exponent: "1".into(),
                    },
                    dimension_key.clone(),
                    dimension_node.clone(),
                    None,
                ),
                (
                    super::super::EqualityFactWitness::ConversionEdge {
                        unit_id: unit_id.clone(),
                        operand_position: position,
                        ordinal: 0,
                        target: root_key.clone(),
                        target_node: root_node.clone(),
                        scale: super::super::CheckedRational {
                            numerator: "2".into(),
                            denominator: "1".into(),
                        },
                        offset: super::super::CheckedRational {
                            numerator: "1".into(),
                            denominator: "1".into(),
                        },
                    },
                    unit_key.clone(),
                    unit_node.clone(),
                    None,
                ),
            ] {
                facts.push(super::super::SelectedEqualityFactRow {
                    application: original.clone(),
                    checked_application: application.clone(),
                    occurrence: occurrence.clone(),
                    source_map_entry: application_row.source_map_entry.clone(),
                    structural_key: key,
                    structural_node: node.clone(),
                    owner: package.node(&node).expect("fact node").owner.clone(),
                    value_type: value_type.map(Into::into),
                    fact,
                });
            }
        }
        let source_row = super::super::SelectedSourceUnitRow::new(
            unit_node.clone(),
            "test",
            "composite",
            vec!["fixture".into(), "source".into()],
            unit_id.clone(),
        );
        let admitted = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&application_row),
                &facts,
                std::slice::from_ref(&source_row),
                &mut super::super::NativeJoinBudget::new(1000, u64::MAX),
            )
            .expect("joined declared quantity decision");
        assert_eq!(admitted.schedule(), EqualitySchedule::Quantity);
        assert_eq!(admitted.units()[0].id, unit_id);
        let filament_semantic_value::declaration::EqualityUnitForm::Declared { path, .. } =
            &admitted.units()[0].form
        else {
            panic!("declared unit form")
        };
        assert_eq!(path.len(), 1);
        assert_eq!(path[0].target, root_key);
        assert_eq!(
            path[0].scale.numerator(),
            &filament_exact::Integer::from(2_u64)
        );
        assert_eq!(path[0].scale.denominator(), &filament_exact::Integer::one());
        assert_eq!(path[0].offset.numerator(), &filament_exact::Integer::one());
        assert_eq!(
            path[0].offset.denominator(),
            &filament_exact::Integer::one()
        );
        let filament_semantic_value::quantity::QuantityUnit::Declared(resolved) = admitted
            .resolved_units()
            .get(unit_id.clone())
            .expect("FSV materialized the declared unit")
        else {
            panic!("FSV declared unit")
        };
        let canonical = resolved.canonical();
        assert_eq!(
            canonical.scale().numerator(),
            &filament_exact::Integer::from(2_u64)
        );
        assert_eq!(
            canonical.scale().denominator(),
            &filament_exact::Integer::one()
        );
        assert_eq!(
            canonical.offset().numerator(),
            &filament_exact::Integer::one()
        );
        assert_eq!(
            canonical.offset().denominator(),
            &filament_exact::Integer::one()
        );
        let mut low = 0;
        let mut high = 1000;
        while low + 1 < high {
            let mid = low + (high - low) / 2;
            match package.admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&application_row),
                &facts,
                std::slice::from_ref(&source_row),
                &mut super::super::NativeJoinBudget::new(mid, u64::MAX),
            ) {
                Ok(_) => high = mid,
                Err(error)
                    if error.code == super::super::AdmittedEqualityReadErrorCode::WorkLimit =>
                {
                    low = mid;
                }
                Err(error) => panic!("unexpected bounded read refusal: {error:?}"),
            }
        }
        assert!(high > 1);
        let one_less = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&application_row),
                &facts,
                std::slice::from_ref(&source_row),
                &mut super::super::NativeJoinBudget::new(high - 1, u64::MAX),
            )
            .expect_err("one less than the exact work threshold refuses");
        assert_eq!(
            one_less.code,
            super::super::AdmittedEqualityReadErrorCode::WorkLimit
        );
        assert!(one_less.attempted_work > 0);
        let mut changed = facts.clone();
        let edge = changed
            .iter_mut()
            .find(|row| {
                matches!(
                    row.fact,
                    super::super::EqualityFactWitness::ConversionEdge {
                        operand_position: 0,
                        ..
                    }
                )
            })
            .expect("source edge row");
        let super::super::EqualityFactWitness::ConversionEdge { target_node, .. } = &mut edge.fact
        else {
            panic!("source edge fact");
        };
        *target_node = dimension_node.clone();
        let mismatch = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&application_row),
                &changed,
                std::slice::from_ref(&source_row),
                &mut super::super::NativeJoinBudget::new(1000, u64::MAX),
            )
            .expect_err("changed conversion target refuses");
        assert_eq!(
            mismatch.code,
            super::super::AdmittedEqualityReadErrorCode::MismatchedEqualityWitness
        );
        assert_eq!(
            mismatch.at.as_deref().expect("leased diagnostic").clone(),
            unit_node
        );
        facts.retain(|row| {
            !matches!(
                row.fact,
                super::super::EqualityFactWitness::DimensionDeclaration { .. }
            )
        });
        let missing = package
            .admitted_equality(
                &application,
                &occurrence,
                &[application_row],
                &facts,
                &[source_row],
                &mut super::super::NativeJoinBudget::new(1000, u64::MAX),
            )
            .expect_err("missing dimension witness refuses");
        assert_eq!(
            missing.code,
            super::super::AdmittedEqualityReadErrorCode::UnavailableEqualityWitness
        );
        assert_eq!(
            missing.witness,
            Some(super::super::EqualityWitnessKind::DimensionDeclaration)
        );
        assert_eq!(
            missing.at.as_deref().expect("leased diagnostic").clone(),
            dimension_node
        );
    }

    /// Trace: FR-353-AC-1, FR-353-AC-3, FR-353-AC-7, FR-358-AC-7.
    /// Provenance: IR-1209 FSL enum per-member structural rows.
    #[test]
    fn enum_equality_reads_member_rows() {
        use filament_exact::{PathSegment, ValueType};
        use filament_semantic_value::declaration::EqualitySchedule;

        let mut wire = boolean_equality_wire();
        let ids = &fixture().1;
        let enum_id = ids[&'a'].clone();
        let member_id: CheckedNodeId = serde_json::from_value(json!({
            "package":"composite","path":["fixture","enum_member"],"ordinal":0
        }))
        .expect("enum member id");
        wire["semantic_graph"]["nodes"][8]["semantic_form"] = json!("enum");
        wire["semantic_graph"]["nodes"][8]["body"] = json!({
            "term":"enum","ordered":false,"members":["Ready"]
        });
        wire["semantic_graph"]["nodes"][8]["owner"] = json!({
            "kind":"source","authority":"test","identity":"composite"
        });
        wire["semantic_graph"]["nodes"][8]["declaration"] = json!({
            "qualified_name":["fixture","a"]
        });
        wire["semantic_graph"]["nodes"][8]["occurrences"][0]["role"] = json!("declaration");
        wire["source_map"][8]["role"] = json!("declaration");
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id":member_id,"schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"value","semantic_form":"enum_value","semantic_type":enum_id,
                "dependencies":[enum_id],"occurrences":[{"role":"expression","ordinal":0}],
                "body":{"term":"literal","type":enum_id,"value_kind":"enum","value":"Ready"}
            }));
        let source = wire["lock"]["sources"][0].clone();
        wire["source_map"]
            .as_array_mut()
            .expect("source map")
            .push(json!({
                "node_id":member_id,"role":"expression","ordinal":0,
                "regions":[{"source":source,"start":10,"end":11}]
            }));
        wire["semantic_graph"]["nodes"][5]["body"]["operation"]["identity"] =
            json!("filament.op.enum.eq");
        wire["semantic_graph"]["nodes"][5]["body"]["arguments"] = json!([
            {"term":"reference","target":member_id},
            {"term":"reference","target":member_id}
        ]);
        wire["semantic_graph"]["nodes"][5]["dependencies"] = json!([member_id]);
        wire["checked_term_data"]["equality_decisions"][0]["schedule"] = json!("enum");
        for side in ["left", "right"] {
            wire["checked_term_data"]["equality_decisions"][0][side]["source_type"] =
                json!(enum_id);
        }
        wire["checked_term_data"]["equality_decisions"][0]["enum_members"] = json!([{
            "enum_type":enum_id,"member":member_id,"case":"Ready","ordinal":0,"ordered":false
        }]);
        let package = match CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &CheckedPackageEvidence::new(),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("enum equality package must admit: {other:?}"),
        };
        let application = id('6');
        let occurrence = CheckedOccurrence {
            role: CheckedOccurrenceRole::Expression,
            ordinal: 0,
        };
        let original = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("enum-equality".into())],
            0,
        )
        .expect("application key");
        let enum_key = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("Choice".into())],
            0,
        )
        .expect("enum key");
        let member_key = crate::exact_fixture::node_key(
            "composite",
            vec![
                PathSegment::Text("Choice".into()),
                PathSegment::Text("Ready".into()),
            ],
            0,
        )
        .expect("member key");
        let shape = ValueType::Enum(crate::exact_fixture::enum_shape(
            false,
            [crate::exact_fixture::variant(enum_key.clone(), "Ready").expect("variant")],
        ));
        let application_row = super::super::SelectedEqualityApplicationRow::new(
            application.clone(),
            occurrence.clone(),
            serde_json::from_value(wire["source_map"][5].clone()).expect("source row"),
            original.clone(),
            crate::exact_fixture::location(
                original.clone(),
                crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
            ),
        );
        let mut facts = Vec::new();
        for position in 0..2 {
            facts.push(super::super::SelectedEqualityFactRow {
                application: original.clone(),
                checked_application: application.clone(),
                occurrence: occurrence.clone(),
                source_map_entry: application_row.source_map_entry.clone(),
                structural_key: enum_key.clone(),
                structural_node: enum_id.clone(),
                owner: package.node(&enum_id).expect("enum node").owner.clone(),
                value_type: Some(crate::exact_fixture::copy_value(&shape).into()),
                fact: super::super::EqualityFactWitness::OperandType {
                    position,
                    role: super::super::EqualityOperandTypeRole::Source,
                },
            });
        }
        facts.push(super::super::SelectedEqualityFactRow {
            application: original.clone(),
            checked_application: application.clone(),
            occurrence: occurrence.clone(),
            source_map_entry: application_row.source_map_entry.clone(),
            structural_key: member_key.clone(),
            structural_node: member_id.clone(),
            owner: package.node(&member_id).expect("member node").owner.clone(),
            value_type: Some(crate::exact_fixture::copy_value(&shape).into()),
            fact: super::super::EqualityFactWitness::EnumMember {
                source_declaration: enum_key.clone(),
                source_declaration_node: enum_id.clone(),
                declaration: enum_key.clone(),
                declaration_node: enum_id,
                member: member_key,
                member_node: member_id.clone(),
                case: "Ready".into(),
                ordinal: 0,
                ordered: false,
            },
        });
        let mut ample = super::super::NativeJoinBudget::new(u64::MAX, u64::MAX);
        let admitted = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&application_row),
                &facts,
                &[],
                &mut ample,
            )
            .expect("joined enum decision");
        assert_eq!(admitted.schedule(), EqualitySchedule::Enum);
        assert_eq!(admitted.left().source(), &shape);
        assert_eq!(admitted.enum_members().len(), 1);
        #[allow(clippy::result_large_err)]
        let read_with_storage = |storage: u64| {
            package.admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&application_row),
                &facts,
                &[],
                &mut super::super::NativeJoinBudget::new(u64::MAX, storage),
            )
        };
        let needed =
            smallest_allowance(|storage| read_with_storage(storage).as_ref() == Ok(&admitted));
        assert!(needed > 0, "the retained decision holds live storage");
        assert_eq!(read_with_storage(needed).as_ref(), Ok(&admitted));
        let refusal = read_with_storage(needed - 1)
            .expect_err("enum row material stops one storage byte below the smallest allowance");
        assert_eq!(
            refusal.code,
            super::super::AdmittedEqualityReadErrorCode::Stopped
        );
        assert!(is_workspace_stop(&refusal.stop));
        let super::super::EqualityFactWitness::EnumMember { case, .. } = &mut facts[2].fact else {
            panic!("enum member fact");
        };
        *case = "Changed".into();
        let mismatch = package
            .admitted_equality(
                &application,
                &occurrence,
                &[application_row],
                &facts,
                &[],
                &mut super::super::NativeJoinBudget::new(1000, u64::MAX),
            )
            .expect_err("changed member case refuses at member node");
        assert_eq!(
            mismatch.code,
            super::super::AdmittedEqualityReadErrorCode::MismatchedEqualityWitness
        );
        assert_eq!(
            mismatch.at.as_deref().expect("leased diagnostic").clone(),
            member_id
        );
    }

    /// Trace: FR-353-AC-2.
    #[test]
    fn converted_plan_equality_joins_original_source_and_selected_target() {
        let wire = converted_decimal_equality_wire();
        let admitted = CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &CheckedPackageEvidence::new(),
        );
        assert!(
            matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
            "converted equality must admit: {admitted:?}"
        );

        let mut wrong_target = wire;
        wrong_target["checked_term_data"]["equality_decisions"][0]["left"]["conversion_target"] =
            json!(fixture().1[&'1']);
        let refused = CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wrong_target),
            CheckedPackageReadLimits::bounded(),
            &CheckedPackageEvidence::new(),
        );
        let CheckedPackageV2ReadResult::Refused(refusal) = refused else {
            panic!("mismatched conversion target must refuse: {refused:?}");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
        assert_eq!(
            refusal.loci[0]
                .path
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
            Some("/checked_term_data/equality_decisions/0/left/conversion_target")
        );
    }

    /// Trace: FR-353-AC-7.
    #[test]
    fn non_text_bounded_decimal_retains_plan_witness_refusal() {
        use filament_exact::PathSegment;

        let wire = converted_decimal_equality_wire();
        let package = match CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &CheckedPackageEvidence::new(),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("converted Decimal package must admit: {other:?}"),
        };
        let application = id('6');
        let occurrence = CheckedOccurrence {
            role: CheckedOccurrenceRole::Expression,
            ordinal: 0,
        };
        let original = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("decimal-equality".into())],
            0,
        )
        .expect("original key");
        let row = super::super::SelectedEqualityApplicationRow::new(
            application.clone(),
            occurrence.clone(),
            serde_json::from_value(wire["source_map"][5].clone()).expect("source row"),
            original.clone(),
            crate::exact_fixture::location(
                original,
                crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
            ),
        );
        let missing = package
            .admitted_equality(
                &application,
                &occurrence,
                &[row],
                &[],
                &[],
                &mut super::super::NativeJoinBudget::new(1000, u64::MAX),
            )
            .expect_err("Decimal bounds need a Plan witness");
        assert_eq!(
            missing.code,
            super::super::AdmittedEqualityReadErrorCode::UnavailableEqualityWitness
        );
        assert_eq!(
            missing.witness,
            Some(super::super::EqualityWitnessKind::PlanType)
        );
        assert_eq!(
            missing.at.as_deref().expect("leased diagnostic").clone(),
            serde_json::from_value(
                wire["checked_term_data"]["equality_decisions"][0]["left"]["conversion_target"]
                    .clone()
            )
            .expect("Decimal bound node")
        );
    }

    /// Trace: FR-353-AC-2.
    #[test]
    fn unconverted_integer_equality_keeps_its_null_target() {
        let mut wire = converted_integer_equality_wire();
        let ids = &fixture().1;
        wire["semantic_graph"]["nodes"][5]["body"]["arguments"][0] =
            json!({"term":"reference","target":ids[&'5']});
        wire["semantic_graph"]["nodes"][5]["dependencies"] = json!([ids[&'5'], ids[&'8']]);
        wire["checked_term_data"]["equality_decisions"][0]["left"]["conversion_target"] =
            Value::Null;
        let admitted = CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &CheckedPackageEvidence::new(),
        );
        assert!(
            matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
            "unconverted integer equality must admit: {admitted:?}"
        );
    }

    /// Trace: FR-353-AC-2, FR-353-AC-3, FR-353-AC-4, FR-358-AC-7.
    /// Provenance: IR-1209 scoped application and primitive Plan path.
    #[test]
    fn admitted_equality_joins_application_and_bounds_read() {
        use filament_exact::{PathSegment, ValueType};
        use filament_semantic_value::declaration::{
            CheckedEquality, EqualityOperator, EqualitySchedule,
        };

        let wire = boolean_equality_wire();
        let package = match CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &CheckedPackageEvidence::new(),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("equality application must admit: {other:?}"),
        };
        let application = id('6');
        let occurrence = CheckedOccurrence {
            role: CheckedOccurrenceRole::Expression,
            ordinal: 0,
        };
        let original = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("original-equality".into())],
            0,
        )
        .expect("original producer key");
        let row = super::super::SelectedEqualityApplicationRow::new(
            application.clone(),
            occurrence.clone(),
            serde_json::from_value(wire["source_map"][5].clone()).expect("source row"),
            original.clone(),
            crate::exact_fixture::location(
                original.clone(),
                crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
            ),
        );
        let mut ample = super::super::NativeJoinBudget::new(u64::MAX, u64::MAX);
        let admitted = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&row),
                &[],
                &[],
                &mut ample,
            )
            .expect("joined Plan decision");
        assert_eq!(admitted.application(), &original);
        assert_eq!(admitted.operator(), EqualityOperator::Equal);
        assert_eq!(admitted.schedule(), EqualitySchedule::Plan);
        assert_eq!(admitted.left().source(), &ValueType::Boolean);
        assert_eq!(admitted.right().source(), &ValueType::Boolean);
        assert_eq!(
            CheckedEquality::from_admitted_decision(&admitted).schedule(),
            EqualitySchedule::Plan
        );

        let minimum = ample.visits();
        assert!(minimum > 0);
        #[allow(clippy::result_large_err)]
        let read_with_storage = |storage: u64| {
            package.admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&row),
                &[],
                &[],
                &mut super::super::NativeJoinBudget::new(u64::MAX, storage),
            )
        };
        let needed =
            smallest_allowance(|storage| read_with_storage(storage).as_ref() == Ok(&admitted));
        assert!(needed > 0, "the retained decision holds live storage");
        let mut exact = super::super::NativeJoinBudget::new(minimum, needed);
        assert_eq!(
            package
                .admitted_equality(
                    &application,
                    &occurrence,
                    std::slice::from_ref(&row),
                    &[],
                    &[],
                    &mut exact
                )
                .as_ref(),
            Ok(&admitted)
        );
        assert_eq!(exact.visits(), minimum);
        let mut shared = super::super::NativeJoinBudget::new(
            minimum.saturating_mul(2).saturating_sub(1),
            u64::MAX,
        );
        let first = package.admitted_equality(
            &application,
            &occurrence,
            std::slice::from_ref(&row),
            &[],
            &[],
            &mut shared,
        );
        assert_eq!(first.as_ref(), Ok(&admitted));
        assert_eq!(shared.visits(), minimum);
        let second = package.admitted_equality(
            &application,
            &occurrence,
            std::slice::from_ref(&row),
            &[],
            &[],
            &mut shared,
        );
        assert_eq!(
            second.unwrap_err().code,
            super::super::AdmittedEqualityReadErrorCode::WorkLimit
        );
        assert!(shared.visit_denial().expect("second read stops").visits > 0);
        assert!(shared.visits() >= minimum);
        assert!(shared.visits() <= shared.visit_limit());
        let mut storage_short = super::super::NativeJoinBudget::new(u64::MAX, needed - 1);
        let storage_error = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&row),
                &[],
                &[],
                &mut storage_short,
            )
            .expect_err("one less storage byte refuses");
        assert_eq!(
            storage_error.code,
            super::super::AdmittedEqualityReadErrorCode::Stopped
        );
        assert!(is_workspace_stop(&storage_error.stop));
        assert_eq!(storage_short.visit_denial(), None);
        let mut zero_storage = super::super::NativeJoinBudget::new(u64::MAX, 0);
        let zero_error = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&row),
                &[],
                &[],
                &mut zero_storage,
            )
            .expect_err("zero storage refuses without owned diagnostic");
        assert_eq!(
            zero_error.code,
            super::super::AdmittedEqualityReadErrorCode::Stopped
        );
        assert!(is_workspace_stop(&zero_error.stop));
        assert_eq!(zero_error.application, None);
        assert_eq!(zero_error.at, None);
        assert_eq!(zero_error.materialization, None);
        let short = package
            .admitted_equality(
                &application,
                &occurrence,
                std::slice::from_ref(&row),
                &[],
                &[],
                &mut super::super::NativeJoinBudget::new(minimum - 1, u64::MAX),
            )
            .expect_err("one visit less refuses");
        assert_eq!(
            short.code,
            super::super::AdmittedEqualityReadErrorCode::WorkLimit
        );
        assert_eq!(short.attempted_work, 1);
        assert_eq!(short.at.as_deref(), Some(&id('1')));
        assert_eq!(
            package
                .admitted_equality(
                    &application,
                    &occurrence,
                    &[],
                    &[],
                    &[],
                    &mut super::super::NativeJoinBudget::new(100, u64::MAX)
                )
                .unwrap_err()
                .code,
            super::super::AdmittedEqualityReadErrorCode::UnavailableEqualityWitness
        );
        let duplicate = package
            .admitted_equality(
                &application,
                &occurrence,
                &[row.clone(), row.clone()],
                &[],
                &[],
                &mut super::super::NativeJoinBudget::new(100, u64::MAX),
            )
            .expect_err("duplicate stage rows refuse");
        assert_eq!(
            duplicate.code,
            super::super::AdmittedEqualityReadErrorCode::DuplicateEqualityWitness
        );
        let mut changed_location = row.clone();
        changed_location.location = crate::exact_fixture::location(
            crate::exact_fixture::node_key("composite", vec![PathSegment::Text("other".into())], 0)
                .expect("other original key"),
            crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
        );
        let mismatch = package
            .admitted_equality(
                &application,
                &occurrence,
                &[changed_location],
                &[],
                &[],
                &mut super::super::NativeJoinBudget::new(100, u64::MAX),
            )
            .expect_err("conflicting original location refuses");
        assert_eq!(
            mismatch.code,
            super::super::AdmittedEqualityReadErrorCode::MismatchedEqualityWitness
        );
        let mut foreign = row;
        foreign.application.package = "foreign".into();
        let foreign = package
            .admitted_equality(
                &application,
                &occurrence,
                &[foreign],
                &[],
                &[],
                &mut super::super::NativeJoinBudget::new(100, u64::MAX),
            )
            .expect_err("foreign stage row refuses");
        assert_eq!(
            foreign.code,
            super::super::AdmittedEqualityReadErrorCode::ForeignEqualityWitness
        );
        let wrong_occurrence = CheckedOccurrence {
            role: CheckedOccurrenceRole::Expression,
            ordinal: 1,
        };
        assert_eq!(
            package
                .admitted_equality(
                    &application,
                    &wrong_occurrence,
                    &[],
                    &[],
                    &[],
                    &mut super::super::NativeJoinBudget::new(100, u64::MAX)
                )
                .expect_err("wrong occurrence refuses")
                .code,
            super::super::AdmittedEqualityReadErrorCode::WrongOccurrence
        );
        assert_eq!(
            self::package()
                .admitted_equality(
                    &application,
                    &occurrence,
                    &[],
                    &[],
                    &[],
                    &mut super::super::NativeJoinBudget::new(100, u64::MAX)
                )
                .expect_err("application without producer decision refuses")
                .code,
            super::super::AdmittedEqualityReadErrorCode::UnavailableEqualityDecision
        );
    }

    /// Trace: FR-357-AC-5, FR-357-AC-6, FR-357-AC-7.
    #[test]
    fn selected_facts_keep_opaque_equality_and_native_refusal() {
        use filament_exact::PathSegment;

        let wire = boolean_equality_wire();
        let package = match CheckedPackageV2::read(
            &crate::checked_package::v2::test_support::canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &CheckedPackageEvidence::new(),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("equality fixture must admit: {other:?}"),
        };
        let application = id('6');
        let occurrence = CheckedOccurrence {
            role: CheckedOccurrenceRole::Expression,
            ordinal: 0,
        };
        let original = crate::exact_fixture::node_key(
            "composite",
            vec![PathSegment::Text("selected-equality".into())],
            0,
        )
        .unwrap();
        let row = super::super::SelectedEqualityApplicationRow::new(
            application.clone(),
            occurrence.clone(),
            serde_json::from_value(wire["source_map"][5].clone()).unwrap(),
            original.clone(),
            crate::exact_fixture::location(
                original.clone(),
                crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
            ),
        );
        let id = super::super::SelectedFactEqualityId {
            application: application.clone(),
            occurrence: occurrence.clone(),
        };
        let ids = || super::super::SelectedFactIds {
            declarations: &[],
            fields: &[],
            equalities: std::slice::from_ref(&id),
        };
        let rows = |application_rows| super::super::SelectedFactRows {
            declarations: &[],
            fields: &[],
            source_units: &[],
            equality_applications: application_rows,
            equality_facts: &[],
        };
        let application_rows = [row.clone()];
        let mut complete_budget = crate::NativeJoinBudget::new(u64::MAX, u64::MAX);
        let complete = package
            .project_selected_facts(ids(), rows(&application_rows), &mut complete_budget)
            .unwrap();
        let needed = complete_budget.visits();
        assert!(needed > 0);
        assert!(complete.declarations.is_empty());
        assert!(complete.fields.is_empty());
        assert_eq!(complete.equalities.len(), 1);
        assert_eq!(complete.equalities[0].id, id);
        assert_eq!(complete.equalities[0].decision.application(), &original);
        let mut exact_budget = crate::NativeJoinBudget::new(needed, u64::MAX);
        assert_eq!(
            package
                .clone()
                .project_selected_facts(ids(), rows(&application_rows), &mut exact_budget)
                .as_ref(),
            Ok(&complete),
        );
        assert_eq!(exact_budget.visits(), needed);
        let mut short_budget = crate::NativeJoinBudget::new(needed - 1, u64::MAX);
        let short = package
            .project_selected_facts(ids(), rows(&application_rows), &mut short_budget)
            .expect_err("one below the visits needed refuses");
        assert!(is_visit_stop(&short), "{short:?}");
        assert!(short.at.is_some());
        assert!(short_budget.visits() <= short_budget.visit_limit());
        assert_eq!(
            short_budget.visit_denial(),
            Some(crate::NativeJoinVisitDenial { visits: 1 })
        );
        let missing = package
            .project_selected_facts(
                ids(),
                rows(&[]),
                &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            )
            .unwrap_err();
        assert_eq!(
            missing.code,
            super::super::SelectedFactsErrorCode::MissingRow
        );
        let mut wrong_location = row.clone();
        wrong_location.location = crate::exact_fixture::location(
            crate::exact_fixture::node_key("other", vec![PathSegment::Text("wrong".into())], 0)
                .unwrap(),
            crate::exact_fixture::origin(crate::exact_fixture::role("expression"), 0),
        );
        let mismatched_rows = [wrong_location];
        let mismatch = package
            .project_selected_facts(
                ids(),
                rows(&mismatched_rows),
                &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            )
            .unwrap_err();
        assert_eq!(
            mismatch.code,
            super::super::SelectedFactsErrorCode::Equality
        );
        assert_eq!(
            mismatch.equality.as_ref().unwrap().code,
            super::super::AdmittedEqualityReadErrorCode::MismatchedEqualityWitness
        );
        let mut unrelated = row.clone();
        unrelated.application = self::id('1');
        let more_rows = [unrelated, row.clone()];
        let mut more_budget = crate::NativeJoinBudget::new(u64::MAX, u64::MAX);
        let more = package
            .project_selected_facts(ids(), rows(&more_rows), &mut more_budget)
            .unwrap();
        assert_eq!(more.equalities, complete.equalities);
        assert!(more_budget.visits() > needed);
        let duplicate_rows = [row.clone(), row];
        let duplicate = package
            .project_selected_facts(
                ids(),
                rows(&duplicate_rows),
                &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            )
            .unwrap_err();
        assert_eq!(
            duplicate.code,
            super::super::SelectedFactsErrorCode::DuplicateRow
        );
        let mut foreign = id.clone();
        foreign.application.package = "foreign".into();
        let foreign_error = package
            .project_selected_facts(
                super::super::SelectedFactIds {
                    declarations: &[],
                    fields: &[],
                    equalities: &[foreign.clone()],
                },
                rows(&application_rows),
                &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            )
            .unwrap_err();
        assert_eq!(
            foreign_error.code,
            super::super::SelectedFactsErrorCode::ForeignNode
        );
        assert_eq!(foreign_error.at.as_deref(), Some(&foreign.application));
        let mut wrong_occurrence = id.clone();
        wrong_occurrence.occurrence.ordinal = 1;
        let wrong_occurrence_error = package
            .project_selected_facts(
                super::super::SelectedFactIds {
                    declarations: &[],
                    fields: &[],
                    equalities: &[wrong_occurrence],
                },
                rows(&application_rows),
                &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            )
            .unwrap_err();
        assert_eq!(
            wrong_occurrence_error.code,
            super::super::SelectedFactsErrorCode::Equality
        );
        assert_eq!(
            wrong_occurrence_error.equality.as_ref().unwrap().code,
            super::super::AdmittedEqualityReadErrorCode::WrongOccurrence
        );
    }

    /// Trace: FR-353-AC-2.
    /// Provenance: IR-1209 application and operand admission join.
    #[test]
    fn equality_sidecar_refuses_first_mismatching_member() {
        use crate::{CheckedPackageRefusalCause, CheckedPackageRefusalCode};

        let baseline = boolean_equality_wire();
        let cases: Vec<(&str, Value, &str, CheckedPackageRefusalCause)> = vec![
            (
                "nonempty path",
                {
                    let mut wire = baseline.clone();
                    wire["checked_term_data"]["equality_decisions"][0]["term_path"] =
                        json!([{"kind":"argument","index":0}]);
                    wire
                },
                "/checked_term_data/equality_decisions/0/term_path/0",
                CheckedPackageRefusalCause::InvalidValue,
            ),
            (
                "wrong operator",
                {
                    let mut wire = baseline.clone();
                    wire["checked_term_data"]["equality_decisions"][0]["operator"] =
                        json!("not_equal");
                    wire
                },
                "/checked_term_data/equality_decisions/0/operator",
                CheckedPackageRefusalCause::InvalidValue,
            ),
            (
                "wrong position",
                {
                    let mut wire = baseline.clone();
                    wire["checked_term_data"]["equality_decisions"][0]["left"]["operand"] =
                        json!(1);
                    wire
                },
                "/checked_term_data/equality_decisions/0/left/operand",
                CheckedPackageRefusalCause::InvalidValue,
            ),
            (
                "wrong source type",
                {
                    let mut wire = baseline.clone();
                    wire["checked_term_data"]["equality_decisions"][0]["right"]["source_type"] =
                        json!(id('2'));
                    wire
                },
                "/checked_term_data/equality_decisions/0/right/source_type",
                CheckedPackageRefusalCause::InvalidValue,
            ),
            (
                "wrong occurrence",
                {
                    let mut wire = baseline.clone();
                    wire["checked_term_data"]["equality_decisions"][0]["occurrence"]["ordinal"] =
                        json!(1);
                    wire
                },
                "/checked_term_data/equality_decisions/0/occurrence",
                CheckedPackageRefusalCause::InvalidValue,
            ),
            (
                "wrong application",
                {
                    let mut wire = baseline.clone();
                    wire["checked_term_data"]["equality_decisions"][0]["application"] =
                        json!(id('5'));
                    wire
                },
                "/checked_term_data/equality_decisions/0/application",
                CheckedPackageRefusalCause::InvalidValue,
            ),
            (
                "duplicate",
                {
                    let mut wire = baseline.clone();
                    let row = wire["checked_term_data"]["equality_decisions"][0].clone();
                    wire["checked_term_data"]["equality_decisions"]
                        .as_array_mut()
                        .expect("rows")
                        .push(row);
                    wire
                },
                "/checked_term_data/equality_decisions/1",
                CheckedPackageRefusalCause::ConflictingDefinition,
            ),
        ];
        for (name, wire, path, cause) in cases {
            let result = CheckedPackageV2::read(
                &crate::checked_package::v2::test_support::canonical(&wire),
                CheckedPackageReadLimits::bounded(),
                &CheckedPackageEvidence::new(),
            );
            let CheckedPackageV2ReadResult::Refused(refusal) = result else {
                panic!("{name} must refuse at admission: {result:?}");
            };
            assert_eq!(
                refusal.code,
                CheckedPackageRefusalCode::InvalidPackage,
                "{name}"
            );
            assert_eq!(refusal.cause, Some(cause), "{name}");
            assert_eq!(
                refusal.loci[0]
                    .path
                    .as_ref()
                    .expect("primary pointer")
                    .to_string(),
                path,
                "{name}"
            );
        }
    }

    // Start from a real reader admission; edit only at the expressly private
    // post-admission seam, where malformed wrapper controls are reachable.
    fn narrow_record(lower: &str, upper: &str, literal: &str) -> CheckedPackageV2 {
        let mut p = package();
        let set = |p: &mut CheckedPackageV2, position: usize, kind, semantic_type, body: Value| {
            std::sync::Arc::make_mut(&mut p.kinds)[position] = kind;
            std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[position].semantic_type =
                semantic_type;
            std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[position].body =
                CheckedTerm::decode_admitted(&body).expect("closed private control term");
            sync_term(p, position);
        };
        let integer_literal = |text: &str| json!({"term":"literal","type":id('2'),"value_kind":"integer","value":text});
        set(
            &mut p,
            6,
            CheckedNodeKind::BoundedDomain(BoundedDomainForm::IntegerRange),
            id('2'),
            json!({"term":"aggregate","members":[
            {"term":"binding","name":"min","value":integer_literal(lower)},
            {"term":"binding","name":"max","value":integer_literal(upper)}]}),
        );
        set(
            &mut p,
            8,
            CheckedNodeKind::Value(ValueForm::Literal),
            id('2'),
            integer_literal(literal),
        );
        set(
            &mut p,
            7,
            CheckedNodeKind::Expression(super::super::ExpressionForm::Conversion),
            id('7'),
            json!({"term":"application","operator":"convert",
            "operation":{"identity":"filament.op.numeric.narrow","laws":[],"leaves":[],"mode":null,"member":{"kind":"type_argument","declaration":id('7')}},
            "result_type":id('7'),"arguments":[{"term":"reference","target":id('a')}]}),
        );
        set(
            &mut p,
            3,
            CheckedNodeKind::CompositeType(CompositeTypeForm::Record),
            id('4'),
            json!({"term":"aggregate","members":[{"term":"binding","name":"x","value":{"term":"reference","target":id('7')}}]}),
        );
        set(
            &mut p,
            4,
            CheckedNodeKind::Value(ValueForm::RecordValue),
            id('4'),
            json!({"term":"aggregate","members":[{"term":"binding","name":"x","value":{"term":"reference","target":id('8')}}]}),
        );
        application_arguments(&mut p)[1] = CheckedTerm::Reference { target: id('5') };
        p
    }

    #[trace("TC-048", "FR-038-AC-232")]
    #[test]
    fn narrow_closed_record_preserves_original_graph_child_and_signed_arbitrary_precision_bounds() {
        for (lower, upper, values) in [
            ("0", "9", vec!["0", "3", "9"]),
            (
                "340282366920938463463374607431768211456",
                "340282366920938463463374607431768211459",
                vec![
                    "340282366920938463463374607431768211456",
                    "340282366920938463463374607431768211459",
                ],
            ),
            (
                "-340282366920938463463374607431768211459",
                "-340282366920938463463374607431768211456",
                vec![
                    "-340282366920938463463374607431768211459",
                    "-340282366920938463463374607431768211456",
                ],
            ),
        ] {
            for value in values {
                let p = narrow_record(lower, upper, value);
                let operands = read(&p).expect("closed narrow field");
                for operand in operands.operands {
                    assert_eq!(
                        operand.child,
                        CheckedScalarOperandChild::GraphChild(id('5'))
                    );
                    assert_eq!(operand.semantic_type, id('4'));
                    assert_eq!(operand.domain, CheckedCompositeOperandDomain::Literal);
                }
            }
        }
    }

    #[trace("TC-048")]
    #[test]
    fn narrow_rejects_outside_signed_large_bounds_without_rounding() {
        for (lower, upper, outside) in [
            (
                "340282366920938463463374607431768211456",
                "340282366920938463463374607431768211459",
                [
                    "340282366920938463463374607431768211455",
                    "340282366920938463463374607431768211460",
                ],
            ),
            (
                "-340282366920938463463374607431768211459",
                "-340282366920938463463374607431768211456",
                [
                    "-340282366920938463463374607431768211460",
                    "-340282366920938463463374607431768211455",
                ],
            ),
        ] {
            for value in outside {
                assert_eq!(
                    read(&narrow_record(lower, upper, value)),
                    Err(type_error(0, Some(id('7'))))
                );
            }
        }
    }

    #[trace("TC-048", "FR-038-AC-235")]
    #[test]
    fn narrow_exact_budget_and_one_less_preserve_first_failure() {
        let p = narrow_record("0", "9", "3");
        let success = read(&p).expect("closed narrow");
        // One selected application resolution, then per operand: argument,
        // child and family resolutions (3); root resolution+visit (2); the
        // record member, binding and reference edges (3); narrow resolution+
        // visit+wrapper (3); range and Integer resolution+visit (4); two range
        // member+binding edges (4); narrow argument edge (1); and literal
        // resolution+visit (2). Decimal text is examined in place and is not
        // priced.
        let needed = least_limit(&p);
        assert_eq!(needed, 1 + 2 * (3 + 2 + 3 + 3 + 4 + 4 + 1 + 2));
        assert_eq!(read_with(&p, needed), Ok(success));
        assert_eq!(
            read_with(&p, needed - 1),
            Err(Error::WorkLimit { limit: needed - 1 })
        );
        assert_eq!(read_with(&p, 0), Err(Error::WorkLimit { limit: 0 }));
    }

    #[trace("TC-048")]
    #[test]
    fn narrow_wrapper_range_and_literal_defects_keep_exact_typed_loci() {
        // Each candidate starts from the same admitted-then-mutated control;
        // only one independently named condition changes per iteration.
        for (pointer, replacement) in [
            ("/operator", json!("binary")),
            (
                "/operation/laws",
                json!([{"role":"integer_division","definition":{"authority":"test","identity":"law"}}]),
            ),
            ("/operation/leaves", json!([{}])),
            (
                "/operation/mode",
                json!({"kind":"rounding","value":"floor"}),
            ),
            ("/operation/member/kind", json!("element")),
            ("/operation/member/declaration", json!(id('2'))),
            ("/result_type", json!(id('2'))),
            ("/arguments", json!([])),
            (
                "/arguments",
                json!([{"term":"literal","type":id('2'),"value_kind":"integer","value":"3"}]),
            ),
        ] {
            let mut p = narrow_record("0", "9", "3");
            edit_body(&mut p, 7, |body| {
                *body.pointer_mut(pointer).expect("wrapper field") = replacement
            });
            sync_term(&mut p, 7);
            assert_eq!(read(&p), Err(type_error(0, Some(id('7')))), "{pointer}");
        }
        let mut p = narrow_record("0", "9", "3");
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[7].semantic_type = id('2');
        assert_eq!(read(&p), Err(type_error(0, Some(id('2')))));
        for (pointer, replacement) in [
            ("/members", json!([])),
            ("/members/0/name", json!("max")),
            ("/members/0/value", json!({"term":"aggregate","members":[]})),
            ("/members/0/value/type", json!(id('1'))),
            ("/members/0/value/value_kind", json!("text")),
            ("/members/0/value/value", json!("00")),
            ("/members/0/value/value", json!("10")),
        ] {
            let mut p = narrow_record("0", "9", "3");
            edit_body(&mut p, 6, |body| {
                *body.pointer_mut(pointer).expect("range field") = replacement
            });
            sync_term(&mut p, 6);
            assert_eq!(read(&p), Err(type_error(0, Some(id('7')))), "{pointer}");
        }
        let mut p = narrow_record("0", "9", "3");
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[6].semantic_type = id('1');
        assert_eq!(read(&p), Err(type_error(0, Some(id('7')))));
        for (pointer, replacement, locus) in [
            ("/value_kind", json!("text"), id('2')),
            ("/type", json!(id('1')), id('1')),
            ("/value", json!(3), id('2')),
            ("/value", json!("03"), id('2')),
            ("/value", json!("-0"), id('2')),
        ] {
            let mut p = narrow_record("0", "9", "3");
            edit_body(&mut p, 8, |body| {
                *body.pointer_mut(pointer).expect("literal field") = replacement
            });
            sync_term(&mut p, 8);
            assert_eq!(read(&p), Err(type_error(0, Some(locus))), "{pointer}");
        }
        let mut p = narrow_record("0", "9", "3");
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[8].semantic_type = id('1');
        assert_eq!(read(&p), Err(type_error(0, Some(id('2')))));
    }

    #[trace("TC-048", "FR-038-AC-234")]
    #[test]
    fn narrow_exception_never_evaluates_parameters_nested_applications_or_cycles() {
        for (target, expected_type) in [('5', '4'), ('8', '7'), ('6', '1')] {
            let mut p = narrow_record("0", "9", "3");
            edit_body(&mut p, 7, |body| {
                body["arguments"][0]["target"] = json!(id(target))
            });
            sync_term(&mut p, 7);
            assert_eq!(
                read(&p),
                Err(unsupported(
                    0,
                    Some(id(expected_type)),
                    CheckedUnsupportedCompositeOperand::NonliteralGraphValue
                ))
            );
        }
        let mut p = narrow_record("0", "9", "3");
        std::sync::Arc::make_mut(&mut p.kinds)[8] = CheckedNodeKind::Value(ValueForm::Parameter);
        assert_eq!(
            read(&p),
            Err(unsupported(
                0,
                Some(id('2')),
                CheckedUnsupportedCompositeOperand::NonliteralGraphValue
            ))
        );
        let mut p = narrow_record("0", "9", "3");
        edit_body(&mut p, 7, |body| {
            body["operation"]["identity"] = json!("filament.op.quantity.convert")
        });
        sync_term(&mut p, 7);
        assert_eq!(
            read(&p),
            Err(unsupported(
                0,
                Some(id('7')),
                CheckedUnsupportedCompositeOperand::NonliteralGraphValue
            ))
        );
    }

    #[trace("TC-048", "FR-038-AC-235")]
    #[test]
    fn narrow_long_decimals_are_examined_in_place_and_graph_order_keeps_visits() {
        let lower = format!("-{}", "9".repeat(300));
        let upper = "8".repeat(400);
        let p = narrow_record(&lower, &upper, "0");
        let expected = 1 + 2 * 22;
        let result = read(&p).expect("long endpoints checked without narrowing");
        assert_eq!(least_limit(&p), expected);
        assert_eq!(read_with(&p, expected), Ok(result.clone()));
        assert_eq!(
            read_with(&p, expected - 1),
            Err(Error::WorkLimit {
                limit: expected - 1
            })
        );
        let mut permuted = p;
        std::sync::Arc::make_mut(&mut permuted.wire)
            .semantic_graph
            .nodes
            .reverse();
        std::sync::Arc::make_mut(&mut permuted.kinds).reverse();
        permuted.reindex();
        assert_eq!(read(&permuted), Ok(result));
    }

    #[trace("TC-048", "FR-038-AC-235")]
    #[test]
    fn narrow_endpoint_text_beyond_the_value_limit_stops_instead_of_pricing_visits() {
        use filament_exact::{Bounds, Cancel, LimitKind, Stop, ValueLimits};

        let p = narrow_record(&format!("-{}", "9".repeat(300)), &"8".repeat(400), "0");
        let limits = ValueLimits {
            text_input_bytes: 100,
            ..*crate::exact_fixture::bounds().limits()
        };
        let refusal = p
            .composite_application_operands(
                &id('6'),
                &expression_occurrence(),
                u64::MAX,
                &Bounds::new(limits, Cancel::new()),
                &crate::exact_fixture::storage(),
            )
            .expect_err("endpoint text over the caller's text limit");
        assert!(
            matches!(
                refusal,
                Error::Stopped {
                    stop: Stop::ValueLimit {
                        limit: LimitKind::TextInputBytes,
                        bound: 100,
                        ..
                    }
                }
            ),
            "{refusal:?}"
        );
    }

    #[trace("TC-048", "FR-038-AC-235")]
    #[test]
    fn narrow_work_exhaustion_precedes_wrapper_membership_and_later_operand_errors() {
        // At the least sufficient limit the typed defect is reported; one
        // visit fewer reports exhaustion instead, so a denied visit wins.
        let assert_exhaustion_first = |package: &CheckedPackageV2, expected: Error| {
            let reached = least_limit(package);
            assert!(reached > 0);
            assert_eq!(read_with(package, reached), Err(expected));
            assert_eq!(
                read_with(package, reached - 1),
                Err(Error::WorkLimit { limit: reached - 1 })
            );
        };
        let mut malformed = narrow_record("0", "9", "3");
        edit_body(&mut malformed, 7, |body| body["operator"] = json!("binary"));
        sync_term(&mut malformed, 7);
        assert_exhaustion_first(&malformed, type_error(0, Some(id('7'))));
        let mut outside = narrow_record("0", "9", "4");
        // Make the inclusive maximum smaller without changing decimal lengths.
        edit_body(&mut outside, 6, |body| {
            body["members"][1]["value"]["value"] = json!("3")
        });
        sync_term(&mut outside, 6);
        assert_exhaustion_first(&outside, type_error(0, Some(id('7'))));
        let mut later = narrow_record("0", "9", "3");
        application_arguments(&mut later)[1] = CheckedTerm::Literal {
            type_id: id('2'),
            value_kind: LiteralKind::Integer,
            value: crate::checked_package::CheckedJson::scalar(&json!("1")),
        };
        assert_exhaustion_first(
            &later,
            unsupported(
                1,
                Some(id('2')),
                CheckedUnsupportedCompositeOperand::InlineInteger,
            ),
        );
    }

    #[trace("TC-048", "FR-038-AC-233")]
    #[test]
    fn narrow_all_malformed_controls_preserve_signed_bounds_and_first_typed_locus() {
        narrow_wrapper_range_and_literal_defects_keep_exact_typed_loci();
        narrow_closed_record_preserves_original_graph_child_and_signed_arbitrary_precision_bounds();
        narrow_rejects_outside_signed_large_bounds_without_rounding();
        let mut absent = narrow_record("0", "9", "3");
        let seventh = absent.node_position(&id('7')).expect("indexed node");
        let without_seventh = absent.node_index.without(seventh);
        absent.node_index = std::sync::Arc::new(without_seventh);
        assert_eq!(read(&absent), Err(type_error(0, Some(id('7')))));
        let mut wrong_kind = narrow_record("0", "9", "3");
        std::sync::Arc::make_mut(&mut wrong_kind.kinds)[6] =
            CheckedNodeKind::CompositeType(CompositeTypeForm::Option);
        assert_eq!(read(&wrong_kind), Err(type_error(0, Some(id('7')))));
    }

    fn application_arguments(package: &mut CheckedPackageV2) -> &mut Vec<CheckedTerm> {
        let CheckedTerm::Application { arguments, .. } =
            &mut std::sync::Arc::make_mut(&mut package.wire)
                .semantic_graph
                .nodes[5]
                .body
        else {
            panic!("admitted composite application term");
        };
        arguments
    }

    fn application_operation(
        package: &mut CheckedPackageV2,
    ) -> super::super::typed_terms::OperationRecordEdit<'_> {
        let CheckedTerm::Application { operation, .. } =
            &mut std::sync::Arc::make_mut(&mut package.wire)
                .semantic_graph
                .nodes[5]
                .body
        else {
            panic!("admitted composite application term");
        };
        operation.record_mut()
    }

    fn sync_term(package: &mut CheckedPackageV2, position: usize) {
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[position]
            .body = package.wire.semantic_graph.nodes[position].body.clone();
    }

    fn edit_body(package: &mut CheckedPackageV2, position: usize, edit: impl FnOnce(&mut Value)) {
        let mut body = serde_json::to_value(&package.wire.semantic_graph.nodes[position].body)
            .expect("typed fixture body");
        edit(&mut body);
        std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes[position]
            .body =
            CheckedTerm::decode_admitted(&body).expect("edited fixture body remains a closed term");
    }

    #[trace("TC-048", "FR-038-AC-180")]
    #[test]
    fn ieee_type_walk_keeps_authored_whole_sources_without_claiming_comparison_admission() {
        // An actual reader-admitted package supplies the graph vocabulary;
        // the three extra types are exercised only at the private type-walk
        // seam because a structural comparison reaching IEEE cannot admit.
        let admitted = package();
        let mut nodes = admitted.wire.semantic_graph.nodes.clone();
        let mut kinds = admitted.kinds.as_ref().clone();
        let mut index: BTreeMap<CheckedNodeId, usize> = nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (node.node_id.clone(), position))
            .collect();
        let template = nodes[1].clone();
        let mut append = |tag: &str,
                          form: &str,
                          semantic_type: Option<&CheckedNodeId>,
                          kind: CheckedNodeKind| {
            let id = CheckedNodeId {
                package: "composite".into(),
                path: vec![
                    super::super::CheckedNodePathSegment::Name(tag.into()),
                    super::super::CheckedNodePathSegment::Name(form.into()),
                ],
                ordinal: nodes.len() as u64,
            };
            let mut node = template.clone();
            node.node_id = id.clone();
            node.node_tag = tag.into();
            node.semantic_form = form.into();
            node.semantic_type = semantic_type.cloned().unwrap_or_else(|| id.clone());
            node.dependencies = semantic_type.into_iter().cloned().collect();
            node.body = CheckedTerm::aggregate(Vec::new());
            index.insert(id.clone(), nodes.len());
            nodes.push(node);
            kinds.push(kind);
            id
        };
        let float32 = append(
            "scalar_type",
            "float32",
            None,
            CheckedNodeKind::ScalarType(ScalarTypeForm::Float32),
        );
        let float64 = append(
            "scalar_type",
            "float64",
            None,
            CheckedNodeKind::ScalarType(ScalarTypeForm::Float64),
        );
        let rounding = append(
            "bounded_domain",
            "float_rounding",
            Some(&float32),
            CheckedNodeKind::BoundedDomain(BoundedDomainForm::FloatRounding),
        );
        let graph = Graph {
            nodes: &nodes,
            kinds: &kinds,
            index: &index,
        };
        let root = id('5');
        for (ty, kind, expected_shape) in [
            (
                float32.clone(),
                CheckedNodeKind::ScalarType(ScalarTypeForm::Float32),
                1,
            ),
            (
                float64,
                CheckedNodeKind::ScalarType(ScalarTypeForm::Float64),
                1,
            ),
            (
                rounding.clone(),
                CheckedNodeKind::BoundedDomain(BoundedDomainForm::FloatRounding),
                2,
            ),
        ] {
            let bounds = crate::exact_fixture::bounds();
            let storage = crate::exact_fixture::storage();
            let mut walk = Walk::new(100_000, &bounds, &storage).expect("walk");
            let (shape, positions) =
                project_type(&graph, &root, &ty, 0, &mut walk).expect("type-walk mapping");
            assert_eq!(shape.len(), expected_shape);
            assert_eq!(shape[0].type_node, ty);
            assert_eq!(shape[0].kind, kind);
            assert_eq!(shape[0].path, Vec::<u32>::new());
            assert_eq!(
                positions,
                vec![CheckedCompositeDomainPosition {
                    key: CheckedCompositeDomainKey::Node {
                        node: root.clone(),
                        path: vec![]
                    },
                    type_node: ty,
                    authored: CheckedAuthoredCompositeDomain::Whole { kind },
                }]
            );
            if kind == CheckedNodeKind::BoundedDomain(BoundedDomainForm::FloatRounding) {
                assert_eq!(shape[0].edges.len(), 1);
                assert_eq!(shape[0].edges[0].target, float32);
                assert_eq!(shape[0].edges[0].ordinal, None);
                assert_eq!(shape[1].type_node, float32);
                assert_eq!(
                    shape[1].kind,
                    CheckedNodeKind::ScalarType(ScalarTypeForm::Float32)
                );
                assert_eq!(shape[1].path, Vec::<u32>::new());
                assert!(shape[1].edges.is_empty());
            } else {
                assert!(shape[0].edges.is_empty());
            }
        }
    }

    #[trace("TC-048", "FR-038-AC-181")]
    #[test]
    fn defensive_target_failures_never_salvage_or_fabricate_a_child_identity() {
        let mut p = package();
        application_arguments(&mut p)[0] = CheckedTerm::Aggregate {
            members: vec![],
            temporal_profile: None,
        };
        assert_eq!(read(&p), Err(Error::MalformedChild { ordinal: 0 }));
        let mut p = package();
        application_arguments(&mut p)[0] = CheckedTerm::Reference { target: id('9') };
        assert_eq!(
            read(&p),
            Err(Error::MissingChild {
                ordinal: 0,
                child: id('9')
            })
        );
        application_arguments(&mut p)[1] = CheckedTerm::Literal {
            type_id: id('2'),
            value_kind: LiteralKind::Integer,
            value: crate::checked_package::CheckedJson::scalar(&json!("1")),
        };
        assert_eq!(
            read(&p),
            Err(Error::MissingChild {
                ordinal: 0,
                child: id('9')
            })
        );
        assert_eq!(read_with(&p, 0), Err(Error::WorkLimit { limit: 0 }));
    }

    #[trace("TC-048", "FR-038-AC-181", "FR-038-AC-178")]
    #[test]
    fn defensive_operand_and_catalog_failures_keep_their_original_typed_loci() {
        let mut p = package();
        application_operation(&mut p)["identity"] = json!("unknown.operation");
        assert_eq!(
            read(&p),
            Err(Error::UnknownOperator {
                application: id('6')
            })
        );
        let mut p = package();
        application_arguments(&mut p)[0] = CheckedTerm::Literal {
            type_id: id('2'),
            value_kind: LiteralKind::Integer,
            value: crate::checked_package::CheckedJson::scalar(&json!("1")),
        };
        assert_eq!(
            read(&p),
            Err(unsupported(
                0,
                Some(id('2')),
                CheckedUnsupportedCompositeOperand::InlineInteger
            ))
        );
        let mut p = package();
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[4].semantic_type = id('1');
        assert_eq!(
            read(&p),
            Err(unsupported(
                0,
                Some(id('1')),
                CheckedUnsupportedCompositeOperand::NonStructuralType
            ))
        );
        // The compound-unit node is present in the genuinely admitted fixture;
        // only the parameter's type is changed after admission.
        let mut p = package();
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[4].semantic_type = id('a');
        assert_eq!(
            read(&p),
            Err(unsupported(
                0,
                Some(id('a')),
                CheckedUnsupportedCompositeOperand::NonStructuralType
            ))
        );
        // A bounded-domain chain that enters a cycle reports the actual repeated
        // type, rather than the parameter's original entry type.
        let mut p = package();
        for index in [3, 6] {
            std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[index].semantic_form =
                "integer_range".into();
            std::sync::Arc::make_mut(&mut p.kinds)[index] =
                CheckedNodeKind::BoundedDomain(BoundedDomainForm::IntegerRange);
            std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[index].semantic_type =
                id('7');
        }
        assert_eq!(read(&p), Err(type_error(0, Some(id('7')))));
        let mut p = package();
        let mut application = p.wire.semantic_graph.nodes[5].body.clone();
        let CheckedTerm::Application { result_type, .. } = &mut application else {
            panic!("fixture application");
        };
        *result_type = id('1');
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[4].body = application;
        assert_eq!(
            read(&p),
            Err(unsupported(
                0,
                Some(id('1')),
                CheckedUnsupportedCompositeOperand::ApplicationSubterm
            ))
        );
        let mut p = package();
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[4].semantic_type = id('9');
        assert_eq!(read(&p), Err(type_error(0, Some(id('9')))));
    }

    // A valid first operand makes these independent second-argument defects
    // kill any implementation that hard-codes the enclosing ordinal to zero.
    #[trace(
        "TC-048",
        "FR-038-AC-181",
        "FR-038-AC-178",
        "FR-038-AC-180",
        "FR-038-AC-199"
    )]
    #[test]
    fn tc_048_second_operand_refusals_retain_nonzero_ordinals_and_type_loci() {
        second_operand_refusals(package());
        second_operand_refusals(ne_package());
    }

    fn second_operand_refusals(original: CheckedPackageV2) {
        let mut p = original.clone();
        application_arguments(&mut p)[1] = CheckedTerm::Reference { target: id('9') };
        assert_eq!(
            read(&p),
            Err(Error::MissingChild {
                ordinal: 1,
                child: id('9')
            })
        );
        let mut p = original.clone();
        let mut application = p.wire.semantic_graph.nodes[5].body.clone();
        let CheckedTerm::Application { result_type, .. } = &mut application else {
            panic!("fixture application");
        };
        *result_type = id('2');
        application_arguments(&mut p)[1] = application;
        assert_eq!(
            read(&p),
            Err(unsupported(
                1,
                Some(id('2')),
                CheckedUnsupportedCompositeOperand::ApplicationSubterm
            ))
        );
        let mut p = original.clone();
        application_arguments(&mut p)[1] = CheckedTerm::Literal {
            type_id: id('2'),
            value_kind: LiteralKind::Integer,
            value: crate::checked_package::CheckedJson::scalar(&json!("1")),
        };
        assert_eq!(
            read(&p),
            Err(unsupported(
                1,
                Some(id('2')),
                CheckedUnsupportedCompositeOperand::InlineInteger
            ))
        );
        let mut p = original.clone();
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[6].semantic_form =
            "union".into();
        std::sync::Arc::make_mut(&mut p.kinds)[6] =
            CheckedNodeKind::CompositeType(CompositeTypeForm::Union);
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[7].semantic_type = id('7');
        assert_eq!(
            read(&p),
            Err(Error::UnsupportedDomain {
                ordinal: 1,
                type_node: id('7')
            })
        );
        let mut p = original.clone();
        edit_body(&mut p, 6, |body| {
            body["members"][0]["target"] = json!(id('7'))
        });
        sync_term(&mut p, 6);
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[7].semantic_type = id('7');
        assert_eq!(read(&p), Err(type_error(1, Some(id('7')))));
        let mut p = original.clone();
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[7].semantic_type = id('1');
        assert_eq!(
            read(&p),
            Err(unsupported(
                1,
                Some(id('1')),
                CheckedUnsupportedCompositeOperand::NonStructuralType
            ))
        );
        let mut p = original.clone();
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[6].semantic_form =
            "record".into();
        std::sync::Arc::make_mut(&mut p.kinds)[6] =
            CheckedNodeKind::CompositeType(CompositeTypeForm::Record);
        edit_body(
            &mut p,
            6,
            |body| *body = json!({"term":"aggregate","members":[{"term":"binding","name":"bad","value":{"term":"aggregate","members":[]}}]}),
        );
        sync_term(&mut p, 6);
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[7].semantic_type = id('7');
        assert_eq!(read(&p), Err(type_error(1, Some(id('7')))));
        let mut p = original.clone();
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[4].semantic_type = id('9');
        application_arguments(&mut p)[1] = CheckedTerm::Literal {
            type_id: id('2'),
            value_kind: LiteralKind::Integer,
            value: crate::checked_package::CheckedJson::scalar(&json!("1")),
        };
        assert_eq!(read(&p), Err(type_error(0, Some(id('9')))));
    }

    #[trace("TC-048", "FR-038-AC-181", "FR-038-AC-180")]
    #[test]
    fn malformed_optional_wrappers_unanchored_cycles_and_union_metadata_refuse_exactly() {
        let mut p = package();
        edit_body(&mut p, 3, |body| {
            body["members"][0]["value"] = json!({"term":"aggregate","members":[]})
        });
        sync_term(&mut p, 3);
        assert_eq!(read(&p), Err(type_error(0, Some(id('4')))));
        let mut p = package();
        edit_body(&mut p, 6, |body| {
            body["members"][0]["target"] = json!(id('7'))
        });
        edit_body(&mut p, 3, |body| {
            body["members"][0]["value"] = json!({"term":"reference","target":id('7')})
        });
        sync_term(&mut p, 6);
        sync_term(&mut p, 3);
        assert_eq!(read(&p), Err(type_error(0, Some(id('7')))));
        let mut p = package();
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[4].semantic_form =
            "union_value".into();
        std::sync::Arc::make_mut(&mut p.kinds)[4] = CheckedNodeKind::Value(ValueForm::UnionValue);
        assert_eq!(read(&p), Err(type_error(0, Some(id('4')))));
        let mut p = package();
        std::sync::Arc::make_mut(&mut p.wire).semantic_graph.nodes[4].semantic_form =
            "record_value".into();
        std::sync::Arc::make_mut(&mut p.kinds)[4] = CheckedNodeKind::Value(ValueForm::RecordValue);
        edit_body(
            &mut p,
            4,
            |body| {
                *body =
                    json!({"term":"aggregate","members":[{"term":"reference","target":id('5')}]})
            },
        );
        sync_term(&mut p, 4);
        assert_eq!(
            read(&p),
            Err(unsupported(
                0,
                Some(id('4')),
                CheckedUnsupportedCompositeOperand::NonliteralGraphValue
            ))
        );
    }

    #[trace("TC-048", "FR-038-AC-181")]
    #[test]
    fn attempted_visit_overflow_is_a_refusal_even_at_the_maximum_limit() {
        let bounds = crate::exact_fixture::bounds();
        let storage = crate::exact_fixture::storage();
        let mut walk = Walk::new(u64::MAX, &bounds, &storage).expect("walk");
        walk.visits = u64::MAX;
        assert_eq!(walk.visit(), Err(Error::WorkLimit { limit: u64::MAX }));
        assert_eq!(walk.visits, u64::MAX);
    }

    #[cfg(target_pointer_width = "64")]
    #[trace("TC-048", "FR-038-AC-181")]
    #[test]
    fn path_width_refusal_keeps_actual_ordinal_and_containing_type() {
        let large = usize::try_from(u64::from(u32::MAX) + 1).expect("64-bit input");
        assert_eq!(
            child_ordinal(large, 1, &id('4')),
            Err(Error::PositionOutOfRange {
                ordinal: Some(1),
                type_node: Some(id('4'))
            })
        );
    }
}
