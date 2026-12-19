// SPDX-License-Identifier: AGPL-3.0-or-later
//! Strict admission of explicit consuming-use facts (FR-038-AC-656..659).

use super::checked_term_data::{
    CheckedKeyOrdinal, CheckedUseLocation, CheckedUseLocationSlot as Slot,
    CheckedUseSemanticLocation,
};
use super::dispatch_projection::{conflicting, data_site, invalid};
use super::stage_storage::{self, Path, Refusal, Site};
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
    pub(super) intervals: Vec<Option<(usize, usize)>>,
    /// The live reservation of `roots` and `intervals`.
    _storage: Option<filament_exact::StorageLease>,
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
        cost.visit(Locus::Root, 1)?;
        let mid = low + (high - low) / 2;
        if (names[mid].position, names[mid].occurrence) < (position, occurrence) {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    cost.visit(Locus::Root, 1)?;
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
    #[implements("FR-038-AC-678", "FSpec-FR-322-AC-666")]
    fn visit(&mut self, at: Locus, visits: u64) -> Result<(), Self::Error> {
        stage_storage::work(self.meter, &admission_site(at), visits)
    }
    #[implements("FR-038-AC-659")]
    #[implements("FR-038-AC-678", "FSpec-FR-322-AC-666")]
    fn storage(&mut self, at: Locus, bytes: usize) -> Result<(), Self::Error> {
        stage_storage::reserve(self.meter, &admission_site(at), bytes)
    }
    fn release(&mut self, bytes: usize) {
        self.meter
            .budget_mut()
            .release_read_allocation(bytes as u64);
    }
    fn unavailable(&mut self, bytes: usize) -> Self::Error {
        stage_storage::unavailable(bytes)
    }
}
#[implements("FR-038-AC-678", "FSpec-FR-322-AC-666")]
fn admission_site(at: Locus) -> Site<'static> {
    match at {
        Locus::Source(row) => super::temporal_intervals::source_site(row, locus(at)),
        Locus::Row(row) | Locus::Path(row) => data_site(row, locus(at)),
        Locus::Node(node) => Site::new(
            super::PackageReadStage::Graph,
            node,
            "use_locations",
            locus(at),
        ),
        Locus::Root => data_site(0, locus(at)),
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
#[implements("FR-038-AC-677", "FSpec-FR-322-AC-662")]
pub(super) fn shape(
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
            | Slot::AggregateThreshold { formula_ordinal }
            | Slot::TemporalInterval { formula_ordinal } => {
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
/// remain outside this marker.
#[string_edge]
#[implements("FR-038-AC-656")]
fn intake_beyond_safe_ordinal(text: &str) -> bool {
    (text.len() > 16 || (text.len() == 16 && text > "9007199254740991"))
        && !text.starts_with('0')
        && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Apply the independent captured delta, reserving every block it grows
/// before it is allocated and returning the bytes of the entries it drops.
#[implements("FR-038-AC-657")]
#[implements("FR-038-AC-659")]
#[implements("FR-358-AC-12")]
#[implements("FR-038-AC-678", "FSpec-FR-322-AC-666")]
pub(super) fn delta<C: Charge>(
    path: &mut Vec<CheckedKeyOrdinal>,
    location: &CheckedUseLocation,
    row: usize,
    cost: &mut C,
) -> Result<bool, C::Error> {
    let at = Locus::Path(row);
    cost.visit(at, 1)?;
    let Some(keep) = usize::try_from(location.up)
        .ok()
        .and_then(|up| path.len().checked_sub(up))
    else {
        return Ok(false);
    };
    cost.visit(at, location.up)?;
    cost.visit(at, walk::count(location.down.len()))?;
    if let (Some(first), Some(removed)) = (location.down.first(), path.get(keep)) {
        if first == removed {
            return Ok(false);
        }
    }
    let required = keep.saturating_add(location.down.len());
    walk::grow(path, required.saturating_sub(path.len()), at, cost)?;
    let dropped: usize = path[keep..].iter().map(ordinal_bytes).sum();
    path.truncate(keep);
    cost.release(dropped);
    for entry in &location.down {
        path.push(copy_ordinal(entry, at, cost)?);
    }
    Ok(true)
}

/// The heap a retained ordinal holds beyond its enum slot.
fn ordinal_bytes(entry: &CheckedKeyOrdinal) -> usize {
    match entry {
        CheckedKeyOrdinal::Safe(_) => 0,
        CheckedKeyOrdinal::BeyondSafe(text) => text.len(),
    }
}

/// A copy of `entry` whose text block is reserved before it is allocated.
fn copy_ordinal<C: Charge>(
    entry: &CheckedKeyOrdinal,
    at: Locus,
    cost: &mut C,
) -> Result<CheckedKeyOrdinal, C::Error> {
    let CheckedKeyOrdinal::BeyondSafe(text) = entry else {
        return Ok(entry.clone());
    };
    cost.storage(at, text.len())?;
    let mut copy = String::new();
    if copy.try_reserve_exact(text.len()).is_err() {
        cost.release(text.len());
        return Err(cost.unavailable(text.len()));
    }
    copy.push_str(text);
    Ok(CheckedKeyOrdinal::BeyondSafe(copy.into_boxed_str()))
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
#[implements("FR-038-AC-678", "FSpec-FR-322-AC-666")]
fn expected_ordinals<C: Charge>(
    rows: &[CheckedUseSemanticLocation],
    resolved: &[ResolvedRow],
    cost: &mut C,
) -> Result<Vec<u64>, C::Error> {
    let order = walk::sort_indices(rows.len(), cost, |a, b, cost| {
        cost.visit(Locus::Root, 1)?;
        Ok(resolved[a]
            .count_key(&rows[a])
            .cmp(&resolved[b].count_key(&rows[b]))
            .then(a.cmp(&b)))
    })?;
    cost.visit(Locus::Root, walk::count(rows.len()))?;
    let mut expected = walk::reserved(rows.len(), Locus::Root, cost)?;
    expected.resize(rows.len(), 0);
    let mut previous = None;
    let mut first = 0;
    for (sorted, original) in order.into_iter().enumerate() {
        cost.visit(Locus::Row(original), 1)?;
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
    cost.visit(Locus::Root, 1)?;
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
#[implements("FR-038-AC-612", "FR-038-AC-663")]
#[implements("FR-038-AC-677", "FSpec-FR-322-AC-665", "FSpec-FR-322-AC-666")]
fn source_region<C: Charge>(
    entries: &[CheckedSourceMapEntry],
    index: &super::source_map::ValidatedSources<'_>,
    row: &CheckedUseSemanticLocation,
    cost: &mut C,
) -> Result<(bool, bool), C::Error> {
    let original = index.find_using(|(id, role, ordinal), original| {
        let at = Locus::Source(original);
        cost.visit(at, 1)?;
        Ok(walk::cmp_ids(id, &row.application, at, cost)?
            .then(role.cmp(&row.occurrence.role))
            .then(ordinal.cmp(&row.occurrence.ordinal)))
    })?;
    let Some(original) = original else {
        return Ok((false, false));
    };
    let entry = &entries[original];
    let at = Locus::Source(original);
    if matches!(row.root.slot, Slot::TemporalInterval { .. }) {
        if entry.temporal_intervals.is_none() {
            return Ok((true, true));
        }
        for pair in entry.temporal_intervals.iter().flatten() {
            if super::temporal_intervals::same(&pair.region, &row.region, at, cost)? {
                return Ok((true, true));
            }
        }
        return Ok((true, false));
    }
    for region in &entry.regions {
        cost.visit(at, 1)?;
        if region == &row.region {
            return Ok((true, true));
        }
    }
    Ok((true, false))
}

/// The original graph and source-occurrence indexes paid by this read.
#[derive(Clone, Copy)]
pub(super) struct AdmissionIndexes<'read, 'wire> {
    pub(super) graph: &'read super::graph_storage::GraphIndex<'wire>,
    pub(super) sources: &'read super::source_map::ValidatedSources<'wire>,
}

pub(super) struct ValidationInput<'read, 'wire, Body> {
    pub(super) wire: &'read CheckedPackageWireV2<Body>,
    pub(super) kinds: &'read [CheckedNodeKind],
    pub(super) terms: &'read [CheckedTerm],
    pub(super) rows: &'read [CheckedUseSemanticLocation],
    pub(super) keys: &'read [std::sync::Arc<CheckedNodeId>],
    pub(super) indexes: AdmissionIndexes<'read, 'wire>,
    pub(super) own_claim_rows: &'read [bool],
    pub(super) imported: &'read [super::state::ImportedSource],
}

/// Join the formula's exact expression occurrence and selected whole operator.
#[implements("FR-038-AC-612", "FR-038-AC-663")]
#[implements("FR-038-AC-677", "FSpec-FR-322-AC-665", "FSpec-FR-322-AC-666")]
fn selected_pair<C: Charge>(
    entries: &[CheckedSourceMapEntry],
    index: &super::source_map::ValidatedSources<'_>,
    application: Option<usize>,
    formula: &CheckedUseSemanticLocation,
    cost: &mut C,
) -> Result<(Option<usize>, Option<usize>), C::Error> {
    let Some(_) = application else {
        return Ok((None, None));
    };
    let original = index.find_using(|(id, role, ordinal), original| {
        let at = Locus::Source(original);
        cost.visit(at, 1)?;
        Ok(walk::cmp_ids(id, &formula.application, at, cost)?
            .then(role.cmp(&formula.occurrence.role))
            .then(ordinal.cmp(&formula.occurrence.ordinal)))
    })?;
    let Some(original) = original else {
        return Ok((None, None));
    };
    for (pair, captured) in entries[original]
        .temporal_intervals
        .iter()
        .flatten()
        .enumerate()
    {
        if super::temporal_intervals::same(
            &captured.operator_region,
            &formula.region,
            Locus::Source(original),
            cost,
        )? {
            return Ok((Some(original), Some(pair)));
        }
    }
    Ok((Some(original), None))
}

/// Missing formula rows must not erase an authored member on the formula
/// application reached by this root. This retains eligibility only; lending
/// still requires the exact formula/use/member join.
#[implements("FR-038-AC-612", "FR-038-AC-663")]
#[implements(
    "FR-038-AC-677",
    "FSpec-FR-322-AC-664",
    "FSpec-FR-322-AC-665",
    "FSpec-FR-322-AC-666"
)]
fn has_captured_interval<C: Charge>(
    entries: &[CheckedSourceMapEntry],
    index: &super::source_map::ValidatedSources<'_>,
    application: &CheckedNodeId,
    cost: &mut C,
) -> Result<bool, C::Error> {
    let tail = index.at_or_after_using(|(id, _, _), original| {
        let at = Locus::Source(original);
        cost.visit(at, 1)?;
        walk::cmp_ids(id, application, at, cost)
    })?;
    for &((id, _, _), original) in tail {
        let at = Locus::Source(original);
        cost.visit(at, 1)?;
        if walk::cmp_ids(id, application, at, cost)? != Ordering::Equal {
            break;
        }
        let entry = &entries[original];
        if entry.role == CheckedOccurrenceRole::Expression
            && entry
                .temporal_intervals
                .as_ref()
                .is_some_and(|pairs| !pairs.is_empty())
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Admit only complete, explicit consuming-use associations.
#[implements("FR-038-AC-657")]
#[implements("FR-038-AC-658")]
#[implements("FR-038-AC-659")]
#[implements("FR-038-AC-662")]
#[implements("FR-038-AC-663")]
#[implements("FR-038-AC-664")]
#[implements(
    "FR-038-AC-677",
    "FSpec-FR-322-AC-662",
    "FSpec-FR-322-AC-664",
    "FSpec-FR-322-AC-665",
    "FSpec-FR-322-AC-666"
)]
#[implements("FSpec-FR-341-AC-25")]
pub(super) fn validate<Body>(
    input: ValidationInput<'_, '_, Body>,
    meter: &mut WorkMeter,
) -> Result<Retained, ValidationFailure> {
    let ValidationInput {
        wire,
        kinds,
        terms,
        rows,
        keys,
        indexes,
        own_claim_rows,
        imported,
    } = input;
    let scratch_mark = meter.budget_mut().read_allocation_mark();
    let mut cost = Admission { meter };
    cost.visit(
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
    let has_imported = !imported.is_empty();
    if rows.is_empty() && names(wire, own_claim_rows).next().is_none() && !has_imported {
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
        indexes.graph,
        &mut cost,
    )?;
    let mut named = Vec::new();
    for (declaration, occurrence, region, eligible) in names(wire, own_claim_rows) {
        cost.visit(Locus::Root, 1)?;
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
    for imported in imported {
        let position = imported.position;
        let node = &wire.semantic_graph.nodes[position];
        cost.visit(Locus::Node(position), 1)?;
        let source_index = indexes
            .sources
            .find_using(|(id, role, ordinal), original| {
                let at = Locus::Source(original);
                cost.visit(at, 1)?;
                Ok(walk::cmp_ids(id, &node.node_id, at, &mut cost)?
                    .then(role.cmp(&CheckedOccurrenceRole::Claim))
                    .then(ordinal.cmp(&0)))
            })?;
        if let Some(source_index) = source_index {
            let source = &wire.source_map[source_index];
            let [region] = source.regions.as_slice() else {
                return Err(invalid(
                    cost.meter,
                    source_index,
                    Path::root().key("source_map").index(source_index),
                ));
            };
            walk::push(
                &mut named,
                Named {
                    declaration: &node.node_id,
                    occurrence: 0,
                    region,
                    eligible: true,
                    position,
                },
                Locus::Root,
                &mut cost,
            )?;
        }
    }
    let order = walk::sort_indices(named.len(), &mut cost, |a, b, cost| {
        cost.visit(Locus::Root, 1)?;
        Ok((named[a].position, named[a].occurrence).cmp(&(named[b].position, named[b].occurrence)))
    })?;
    cost.visit(Locus::Root, walk::count(named.len()))?;
    let mut ordered = walk::reserved(named.len(), Locus::Root, &mut cost)?;
    ordered.extend(order.into_iter().map(|at| named[at]));
    let named = ordered;
    let mut resolved = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        cost.visit(Locus::Row(index), 1)?;
        let owner = graph.find(&row.root.declaration, &mut cost)?;
        let application = graph.find(&row.application, &mut cost)?;
        walk::push(
            &mut resolved,
            ResolvedRow { owner, application },
            Locus::Row(index),
            &mut cost,
        )?;
    }
    let mut walking = Walk::empty(&graph, &mut cost)?;
    let all_roots = match walk::roots(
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
    let formula_order = walk::sort_indices(rows.len(), &mut cost, |a, b, cost| {
        cost.visit(Locus::Root, 1)?;
        Ok((
            resolved[a].owner,
            rows[a].root.occurrence,
            rows[a].root.slot,
            rows[a].visit,
        )
            .cmp(&(
                resolved[b].owner,
                rows[b].root.occurrence,
                rows[b].root.slot,
                rows[b].visit,
            )))
    })?;
    let mut roots = Vec::new();
    let mut joins = Vec::new();
    for root in all_roots {
        let mut join = None;
        if let Slot::TemporalInterval { formula_ordinal } = root.slot {
            let key = (
                Some(root.position),
                root.occurrence,
                Slot::Formula,
                formula_ordinal,
            );
            let (mut low, mut high) = (0, formula_order.len());
            while low < high {
                cost.visit(Locus::Root, 1)?;
                let mid = low + (high - low) / 2;
                let at = formula_order[mid];
                let held = (
                    resolved[at].owner,
                    rows[at].root.occurrence,
                    rows[at].root.slot,
                    rows[at].visit,
                );
                if held < key {
                    low = mid + 1
                } else {
                    high = mid
                }
            }
            if let Some(&at) = formula_order.get(low) {
                cost.visit(Locus::Root, 1)?;
                if (
                    resolved[at].owner,
                    rows[at].root.occurrence,
                    rows[at].root.slot,
                    rows[at].visit,
                ) == key
                {
                    join = Some(at);
                }
            }
            let required = super::temporal_intervals::interval(root.start) == Some(true);
            let captured = if let Some(at) = join {
                selected_pair(
                    &wire.source_map,
                    indexes.sources,
                    resolved[at].application,
                    &rows[at],
                    &mut cost,
                )?
                .1
                .is_some()
            } else if let walk::Mode::Interval(application) = root.mode {
                has_captured_interval(
                    &wire.source_map,
                    indexes.sources,
                    &wire.semantic_graph.nodes[application].node_id,
                    &mut cost,
                )?
            } else {
                false
            };
            if !required && !captured {
                continue;
            }
        }
        walk::push(&mut roots, root, Locus::Root, &mut cost)?;
        walk::push(&mut joins, join, Locus::Root, &mut cost)?;
    }
    cost.visit(Locus::Root, walk::count(roots.len()))?;
    let mut retained = walk::reserved(roots.len(), Locus::Root, &mut cost)?;
    retained.extend(roots.iter().map(|root| RetainedRoot {
        position: root.position,
        occurrence: root.occurrence,
        slot: root.slot,
        first: usize::MAX,
        end: 0,
    }));
    cost.visit(Locus::Root, walk::count(roots.len()))?;
    let mut covered = walk::reserved(roots.len(), Locus::Root, &mut cost)?;
    covered.resize(roots.len(), false);
    cost.visit(Locus::Root, walk::count(rows.len()))?;
    let mut intervals: Vec<Option<(usize, usize)>> =
        walk::reserved(rows.len(), Locus::Root, &mut cost)?;
    intervals.resize(rows.len(), None);
    let mut sites: Vec<(usize, u64, u64, usize, usize)> = Vec::new();
    let expected = expected_ordinals(rows, &resolved, &mut cost)?;
    let mut active: Option<(usize, State)> = None;
    let mut missing = false;
    let mut previous: Option<(usize, u64)> = None;
    for (row_index, row) in rows.iter().enumerate() {
        let at = array().index(row_index);
        cost.visit(Locus::Row(row_index), 1)?;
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
        cost.visit(Locus::Row(row_index), 1)?;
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
        cost.visit(Locus::Row(row_index), 1)?;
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
            source_region(&wire.source_map, indexes.sources, row, &mut cost)?;
        if !occurrence {
            return Err(invalid(cost.meter, row_index, at.key("occurrence")));
        }
        cost.visit(Locus::Row(row_index), 1)?;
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
        if matches!(row.root.slot, Slot::TemporalInterval { .. }) {
            if let Some(formula_index) = joins[root_index] {
                let formula = &rows[formula_index];
                cost.visit(Locus::Row(row_index), 1)?;
                if resolved[formula_index].application != Some(application) {
                    return Err(invalid(cost.meter, row_index, at.key("application")));
                }
                if row.occurrence != formula.occurrence {
                    return Err(invalid(cost.meter, row_index, at.key("occurrence")));
                }
                let (source, pair) = selected_pair(
                    &wire.source_map,
                    indexes.sources,
                    Some(application),
                    formula,
                    &mut cost,
                )?;
                if let Some(source) = source {
                    let pair_at = Path::root()
                        .key("source_map")
                        .index(source)
                        .key("temporal_intervals");
                    let Some(pair) = pair else {
                        return Err(super::temporal_intervals::invalid(
                            cost.meter, source, pair_at,
                        ));
                    };
                    let captured = &wire.source_map[source]
                        .temporal_intervals
                        .as_ref()
                        .expect("selected pair exists")[pair];
                    if !super::temporal_intervals::same(
                        &captured.region,
                        &row.region,
                        Locus::Row(row_index),
                        &mut cost,
                    )? {
                        return Err(invalid(cost.meter, row_index, at.key("region")));
                    }
                    cost.visit(Locus::Source(source), 1)?;
                    let source_ordinal = captured.source_ordinal;
                    let key = (owner, row.root.occurrence, source_ordinal);
                    let (mut low, mut high) = (0, sites.len());
                    while low < high {
                        cost.visit(Locus::Row(row_index), 1)?;
                        let mid = low + (high - low) / 2;
                        let held = sites[mid];
                        if (held.0, held.1, held.2) < key {
                            low = mid + 1
                        } else {
                            high = mid
                        }
                    }
                    cost.visit(Locus::Row(row_index), 1)?;
                    if let Some(held) = sites
                        .get(low)
                        .filter(|held| (held.0, held.1, held.2) == key)
                    {
                        if (held.3, held.4) != (source, pair) {
                            return Err(super::temporal_intervals::invalid(
                                cost.meter,
                                source,
                                pair_at.index(pair).key("source_ordinal"),
                            ));
                        }
                    } else {
                        cost.visit(Locus::Row(row_index), walk::count(sites.len() - low))?;
                        walk::push(
                            &mut sites,
                            (owner, row.root.occurrence, source_ordinal, source, pair),
                            Locus::Row(row_index),
                            &mut cost,
                        )?;
                        sites[low..].rotate_right(1);
                    }
                    intervals[row_index] = Some((source, pair));
                } else {
                    missing = true
                }
            } else {
                missing = true
            }
        }
        cost.visit(Locus::Row(row_index), 1)?;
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
        cost.visit(Locus::Root, 1)?;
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
        cost.visit(Locus::Root, 1)?;
        if root.first == usize::MAX {
            root.first = 0;
        }
    }
    let order = walk::sort_indices(retained.len(), &mut cost, |a, b, cost| {
        cost.visit(Locus::Root, 1)?;
        Ok(retained[a].key().cmp(&retained[b].key()))
    })?;
    cost.visit(Locus::Root, walk::count(retained.len()))?;
    let mut roots = walk::reserved(retained.len(), Locus::Root, &mut cost)?;
    roots.extend(order.into_iter().map(|at| retained[at]));
    // Everything this read reserved beyond the two retained tables was scratch.
    let bytes = |capacity: usize, size: usize| capacity.saturating_mul(size) as u64;
    let kept = bytes(roots.capacity(), std::mem::size_of::<RetainedRoot>())
        + bytes(
            intervals.capacity(),
            std::mem::size_of::<Option<(usize, usize)>>(),
        );
    let budget = cost.meter.budget_mut();
    budget.release_read_scratch(scratch_mark + kept);
    let storage = budget.take_read_allocation(kept);
    Ok(Retained {
        roots,
        intervals,
        _storage: Some(storage),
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

    #[trace("FR-038-AC-678", "FSpec-FR-322-AC-666")]
    #[test]
    fn interval_admission_native_denials_keep_nonzero_source_row_and_path_sites() {
        use super::super::CheckedPackageLimit;
        use super::super::{
            NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource, PackageReadStage,
        };
        use filament_exact::{PhysicalStop, Stop};
        for (at, stage, index, form) in [
            (
                Locus::Source(7),
                PackageReadStage::SourceMap,
                7,
                "source_map",
            ),
            (
                Locus::Row(9),
                PackageReadStage::CheckedTermData,
                9,
                "checked_term_data",
            ),
            (
                Locus::Path(9),
                PackageReadStage::CheckedTermData,
                9,
                "checked_term_data",
            ),
            (Locus::Node(5), PackageReadStage::Graph, 5, "use_locations"),
            (
                Locus::Root,
                PackageReadStage::CheckedTermData,
                0,
                "checked_term_data",
            ),
        ] {
            let site = NativeJoinLocus {
                source: NativeJoinLocusSource::PackageRead(stage, index),
                form,
            };
            for storage in [false, true] {
                for short in [false, true] {
                    // A caller prefix of 11 visits and 7 live bytes, then one
                    // step of 3 visits or 64 bytes at `at`.
                    let mut budget = if storage {
                        NativeJoinBudget::new(u64::MAX, 71 - u64::from(short))
                    } else {
                        NativeJoinBudget::new(14 - u64::from(short), 1 << 20)
                    };
                    assert!(budget.visit(11));
                    assert!(budget.reserve_read(7));
                    let owner = budget.storage().clone();
                    let result = {
                        let mut meter = WorkMeter::over(&mut budget);
                        let mut admission = Admission { meter: &mut meter };
                        if storage {
                            admission.storage(at, 64)
                        } else {
                            admission.visit(at, 3)
                        }
                    };
                    if short && storage {
                        let Err(ValidationFailure::Stopped(Stop::Physical(
                            PhysicalStop::WorkspaceLimit { bound, .. },
                        ))) = result
                        else {
                            panic!("a storage bound below the need is a typed workspace stop")
                        };
                        assert_eq!(bound, 70);
                        assert_eq!(budget.denial_locus(), Some(site));
                        assert_eq!(owner.live(), 7, "the denied reservation adds nothing");
                    } else if short {
                        let Err(ValidationFailure::Incomplete(incomplete)) = result else {
                            panic!("a visit limit below the need is the work limit")
                        };
                        assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
                        assert_eq!(incomplete.limit, 13);
                        assert!(incomplete.path.is_some());
                        assert_eq!(budget.denial_locus(), Some(site));
                        assert_eq!(budget.visits(), 11);
                        assert_eq!(owner.live(), 7);
                    } else {
                        result.unwrap();
                        assert_eq!(budget.visits(), if storage { 11 } else { 14 });
                        assert_eq!(owner.live(), if storage { 71 } else { 7 });
                        assert_eq!(budget.denial_locus(), None);
                    }
                    assert!(budget.visits() <= budget.visit_limit());
                    drop(budget);
                    assert_eq!(owner.live(), 0, "dropping the read returns its storage");
                }
            }
        }
    }

    #[trace("FR-038-AC-678", "FSpec-FR-322-AC-666")]
    #[test]
    fn interval_admission_stops_on_cancellation_at_every_site() {
        use super::super::NativeJoinBudget;
        use filament_exact::{CancelCause, Stop};
        for at in [
            Locus::Source(7),
            Locus::Row(9),
            Locus::Path(9),
            Locus::Node(5),
            Locus::Root,
        ] {
            for storage in [false, true] {
                let mut budget = NativeJoinBudget::new(u64::MAX, 1 << 20);
                let owner = budget.storage().clone();
                budget.bounds().cancel().cancel(CancelCause::Deadline);
                let result = {
                    let mut meter = WorkMeter::over(&mut budget);
                    let mut admission = Admission { meter: &mut meter };
                    if storage {
                        admission.storage(at, 64)
                    } else {
                        admission.visit(at, 3)
                    }
                };
                assert!(
                    matches!(
                        result,
                        Err(ValidationFailure::Stopped(Stop::Cancelled {
                            cause: CancelCause::Deadline
                        }))
                    ),
                    "{at:?} storage={storage}"
                );
                assert_eq!(budget.visits(), 0);
                assert_eq!(owner.live(), 0);
            }
        }
    }

    /// Records the visits, reservations and live storage of a walk and refuses
    /// the step that would pass its visit limit or its live-storage bound.
    struct Paid {
        visits: u128,
        reserved: u128,
        live: u128,
        peak: u128,
        visit_limit: u128,
        storage_limit: u128,
        denied: bool,
    }
    impl Paid {
        fn unlimited() -> Self {
            Self {
                visits: 0,
                reserved: 0,
                live: 0,
                peak: 0,
                visit_limit: u128::MAX,
                storage_limit: u128::MAX,
                denied: false,
            }
        }
    }
    impl Charge for Paid {
        type Error = &'static Original;
        fn visit(&mut self, _: Locus, visits: u64) -> Result<(), Self::Error> {
            if self.denied || u128::from(visits) > self.visit_limit - self.visits {
                self.denied = true;
                return Err(&ORIGINAL);
            }
            self.visits += u128::from(visits);
            Ok(())
        }
        fn storage(&mut self, _: Locus, bytes: usize) -> Result<(), Self::Error> {
            if self.denied || bytes as u128 > self.storage_limit - self.live {
                self.denied = true;
                return Err(&ORIGINAL);
            }
            self.reserved += bytes as u128;
            self.live += bytes as u128;
            self.peak = self.peak.max(self.live);
            Ok(())
        }
        fn release(&mut self, bytes: usize) {
            self.live = self.live.saturating_sub(bytes as u128);
        }
        fn unavailable(&mut self, _: usize) -> Self::Error {
            &ORIGINAL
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
            visit_limit: measured.visits,
            storage_limit: measured.peak,
            ..Paid::unlimited()
        };
        assert_eq!(
            expected_ordinals(&rows, &resolved, &mut exact).unwrap(),
            expected
        );
        for storage in [false, true] {
            let mut short = Paid {
                visit_limit: if storage {
                    measured.visits
                } else {
                    measured.visits - 1
                },
                storage_limit: if storage {
                    measured.peak - 1
                } else {
                    measured.peak
                },
                ..Paid::unlimited()
            };
            let error = expected_ordinals(&rows, &resolved, &mut short).unwrap_err();
            assert!(std::ptr::eq(error, &ORIGINAL));
            let paid = (short.visits, short.reserved);
            assert!(short.visits <= short.visit_limit && short.live <= short.storage_limit);
            assert!(std::ptr::eq(
                expected_ordinals(&rows, &resolved, &mut short).unwrap_err(),
                &ORIGINAL
            ));
            assert_eq!(
                (short.visits, short.reserved),
                paid,
                "a failed setup admits nothing further"
            );
        }
    }

    #[trace("FR-038-AC-657", "FR-038-AC-659", "FR-038-AC-663")]
    #[test]
    fn count_setup_reserves_real_scalar_vector_requests_without_opaque_map_layout_fees() {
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
        assert_eq!(cost.reserved, allocated.bytes_total as u128);
        assert_eq!(
            cost.reserved,
            (rows.len() * (2 * std::mem::size_of::<usize>() + std::mem::size_of::<u64>())) as u128,
            "two original scalar sort buffers and one row-aligned ordinal buffer"
        );
    }

    #[trace("FR-038-AC-678", "FSpec-FR-322-AC-666")]
    #[test]
    fn every_count_visit_cut_reserves_only_storage_actually_requested() {
        let rows = [row(0, Slot::Formula, 0, 0), row(0, Slot::Formula, 0, 1)];
        let resolved = [ResolvedRow {
            owner: Some(0),
            application: Some(1),
        }; 2];
        let mut measured = Paid::unlimited();
        expected_ordinals(&rows, &resolved, &mut measured).unwrap();
        for allowance in 0..=measured.visits {
            let mut paid = Paid {
                visit_limit: allowance + 11,
                visits: 11,
                reserved: 7,
                live: 7,
                ..Paid::unlimited()
            };
            let mut result = None;
            let allocated = allocation_counter::measure(|| {
                result = Some(expected_ordinals(&rows, &resolved, &mut paid));
            });
            assert_eq!(
                paid.reserved - 7,
                allocated.bytes_total as u128,
                "visit allowance {allowance}"
            );
            assert_eq!(result.unwrap().is_ok(), allowance == measured.visits);
        }
    }

    #[trace("FR-038-AC-678", "FSpec-FR-322-AC-666")]
    #[test]
    fn every_wide_path_cut_reserves_only_storage_actually_requested() {
        let location = CheckedUseLocation {
            up: 0,
            down: vec![
                CheckedKeyOrdinal::Safe(1),
                CheckedKeyOrdinal::BeyondSafe("9007199254740992".into()),
                CheckedKeyOrdinal::BeyondSafe("184467440737095516160".into()),
            ],
        };
        let mut measured = Paid::unlimited();
        delta(&mut Vec::new(), &location, 0, &mut measured).unwrap();
        for storage in [false, true] {
            let maximum = if storage {
                measured.peak
            } else {
                measured.visits
            };
            for allowance in 0..=maximum {
                let mut paid = Paid {
                    visits: 11,
                    reserved: 7,
                    live: 7,
                    visit_limit: if storage { u128::MAX } else { allowance + 11 },
                    storage_limit: if storage { allowance + 7 } else { u128::MAX },
                    ..Paid::unlimited()
                };
                let mut path = Vec::new();
                let mut result = None;
                let allocated = allocation_counter::measure(|| {
                    result = Some(delta(&mut path, &location, 0, &mut paid));
                });
                assert_eq!(
                    paid.reserved - 7,
                    allocated.bytes_total as u128,
                    "storage={storage} allowance={allowance}"
                );
                assert_eq!(result.unwrap().is_ok(), allowance == maximum);
            }
        }
    }

    #[trace("FR-038-AC-659", "FR-358-AC-12")]
    #[test]
    fn delta_growth_reserves_full_blocks_and_stops_before_an_unreserved_reallocation() {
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
        assert_eq!(paid.reserved, full_blocks);
        assert_eq!(paid.reserved, allocated.bytes_total as u128);
        assert_eq!(
            paid.live,
            (9 * std::mem::size_of::<CheckedKeyOrdinal>()) as u128,
            "the former block's reservation is returned after the move"
        );
        assert_eq!(
            paid.peak, full_blocks,
            "both blocks are live during the move"
        );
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
            "denied growth cannot publish the unreserved suffix"
        );
        assert_eq!(
            short.live,
            (4 * std::mem::size_of::<CheckedKeyOrdinal>()) as u128
        );
    }
}
