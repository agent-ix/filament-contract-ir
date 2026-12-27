// SPDX-License-Identifier: AGPL-3.0-or-later
//! Validation of the captured locations of function-body terms (FSpec FR-322).
//!
//! A function's body walk is computed from the admitted graph alone. The
//! captured `name`, `index` and path of a row are kept as the producer's
//! checker gave them and are checked against no derivation. A row writes its
//! path relative to the previous term of the same walk (`{up, down}`); the
//! reader rebuilds the paths in walk order, pairing the `k`-th visit at an
//! application with that application's row of rank `k`, and checks only that
//! each `up` fits the previous path and is the least one (FR-322-AC-510).

use super::checked_term_data::{
    CheckedBodyLocationOrigin, CheckedBodySemanticLocation, CheckedKeyOrdinal,
};
use super::dispatch_projection::{
    conflicting, data_site, fail, invalid, node_positions, position_of,
};
use super::protocol_locations::{refuse_missing_predecessor, validate_rows};
use super::stage_storage::{self, Path, ScratchVec};
use super::{
    CheckedBindingNameKind, CheckedNodeKind, CheckedPackageRefusalCause, CheckedPackageRefusalCode,
    CheckedPackageWireV2, CheckedTerm, ExpressionForm, ProtocolForm, ReadContext,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::CheckedNodeId;
use ix_trace_rs::implements;
#[cfg(test)]
use std::collections::BTreeMap;

const ARRAY: &str = "body_locations";
const NAMES: &str = "selected_function_names";

pub(super) fn is_protocol_reference(kind: CheckedNodeKind) -> bool {
    kind == CheckedNodeKind::Protocol(ProtocolForm::ProtocolReference)
}

pub(super) fn follows_location_node(kind: CheckedNodeKind) -> bool {
    kind.is_body_walk_node() || is_protocol_reference(kind)
}

/// A carrier's rank is independent of its captured occurrence order.
pub(super) fn row_rank(kind: CheckedNodeKind, row_index: usize, term_ordinal: u64) -> u64 {
    if is_protocol_reference(kind) {
        term_ordinal
    } else {
        super::use_location_walk::count(row_index)
    }
}

/// The body root and every descendant have the same package scope.
pub(super) fn in_body_scope(target: &CheckedNodeId, emitting: &str, owner: &str) -> bool {
    target.package.as_ref() == emitting || target.package.as_ref() == owner
}

#[implements("FSpec-FR-322-AC-678")]
#[implements("FR-038-AC-511", "FR-358-AC-12")]
fn selected_names<'w, Body>(
    wire: &'w CheckedPackageWireV2<Body>,
    index: &[(&CheckedNodeId, usize)],
    kinds: &[CheckedNodeKind],
    terms: &[CheckedTerm],
    cx: &mut ReadContext,
) -> Result<ScratchVec<Option<&'w str>>, ValidationFailure> {
    let Some(data) = &wire.checked_term_data else {
        return Ok(ScratchVec::default());
    };
    let at = Path::root().key("checked_term_data").key(NAMES);
    let mut eligible = storage_vec(cx, 0, at, 0)?;
    for table in &data.dispatch_tables {
        charge(cx, 0, at)?;
        for candidate in &table.candidates {
            for function in
                std::iter::once(&candidate.operation_body).chain(&candidate.effective_precondition)
            {
                charge(cx, 0, at)?;
                if function.package.as_ref() == wire.name.as_ref() {
                    continue;
                }
                if let Some(position) = position_of(index, function).filter(|&position| {
                    matches!(kinds.get(position), Some(CheckedNodeKind::Function(_)))
                        && terms.get(position).and_then(body_binding).is_some()
                }) {
                    storage_push(cx, 0, at, &mut eligible, position)?;
                }
            }
        }
    }
    eligible.sort_unstable();
    eligible.dedup();
    if eligible.is_empty() && data.selected_function_names.as_deref() == Some(&[]) {
        return Err(invalid(cx, 0, at));
    }
    let mut names = storage_vec(cx, 0, at, terms.len())?;
    names.resize(terms.len(), None);
    let mut previous = None;
    for (row_index, row) in data.selected_function_names.iter().flatten().enumerate() {
        let here = at.index(row_index);
        charge(cx, row_index, here)?;
        let Some(position) =
            position_of(index, &row.function).filter(|p| eligible.binary_search(p).is_ok())
        else {
            return Err(invalid(cx, row_index, here.key("function")));
        };
        let Some(slot) = names.get_mut(position) else {
            return Err(invalid(cx, row_index, here.key("function")));
        };
        if slot.replace(row.name.as_ref()).is_some() {
            return Err(conflicting(cx, row_index, here));
        }
        if previous.is_some_and(|function| function > &row.function) {
            return Err(invalid(cx, row_index, at));
        }
        previous = Some(&row.function);
        stage_storage::work(cx, &data_site(row_index, here.key("name")), 1)?;
        if row.name.is_empty() {
            return Err(fail(
                cx,
                row_index,
                CheckedPackageRefusalCode::MalformedWire,
                Some(CheckedPackageRefusalCause::InvalidValue),
                here.key("name"),
            ));
        }
    }
    if names.iter().filter(|name| name.is_some()).count() != eligible.len() {
        return Err(invalid(cx, 0, at));
    }
    Ok(names)
}

/// The control applications a body walk passes through without counting a term.
const WALKED_THROUGH: [&str; 3] = [
    "filament.op.control.let",
    "filament.op.control.if",
    "filament.op.control.case",
];

fn array_path() -> Path<'static> {
    Path::root().key("checked_term_data").key(ARRAY)
}

fn charge(cx: &mut ReadContext, row: usize, at: Path<'static>) -> Result<(), ValidationFailure> {
    stage_storage::work(cx, &data_site(row, at), 1)
}

