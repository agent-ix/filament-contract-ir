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
use ix_trace_rs::{implements, string_edge};
use std::cmp::Ordering;

pub(super) const MAX_SAFE: u64 = 9_007_199_254_740_991;

/// Immutable proof of complete root coverage, in graph-position/claim/slot
/// order for borrowed typed factory lookup. Never part of wire content.
#[derive(Debug, Default)]
pub(super) struct Retained {
    pub(super) roots: Vec<RetainedRoot>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct RetainedRoot {
    pub(super) position: usize,
    pub(super) occurrence: u64,
    pub(super) slot: Slot,
    pub(super) first: usize,
    pub(super) end: usize,
}

impl RetainedRoot {
    #[implements("FR-038-AC-664")]
    pub(super) fn key(&self) -> (usize, u64, Slot) {
        (self.position, self.occurrence, self.slot)
    }
}

#[derive(Clone, Copy)]
struct Named<'a> {
    declaration: &'a CheckedNodeId,
    occurrence: u64,
    region: &'a CheckedSourceRegion,
    eligible: bool,
    position: usize,
}

#[implements("FR-038-AC-662")]
#[implements("FR-038-AC-663")]
fn find_named<'n, 'a, C: Charge>(
    names: &'n [Named<'a>],
    position: usize,
    occurrence: u64,
    cost: &mut C,
) -> Result<(Option<&'n Named<'a>>, bool), C::Error> {
    let (mut low, mut high) = (0, names.len());
    while low < high {
        cost.work(Locus::Root, 2)?;
        let mid = low + (high - low) / 2;
        if (names[mid].position, names[mid].occurrence) < (position, occurrence) {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    cost.work(Locus::Root, 6)?;
    let next = names.get(low);
    let before = low.checked_sub(1).and_then(|at| names.get(at));
    let any = next.is_some_and(|name| name.position == position)
        || before.is_some_and(|name| name.position == position);
    Ok((
        next.filter(|name| (name.position, name.occurrence) == (position, occurrence)),
        any,
    ))
}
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
pub(super) fn names<'a, Body>(
    wire: &'a CheckedPackageWireV2<Body>,
    own_claim_rows: &'a [bool],
) -> impl Iterator<Item = (&'a CheckedNodeId, u64, &'a CheckedSourceRegion, bool)> {
    wire.temporal_clause_names
        .iter()
        .flatten()
        .map(|row| {
            (
                &row.declaration,
                row.occurrence,
                &row.declaration_region,
                true,
            )
        })
        .chain(
            wire.claim_names
                .iter()
                .flatten()
                .enumerate()
                .filter(|(_, row)| row.occurrence.role == CheckedOccurrenceRole::Claim)
                .map(|(index, row)| {
                    (
                        &row.declaration,
                        row.occurrence.ordinal,
                        &row.declaration_region,
                        own_claim_rows.get(index).copied().unwrap_or(false),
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
                    intake_beyond_safe_ordinal(text)
                }
            };
            if !valid {
                return Err(malformed(meter, index, at));
            }
        }
    }
    Ok(())
}

/// Intake only the received decimal ordinal spelling; graph and source joins
/// remain outside this marker. The caller pays the complete text inspection.
#[string_edge]
#[implements("FR-038-AC-656")]
fn intake_beyond_safe_ordinal(text: &str) -> bool {
    (text.len() > 16 || (text.len() == 16 && text > "9007199254740991"))
        && !text.starts_with('0')
        && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Apply the independent captured delta after prepaying all inspection/copy work.
#[implements("FR-038-AC-657")]
#[implements("FR-038-AC-659")]
#[implements("FR-358-AC-12")]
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
            capacity.saturating_mul(std::mem::size_of::<CheckedKeyOrdinal>()),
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

struct State {
    path: Vec<CheckedKeyOrdinal>,
    visits: u64,
    missing: bool,
}

/// Original row identities resolved once through the admitted graph index.
/// Unknown coordinates remain absent until the original semantic check.
#[derive(Clone, Copy)]
struct ResolvedRow {
    owner: Option<usize>,
    application: Option<usize>,
}

type CountKey = (Option<usize>, u64, Slot, Option<usize>, u64);

impl ResolvedRow {
    #[implements("FR-038-AC-657", "FR-038-AC-663")]
    fn count_key(self, row: &CheckedUseSemanticLocation) -> CountKey {
        (
            self.owner,
            row.root.occurrence,
            row.root.slot,
            self.application,
            row.occurrence.ordinal,
        )
    }
}

/// Group supplied row indices privately, retaining expected ordinals at their
/// original indices. Canonical row order is still checked by validation;
/// this scalar order neither selects roots nor repairs an invalid array.
#[implements("FR-038-AC-657", "FR-038-AC-659", "FR-038-AC-663")]
fn expected_ordinals<C: Charge>(
    rows: &[CheckedUseSemanticLocation],
    resolved: &[ResolvedRow],
    cost: &mut C,
) -> Result<Vec<u64>, C::Error> {
    let order = walk::sort_indices(rows.len(), cost, |a, b, cost| {
        cost.work(Locus::Root, 6)?;
        Ok(resolved[a]
            .count_key(&rows[a])
            .cmp(&resolved[b].count_key(&rows[b]))
            .then(a.cmp(&b)))
    })?;
    cost.storage(
        Locus::Root,
        rows.len().saturating_mul(std::mem::size_of::<u64>()),
    )?;
    cost.work(Locus::Root, walk::count(rows.len()))?;
    let mut expected = vec![0; rows.len()];
    let mut previous = None;
    let mut first = 0;
    for (sorted, original) in order.into_iter().enumerate() {
        cost.work(Locus::Row(original), 7)?;
        let key = resolved[original].count_key(&rows[original]);
        if previous != Some(key) {
            first = sorted;
            previous = Some(key);
        }
        expected[original] = walk::count(sorted - first);
    }
    Ok(expected)
}

#[implements("FR-038-AC-657")]
#[implements("FR-038-AC-659")]
fn cmp_root<C: Charge>(
    root: &Root<'_>,
    row: &CheckedUseSemanticLocation,
    position: usize,
    graph: &Graph<'_>,
    cost: &mut C,
) -> Result<Ordering, C::Error> {
    cost.work(Locus::Root, 2)?;
    Ok(graph
        .compare(root.position, position, cost)?
        .then(root.occurrence.cmp(&row.root.occurrence))
        .then(root.slot.cmp(&row.root.slot)))
}

#[implements("FR-038-AC-657")]
#[implements("FR-038-AC-659")]
fn find_root<C: Charge>(
    roots: &[Root<'_>],
    row: &CheckedUseSemanticLocation,
    position: usize,
    graph: &Graph<'_>,
    cost: &mut C,
) -> Result<Option<usize>, C::Error> {
    let mut low = 0;
    let mut high = roots.len();
    while low < high {
        let mid = low + (high - low) / 2;
        match cmp_root(&roots[mid], row, position, graph, cost)? {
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
    index: &[(usize, usize)],
    application: usize,
    row: &CheckedUseSemanticLocation,
    cost: &mut C,
) -> Result<(bool, bool), C::Error> {
    // Resolve original source IDs once; this private position index then pays
    // each tuple comparison and selected source reference/interval inspection.
    let mut low = 0;
    let mut high = index.len();
    while low < high {
        let mid = low + (high - low) / 2;
        let (position, original) = index[mid];
        let at = Locus::Source(original);
        cost.work(at, 3)?;
        let entry = &entries[original];
        let order = position
            .cmp(&application)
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
#[implements("FR-038-AC-662")]
#[implements("FR-038-AC-663")]
#[implements("FR-038-AC-664")]
pub(super) fn validate<Body>(
    wire: &CheckedPackageWireV2<Body>,
    kinds: &[CheckedNodeKind],
    terms: &[CheckedTerm],
    rows: &[CheckedUseSemanticLocation],
    keys: &[std::sync::Arc<CheckedNodeId>],
    graph_index: &super::graph_storage::GraphIndex<'_>,
    own_claim_rows: &[bool],
    meter: &mut WorkMeter,
) -> Result<Retained, ValidationFailure> {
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
    if rows.is_empty() && names(wire, own_claim_rows).next().is_none() {
        return Ok(Retained::default());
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
                key: keys.get(position).map_or(&node.node_id, AsRef::as_ref),
                kind: *kind,
                term,
            }),
        graph_index,
        &mut cost,
    )?;
    let mut named = Vec::new();
    for (declaration, occurrence, region, eligible) in names(wire, own_claim_rows) {
        cost.work(Locus::Root, 1)?;
        if let Some(position) = graph.find(declaration, &mut cost)? {
            walk::push(
                &mut named,
                Named {
                    declaration,
                    occurrence,
                    region,
                    eligible,
                    position,
                },
                Locus::Root,
                &mut cost,
            )?;
        }
    }
    let order = walk::sort_indices(named.len(), &mut cost, |a, b, cost| {
        cost.work(Locus::Root, 2)?;
        Ok((named[a].position, named[a].occurrence).cmp(&(named[b].position, named[b].occurrence)))
    })?;
    cost.storage(
        Locus::Root,
        named.len().saturating_mul(std::mem::size_of::<Named<'_>>()),
    )?;
    cost.work(Locus::Root, walk::count(named.len()))?;
    let named: Vec<_> = order.into_iter().map(|at| named[at]).collect();
    let mut source_positions = Vec::new();
    for (original, entry) in wire.source_map.iter().enumerate() {
        let position = graph.find(&entry.node_id, &mut cost)?.unwrap_or(usize::MAX);
        walk::push(
            &mut source_positions,
            (position, original),
            Locus::Source(original),
            &mut cost,
        )?;
    }
    let order = walk::sort_indices(source_positions.len(), &mut cost, |a, b, cost| {
        cost.work(Locus::Root, 3)?;
        let (a_pos, a) = source_positions[a];
        let (b_pos, b) = source_positions[b];
        Ok(a_pos
            .cmp(&b_pos)
            .then(wire.source_map[a].role.cmp(&wire.source_map[b].role))
            .then(wire.source_map[a].ordinal.cmp(&wire.source_map[b].ordinal)))
    })?;
    cost.storage(
        Locus::Root,
        source_positions
            .len()
            .saturating_mul(std::mem::size_of::<(usize, usize)>()),
    )?;
    cost.work(Locus::Root, walk::count(source_positions.len()))?;
    let sources: Vec<_> = order.into_iter().map(|at| source_positions[at]).collect();
    let mut walking = Walk::empty(&graph, &mut cost)?;
    let roots = match walk::roots(
        &graph,
        named.iter().filter(|name| name.eligible).map(|name| {
            (
                name.declaration,
                name.occurrence,
                name.region,
                name.position,
            )
        }),
        &mut cost,
        &mut walking,
    ) {
        Ok(roots) => roots,
        Err(RootsError::Budget(error)) => return Err(error),
        Err(RootsError::Cycle(at)) => return Err(cycle(cost.meter, at)),
    };
    cost.storage(
        Locus::Root,
        roots
            .len()
            .saturating_mul(std::mem::size_of::<RetainedRoot>()),
    )?;
    cost.work(Locus::Root, walk::count(roots.len()))?;
    let mut retained: Vec<_> = roots
        .iter()
        .map(|root| RetainedRoot {
            position: root.position,
            occurrence: root.occurrence,
            slot: root.slot,
            first: usize::MAX,
            end: 0,
        })
        .collect();
    cost.storage(
        Locus::Root,
        roots.len().saturating_mul(std::mem::size_of::<bool>()),
    )?;
    cost.work(Locus::Root, walk::count(roots.len()))?;
    let mut covered = vec![false; roots.len()];
    let mut resolved = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        cost.work(Locus::Row(index), 1)?;
        let owner = graph.find(&row.root.declaration, &mut cost)?;
        let application = graph.find(&row.application, &mut cost)?;
        walk::push(
            &mut resolved,
            ResolvedRow { owner, application },
            Locus::Row(index),
            &mut cost,
        )?;
    }
    let expected = expected_ordinals(rows, &resolved, &mut cost)?;
    let mut active: Option<(usize, State)> = None;
    let mut missing = false;
    let mut previous: Option<(usize, u64)> = None;
    for (row_index, row) in rows.iter().enumerate() {
        let at = array().index(row_index);
        cost.work(Locus::Row(row_index), 1)?;
        let owner = resolved[row_index].owner;
        let valid_owner = owner.is_some_and(|owner| supported(graph.nodes[owner].kind))
            && graph.local(&row.root.declaration, Locus::Row(row_index), &mut cost)?;
        let owner = match owner {
            Some(owner) if valid_owner => owner,
            _ => {
                return Err(invalid(
                    cost.meter,
                    row_index,
                    at.key("root").key("declaration"),
                ))
            }
        };
        let (selected, any_owner) = find_named(&named, owner, row.root.occurrence, &mut cost)?;
        if graph.nodes[owner].kind == CheckedNodeKind::Temporal(TemporalForm::TemporalClause)
            && !any_owner
        {
            return Err(invalid(
                cost.meter,
                row_index,
                at.key("root").key("declaration"),
            ));
        }
        let Some(selected) = selected else {
            return Err(invalid(
                cost.meter,
                row_index,
                at.key("root").key("occurrence"),
            ));
        };
        if !selected.eligible {
            return Err(invalid(
                cost.meter,
                row_index,
                at.key("root").key("declaration"),
            ));
        }
        let Some(root_index) = find_root(&roots, row, owner, &graph, &mut cost)? else {
            return Err(invalid(cost.meter, row_index, at.key("root").key("slot")));
        };
        let root = &roots[root_index];
        cost.work(Locus::Row(row_index), 1)?;
        if retained[root_index].first == usize::MAX {
            retained[root_index].first = row_index;
        }
        retained[root_index].end = row_index + 1;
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
        cost.work(Locus::Row(row_index), 1)?;
        let Some(application) = resolved[row_index].application else {
            return Err(invalid(cost.meter, row_index, at.key("application")));
        };
        let node = &graph.nodes[application];
        let local = graph.local(&row.application, Locus::Row(row_index), &mut cost)?;
        let row_bearing = node.kind == CheckedNodeKind::Temporal(TemporalForm::Formula)
            || walk::expression_term(node.kind, node.term, Locus::Row(row_index), &mut cost)?;
        if !local || !row_bearing {
            return Err(invalid(cost.meter, row_index, at.key("application")));
        }
        let (occurrence, region) =
            source_region(&wire.source_map, &sources, application, row, &mut cost)?;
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
            if let Some((index, state)) = active.take() {
                covered[index] = true;
                missing |= state.missing;
                match walking.next(&graph, &mut cost)? {
                    Step::Node(_) => missing = true,
                    Step::End => {}
                    Step::Cycle(node) => return Err(cycle(cost.meter, node)),
                }
            }
            walking.reset(root.start, root.mode, &mut cost)?;
            active = Some((
                root_index,
                State {
                    path: Vec::new(),
                    visits: 0,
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
            match walking.next(&graph, &mut cost)? {
                Step::Node(_) => state.visits += 1,
                Step::End => return Err(invalid(cost.meter, row_index, at.key("visit"))),
                Step::Cycle(node) => return Err(cycle(cost.meter, node)),
            }
        }
        let reached = match walking.next(&graph, &mut cost)? {
            Step::Node(node) => node,
            Step::End => return Err(invalid(cost.meter, row_index, at.key("visit"))),
            Step::Cycle(node) => return Err(cycle(cost.meter, node)),
        };
        state.visits += 1;
        if reached != application {
            return Err(invalid(cost.meter, row_index, at.key("application")));
        }
        cost.work(Locus::Row(row_index), 1)?;
        if row.term_ordinal != expected[row_index] {
            return Err(invalid(cost.meter, row_index, at.key("term_ordinal")));
        }
        if !delta(&mut state.path, &row.location, row_index, &mut cost)? {
            return Err(invalid(cost.meter, row_index, at.key("location").key("up")));
        }
    }
    // Missing coverage is reported only after all supplied rows pass. Only
    // one root's active walk and current path are retained at once.
    if let Some((index, state)) = active {
        covered[index] = true;
        missing |= state.missing;
        match walking.next(&graph, &mut cost)? {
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
        walking.reset(root.start, root.mode, &mut cost)?;
        match walking.next(&graph, &mut cost)? {
            Step::Node(_) => missing = true,
            Step::End => {}
            Step::Cycle(node) => return Err(cycle(cost.meter, node)),
        }
    }
    if missing {
        return Err(invalid(cost.meter, 0, array()));
    }
    for root in &mut retained {
        cost.work(Locus::Root, 1)?;
        if root.first == usize::MAX {
            root.first = 0;
        }
    }
    let order = walk::sort_indices(retained.len(), &mut cost, |a, b, cost| {
        cost.work(Locus::Root, 3)?;
        Ok(retained[a].key().cmp(&retained[b].key()))
    })?;
    cost.storage(
        Locus::Root,
        retained
            .len()
            .saturating_mul(std::mem::size_of::<RetainedRoot>()),
    )?;
    cost.work(Locus::Root, walk::count(retained.len()))?;
    Ok(Retained {
        roots: order.into_iter().map(|at| retained[at]).collect(),
    })
}

#[cfg(test)]
mod count_tests {
    use super::*;
    use ix_trace_rs::trace;
    use serde_json::json;

    #[derive(Debug)]
    struct Original;
    static ORIGINAL: Original = Original;

    struct Paid {
        work: u128,
        storage: u128,
        work_limit: u128,
        storage_limit: u128,
        denied: bool,
    }
    impl Paid {
        fn unlimited() -> Self {
            Self {
                work: 0,
                storage: 0,
                work_limit: u128::MAX,
                storage_limit: u128::MAX,
                denied: false,
            }
        }
    }
    impl Charge for Paid {
        type Error = &'static Original;
        fn work(&mut self, _: Locus, amount: u64) -> Result<(), Self::Error> {
            if self.denied || u128::from(amount) > self.work_limit - self.work {
                self.denied = true;
                return Err(&ORIGINAL);
            }
            self.work += u128::from(amount);
            Ok(())
        }
        fn storage(&mut self, _: Locus, bytes: usize) -> Result<(), Self::Error> {
            if self.denied || bytes as u128 > self.storage_limit - self.storage {
                self.denied = true;
                return Err(&ORIGINAL);
            }
            self.storage += bytes as u128;
            Ok(())
        }
    }

    fn row(
        root_occurrence: u64,
        slot: Slot,
        occurrence: u64,
        visit: u64,
    ) -> CheckedUseSemanticLocation {
        let id = json!({"package":"count-test","path":["declared"],"ordinal":0});
        serde_json::from_value(json!({
            "root":{"declaration":id,"occurrence":root_occurrence,"slot":slot},
            "visit":visit,"application":id,"occurrence":{"role":"expression","ordinal":occurrence},
            "term_ordinal":0,"region":{"source":{"authority":"test","identity":"source"},"start":0,"end":1},
            "location":{"up":0,"down":[]},
        })).unwrap()
    }

    #[trace("FR-038-AC-657", "FR-038-AC-659", "FR-038-AC-663")]
    #[test]
    fn count_groups_preserve_original_visits_and_reset_for_exact_root_slot_and_occurrence() {
        let cases = [
            (Some(0), 1, Slot::Formula, Some(5), 4),
            (Some(0), 1, Slot::Formula, Some(7), 4),
            (Some(0), 1, Slot::Formula, Some(5), 4),
            (Some(0), 1, Slot::Formula, Some(5), 7),
            (Some(0), 1, Slot::Formula, Some(5), 4),
            (Some(0), 1, Slot::ActivationGuard, Some(5), 4),
            (Some(0), 2, Slot::Formula, Some(5), 4),
            (Some(1), 1, Slot::Formula, Some(5), 4),
            (Some(1), 1, Slot::Formula, Some(5), 4),
        ];
        let rows: Vec<_> = cases
            .iter()
            .enumerate()
            .map(|(index, (_, root, slot, _, occurrence))| {
                row(*root, *slot, *occurrence, index as u64)
            })
            .collect();
        let resolved: Vec<_> = cases
            .iter()
            .map(|&(owner, _, _, application, _)| ResolvedRow { owner, application })
            .collect();
        let mut cost = Paid::unlimited();
        assert_eq!(
            expected_ordinals(&rows, &resolved, &mut cost).unwrap(),
            [0, 0, 1, 0, 2, 0, 0, 0, 1]
        );
    }

    #[trace("FR-038-AC-657", "FR-038-AC-659", "FR-038-AC-663")]
    #[test]
    fn count_setup_keeps_unknown_coordinates_as_metadata_and_returns_original_budget_denials() {
        let rows = [row(0, Slot::Formula, 0, 0), row(0, Slot::Formula, 0, 1)];
        let resolved = [ResolvedRow {
            owner: None,
            application: None,
        }; 2];
        let mut measured = Paid::unlimited();
        let expected = expected_ordinals(&rows, &resolved, &mut measured).unwrap();
        assert_eq!(
            expected,
            [0, 1],
            "unknown IDs stay metadata until the original validation point"
        );
        let mut exact = Paid {
            work_limit: measured.work,
            storage_limit: measured.storage,
            ..Paid::unlimited()
        };
        assert_eq!(
            expected_ordinals(&rows, &resolved, &mut exact).unwrap(),
            expected
        );
        for storage in [false, true] {
            let mut short = Paid {
                work_limit: if storage {
                    measured.work
                } else {
                    measured.work - 1
                },
                storage_limit: if storage {
                    measured.storage - 1
                } else {
                    measured.storage
                },
                ..Paid::unlimited()
            };
            let error = expected_ordinals(&rows, &resolved, &mut short).unwrap_err();
            assert!(std::ptr::eq(error, &ORIGINAL));
            let paid = (short.work, short.storage);
            assert!(short.work <= short.work_limit && short.storage <= short.storage_limit);
            assert!(std::ptr::eq(
                expected_ordinals(&rows, &resolved, &mut short).unwrap_err(),
                &ORIGINAL
            ));
            assert_eq!(
                (short.work, short.storage),
                paid,
                "a failed setup never refunds or resets payment"
            );
        }
    }

    #[trace("FR-038-AC-657", "FR-038-AC-659", "FR-038-AC-663")]
    #[test]
    fn count_setup_pays_real_scalar_vector_requests_without_opaque_map_layout_fees() {
        let rows: Vec<_> = (0..17)
            .map(|visit| row(0, Slot::Formula, 0, visit))
            .collect();
        let resolved = vec![
            ResolvedRow {
                owner: Some(3),
                application: Some(5)
            };
            rows.len()
        ];
        let mut cost = Paid::unlimited();
        let mut result = None;
        let allocated = allocation_counter::measure(|| {
            result = Some(expected_ordinals(&rows, &resolved, &mut cost).unwrap());
        });
        assert_eq!(result.unwrap(), (0..17).collect::<Vec<_>>());
        assert_eq!(cost.storage, allocated.bytes_total as u128);
        assert_eq!(
            cost.storage,
            (rows.len() * (2 * std::mem::size_of::<usize>() + std::mem::size_of::<u64>())) as u128,
            "two original scalar sort buffers and one row-aligned ordinal buffer"
        );
    }

    #[trace("FR-038-AC-659", "FR-358-AC-12")]
    #[test]
    fn delta_growth_pays_full_original_blocks_and_stops_before_unpaid_reallocation() {
        let first = CheckedUseLocation {
            up: 0,
            down: (1..=4).map(CheckedKeyOrdinal::Safe).collect(),
        };
        let second = CheckedUseLocation {
            up: 0,
            down: (5..=9).map(CheckedKeyOrdinal::Safe).collect(),
        };
        let mut path = Vec::new();
        let mut paid = Paid::unlimited();
        let allocated = allocation_counter::measure(|| {
            assert!(delta(&mut path, &first, 0, &mut paid).unwrap());
            assert!(delta(&mut path, &second, 1, &mut paid).unwrap());
        });
        assert_eq!(
            path,
            (1..=9).map(CheckedKeyOrdinal::Safe).collect::<Vec<_>>()
        );
        let full_blocks = ((4 + 9) * std::mem::size_of::<CheckedKeyOrdinal>()) as u128;
        assert_eq!(paid.storage, full_blocks);
        assert_eq!(paid.storage, allocated.bytes_total as u128);
        let mut short = Paid {
            storage_limit: full_blocks - 1,
            ..Paid::unlimited()
        };
        let mut prefix = Vec::new();
        assert!(delta(&mut prefix, &first, 0, &mut short).unwrap());
        let error = delta(&mut prefix, &second, 1, &mut short).unwrap_err();
        assert!(std::ptr::eq(error, &ORIGINAL));
        assert_eq!(
            prefix, first.down,
            "denied growth cannot publish the unpaid suffix"
        );
        assert_eq!(
            short.storage,
            (4 * std::mem::size_of::<CheckedKeyOrdinal>()) as u128
        );
    }
}
