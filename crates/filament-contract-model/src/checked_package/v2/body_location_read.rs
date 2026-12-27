// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bounded, lazy reconstruction of admitted function-body locations.

use super::body_locations::{
    follows_location_node, in_body_scope, is_protocol_reference, is_term, row_rank,
};
use super::checked_term_data::{
    CheckedBodyLocationOrigin, CheckedBodySemanticLocation, CheckedKeyOrdinal,
};
use super::native_join_budget::PackageReadStage;
use super::retained_index::PositionIndex;
use super::stage_storage::ScratchVec;
use super::traversal_budget::{CheckedNativeTraversalBudget, CheckedTraversalBudget};
use super::{
    read_charge, CheckedBindingNameKind, CheckedNodeId, CheckedNodeKind, CheckedPackageV2,
    CheckedPackageWireV2, CheckedTerm, NativeJoinLocus, NativeJoinLocusSource, ReadContext,
};
use crate::checked_package::common::ValidationFailure;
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

/// One captured body row by graph positions. The admitted package keeps these
/// in field order, so the rows of one function are contiguous and, within it,
/// the rows of one application are in rank order.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct BodyRow {
    function: usize,
    application: usize,
    row: usize,
}

/// The body rows of an admitted package in `BodyRow` order. Admission has
/// resolved both identities of every row, so none is left out.
#[implements("FR-038-AC-687", "FR-358-AC-12")]
pub(super) fn index_body_rows(
    wire: &CheckedPackageWireV2,
    positions: &PositionIndex,
    kinds: &[CheckedNodeKind],
    cx: &mut ReadContext<'_>,
) -> Result<ScratchVec<BodyRow>, ValidationFailure> {
    let locations = wire
        .checked_term_data
        .as_ref()
        .map_or(&[][..], |data| &data.body_locations);
    let site = read_charge::Site::new(PackageReadStage::Retained, 0, "body_rows");
    let mut rows = read_charge::with_capacity_on(cx, site, locations.len())?;
    let nodes = &wire.semantic_graph.nodes;
    rows.extend(locations.iter().enumerate().filter_map(|(row, held)| {
        let CheckedBodyLocationOrigin::FunctionBody { function, .. } = &held.location.origin;
        Some(BodyRow {
            function: positions.node(nodes, function)?,
            application: positions.node(nodes, &held.application)?,
            row,
        })
    }));
    cx.bounds().poll().map_err(ValidationFailure::Stopped)?;
    rows.sort_unstable_by_key(|slot| {
        (
            slot.function,
            slot.application,
            row_rank(
                kinds[slot.application],
                slot.row,
                locations[slot.row].term_ordinal,
            ),
            slot.row,
        )
    });
    Ok(rows)
}

