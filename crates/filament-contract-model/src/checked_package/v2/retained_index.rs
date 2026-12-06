//! Position indexes an admitted package retains: sorted exact-capacity slices
//! of row positions searched by binary search, each charged to the read's
//! budget before it is allocated.

use super::read_charge::{self, Site};
use super::{
    CheckedNodeId, CheckedOccurrenceRole, CheckedPackageWireV2, CheckedSemanticNodeV2,
    CheckedSourceMapEntry, NativeJoinBudget, PackageReadStage,
};
use crate::checked_package::common::ValidationFailure;
use ix_trace_rs::implements;
use std::cmp::Ordering;
use std::collections::HashMap;

/// A compact handle for one row in an admitted package's node index.
///
/// Handles are local to the `CheckedPackageV2` that returned them. They carry
/// no structural identity and compare and hash only their numeric row index.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct NodeHandle(usize);

/// A map keyed by compact node handles rather than structural node identities.
///
/// Keep one map per admitted package; handles from different packages have
/// independent index domains.
pub struct NodeIdMap<V> {
    values: HashMap<NodeHandle, V>,
}

impl<V> Default for NodeIdMap<V> {
    fn default() -> Self {
        Self {
            values: HashMap::new(),
        }
    }
}

impl<V> NodeIdMap<V> {
    /// Insert a value for `handle`, replacing and returning any existing value.
    pub fn insert(&mut self, handle: NodeHandle, value: V) -> Option<V> {
        self.values.insert(handle, value)
    }

    /// Borrow the value for `handle`, if present.
    pub fn get(&self, handle: NodeHandle) -> Option<&V> {
        self.values.get(&handle)
    }

    /// Mutably borrow the value for `handle`, if present.
    pub fn get_mut(&mut self, handle: NodeHandle) -> Option<&mut V> {
        self.values.get_mut(&handle)
    }

    /// Remove and return the value for `handle`, if present.
    pub fn remove(&mut self, handle: NodeHandle) -> Option<V> {
        self.values.remove(&handle)
    }

    /// The number of stored handles.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// Whether the map contains no handles.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

/// Row positions sorted by the key of the row each names. The rows are not
/// owned: a lookup passes the table the positions index.
#[derive(Clone, Debug, Default)]
pub(in crate::checked_package) struct PositionIndex(Box<[usize]>);

impl PositionIndex {
    /// Resolve the identity represented by `compare_at` to its canonical row
    /// handle. The caller supplies every comparison so it can charge work
    /// before examining the corresponding row. The returned handle is the
    /// first row with an equal identity, making independently built equal
    /// probes intern to one handle.
    #[implements("FR-038-AC-673")]
    pub(in crate::checked_package) fn handle_using<E>(
        &self,
        mut compare_at: impl FnMut(usize) -> Result<Ordering, E>,
    ) -> Result<Option<NodeHandle>, E> {
        let (mut low, mut high) = (0, self.0.len());
        let mut found = None;
        while low < high {
            let mid = low + (high - low) / 2;
            let position = self.0[mid];
            match compare_at(position)? {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => {
                    found = Some(NodeHandle(position));
                    high = mid;
                }
            }
        }
        Ok(found)
    }

    /// A fallible lookup over this already-paid immutable position table.
    /// The caller charges every comparison before inspecting a row key.
    #[implements("FR-038-AC-664")]
    pub(super) fn find_using<E>(
        &self,
        mut compare: impl FnMut(usize) -> Result<Ordering, E>,
    ) -> Result<Option<usize>, E> {
        let (mut low, mut high) = (0, self.0.len());
        while low < high {
            let mid = low + (high - low) / 2;
            match compare(self.0[mid])? {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => return Ok(Some(self.0[mid])),
            }
        }
        Ok(None)
    }
    /// The positions `0..count` sorted by `order`, with the position as the
    /// final tie-break so the first of equal keys is found first. The block is
    /// charged at `site` before it is requested.
    fn sorted(
        budget: &mut NativeJoinBudget,
        site: Site,
        count: usize,
        mut order: impl FnMut(usize, usize) -> Ordering,
    ) -> Result<Self, ValidationFailure> {
        let mut positions: Vec<usize> = read_charge::with_capacity(budget, site, count)?;
        positions.extend(0..count);
        positions
            .sort_unstable_by(|left, right| order(*left, *right).then_with(|| left.cmp(right)));
        Ok(Self(positions.into_boxed_slice()))
    }

    /// The first position whose row key equals the probe, where `compare`
    /// orders a position's row key against the probe.
    fn find(&self, compare: impl Fn(usize) -> Ordering) -> Option<usize> {
        let first = self
            .0
            .partition_point(|&position| compare(position) == Ordering::Less);
        self.0
            .get(first)
            .copied()
            .filter(|&position| compare(position) == Ordering::Equal)
    }

