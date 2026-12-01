// SPDX-License-Identifier: AGPL-3.0-or-later
//! Strict admission of explicit consuming-use facts (FR-038-AC-656..659).

use super::checked_term_data::{
    CheckedKeyOrdinal, CheckedUseLocation, CheckedUseLocationSlot as Slot,
    CheckedUseSemanticLocation,
};
use super::dispatch_projection::{conflicting, data_site, invalid};
use super::stage_storage::{self, Path, Refusal};
use super::use_location_walk::{
    self as walk, Charge, CheckedUseLocationLocus as Locus, Graph, Node, Root, RootsError, Step,
    Walk,
};
use super::{
    CheckedNodeKind, CheckedOccurrenceRole, CheckedPackageRefusalCode as Code,
    CheckedPackageWireV2, CheckedTerm, ClaimForm, StateForm, TemporalForm, WorkMeter,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::{CheckedNodeId, CheckedSourceMapEntry, CheckedSourceRegion};
use ix_trace_rs::implements;
use std::cmp::Ordering;
use std::collections::BTreeMap;

pub(super) const MAX_SAFE: u64 = 9_007_199_254_740_991;
#[implements("FR-038-AC-657")]
pub(super) fn array() -> Path<'static> {
    Path::root().key("checked_term_data").key("use_locations")
}

pub(super) struct Admission<'a, 'b> {
    pub(super) meter: &'a mut WorkMeter<'b>,
}
impl Charge for Admission<'_, '_> {
    type Error = ValidationFailure;
    #[implements("FR-038-AC-659")]
    fn work(&mut self, at: Locus, amount: u64) -> Result<(), Self::Error> {
        stage_storage::work(self.meter, &data_site(0, locus(at)), amount)
    }
    #[implements("FR-038-AC-659")]
    fn storage(&mut self, at: Locus, bytes: usize) -> Result<(), Self::Error> {
        stage_storage::reserve(self.meter, &data_site(0, locus(at)), bytes)
    }
}
#[implements("FR-038-AC-659")]
fn locus(at: Locus) -> Path<'static> {
    match at {
        Locus::Root => array(),
        Locus::Row(row) => array().index(row),
        Locus::Node(node) => Path::root().key("semantic_graph").key("nodes").index(node),
        Locus::Source(row) => Path::root().key("source_map").index(row),
        Locus::Path(row) => array().index(row).key("location"),
    }
}

#[implements("FR-038-AC-658")]
pub(super) fn names<Body>(
    wire: &CheckedPackageWireV2<Body>,
) -> impl Iterator<Item = (&CheckedNodeId, u64, &CheckedSourceRegion)> {
    wire.temporal_clause_names
        .iter()
        .flatten()
        .map(|row| (&row.declaration, row.occurrence, &row.declaration_region))
        .chain(
            wire.claim_names
                .iter()
                .flatten()
                .filter(|row| row.occurrence.role == CheckedOccurrenceRole::Claim)
                .map(|row| {
                    (
                        &row.declaration,
                        row.occurrence.ordinal,
                        &row.declaration_region,
                    )
                }),
        )
}

#[implements("FR-038-AC-659")]
pub(super) fn cycle(meter: &mut WorkMeter, position: usize) -> ValidationFailure {
    let at = Path::root()
        .key("semantic_graph")
        .key("nodes")
        .index(position);
    stage_storage::refuse(
        meter,
        &data_site(position, at),
        Refusal::new(Code::InvalidSemanticGraph, at),
    )
}

#[implements("FR-038-AC-656")]
fn malformed(meter: &mut WorkMeter, row: usize, at: Path<'static>) -> ValidationFailure {
    stage_storage::refuse(
        meter,
        &data_site(row, at),
        Refusal::new(Code::MalformedWire, at),
    )
}

