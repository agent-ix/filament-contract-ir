// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The identity-row half of the source timed-model join (contract-ir FR-374)
//! and the operation-body coverage check (FR-375): every fact of a clock
//! place's row, a parameter constraint or reset, and the `operation_bodies`
//! carrier that only the producer's identity rows show.

// Refusals carry the kernel `Stop` and their diagnostics inline, so a
// caller receives the original stop without a further allocation.
#![allow(clippy::result_large_err)]

use std::collections::BTreeMap;

use super::exact_projection::{
    SelectedSourceRecordRow, SelectedSourceTupleRow, SelectedSourceUnionRow,
};
use super::source_object::{
    NATIVE_CLOCK, SelectedClockCollectionLayer, SelectedSourceObjectError,
    SelectedSourceObjectErrorCode, SelectedSourceObjectMember, SelectedSourceObjectRow,
    is_source_declared_object_type,
};
use super::source_rendering::{self as rendering, Rendered, TypeGraph};
use super::{
    CheckedFrameModification, CheckedNodeId, CheckedNodeKind, CheckedPackageV2, CheckedTerm,
    TimedModelForm,
};
use crate::checked_package::shared::{CheckedPackageRefusalLocation, JsonPointer};
use filament_exact::{Bounds, PhysicalStop, Stop, StorageBudget, StorageLease};

/// The identity rows of the native records, tuples and unions of one identity
/// file, borrowed (FR-374 "Inputs").
#[derive(Clone, Copy, Debug)]
pub struct SelectedSourceClockRows<'r> {
    /// The source record rows.
    pub records: &'r [SelectedSourceRecordRow],
    /// The source tuple rows.
    pub tuples: &'r [SelectedSourceTupleRow],
    /// The source union rows.
    pub unions: &'r [SelectedSourceUnionRow],
}

impl SelectedSourceClockRows<'static> {
    /// No record, tuple or union row: for a package whose identity file holds
    /// none.
    pub const EMPTY: Self = Self {
        records: &[],
        tuples: &[],
        unions: &[],
    };
}

impl TypeGraph for CheckedPackageV2 {
    fn kind(&self, position: usize) -> Option<CheckedNodeKind> {
        self.kinds.get(position).copied()
    }
    fn owner(&self, position: usize) -> Option<&super::CheckedNodeOwner> {
        self.resolved_graph().nodes.get(position)?.owner.as_ref()
    }
    fn declaration(&self, position: usize) -> Option<&super::CheckedDeclaration> {
        self.resolved_graph()
            .nodes
            .get(position)?
            .declaration
            .as_ref()
    }
    fn dependencies(&self, position: usize) -> &[CheckedNodeId] {
        self.resolved_graph()
            .nodes
            .get(position)
            .map_or(&[][..], |node| &node.dependencies)
    }
    fn body(&self, position: usize) -> Option<&CheckedTerm> {
        self.term_at(position)
    }
    fn locate(&self, id: &CheckedNodeId) -> Option<usize> {
        self.position_of(id)
    }
    fn size(&self) -> usize {
        self.resolved_graph().nodes.len()
    }
}

type Failure = SelectedSourceObjectError;

/// Failure from the bounded clock join: package validation refusal or kernel stop.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum BoundedJoinError {
    Refused(Failure),
    Stopped(Stop),
}

fn refuse(code: SelectedSourceObjectErrorCode, pointer: JsonPointer) -> Failure {
    SelectedSourceObjectError {
        code,
        locus: Some(CheckedPackageRefusalLocation {
            path: Some(pointer),
            source_region: None,
        }),
        stop: None,
    }
}

fn node_pointer(position: usize) -> JsonPointer {
    JsonPointer::root()
        .key("semantic_graph")
        .key("nodes")
        .index(position)
}

fn members(term: &CheckedTerm) -> &[CheckedTerm] {
    match term {
        CheckedTerm::Aggregate { members, .. } => members,
        CheckedTerm::OperationAnchorBody(body) => &body.members,
        _ => &[],
    }
}

fn bound(term: &CheckedTerm, index: usize) -> Option<&CheckedTerm> {
    match members(term).get(index)? {
        CheckedTerm::Binding { value, .. } => Some(value),
        _ => None,
    }
}

fn text(term: Option<&CheckedTerm>) -> Option<&str> {
    match term? {
        CheckedTerm::Literal { value, .. } => value.as_str(),
        _ => None,
    }
}

