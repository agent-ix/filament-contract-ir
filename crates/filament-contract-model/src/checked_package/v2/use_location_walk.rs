// SPDX-License-Identifier: AGPL-3.0-or-later
//! One root extractor and multiplicity-preserving walk for use locations.

use super::body_locations::{follows_location_node, is_protocol_reference, is_term};
use super::{
    CheckedBindingNameKind, CheckedNodeId, CheckedNodeKind, CheckedSourceRegion, CheckedTerm,
    CheckedUseLocationSlot as Slot, ClaimForm, StateForm, TemporalForm,
};
use ix_trace_rs::implements;
use std::cmp::Ordering;

/// Borrowed position in the consuming-use operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedUseLocationLocus {
    /// Root lookup or setup storage.
    Root,
    /// A captured row in the package array.
    Row(usize),
    /// A graph node or its pending traversal entry.
    Node(usize),
    /// A source-map entry or region join.
    Source(usize),
    /// A relative path entry of a captured row.
    Path(usize),
}

/// The admission a use-location traversal runs under: discrete visits, the
/// caller's cancellation, and live scratch storage that stays reserved until
/// it is released.
pub(super) trait Charge {
    type Error;
    /// Admits `visits` discrete visits at `at` before they are made.
    fn visit(&mut self, at: CheckedUseLocationLocus, visits: u64) -> Result<(), Self::Error>;
    /// Reserves `bytes` of live storage at `at` before it is allocated.
    fn storage(&mut self, at: CheckedUseLocationLocus, bytes: usize) -> Result<(), Self::Error>;
    /// Returns `bytes` of an earlier reservation whose block was freed.
    fn release(&mut self, bytes: usize);
    /// The failure of an allocation of `bytes` the allocator could not provide.
    fn unavailable(&mut self, bytes: usize) -> Self::Error;
    /// Observes cancellation at `at` without admitting a visit.
    fn poll(&mut self, at: CheckedUseLocationLocus) -> Result<(), Self::Error> {
        self.visit(at, 0)
    }
}

pub(super) fn count(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

/// An empty vector with room for exactly `capacity` items, reserved first.
#[implements("FR-038-AC-659")]
pub(super) fn reserved<T, C: Charge>(
    capacity: usize,
    at: CheckedUseLocationLocus,
    cost: &mut C,
) -> Result<Vec<T>, C::Error> {
    let bytes = capacity.saturating_mul(std::mem::size_of::<T>());
    cost.storage(at, bytes)?;
    let mut values = Vec::new();
    if values.try_reserve_exact(capacity).is_err() {
        cost.release(bytes);
        return Err(cost.unavailable(bytes));
    }
    Ok(values)
}

#[implements("FR-038-AC-659")]
pub(super) fn push<T, C: Charge>(
    values: &mut Vec<T>,
    value: T,
    at: CheckedUseLocationLocus,
    cost: &mut C,
) -> Result<(), C::Error> {
    cost.visit(at, 1)?;
    grow(values, 1, at, cost)?;
    values.push(value);
    Ok(())
}

/// Makes room for `additional` items, reserving the new block before the
/// allocator is asked and returning the former block's reservation after.
#[implements("FR-038-AC-659")]
pub(super) fn grow<T, C: Charge>(
    values: &mut Vec<T>,
    additional: usize,
    at: CheckedUseLocationLocus,
    cost: &mut C,
) -> Result<(), C::Error> {
    let required = values.len().saturating_add(additional);
    if required <= values.capacity() {
        return Ok(());
    }
    let capacity = values.capacity().saturating_mul(2).max(4).max(required);
    let bytes = capacity.saturating_mul(std::mem::size_of::<T>());
    let former = values.capacity().saturating_mul(std::mem::size_of::<T>());
    cost.storage(at, bytes)?;
    if values.try_reserve_exact(capacity - values.len()).is_err() {
        cost.release(bytes);
        return Err(cost.unavailable(bytes));
    }
    cost.release(former);
    Ok(())
}

#[implements("FR-038-AC-659")]
#[implements("FR-038-AC-663", "FR-038-AC-666", "FR-038-AC-669")]
pub(super) fn cmp_ids<C: Charge>(
    a: &CheckedNodeId,
    b: &CheckedNodeId,
    at: CheckedUseLocationLocus,
    cost: &mut C,
) -> Result<Ordering, C::Error> {
    use crate::checked_package::shared::NodeComparisonEvent;
    a.cmp_bounded(b, &mut |event| match event {
        NodeComparisonEvent::Step => cost.poll(at),
        NodeComparisonEvent::Reserve(bytes) => cost.storage(at, bytes),
    })
}

pub(super) struct Node<'a> {
    pub(super) key: &'a CheckedNodeId,
    pub(super) kind: CheckedNodeKind,
    pub(super) term: &'a CheckedTerm,
}

pub(super) struct Graph<'a> {
    pub(super) nodes: Vec<Node<'a>>,
    index: &'a super::graph_storage::GraphIndex<'a>,
    pub(super) name: &'a str,
}

impl<'a> Graph<'a> {
    #[implements("FR-038-AC-658")]
    #[implements("FR-038-AC-659")]
    pub(super) fn new<C: Charge>(
        name: &'a str,
        nodes: impl ExactSizeIterator<Item = Node<'a>>,
        index: &'a super::graph_storage::GraphIndex<'a>,
        cost: &mut C,
    ) -> Result<Self, C::Error> {
        let at = CheckedUseLocationLocus::Root;
        cost.visit(at, count(nodes.len()))?;
        let mut held = reserved(nodes.len(), at, cost)?;
        held.extend(nodes);
        Ok(Self {
            nodes: held,
            index,
            name,
        })
    }

    #[implements("FR-038-AC-659")]
    pub(super) fn local<C: Charge>(
        &self,
        id: &CheckedNodeId,
        at: CheckedUseLocationLocus,
        cost: &mut C,
    ) -> Result<bool, C::Error> {
        cost.visit(at, 1)?;
        Ok(id.package.as_ref() == self.name)
    }