#[implements("FR-038-AC-511", "FR-358-AC-12")]
fn storage_vec<T>(
    cx: &mut ReadContext,
    row: usize,
    at: Path<'static>,
    capacity: usize,
) -> Result<ScratchVec<T>, ValidationFailure> {
    stage_storage::vec(cx, &data_site(row, at), capacity)
}

#[implements("FR-038-AC-511", "FR-358-AC-12")]
fn storage_push<T>(
    cx: &mut ReadContext,
    row: usize,
    at: Path<'static>,
    items: &mut ScratchVec<T>,
    item: T,
) -> Result<(), ValidationFailure> {
    let (list, lease) = items.parts_mut();
    if list.len() == list.capacity() {
        let capacity = list
            .len()
            .saturating_add(1)
            .max(list.capacity().saturating_mul(2))
            .max(4);
        let bytes = super::read_charge::allocation_size::<T>(capacity)?;
        stage_storage::reserve_items::<T>(cx, &data_site(row, at), capacity)?;
        // The new block's lease replaces the old block's, released with it.
        let grown = cx.take_read_allocation(bytes as u64);
        list.reserve_exact(capacity - list.len());
        *lease = Some(grown);
    }
    list.push(item);
    Ok(())
}

/// One function's body walk: the node position of each term in visit order,
/// and how many terms the walk has at each application position.
#[derive(Default)]
struct Walk {
    order: ScratchVec<usize>,
    counts: ScratchVec<(usize, u64)>,
}

/// The `body` binding of a function node: `Some(target)` when the aggregate
/// body has one, where `target` is the node it references, if it references one.
pub(super) fn body_binding(term: &CheckedTerm) -> Option<Option<&CheckedNodeId>> {
    let CheckedTerm::Aggregate { members, .. } = term else {
        return None;
    };
    members.iter().find_map(|member| match member {
        CheckedTerm::Binding { name, value, .. } if name.kind() == CheckedBindingNameKind::Body => {
            Some(match value.as_ref() {
                CheckedTerm::Reference { target } => Some(target),
                _ => None,
            })
        }
        _ => None,
    })
}

/// Whether a visit of `kind`/`term` is a term of the walk.
#[implements("FR-038-AC-658")]
pub(super) fn is_term(kind: CheckedNodeKind, term: &CheckedTerm) -> bool {
    match (kind, term) {
        (
            CheckedNodeKind::Protocol(ProtocolForm::ProtocolReference),
            CheckedTerm::Reference { .. },
        ) => true,
        (CheckedNodeKind::Expression(ExpressionForm::Reference), _) => false,
        (CheckedNodeKind::Expression(_), CheckedTerm::Application { operation, .. }) => !operation
            .identity()
            .is_some_and(|identity| WALKED_THROUGH.contains(&identity)),
        (CheckedNodeKind::Expression(_), _) => true,
        _ => false,
    }
}

/// The graph a walk reads.
struct Graph<'a, 'w, Body> {
    wire: &'w CheckedPackageWireV2<Body>,
    kinds: &'a [CheckedNodeKind],
    terms: &'a [CheckedTerm],
    index: &'a [(&'w CheckedNodeId, usize)],
}

impl<Body> Graph<'_, '_, Body> {
    /// The positions of local expression and composite-value nodes `term`
    /// references, in the order a pre-order traversal meets them. Record and
    /// tuple aggregates expose their children without contributing a term.
    #[implements("FR-038-AC-511", "FR-358-AC-12")]
    fn expression_references(
        &self,
        term: &CheckedTerm,
        owner: &str,
        row: usize,
        cx: &mut ReadContext,
    ) -> Result<ScratchVec<usize>, ValidationFailure> {
        let mut found = storage_vec(cx, row, array_path(), 0)?;
        let mut stack = storage_vec(cx, row, array_path(), 1)?;
        storage_push(cx, row, array_path(), &mut stack, term)?;
        while let Some(next) = stack.pop() {
            match next {
                CheckedTerm::Reference { target } => {
                    if in_body_scope(target, &self.wire.name, owner) {
                        if let Some(position) = position_of(self.index, target) {
                            if self
                                .kinds
                                .get(position)
                                .copied()
                                .is_some_and(follows_location_node)
                            {
                                storage_push(cx, row, array_path(), &mut found, position)?;
                            }
                        }
                    }
                }
                CheckedTerm::Application { arguments, .. } => {
                    for child in arguments.iter().rev() {
                        storage_push(cx, row, array_path(), &mut stack, child)?;
                    }
                }
                CheckedTerm::Aggregate { members, .. } => {
                    for child in members.iter().rev() {
                        storage_push(cx, row, array_path(), &mut stack, child)?;
                    }
                }
                CheckedTerm::Binding { value, .. } => {
                    storage_push(cx, row, array_path(), &mut stack, value)?
                }
                _ => {}
            }
        }
        Ok(found)
    }