fn target(term: Option<&CheckedTerm>) -> Option<&CheckedNodeId> {
    match term? {
        CheckedTerm::Reference { target } => Some(target),
        _ => None,
    }
}

/// One position of a tuple or of a union payload: a data position (its type
/// node) or a clock position (its rendering and collection layers).
#[derive(Clone, Copy)]
struct Position<'r> {
    type_node: Option<&'r CheckedNodeId>,
    member_type: Option<&'r str>,
    collections: &'r [SelectedClockCollectionLayer],
}

/// Where the bounds of the `slot` steps after the current row come from.
#[derive(Clone, Copy)]
enum Slots<'r> {
    None,
    Layers(&'r [SelectedClockCollectionLayer]),
    Node(usize),
}

/// The identity-row join of every source timed model and operation body
/// coverage; the first failure is reported.
pub(super) fn join(
    package: &CheckedPackageV2,
    joined: &BTreeMap<usize, SelectedSourceObjectRow>,
    clock: SelectedSourceClockRows<'_>,
) -> Result<(), Failure> {
    join_with_bounds(package, joined, clock, None)
}

fn stopped(stop: Stop) -> Failure {
    SelectedSourceObjectError {
        code: SelectedSourceObjectErrorCode::Stopped,
        locus: None,
        stop: Some(stop),
    }
}

fn poll(bounds: Option<&Bounds>) -> Result<(), Failure> {
    if let Some(bounds) = bounds {
        bounds.poll().map_err(stopped)?;
    }
    Ok(())
}

fn join_with_bounds(
    package: &CheckedPackageV2,
    joined: &BTreeMap<usize, SelectedSourceObjectRow>,
    clock: SelectedSourceClockRows<'_>,
    bounds: Option<&Bounds>,
) -> Result<(), Failure> {
    join_places(package, joined, clock, bounds)?;
    join_parameters(package, joined, bounds)?;
    check_coverage(package, joined, bounds)
}

