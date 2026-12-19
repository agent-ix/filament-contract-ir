// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bounded, lazy reconstruction of admitted function-body locations.

use super::body_locations::{in_body_scope, is_term};
use super::checked_term_data::{
    CheckedBodyLocationOrigin, CheckedBodySemanticLocation, CheckedKeyOrdinal,
};
use super::traversal_budget::{
    CheckedNativeTraversalBudget, CheckedTraversalBudget,
};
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
    /// The first unpaid setup, walk or path step exceeded the caller's limit.
    #[error("body location reconstruction exhausted its work allowance")]
    WorkExhausted {
        /// Caller-supplied finite work limit.
        limit: u64,
        /// Attempted cumulative work, including the denied step.
        consumed: u64,
    },
}

/// Stable class of a generic caller-funded cursor error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedBodyLocationCursorErrorCode {
    /// A semantic body-reader failure.
    Read,
    /// The original caller rejected a traversal event.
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
    /// A physical allocation failure, distinct from the caller's meter.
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

/// Lending body cursor with a finite work allowance and one current path.
pub struct CheckedBodyLocations<'a> {
    state: State<'a>,
    cost: Allowance,
}

/// Lending body cursor borrowing its caller's original ledger and cancellation.
/// Dropping it releases private traversal storage without refunding charges.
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

