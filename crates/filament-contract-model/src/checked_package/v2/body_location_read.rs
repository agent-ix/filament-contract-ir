// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bounded, lazy reconstruction of admitted function-body locations.

use super::body_locations::{is_term, is_walk_node};
use super::checked_term_data::{
    CheckedBodyLocationOrigin, CheckedBodySemanticLocation, CheckedKeyOrdinal,
};
use super::{
    CheckedBindingNameKind, CheckedNodeId, CheckedNodeKind, CheckedPackageV2, CheckedTerm,
    NativeJoinBudget, NativeJoinCharge, NativeJoinChargeKind, NativeJoinDeniedCharge,
    NativeJoinLocus, NativeJoinLocusSource,
};
use filament_exact::{Cancel, CancelCause};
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

/// Stable class of a caller-funded body-location failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedBodyLocationBudgetErrorCode {
    /// The original native work or logical-storage allowance denied a charge.
    Exhausted,
    /// The original cancellation handle stopped the traversal.
    Cancelled,
}

/// Original failure and paid prefix of a caller-funded body-location operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum CheckedBodyLocationBudgetError {
    /// A denied charge, excluded in full from the paid prefix.
    #[error("body location traversal exhausted {denied:?} at {locus:?}")]
    Exhausted {
        /// Original first denied charge.
        denied: NativeJoinDeniedCharge,
        /// Original configured bound of its resource.
        bound: u64,
        /// Original cumulative successfully paid counters.
        paid: NativeJoinCharge,
        /// Non-owning original input coordinate.
        locus: NativeJoinLocus,
    },
    /// Cancellation retains its actual cause and never invents a meter denial.
    #[error("body location traversal cancelled: {cause:?}")]
    Cancelled {
        /// Cause on the original handle.
        cause: CancelCause,
        /// Original cumulative successfully paid counters.
        paid: NativeJoinCharge,
        /// Input coordinate of the interrupted operation.
        locus: NativeJoinLocus,
    },
}
impl CheckedBodyLocationBudgetError {
    /// Stable failure category, independent of diagnostic wording.
    pub const fn code(&self) -> CheckedBodyLocationBudgetErrorCode {
        match self {
            Self::Exhausted { .. } => CheckedBodyLocationBudgetErrorCode::Exhausted,
            Self::Cancelled { .. } => CheckedBodyLocationBudgetErrorCode::Cancelled,
        }
    }
}

/// Stable class of a generic caller-funded cursor error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedBodyLocationCursorErrorCode {
    /// A semantic body-reader failure.
    Read,
    /// The original caller rejected a work or storage charge.
    Budget,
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
}
impl<E> CheckedBodyLocationCursorError<E> {
    /// Stable category, independent of the caller's diagnostic wording.
    pub const fn code(&self) -> CheckedBodyLocationCursorErrorCode {
        match self {
            Self::Read(_) => CheckedBodyLocationCursorErrorCode::Read,
            Self::Budget(_) => CheckedBodyLocationCursorErrorCode::Budget,
        }
    }
}