/// The bounded sibling of [`join`]. It polls while accounting the graph and
/// identity-row extent, reserves the join's temporary workspace up front, and
/// keeps a kernel stop distinct from source-object validation refusal.
pub(super) fn join_bounded(
    package: &CheckedPackageV2,
    joined: &BTreeMap<usize, SelectedSourceObjectRow>,
    clock: SelectedSourceClockRows<'_>,
    bounds: &Bounds,
    storage: &StorageBudget,
) -> Result<(), BoundedJoinError> {
    bounds.poll().map_err(BoundedJoinError::Stopped)?;
    let graph = package.resolved_graph();
    let mut scratch_items = graph.nodes.len();
    let mut product_items = 0_usize;
    for _ in &graph.nodes {
        bounds.poll().map_err(BoundedJoinError::Stopped)?;
    }
    for (position, _) in graph.nodes.iter().enumerate() {
        bounds.poll().map_err(BoundedJoinError::Stopped)?;
        if package.kinds.get(position) != Some(&CheckedNodeKind::TimedModel(TimedModelForm::Place))
        {
            continue;
        }
        let Some(body) = package.term_at(position) else {
            continue;
        };
        for _ in bound(body, 1).map(members).unwrap_or_default() {
            bounds.poll().map_err(BoundedJoinError::Stopped)?;
            scratch_items = scratch_items.saturating_add(1);
        }
        for _ in bound(body, 2).map(members).unwrap_or_default() {
            bounds.poll().map_err(BoundedJoinError::Stopped)?;
            scratch_items = scratch_items.saturating_add(1);
        }
    }
    for row in joined.values() {
        bounds.poll().map_err(BoundedJoinError::Stopped)?;
        scratch_items = scratch_items
            .saturating_add(row.members.len())
            .saturating_add(row.operations.len())
            .saturating_add(row.supertypes.len());
        for _ in &row.members {
            bounds.poll().map_err(BoundedJoinError::Stopped)?;
        }
        for _ in &row.operations {
            bounds.poll().map_err(BoundedJoinError::Stopped)?;
        }
        for _ in &row.supertypes {
            bounds.poll().map_err(BoundedJoinError::Stopped)?;
        }
    }
    for row in clock.records {
        bounds.poll().map_err(BoundedJoinError::Stopped)?;
        scratch_items = scratch_items.saturating_add(row.members.len());
        for _ in &row.members {
            bounds.poll().map_err(BoundedJoinError::Stopped)?;
        }
    }
    for row in clock.tuples {
        bounds.poll().map_err(BoundedJoinError::Stopped)?;
        scratch_items = scratch_items.saturating_add(row.positions.len());
        product_items = product_items.saturating_add(row.positions.len());
        for _ in &row.positions {
            bounds.poll().map_err(BoundedJoinError::Stopped)?;
        }
    }
    for row in clock.unions {
        bounds.poll().map_err(BoundedJoinError::Stopped)?;
        scratch_items = scratch_items.saturating_add(row.members.len());
        for member in &row.members {
            bounds.poll().map_err(BoundedJoinError::Stopped)?;
            let member_product_items = member
                .payload_nodes
                .len()
                .saturating_add(member.clock_payload.len());
            scratch_items = scratch_items.saturating_add(member_product_items);
            product_items = product_items.saturating_add(member_product_items);
            for _ in &member.payload_nodes {
                bounds.poll().map_err(BoundedJoinError::Stopped)?;
            }
            for _ in &member.clock_payload {
                bounds.poll().map_err(BoundedJoinError::Stopped)?;
            }
        }
    }
    // Product parsing can keep prior/product vectors alive alongside the
    // payload-position, rendering-parts and text vectors. Reserve four
    // complete candidate extents in addition to the input-row census above.
    scratch_items = scratch_items.saturating_add(product_items.saturating_mul(4));
    let requested = (scratch_items as u128)
        .saturating_mul(std::mem::size_of::<Position<'_>>() as u128)
        .saturating_add(
            (joined.len() as u128)
                .saturating_mul(std::mem::size_of::<(usize, SelectedSourceObjectRow)>() as u128),
        );
    let bytes = u64::try_from(requested).map_err(|_| {
        BoundedJoinError::Stopped(Stop::Physical(PhysicalStop::Capacity {
            requested: filament_exact::Needed::from_size(requested),
        }))
    })?;
    let _scratch: StorageLease = storage.reserve(bytes).map_err(BoundedJoinError::Stopped)?;
    bounds.poll().map_err(BoundedJoinError::Stopped)?;
    match join_with_bounds(package, joined, clock, Some(bounds)) {
        Ok(()) => {}
        Err(error) if error.stop.is_some() => {
            return Err(BoundedJoinError::Stopped(
                error.stop.expect("checked above"),
            ));
        }
        Err(error) => return Err(BoundedJoinError::Refused(error)),
    }
    bounds.poll().map_err(BoundedJoinError::Stopped)
}

#[ix_trace_rs::string_edge]
fn join_places(
    package: &CheckedPackageV2,
    joined: &BTreeMap<usize, SelectedSourceObjectRow>,
    clock: SelectedSourceClockRows<'_>,
    bounds: Option<&Bounds>,
) -> Result<(), Failure> {
    let graph = package.resolved_graph();
    for (position, node) in graph.nodes.iter().enumerate() {
        poll(bounds)?;
        if package.kinds.get(position) != Some(&CheckedNodeKind::TimedModel(TimedModelForm::Place))
        {
            continue;
        }
        let Some(body) = package.term_at(position) else {
            continue;
        };
        let Some(root) = target(bound(body, 0)).and_then(|id| package.position_of(id)) else {
            continue;
        };
        let (Some(root_node), Some(root_kind)) = (graph.nodes.get(root), package.kinds.get(root))
        else {
            continue;
        };
        if !is_source_declared_object_type(root_node, *root_kind) {
            continue;
        }
        let Some(super::CheckedNodeOwner::Source { identity, .. }) = root_node.owner.as_ref()
        else {
            continue;
        };
        let steps = bound(body, 1).map(members).unwrap_or_default();
        let rows = bound(body, 2).map(members).unwrap_or_default();
        let _ = node;
        let mut slots = Slots::None;
        let mut depth = 0_usize;
        let mut product: Option<Vec<Position<'_>>> = None;
        for (index, (step, row)) in steps.iter().zip(rows).enumerate() {
            poll(bounds)?;
            let at = || {
                node_pointer(position)
                    .key("body")
                    .key("members")
                    .index(2)
                    .key("value")
                    .key("members")
                    .index(index)
            };
            let bad = || refuse(SelectedSourceObjectErrorCode::MalformedClockPlace, at());
            let declaring = text(bound(row, 1)).unwrap_or_default();
            let member_type = text(bound(row, 3)).unwrap_or_default();
            let kind = text(bound(step, 0)).unwrap_or_default();
            let previous_product = product.take();
            match kind {
                "slot" => {
                    depth += 1;
                }
                "field" | "tuple" | "union" => {
                    depth = 0;
                    slots = Slots::None;
                    let name = text(bound(step, 1)).unwrap_or_default();
                    let ordinal = match bound(step, 1) {
                        Some(CheckedTerm::Literal { value, .. }) => value.as_u64(),
                        _ => None,
                    };
                    match kind {
                        "field" => {
                            let Some(declared) = rendering::declaration_node(
                                package,
                                identity,
                                declaring,
                                rendering::DeclaringStep::Field,
                            ) else {
                                continue;
                            };
                            if let Some((_, target)) =
                                rendering::binding_of(package, declared, name)
                            {
                                // The strict read compared the row's type; the
                                // collections under it are read layer by layer.
                                slots =
                                    package.position_of(target).map_or(Slots::None, Slots::Node);
                            } else {
                                let Some(entry) =
                                    clock_entry(package, joined, clock, declared, name, bounds)?
                                else {
                                    return Err(bad());
                                };
                                if entry.type_node.is_some()
                                    || entry.member_type.as_deref() != Some(member_type)
                                {
                                    return Err(bad());
                                }
                                slots = Slots::Layers(entry.collections);
                            }
                        }
                        "tuple" => {
                            let positions = match &previous_product {
                                Some(positions) if declaring.starts_with('(') => positions.clone(),
                                _ => {
                                    let Some(declared) = rendering::declaration_node(
                                        package,
                                        identity,
                                        declaring,
                                        rendering::DeclaringStep::Tuple,
                                    ) else {
                                        continue;
                                    };
                                    let Some(row) = tuple_row(package, clock, declared, bounds)?
                                    else {
                                        return Err(bad());
                                    };
                                    let mut positions = Vec::with_capacity(row.positions.len());
                                    for position in &row.positions {
                                        poll(bounds)?;
                                        positions.push(Position {
                                            type_node: position.type_node.as_ref(),
                                            member_type: position.member_type.as_deref(),
                                            collections: &position.collections,
                                        });
                                    }
                                    positions
                                }
                            };
                            let Some(found) = ordinal
                                .and_then(|ordinal| usize::try_from(ordinal).ok())
                                .and_then(|ordinal| positions.get(ordinal))
                            else {
                                return Err(bad());
                            };
                            if !position_matches(package, found, member_type, bounds)? {
                                return Err(bad());
                            }
                            slots = slots_of(package, found);
                        }
                        _ => {
                            let Some(declared) = rendering::declaration_node(
                                package,
                                identity,
                                declaring,
                                rendering::DeclaringStep::Union,
                            ) else {
                                continue;
                            };
                            let Some(row) = union_row(package, clock, declared, bounds)? else {
                                return Err(bad());
                            };
                            let mut selected_member = None;
                            for member in &row.members {
                                poll(bounds)?;
                                if member.member.identifier() == name {
                                    selected_member = Some(member);
                                    break;
                                }
                            }
                            let Some(member) = selected_member else {
                                return Err(bad());
                            };
                            let positions = payload_positions(member, bounds)?;
                            if positions.is_empty() {
                                return Err(bad());
                            }
                            let mut parts = Vec::with_capacity(positions.len());
                            for position in &positions {
                                poll(bounds)?;
                                parts.push(position_rendering(package, position, bounds)?);
                            }
                            let mut unknown = false;
                            for part in &parts {
                                poll(bounds)?;
                                unknown |= part == &Rendered::Unknown;
                            }
                            let mut interim = false;
                            for part in &parts {
                                poll(bounds)?;
                                interim |= part == &Rendered::Interim;
                            }
                            let agrees = if unknown {
                                false
                            } else if parts.len() > 1 && interim {
                                // Only a product's whole text may skip a part
                                // FSpec FR-789 gives no rendering yet.
                                true
                            } else {
                                let mut texts = Vec::with_capacity(parts.len());
                                for part in &parts {
                                    poll(bounds)?;
                                    if let Rendered::Known(text) = part {
                                        texts.push(text.as_str());
                                    }
                                }
                                match (parts.len(), texts.as_slice()) {
                                    (1, [only]) => *only == member_type,
                                    (1, _) => false,
                                    (_, many) => format!("({})", many.join(", ")) == member_type,
                                }
                            };
                            if !agrees {
                                return Err(bad());
                            }
                            if let [only] = positions.as_slice() {
                                slots = slots_of(package, only);
                            }
                            product = Some(positions);
                        }
                    }
                }
                _ => continue,
            }
            let next_is_slot = steps
                .get(index + 1)
                .is_some_and(|next| text(bound(next, 0)) == Some("slot"));
            if next_is_slot {
                let collection = text(bound(row, 4)).unwrap_or_default();
                let minimum = text(bound(row, 5)).unwrap_or_default();
                let maximum = text(bound(row, 6)).unwrap_or_default();
                let fits = match slots {
                    // A slot needs a collection layer to check against.
                    Slots::None => false,
                    Slots::Layers(layers) => layers.get(depth).is_some_and(|layer| {
                        layer.kind.as_ref() == collection
                            && layer.minimum.as_ref() == minimum
                            && layer.maximum.as_ref() == maximum
                    }),
                    Slots::Node(node) => rendering::collection_layer(package, node, depth)
                        .is_some_and(|layer| layer == (collection, minimum, maximum)),
                };
                if !fits {
                    return Err(bad());
                }
            }
        }
    }
    Ok(())
}

/// The clock entry of the type at `declared`: an object type's row member or
/// a record row's member named `name`.
fn clock_entry<'r>(
    package: &CheckedPackageV2,
    joined: &'r BTreeMap<usize, SelectedSourceObjectRow>,
    clock: SelectedSourceClockRows<'r>,
    declared: usize,
    name: &str,
    bounds: Option<&Bounds>,
) -> Result<Option<EntryRef<'r>>, Failure> {
    if let Some(row) = joined.get(&declared) {
        for member in &row.members {
            poll(bounds)?;
            if member.name.as_ref() == name {
                return Ok(Some(EntryRef::from_member(member)));
            }
        }
        return Ok(None);
    }
    let Some(id) = package
        .resolved_graph()
        .nodes
        .get(declared)
        .map(|node| &node.node_id)
    else {
        return Ok(None);
    };
    for row in clock.records {
        poll(bounds)?;
        if &row.structural_node == id {
            for member in &row.members {
                poll(bounds)?;
                if member.admitted_name.as_ref() == name {
                    return Ok(Some(EntryRef {
                        type_node: member.type_node.as_ref(),
                        member_type: member.member_type.clone(),
                        collections: &member.collections,
                    }));
                }
            }
        }
    }
    Ok(None)
}