    /// The position of the node with `id` among `nodes`.
    pub(in crate::checked_package) fn node<Body>(
        &self,
        nodes: &[CheckedSemanticNodeV2<Body>],
        id: &CheckedNodeId,
    ) -> Option<usize> {
        self.find(|position| {
            nodes
                .get(position)
                .map_or(Ordering::Greater, |node| node.node_id.cmp(id))
        })
    }

    /// Read a borrowed foreign-coordinate key against the retained document IDs.
    pub(in crate::checked_package) fn node_probe<Body>(
        &self,
        nodes: &[CheckedSemanticNodeV2<Body>],
        probe: &dyn crate::checked_package::shared::NodeKeyProbe,
    ) -> Option<usize> {
        self.find(|position| {
            nodes.get(position).map_or(Ordering::Greater, |node| {
                (&node.node_id as &dyn crate::checked_package::shared::NodeKeyProbe).cmp(probe)
            })
        })
    }

    /// This index without the row at `position`, as a damaged index.
    #[cfg(test)]
    pub(in crate::checked_package) fn without(&self, position: usize) -> Self {
        Self(
            self.0
                .iter()
                .copied()
                .filter(|&at| at != position)
                .collect(),
        )
    }

    /// The positions of the nodes in ascending node-id order.
    pub(in crate::checked_package) fn node_positions(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().copied()
    }

    /// The identities of `nodes` in ascending order.
    pub(in crate::checked_package) fn node_ids<'n, Body>(
        &'n self,
        nodes: &'n [CheckedSemanticNodeV2<Body>],
    ) -> impl Iterator<Item = &'n CheckedNodeId> {
        self.0.iter().map(|&position| &nodes[position].node_id)
    }

    /// The positions of every source-map entry of `id` among `entries`, in
    /// index order.
    pub(in crate::checked_package) fn node_sources(
        &self,
        entries: &[CheckedSourceMapEntry],
        id: &CheckedNodeId,
    ) -> &[usize] {
        let compare = |position: usize| {
            entries
                .get(position)
                .map_or(Ordering::Greater, |entry| entry.node_id.cmp(id))
        };
        let first = self
            .0
            .partition_point(|&position| compare(position) == Ordering::Less);
        let rest = self.0.get(first..).unwrap_or_default();
        let count = rest.partition_point(|&position| compare(position) == Ordering::Equal);
        rest.get(..count).unwrap_or_default()
    }

    /// The position of the source-map entry for an occurrence among `entries`.
    pub(in crate::checked_package) fn source(
        &self,
        entries: &[CheckedSourceMapEntry],
        id: &CheckedNodeId,
        role: &CheckedOccurrenceRole,
        ordinal: u64,
    ) -> Option<usize> {
        self.find(|position| {
            entries.get(position).map_or(Ordering::Greater, |entry| {
                entry
                    .node_id
                    .cmp(id)
                    .then_with(|| entry.role.cmp(role))
                    .then_with(|| entry.ordinal.cmp(&ordinal))
            })
        })
    }
}

/// A lookup of a graph node's position by its identity: the retained sorted
/// index, or a map a validation builds over a graph it has not retained.
pub(in crate::checked_package) trait NodePositions {
    /// The position of the node `id`, where `id_at` names the node at a
    /// position.
    fn position<'n>(
        &self,
        id: &CheckedNodeId,
        id_at: &dyn Fn(usize) -> &'n CheckedNodeId,
    ) -> Option<usize>;
}

impl NodePositions for PositionIndex {
    fn position<'n>(
        &self,
        id: &CheckedNodeId,
        id_at: &dyn Fn(usize) -> &'n CheckedNodeId,
    ) -> Option<usize> {
        self.find(|position| id_at(position).cmp(id))
    }
}

impl NodePositions for std::collections::BTreeMap<CheckedNodeId, usize> {
    fn position<'n>(
        &self,
        id: &CheckedNodeId,
        _id_at: &dyn Fn(usize) -> &'n CheckedNodeId,
    ) -> Option<usize> {
        self.get(id).copied()
    }
}

/// The node index of a package's graph, charged at `Retained` /
/// `"node_index"`.
pub(in crate::checked_package) fn node_index(
    wire: &CheckedPackageWireV2,
    budget: &mut NativeJoinBudget,
) -> Result<PositionIndex, ValidationFailure> {
    let nodes = &wire.semantic_graph.nodes;
    let site = Site::new(PackageReadStage::Retained, 0, "node_index");
    PositionIndex::sorted(budget, site, nodes.len(), |left, right| {
        nodes[left].node_id.cmp(&nodes[right].node_id)
    })
}