enum Task<'a> {
    Node(usize),
    Term(&'a CheckedTerm),
}
struct State<'a> {
    package: &'a CheckedPackageV2,
    owner: &'a str,
    rows: &'a [CheckedBodySemanticLocation],
    /// The function's own rows, in application and then rank order.
    slots: &'a [BodyRow],
    /// The visits made to an application, at its first slot.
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
/// The first of `rows` for which `before` is false, observing the caller's
/// cancellation at each probe.
#[implements("FR-038-AC-665", "FR-038-AC-687")]
fn lower_bound<B: CheckedTraversalBudget>(
    rows: &[BodyRow],
    cost: &Caller<B>,
    before: impl Fn(&BodyRow) -> bool,
) -> Result<usize, Failure<B>> {
    let (mut low, mut high) = (0, rows.len());
    while low < high {
        cost.poll()?;
        let middle = low + (high - low) / 2;
        if before(&rows[middle]) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    Ok(low)
}

impl<'a> State<'a> {
    #[implements("FR-038-AC-665", "FR-038-AC-669", "FR-038-AC-687")]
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
        // The names are held and sorted in the graph's own form of each ID,
        // which is not the caller's when that names the function by slot.
        let held_id = &package.wire.semantic_graph.nodes[position].node_id;
        let owner = held_id.package.as_ref();
        if owner != package.wire.name.as_ref() {
            let names = data.selected_function_names.as_deref().unwrap_or_default();
            let (mut first, mut end) = (0, names.len());
            while first < end {
                let middle = first + (end - first) / 2;
                match cost.compare(&names[middle].function, held_id, at)? {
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
            slots: &[],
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
            .is_some_and(follows_location_node)
        {
            return Ok(state);
        }
        let held = package.body_rows.as_slice();
        let first = lower_bound(held, cost, |slot| slot.function < position)?;
        let end = lower_bound(held, cost, |slot| slot.function <= position)?;
        state.slots = &held[first..end];
        cost.allocate(&mut state.visits, state.slots.len(), at)?;
        state.visits.resize(state.slots.len(), 0);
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
        self.slots = &[];
        self.visits = Vec::new();
        self.pending = Vec::new();
        self.path = Vec::new();
        cost.finish();
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669", "FR-038-AC-687")]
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
                    let Some(kind) = self.package.kinds.get(position).copied() else {
                        return Err(cost.read(CheckedBodyLocationReadError::MissingRow));
                    };
                    if !is_protocol_reference(kind) {
                        self.push(Task::Term(&node.body), at, cost)?;
                    }
                    if is_term(kind, &node.body) {
                        let low =
                            lower_bound(self.slots, cost, |slot| slot.application < position)?;
                        let rank = self
                            .visits
                            .get_mut(low)
                            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingRow))?;
                        let selected = low
                            .checked_add(*rank)
                            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingRow))?;
                        let row_index = self
                            .slots
                            .get(selected)
                            .filter(|slot| slot.application == position)
                            .map(|slot| slot.row)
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
                                    .is_some_and(follows_location_node)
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
    use super::super::{CheckedNodePathSegment, CheckedOperandEntry};
    use super::*;
    use ix_trace_rs::trace;
    use serde_json::json;

    fn fixture_package() -> CheckedPackageV2 {
        package_of(&[["c", "o", "a"].map(named)])
    }

    fn named(name: &str) -> serde_json::Value {
        json!({"package":"test","path":[name],"ordinal":0})
    }

    fn node_id(id: &serde_json::Value) -> CheckedNodeId {
        serde_json::from_value(id.clone()).expect("node id")
    }

    /// The own ID of a function in `package` that names its body node, the
    /// second node of the `triple`th row of [`package_of`], as `segment` spells it.
    fn holding_body(
        package: &str,
        name: &str,
        triple: usize,
        segment: impl Fn(usize) -> serde_json::Value,
    ) -> serde_json::Value {
        json!({"package":package,"path":[name, segment(3 * triple + 1)],"ordinal":0})
    }

    fn by_index(node: usize) -> serde_json::Value {
        json!({ "node": node })
    }

    fn by_slot(_: usize) -> serde_json::Value {
        json!({ "operand": 0 })
    }

    fn by_dependency(node: usize) -> serde_json::Value {
        json!({ "package": "test", "node": node })
    }

    /// A package holding, for each `[function, option, application]`, a
    /// function whose body is the option value holding the application. A
    /// function of another package than the graph's is a selected one.
    fn package_of(functions: &[[serde_json::Value; 3]]) -> CheckedPackageV2 {
        let node = |node_id: &serde_json::Value, tag: &str, form: &str, body| {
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
        let holds = |name: &str, target: &serde_json::Value| {
            json!({
                "term":"aggregate",
                "members":[{"term":"binding","name":name,"value":{"term":"reference","target":target}}]
            })
        };
        let nodes = functions
            .iter()
            .flat_map(|[caller, outer, app]| {
                [
                    node(caller, "function", "pure_function", holds("body", outer)),
                    node(outer, "value", "option_value", holds("some", app)),
                    node(app, "expression", "binary", json!({
                        "term":"application","operator":"binary",
                        "operation":{"identity":"filament.op.test","laws":[],"mode":null,"member":null,"leaves":[]},
                        "result_type":app,"arguments":[]
                    })),
                ]
            })
            .collect::<Vec<_>>();
        let rows = functions
            .iter()
            .map(|[caller, _, app]| {
                json!({
                    "application":app,
                    "occurrence":{"role":"expression","ordinal":0},
                    "term_ordinal":0,
                    "location":{
                        "origin":{"kind":"function_body","function":caller,"name":"caller","index":0},
                        "up":0,"down":[0]
                    }
                })
            })
            .collect::<Vec<_>>();
        let mut selected = functions
            .iter()
            .map(|[caller, _, _]| caller)
            .filter(|caller| caller["package"] != "test")
            .collect::<Vec<_>>();
        selected.sort_by_key(|caller| node_id(caller));
        let selected = selected
            .into_iter()
            .map(|caller| json!({"function":caller,"name":"caller"}))
            .collect::<Vec<_>>();
        let mut wire = super::super::test_support::private_wire(json!({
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
                "nodes":nodes
            },
            "checked_term_data":{
                "equality_decisions":[],"protocol_locations":[],"dispatch_tables":[],
                "clause_population_bounds": [], "clause_population_domains": [], "body_locations":rows,
                "probabilistic_claims":[],"selected_function_names":selected
            },
            "source_map":[],"capability_report":[],
            "diagnostics":{"catalog":{"authority":"test","identity":"diagnostics"},"entries":[]}
        }));
        let graph = &mut wire.semantic_graph;
        for (node, row) in graph.nodes.iter().zip(&mut graph.operand_rows) {
            row.extend(
                node.node_id
                    .path
                    .iter()
                    .filter_map(|segment| match segment {
                        CheckedNodePathSegment::Index(node) => {
                            Some(CheckedOperandEntry::Node(*node))
                        }
                        _ => None,
                    }),
            );
        }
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
            body_rows: crate::checked_package::v2::retained_body_rows(&wire),
            slot_positions: crate::checked_package::v2::retained_slot_positions(&wire),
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

    /// The caller's context, counting the reads of its bounds. The cursor reads
    /// them at each step.
    struct CountingBudget<'a> {
        inner: CheckedNativeTraversalBudget<'a>,
        steps: &'a std::cell::Cell<usize>,
    }
    impl CheckedTraversalBudget for CountingBudget<'_> {
        type Error = Stop;
        fn bounds(&self) -> &Bounds {
            self.steps.set(self.steps.get() + 1);
            self.inner.bounds()
        }
        fn storage(&self) -> &StorageBudget {
            self.inner.storage()
        }
    }

    /// Reads the body of every one of `count` functions, whose applications sort
    /// in the reverse order of the functions, naming each function's body operand
    /// as `spelled` does. Returns the steps of all reads and the most storage any
    /// one cursor leased.
    fn read_every_body(count: usize, spelled: fn(usize) -> serde_json::Value) -> (usize, u64) {
        let functions = (0..count)
            .map(|index| {
                [
                    holding_body("test", &format!("c{index:05}"), index, by_index),
                    named(&format!("o{index:05}")),
                    named(&format!("a{:05}", count - index)),
                ]
            })
            .collect::<Vec<_>>();
        let package = package_of(&functions);
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, 1 << 20);
        let steps = std::cell::Cell::new(0);
        let mut leased = 0;
        for (index, [_, _, application]) in functions.iter().enumerate() {
            let function = holding_body("test", &format!("c{index:05}"), index, spelled);
            let budget = CountingBudget {
                inner: CheckedNativeTraversalBudget::new(&bounds, &storage),
                steps: &steps,
            };
            let mut cursor = package
                .body_locations_with_budget(&node_id(&function), budget)
                .expect("function body cursor");
            leased = leased.max(storage.live());
            let row = cursor.next_location().expect("step").expect("own row").row;
            assert_eq!(row.application, node_id(application));
            assert!(cursor.next_location().expect("cursor exhaustion").is_none());
        }
        (steps.get(), leased)
    }

    #[trace("TC-491", "FR-038-AC-687")]
    #[test]
    fn reading_every_body_grows_with_the_rows_and_not_with_their_square() {
        const FUNCTIONS: usize = 64;
        for spelled in [by_index, by_slot, by_dependency] {
            let form = spelled(0);
            let (steps, leased) = read_every_body(FUNCTIONS, spelled);
            let (more_steps, more_leased) = read_every_body(4 * FUNCTIONS, spelled);
            // Four times the functions add two levels to each binary search, so
            // the steps stay well under eight times; a scan of all rows or of
            // all nodes is sixteen.
            assert!(
                more_steps < 8 * steps,
                "{form}: {steps} steps for {FUNCTIONS} functions, {more_steps} for four times as many"
            );
            assert_eq!(
                leased, more_leased,
                "{form}: one cursor leases its own rows only"
            );
        }
    }

    #[trace("TC-491", "FR-038-AC-687")]
    #[test]
    fn every_spelling_of_an_own_and_of_a_selected_function_reads_its_body() {
        let owners = ["test", "models", "models", "test"];
        let functions = owners
            .iter()
            .enumerate()
            .map(|(triple, owner)| {
                [
                    holding_body(owner, &format!("c{triple}"), triple, by_index),
                    named(&format!("o{triple}")),
                    named(&format!("a{triple}")),
                ]
            })
            .collect::<Vec<_>>();
        let package = package_of(&functions);
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, 1 << 20);
        for (triple, owner) in owners.iter().enumerate() {
            for spelled in [by_index, by_slot, by_dependency] {
                let function = holding_body(owner, &format!("c{triple}"), triple, spelled);
                let mut cursor = package
                    .body_locations_with_native_budget(&node_id(&function), &bounds, &storage)
                    .unwrap_or_else(|error| panic!("{function}: {error:?}"));
                let row = cursor.next_location().expect("step").expect("own row").row;
                assert_eq!(
                    row.application,
                    node_id(&functions[triple][2]),
                    "{function}"
                );
            }
        }
    }

    #[trace("TC-491", "FR-038-AC-687")]
    #[test]
    fn a_slot_spelling_two_functions_share_names_neither() {
        let functions = [0, 1].map(|triple| {
            [
                holding_body("test", "c", triple, by_index),
                named(&format!("o{triple}")),
                named(&format!("a{triple}")),
            ]
        });
        let package = package_of(&functions);
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, 1 << 20);
        let shared = node_id(&holding_body("test", "c", 0, by_slot));
        assert!(matches!(
            package.body_locations_with_native_budget(&shared, &bounds, &storage),
            Err(CheckedBodyLocationCursorError::Read(
                CheckedBodyLocationReadError::MissingFunction
            ))
        ));
    }

    #[trace("FR-322-AC-539", "FR-322-AC-541")]
    #[test]
    fn body_cursor_pairs_option_payload_row_with_rebuilt_path() {
        let package = fixture_package();
        let function = node_id(&named("c"));
        let expected_application = node_id(&named("a"));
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
        let function = node_id(&named("c"));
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