struct EntryRef<'r> {
    type_node: Option<&'r CheckedNodeId>,
    member_type: Option<Box<str>>,
    collections: &'r [SelectedClockCollectionLayer],
}

impl<'r> EntryRef<'r> {
    fn from_member(member: &'r SelectedSourceObjectMember) -> Self {
        Self {
            type_node: member.type_node.as_ref(),
            member_type: member.member_type.clone(),
            collections: &member.collections,
        }
    }
}

fn tuple_row<'r>(
    package: &CheckedPackageV2,
    clock: SelectedSourceClockRows<'r>,
    declared: usize,
    bounds: Option<&Bounds>,
) -> Result<Option<&'r SelectedSourceTupleRow>, Failure> {
    let Some(id) = package
        .resolved_graph()
        .nodes
        .get(declared)
        .map(|node| &node.node_id)
    else {
        return Ok(None);
    };
    for row in clock.tuples {
        poll(bounds)?;
        if &row.structural_node == id {
            return Ok(Some(row));
        }
    }
    Ok(None)
}

fn union_row<'r>(
    package: &CheckedPackageV2,
    clock: SelectedSourceClockRows<'r>,
    declared: usize,
    bounds: Option<&Bounds>,
) -> Result<Option<&'r SelectedSourceUnionRow>, Failure> {
    let Some(id) = package
        .resolved_graph()
        .nodes
        .get(declared)
        .map(|node| &node.node_id)
    else {
        return Ok(None);
    };
    for row in clock.unions {
        poll(bounds)?;
        if &row.structural_node == id {
            return Ok(Some(row));
        }
    }
    Ok(None)
}