    /// Walk the body of the function at `function`. A node reached along two
    /// references is visited, and counted, twice.
    #[implements("FR-322-AC-539")]
    #[implements("FSpec-FR-322-AC-678")]
    #[implements("FR-038-AC-511", "FR-358-AC-12")]
    fn walk(
        &self,
        function: usize,
        row: usize,
        cx: &mut ReadContext,
    ) -> Result<Walk, ValidationFailure> {
        let mut walk = Walk::default();
        let Some(Some(start)) = self.terms.get(function).and_then(body_binding) else {
            return Ok(walk);
        };
        let owner = self.wire.semantic_graph.nodes[function]
            .node_id
            .package
            .as_ref();
        let Some(start) = in_body_scope(start, &self.wire.name, owner)
            .then(|| position_of(self.index, start))
            .flatten()
        else {
            return Ok(walk);
        };
        // The body binding is a reference leaf, but the walk follows it only
        // when it names an expression or a composite value. Function, type,
        // atomic value, and foreign targets terminate at the root just as
        // they do for references encountered below it.
        if !self
            .kinds
            .get(start)
            .copied()
            .is_some_and(follows_location_node)
        {
            return Ok(walk);
        }
        let mut pending = storage_vec(cx, row, array_path(), 1)?;
        storage_push(cx, row, array_path(), &mut pending, start)?;
        while let Some(position) = pending.pop() {
            charge(cx, row, array_path())?;
            let (Some(kind), Some(term)) = (self.kinds.get(position), self.terms.get(position))
            else {
                continue;
            };
            if is_term(*kind, term) {
                storage_push(cx, row, array_path(), &mut walk.order, position)?;
            }
            if is_protocol_reference(*kind) {
                continue;
            }
            let mut next = self.expression_references(term, owner, row, cx)?;
            charge_many(cx, row, next.len())?;
            next.reverse();
            for child in next {
                storage_push(cx, row, array_path(), &mut pending, child)?;
            }
        }
        let mut sorted = storage_vec(cx, row, array_path(), walk.order.len())?;
        for position in &walk.order {
            storage_push(cx, row, array_path(), &mut sorted, *position)?;
        }
        sorted.sort_unstable();
        for position in sorted {
            if walk
                .counts
                .last()
                .is_some_and(|(last, _)| *last == position)
            {
                walk.counts.last_mut().expect("last count exists").1 += 1;
            } else {
                storage_push(cx, row, array_path(), &mut walk.counts, (position, 1))?;
            }
        }
        Ok(walk)
    }
}

fn charge_many(cx: &mut ReadContext, row: usize, count: usize) -> Result<(), ValidationFailure> {
    stage_storage::work(
        cx,
        &data_site(row, array_path()),
        u64::try_from(count).unwrap_or(u64::MAX),
    )
}

