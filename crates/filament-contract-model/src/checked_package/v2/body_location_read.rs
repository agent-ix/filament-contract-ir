// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bounded, lazy reconstruction of admitted function-body locations.

use super::body_locations::{in_body_scope, is_term};
use super::checked_term_data::{
    CheckedBodyLocationOrigin, CheckedBodySemanticLocation, CheckedKeyOrdinal,
};
use super::traversal_budget::{CheckedNativeTraversalBudget, CheckedTraversalBudget};
use super::{
    CheckedBindingNameKind, CheckedNodeId, CheckedNodeKind, CheckedPackageV2, CheckedTerm,
    NativeJoinLocus, NativeJoinLocusSource,
};
use filament_exact::{Bounds, Needed, PhysicalStop, Stop, StorageBudget, StorageLease};
use ix_trace_rs::implements;
use std::cmp::Ordering;

/// Why a function's reconstructed body locations could not be read.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum CheckedBodyLocationReadError {
    /// The package retained no captured body-location array.
    #[error("body location data is unavailable")]
    Unavailable,
    /// The selected local function has no body walk.
    #[error("the selected function has no body walk")]
    MissingFunction,
    /// An expected captured row is unavailable.
    #[error("the body walk has no captured row")]
    MissingRow,
}

/// Stable class of a generic caller-bounded cursor error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedBodyLocationCursorErrorCode {
    /// A semantic body-reader failure.
    Read,
    /// The original caller stopped the traversal.
    Budget,
    /// A physical host allocation failed after original caller admission.
    Allocation,
}

/// Semantic body failure or the original caller's unchanged typed error.
#[derive(Debug, thiserror::Error)]
pub enum CheckedBodyLocationCursorError<E> {
    /// The requested body or one captured row is unavailable.
    #[error(transparent)]
    Read(CheckedBodyLocationReadError),
    /// The original caller's exact error, without an inferred resource cause.
    #[error(transparent)]
    Budget(E),
    /// A physical allocation failure, distinct from the caller's own stop.
    #[error("body cursor allocation of {requested} bytes failed: {source}")]
    Allocation {
        /// Original requested allocation width.
        requested: usize,
        /// Original host allocation error.
        source: std::collections::TryReserveError,
    },
}
impl<E> CheckedBodyLocationCursorError<E> {
    /// Stable category, independent of the caller's diagnostic wording.
    pub const fn code(&self) -> CheckedBodyLocationCursorErrorCode {
        match self {
            Self::Read(_) => CheckedBodyLocationCursorErrorCode::Read,
            Self::Budget(_) => CheckedBodyLocationCursorErrorCode::Budget,
            Self::Allocation { .. } => CheckedBodyLocationCursorErrorCode::Allocation,
        }
    }
}

/// One walk visit, borrowing its captured row and reconstructed child path.
pub struct CheckedBodyLocationRead<'a> {
    /// The exact admitted application, occurrence and term coordinate.
    pub row: &'a CheckedBodySemanticLocation,
    /// The rebuilt checker path, rather than its relative wire encoding.
    pub path: &'a [CheckedKeyOrdinal],
}

enum Task<'a> {
    Node(usize),
    Term(&'a CheckedTerm),
}
struct State<'a> {
    package: &'a CheckedPackageV2,
    owner: &'a str,
    rows: &'a [CheckedBodySemanticLocation],
    slots: Vec<(usize, usize)>,
    visits: Vec<usize>,
    pending: Vec<Task<'a>>,
    path: Vec<CheckedKeyOrdinal>,
    finished: bool,
}

/// Lending body cursor borrowing its caller's original bounds and storage
/// owner. Its private traversal blocks stay leased until the cursor finishes
/// or is dropped.
pub struct CheckedBodyLocationsWithBudget<'p, B: CheckedTraversalBudget> {
    state: State<'p>,
    cost: Caller<B>,
}

#[derive(Clone, Copy)]
struct At(NativeJoinLocus);
fn package_at() -> At {
    At(NativeJoinLocus {
        source: NativeJoinLocusSource::Package,
        form: "body_location_setup",
    })
}
fn node_at(position: usize) -> At {
    At(NativeJoinLocus {
        source: NativeJoinLocusSource::GraphNode(position),
        form: "body_location_node",
    })
}
fn row_at(position: usize) -> At {
    At(NativeJoinLocus {
        source: NativeJoinLocusSource::AdapterRow(position),
        form: "body_location_row",
    })
}