    #[implements("FR-038-AC-659")]
    pub(super) fn find<C: Charge>(
        &self,
        id: &CheckedNodeId,
        cost: &mut C,
    ) -> Result<Option<usize>, C::Error> {
        self.index.find_using(id, |position, left, right| {
            cmp_ids(left, right, CheckedUseLocationLocus::Node(position), cost)
        })
    }

    #[implements("FR-038-AC-663")]
    pub(super) fn compare<C: Charge>(
        &self,
        left: usize,
        right: usize,
        cost: &mut C,
    ) -> Result<Ordering, C::Error> {
        cost.visit(CheckedUseLocationLocus::Root, 1)?;
        match (self.index.rank_at(left), self.index.rank_at(right)) {
            (Some(left), Some(right)) => Ok(left.cmp(&right)),
            _ => cmp_ids(
                self.nodes[left].key,
                self.nodes[right].key,
                CheckedUseLocationLocus::Root,
                cost,
            ),
        }
    }
}

#[implements("FR-038-AC-658")]
#[implements("FR-038-AC-659")]
pub(super) fn binding<'a, C: Charge>(
    term: &'a CheckedTerm,
    wanted: &str,
    cost: &mut C,
) -> Result<Option<&'a CheckedTerm>, C::Error> {
    cost.visit(CheckedUseLocationLocus::Root, 1)?;
    let CheckedTerm::Aggregate { members, .. } = term else {
        return Ok(None);
    };
    for member in members {
        cost.visit(CheckedUseLocationLocus::Root, 1)?;
        if let CheckedTerm::Binding { name, value, .. } = member {
            let text = match name.kind() {
                CheckedBindingNameKind::Body => "body",
                CheckedBindingNameKind::Parameters => "parameters",
                CheckedBindingNameKind::Optional => "optional",
                CheckedBindingNameKind::Clause => "clause",
                CheckedBindingNameKind::Other(text) => text,
            };
            if text == wanted {
                return Ok(Some(value));
            }
        }
    }
    Ok(None)
}

#[implements("FR-038-AC-658")]
pub(super) fn arguments(term: &CheckedTerm) -> &[CheckedTerm] {
    match term {
        CheckedTerm::Application { arguments, .. } => arguments,
        _ => &[],
    }
}

#[implements("FR-038-AC-658")]
fn reference(term: &CheckedTerm) -> Option<&CheckedNodeId> {
    match term {
        CheckedTerm::Reference { target } => Some(target),
        _ => None,
    }
}

#[implements("FR-038-AC-658")]
fn members(term: &CheckedTerm) -> &[CheckedTerm] {
    match term {
        CheckedTerm::Aggregate { members, .. } => members,
        _ => &[],
    }
}

#[implements("FR-038-AC-658")]
#[implements("FR-038-AC-659")]
fn operation<C: Charge>(
    term: &CheckedTerm,
    identity: &str,
    cost: &mut C,
) -> Result<bool, C::Error> {
    cost.visit(CheckedUseLocationLocus::Root, 1)?;
    let held = match term {
        CheckedTerm::Application { operation, .. } => operation.identity(),
        _ => None,
    };
    Ok(held == Some(identity))
}

/// Admits the visit of a node before testing it against the shared body term set.
#[implements("FR-038-AC-658")]
#[implements("FR-038-AC-659")]
pub(super) fn expression_term<C: Charge>(
    kind: CheckedNodeKind,
    term: &CheckedTerm,
    at: CheckedUseLocationLocus,
    cost: &mut C,
) -> Result<bool, C::Error> {
    cost.visit(at, 1)?;
    Ok(is_term(kind, term))
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Mode {
    Formula,
    Expression,
    Interval(usize),
}

#[derive(Clone, Copy)]
enum Task<'a> {
    Term(&'a CheckedTerm),
    Enter(usize),
    Exit(usize),
}

pub(super) struct Walk<'a> {
    pending: Vec<Task<'a>>,
    active: Vec<u64>,
    epoch: u64,
    mode: Mode,
}

/// A repeated active node is distinct from a previously completed shared edge.
pub(super) enum Step {
    Node(usize),
    Cycle(usize),
    End,
}

impl<'a> Walk<'a> {
    #[implements("FR-038-AC-658")]
    #[implements("FR-038-AC-659")]
    #[cfg(test)]
    pub(super) fn new<C: Charge>(
        graph: &Graph<'a>,
        start: &'a CheckedTerm,
        mode: Mode,
        cost: &mut C,
    ) -> Result<Self, C::Error> {
        let mut walk = Self::empty(graph, cost)?;
        walk.reset(start, mode, cost)?;
        Ok(walk)
    }

    #[implements("FR-038-AC-663")]
    pub(super) fn empty<C: Charge>(graph: &Graph<'a>, cost: &mut C) -> Result<Self, C::Error> {
        let at = CheckedUseLocationLocus::Root;
        cost.visit(at, count(graph.nodes.len()))?;
        let mut active = reserved(graph.nodes.len(), at, cost)?;
        active.resize(graph.nodes.len(), 0);
        Ok(Self {
            pending: Vec::new(),
            active,
            epoch: 1,
            mode: Mode::Expression,
        })
    }

    /// Start another root without clearing a graph-sized active table. Stamps
    /// belong only to the current path; completed shared edges are revisited.
    #[implements("FR-038-AC-663")]
    #[implements("FR-038-AC-677", "FSpec-FR-322-AC-662", "FSpec-FR-322-AC-666")]
    pub(super) fn reset<C: Charge>(
        &mut self,
        start: &'a CheckedTerm,
        mode: Mode,
        cost: &mut C,
    ) -> Result<(), C::Error> {
        let at = CheckedUseLocationLocus::Root;
        cost.visit(at, count(self.pending.len()).saturating_add(1))?;
        self.pending.clear();
        if let Some(epoch) = self.epoch.checked_add(1) {
            self.epoch = epoch;
        } else {
            cost.visit(at, count(self.active.len()))?;
            self.active.fill(0);
            self.epoch = 1;
        }
        self.mode = mode;
        let first = match mode {
            Mode::Interval(position) => Task::Enter(position),
            Mode::Formula | Mode::Expression => Task::Term(start),
        };
        push(&mut self.pending, first, at, cost)
    }