/// The payload positions of a union member by ordinal: its clock positions at
/// their ordinals and its data positions in the others, in order.
fn payload_positions<'r>(
    member: &'r super::exact_projection::SelectedUnionMemberRow,
    bounds: Option<&Bounds>,
) -> Result<Vec<Position<'r>>, Failure> {
    let total = member.payload_nodes.len() + member.clock_payload.len();
    let mut data = member.payload_nodes.iter();
    let mut positions = Vec::with_capacity(total);
    for ordinal in 0..total {
        poll(bounds)?;
        let mut clock_position = None;
        for entry in &member.clock_payload {
            poll(bounds)?;
            if usize::try_from(entry.ordinal) == Ok(ordinal) {
                clock_position = Some(entry);
                break;
            }
        }
        positions.push(match clock_position {
            Some(entry) => Position {
                type_node: None,
                member_type: Some(&entry.member_type),
                collections: &entry.collections,
            },
            None => Position {
                type_node: data.next(),
                member_type: None,
                collections: &[],
            },
        });
    }
    Ok(positions)
}

/// A position's rendering: a clock position's own, a data position's from its
/// type node.
fn position_rendering(
    package: &CheckedPackageV2,
    position: &Position<'_>,
    bounds: Option<&Bounds>,
) -> Result<Rendered, Failure> {
    Ok(match (position.member_type, position.type_node) {
        (Some(rendered), None) => Rendered::Known(rendered.to_owned()),
        (None, Some(node)) => match package.position_of(node) {
            Some(at) => rendering::render(package, at, &mut || poll(bounds))?,
            None => Rendered::Unknown,
        },
        _ => Rendered::Unknown,
    })
}