/// Original caller-owned work/storage admission, including cancellation.
///
/// The caller must admit each full charge before returning success and return
/// its original typed failure on denial/cancellation. The cursor neither owns
/// replacement counters nor reconstructs a caller's failure from a delta.
pub trait CheckedBodyLocationBudget {
    /// Original caller error, preserved verbatim by the cursor.
    type Error;
    /// Admit the complete work or logical-storage charge before the operation.
    fn charge(
        &mut self,
        kind: NativeJoinChargeKind,
        amount: u128,
        locus: NativeJoinLocus,
    ) -> Result<(), Self::Error>;
}
impl<B: CheckedBodyLocationBudget + ?Sized> CheckedBodyLocationBudget for &mut B {
    type Error = B::Error;
    fn charge(
        &mut self,
        kind: NativeJoinChargeKind,
        amount: u128,
        locus: NativeJoinLocus,
    ) -> Result<(), Self::Error> {
        (**self).charge(kind, amount, locus)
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
pub struct CheckedBodyLocationsWithBudget<'p, B: CheckedBodyLocationBudget> {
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
    fn storage(&mut self, at: At, amount: u128) -> Result<(), Self::Error>;
    // Complete funded accounting also includes inspections omitted by the
    // historical work-limit tariff. Both modes execute this same state machine.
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
    fn storage(&mut self, _: At, _: u128) -> Result<(), Self::Error> {
        Ok(())
    }
    fn inspection(&mut self, _: At, _: u128) -> Result<(), Self::Error> {
        Ok(())
    }
    fn read(&self, error: CheckedBodyLocationReadError) -> Self::Error {
        error
    }
}
/// Borrowing convenience adapter for the original native ledger and Cancel.
/// It never creates or resets an allowance or cancellation handle.
pub struct CheckedBodyLocationNativeBudget<'b> {
    budget: &'b mut NativeJoinBudget,
    cancel: &'b Cancel,
}
impl<'b> CheckedBodyLocationNativeBudget<'b> {
    /// Borrow the caller's original cumulative ledger and cancellation handle.
    pub fn new(budget: &'b mut NativeJoinBudget, cancel: &'b Cancel) -> Self {
        Self { budget, cancel }
    }
    /// Original cumulative paid counters, including charges preceding this read.
    pub fn consumed(&self) -> NativeJoinCharge {
        self.budget.consumed()
    }
}
impl CheckedBodyLocationNativeBudget<'_> {
    #[implements("FR-038-AC-665")]
    fn admit(
        &mut self,
        at: At,
        kind: NativeJoinChargeKind,
        amount: u128,
    ) -> Result<(), CheckedBodyLocationBudgetError> {
        if let Some(denied) = self.budget.first_unpaid() {
            return Err(CheckedBodyLocationBudgetError::Exhausted {
                denied,
                bound: match denied.kind {
                    NativeJoinChargeKind::Work => self.budget.work_limit(),
                    NativeJoinChargeKind::Storage => self.budget.storage_limit(),
                },
                paid: self.budget.consumed(),
                locus: self.budget.first_unpaid_locus().unwrap_or(at.0),
            });
        }
        if self.cancel.poll() {
            return Err(CheckedBodyLocationBudgetError::Cancelled {
                cause: self.cancel.cause().expect("poll retains its first cause"),
                paid: self.budget.consumed(),
                locus: at.0,
            });
        }
        self.budget
            .accounted_charge(kind, amount, at.0)
            .map_err(|denied| CheckedBodyLocationBudgetError::Exhausted {
                denied,
                bound: match denied.kind {
                    NativeJoinChargeKind::Work => self.budget.work_limit(),
                    NativeJoinChargeKind::Storage => self.budget.storage_limit(),
                },
                paid: self.budget.consumed(),
                locus: self.budget.first_unpaid_locus().unwrap_or(at.0),
            })
    }
}
impl CheckedBodyLocationBudget for CheckedBodyLocationNativeBudget<'_> {
    type Error = CheckedBodyLocationBudgetError;
    #[implements("FR-038-AC-665")]
    fn charge(
        &mut self,
        kind: NativeJoinChargeKind,
        amount: u128,
        locus: NativeJoinLocus,
    ) -> Result<(), Self::Error> {
        self.admit(At(locus), kind, amount)
    }
}
struct Caller<B>(B);
impl<B: CheckedBodyLocationBudget> Cost for Caller<B> {
    type Error = CheckedBodyLocationCursorError<B::Error>;
    fn work(&mut self, at: At, amount: u128) -> Result<(), Self::Error> {
        self.0
            .charge(NativeJoinChargeKind::Work, amount, at.0)
            .map_err(CheckedBodyLocationCursorError::Budget)
    }
    fn storage(&mut self, at: At, amount: u128) -> Result<(), Self::Error> {
        self.0
            .charge(NativeJoinChargeKind::Storage, amount, at.0)
            .map_err(CheckedBodyLocationCursorError::Budget)
    }
    fn read(&self, error: CheckedBodyLocationReadError) -> Self::Error {
        CheckedBodyLocationCursorError::Read(error)
    }
}