/// Check `rows` against the admitted graph; an absent sidecar is `rows == []`.
#[implements("FR-038-AC-597")]
#[implements("FR-322-AC-539")]
#[implements("FR-322-AC-541")]
#[implements("FR-322-AC-542")]
#[implements("FSpec-FR-322-AC-678")]
#[implements("FSpec-FR-322-AC-684", "FSpec-FR-322-AC-685")]
#[implements("FR-038-AC-511", "FR-358-AC-12")]
pub(super) fn validate<Body>(
    wire: &CheckedPackageWireV2<Body>,
    kinds: &[CheckedNodeKind],
    terms: &[CheckedTerm],
    rows: &[CheckedBodySemanticLocation],
    function_rank: impl Fn(usize) -> usize,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let names_index = if wire.checked_term_data.is_some() {
        node_positions(wire, cx)?
    } else {
        stage_storage::ScratchVec::default()
    };
    let selected = selected_names(wire, &names_index, kinds, terms, cx)?;
    let (gap, index) = validate_rows(
        ARRAY,
        &wire.name,
        &wire.semantic_graph.nodes,
        kinds,
        terms,
        &wire.source_map,
        rows,
        cx,
    )?;
    let index = if !names_index.is_empty() {
        names_index
    } else if rows.is_empty() {
        node_positions(wire, cx)?
    } else {
        index
    };
    let graph = Graph {
        wire,
        kinds,
        terms,
        index: &index,
    };
    let mut names: ScratchVec<(usize, &str, u64, usize)> = storage_vec(cx, 0, array_path(), 0)?;
    let mut owners: ScratchVec<(u64, usize, usize)> = storage_vec(cx, 0, array_path(), 0)?;
    let mut count_keys: ScratchVec<(usize, usize)> = storage_vec(cx, 0, array_path(), 0)?;
    let mut walks: ScratchVec<Option<Walk>> = storage_vec(cx, 0, array_path(), terms.len())?;
    walks.resize_with(terms.len(), || None);
    // Coverage checks start from canonical array order. Carrier visit
    // pairing uses the carrier rank after coverage has been established.
    let mut slots: ScratchVec<Slot> = storage_vec(cx, 0, array_path(), 0)?;
    for (row_index, row) in rows.iter().enumerate() {
        let here = array_path().index(row_index);
        let origin = here.key("location").key("origin");
        let CheckedBodyLocationOrigin::FunctionBody {
            function,
            name,
            index: function_index,
        } = &row.location.origin;
        charge(cx, row_index, here)?;
        let function_position = position_of(&index, function).filter(|position| {
            matches!(kinds.get(*position), Some(CheckedNodeKind::Function(_)))
                && terms.get(*position).and_then(body_binding).is_some()
                && (function.package.as_ref() == wire.name.as_ref()
                    || selected.get(*position).is_some_and(Option::is_some))
        });
        let Some(function_position) = function_position else {
            return Err(invalid(cx, row_index, origin.key("function")));
        };
        if selected
            .get(function_position)
            .and_then(Option::as_ref)
            .is_some_and(|held| *held != name.as_ref())
        {
            return Err(invalid(cx, row_index, origin.key("name")));
        }
        storage_push(
            cx,
            row_index,
            array_path(),
            &mut names,
            (function_position, name.as_ref(), *function_index, row_index),
        )?;
        storage_push(
            cx,
            row_index,
            array_path(),
            &mut owners,
            (*function_index, function_position, row_index),
        )?;
        let application = position_of(&index, &row.application)
            .ok_or_else(|| invalid(cx, row_index, here.key("application")))?;
        let key = (function_position, application);
        storage_push(cx, row_index, array_path(), &mut count_keys, key)?;
        storage_push(cx, row_index, array_path(), &mut slots, (key, row_index))?;
    }
    refuse_missing_predecessor(ARRAY, gap, cx)?;
    names.sort_unstable_by_key(|(position, _, _, _)| *position);
    for group in names.chunk_by(|left, right| left.0 == right.0) {
        let (position, name, function_index, _) = group[0];
        for (_, held_name, held_index, row_index) in &group[1..] {
            stage_storage::work(
                cx,
                &data_site(
                    *row_index,
                    array_path()
                        .index(*row_index)
                        .key("location")
                        .key("origin")
                        .key("name"),
                ),
                1,
            )?;
            if *held_name != name {
                return Err(invalid(
                    cx,
                    *row_index,
                    array_path()
                        .index(*row_index)
                        .key("location")
                        .key("origin")
                        .key("name"),
                ));
            }
            if *held_index != function_index {
                return Err(invalid(
                    cx,
                    *row_index,
                    array_path()
                        .index(*row_index)
                        .key("location")
                        .key("origin")
                        .key("index"),
                ));
            }
        }
        let _ = position;
    }
    owners.sort_unstable_by_key(|(index, _, _)| *index);
    for group in owners.chunk_by(|left, right| left.0 == right.0) {
        let owner = group[0].1;
        if let Some((_, other, row_index)) =
            group.iter().find(|(_, candidate, _)| *candidate != owner)
        {
            let _ = other;
            return Err(invalid(
                cx,
                *row_index,
                array_path()
                    .index(*row_index)
                    .key("location")
                    .key("origin")
                    .key("index"),
            ));
        }
    }
    slots.sort_unstable_by_key(|(key, row_index)| (*key, *row_index));
    count_keys.sort_unstable();
    let mut counts = storage_vec(cx, 0, array_path(), 0)?;
    for group in count_keys.chunk_by(|left, right| left == right) {
        let key = group[0];
        let held = u64::try_from(group.len()).unwrap_or(u64::MAX);
        storage_push(cx, 0, array_path(), &mut counts, (key, held))?;
        let first_slot = slots.partition_point(|(slot, _)| *slot < key);
        let row_index = slots
            .get(first_slot)
            .filter(|(slot, _)| *slot == key)
            .map(|(_, row)| *row)
            .unwrap_or(0);
        if walks[key.0].is_none() {
            walks[key.0] = Some(graph.walk(key.0, row_index, cx)?);
        }
        let terms_at = walks[key.0]
            .as_ref()
            .and_then(|walk| {
                walk.counts
                    .binary_search_by_key(&key.1, |(position, _)| *position)
                    .ok()
                    .map(|index| walk.counts[index].1)
            })
            .unwrap_or(0);
        if held > terms_at {
            let row_index = usize::try_from(terms_at)
                .ok()
                .and_then(|offset| first_slot.checked_add(offset))
                .and_then(|slot| slots.get(slot))
                .filter(|(slot, _)| *slot == key)
                .map(|(_, row)| *row)
                .unwrap_or(row_index);
            return Err(invalid(
                cx,
                row_index,
                array_path().index(row_index).key("application"),
            ));
        }
    }
    let mut functions = storage_vec(cx, 0, array_path(), 0)?;
    for (position, term) in terms.iter().enumerate() {
        let is_function = matches!(kinds.get(position), Some(CheckedNodeKind::Function(_)))
            && (selected.get(position).is_some_and(Option::is_some)
                || wire
                    .semantic_graph
                    .nodes
                    .get(position)
                    .is_some_and(|node| node.node_id.package.as_ref() == wire.name.as_ref()));
        if !is_function || body_binding(term).is_none() {
            continue;
        }
        if walks[position].is_none() {
            walks[position] = Some(graph.walk(position, 0, cx)?);
        }
        let Some(walk) = walks.get(position).and_then(Option::as_ref) else {
            continue;
        };
        for (application, terms_at) in &walk.counts {
            let held = counts
                .binary_search_by_key(&(position, *application), |(key, _)| *key)
                .ok()
                .map(|index| counts[index].1)
                .unwrap_or(0);
            if held < *terms_at {
                if let Some(name) = selected.get(position).and_then(Option::as_ref) {
                    let site = data_site(0, array_path());
                    let mut failure = stage_storage::refuse(
                        cx,
                        &site,
                        stage_storage::Refusal::new(
                            CheckedPackageRefusalCode::InvalidPackage,
                            array_path(),
                        )
                        .because(CheckedPackageRefusalCause::InvalidValue)
                        .at_node(&wire.semantic_graph.nodes[position].node_id)
                        .with_extra(name.len()),
                    );
                    if let ValidationFailure::Refused(ref mut refusal) = failure {
                        refusal.building_mut().selected_function_name = Some((*name).into());
                    }
                    return Err(failure);
                }
                return Err(invalid(cx, 0, array_path()));
            }
        }
        storage_push(cx, 0, array_path(), &mut functions, position)?;
    }
    slots.sort_unstable_by_key(|(key, row)| {
        (
            *key,
            row_rank(kinds[key.1], *row, rows[*row].term_ordinal),
            *row,
        )
    });
    validate_carrier_ranks(&functions, &walks, &slots, rows, kinds, function_rank, cx)?;
    // Every row-level and missing-row check has passed: rebuild the paths in
    // walk order. Each row pairs with exactly one visit, so the work is linear
    // in the walk and the entries the rows hold.
    for position in functions {
        let Some(walk) = walks.get(position).and_then(Option::as_ref) else {
            continue;
        };
        let mut previous: ScratchVec<CheckedKeyOrdinal> = storage_vec(cx, 0, array_path(), 0)?;
        let mut ranked = storage_vec(cx, 0, array_path(), walk.order.len())?;
        for (walk_index, application) in walk.order.iter().enumerate() {
            storage_push(cx, 0, array_path(), &mut ranked, (*application, walk_index))?;
        }
        ranked.sort_unstable();
        let mut ranks = storage_vec(cx, 0, array_path(), walk.order.len())?;
        ranks.resize(walk.order.len(), 0);
        let mut previous_application = None;
        let mut rank = 0;
        for (application, walk_index) in ranked {
            if previous_application == Some(application) {
                rank += 1;
            } else {
                previous_application = Some(application);
                rank = 0;
            }
            ranks[walk_index] = rank;
        }
        for (walk_index, application) in walk.order.iter().enumerate() {
            let first = slots.partition_point(|(key, _)| *key < (position, *application));
            let row_index = slots
                .get(first + ranks[walk_index])
                .filter(|(key, _)| *key == (position, *application))
                .map(|(_, row)| row)
                .copied()
                .ok_or_else(|| invalid(cx, 0, array_path()))?;
            let location = &rows[row_index].location;
            let up_at = array_path().index(row_index).key("location").key("up");
            charge(cx, row_index, up_at)?;
            if !step(
                &mut previous,
                location.up,
                &location.down,
                |charge| match charge {
                    PathCharge::Work(amount) => {
                        stage_storage::work(cx, &data_site(row_index, up_at), amount)
                    }
                    PathCharge::Reserve(count) => {
                        stage_storage::reserve_items::<CheckedKeyOrdinal>(
                            cx,
                            &data_site(row_index, array_path()),
                            count,
                        )
                    }
                },
            )? {
                return Err(invalid(cx, row_index, up_at));
            }
        }
    }
    Ok(())
}