fn position_matches(
    package: &CheckedPackageV2,
    position: &Position<'_>,
    member_type: &str,
    bounds: Option<&Bounds>,
) -> Result<bool, Failure> {
    Ok(match position_rendering(package, position, bounds)? {
        Rendered::Known(rendered) => rendered == member_type,
        // A range, a text bound or a quantity can never hold a Clock.
        Rendered::Interim | Rendered::Unknown => false,
    })
}

fn slots_of<'r>(package: &CheckedPackageV2, position: &Position<'r>) -> Slots<'r> {
    match (position.member_type, position.type_node) {
        (Some(_), None) => Slots::Layers(position.collections),
        (None, Some(node)) => package.position_of(node).map_or(Slots::None, Slots::Node),
        _ => Slots::None,
    }
}

/// The `Clock` parameters of an operation, and whether a row lists it: the
/// root row's entry, or the nearest supertype's in `supertypes` order.
#[ix_trace_rs::string_edge]
fn operation_entry<'r>(
    package: &CheckedPackageV2,
    joined: &'r BTreeMap<usize, SelectedSourceObjectRow>,
    root: usize,
    operation: &str,
    bounds: Option<&Bounds>,
) -> Result<Option<&'r [Box<str>]>, Failure> {
    let mut seen = std::collections::BTreeSet::new();
    let mut queue = std::collections::VecDeque::from([root]);
    while let Some(position) = queue.pop_front() {
        poll(bounds)?;
        if !seen.insert(position) {
            continue;
        }
        let Some(row) = joined.get(&position) else {
            return Ok(None);
        };
        for entry in &row.operations {
            poll(bounds)?;
            if entry
                .identity
                .strip_prefix(row.source_identity.as_ref())
                .and_then(|rest| rest.strip_prefix("::"))
                == Some(operation)
            {
                return Ok(Some(&entry.clock_parameters));
            }
        }
        for id in &row.supertypes {
            poll(bounds)?;
            if let Some(position) = package.position_of(id) {
                queue.push_back(position);
            }
        }
    }
    Ok(None)
}