    #[implements("FR-038-AC-658")]
    #[implements("FR-038-AC-659")]
    #[implements("FR-038-AC-677", "FSpec-FR-322-AC-662", "FSpec-FR-322-AC-666")]
    pub(super) fn next<C: Charge>(
        &mut self,
        graph: &Graph<'a>,
        cost: &mut C,
    ) -> Result<Step, C::Error> {
        while !self.pending.is_empty() {
            cost.visit(CheckedUseLocationLocus::Root, 1)?;
            let Some(task) = self.pending.pop() else {
                return Ok(Step::End);
            };
            match task {
                Task::Exit(position) => self.active[position] = 0,
                Task::Enter(position) => {
                    let at = CheckedUseLocationLocus::Node(position);
                    cost.visit(at, 1)?;
                    if self.active[position] == self.epoch {
                        return Ok(Step::Cycle(position));
                    }
                    self.active[position] = self.epoch;
                    push(&mut self.pending, Task::Exit(position), at, cost)?;
                    let node = &graph.nodes[position];
                    let bearing = match self.mode {
                        Mode::Formula => {
                            node.kind == CheckedNodeKind::Temporal(TemporalForm::Formula)
                        }
                        Mode::Expression => expression_term(node.kind, node.term, at, cost)?,
                        Mode::Interval(_) => true,
                    };
                    let stop = matches!(self.mode, Mode::Interval(_))
                        || is_protocol_reference(node.kind)
                        || self.mode == Mode::Formula
                            && (operation(node.term, "filament.op.temporal.holds", cost)?
                                || operation(node.term, "filament.op.temporal.aggregate", cost)?);
                    if !stop {
                        push(&mut self.pending, Task::Term(node.term), at, cost)?;
                    }
                    if bearing {
                        return Ok(Step::Node(position));
                    }
                }
                Task::Term(term) => {
                    cost.visit(CheckedUseLocationLocus::Root, 1)?;
                    match term {
                        CheckedTerm::Reference { target } => {
                            if !graph.local(target, CheckedUseLocationLocus::Root, cost)? {
                                continue;
                            }
                            if let Some(position) = graph.find(target, cost)? {
                                let kind = graph.nodes[position].kind;
                                let follows = match self.mode {
                                    Mode::Formula => {
                                        kind == CheckedNodeKind::Temporal(TemporalForm::Formula)
                                    }
                                    Mode::Expression => follows_location_node(kind),
                                    Mode::Interval(_) => false,
                                };
                                if follows {
                                    push(
                                        &mut self.pending,
                                        Task::Enter(position),
                                        CheckedUseLocationLocus::Node(position),
                                        cost,
                                    )?;
                                }
                            }
                        }
                        CheckedTerm::Application { arguments, .. } => {
                            for child in arguments.iter().rev() {
                                push(
                                    &mut self.pending,
                                    Task::Term(child),
                                    CheckedUseLocationLocus::Root,
                                    cost,
                                )?;
                            }
                        }
                        CheckedTerm::Aggregate { members, .. } => {
                            for child in members.iter().rev() {
                                push(
                                    &mut self.pending,
                                    Task::Term(child),
                                    CheckedUseLocationLocus::Root,
                                    cost,
                                )?;
                            }
                        }
                        CheckedTerm::Binding { value, .. } => push(
                            &mut self.pending,
                            Task::Term(value),
                            CheckedUseLocationLocus::Root,
                            cost,
                        )?,
                        _ => {}
                    }
                }
            }
        }
        Ok(Step::End)
    }
}

/// Borrowed root metadata; source claim identity and location are never inferred.
#[derive(Clone, Copy)]
pub(super) struct Root<'a> {
    pub(super) position: usize,
    pub(super) occurrence: u64,
    pub(super) slot: Slot,
    pub(super) region: &'a CheckedSourceRegion,
    pub(super) start: &'a CheckedTerm,
    pub(super) mode: Mode,
}

impl Root<'_> {
    #[implements("FR-038-AC-657")]
    #[implements("FR-038-AC-659")]
    pub(super) fn compare<C: Charge>(
        &self,
        other: &Self,
        graph: &Graph<'_>,
        cost: &mut C,
    ) -> Result<Ordering, C::Error> {
        cost.visit(CheckedUseLocationLocus::Root, 1)?;
        Ok(graph
            .compare(self.position, other.position, cost)?
            .then(self.occurrence.cmp(&other.occurrence))
            .then(self.slot.cmp(&other.slot)))
    }
}

pub(super) enum RootsError<E> {
    Budget(E),
    Cycle(usize),
}
impl<E> From<E> for RootsError<E> {
    #[implements("FR-038-AC-659")]
    fn from(value: E) -> Self {
        Self::Budget(value)
    }
}

