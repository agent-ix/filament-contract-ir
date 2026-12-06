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
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// A compact handle for one row in an admitted package's node index.
///
/// Handles are local to the retained index that returned them. They carry no
/// structural identity; equality and hashing use the index domain and row.
#[derive(Clone)]
pub struct NodeHandle {
    owner: Arc<PositionIndex>,
    position: usize,
}

impl PartialEq for NodeHandle {
    #[implements("FR-038-AC-684")]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner) && self.position == other.position
    }
}

impl Eq for NodeHandle {}

impl Hash for NodeHandle {
    #[implements("FR-038-AC-684")]
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.owner).hash(state);
        self.position.hash(state);
    }
}

impl std::fmt::Debug for NodeHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NodeHandle")
            .field("position", &self.position)
            .finish_non_exhaustive()
    }
}

/// A map keyed by compact node handles rather than structural node identities.
///
/// Keep one map per admitted package; handles from different packages have
/// independent index domains.
#[derive(Debug)]
pub struct NodeIdMap<V> {
    values: HashMap<NodeHandle, V>,
}

impl<V> Default for NodeIdMap<V> {
    #[implements("FR-038-AC-684")]
    fn default() -> Self {
        Self {
            values: HashMap::new(),
        }
    }
}

impl<V> NodeIdMap<V> {
    /// Insert a value for `handle`, replacing and returning any existing value.
    #[implements("FR-038-AC-684")]
    pub fn insert(&mut self, handle: NodeHandle, value: V) -> Option<V> {
        self.values.insert(handle, value)
    }

    /// Borrow the value for `handle`, if present.
    #[implements("FR-038-AC-684")]
    pub fn get(&self, handle: NodeHandle) -> Option<&V> {
        self.values.get(&handle)
    }

    /// Mutably borrow the value for `handle`, if present.
    #[implements("FR-038-AC-684")]
    pub fn get_mut(&mut self, handle: NodeHandle) -> Option<&mut V> {
        self.values.get_mut(&handle)
    }

    /// Remove and return the value for `handle`, if present.
    #[implements("FR-038-AC-684")]
    pub fn remove(&mut self, handle: NodeHandle) -> Option<V> {
        self.values.remove(&handle)
    }