#[implements("FR-038-AC-656")]
fn shape(
    rows: &[CheckedUseSemanticLocation],
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    for (index, row) in rows.iter().enumerate() {
        let at = array().index(index);
        stage_storage::work(meter, &data_site(index, at), 1)?;
        for (value, path) in [
            (row.visit, at.key("visit")),
            (row.term_ordinal, at.key("term_ordinal")),
            (row.location.up, at.key("location").key("up")),
        ] {
            if value > MAX_SAFE {
                return Err(malformed(meter, index, path));
            }
        }
        let coordinate = match row.root.slot {
            Slot::Capture { index } | Slot::HyperMatch { index } => Some((index, "index")),
            Slot::Holds { formula_ordinal }
            | Slot::AggregatePredicate { formula_ordinal }
            | Slot::AggregateValue { formula_ordinal }
            | Slot::AggregateFilter { formula_ordinal }
            | Slot::AggregateThreshold { formula_ordinal } => {
                Some((formula_ordinal, "formula_ordinal"))
            }
            Slot::Formula | Slot::ActivationGuard | Slot::StateCondition | Slot::HyperBody => None,
        };
        if let Some((value, field)) = coordinate {
            if value > MAX_SAFE {
                return Err(malformed(
                    meter,
                    index,
                    at.key("root").key("slot").key(field),
                ));
            }
        }
        if row.occurrence.role != CheckedOccurrenceRole::Expression {
            return Err(malformed(meter, index, at.key("occurrence").key("role")));
        }
        for (entry, ordinal) in row.location.down.iter().enumerate() {
            let at = at.key("location").key("down").index(entry);
            stage_storage::work(meter, &data_site(index, at), 1)?;
            let valid = match ordinal {
                CheckedKeyOrdinal::Safe(value) => *value <= MAX_SAFE,
                CheckedKeyOrdinal::BeyondSafe(text) => {
                    stage_storage::work(meter, &data_site(index, at), walk::count(text.len()))?;
                    (text.len() > 16 || (text.len() == 16 && text.as_ref() > "9007199254740991"))
                        && !text.starts_with('0')
                        && text.bytes().all(|b| b.is_ascii_digit())
                }
            };
            if !valid {
                return Err(malformed(meter, index, at));
            }
        }
    }
    Ok(())
}

/// Apply the independent captured delta after prepaying all inspection/copy work.
#[implements("FR-038-AC-657")]
#[implements("FR-038-AC-659")]
pub(super) fn delta<C: Charge>(
    path: &mut Vec<CheckedKeyOrdinal>,
    location: &CheckedUseLocation,
    row: usize,
    cost: &mut C,
) -> Result<bool, C::Error> {
    let at = Locus::Path(row);
    cost.work(at, 1)?;
    let Some(keep) = usize::try_from(location.up)
        .ok()
        .and_then(|up| path.len().checked_sub(up))
    else {
        return Ok(false);
    };
    cost.work(at, location.up)?;
    cost.work(at, walk::count(location.down.len()))?;
    for entry in &location.down {
        if let CheckedKeyOrdinal::BeyondSafe(text) = entry {
            cost.work(at, walk::count(text.len()))?;
            cost.storage(at, text.len())?;
        }
    }
    if let (Some(first), Some(removed)) = (location.down.first(), path.get(keep)) {
        if first == removed {
            return Ok(false);
        }
    }
    let required = keep.saturating_add(location.down.len());
    if required > path.capacity() {
        let capacity = path.capacity().saturating_mul(2).max(4).max(required);
        cost.storage(
            at,
            capacity
                .saturating_sub(path.capacity())
                .saturating_mul(std::mem::size_of::<CheckedKeyOrdinal>()),
        )?;
        path.reserve_exact(capacity - path.len());
    }
    path.truncate(keep);
    path.extend(location.down.iter().cloned());
    Ok(true)
}

#[implements("FR-038-AC-658")]
fn supported(kind: CheckedNodeKind) -> bool {
    matches!(
        kind,
        CheckedNodeKind::Temporal(TemporalForm::TemporalClause)
            | CheckedNodeKind::State(StateForm::StateClause)
            | CheckedNodeKind::Claim(ClaimForm::Hyperproperty | ClaimForm::ProbabilisticClaim)
    )
}