/// Extract only roots owned by named claim occurrences. The caller supplies
/// already-admitted claim names and whole declaration regions.
#[implements("FR-038-AC-658")]
#[implements("FR-038-AC-659")]
#[implements(
    "FR-038-AC-677",
    "FSpec-FR-322-AC-662",
    "FSpec-FR-322-AC-664",
    "FSpec-FR-322-AC-666"
)]
pub(super) fn roots<'a, C: Charge>(
    graph: &Graph<'a>,
    names: impl Iterator<Item = (&'a CheckedNodeId, u64, &'a CheckedSourceRegion, usize)>,
    cost: &mut C,
    walking: &mut Walk<'a>,
) -> Result<Vec<Root<'a>>, RootsError<C::Error>> {
    let mut owners = Vec::new();
    for (declaration, occurrence, region, position) in names {
        cost.visit(CheckedUseLocationLocus::Root, 1)?;
        push(
            &mut owners,
            (declaration, occurrence, region, position),
            CheckedUseLocationLocus::Root,
            cost,
        )?;
    }
    let order = sort_indices(owners.len(), cost, |a, b, cost| {
        cost.visit(CheckedUseLocationLocus::Root, 1)?;
        Ok(graph
            .compare(owners[a].3, owners[b].3, cost)?
            .then(owners[a].1.cmp(&owners[b].1)))
    })?;
    let mut roots = Vec::new();
    for at in order {
        let (_declaration, occurrence, region, position) = owners[at];
        let owner_position = position;
        let node = &graph.nodes[position];
        let mut clause = None;
        let mut formula = None;
        match node.kind {
            CheckedNodeKind::Temporal(TemporalForm::TemporalClause) => clause = Some(node.term),
            CheckedNodeKind::State(StateForm::StateClause) => {
                if let Some(start) = arguments(node.term).get(2) {
                    push(
                        &mut roots,
                        Root {
                            position: owner_position,
                            occurrence,
                            slot: Slot::StateCondition,
                            region,
                            start,
                            mode: Mode::Expression,
                        },
                        CheckedUseLocationLocus::Root,
                        cost,
                    )?;
                }
            }
            CheckedNodeKind::Claim(ClaimForm::Hyperproperty) => {
                if let Some(matched) = binding(node.term, "match", cost)? {
                    for (index, start) in members(matched).iter().enumerate() {
                        push(
                            &mut roots,
                            Root {
                                position: owner_position,
                                occurrence,
                                slot: Slot::HyperMatch {
                                    index: count(index),
                                },
                                region,
                                start,
                                mode: Mode::Expression,
                            },
                            CheckedUseLocationLocus::Root,
                            cost,
                        )?;
                    }
                }
                if let Some(body) = binding(node.term, "body", cost)? {
                    let target = if let Some(id) = reference(body) {
                        graph.find(id, cost)?
                    } else {
                        None
                    };
                    if target.is_some_and(|at| {
                        graph.nodes[at].kind
                            == CheckedNodeKind::Temporal(TemporalForm::TemporalClause)
                    }) {
                        clause = target.map(|at| graph.nodes[at].term);
                    } else {
                        push(
                            &mut roots,
                            Root {
                                position: owner_position,
                                occurrence,
                                slot: Slot::HyperBody,
                                region,
                                start: body,
                                mode: Mode::Expression,
                            },
                            CheckedUseLocationLocus::Root,
                            cost,
                        )?;
                    }
                }
            }
            CheckedNodeKind::Claim(ClaimForm::ProbabilisticClaim) => {
                if let Some(form) = binding(node.term, "form", cost)? {
                    if let Some(event) = binding(form, "event", cost)? {
                        formula = binding(event, "formula", cost)?;
                    }
                }
                if let Some(activation) = binding(node.term, "activation", cost)? {
                    if let Some(start) = binding(activation, "guard", cost)? {
                        push(
                            &mut roots,
                            Root {
                                position: owner_position,
                                occurrence,
                                slot: Slot::ActivationGuard,
                                region,
                                start,
                                mode: Mode::Expression,
                            },
                            CheckedUseLocationLocus::Root,
                            cost,
                        )?;
                    }
                }
            }
            _ => {}
        }
        if let Some(clause) = clause {
            let args = arguments(clause);
            formula = args.get(5);
            if let Some(activation) = args.get(2) {
                if let Some(start) = binding(activation, "guard", cost)? {
                    push(
                        &mut roots,
                        Root {
                            position: owner_position,
                            occurrence,
                            slot: Slot::ActivationGuard,
                            region,
                            start,
                            mode: Mode::Expression,
                        },
                        CheckedUseLocationLocus::Root,
                        cost,
                    )?;
                }
            }
            if let Some(captures) = args.get(3) {
                for (index, capture) in members(captures).iter().enumerate() {
                    if let CheckedTerm::Binding { value: start, .. } = capture {
                        push(
                            &mut roots,
                            Root {
                                position: owner_position,
                                occurrence,
                                slot: Slot::Capture {
                                    index: count(index),
                                },
                                region,
                                start,
                                mode: Mode::Expression,
                            },
                            CheckedUseLocationLocus::Root,
                            cost,
                        )?;
                    }
                }
            }
        }
        if let Some(start) = formula {
            push(
                &mut roots,
                Root {
                    position: owner_position,
                    occurrence,
                    slot: Slot::Formula,
                    region,
                    start,
                    mode: Mode::Formula,
                },
                CheckedUseLocationLocus::Root,
                cost,
            )?;
            walking.reset(start, Mode::Formula, cost)?;
            let mut ordinal = 0;
            loop {
                let position = match walking.next(graph, cost)? {
                    Step::End => break,
                    Step::Cycle(at) => return Err(RootsError::Cycle(at)),
                    Step::Node(at) => at,
                };
                let term = graph.nodes[position].term;
                if super::temporal_intervals::interval(term).is_some() {
                    push(
                        &mut roots,
                        Root {
                            position: owner_position,
                            occurrence,
                            slot: Slot::TemporalInterval {
                                formula_ordinal: ordinal,
                            },
                            region,
                            start: term,
                            mode: Mode::Interval(position),
                        },
                        CheckedUseLocationLocus::Root,
                        cost,
                    )?;
                }
                if operation(term, "filament.op.temporal.holds", cost)? {
                    if let Some(start) = arguments(term).first() {
                        push(
                            &mut roots,
                            Root {
                                position: owner_position,
                                occurrence,
                                slot: Slot::Holds {
                                    formula_ordinal: ordinal,
                                },
                                region,
                                start,
                                mode: Mode::Expression,
                            },
                            CheckedUseLocationLocus::Root,
                            cost,
                        )?;
                    }
                } else if operation(term, "filament.op.temporal.aggregate", cost)? {
                    if let Some(aggregate) = arguments(term).first() {
                        for (name, slot) in [
                            (
                                "predicate",
                                Slot::AggregatePredicate {
                                    formula_ordinal: ordinal,
                                },
                            ),
                            (
                                "value",
                                Slot::AggregateValue {
                                    formula_ordinal: ordinal,
                                },
                            ),
                            (
                                "filter",
                                Slot::AggregateFilter {
                                    formula_ordinal: ordinal,
                                },
                            ),
                            (
                                "threshold",
                                Slot::AggregateThreshold {
                                    formula_ordinal: ordinal,
                                },
                            ),
                        ] {
                            if let Some(start) = binding(aggregate, name, cost)? {
                                push(
                                    &mut roots,
                                    Root {
                                        position: owner_position,
                                        occurrence,
                                        slot,
                                        region,
                                        start,
                                        mode: Mode::Expression,
                                    },
                                    CheckedUseLocationLocus::Root,
                                    cost,
                                )?;
                            }
                        }
                    }
                }
                ordinal += 1;
            }
        }
    }
    let order = sort_indices(roots.len(), cost, |a, b, cost| {
        roots[a].compare(&roots[b], graph, cost)
    })?;
    let at = CheckedUseLocationLocus::Root;
    let mut ordered = reserved(roots.len(), at, cost)?;
    ordered.extend(order.into_iter().map(|at| roots[at]));
    Ok(ordered)
}

