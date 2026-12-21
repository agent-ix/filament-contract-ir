//! Position indexes an admitted package retains: sorted exact-capacity slices
//! of row positions searched by binary search, each charged to the read's
//! budget before it is allocated.

use super::read_charge::{self, Site};
use super::{
    CheckedNodeId, CheckedOccurrenceRole, CheckedPackageWireV2, CheckedSemanticNodeV2,
    CheckedSourceMapEntry, NativeJoinBudget, PackageReadStage,
};
use crate::checked_package::common::ValidationFailure;
use filament_exact::{Bounds, PhysicalStop, Stop, StorageBudget, StorageLease};
use ix_trace_rs::implements;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

/// A compact handle for one row in an admitted package's node index.
///
/// The numeric range is unique to one retained node index. Handles contain no
/// structural identity and remain one word, including as map keys.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct NodeHandle(u64);

static NEXT_NODE_HANDLE: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct HandleNamespaceExhausted;

fn reserve_handle_range(next: &AtomicU64, count: usize) -> Result<u64, HandleNamespaceExhausted> {
    let count = u64::try_from(count).map_err(|_| HandleNamespaceExhausted)?;
    next.try_update(AtomicOrdering::Relaxed, AtomicOrdering::Relaxed, |base| {
        base.checked_add(count)
    })
    .map_err(|_| HandleNamespaceExhausted)
}