struct State<'a> {
    walk: Walk<'a>,
    path: Vec<CheckedKeyOrdinal>,
    visits: u64,
    counts: BTreeMap<(usize, u64), u64>,
    missing: bool,
}

#[implements("FR-038-AC-657")]
#[implements("FR-038-AC-659")]
fn cmp_root<C: Charge>(
    root: &Root<'_>,
    row: &CheckedUseSemanticLocation,
    key: &CheckedNodeId,
    cost: &mut C,
) -> Result<Ordering, C::Error> {
    Ok(walk::cmp_ids(root.key, key, Locus::Root, cost)?
        .then(root.occurrence.cmp(&row.root.occurrence))
        .then(root.slot.cmp(&row.root.slot)))
}

#[implements("FR-038-AC-657")]
#[implements("FR-038-AC-659")]
fn find_root<C: Charge>(
    roots: &[Root<'_>],
    row: &CheckedUseSemanticLocation,
    key: &CheckedNodeId,
    cost: &mut C,
) -> Result<Option<usize>, C::Error> {
    let mut low = 0;
    let mut high = roots.len();
    while low < high {
        let mid = low + (high - low) / 2;
        match cmp_root(&roots[mid], row, key, cost)? {
            Ordering::Less => low = mid + 1,
            Ordering::Greater => high = mid,
            Ordering::Equal => return Ok(Some(mid)),
        }
    }
    Ok(None)
}

#[implements("FR-038-AC-657")]
#[implements("FR-038-AC-659")]
fn source_region<C: Charge>(
    entries: &[CheckedSourceMapEntry],
    index: &[usize],
    row: &CheckedUseSemanticLocation,
    cost: &mut C,
) -> Result<(bool, bool), C::Error> {
    // Source-map rows are already canonical. Binary lookup pays each identity
    // comparison and then each selected source reference and interval.
    let mut low = 0;
    let mut high = index.len();
    while low < high {
        let mid = low + (high - low) / 2;
        let entry = &entries[index[mid]];
        let at = Locus::Source(index[mid]);
        let order = walk::cmp_ids(&entry.node_id, &row.application, at, cost)?
            .then(entry.role.cmp(&row.occurrence.role))
            .then(entry.ordinal.cmp(&row.occurrence.ordinal));
        match order {
            Ordering::Less => low = mid + 1,
            Ordering::Greater => high = mid,
            Ordering::Equal => {
                for region in &entry.regions {
                    cost.work(at, 1)?;
                    cost.work(
                        at,
                        walk::count(region.source.authority.len())
                            .saturating_add(walk::count(region.source.identity.len()))
                            .saturating_add(walk::count(row.region.source.authority.len()))
                            .saturating_add(walk::count(row.region.source.identity.len())),
                    )?;
                    if region == &row.region {
                        return Ok((true, true));
                    }
                }
                return Ok((true, false));
            }
        }
    }
    Ok((false, false))
}

/// Admit only complete, explicit consuming-use associations.
#[implements("FR-038-AC-657")]
#[implements("FR-038-AC-658")]
#[implements("FR-038-AC-659")]
pub(super) fn validate<Body>(
    wire: &CheckedPackageWireV2<Body>,
    kinds: &[CheckedNodeKind],
    terms: &[CheckedTerm],
    rows: &[CheckedUseSemanticLocation],
    keys: &[std::sync::Arc<CheckedNodeId>],
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    shape(rows, meter)?;
    let mut cost = Admission { meter };
    cost.work(
        Locus::Root,
        walk::count(
            wire.temporal_clause_names
                .as_deref()
                .unwrap_or_default()
                .len(),
        )
        .saturating_add(walk::count(
            wire.claim_names.as_deref().unwrap_or_default().len(),
        )),
    )?;
    if rows.is_empty() && names(wire).next().is_none() {
        return Ok(());
    }
    let graph = Graph::new(
        &wire.name,
        wire.semantic_graph
            .nodes
            .iter()
            .zip(kinds)
            .zip(terms)
            .enumerate()
            .map(|(position, ((node, kind), term))| Node {
                id: &node.node_id,
                key: keys.get(position).map_or(&node.node_id, AsRef::as_ref),
                kind: *kind,
                term,
            }),
        &mut cost,
    )?;
    let sources = walk::sort_indices(wire.source_map.len(), &mut cost, |a, b, cost| {
        let a = &wire.source_map[a];
        let b = &wire.source_map[b];
        Ok(walk::cmp_ids(&a.node_id, &b.node_id, Locus::Root, cost)?
            .then(a.role.cmp(&b.role))
            .then(a.ordinal.cmp(&b.ordinal)))
    })?;
    let roots = match walk::roots(&graph, names(wire), &mut cost, None) {
        Ok(roots) => roots,
        Err(RootsError::Budget(error)) => return Err(error),
        Err(RootsError::Cycle(at)) => return Err(cycle(cost.meter, at)),
    };
    cost.storage(
        Locus::Root,
        roots.len().saturating_mul(std::mem::size_of::<bool>()),
    )?;
    cost.work(Locus::Root, walk::count(roots.len()))?;
    let mut covered = vec![false; roots.len()];
    let mut active: Option<(usize, State<'_>)> = None;
    let mut missing = false;
    let mut previous: Option<(usize, u64)> = None;
    for (row_index, row) in rows.iter().enumerate() {
        let at = array().index(row_index);
        cost.work(Locus::Row(row_index), 1)?;
        let owner = graph.find(&row.root.declaration, &mut cost)?;
        let valid_owner = owner.is_some_and(|owner| supported(graph.nodes[owner].kind))
            && graph.local(&row.root.declaration, Locus::Row(row_index), &mut cost)?;
        let mut standalone = true;
        if owner.is_some_and(|at| {
            graph.nodes[at].kind == CheckedNodeKind::Temporal(TemporalForm::TemporalClause)
        }) {
            standalone = false;
            for name in wire.temporal_clause_names.iter().flatten() {
                if walk::cmp_ids(
                    &name.declaration,
                    &row.root.declaration,
                    Locus::Row(row_index),
                    &mut cost,
                )? == Ordering::Equal
                {
                    standalone = true;
                    break;
                }
            }
        }
        if !valid_owner || !standalone {
            return Err(invalid(
                cost.meter,
                row_index,
                at.key("root").key("declaration"),
            ));
        }
        let mut named = false;
        for (id, ordinal, _) in names(wire) {
            cost.work(Locus::Row(row_index), 1)?;
            if walk::cmp_ids(id, &row.root.declaration, Locus::Row(row_index), &mut cost)?
                == Ordering::Equal
                && ordinal == row.root.occurrence
            {
                named = true;
                break;
            }
        }
        if !named {
            return Err(invalid(
                cost.meter,
                row_index,
                at.key("root").key("occurrence"),
            ));
        }
        let Some(root_index) = find_root(
            &roots,
            row,
            graph.nodes[owner.expect("valid owner checked")].key,
            &mut cost,
        )?
        else {
            return Err(invalid(cost.meter, row_index, at.key("root").key("slot")));
        };
        let root = &roots[root_index];
        if let Some(held) = previous {
            let order = (root_index, row.visit).cmp(&held);
            if order == Ordering::Equal {
                return Err(conflicting(cost.meter, row_index, at));
            }
            if order == Ordering::Less {
                return Err(invalid(cost.meter, row_index, at));
            }
        }
        previous = Some((root_index, row.visit));
        let Some(application) = graph.find(&row.application, &mut cost)? else {
            return Err(invalid(cost.meter, row_index, at.key("application")));
        };
        let node = &graph.nodes[application];
        let local = graph.local(&row.application, Locus::Row(row_index), &mut cost)?;
        let row_bearing = node.kind == CheckedNodeKind::Temporal(TemporalForm::Formula)
            || walk::expression_term(node.kind, node.term, Locus::Row(row_index), &mut cost)?;
        if !local || !row_bearing {
            return Err(invalid(cost.meter, row_index, at.key("application")));
        }
        let (occurrence, region) = source_region(&wire.source_map, &sources, row, &mut cost)?;
        if !occurrence {
            return Err(invalid(cost.meter, row_index, at.key("occurrence")));
        }
        cost.work(
            Locus::Row(row_index),
            walk::count(root.region.source.authority.len())
                .saturating_add(walk::count(root.region.source.identity.len()))
                .saturating_add(walk::count(row.region.source.authority.len()))
                .saturating_add(walk::count(row.region.source.identity.len())),
        )?;
        if !region
            || row.region.source != root.region.source
            || row.region.start < root.region.start
            || row.region.end > root.region.end
        {
            return Err(invalid(cost.meter, row_index, at.key("region")));
        }
        if active
            .as_ref()
            .is_none_or(|(index, _)| *index != root_index)
        {
            if let Some((index, mut state)) = active.take() {
                covered[index] = true;
                missing |= state.missing;
                match state.walk.next(&graph, &mut cost)? {
                    Step::Node(_) => missing = true,
                    Step::End => {}
                    Step::Cycle(node) => return Err(cycle(cost.meter, node)),
                }
            }
            active = Some((
                root_index,
                State {
                    walk: Walk::new(&graph, root.start, root.mode, &mut cost)?,
                    path: Vec::new(),
                    visits: 0,
                    counts: BTreeMap::new(),
                    missing: false,
                },
            ));
        }
        let Some((_, state)) = active.as_mut() else {
            return Err(invalid(cost.meter, row_index, at));
        };
        // A missing visit is an array-level coverage defect; an excess visit
        // names the supplied visit. Do not relabel it as a wrong application.
        if state.visits < row.visit {
            state.missing = true;
        }
        while state.visits < row.visit {
            match state.walk.next(&graph, &mut cost)? {
                Step::Node(_) => state.visits += 1,
                Step::End => return Err(invalid(cost.meter, row_index, at.key("visit"))),
                Step::Cycle(node) => return Err(cycle(cost.meter, node)),
            }
        }
        let reached = match state.walk.next(&graph, &mut cost)? {
            Step::Node(node) => node,
            Step::End => return Err(invalid(cost.meter, row_index, at.key("visit"))),
            Step::Cycle(node) => return Err(cycle(cost.meter, node)),
        };
        state.visits += 1;
        if reached != application {
            return Err(invalid(cost.meter, row_index, at.key("application")));
        }
        let key = (application, row.occurrence.ordinal);
        cost.work(
            Locus::Row(row_index),
            walk::count(state.counts.len().checked_ilog2().unwrap_or(0) as usize).saturating_add(1),
        )?;
        let expected = state.counts.get(&key).copied().unwrap_or(0);
        if row.term_ordinal != expected {
            return Err(invalid(cost.meter, row_index, at.key("term_ordinal")));
        }
        if expected == 0 {
            cost.storage(
                Locus::Row(row_index),
                std::mem::size_of::<((usize, u64), u64)>()
                    .saturating_mul(32)
                    .saturating_add(1024),
            )?;
        }
        state.counts.insert(key, expected + 1);
        if !delta(&mut state.path, &row.location, row_index, &mut cost)? {
            return Err(invalid(cost.meter, row_index, at.key("location").key("up")));
        }
    }
    // Missing coverage is reported only after all supplied rows pass. Only
    // one root's active walk, counters and current path are retained at once.
    if let Some((index, mut state)) = active {
        covered[index] = true;
        missing |= state.missing;
        match state.walk.next(&graph, &mut cost)? {
            Step::Node(_) => missing = true,
            Step::End => {}
            Step::Cycle(node) => return Err(cycle(cost.meter, node)),
        }
    }
    for (index, root) in roots.iter().enumerate() {
        cost.work(Locus::Root, 1)?;
        if covered[index] {
            continue;
        }
        let mut walk = Walk::new(&graph, root.start, root.mode, &mut cost)?;
        match walk.next(&graph, &mut cost)? {
            Step::Node(_) => missing = true,
            Step::End => {}
            Step::Cycle(node) => return Err(cycle(cost.meter, node)),
        }
    }
    if missing {
        return Err(invalid(cost.meter, 0, array()));
    }
    Ok(())
}