/// Stable natural merge sort with leased storage and fallible comparisons.
#[implements("FR-038-AC-659", "FR-358-AC-12")]
pub(super) fn sort_indices<C: Charge>(
    len: usize,
    cost: &mut C,
    compare: impl FnMut(usize, usize, &mut C) -> Result<Ordering, C::Error>,
) -> Result<Vec<usize>, C::Error> {
    let at = CheckedUseLocationLocus::Root;
    cost.visit(at, count(len))?;
    let mut order = reserved(len, at, cost)?;
    order.extend(0..len);
    let buffer = reserved(len, at, cost)?;
    sort_prepared_indices(order, buffer, cost, compare)
}

/// The existing merge owner over caller-prepared scalar buffers. Historical
/// admission and bounded SDK preparation share every ordering step.
#[implements("FR-038-AC-666", "FR-038-AC-669")]
pub(super) fn sort_prepared_indices<C: Charge>(
    order: Vec<usize>,
    buffer: Vec<usize>,
    cost: &mut C,
    compare: impl FnMut(usize, usize, &mut C) -> Result<Ordering, C::Error>,
) -> Result<Vec<usize>, C::Error> {
    sort_prepared_values(order, buffer, cost, compare)
}

/// The single fallible merge machine, also used by the original graph index.
/// Each pass pairs maximal ordered runs, so a fixed number of input runs
/// needs linear work rather than a pass for every power of the input length.
#[implements("FR-038-AC-597", "FR-038-AC-663", "FR-038-AC-666", "FR-038-AC-669")]
pub(super) fn sort_prepared_values<T: Copy, C: Charge>(
    mut order: Vec<T>,
    mut buffer: Vec<T>,
    cost: &mut C,
    mut compare: impl FnMut(T, T, &mut C) -> Result<Ordering, C::Error>,
) -> Result<Vec<T>, C::Error> {
    let at = CheckedUseLocationLocus::Root;
    let len = order.len();
    if len < 2 {
        return Ok(order);
    }
    loop {
        let mut mid = ordered_run_end(&mut order, 0, cost, &mut compare)?;
        if mid == len {
            return Ok(order);
        }
        buffer.clear();
        let mut base = 0;
        let mut merged_runs = 0;
        while base < len {
            let end = ordered_run_end(&mut order, mid, cost, &mut compare)?;
            let mut left = base;
            let mut right = mid;
            while left < mid || right < end {
                cost.visit(at, 1)?;
                if right == end
                    || (left < mid
                        && compare(order[left], order[right], cost)? != Ordering::Greater)
                {
                    buffer.push(order[left]);
                    left += 1;
                } else {
                    buffer.push(order[right]);
                    right += 1;
                }
            }
            merged_runs += 1;
            base = end;
            if base < len {
                mid = ordered_run_end(&mut order, base, cost, &mut compare)?;
            }
        }
        std::mem::swap(&mut order, &mut buffer);
        if merged_runs == 1 {
            return Ok(order);
        }
    }
}

/// Prepare an ascending run, reversing only a strict descent.
#[implements("FR-038-AC-597", "FR-038-AC-663", "FR-038-AC-669")]
fn ordered_run_end<T: Copy, C: Charge>(
    order: &mut [T],
    start: usize,
    cost: &mut C,
    compare: &mut impl FnMut(T, T, &mut C) -> Result<Ordering, C::Error>,
) -> Result<usize, C::Error> {
    let mut end = start.saturating_add(1).min(order.len());
    if end == order.len() {
        return Ok(end);
    }
    let at = CheckedUseLocationLocus::Root;
    cost.visit(at, 1)?;
    let descending = compare(order[start], order[end], cost)?.is_gt();
    end += 1;
    while end < order.len() {
        cost.visit(at, 1)?;
        let next = compare(order[end - 1], order[end], cost)?;
        if (descending && !next.is_gt()) || (!descending && next.is_gt()) {
            break;
        }
        end += 1;
    }
    if descending {
        // Only strict descents can reverse: equal keys must keep their
        // original order.
        let (mut left, mut right) = (start, end - 1);
        while left < right {
            cost.visit(at, 1)?;
            order.swap(left, right);
            left += 1;
            right -= 1;
        }
    }
    Ok(end)
}

#[cfg(test)]
mod tests {
    use super::super::ExpressionForm;
    use super::*;
    use ix_trace_rs::trace;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum ComparisonEvent {
        Visit(u64),
        Reserve(usize),
    }