type Slot = ((usize, usize), usize);

#[derive(Clone, Copy)]
struct CarrierRank {
    application: usize,
    owner: Option<usize>,
    expected: u64,
    local: usize,
}

#[implements("FSpec-FR-322-AC-684", "FSpec-FR-322-AC-685")]
fn validate_carrier_ranks(
    functions: &[usize],
    walks: &[Option<Walk>],
    slots: &[Slot],
    rows: &[CheckedBodySemanticLocation],
    kinds: &[CheckedNodeKind],
    function_rank: impl Fn(usize) -> usize,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let mut by_rank = storage_vec(cx, 0, array_path(), 0)?;
    for &((_, application), row) in slots {
        if is_protocol_reference(kinds[application]) {
            charge(cx, row, rank_path(row))?;
            storage_push(
                cx,
                row,
                array_path(),
                &mut by_rank,
                (application, rows[row].term_ordinal, row),
            )?;
        }
    }
    if by_rank.is_empty() {
        return Ok(());
    }
    by_rank.sort_unstable();
    let repeated = by_rank
        .chunk_by(|left, right| (left.0, left.1) == (right.0, right.1))
        .filter_map(|group| group.get(1).map(|&(_, _, row)| row))
        .min();
    if let Some(row) = repeated {
        return Err(invalid(cx, row, rank_path(row)));
    }
    let mut ranks = storage_vec(cx, 0, array_path(), 0)?;
    for group in by_rank.chunk_by(|left, right| left.0 == right.0) {
        storage_push(
            cx,
            0,
            array_path(),
            &mut ranks,
            CarrierRank {
                application: group[0].0,
                owner: None,
                expected: 0,
                local: 0,
            },
        )?;
    }
    let mut owners = storage_vec(cx, 0, array_path(), functions.len())?;
    owners.extend_from_slice(functions);
    owners.sort_unstable_by_key(|position| function_rank(*position));
    for owner in owners {
        let Some(walk) = &walks[owner] else {
            continue;
        };
        for &application in &walk.order {
            charge(cx, 0, array_path())?;
            let Ok(index) = ranks.binary_search_by_key(&application, |rank| rank.application)
            else {
                continue;
            };
            let rank = &mut ranks[index];
            if rank.owner != Some(owner) {
                rank.owner = Some(owner);
                rank.local = 0;
            }
            let first = slots.partition_point(|(key, _)| *key < (owner, application));
            let row = slots
                .get(first + rank.local)
                .filter(|(key, _)| *key == (owner, application))
                .map(|(_, row)| *row)
                .ok_or_else(|| invalid(cx, 0, array_path()))?;
            charge(cx, row, rank_path(row))?;
            if rows[row].term_ordinal != rank.expected {
                return Err(invalid(cx, row, rank_path(row)));
            }
            rank.expected += 1;
            rank.local += 1;
        }
    }
    Ok(())
}

fn rank_path(row: usize) -> Path<'static> {
    array_path().index(row).key("term_ordinal")
}

/// Replace `previous` with the path `{up, down}` writes after it. `Ok(false)`
/// is a row the reader refuses: its `up` exceeds `previous`, or is not the
/// least one because `down` begins with the entry `up` removed last.
enum PathCharge {
    Work(u64),
    Reserve(usize),
}