trait Cost {
    type Error;
    fn work(&mut self, at: At, amount: u128) -> Result<(), Self::Error>;
    fn own(&mut self, at: At, units: u128, bytes: u128) -> Result<(), Self::Error>;
    fn allocate<T>(
        &mut self,
        values: &mut Vec<T>,
        capacity: usize,
        at: At,
    ) -> Result<(), Self::Error>;
    fn growth(&mut self, at: At, additional: usize) -> Result<(), Self::Error>;
    fn reservation(&mut self, at: At, bytes: usize) -> Result<(), Self::Error>;
    fn release(&mut self, _bytes: usize) {}
    fn finish(&mut self) {}
    fn text(&mut self, text: &str, at: At) -> Result<(), Self::Error>;
    fn ordinal(
        &mut self,
        entry: &CheckedKeyOrdinal,
        at: At,
    ) -> Result<CheckedKeyOrdinal, Self::Error>;
    fn compare(
        &mut self,
        a: &CheckedNodeId,
        b: &CheckedNodeId,
        at: At,
    ) -> Result<Ordering, Self::Error>;
    fn position(
        &mut self,
        package: &CheckedPackageV2,
        id: &CheckedNodeId,
    ) -> Result<Option<usize>, Self::Error>;
    fn sort(&mut self, slots: &[(usize, usize)], at: At) -> Result<Vec<usize>, Self::Error>;
    // Both modes execute the same State; these inspections were absent from
    // the historical work-limit tariff and remain absent in that mode.
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn inspection(&mut self, at: At, amount: u128) -> Result<(), Self::Error> {
        self.work(at, amount)
    }
    fn read(&self, error: CheckedBodyLocationReadError) -> Self::Error;
}
struct Allowance {
    limit: u64,
    consumed: u64,
}
impl Cost for Allowance {
    type Error = CheckedBodyLocationReadError;
    fn work(&mut self, _: At, amount: u128) -> Result<(), Self::Error> {
        let attempted = u128::from(self.consumed).saturating_add(amount);
        self.consumed = u64::try_from(attempted).unwrap_or(u64::MAX);
        if attempted > u128::from(self.limit) {
            return Err(CheckedBodyLocationReadError::WorkExhausted {
                limit: self.limit,
                consumed: self.consumed,
            });
        }
        Ok(())
    }
    fn own(&mut self, _: At, _: u128, _: u128) -> Result<(), Self::Error> {
        Ok(())
    }
    fn allocate<T>(
        &mut self,
        values: &mut Vec<T>,
        capacity: usize,
        _: At,
    ) -> Result<(), Self::Error> {
        values.reserve_exact(capacity.saturating_sub(values.len()));
        Ok(())
    }
    fn growth(&mut self, at: At, additional: usize) -> Result<(), Self::Error> {
        self.work(at, additional as u128)
    }
    fn reservation(&mut self, _: At, _: usize) -> Result<(), Self::Error> {
        Ok(())
    }
    fn text(&mut self, _: &str, _: At) -> Result<(), Self::Error> {
        Ok(())
    }
    fn ordinal(
        &mut self,
        entry: &CheckedKeyOrdinal,
        _: At,
    ) -> Result<CheckedKeyOrdinal, Self::Error> {
        Ok(entry.clone())
    }
    fn compare(
        &mut self,
        a: &CheckedNodeId,
        b: &CheckedNodeId,
        at: At,
    ) -> Result<Ordering, Self::Error> {
        legacy_compare(a, b, at, self)
    }
    fn position(
        &mut self,
        package: &CheckedPackageV2,
        id: &CheckedNodeId,
    ) -> Result<Option<usize>, Self::Error> {
        package.node_index.find_using(|position| {
            self.compare(
                &package.wire.semantic_graph.nodes[position].node_id,
                id,
                node_at(position),
            )
        })
    }
    fn sort(&mut self, slots: &[(usize, usize)], at: At) -> Result<Vec<usize>, Self::Error> {
        super::use_location_walk::sort_indices(
            slots.len(),
            &mut Comparison { cost: self, at },
            |left, right, paid| {
                super::use_location_walk::Charge::work(
                    paid,
                    super::CheckedUseLocationLocus::Root,
                    2,
                )?;
                Ok(slots[left].cmp(&slots[right]))
            },
        )
    }
    fn inspection(&mut self, _: At, _: u128) -> Result<(), Self::Error> {
        Ok(())
    }
    fn read(&self, error: CheckedBodyLocationReadError) -> Self::Error {
        error
    }
}
struct Caller<B> {
    budget: B,
    storage: StorageLease,
}
impl<B: CheckedTraversalBudget> Cost for Caller<B> {
    type Error = CheckedBodyLocationCursorError<B::Error>;
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn work(&mut self, at: At, amount: u128) -> Result<(), Self::Error> {
        super::traversal_budget::work(&mut self.budget, amount, at.0)
            .map_err(CheckedBodyLocationCursorError::Budget)
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn own(&mut self, at: At, units: u128, bytes: u128) -> Result<(), Self::Error> {
        super::traversal_budget::own(&mut self.budget, units, bytes, at.0)
            .map_err(CheckedBodyLocationCursorError::Budget)
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn allocate<T>(
        &mut self,
        values: &mut Vec<T>,
        capacity: usize,
        at: At,
    ) -> Result<(), Self::Error> {
        if capacity <= values.capacity() {
            return Ok(());
        }
        let requested = capacity.checked_mul(std::mem::size_of::<T>()).ok_or_else(|| CheckedBodyLocationCursorError::Budget(Stop::Physical(PhysicalStop::Capacity { requested: Needed::Unrepresentable }).into()))?;
        let previous = values.capacity() * std::mem::size_of::<T>();
        self.reservation(at, requested)?;
        values
            .try_reserve_exact(capacity.saturating_sub(values.len()))
            .map_err(|_| CheckedBodyLocationCursorError::Budget(Stop::Physical(PhysicalStop::Allocation { requested_bytes: requested }).into()))?;
        self.release(previous);
        Ok(())
    }
    fn growth(&mut self, _: At, _: usize) -> Result<(), Self::Error> {
        Ok(())
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn reservation(&mut self, at: At, bytes: usize) -> Result<(), Self::Error> {
        let incoming = super::traversal_budget::reserve(&mut self.budget, bytes, at.0)
            .map_err(CheckedBodyLocationCursorError::Budget)?;
        self.storage.merge(incoming).expect("body cursor has one storage owner");
        Ok(())
    }
    fn release(&mut self, bytes: usize) {
        self.storage.resize(self.storage.bytes() - bytes as u64).expect("shrinking a cursor lease is admitted");
    }
    fn finish(&mut self) {
        self.storage.resize(0).expect("shrinking a cursor lease is admitted");
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn text(&mut self, text: &str, at: At) -> Result<(), Self::Error> {
        super::native_join_storage::check_text_bytes(self.budget.bounds(), text.len())
            .map_err(|stop| CheckedBodyLocationCursorError::Budget(stop.into()))?;
        self.reservation(at, text.len())
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn ordinal(
        &mut self,
        entry: &CheckedKeyOrdinal,
        _: At,
    ) -> Result<CheckedKeyOrdinal, Self::Error> {
        match entry {
            CheckedKeyOrdinal::Safe(value) => Ok(CheckedKeyOrdinal::Safe(*value)),
            CheckedKeyOrdinal::BeyondSafe(text) => {
                // Its original LEN ownership/work/reservation were admitted
                // before the path mutation. This is the text's only growth.
                let mut copy = String::new();
                copy.try_reserve_exact(text.len()).map_err(|_| {
                    CheckedBodyLocationCursorError::Budget(Stop::Physical(PhysicalStop::Allocation { requested_bytes: text.len() }).into())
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
    ) -> Result<Ordering, Self::Error> {
        super::traversal_budget::compare_ids(a, b, &mut self.budget, at.0).map_err(comparison_failure)
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn position(
        &mut self,
        package: &CheckedPackageV2,
        id: &CheckedNodeId,
    ) -> Result<Option<usize>, Self::Error> {
        super::traversal_budget::node_position(package, id, &mut self.budget, package_at().0)
            .map_err(comparison_failure)
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn sort(&mut self, slots: &[(usize, usize)], at: At) -> Result<Vec<usize>, Self::Error> {
        self.own(at, 2, (2 * std::mem::size_of::<Vec<usize>>()) as u128)?;
        let mut order = Vec::new();
        let mut buffer = Vec::new();
        self.work(at, slots.len() as u128)?;
        self.own(
            at,
            slots.len() as u128,
            (slots.len() * std::mem::size_of::<usize>()) as u128,
        )?;
        self.allocate(&mut order, slots.len(), at)?;
        self.allocate(&mut buffer, slots.len(), at)?;
        order.extend(0..slots.len());
        let scratch = buffer.capacity() * std::mem::size_of::<usize>();
        let sorted = super::use_location_walk::sort_prepared_indices(
            order,
            buffer,
            &mut FundedSort { cost: self, at },
            |left, right, paid| {
                paid.cost.work(paid.at, 1)?;
                let order = slots[left].0.cmp(&slots[right].0);
                if order.is_eq() {
                    paid.cost.work(paid.at, 1)?;
                    Ok(slots[left].1.cmp(&slots[right].1))
                } else {
                    Ok(order)
                }
            },
        )?;
        self.release(scratch);
        Ok(sorted)
    }
    fn read(&self, error: CheckedBodyLocationReadError) -> Self::Error {
        CheckedBodyLocationCursorError::Read(error)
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
struct FundedSort<'a, C> {
    cost: &'a mut C,
    at: At,
}
impl<C: Cost> super::use_location_walk::Charge for FundedSort<'_, C> {
    type Error = C::Error;
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn work(&mut self, _: super::CheckedUseLocationLocus, units: u64) -> Result<(), Self::Error> {
        self.cost.work(self.at, u128::from(units))
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn storage(
        &mut self,
        _: super::CheckedUseLocationLocus,
        bytes: usize,
    ) -> Result<(), Self::Error> {
        self.cost.reservation(self.at, bytes)
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn store(
        &mut self,
        _: super::CheckedUseLocationLocus,
        entries: usize,
        bytes: usize,
    ) -> Result<(), Self::Error> {
        self.cost.own(self.at, entries as u128, bytes as u128)
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn clear(
        &mut self,
        _: super::CheckedUseLocationLocus,
        entries: usize,
    ) -> Result<(), Self::Error> {
        self.cost.work(self.at, entries as u128)
    }
}

// Only the historical work-limit policy reaches this adapter. Funded calls
// use the original comparison owner and its separate ownership/reservation events.
struct Comparison<'a> {
    cost: &'a mut Allowance,
    at: At,
}
impl super::use_location_walk::Charge for Comparison<'_> {
    type Error = CheckedBodyLocationReadError;
    fn work(&mut self, _: super::CheckedUseLocationLocus, amount: u64) -> Result<(), Self::Error> {
        // Preflight and the ensuing comparison both inspect the paid identity.
        self.cost
            .inspection(self.at, u128::from(amount).saturating_mul(2))
    }
    fn storage(
        &mut self,
        _: super::CheckedUseLocationLocus,
        bytes: usize,
    ) -> Result<(), Self::Error> {
        self.cost.inspection(self.at, bytes as u128)
    }
}
fn legacy_compare(
    a: &CheckedNodeId,
    b: &CheckedNodeId,
    at: At,
    cost: &mut Allowance,
) -> Result<Ordering, CheckedBodyLocationReadError> {
    super::use_location_walk::cmp_ids(
        a,
        b,
        super::CheckedUseLocationLocus::Root,
        &mut Comparison { cost, at },
    )
}
#[implements("FR-038-AC-665", "FR-038-AC-669")]
fn find<C: Cost>(
    package: &CheckedPackageV2,
    id: &CheckedNodeId,
    cost: &mut C,
) -> Result<Option<usize>, C::Error> {
    cost.position(package, id)
}

impl CheckedPackageV2 {
    /// Lazily rebuild one local function's captured paths under finite work.
    #[implements("FR-322-AC-539")]
    #[implements("FR-322-AC-541")]
    #[implements("FR-322-AC-542")]
    pub fn body_locations(
        &self,
        function: &CheckedNodeId,
        work_limit: u64,
    ) -> Result<CheckedBodyLocations<'_>, CheckedBodyLocationReadError> {
        let mut cost = Allowance {
            limit: work_limit,
            consumed: 0,
        };
        let state = State::new(self, function, &mut cost)?;
        Ok(CheckedBodyLocations { state, cost })
    }
    /// Rebuild captured paths using the original caller's cumulative budget.
    /// No allowance is reset; failures retain paid counters and original cause.
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    pub fn body_locations_with_budget<B: CheckedTraversalBudget>(
        &self,
        function: &CheckedNodeId,
        budget: B,
    ) -> Result<CheckedBodyLocationsWithBudget<'_, B>, CheckedBodyLocationCursorError<B::Error>>
    {
        let storage = budget.storage().reserve(0).map_err(|stop| CheckedBodyLocationCursorError::Budget(stop.into()))?;
        let mut cost = Caller { budget, storage };
        let state = State::new(self, function, &mut cost)?;
        Ok(CheckedBodyLocationsWithBudget { state, cost })
    }
    /// Convenience read borrowing the original native ledger and Cancel.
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
        self.body_locations_with_budget(function, CheckedNativeTraversalBudget::new(bounds, storage))
    }
}
impl CheckedBodyLocations<'_> {
    /// Cumulative setup, traversal and reconstruction work charged so far.
    pub fn work_consumed(&self) -> u64 {
        self.cost.consumed
    }
    /// Lend the next row/path; any failure fuses the cursor before publication.
    pub fn next_location(
        &mut self,
    ) -> Result<Option<CheckedBodyLocationRead<'_>>, CheckedBodyLocationReadError> {
        self.state.next(&mut self.cost)
    }
}
impl<B: CheckedTraversalBudget> CheckedBodyLocationsWithBudget<'_, B> {
    /// Lend the next exact row/path; a caller denial/cancellation fuses it.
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
    fn new<C: Cost>(
        package: &'a CheckedPackageV2,
        function: &CheckedNodeId,
        cost: &mut C,
    ) -> Result<Self, C::Error> {
        let at = package_at();
        cost.inspection(at, 1)?;
        let data = package
            .wire
            .checked_term_data
            .as_ref()
            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::Unavailable))?;
        let rows = &data.body_locations;
        cost.work(at, 1)?;
        let position = find(package, function, cost)?
            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingFunction))?;
        cost.inspection(
            node_at(position),
            (function.package.len() as u128)
                .saturating_add(package.wire.name.len() as u128)
                .saturating_add(1),
        )?;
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
            cost.inspection(node_at(position), 1)?;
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
        cost.own(at, 4, std::mem::size_of::<Self>() as u128)?;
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
        cost.inspection(
            at,
            (start.package.len() as u128)
                .saturating_add(package.wire.name.len() as u128)
                .saturating_add(owner.len() as u128),
        )?;
        if !in_body_scope(start, &package.wire.name, owner) {
            return Ok(state);
        }
        cost.work(at, 1)?;
        let start = find(package, start, cost)?
            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingFunction))?;
        cost.inspection(node_at(start), 1)?;
        if !package
            .kinds
            .get(start)
            .copied()
            .is_some_and(CheckedNodeKind::is_body_walk_node)
        {
            return Ok(state);
        }
        cost.work(at, package.wire.semantic_graph.nodes.len() as u128)?;
        let nodes = package.wire.semantic_graph.nodes.len();
        cost.own(
            at,
            nodes as u128,
            (nodes * std::mem::size_of::<usize>()) as u128,
        )?;
        cost.allocate(&mut state.visits, nodes, at)?;
        state.visits.resize(nodes, 0);
        cost.work(at, rows.len() as u128)?;
        cost.allocate(&mut state.slots, rows.len(), at)?;
        for (row_index, row) in rows.iter().enumerate() {
            let at = row_at(row_index);
            cost.work(at, 1)?;
            let CheckedBodyLocationOrigin::FunctionBody {
                function: owner, ..
            } = &row.location.origin;
            if cost.compare(owner, function, at)?.is_eq() {
                cost.work(at, 1)?;
                let application = find(package, &row.application, cost)?
                    .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingRow))?;
                cost.inspection(at, 1)?;
                cost.own(at, 1, std::mem::size_of::<(usize, usize)>() as u128)?;
                state.slots.push((application, row_index));
            }
        }
        // Fallible insertion sorting would be quadratic on shared rows. Use
        // the existing paid index-sort owner, then move scalar slot entries.
        let order = cost.sort(&state.slots, at)?;
        let order_bytes = order.capacity() * std::mem::size_of::<usize>();
        cost.inspection(at, order.len() as u128)?;
        cost.own(
            at,
            order.len() as u128 + 1,
            (std::mem::size_of::<Vec<(usize, usize)>>() as u128)
                + (order.len() * std::mem::size_of::<(usize, usize)>()) as u128,
        )?;
        let mut sorted = Vec::new();
        cost.allocate(&mut sorted, order.len(), at)?;
        for index in order {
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
    fn reserve<T, C: Cost>(
        values: &mut Vec<T>,
        additional: usize,
        at: At,
        cost: &mut C,
    ) -> Result<(), C::Error> {
        let required = values.len().saturating_add(additional);
        if required > values.capacity() {
            let capacity = values.capacity().saturating_mul(2).max(4).max(required);
            cost.inspection(at, values.len() as u128)?;
            cost.growth(at, capacity.saturating_sub(values.capacity()))?;
            cost.allocate(values, capacity, at)?;
        }
        Ok(())
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn push<C: Cost>(&mut self, task: Task<'a>, at: At, cost: &mut C) -> Result<(), C::Error> {
        cost.work(at, 1)?;
        cost.own(at, 1, std::mem::size_of::<Task<'_>>() as u128)?;
        Self::reserve(&mut self.pending, 1, at, cost)?;
        self.pending.push(task);
        Ok(())
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    fn next<C: Cost>(
        &mut self,
        cost: &mut C,
    ) -> Result<Option<CheckedBodyLocationRead<'_>>, C::Error> {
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
    fn release_storage<C: Cost>(&mut self, cost: &mut C) {
        self.slots = Vec::new();
        self.visits = Vec::new();
        self.pending = Vec::new();
        self.path = Vec::new();
        cost.finish();
    }
    #[implements("FR-038-AC-665", "FR-038-AC-669")]
    #[implements("FSpec-FR-322-AC-678")]
    fn advance<C: Cost>(&mut self, cost: &mut C) -> Result<Option<usize>, C::Error> {
        while !self.pending.is_empty() {
            cost.work(package_at(), 1)?;
            let Some(task) = self.pending.pop() else {
                break;
            };
            match task {
                Task::Node(position) => {
                    let at = node_at(position);
                    cost.inspection(at, 2)?;
                    let node = self
                        .package
                        .wire
                        .semantic_graph
                        .nodes
                        .get(position)
                        .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingRow))?;
                    self.push(Task::Term(&node.body), at, cost)?;
                    // is_term compares only the fixed three control identities.
                    if let CheckedTerm::Application { operation, .. } = &node.body {
                        if let Some(identity) = operation.identity() {
                            cost.inspection(at, (identity.len() as u128).saturating_mul(3))?;
                        }
                    }
                    if self
                        .package
                        .kinds
                        .get(position)
                        .is_some_and(|kind| is_term(*kind, &node.body))
                    {
                        let (mut low, mut high) = (0, self.slots.len());
                        while low < high {
                            cost.inspection(at, 1)?;
                            let mid = low + (high - low) / 2;
                            if self.slots[mid].0 < position {
                                low = mid + 1;
                            } else {
                                high = mid;
                            }
                        }
                        cost.inspection(at, 4)?;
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
                        cost.work(at, u128::from(row.location.up).saturating_add(1))?;
                        let keep = usize::try_from(row.location.up)
                            .ok()
                            .and_then(|up| self.path.len().checked_sub(up))
                            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingRow))?;
                        cost.work(at, row.location.down.len() as u128)?;
                        cost.inspection(at, row.location.down.len() as u128)?;
                        for entry in &row.location.down {
                            if let CheckedKeyOrdinal::BeyondSafe(text) = entry {
                                cost.work(at, text.len() as u128)?;
                                cost.text(text, at)?;
                            }
                        }
                        cost.inspection(at, (self.path.len() - keep) as u128)?;
                        let released = self.path[keep..].iter().map(|entry| match entry {
                            CheckedKeyOrdinal::BeyondSafe(text) => text.len(),
                            CheckedKeyOrdinal::Safe(_) => 0,
                        }).sum::<usize>();
                        self.path.truncate(keep);
                        cost.release(released);
                        cost.own(
                            at,
                            row.location.down.len() as u128,
                            (row.location.down.len() * std::mem::size_of::<CheckedKeyOrdinal>())
                                as u128,
                        )?;
                        Self::reserve(&mut self.path, row.location.down.len(), at, cost)?;
                        for entry in &row.location.down {
                            let copied = cost.ordinal(entry, at)?;
                            self.path.push(copied);
                        }
                        return Ok(Some(row_index));
                    }
                }
                Task::Term(term) => match term {
                    CheckedTerm::Reference { target } => {
                        let at = package_at();
                        cost.work(at, 1)?;
                        cost.inspection(
                            at,
                            (target.package.len() as u128)
                                .saturating_add(self.package.wire.name.len() as u128)
                                .saturating_add(self.owner.len() as u128),
                        )?;
                        if in_body_scope(target, &self.package.wire.name, self.owner) {
                            if let Some(position) = find(self.package, target, cost)? {
                                cost.inspection(node_at(position), 1)?;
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
                        cost.work(package_at(), arguments.len() as u128)?;
                        cost.own(
                            package_at(),
                            arguments.len() as u128,
                            (arguments.len() * std::mem::size_of::<Task<'_>>()) as u128,
                        )?;
                        Self::reserve(&mut self.pending, arguments.len(), package_at(), cost)?;
                        self.pending.extend(arguments.iter().rev().map(Task::Term));
                    }
                    CheckedTerm::Aggregate { members, .. } => {
                        cost.work(package_at(), members.len() as u128)?;
                        cost.own(
                            package_at(),
                            members.len() as u128,
                            (members.len() * std::mem::size_of::<Task<'_>>()) as u128,
                        )?;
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
        let mut cursor = package
            .body_locations(&function, 1_000)
            .expect("function body cursor");
        let location = cursor
            .next_location()
            .expect("cursor step")
            .expect("option payload application row");

        assert_eq!(location.row.application, expected_application);
        assert_eq!(location.row.occurrence.ordinal, 0);
        assert_eq!(location.row.term_ordinal, 0);
        assert_eq!(location.path, [CheckedKeyOrdinal::Safe(0)]);
        assert!(cursor.next_location().expect("cursor exhaustion").is_none());
    }
}