fn join_parameters(
    package: &CheckedPackageV2,
    joined: &BTreeMap<usize, SelectedSourceObjectRow>,
    bounds: Option<&Bounds>,
) -> Result<(), Failure> {
    let graph = package.resolved_graph();
    for position in 0..graph.nodes.len() {
        poll(bounds)?;
        let is_reset = match package.kinds.get(position) {
            Some(CheckedNodeKind::TimedModel(TimedModelForm::Reset)) => true,
            Some(CheckedNodeKind::TimedModel(TimedModelForm::Constraint)) => false,
            _ => continue,
        };
        let Some(body) = package.term_at(position) else {
            continue;
        };
        if text(bound(body, 0)) != Some("parameter") {
            continue;
        }
        let Some(anchor) = target(bound(body, 1)).and_then(|id| package.position_of(id)) else {
            continue;
        };
        let Some(anchor_body) = package.term_at(anchor) else {
            continue;
        };
        let Some(root) = target(bound(anchor_body, 0)).and_then(|id| package.position_of(id))
        else {
            continue;
        };
        if !joined.contains_key(&root) {
            continue;
        }
        let operation = text(bound(anchor_body, 1)).unwrap_or_default();
        let parameter = text(bound(body, 2)).unwrap_or_default();
        let at_parameter = || {
            refuse(
                SelectedSourceObjectErrorCode::TimedNodeReference,
                node_pointer(position).key("body").key("members").index(2),
            )
        };
        let Some(clocks) = operation_entry(package, joined, root, operation, bounds)? else {
            return Err(at_parameter());
        };
        let mut has_parameter = false;
        for name in clocks {
            poll(bounds)?;
            if name.as_ref() == parameter {
                has_parameter = true;
                break;
            }
        }
        if !has_parameter {
            return Err(at_parameter());
        }
        if !is_reset {
            continue;
        }
        let root_id = &graph.nodes[root].node_id;
        let writes_clock = target(bound(anchor_body, 2))
            .and_then(|id| package.position_of(id))
            .and_then(|frame| package.term_at(frame))
            .map(|frame| match frame {
                CheckedTerm::Frame { modifies, .. } => {
                    let mut writes_clock = false;
                    for entry in modifies {
                        poll(bounds)?;
                        if let CheckedFrameModification::Field {
                            declaration, name, ..
                        } = entry
                        {
                            if declaration != root_id {
                                continue;
                            }
                            if let Some(row) = joined.get(&root) {
                                for member in &row.members {
                                    poll(bounds)?;
                                    if member.name.as_ref() == name.as_ref()
                                        && member.member_type.as_deref() == Some(NATIVE_CLOCK)
                                    {
                                        writes_clock = true;
                                        break;
                                    }
                                }
                            }
                        }
                        if writes_clock {
                            break;
                        }
                    }
                    Ok::<bool, Failure>(writes_clock)
                }
                _ => Ok(false),
            })
            .transpose()?
            .unwrap_or(false);
        if !writes_clock {
            return Err(refuse(
                SelectedSourceObjectErrorCode::TimedNodeReference,
                node_pointer(position)
                    .key("body")
                    .key("members")
                    .index(1)
                    .key("value")
                    .key("target"),
            ));
        }
    }
    Ok(())
}

/// FR-375: the `operation_bodies` carrier holds exactly one row for each
/// operation each source type's row lists, and no other row of a source type.
#[ix_trace_rs::string_edge]
fn check_coverage(
    package: &CheckedPackageV2,
    joined: &BTreeMap<usize, SelectedSourceObjectRow>,
    bounds: Option<&Bounds>,
) -> Result<(), Failure> {
    let Some(rows) = package.operation_body_rows() else {
        return Ok(());
    };
    let carrier = || JsonPointer::root().key("operation_bodies");
    let graph = package.resolved_graph();
    for (&position, row) in joined {
        poll(bounds)?;
        let id = &graph.nodes[position].node_id;
        for entry in &row.operations {
            poll(bounds)?;
            let Some(operation) = entry
                .identity
                .strip_prefix(row.source_identity.as_ref())
                .and_then(|rest| rest.strip_prefix("::"))
            else {
                continue;
            };
            let mut covered = false;
            for carried in rows {
                poll(bounds)?;
                if &carried.declaring == id && carried.operation.as_ref() == operation {
                    covered = true;
                    break;
                }
            }
            if !covered {
                return Err(refuse(
                    SelectedSourceObjectErrorCode::InvalidValue,
                    carrier(),
                ));
            }
        }
    }
    for (index, carried) in rows.iter().enumerate() {
        poll(bounds)?;
        let Some(position) = package.position_of(&carried.declaring) else {
            continue;
        };
        let Some(row) = joined.get(&position) else {
            continue;
        };
        let mut listed = false;
        for entry in &row.operations {
            poll(bounds)?;
            if entry
                .identity
                .strip_prefix(row.source_identity.as_ref())
                .and_then(|rest| rest.strip_prefix("::"))
                == Some(carried.operation.as_ref())
            {
                listed = true;
                break;
            }
        }
        if !listed {
            return Err(refuse(
                SelectedSourceObjectErrorCode::InvalidValue,
                carrier().index(index).key("operation"),
            ));
        }
    }
    Ok(())
}