    /// Records every admission event of a comparison and refuses the event at
    /// position `deny_at`, when set.
    struct ComparisonCharge {
        events: Vec<(CheckedUseLocationLocus, ComparisonEvent)>,
        deny_at: Option<usize>,
        denied: Option<(CheckedUseLocationLocus, ComparisonEvent)>,
    }
    impl ComparisonCharge {
        fn new() -> Self {
            Self {
                events: Vec::new(),
                deny_at: None,
                denied: None,
            }
        }
        fn denying_at(position: usize) -> Self {
            Self {
                deny_at: Some(position),
                ..Self::new()
            }
        }
        fn reserved(&self) -> usize {
            self.events
                .iter()
                .map(|(_, event)| match event {
                    ComparisonEvent::Reserve(bytes) => *bytes,
                    ComparisonEvent::Visit(_) => 0,
                })
                .sum()
        }
        fn event(
            &mut self,
            at: CheckedUseLocationLocus,
            event: ComparisonEvent,
        ) -> Result<(), &'static str> {
            if self.deny_at == Some(self.events.len()) {
                self.denied.get_or_insert((at, event));
                return Err("original comparison denial");
            }
            self.events.push((at, event));
            Ok(())
        }
    }

    struct BoundedComparison<'a> {
        bounds: &'a filament_exact::Bounds,
        lease: filament_exact::StorageLease,
    }

    impl<'a> BoundedComparison<'a> {
        fn new(
            bounds: &'a filament_exact::Bounds,
            storage: &filament_exact::StorageBudget,
        ) -> Self {
            Self {
                bounds,
                lease: storage.reserve(0).expect("empty lease is admitted"),
            }
        }
    }

    impl Charge for BoundedComparison<'_> {
        type Error = filament_exact::Stop;

        fn visit(&mut self, _: CheckedUseLocationLocus, _: u64) -> Result<(), Self::Error> {
            self.bounds.poll()
        }

        fn storage(&mut self, _: CheckedUseLocationLocus, bytes: usize) -> Result<(), Self::Error> {
            self.bounds.poll()?;
            self.lease
                .resize(self.lease.bytes().saturating_add(bytes as u64))
        }

        fn release(&mut self, bytes: usize) {
            self.lease
                .resize(self.lease.bytes().saturating_sub(bytes as u64))
                .expect("shrinking a lease is admitted");
        }

        fn unavailable(&mut self, bytes: usize) -> Self::Error {
            filament_exact::Stop::Physical(filament_exact::PhysicalStop::Allocation {
                requested_bytes: bytes,
            })
        }
    }
    impl Charge for ComparisonCharge {
        type Error = &'static str;
        fn visit(&mut self, at: CheckedUseLocationLocus, visits: u64) -> Result<(), Self::Error> {
            self.event(at, ComparisonEvent::Visit(visits))
        }
        fn storage(
            &mut self,
            at: CheckedUseLocationLocus,
            bytes: usize,
        ) -> Result<(), Self::Error> {
            self.event(at, ComparisonEvent::Reserve(bytes))
        }
        fn release(&mut self, _: usize) {}
        fn unavailable(&mut self, _: usize) -> Self::Error {
            "allocation unavailable"
        }
    }

    fn comparison_key(path: Vec<super::super::CheckedNodePathSegment>) -> CheckedNodeId {
        CheckedNodeId {
            package: "p".into(),
            path,
            ordinal: 0,
        }
    }

    fn comparison_chain(depth: usize) -> CheckedNodeId {
        use super::super::CheckedNodePathSegment as Segment;
        let mut id = comparison_key(vec![Segment::Name("leaf".into())]);
        for _ in 0..depth {
            id = comparison_key(vec![Segment::Node(std::sync::Arc::new(id))]);
        }
        id
    }

    #[test]
    #[trace("FR-038-AC-659", "FR-038-AC-663", "FR-038-AC-666", "FR-038-AC-669")]
    fn consuming_comparison_stops_at_the_native_deciding_prefix() {
        use super::super::CheckedNodePathSegment as Segment;
        let at = CheckedUseLocationLocus::Node(19);
        let shallow = [
            comparison_key(vec![Segment::Name("a".into())]),
            comparison_key(vec![Segment::Name("z".into())]),
        ];
        let nested = comparison_chain(128);
        let deep = shallow.clone().map(|mut key| {
            key.path
                .push(Segment::Node(std::sync::Arc::new(nested.clone())));
            key
        });
        let mut first = ComparisonCharge::new();
        let mut second = ComparisonCharge::new();
        assert_eq!(
            cmp_ids(&shallow[0], &shallow[1], at, &mut first),
            Ok(Ordering::Less)
        );
        assert_eq!(
            cmp_ids(&deep[0], &deep[1], at, &mut second),
            Ok(Ordering::Less)
        );
        assert_eq!(
            first.events, second.events,
            "unvisited tails cause no admission event or allocation"
        );
        assert!(first
            .events
            .iter()
            .all(|(locus, event)| *locus == at && matches!(event, ComparisonEvent::Visit(_))));
    }

    #[test]
    #[trace("FR-038-AC-659", "FR-038-AC-663", "FR-038-AC-666")]
    fn consuming_comparison_keeps_native_mixed_segment_order_and_value_equality() {
        use super::super::CheckedNodePathSegment as Segment;
        let keys = [
            comparison_key(vec![Segment::Name("z".into())]),
            comparison_key(vec![Segment::Index(3)]),
            comparison_key(vec![Segment::Operand(1)]),
            comparison_key(vec![Segment::Dependency {
                package: "dep".into(),
                node: 2,
            }]),
            comparison_key(vec![Segment::Node(std::sync::Arc::new(comparison_chain(
                8,
            )))]),
        ];
        for (left, a) in keys.iter().enumerate() {
            for (right, b) in keys.iter().enumerate() {
                assert_eq!(
                    cmp_ids(
                        a,
                        b,
                        CheckedUseLocationLocus::Root,
                        &mut ComparisonCharge::new()
                    ),
                    Ok(left.cmp(&right))
                );
            }
        }
        assert_eq!(
            cmp_ids(
                &comparison_chain(32),
                &comparison_chain(32),
                CheckedUseLocationLocus::Root,
                &mut ComparisonCharge::new()
            ),
            Ok(Ordering::Equal)
        );
    }

    #[test]
    #[trace("FR-038-AC-659", "FR-038-AC-663", "FR-038-AC-669")]
    fn consuming_comparison_denials_keep_the_original_prefix_and_typed_stops() {
        let left = comparison_chain(12);
        let right = comparison_chain(12);
        let at = CheckedUseLocationLocus::Node(19);
        let mut measured = ComparisonCharge::new();
        assert_eq!(
            cmp_ids(&left, &right, at, &mut measured),
            Ok(Ordering::Equal)
        );
        assert!(
            measured.reserved() > 0,
            "a nested comparison reserves its stack"
        );
        assert!(measured
            .events
            .iter()
            .any(|(_, event)| matches!(event, ComparisonEvent::Visit(_))));
        assert!(measured
            .events
            .iter()
            .any(|(_, event)| matches!(event, ComparisonEvent::Reserve(_))));

        // An event refused at any position returns the caller's own error
        // after exactly the events that preceded it.
        for cut in 0..measured.events.len() {
            let mut denied = ComparisonCharge::denying_at(cut);
            assert_eq!(
                cmp_ids(&left, &right, at, &mut denied),
                Err("original comparison denial")
            );
            assert_eq!(denied.events, measured.events[..cut]);
            assert_eq!(denied.denied, Some(measured.events[cut]));
            assert_eq!(measured.events[cut].0, at);
        }
        let mut beyond = ComparisonCharge::denying_at(measured.events.len());
        assert_eq!(cmp_ids(&left, &right, at, &mut beyond), Ok(Ordering::Equal));
        assert_eq!(beyond.events, measured.events);

        use filament_exact::{CancelCause, PhysicalStop, Stop, StorageBudget, StorageClass};
        let needed = measured.reserved() as u64;
        let bounds = crate::exact_fixture::bounds();
        let exact_storage = StorageBudget::new(StorageClass::Workspace, needed);
        let mut exact_charge = BoundedComparison::new(&bounds, &exact_storage);
        assert_eq!(
            cmp_ids(&left, &right, at, &mut exact_charge),
            Ok(Ordering::Equal)
        );
        assert_eq!(
            exact_storage.live(),
            needed,
            "comparison scratch stays leased"
        );
        drop(exact_charge);
        assert_eq!(exact_storage.live(), 0);

        let short_storage = StorageBudget::new(StorageClass::Workspace, needed - 1);
        let mut short_charge = BoundedComparison::new(&bounds, &short_storage);
        let Err(Stop::Physical(PhysicalStop::WorkspaceLimit { bound, .. })) =
            cmp_ids(&left, &right, at, &mut short_charge)
        else {
            panic!("a storage bound below the need is a typed workspace stop");
        };
        assert_eq!(bound, needed - 1);
        drop(short_charge);
        assert_eq!(short_storage.live(), 0);

        let cancelled_bounds = crate::exact_fixture::bounds();
        cancelled_bounds.cancel().cancel(CancelCause::Deadline);
        let cancelled_storage = StorageBudget::new(StorageClass::Workspace, needed);
        let mut cancelled_charge = BoundedComparison::new(&cancelled_bounds, &cancelled_storage);
        assert!(matches!(
            cmp_ids(&left, &right, at, &mut cancelled_charge),
            Err(Stop::Cancelled {
                cause: CancelCause::Deadline
            })
        ));
        drop(cancelled_charge);
        assert_eq!(cancelled_storage.live(), 0);
    }

    #[derive(Default)]
    struct SortCharge {
        visits: u64,
        limit: u64,
    }

    impl Charge for SortCharge {
        type Error = &'static str;
        fn visit(&mut self, _: CheckedUseLocationLocus, visits: u64) -> Result<(), Self::Error> {
            if visits > self.limit - self.visits {
                return Err("original visit denial");
            }
            self.visits += visits;
            Ok(())
        }
        fn storage(&mut self, _: CheckedUseLocationLocus, _: usize) -> Result<(), Self::Error> {
            Ok(())
        }
        fn release(&mut self, _: usize) {}
        fn unavailable(&mut self, _: usize) -> Self::Error {
            "allocation unavailable"
        }
    }

    #[test]
    #[trace("FR-038-AC-663", "FR-038-AC-669")]
    fn natural_sort_preserves_stable_order_for_runs_mixed_reverse_and_duplicates() {
        for keys in [
            vec![],
            vec![1],
            vec![0, 1, 2, 3, 4, 5],
            vec![3, 4, 5, 0, 1, 2],
            vec![5, 4, 3, 2, 1, 0],
            vec![3, 3, 2, 2, 1, 1],
            vec![3, 1, 3, 0, 1, 3, 2, 0],
        ] {
            let input: Vec<_> = keys
                .into_iter()
                .enumerate()
                .map(|(i, key)| (key, i))
                .collect();
            let mut expected = input.clone();
            expected.sort_by_key(|(key, _)| *key);
            let mut cost = SortCharge {
                limit: 1000,
                ..SortCharge::default()
            };
            let buffer = Vec::with_capacity(input.len());
            let sorted = sort_prepared_values(input, buffer, &mut cost, |a, b, cost| {
                cost.visit(CheckedUseLocationLocus::Root, 1)?;
                Ok(a.0.cmp(&b.0))
            })
            .unwrap();
            assert_eq!(
                sorted, expected,
                "equal keys retain their original positions"
            );
        }
    }

    #[test]
    #[trace("FR-038-AC-663", "FR-038-AC-669")]
    fn natural_sort_returns_original_comparison_and_first_visit_errors() {
        let mut cost = SortCharge {
            limit: 1000,
            ..SortCharge::default()
        };
        let result = sort_prepared_values(
            vec![2, 0, 1],
            Vec::with_capacity(3),
            &mut cost,
            |_, _, _| Err("original cancellation"),
        );
        assert_eq!(result, Err("original cancellation"));

        // The caller can admit the initial inspection but not the comparator's
        // next visit. The admitted prefix and the original denial are kept.
        let mut cost = SortCharge {
            limit: 1,
            ..SortCharge::default()
        };
        let result = sort_prepared_values(
            vec![2, 0, 1],
            Vec::with_capacity(3),
            &mut cost,
            |a, b, cost| {
                cost.visit(CheckedUseLocationLocus::Root, 1)?;
                Ok(a.cmp(&b))
            },
        );
        assert_eq!(result, Err("original visit denial"));
        assert_eq!(cost.visits, 1);
    }

    #[test]
    #[trace("TC-495", "FR-038-AC-659", "FR-038-AC-663")]
    fn tc495_active_path_cycle_is_reported_at_the_repeated_node() {
        let id: CheckedNodeId = serde_json::from_value(
            serde_json::json!({"package":"local","path":["cycle"],"ordinal":0}),
        )
        .unwrap();
        let mut ids = vec![id];
        ids.extend((0..1000).map(|at| {
            serde_json::from_value::<CheckedNodeId>(
                serde_json::json!({"package":"local","path":[format!("padding-{at}")],"ordinal":0}),
            )
            .unwrap()
        }));
        let term = CheckedTerm::Reference {
            target: ids[0].clone(),
        };
        let bounds = crate::exact_fixture::bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 1 << 30);
        let index =
            super::super::graph_storage::GraphIndex::build_bounded(ids.iter(), &bounds, &storage)
                .unwrap();
        let mut cost = BoundedComparison::new(&bounds, &storage);
        let graph = Graph::new(
            "local",
            ids.iter().map(|id| Node {
                key: id,
                kind: CheckedNodeKind::Expression(ExpressionForm::Binary),
                term: &term,
            }),
            &index,
            &mut cost,
        )
        .unwrap();
        let mut walk = Walk::new(&graph, &term, Mode::Expression, &mut cost).unwrap();
        assert!(matches!(
            walk.next(&graph, &mut cost).unwrap(),
            Step::Node(0)
        ));
        assert!(matches!(
            walk.next(&graph, &mut cost).unwrap(),
            Step::Cycle(0)
        ));
        for _ in 0..256 {
            walk.reset(&term, Mode::Expression, &mut cost).unwrap();
            assert!(
                matches!(walk.next(&graph, &mut cost).unwrap(), Step::Node(0)),
                "old active stamps and pending exits do not leak into another root"
            );
            assert!(matches!(
                walk.next(&graph, &mut cost).unwrap(),
                Step::Cycle(0)
            ));
        }
    }
    #[test]
    #[trace("TC-495", "FR-038-AC-659")]
    fn tc495_cycle_precedence_uses_the_merged_canonical_owner_order() {
        use serde_json::json;
        let id = |name: &str| {
            serde_json::from_value::<CheckedNodeId>(
                json!({"package":"local","path":[name],"ordinal":0}),
            )
            .unwrap()
        };
        let ids = [id("z-root"), id("z-formula"), id("a-root"), id("a-formula")];
        let reference = |id: &CheckedNodeId| json!({"term":"reference","target":id});
        let application = |operator: &str, identity: &str, arguments: Vec<serde_json::Value>| {
            serde_json::from_value::<CheckedTerm>(json!({"term":"application","operator":operator,"operation":{"identity":identity,"laws":[],"mode":null,"member":null,"leaves":[]},"result_type":id("boolean"),"arguments":arguments})).unwrap()
        };
        let clause = |target: &CheckedNodeId| {
            let mut args = vec![json!({"term":"aggregate","members":[]}); 5];
            args.push(reference(target));
            application("temporal", "filament.op.temporal.clause", args)
        };
        let terms = [
            clause(&ids[1]),
            application(
                "temporal_formula",
                "filament.op.temporal.not",
                vec![reference(&ids[1])],
            ),
            clause(&ids[3]),
            application(
                "temporal_formula",
                "filament.op.temporal.not",
                vec![reference(&ids[3])],
            ),
        ];
        let kinds = [
            TemporalForm::TemporalClause,
            TemporalForm::Formula,
            TemporalForm::TemporalClause,
            TemporalForm::Formula,
        ];
        let bounds = crate::exact_fixture::bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 1 << 30);
        let index =
            super::super::graph_storage::GraphIndex::build_bounded(ids.iter(), &bounds, &storage)
                .unwrap();
        let mut cost = BoundedComparison::new(&bounds, &storage);
        let graph = Graph::new(
            "local",
            ids.iter()
                .zip(terms.iter())
                .zip(kinds.iter())
                .map(|((id, term), kind)| Node {
                    key: id,
                    kind: CheckedNodeKind::Temporal(*kind),
                    term,
                }),
            &index,
            &mut cost,
        )
        .unwrap();
        let region: CheckedSourceRegion = serde_json::from_value(
            json!({"source":{"authority":"local","identity":"source"},"start":0,"end":20}),
        )
        .unwrap();
        let owners = [(&ids[0], 0, &region, 0), (&ids[2], 0, &region, 2)];
        let mut walking = Walk::empty(&graph, &mut cost).unwrap();
        assert!(matches!(
            roots(&graph, owners.into_iter(), &mut cost, &mut walking),
            Err(RootsError::Cycle(3))
        ));
    }

    #[test]
    #[trace("TC-495", "FR-038-AC-659")]
    fn tc495_a_hundred_thousand_deltas_retain_one_current_path() {
        use super::super::{CheckedKeyOrdinal, CheckedUseLocation};
        let bounds = crate::exact_fixture::bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 1 << 30);
        let mut cost = BoundedComparison::new(&bounds, &storage);
        let empty = CheckedUseLocation {
            up: 0,
            down: Vec::new(),
        };
        let append = CheckedUseLocation {
            up: 0,
            down: vec![CheckedKeyOrdinal::Safe(0)],
        };
        let mut path = Vec::new();
        for visit in 0..100_000 {
            assert!(super::super::use_locations::delta(
                &mut path,
                if visit == 0 { &empty } else { &append },
                visit,
                &mut cost
            )
            .unwrap());
            assert_eq!(path.len(), visit);
        }
    }
}
