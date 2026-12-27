//! Fixture helpers: indexes and admission of a package built by hand.

use super::*;

/// Construct fixture-owned vector storage through the public bounded owner.
pub(super) fn retained_vector<T>(items: Vec<T>) -> RetainedVector<T> {
    let bounds = crate::exact_fixture::bounds();
    let owner = crate::exact_fixture::storage();
    let bytes = read_charge::allocation_size::<T>(items.capacity()).unwrap();
    let lease = owner.reserve(bytes as u64).unwrap();
    let payload = native_join_storage::Leased::new((items, lease));
    filament_exact::StorageBox::admitted(payload, &bounds, &owner).unwrap()
}

/// The node index of a fixture package, charged to no one.
pub(super) fn retained_node_index(wire: &CheckedPackageWireV2) -> PositionIndex {
    let bounds = crate::exact_fixture::bounds();
    let storage = crate::exact_fixture::storage();
    let (index, _lease) = retained_index::node_index_bounded(wire, &bounds, &storage)
        .expect("unbounded fixture storage");
    index
}

/// The body rows of a fixture package, charged to no one.
pub(super) fn retained_body_rows(
    wire: &CheckedPackageWireV2,
) -> RetainedVector<body_location_read::BodyRow> {
    let bounds = crate::exact_fixture::bounds();
    let storage = crate::exact_fixture::storage();
    let mut cx = ReadContext::bounded(&bounds, &storage);
    let kinds = wire
        .semantic_graph
        .nodes
        .iter()
        .map(|node| {
            let tag = CheckedNodeTag::from_wire(&node.node_tag).expect("fixture node tag");
            CheckedNodeKind::decode(tag, &node.semantic_form).expect("fixture node kind")
        })
        .collect::<Vec<_>>();
    let rows =
        body_location_read::index_body_rows(wire, &retained_node_index(wire), &kinds, &mut cx)
            .expect("unbounded fixture storage");
    retained_vector(rows.iter().copied().collect())
}

/// The slot-holding nodes of a fixture package, charged to no one.
pub(super) fn retained_slot_positions(wire: &CheckedPackageWireV2) -> RetainedVector<usize> {
    let bounds = crate::exact_fixture::bounds();
    let storage = crate::exact_fixture::storage();
    let mut cx = ReadContext::bounded(&bounds, &storage);
    let graph = &wire.semantic_graph;
    let ids = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(position, node)| {
            let row = graph
                .operand_rows
                .get(position)
                .map_or(&[][..], Vec::as_slice);
            wire_identity(&node.node_id, row)
        })
        .collect::<Vec<_>>();
    let positions =
        graph_storage::index_slot_positions(ids.len(), |position| &ids[position], &mut cx)
            .expect("unbounded fixture storage");
    retained_vector(positions.iter().copied().collect())
}

/// The source index of a fixture package, charged to no one.
pub(super) fn retained_source_index(wire: &CheckedPackageWireV2) -> PositionIndex {
    let bounds = crate::exact_fixture::bounds();
    let storage = crate::exact_fixture::storage();
    let (index, _lease) = crate::checked_package::selected_population::source_index_bounded(
        &wire.source_map,
        &bounds,
        &storage,
    )
    .expect("unbounded fixture storage");
    index
}

impl CheckedPackageV2 {
    pub(super) fn retain_original_admission(self) -> Self {
        let bounds = crate::exact_fixture::bounds();
        let storage = crate::exact_fixture::storage();
        self.retain_admission(&mut ReadContext::bounded(&bounds, &storage))
            .expect("unlimited budget")
    }

    /// Rebuilds the retained indexes after a fixture changes the graph.
    pub(in crate::checked_package) fn reindex(&mut self) {
        self.node_index = Arc::new(retained_node_index(&self.wire));
        self.source_index = Arc::new(retained_source_index(&self.wire));
        self.body_rows = retained_body_rows(&self.wire);
        self.slot_positions = retained_slot_positions(&self.wire);
    }
}