/// The source index of a package's source map, charged at `Retained` /
/// `"source_index"`.
pub(in crate::checked_package) fn source_index(
    entries: &[CheckedSourceMapEntry],
    budget: &mut NativeJoinBudget,
) -> Result<PositionIndex, ValidationFailure> {
    let site = Site::new(PackageReadStage::Retained, 0, "source_index");
    PositionIndex::sorted(budget, site, entries.len(), |left, right| {
        let (left, right) = (&entries[left], &entries[right]);
        left.node_id
            .cmp(&right.node_id)
            .then_with(|| left.role.cmp(&right.role))
            .then_with(|| left.ordinal.cmp(&right.ordinal))
    })
}

#[cfg(test)]
mod identity_handle_tests {
    use super::{NodeIdMap, PositionIndex};
    use crate::checked_package::shared::{CheckedNodeId, CheckedNodePathSegment};
    use ix_trace_rs::trace;
    use std::cmp::Ordering;
    use std::sync::Arc;

    fn id(name: &str) -> CheckedNodeId {
        CheckedNodeId {
            package: "p".into(),
            path: vec![CheckedNodePathSegment::Name(name.into())],
            ordinal: 0,
        }
    }

    /// Equal structural identities resolve to one compact handle that maps can
    /// use as their key without cloning the identity into each map.
    #[trace("TC-472", "FR-038-AC-673")]
    #[test]
    fn equal_node_ids_share_handles_for_identity_maps() {
        let identities = [id("a"), id("b")];
        let index = PositionIndex(Box::from([0, 1]));
        let first = index
            .handle_using(|position| {
                Ok::<_, std::convert::Infallible>(identities[position].cmp(&identities[0]))
            })
            .expect("first identity comparison succeeds")
            .expect("first identity has a handle");
        let independently_built = id("a");
        let equal = index
            .handle_using(|position| {
                Ok::<_, std::convert::Infallible>(identities[position].cmp(&independently_built))
            })
            .expect("equal identity comparison succeeds")
            .expect("equal identity has the same handle");
        let other = index
            .handle_using(|position| {
                Ok::<_, std::convert::Infallible>(identities[position].cmp(&identities[1]))
            })
            .expect("second identity comparison succeeds")
            .expect("second identity has a handle");

        assert_eq!(first, equal);
        assert_ne!(first, other);

        let mut map = NodeIdMap::default();
        assert_eq!(map.insert(first, "retained"), None);
        assert_eq!(map.get(equal), Some(&"retained"));
    }

    /// A failed charge is returned before the structural comparator is called.
    #[trace("TC-472", "FR-038-AC-673")]
    #[test]
    fn denied_identity_comparison_does_not_inspect_a_row() {
        let index = PositionIndex(Box::from([0, 1]));
        let mut charges = 0;
        let mut comparisons = 0;

        let result = index.handle_using(|_position| {
            charges += 1;
            if charges > 0 {
                return Err("denied");
            }
            comparisons += 1;
            Ok::<_, &str>(Ordering::Equal)
        });

        assert_eq!(result, Err("denied"));
        assert_eq!(charges, 1);
        assert_eq!(comparisons, 0);
    }

    /// Nested and mixed path segments retain structural ordering while maps
    /// use only the handles produced by the index.
    #[trace("TC-472", "FR-038-AC-673")]
    #[test]
    fn nested_mixed_node_ids_resolve_to_stable_map_handles() {
        let nested = |operand| CheckedNodeId {
            package: "p".into(),
            path: vec![
                CheckedNodePathSegment::Name("outer".into()),
                CheckedNodePathSegment::Node(Arc::new(id("child"))),
                CheckedNodePathSegment::Index(3),
                CheckedNodePathSegment::Operand(operand),
            ],
            ordinal: 0,
        };
        let identities = [nested(1), nested(2)];
        let index = PositionIndex(Box::from([0, 1]));
        let independent_equal = nested(1);
        let handle = index
            .handle_using(|position| {
                Ok::<_, std::convert::Infallible>(identities[position].cmp(&independent_equal))
            })
            .expect("comparison is infallible");
        let handle = handle.expect("nested identity is indexed");
        let distinct = index
            .handle_using(|position| {
                Ok::<_, std::convert::Infallible>(identities[position].cmp(&identities[1]))
            })
            .expect("comparison is infallible");
        let distinct = distinct.expect("second nested identity is indexed");

        assert_ne!(handle, distinct);
        let mut map = NodeIdMap::default();
        assert_eq!(map.insert(handle, "first"), None);
        assert_eq!(map.insert(distinct, "second"), None);
        assert_eq!(map.get(handle), Some(&"first"));
        assert_eq!(map.get(distinct), Some(&"second"));
    }
}