/// The caller's context and the lease covering the cursor's private blocks.
struct Caller<B> {
    budget: B,
    storage: StorageLease,
}
type Failure<B> = CheckedBodyLocationCursorError<<B as CheckedTraversalBudget>::Error>;
impl<B: CheckedTraversalBudget> Caller<B> {
    fn read(&self, error: CheckedBodyLocationReadError) -> Failure<B> {
        CheckedBodyLocationCursorError::Read(error)
    }
    fn stopped(stop: Stop) -> Failure<B> {
        CheckedBodyLocationCursorError::Budget(stop.into())
    }
    /// Observes the caller's cancellation at a visit boundary.
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn poll(&self) -> Result<(), Failure<B>> {
        super::traversal_budget::poll(&self.budget).map_err(CheckedBodyLocationCursorError::Budget)
    }
    /// Gives `values` room for exactly `capacity` items, reserving the new
    /// block before the allocator is asked and returning the former one after.
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn allocate<T>(
        &mut self,
        values: &mut Vec<T>,
        capacity: usize,
        at: At,
    ) -> Result<(), Failure<B>> {
        if capacity <= values.capacity() {
            return Ok(());
        }
        let requested = capacity
            .checked_mul(std::mem::size_of::<T>())
            .ok_or_else(|| {
                Self::stopped(Stop::Physical(PhysicalStop::Capacity {
                    requested: Needed::Unrepresentable,
                }))
            })?;
        let previous = values.capacity() * std::mem::size_of::<T>();
        self.reservation(at, requested)?;
        if values
            .try_reserve_exact(capacity.saturating_sub(values.len()))
            .is_err()
        {
            self.release(requested);
            return Err(Self::stopped(Stop::Physical(PhysicalStop::Allocation {
                requested_bytes: requested,
            })));
        }
        self.release(previous);
        Ok(())
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn reservation(&mut self, at: At, bytes: usize) -> Result<(), Failure<B>> {
        let incoming = super::traversal_budget::reserve(&mut self.budget, bytes, at.0)
            .map_err(CheckedBodyLocationCursorError::Budget)?;
        self.storage
            .merge(incoming)
            .expect("body cursor has one storage owner");
        Ok(())
    }
    fn release(&mut self, bytes: usize) {
        self.storage
            .resize(self.storage.bytes() - bytes as u64)
            .expect("shrinking a cursor lease is admitted");
    }
    fn finish(&mut self) {
        self.storage
            .resize(0)
            .expect("shrinking a cursor lease is admitted");
    }
    /// Admits the text block of an ordinal before it is copied.
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn text(&mut self, text: &str, at: At) -> Result<(), Failure<B>> {
        super::native_join_storage::check_text_bytes(self.budget.bounds(), text.len())
            .map_err(Self::stopped)?;
        self.reservation(at, text.len())
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn ordinal(&mut self, entry: &CheckedKeyOrdinal) -> Result<CheckedKeyOrdinal, Failure<B>> {
        self.poll()?;
        match entry {
            CheckedKeyOrdinal::Safe(value) => Ok(CheckedKeyOrdinal::Safe(*value)),
            CheckedKeyOrdinal::BeyondSafe(text) => {
                // The text block was reserved by `text` before the path changed.
                let mut copy = String::new();
                copy.try_reserve_exact(text.len()).map_err(|_| {
                    Self::stopped(Stop::Physical(PhysicalStop::Allocation {
                        requested_bytes: text.len(),
                    }))
                })?;
                copy.push_str(text);
                Ok(CheckedKeyOrdinal::BeyondSafe(copy.into_boxed_str()))
            }
        }
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn compare(
        &mut self,
        a: &CheckedNodeId,
        b: &CheckedNodeId,
        at: At,
    ) -> Result<Ordering, Failure<B>> {
        super::traversal_budget::compare_ids(a, b, &mut self.budget, at.0)
            .map_err(comparison_failure)
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn position(
        &mut self,
        package: &CheckedPackageV2,
        id: &CheckedNodeId,
    ) -> Result<Option<usize>, Failure<B>> {
        super::traversal_budget::node_position(package, id, &mut self.budget, package_at().0)
            .map_err(comparison_failure)
    }
    /// The slot indices in (application, row) order; the returned block stays
    /// leased until the caller releases it.
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn sort(&mut self, slots: &[(usize, usize)], at: At) -> Result<Vec<usize>, Failure<B>> {
        let sorted = super::use_location_walk::sort_indices(
            slots.len(),
            &mut BoundedSort { cost: self, at },
            |left, right, _| {
                Ok(slots[left]
                    .0
                    .cmp(&slots[right].0)
                    .then(slots[left].1.cmp(&slots[right].1)))
            },
        )?;
        // The merge buffer was dropped inside the sort; only the order remains.
        self.release(slots.len() * std::mem::size_of::<usize>());
        Ok(sorted)
    }
}
#[implements("FR-038-AC-665", "FR-038-AC-669")]
fn comparison_failure<E>(
    error: super::traversal_budget::CheckedNodeComparisonError<E>,
) -> CheckedBodyLocationCursorError<E> {
    match error {
        super::traversal_budget::CheckedNodeComparisonError::Budget(error) => {
            CheckedBodyLocationCursorError::Budget(error)
        }
        super::traversal_budget::CheckedNodeComparisonError::Allocation { requested, source } => {
            CheckedBodyLocationCursorError::Allocation { requested, source }
        }
    }
}
struct BoundedSort<'a, B> {
    cost: &'a mut Caller<B>,
    at: At,
}
impl<B: CheckedTraversalBudget> super::use_location_walk::Charge for BoundedSort<'_, B> {
    type Error = Failure<B>;
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn visit(&mut self, _: super::CheckedUseLocationLocus, _: u64) -> Result<(), Self::Error> {
        self.cost.poll()
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn storage(
        &mut self,
        _: super::CheckedUseLocationLocus,
        bytes: usize,
    ) -> Result<(), Self::Error> {
        self.cost.reservation(self.at, bytes)
    }
    fn release(&mut self, bytes: usize) {
        self.cost.release(bytes);
    }
    fn unavailable(&mut self, bytes: usize) -> Self::Error {
        Caller::<B>::stopped(Stop::Physical(PhysicalStop::Allocation {
            requested_bytes: bytes,
        }))
    }
}

impl CheckedPackageV2 {
    /// Rebuild captured paths under the original caller's bounds and storage.
    /// Cancellation and storage refusals return the caller's own error.
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    #[implements("FR-322-AC-539")]
    #[implements("FR-322-AC-541")]
    #[implements("FR-322-AC-542")]
    pub fn body_locations_with_budget<B: CheckedTraversalBudget>(
        &self,
        function: &CheckedNodeId,
        budget: B,
    ) -> Result<CheckedBodyLocationsWithBudget<'_, B>, CheckedBodyLocationCursorError<B::Error>>
    {
        let storage = budget
            .storage()
            .reserve(0)
            .map_err(|stop| CheckedBodyLocationCursorError::Budget(stop.into()))?;
        let mut cost = Caller { budget, storage };
        let state = State::new(self, function, &mut cost)?;
        Ok(CheckedBodyLocationsWithBudget { state, cost })
    }
    /// Convenience read borrowing the original bounds and storage owner.
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    pub fn body_locations_with_native_budget<'p, 'b>(
        &'p self,
        function: &CheckedNodeId,
        bounds: &'b Bounds,
        storage: &'b StorageBudget,
    ) -> Result<
        CheckedBodyLocationsWithBudget<'p, CheckedNativeTraversalBudget<'b>>,
        CheckedBodyLocationCursorError<Stop>,
    > {
        self.body_locations_with_budget(
            function,
            CheckedNativeTraversalBudget::new(bounds, storage),
        )
    }
}
impl<B: CheckedTraversalBudget> CheckedBodyLocationsWithBudget<'_, B> {
    /// Lend the next exact row/path; a caller stop fuses the cursor.
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    pub fn next_location(
        &mut self,
    ) -> Result<Option<CheckedBodyLocationRead<'_>>, CheckedBodyLocationCursorError<B::Error>> {
        self.state.next(&mut self.cost)
    }
}
impl<'a> State<'a> {
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    #[implements("FSpec-FR-322-AC-678")]
    fn new<B: CheckedTraversalBudget>(
        package: &'a CheckedPackageV2,
        function: &CheckedNodeId,
        cost: &mut Caller<B>,
    ) -> Result<Self, Failure<B>> {
        let at = package_at();
        cost.poll()?;
        let data = package
            .wire
            .checked_term_data
            .as_ref()
            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::Unavailable))?;
        let rows = &data.body_locations;
        let position = cost
            .position(package, function)?
            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingFunction))?;
        if !matches!(
            package.kinds.get(position),
            Some(CheckedNodeKind::Function(_))
        ) {
            return Err(cost.read(CheckedBodyLocationReadError::MissingFunction));
        }
        let owner = package.wire.semantic_graph.nodes[position]
            .node_id
            .package
            .as_ref();
        if owner != package.wire.name.as_ref() {
            let names = data.selected_function_names.as_deref().unwrap_or_default();
            let (mut first, mut end) = (0, names.len());
            while first < end {
                let middle = first + (end - first) / 2;
                match cost.compare(&names[middle].function, function, at)? {
                    std::cmp::Ordering::Less => first = middle + 1,
                    std::cmp::Ordering::Equal => break,
                    std::cmp::Ordering::Greater => end = middle,
                }
            }
            if first == end {
                return Err(cost.read(CheckedBodyLocationReadError::MissingFunction));
            }
        }
        let mut start = None;
        let CheckedTerm::Aggregate { members, .. } =
            &package.wire.semantic_graph.nodes[position].body
        else {
            return Err(cost.read(CheckedBodyLocationReadError::MissingFunction));
        };
        for member in members {
            cost.poll()?;
            if let CheckedTerm::Binding { name, value, .. } = member {
                if name.kind() == CheckedBindingNameKind::Body {
                    start = Some(match value.as_ref() {
                        CheckedTerm::Reference { target } => Some(target),
                        _ => None,
                    });
                    break;
                }
            }
        }
        let start =
            start.ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingFunction))?;
        let mut state = Self {
            package,
            owner,
            rows,
            slots: Vec::new(),
            visits: Vec::new(),
            pending: Vec::new(),
            path: Vec::new(),
            finished: false,
        };
        let Some(start) = start else {
            return Ok(state);
        };
        if !in_body_scope(start, &package.wire.name, owner) {
            return Ok(state);
        }
        let start = cost
            .position(package, start)?
            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingFunction))?;
        if !package
            .kinds
            .get(start)
            .copied()
            .is_some_and(CheckedNodeKind::is_body_walk_node)
        {
            return Ok(state);
        }
        let nodes = package.wire.semantic_graph.nodes.len();
        cost.allocate(&mut state.visits, nodes, at)?;
        state.visits.resize(nodes, 0);
        cost.allocate(&mut state.slots, rows.len(), at)?;
        for (row_index, row) in rows.iter().enumerate() {
            let at = row_at(row_index);
            cost.poll()?;
            let CheckedBodyLocationOrigin::FunctionBody {
                function: owner, ..
            } = &row.location.origin;
            if cost.compare(owner, function, at)?.is_eq() {
                let application = cost
                    .position(package, &row.application)?
                    .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingRow))?;
                state.slots.push((application, row_index));
            }
        }
        // Fallible insertion sorting would be quadratic on shared rows. Use
        // the shared leased index-sort owner, then move scalar slot entries.
        let order = cost.sort(&state.slots, at)?;
        let order_bytes = order.capacity() * std::mem::size_of::<usize>();
        let mut sorted = Vec::new();
        cost.allocate(&mut sorted, order.len(), at)?;
        for index in order {
            cost.poll()?;
            sorted.push(state.slots[index]);
        }
        cost.release(order_bytes);
        let former_slots = state.slots.capacity() * std::mem::size_of::<(usize, usize)>();
        state.slots = sorted;
        cost.release(former_slots);
        state.push(Task::Node(start), node_at(start), cost)?;
        Ok(state)
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn reserve<T, B: CheckedTraversalBudget>(
        values: &mut Vec<T>,
        additional: usize,
        at: At,
        cost: &mut Caller<B>,
    ) -> Result<(), Failure<B>> {
        let required = values.len().saturating_add(additional);
        if required > values.capacity() {
            let capacity = values.capacity().saturating_mul(2).max(4).max(required);
            cost.poll()?;
            cost.allocate(values, capacity, at)?;
        }
        Ok(())
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn push<B: CheckedTraversalBudget>(
        &mut self,
        task: Task<'a>,
        at: At,
        cost: &mut Caller<B>,
    ) -> Result<(), Failure<B>> {
        cost.poll()?;
        Self::reserve(&mut self.pending, 1, at, cost)?;
        self.pending.push(task);
        Ok(())
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn next<B: CheckedTraversalBudget>(
        &mut self,
        cost: &mut Caller<B>,
    ) -> Result<Option<CheckedBodyLocationRead<'_>>, Failure<B>> {
        if self.finished {
            return Ok(None);
        }
        match self.advance(cost) {
            Ok(Some(index)) => Ok(Some(CheckedBodyLocationRead {
                row: &self.rows[index],
                path: &self.path,
            })),
            Ok(None) => {
                self.finished = true;
                self.release_storage(cost);
                Ok(None)
            }
            Err(error) => {
                self.finished = true;
                self.release_storage(cost);
                Err(error)
            }
        }
    }
    fn release_storage<B: CheckedTraversalBudget>(&mut self, cost: &mut Caller<B>) {
        self.slots = Vec::new();
        self.visits = Vec::new();
        self.pending = Vec::new();
        self.path = Vec::new();
        cost.finish();
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    #[implements("FSpec-FR-322-AC-678")]
    fn advance<B: CheckedTraversalBudget>(
        &mut self,
        cost: &mut Caller<B>,
    ) -> Result<Option<usize>, Failure<B>> {
        while !self.pending.is_empty() {
            cost.poll()?;
            let Some(task) = self.pending.pop() else {
                break;
            };
            match task {
                Task::Node(position) => {
                    let at = node_at(position);
                    let node = self
                        .package
                        .wire
                        .semantic_graph
                        .nodes
                        .get(position)
                        .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingRow))?;
                    self.push(Task::Term(&node.body), at, cost)?;
                    if self
                        .package
                        .kinds
                        .get(position)
                        .is_some_and(|kind| is_term(*kind, &node.body))
                    {
                        let (mut low, mut high) = (0, self.slots.len());
                        while low < high {
                            cost.poll()?;
                            let mid = low + (high - low) / 2;
                            if self.slots[mid].0 < position {
                                low = mid + 1;
                            } else {
                                high = mid;
                            }
                        }
                        let rank = self
                            .visits
                            .get_mut(position)
                            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingRow))?;
                        let selected = low
                            .checked_add(*rank)
                            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingRow))?;
                        let row_index = self
                            .slots
                            .get(selected)
                            .filter(|(application, _)| *application == position)
                            .map(|(_, row)| *row)
                            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingRow))?;
                        *rank += 1;
                        let row = &self.rows[row_index];
                        let at = row_at(row_index);
                        cost.poll()?;
                        let keep = usize::try_from(row.location.up)
                            .ok()
                            .and_then(|up| self.path.len().checked_sub(up))
                            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingRow))?;
                        for entry in &row.location.down {
                            if let CheckedKeyOrdinal::BeyondSafe(text) = entry {
                                cost.text(text, at)?;
                            }
                        }
                        let released = self.path[keep..]
                            .iter()
                            .map(|entry| match entry {
                                CheckedKeyOrdinal::BeyondSafe(text) => text.len(),
                                CheckedKeyOrdinal::Safe(_) => 0,
                            })
                            .sum::<usize>();
                        self.path.truncate(keep);
                        cost.release(released);
                        Self::reserve(&mut self.path, row.location.down.len(), at, cost)?;
                        for entry in &row.location.down {
                            let copied = cost.ordinal(entry)?;
                            self.path.push(copied);
                        }
                        return Ok(Some(row_index));
                    }
                }
                Task::Term(term) => match term {
                    CheckedTerm::Reference { target } => {
                        if in_body_scope(target, &self.package.wire.name, self.owner) {
                            if let Some(position) = cost.position(self.package, target)? {
                                if self
                                    .package
                                    .kinds
                                    .get(position)
                                    .copied()
                                    .is_some_and(CheckedNodeKind::is_body_walk_node)
                                {
                                    self.push(Task::Node(position), node_at(position), cost)?;
                                }
                            }
                        }
                    }
                    CheckedTerm::Application { arguments, .. } => {
                        Self::reserve(&mut self.pending, arguments.len(), package_at(), cost)?;
                        self.pending.extend(arguments.iter().rev().map(Task::Term));
                    }
                    CheckedTerm::Aggregate { members, .. } => {
                        Self::reserve(&mut self.pending, members.len(), package_at(), cost)?;
                        self.pending.extend(members.iter().rev().map(Task::Term));
                    }
                    CheckedTerm::Binding { value, .. } => {
                        self.push(Task::Term(value), package_at(), cost)?
                    }
                    _ => {}
                },
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ix_trace_rs::trace;
    use serde_json::json;

    fn fixture_package() -> CheckedPackageV2 {
        let caller = super::super::test_support::id('c');
        let outer = super::super::test_support::id('o');
        let app = super::super::test_support::id('a');
        let node = |node_id: serde_json::Value, tag: &str, form: &str, body| {
            json!({
                "node_id":node_id,
                "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":tag,
                "semantic_form":form,
                "semantic_type":node_id,
                "dependencies":[],
                "occurrences":[{"role":"expression","ordinal":0}],
                "body":body
            })
        };
        let wire = super::super::test_support::private_wire(json!({
            "contract_version":"filament.checked-package/v2",
            "name":"test",
            "lock":{
                "sources":[],
                "edition":{"role":"edition","definition":{"authority":"test","identity":"edition"}},
                "profile_selections":[],"definition_selections":[],
                "required_features":[],"dependency_selections":[]
            },
            "semantic_graph":{
                "graph_version":"filament.checked-semantic-graph/v2",
                "nodes":[
                    node(caller.clone(), "function", "pure_function", json!({
                        "term":"aggregate",
                        "members":[{"term":"binding","name":"body","value":{"term":"reference","target":outer}}]
                    })),
                    node(outer, "value", "option_value", json!({
                        "term":"aggregate",
                        "members":[{"term":"binding","name":"some","value":{"term":"reference","target":app}}]
                    })),
                    node(app.clone(), "expression", "binary", json!({
                        "term":"application","operator":"binary",
                        "operation":{"identity":"filament.op.test","laws":[],"mode":null,"member":null,"leaves":[]},
                        "result_type":app.clone(),"arguments":[]
                    }))
                ]
            },
            "checked_term_data":{
                "equality_decisions":[],"protocol_locations":[],"dispatch_tables":[],
                "clause_population_bounds": [], "clause_population_domains": [], "body_locations":[{
                    "application":app,
                    "occurrence":{"role":"expression","ordinal":0},
                    "term_ordinal":0,
                    "location":{
                        "origin":{"kind":"function_body","function":caller,"name":"caller","index":0},
                        "up":0,"down":[0]
                    }
                }],
                "probabilistic_claims":[]
            },
            "source_map":[],"capability_report":[],
            "diagnostics":{"catalog":{"authority":"test","identity":"diagnostics"},"entries":[]}
        }));
        let kinds = wire
            .semantic_graph
            .nodes
            .iter()
            .map(|node| {
                let tag =
                    super::super::CheckedNodeTag::from_wire(&node.node_tag).expect("fixture tag");
                CheckedNodeKind::decode(tag, &node.semantic_form).expect("fixture form")
            })
            .collect();
        CheckedPackageV2 {
            use_location_roots: None,
            correlation: Default::default(),
            protocol_requirement_joins: crate::checked_package::v2::retained_vector(Vec::new()),
            schedulability_claim_index: crate::checked_package::v2::retained_vector(Vec::new()),
            monitor_plan_index: crate::checked_package::v2::retained_vector(Vec::new()),
            terminal_rows: std::sync::Arc::new(Vec::new()),
            probabilistic_claims: std::sync::Arc::new(Vec::new()),
            timed_model_roots: crate::checked_package::v2::retained_vector(Vec::new()),
            node_index: std::sync::Arc::new(super::super::retained_node_index(&wire)),
            structural_keys: crate::checked_package::v2::retained_vector(Vec::new()),
            slot_view: std::sync::Arc::new(std::sync::OnceLock::new()),
            source_index: std::sync::Arc::new(super::super::retained_source_index(&wire)),
            lowering_facts: crate::checked_package::v2::retained_vector(Vec::new()),
            wire: std::sync::Arc::new(wire),
            kinds: std::sync::Arc::new(kinds),
            bytes: 1 << 20,
            models: std::sync::Arc::new(super::super::RetainedModels::default()),
            selected_documents: std::sync::Arc::new(Vec::new()),
            direct_dependencies: Vec::new(),
            closure_index: Default::default(),
            catalog: super::super::operation_catalog::owned_operation_catalog(),
            admission_binding: Default::default(),
        }
        .retain_original_admission()
    }

    #[trace("FR-322-AC-539", "FR-322-AC-541")]
    #[test]
    fn body_cursor_pairs_option_payload_row_with_rebuilt_path() {
        let package = fixture_package();
        let function = super::super::test_support::node_id('c');
        let expected_application = super::super::test_support::node_id('a');
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, 1 << 20);
        let mut cursor = package
            .body_locations_with_native_budget(&function, &bounds, &storage)
            .expect("function body cursor");
        assert!(
            storage.live() > 0,
            "the cursor's blocks are leased while it is live"
        );
        let location = cursor
            .next_location()
            .expect("cursor step")
            .expect("option payload application row");

        assert_eq!(location.row.application, expected_application);
        assert_eq!(location.row.occurrence.ordinal, 0);
        assert_eq!(location.row.term_ordinal, 0);
        assert_eq!(location.path, [CheckedKeyOrdinal::Safe(0)]);
        assert!(cursor.next_location().expect("cursor exhaustion").is_none());
        drop(cursor);
        assert_eq!(storage.live(), 0, "the cursor returns every lease");
    }

    #[trace("FR-038-AC-665", "FR-038-AC-669")]
    #[test]
    fn body_cursor_stops_on_cancellation_and_below_the_live_storage_need() {
        let package = fixture_package();
        let function = super::super::test_support::node_id('c');
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, 1 << 20);
        drop(
            package
                .body_locations_with_native_budget(&function, &bounds, &storage)
                .expect("cursor"),
        );

        // The least storage bound that admits the cursor setup.
        let mut needed = 0;
        while {
            let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, needed);
            let admitted = package
                .body_locations_with_native_budget(&function, &bounds, &storage)
                .is_ok();
            assert_eq!(storage.live(), 0);
            !admitted
        } {
            needed += 1;
        }
        assert!(needed > 0);
        let short = StorageBudget::new(filament_exact::StorageClass::Workspace, needed - 1);
        let Err(error) = package.body_locations_with_native_budget(&function, &bounds, &short)
        else {
            panic!("a storage bound below the need must stop the cursor");
        };
        assert!(matches!(
            error,
            CheckedBodyLocationCursorError::Budget(Stop::Physical(
                PhysicalStop::WorkspaceLimit { .. }
            ))
        ));
        assert_eq!(short.live(), 0);

        let cancelled = crate::exact_fixture::bounds();
        cancelled
            .cancel()
            .cancel(filament_exact::CancelCause::Deadline);
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, 1 << 20);
        let Err(error) = package.body_locations_with_native_budget(&function, &cancelled, &storage)
        else {
            panic!("a cancelled caller must stop the cursor");
        };
        assert!(matches!(
            error,
            CheckedBodyLocationCursorError::Budget(Stop::Cancelled { .. })
        ));
        assert_eq!(storage.live(), 0);

        // Cancelling after setup stops the next step and returns the leases.
        let live = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, 1 << 20);
        let mut cursor = package
            .body_locations_with_native_budget(&function, &live, &storage)
            .expect("cursor");
        live.cancel().cancel(filament_exact::CancelCause::Deadline);
        assert!(matches!(
            cursor.next_location(),
            Err(CheckedBodyLocationCursorError::Budget(
                Stop::Cancelled { .. }
            ))
        ));
        assert_eq!(storage.live(), 0);
        assert!(cursor.next_location().expect("fused cursor").is_none());
    }
}