    /// The number of stored handles.
    #[implements("FR-038-AC-684")]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// Whether the map contains no handles.
    #[implements("FR-038-AC-684")]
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
    /// probes intern to one handle. The callback receives the borrowed row ID,
    /// avoiding a second row lookup and allowing caller-owned funding.
    #[implements("FR-038-AC-684")]
    pub(in crate::checked_package) fn handle_using<'a, E>(
        self: &Arc<Self>,
        mut id_at: impl FnMut(usize) -> &'a CheckedNodeId,
        mut compare_at: impl FnMut(&CheckedNodeId) -> Result<Ordering, E>,
    ) -> Result<Option<NodeHandle>, E> {
        let (mut low, mut high) = (0, self.0.len());
        let mut found = None;
        while low < high {
            let mid = low + (high - low) / 2;
            let position = self.0[mid];
            match compare_at(id_at(position))? {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => {
                    found = Some(NodeHandle {
                        owner: Arc::clone(self),
                        position,
                    });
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
    use std::convert::Infallible;
    use std::sync::Arc;

    fn id(name: &str) -> CheckedNodeId {
        CheckedNodeId {
            package: "p".into(),
            path: vec![CheckedNodePathSegment::Name(name.into())],
            ordinal: 0,
        }
    }

    fn independent_id(id: &CheckedNodeId) -> CheckedNodeId {
        CheckedNodeId {
            package: Arc::clone(&id.package),
            path: id
                .path
                .iter()
                .map(|segment| match segment {
                    CheckedNodePathSegment::Node(child) => {
                        CheckedNodePathSegment::Node(Arc::new(independent_id(child)))
                    }
                    other => other.clone(),
                })
                .collect(),
            ordinal: id.ordinal,
        }
    }

    fn nested(operand: u64) -> CheckedNodeId {
        CheckedNodeId {
            package: "p".into(),
            path: vec![
                CheckedNodePathSegment::Name("outer".into()),
                CheckedNodePathSegment::Node(Arc::new(id("child"))),
                CheckedNodePathSegment::Index(3),
                CheckedNodePathSegment::Operand(operand),
            ],
            ordinal: 0,
        }
    }

    /// The public lookup returns the graph row, even when sorted slot differs,
    /// and distinguishes found, distinct and absent borrowed identities.
    #[trace("TC-498", "FR-038-AC-684")]
    #[test]
    fn public_lookup_returns_row_handle_and_none_for_missing_identity() {
        let package = crate::checked_package::v2::composite_operands::tests::package();
        let (sorted_slot, row_position) = package
            .node_positions_ascending()
            .enumerate()
            .find(|(slot, position)| *slot != *position)
            .expect("fixture has a row whose sorted slot differs from its graph position");
        let probe = package
            .node_ids_ascending()
            .nth(sorted_slot)
            .expect("the selected indexed row has an identity");
        let independently_built = independent_id(probe);
        let handle = package
            .find_handle_using(|candidate| Ok::<_, Infallible>(candidate.cmp(probe)))
            .expect("funded comparison succeeds")
            .expect("existing identity returns a handle");
        let equal = package
            .find_handle_using(|candidate| Ok::<_, Infallible>(candidate.cmp(&independently_built)))
            .expect("funded comparison succeeds")
            .expect("independently built equal identity returns a handle");
        let distinct_probe = package
            .node_ids_ascending()
            .nth((sorted_slot + 1) % package.node_positions_ascending().count())
            .expect("a distinct fixture identity");
        let distinct = package
            .find_handle_using(|candidate| Ok::<_, Infallible>(candidate.cmp(distinct_probe)))
            .expect("funded comparison succeeds")
            .expect("distinct identity returns a handle");
        let missing = CheckedNodeId {
            package: Arc::clone(&probe.package),
            path: vec![CheckedNodePathSegment::Name("not-in-fixture".into())],
            ordinal: 0,
        };
        let absent = package
            .find_handle_using(|candidate| Ok::<_, Infallible>(candidate.cmp(&missing)))
            .expect("funded comparison succeeds");

        assert_eq!(handle.position, row_position);
        assert_eq!(handle, equal);
        assert_ne!(handle, distinct);
        assert_eq!(absent, None);
    }

    /// One successful funded comparison followed by denial proves that a later
    /// denied charge does not invoke the borrowed structural comparator.
    #[trace("TC-498", "FR-038-AC-684")]
    #[test]
    fn denied_funding_precedes_each_borrowed_comparison() {
        let package = crate::checked_package::v2::composite_operands::tests::package();
        let probe = package
            .node_ids_ascending()
            .next()
            .expect("fixture has at least one identity");
        let mut charges = 0;
        let mut comparisons = 0;
        let mut remaining = 1;

        let result = package.find_handle_using(|candidate| {
            charges += 1;
            if remaining == 0 {
                return Err("denied");
            }
            remaining -= 1;
            comparisons += 1;
            Ok(candidate.cmp(probe))
        });

        assert_eq!(result, Err("denied"));
        assert_eq!(charges, 2);
        assert_eq!(comparisons, 1);
    }

    /// Handle equality includes the retained index domain: clones share it,
    /// while a second admission of identical content cannot cross-hit a map.
    #[trace("TC-498", "FR-038-AC-684")]
    #[test]
    fn handle_maps_isolate_independent_package_admissions() {
        let package = crate::checked_package::v2::composite_operands::tests::package();
        let clone = package.clone();
        let independent = crate::checked_package::v2::composite_operands::tests::package();
        let probe = package
            .node_ids_ascending()
            .next()
            .expect("fixture has at least one identity");
        let handle = package
            .find_handle_using(|candidate| Ok::<_, Infallible>(candidate.cmp(probe)))
            .expect("comparison succeeds")
            .expect("original package identity exists");
        let cloned_handle = clone
            .find_handle_using(|candidate| Ok::<_, Infallible>(candidate.cmp(probe)))
            .expect("comparison succeeds")
            .expect("cloned package identity exists");
        let foreign_handle = independent
            .find_handle_using(|candidate| Ok::<_, Infallible>(candidate.cmp(probe)))
            .expect("comparison succeeds")
            .expect("same identity exists after independent admission");

        assert_eq!(handle, cloned_handle);
        assert_ne!(handle, foreign_handle);
        let mut values = NodeIdMap::default();
        values.insert(handle, "original");
        assert_eq!(values.get(cloned_handle), Some(&"original"));
        assert_eq!(values.get(foreign_handle), None);
    }

    /// Nested and mixed path segments remain structurally ordered while the
    /// index returns graph rows and maps use only package-local handles.
    #[trace("TC-498", "FR-038-AC-684")]
    #[test]
    fn nested_mixed_paths_resolve_stable_handle_keys() {
        let identities = [nested(2), nested(3), nested(1)];
        let index = Arc::new(PositionIndex(Box::from([2, 0, 1])));
        let equal_probe = nested(2);
        let first = index
            .handle_using(
                |position| &identities[position],
                |candidate| Ok::<_, Infallible>(candidate.cmp(&equal_probe)),
            )
            .expect("comparison succeeds")
            .expect("equal nested identity is indexed");
        let distinct_probe = nested(3);
        let second = index
            .handle_using(
                |position| &identities[position],
                |candidate| Ok::<_, Infallible>(candidate.cmp(&distinct_probe)),
            )
            .expect("comparison succeeds")
            .expect("distinct nested identity is indexed");

        assert_eq!(first.position, 0);
        assert_eq!(second.position, 1);
        assert_ne!(first, second);
        let mut values = NodeIdMap::default();
        values.insert(first.clone(), "first");
        values.insert(second.clone(), "second");
        assert_eq!(values.get(first), Some(&"first"));
        assert_eq!(values.get(second), Some(&"second"));
    }
}