fn step(
    previous: &mut Vec<CheckedKeyOrdinal>,
    up: u64,
    down: &[CheckedKeyOrdinal],
    mut charge: impl FnMut(PathCharge) -> Result<(), ValidationFailure>,
) -> Result<bool, ValidationFailure> {
    let Some(keep) = usize::try_from(up)
        .ok()
        .and_then(|up| previous.len().checked_sub(up))
    else {
        return Ok(false);
    };
    charge(PathCharge::Work(up))?;
    if let (Some(first), Some(removed)) = (down.first(), previous.get(keep)) {
        if first == removed {
            return Ok(false);
        }
    }
    previous.truncate(keep);
    let needed = keep.saturating_add(down.len());
    if previous.capacity() < needed {
        let target = needed.max(previous.capacity().saturating_mul(2)).max(4);
        charge(PathCharge::Reserve(target))?;
        previous.reserve_exact(target - previous.len());
    }
    previous.extend(down.iter().cloned());
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unbounded_context() -> ReadContext<'static> {
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        ReadContext::bounded(&bounds, &storage)
    }
    use crate::checked_package::shared::{CheckedOccurrence, CheckedPackageRefusalCause};
    use ix_trace_rs::trace;

    fn key(value: u64) -> CheckedKeyOrdinal {
        CheckedKeyOrdinal::Safe(value)
    }

    fn graph(
        nodes: Vec<serde_json::Value>,
    ) -> (
        super::super::CheckedPackageWireV2,
        Vec<CheckedNodeKind>,
        Vec<CheckedTerm>,
    ) {
        let wire = super::super::test_support::private_wire(serde_json::json!({
            "contract_version": "filament.checked-package/v2",
            "name": "test",
            "lock": {
                "sources": [],
                "edition": {"role":"edition","definition":{"authority":"test","identity":"edition"}},
                "profile_selections": [], "definition_selections": [],
                "required_features": [], "dependency_selections": []
            },
            "semantic_graph": {"graph_version":"filament.checked-semantic-graph/v2", "nodes":nodes},
            "source_map": [], "capability_report": [],
            "diagnostics": {"catalog":{"authority":"test","identity":"diagnostics"},"entries":[]}
        }));
        let kinds = wire
            .semantic_graph
            .nodes
            .iter()
            .map(|node| {
                let tag = super::super::CheckedNodeTag::from_wire(&node.node_tag).unwrap();
                CheckedNodeKind::decode(tag, &node.semantic_form).unwrap()
            })
            .collect();
        let terms = wire
            .semantic_graph
            .nodes
            .iter()
            .map(|node| node.body.clone())
            .collect();
        (wire, kinds, terms)
    }

    fn body_row(
        application: &serde_json::Value,
        function: &str,
        ordinal: u64,
    ) -> CheckedBodySemanticLocation {
        serde_json::from_value(serde_json::json!({
            "application": application,
            "occurrence": {"role":"expression","ordinal":0},
            "term_ordinal": ordinal,
            "location": {
                "origin": {
                    "kind":"function_body",
                    "function":{"package":"test","path":[function],"ordinal":0},
                    "name":function,"index":0
                },
                "up":0,"down":[]
            }
        }))
        .unwrap()
    }

    /// FR-322-AC-291: the application/occurrence ordinal sequence is shared
    /// across function rows; function identity does not split its key.
    #[test]
    #[trace("TC-491", "FR-322-AC-291")]
    fn ordinals_are_shared_across_functions_for_one_application_occurrence() {
        let (mut wire, kinds, terms) = graph(vec![
            function("f0", "app"),
            function("f1", "app"),
            node(
                "app",
                "expression",
                "binary",
                serde_json::json!({
                    "term":"application","operator":"binary",
                    "operation":{"identity":"filament.op.test","laws":[],"mode":null,"member":null,"leaves":[]},
                    "result_type":{"package":"test","path":["app"],"ordinal":0},"arguments":[]
                }),
            ),
        ]);
        let app = wire.semantic_graph.nodes[2].node_id.clone();
        wire.source_map.push(
            serde_json::from_value(serde_json::json!({
                "node_id":app,"role":"expression","ordinal":0,"regions":[]
            }))
            .unwrap(),
        );
        let app_value = serde_json::to_value(&app).unwrap();
        let rows = [body_row(&app_value, "f0", 0), body_row(&app_value, "f1", 1)];
        let (gap, _) = super::super::protocol_locations::validate_rows(
            ARRAY,
            "test",
            &wire.semantic_graph.nodes,
            &kinds,
            &terms,
            &wire.source_map,
            &rows,
            &mut unbounded_context(),
        )
        .unwrap();
        assert!(
            !gap,
            "ordinals 0 and 1 across two functions are consecutive"
        );

        let duplicate = [body_row(&app_value, "f0", 0), body_row(&app_value, "f1", 0)];
        let Err(ValidationFailure::Refused(refusal)) =
            super::super::protocol_locations::validate_rows(
                ARRAY,
                "test",
                &wire.semantic_graph.nodes,
                &kinds,
                &terms,
                &wire.source_map,
                &duplicate,
                &mut unbounded_context(),
            )
        else {
            panic!("duplicate ordinals across functions must refuse");
        };
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::ConflictingDefinition)
        );

        let gap_rows = [body_row(&app_value, "f0", 0), body_row(&app_value, "f1", 2)];
        let (gap, _) = super::super::protocol_locations::validate_rows(
            ARRAY,
            "test",
            &wire.semantic_graph.nodes,
            &kinds,
            &terms,
            &wire.source_map,
            &gap_rows,
            &mut unbounded_context(),
        )
        .unwrap();
        assert!(gap, "ordinal 2 witnesses a missing ordinal 1");
    }

    /// FR-322-AC-291: rows whose ordinals come from the one exported ordinal
    /// function are admitted by the strict reader with no missing predecessor.
    #[test]
    #[trace("TC-491", "FR-322-AC-291", "FR-038-AC-645")]
    fn exported_ordinals_are_admitted_by_the_reader() {
        let (mut wire, kinds, terms) = graph(vec![
            function("f0", "app"),
            function("f1", "app"),
            node(
                "app",
                "expression",
                "binary",
                serde_json::json!({
                    "term":"application","operator":"binary",
                    "operation":{"identity":"filament.op.test","laws":[],"mode":null,"member":null,"leaves":[]},
                    "result_type":{"package":"test","path":["app"],"ordinal":0},"arguments":[]
                }),
            ),
        ]);
        let app = wire.semantic_graph.nodes[2].node_id.clone();
        wire.source_map.push(
            serde_json::from_value(serde_json::json!({
                "node_id":app,"role":"expression","ordinal":0,"regions":[]
            }))
            .unwrap(),
        );
        let app_value = serde_json::to_value(&app).unwrap();
        let occurrence = CheckedOccurrence {
            role: crate::checked_package::shared::CheckedOccurrenceRole::Expression,
            ordinal: 0,
        };
        let ordinals = super::super::term_ordinals([(&app, &occurrence); 3]);
        assert_eq!(ordinals, vec![0, 1, 2]);
        let rows = [
            body_row(&app_value, "f0", ordinals[0]),
            body_row(&app_value, "f1", ordinals[1]),
            body_row(&app_value, "f1", ordinals[2]),
        ];
        let (gap, _) = super::super::protocol_locations::validate_rows(
            ARRAY,
            "test",
            &wire.semantic_graph.nodes,
            &kinds,
            &terms,
            &wire.source_map,
            &rows,
            &mut unbounded_context(),
        )
        .unwrap();
        assert!(!gap, "assigned ordinals are consecutive from zero");
    }

    fn node(path: &str, tag: &str, form: &str, body: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "node_id":{"package":"test","path":[path],"ordinal":0},
            "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":tag,"semantic_form":form,
            "semantic_type":{"package":"test","path":["bool"],"ordinal":0},
            "dependencies":[],"occurrences":[{"role":"expression","ordinal":0}],
            "body":body
        })
    }

    fn reference(path: &str) -> serde_json::Value {
        serde_json::json!({"term":"reference","target":{"package":"test","path":[path],"ordinal":0}})
    }

    fn function(path: &str, target: &str) -> serde_json::Value {
        node(
            path,
            "function",
            "pure_function",
            serde_json::json!({
                "term":"aggregate","members":[{"term":"binding","name":"body","value":reference(target)}]
            }),
        )
    }

    fn expression(path: &str, form: &str, children: &[&str]) -> serde_json::Value {
        node(
            path,
            "expression",
            form,
            serde_json::json!({
                "term":"aggregate","members":children.iter().map(|child|
                    serde_json::json!({"term":"binding","name":"arg","value":reference(child)})
                ).collect::<Vec<_>>()
            }),
        )
    }

    fn walk_counts(nodes: Vec<serde_json::Value>, function_path: &str) -> BTreeMap<usize, u64> {
        let (wire, kinds, terms) = graph(nodes);
        let index: Vec<_> = wire
            .semantic_graph
            .nodes
            .iter()
            .enumerate()
            .map(|(position, node)| (&node.node_id, position))
            .collect();
        let function = wire
            .semantic_graph
            .nodes
            .iter()
            .position(|node| {
                node.node_id.path.first().is_some_and(|part| {
                    matches!(
                        part,
                        crate::checked_package::shared::CheckedNodePathSegment::Name(name)
                            if name.as_ref() == function_path
                    )
                })
            })
            .unwrap();
        Graph {
            wire: &wire,
            kinds: &kinds,
            terms: &terms,
            index: &index,
        }
        .walk(function, 0, &mut unbounded_context())
        .unwrap()
        .counts
        .into_iter()
        .collect()
    }

    #[test]
    #[trace("TC-491", "FR-038-AC-581", "FR-322-AC-490")]
    fn body_walk_keeps_function_targets_terminal_and_is_per_function() {
        // Caller precedes its guarded callee in graph order. The callee body
        // points back to itself, but a function reference is a terminal leaf.
        let guarded = walk_counts(
            vec![
                function("caller", "call"),
                expression("call", "call", &["callee"]),
                function("callee", "guard"),
                expression("guard", "binary", &["call", "shared"]),
                expression("shared", "binary", &[]),
            ],
            "caller",
        );
        assert_eq!(guarded.len(), 1);
        assert_eq!(guarded.values().copied().sum::<u64>(), 1);

        // Both functions visit the same scalar application independently.
        let shared = vec![
            function("first", "shared"),
            function("second", "shared"),
            expression("shared", "binary", &[]),
        ];
        for function_name in ["first", "second"] {
            let counts = walk_counts(shared.clone(), function_name);
            assert_eq!(counts.values().copied().sum::<u64>(), 1);
        }

        // Mutual even/odd recursion stops at each function reference.
        for (name, target) in [("even", "odd"), ("odd", "even")] {
            let counts = walk_counts(
                vec![
                    function("even", "even_call"),
                    function("odd", "odd_call"),
                    expression("even_call", "call", &["odd"]),
                    expression("odd_call", "call", &["even"]),
                ],
                name,
            );
            assert_eq!(counts.values().copied().sum::<u64>(), 1, "{target}");
        }

        // An unguarded callee after its caller is still not part of the
        // caller's body walk.
        let unguarded = walk_counts(
            vec![
                function("caller", "call"),
                expression("call", "call", &["inc"]),
                function("inc", "inc_body"),
                expression("inc_body", "binary", &[]),
            ],
            "caller",
        );
        assert_eq!(unguarded.values().copied().sum::<u64>(), 1);
    }

    #[test]
    #[trace("TC-491", "FR-038-AC-581", "FR-322-AC-490")]
    fn body_walk_does_not_descend_through_terminal_root_targets() {
        for (terminal, tag, form) in [
            ("callee", "function", "pure_function"),
            ("type", "scalar_type", "boolean"),
            ("literal", "value", "literal"),
        ] {
            let mut leaf = node(
                terminal,
                tag,
                form,
                serde_json::json!({
                    "term":"aggregate","members":[{"term":"binding","name":"child","value":reference("nested")}]
                }),
            );
            if tag == "value" {
                leaf["body"] = serde_json::json!({"term":"literal","type":{"package":"test","path":["bool"],"ordinal":0},"value_kind":"boolean","value":true});
            }
            let counts = walk_counts(
                vec![
                    function("caller", terminal),
                    leaf,
                    expression("nested", "binary", &[]),
                ],
                "caller",
            );
            assert!(
                counts.is_empty(),
                "{tag}/{form} must terminate the root walk"
            );
        }
    }

    #[test]
    #[trace("FR-322-AC-539")]
    #[trace("FR-322-AC-541")]
    #[trace("FR-322-AC-542")]
    fn body_walk_follows_option_some_payload_to_application() {
        let (mut wire, kinds, terms) = graph(vec![
            function("caller", "outer"),
            node(
                "outer",
                "value",
                "option_value",
                serde_json::json!({
                    "term":"aggregate",
                    "members":[{"term":"binding","name":"some","value":reference("app")}]
                }),
            ),
            node(
                "app",
                "expression",
                "binary",
                serde_json::json!({
                    "term":"application","operator":"binary",
                    "operation":{"identity":"filament.op.test","laws":[],"mode":null,"member":null,"leaves":[]},
                    "result_type":{"package":"test","path":["app"],"ordinal":0},"arguments":[]
                }),
            ),
        ]);
        let app = wire.semantic_graph.nodes[2].node_id.clone();
        wire.source_map.push(
            serde_json::from_value(serde_json::json!({
                "node_id":app,"role":"expression","ordinal":0,"regions":[]
            }))
            .unwrap(),
        );
        let app_value = serde_json::to_value(&app).unwrap();
        let rows = [body_row(&app_value, "caller", 0)];
        let mut cx = unbounded_context();
        validate(&wire, &kinds, &terms, &rows, |position| position, &mut cx)
            .expect("the option payload application has its captured row");

        let mut cx = unbounded_context();
        let Err(ValidationFailure::Refused(refusal)) =
            validate(&wire, &kinds, &terms, &[], |position| position, &mut cx)
        else {
            panic!("a missing option payload row must refuse");
        };
        assert_eq!(
            refusal.code,
            super::super::CheckedPackageRefusalCode::InvalidPackage
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(ToString::to_string),
            Some("/checked_term_data/body_locations".to_owned())
        );
    }

    fn apply(previous: &mut Vec<CheckedKeyOrdinal>, up: u64, down: &[u64]) -> bool {
        let down: Vec<_> = down.iter().copied().map(key).collect();
        step(previous, up, &down, |_| Ok(())).expect("no cx")
    }

    /// FR-322-AC-510: the path is the previous path less its last `up`
    /// entries, then `down`; BL-01's walk order gives `[0]`, `[1]`, `[]`.
    #[test]
    #[trace("TC-491", "FR-038-AC-597", "FR-322-AC-510")]
    fn a_row_rebuilds_its_path_from_the_previous_one() {
        let mut path = Vec::new();
        assert!(apply(&mut path, 0, &[0]));
        assert_eq!(path, [key(0)]);
        assert!(apply(&mut path, 1, &[1]));
        assert_eq!(path, [key(1)]);
        assert!(apply(&mut path, 1, &[]));
        assert!(path.is_empty());
        assert!(apply(&mut path, 0, &[]));
        assert!(path.is_empty());
    }

    /// BL-R9: an `up` beyond the previous path's length is refused, and the
    /// first row of a walk has the empty path before it.
    #[test]
    #[trace("TC-491", "FR-038-AC-597", "FR-322-AC-510")]
    fn an_up_beyond_the_previous_path_is_refused() {
        let mut path = vec![key(0)];
        assert!(!apply(&mut path, 2, &[1]));
        let mut empty = Vec::new();
        assert!(!apply(&mut empty, 1, &[]));
        assert!(apply(&mut vec![key(0)], 1, &[]));
    }

    /// BL-R10: a `down` that begins with the entry `up` removed last gives the
    /// same path with a smaller `up`, so the row is not in least form; any other
    /// first entry, or `up` 0, is least.
    #[test]
    #[trace("TC-491", "FR-038-AC-597", "FR-322-AC-510")]
    fn an_up_that_is_not_the_least_is_refused() {
        assert!(!apply(&mut vec![key(0)], 1, &[0]));
        assert!(!apply(&mut vec![key(3), key(1), key(2)], 2, &[1, 5]));
        assert!(apply(&mut vec![key(3), key(1), key(2)], 2, &[2, 5]));
        assert!(apply(&mut vec![key(0)], 0, &[0]));
        assert!(apply(&mut vec![key(0)], 1, &[1]));
    }

    /// BL-D1 and BL-D2: a left-nested 100,000-term sum and 100,000 nested
    /// `let`s rebuild the paths the vector names, and the bounded `up` work
    /// stays linear (at most the entries the rows hold).
    #[test]
    #[trace("TC-491", "FR-038-AC-597", "FR-322-AC-510")]
    fn deep_bodies_rebuild_in_linear_work() {
        let mut path = Vec::new();
        let mut charged = 0_u64;
        for k in 0..100_000_usize {
            let (up, down) = if k == 0 {
                (0, vec![])
            } else {
                (0, vec![key(0)])
            };
            assert!(step(&mut path, up, &down, |charge| {
                if let PathCharge::Work(amount) = charge {
                    charged += amount;
                }
                Ok(())
            },)
            .expect("no cx"));
            assert_eq!(path.len(), k);
        }
        assert_eq!(charged, 0);
        let mut path = Vec::new();
        for k in 0..100_000_usize {
            let (up, down) = if k == 0 {
                (0, vec![key(0)])
            } else {
                (1, vec![key(1), key(0)])
            };
            assert!(step(&mut path, up, &down, |charge| {
                if let PathCharge::Work(amount) = charge {
                    charged += amount;
                }
                Ok(())
            },)
            .expect("no cx"));
            // `k` ones then a zero.
            assert_eq!(path.len(), k + 1);
            assert_eq!(path.last(), Some(&key(0)));
        }
        assert!(charged <= 100_000);
    }
}