// The existing compact-identity comparator owns its scratch layout. A byte
// reservation plus one container conservatively covers its logical handles.
struct Comparison<'a, C> {
    cost: &'a mut C,
    at: At,
}
impl<C: Cost> super::use_location_walk::Charge for Comparison<'_, C> {
    type Error = C::Error;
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
        self.cost.inspection(self.at, bytes as u128)?;
        self.cost
            .storage(self.at, (bytes as u128).saturating_add(1))
    }
}
#[implements("FR-038-AC-665")]
fn compare<C: Cost>(
    a: &CheckedNodeId,
    b: &CheckedNodeId,
    at: At,
    cost: &mut C,
) -> Result<Ordering, C::Error> {
    super::use_location_walk::cmp_ids(
        a,
        b,
        super::CheckedUseLocationLocus::Root,
        &mut Comparison { cost, at },
    )
}
#[implements("FR-038-AC-665")]
fn find<C: Cost>(
    package: &CheckedPackageV2,
    id: &CheckedNodeId,
    cost: &mut C,
) -> Result<Option<usize>, C::Error> {
    package.node_index.find_using(|position| {
        compare(
            &package.wire.semantic_graph.nodes[position].node_id,
            id,
            node_at(position),
            cost,
        )
    })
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
    #[implements("FR-038-AC-665")]
    pub fn body_locations_with_budget<B: CheckedBodyLocationBudget>(
        &self,
        function: &CheckedNodeId,
        budget: B,
    ) -> Result<CheckedBodyLocationsWithBudget<'_, B>, CheckedBodyLocationCursorError<B::Error>>
    {
        let mut cost = Caller(budget);
        let state = State::new(self, function, &mut cost)?;
        Ok(CheckedBodyLocationsWithBudget { state, cost })
    }
    /// Convenience read borrowing the original native ledger and Cancel.
    #[implements("FR-038-AC-665")]
    pub fn body_locations_with_native_budget<'p, 'b>(
        &'p self,
        function: &CheckedNodeId,
        budget: &'b mut NativeJoinBudget,
        cancel: &'b Cancel,
    ) -> Result<
        CheckedBodyLocationsWithBudget<'p, CheckedBodyLocationNativeBudget<'b>>,
        CheckedBodyLocationCursorError<CheckedBodyLocationBudgetError>,
    > {
        self.body_locations_with_budget(
            function,
            CheckedBodyLocationNativeBudget::new(budget, cancel),
        )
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
impl<B: CheckedBodyLocationBudget> CheckedBodyLocationsWithBudget<'_, B> {
    /// Lend the next exact row/path; a caller denial/cancellation fuses it.
    #[implements("FR-038-AC-665")]
    pub fn next_location(
        &mut self,
    ) -> Result<Option<CheckedBodyLocationRead<'_>>, CheckedBodyLocationCursorError<B::Error>> {
        self.state.next(&mut self.cost)
    }
}
impl<'a> State<'a> {
    #[implements("FR-038-AC-665")]
    fn new<C: Cost>(
        package: &'a CheckedPackageV2,
        function: &CheckedNodeId,
        cost: &mut C,
    ) -> Result<Self, C::Error> {
        let at = package_at();
        cost.inspection(at, 1)?;
        let rows = &package
            .wire
            .checked_term_data
            .as_ref()
            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::Unavailable))?
            .body_locations;
        cost.work(at, 1)?;
        let position = find(package, function, cost)?
            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingFunction))?;
        cost.inspection(
            node_at(position),
            (function.package.len() as u128)
                .saturating_add(package.wire.name.len() as u128)
                .saturating_add(1),
        )?;
        if function.package.as_ref() != package.wire.name.as_ref()
            || !matches!(
                package.kinds.get(position),
                Some(CheckedNodeKind::Function(_))
            )
        {
            return Err(cost.read(CheckedBodyLocationReadError::MissingFunction));
        }
        let mut start = None;
        let CheckedTerm::Aggregate { members, .. } = &package.wire.semantic_graph.nodes[position].body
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
        cost.storage(at, 4)?;
        let mut state = Self {
            package,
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
            (start.package.len() as u128).saturating_add(package.wire.name.len() as u128),
        )?;
        if start.package.as_ref() != package.wire.name.as_ref() {
            return Ok(state);
        }
        cost.work(at, 1)?;
        let start = find(package, start, cost)?
            .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingFunction))?;
        cost.inspection(node_at(start), 1)?;
        if !package.kinds.get(start).copied().is_some_and(is_walk_node) {
            return Ok(state);
        }
        cost.work(at, package.wire.semantic_graph.nodes.len() as u128)?;
        cost.storage(at, package.wire.semantic_graph.nodes.len() as u128)?;
        state.visits = vec![0; package.wire.semantic_graph.nodes.len()];
        cost.work(at, rows.len() as u128)?;
        cost.storage(at, rows.len() as u128)?;
        state.slots = Vec::with_capacity(rows.len());
        for (row_index, row) in rows.iter().enumerate() {
            let at = row_at(row_index);
            cost.work(at, 1)?;
            let CheckedBodyLocationOrigin::FunctionBody {
                function: owner, ..
            } = &row.location.origin;
            if compare(owner, function, at, cost)?.is_eq() {
                cost.work(at, 1)?;
                let application = find(package, &row.application, cost)?
                    .ok_or_else(|| cost.read(CheckedBodyLocationReadError::MissingRow))?;
                state.slots.push((application, row_index));
            }
        }
        // Fallible insertion sorting would be quadratic on shared rows. Use
        // the existing paid index-sort owner, then move scalar slot entries.
        let order = super::use_location_walk::sort_indices(
            state.slots.len(),
            &mut Comparison { cost, at },
            |left, right, paid| {
                super::use_location_walk::Charge::work(
                    paid,
                    super::CheckedUseLocationLocus::Root,
                    2,
                )?;
                Ok(state.slots[left].cmp(&state.slots[right]))
            },
        )?;
        cost.inspection(at, order.len() as u128)?;
        cost.storage(at, (order.len() as u128).saturating_add(1))?;
        state.slots = order.into_iter().map(|index| state.slots[index]).collect();
        state.push(Task::Node(start), node_at(start), cost)?;
        Ok(state)
    }
    #[implements("FR-038-AC-665")]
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
            cost.work(at, capacity.saturating_sub(values.capacity()) as u128)?;
            cost.storage(at, capacity.saturating_sub(values.capacity()) as u128)?;
            values.reserve_exact(capacity - values.len());
        }
        Ok(())
    }
    #[implements("FR-038-AC-665")]
    fn push<C: Cost>(&mut self, task: Task<'a>, at: At, cost: &mut C) -> Result<(), C::Error> {
        cost.work(at, 1)?;
        Self::reserve(&mut self.pending, 1, at, cost)?;
        self.pending.push(task);
        Ok(())
    }
    #[implements("FR-038-AC-665")]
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
                Ok(None)
            }
            Err(error) => {
                self.finished = true;
                Err(error)
            }
        }
    }
    #[implements("FR-038-AC-665")]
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
                                cost.storage(at, (text.len() as u128).saturating_add(1))?;
                            }
                        }
                        self.path.truncate(keep);
                        Self::reserve(&mut self.path, row.location.down.len(), at, cost)?;
                        self.path.extend(row.location.down.iter().cloned());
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
                                .saturating_add(self.package.wire.name.len() as u128),
                        )?;
                        if target.package.as_ref() == self.package.wire.name.as_ref() {
                            if let Some(position) = find(self.package, target, cost)? {
                                cost.inspection(node_at(position), 1)?;
                                if self
                                    .package
                                    .kinds
                                    .get(position)
                                    .copied()
                                    .is_some_and(is_walk_node)
                                {
                                    self.push(Task::Node(position), node_at(position), cost)?;
                                }
                            }
                        }
                    }
                    CheckedTerm::Application { arguments, .. } => {
                        cost.work(package_at(), arguments.len() as u128)?;
                        Self::reserve(&mut self.pending, arguments.len(), package_at(), cost)?;
                        self.pending.extend(arguments.iter().rev().map(Task::Term));
                    }
                    CheckedTerm::Aggregate { members, .. } => {
                        cost.work(package_at(), members.len() as u128)?;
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
                "body_locations":[{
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
            schedulability_claim_index: Vec::new(),
            monitor_plan_index: Vec::new(),
            terminal_rows: std::sync::Arc::new(Vec::new()),
            probabilistic_claims: std::sync::Arc::new(Vec::new()),
            timed_model_roots: Vec::new(),
            node_index: std::sync::Arc::new(super::super::retained_node_index(&wire)),
            structural_keys: Vec::new(),
            slot_view: std::sync::Arc::new(std::sync::OnceLock::new()),
            source_index: std::sync::Arc::new(super::super::retained_source_index(&wire)),
            lowering_facts: Vec::new(),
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