fn admitted_handle_range(count: usize) -> Result<u64, ValidationFailure> {
    reserve_handle_range(&NEXT_NODE_HANDLE, count).map_err(|_| {
        ValidationFailure::refused(
            crate::checked_package::shared::CheckedPackageRefusalCode::InvalidSemanticGraph,
            super::super::common::node_pointer(0),
        )
    })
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
pub(in crate::checked_package) struct PositionIndex {
    positions: Box<[usize]>,
    handle_base: u64,
}

impl PositionIndex {
    /// Resolve the identity represented by `compare_at` to its canonical row
    /// handle. The caller supplies every comparison so it can charge work
    /// before examining the corresponding row. The returned handle is the
    /// first row with an equal identity, making independently built equal
    /// probes intern to one handle. The callback receives the borrowed row ID,
    /// avoiding a second row lookup and allowing caller-owned bounding.
    #[implements("FR-038-AC-684")]
    pub(in crate::checked_package) fn handle_using<'a, E>(
        &self,
        mut id_at: impl FnMut(usize) -> &'a CheckedNodeId,
        mut compare_at: impl FnMut(&CheckedNodeId) -> Result<Ordering, E>,
    ) -> Result<Option<NodeHandle>, E> {
        let (mut low, mut high) = (0, self.positions.len());
        let mut found = None;
        while low < high {
            let mid = low + (high - low) / 2;
            let position = self.positions[mid];
            match compare_at(id_at(position))? {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => {
                    let offset = u64::try_from(position)
                        .expect("the admitted handle range covers every graph row");
                    found = Some(NodeHandle(
                        self.handle_base
                            .checked_add(offset)
                            .expect("the admitted handle range cannot overflow"),
                    ));
                    high = mid;
                }
            }
        }
        Ok(found)
    }

    /// A fallible lookup over this already-reserved immutable position table.
    /// The caller charges every comparison before inspecting a row key.
    #[implements("FR-038-AC-664")]
    pub(super) fn find_using<E>(
        &self,
        mut compare: impl FnMut(usize) -> Result<Ordering, E>,
    ) -> Result<Option<usize>, E> {
        let (mut low, mut high) = (0, self.positions.len());
        while low < high {
            let mid = low + (high - low) / 2;
            match compare(self.positions[mid])? {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => return Ok(Some(self.positions[mid])),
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
        handle_base: u64,
        mut order: impl FnMut(usize, usize) -> Ordering,
    ) -> Result<Self, ValidationFailure> {
        let positions = read_charge::with_capacity(budget, site, count)?;
        let mut positions: Vec<usize> = read_charge::keep(budget, positions);
        positions.extend(0..count);
        positions
            .sort_unstable_by(|left, right| order(*left, *right).then_with(|| left.cmp(right)));
        Ok(Self {
            positions: positions.into_boxed_slice(),
            handle_base,
        })
    }

    fn sorted_bounded(
        count: usize,
        handle_base: u64,
        bounds: &Bounds,
        storage: &StorageBudget,
        mut order: impl FnMut(usize, usize) -> Ordering,
    ) -> Result<(Self, StorageLease), Stop> {
        bounds.poll()?;
        let bytes = count
            .checked_mul(std::mem::size_of::<usize>())
            .ok_or(Stop::Physical(PhysicalStop::Allocation {
                requested_bytes: usize::MAX,
            }))?;
        let lease = storage.reserve(u64::try_from(bytes).map_err(|_| {
            Stop::Physical(PhysicalStop::Allocation {
                requested_bytes: bytes,
            })
        })?)?;
        let mut positions = Vec::new();
        positions
            .try_reserve_exact(count)
            .map_err(|_| Stop::Physical(PhysicalStop::Allocation {
                requested_bytes: bytes,
            }))?;
        positions.extend(0..count);
        let mut stop = None;
        positions.sort_unstable_by(|left, right| {
            if let Err(error) = bounds.poll() {
                stop.get_or_insert(error);
            }
            order(*left, *right).then_with(|| left.cmp(right))
        });
        if let Some(stop) = stop {
            return Err(stop);
        }
        Ok((
            Self {
                positions: positions.into_boxed_slice(),
                handle_base,
            },
            lease,
        ))
    }

    /// The first position whose row key equals the probe, where `compare`
    /// orders a position's row key against the probe.
    fn find(&self, compare: impl Fn(usize) -> Ordering) -> Option<usize> {
        let first = self
            .positions
            .partition_point(|&position| compare(position) == Ordering::Less);
        self.positions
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
        Self {
            positions: self
                .positions
                .iter()
                .copied()
                .filter(|&at| at != position)
                .collect(),
            handle_base: self.handle_base,
        }
    }

    /// The positions of the nodes in ascending node-id order.
    pub(in crate::checked_package) fn node_positions(&self) -> impl Iterator<Item = usize> + '_ {
        self.positions.iter().copied()
    }

    /// The identities of `nodes` in ascending order.
    pub(in crate::checked_package) fn node_ids<'n, Body>(
        &'n self,
        nodes: &'n [CheckedSemanticNodeV2<Body>],
    ) -> impl Iterator<Item = &'n CheckedNodeId> {
        self.positions
            .iter()
            .map(|&position| &nodes[position].node_id)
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
            .positions
            .partition_point(|&position| compare(position) == Ordering::Less);
        let rest = self.positions.get(first..).unwrap_or_default();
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
    let handle_base = admitted_handle_range(nodes.len())?;
    PositionIndex::sorted(budget, site, nodes.len(), handle_base, |left, right| {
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
    PositionIndex::sorted(budget, site, entries.len(), 0, |left, right| {
        let (left, right) = (&entries[left], &entries[right]);
        left.node_id
            .cmp(&right.node_id)
            .then_with(|| left.role.cmp(&right.role))
            .then_with(|| left.ordinal.cmp(&right.ordinal))
    })
}

/// The bounded source index, with its retained table charged directly to the
/// supplied storage owner.
pub(in crate::checked_package) fn source_index_bounded(
    entries: &[CheckedSourceMapEntry],
    bounds: &Bounds,
    storage: &StorageBudget,
) -> Result<(PositionIndex, StorageLease), Stop> {
    PositionIndex::sorted_bounded(entries.len(), 0, bounds, storage, |left, right| {
        let (left, right) = (&entries[left], &entries[right]);
        left.node_id
            .cmp(&right.node_id)
            .then_with(|| left.role.cmp(&right.role))
            .then_with(|| left.ordinal.cmp(&right.ordinal))
    })
}

#[cfg(test)]
mod identity_handle_tests {
    use super::{
        reserve_handle_range, AtomicOrdering, AtomicU64, HandleNamespaceExhausted, NodeHandle,
        NodeIdMap, PositionIndex,
    };
    use crate::checked_package::shared::{CheckedNodeId, CheckedNodePathSegment};
    use ix_trace_rs::trace;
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
            .expect("admitted comparison succeeds")
            .expect("existing identity returns a handle");
        let equal = package
            .find_handle_using(|candidate| Ok::<_, Infallible>(candidate.cmp(&independently_built)))
            .expect("admitted comparison succeeds")
            .expect("independently built equal identity returns a handle");
        let distinct_probe = package
            .node_ids_ascending()
            .nth((sorted_slot + 1) % package.node_positions_ascending().count())
            .expect("a distinct fixture identity");
        let distinct = package
            .find_handle_using(|candidate| Ok::<_, Infallible>(candidate.cmp(distinct_probe)))
            .expect("admitted comparison succeeds")
            .expect("distinct identity returns a handle");
        let missing = CheckedNodeId {
            package: Arc::clone(&probe.package),
            path: vec![CheckedNodePathSegment::Name("not-in-fixture".into())],
            ordinal: 0,
        };
        let absent = package
            .find_handle_using(|candidate| Ok::<_, Infallible>(candidate.cmp(&missing)))
            .expect("admitted comparison succeeds");

        assert_eq!(
            handle.0,
            package.node_index.handle_base + row_position as u64
        );
        assert_eq!(handle, equal);
        assert_ne!(handle, distinct);
        assert_eq!(absent, None);
    }

    /// One successful bounded comparison followed by denial proves that a later
    /// denied charge does not invoke the borrowed structural comparator.
    #[trace("TC-498", "FR-038-AC-684")]
    #[test]
    fn a_denial_precedes_each_borrowed_comparison() {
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
        let index = PositionIndex {
            positions: Box::from([2, 0, 1]),
            handle_base: 100,
        };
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

        assert_eq!(first.0, 100);
        assert_eq!(second.0, 101);
        assert_ne!(first, second);
        let mut values = NodeIdMap::default();
        values.insert(first, "first");
        values.insert(second, "second");
        assert_eq!(values.get(first), Some(&"first"));
        assert_eq!(values.get(second), Some(&"second"));
    }

    /// Numeric handle ranges never wrap or reuse an allocated value.
    #[trace("TC-498", "FR-038-AC-684")]
    #[test]
    fn exhausted_handle_namespace_is_typed_and_does_not_wrap() {
        let next = AtomicU64::new(u64::MAX - 1);

        assert_eq!(
            std::mem::size_of::<NodeHandle>(),
            std::mem::size_of::<u64>()
        );
        assert_eq!(reserve_handle_range(&next, 1), Ok(u64::MAX - 1));
        assert_eq!(
            reserve_handle_range(&next, 1),
            Err(HandleNamespaceExhausted)
        );
        assert_eq!(next.load(AtomicOrdering::Relaxed), u64::MAX);
        assert_eq!(
            reserve_handle_range(&next, 2),
            Err(HandleNamespaceExhausted)
        );
        assert_eq!(next.load(AtomicOrdering::Relaxed), u64::MAX);
    }
}
