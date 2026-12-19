// SPDX-License-Identifier: AGPL-3.0-or-later
//! Charging helpers of the strict V2 read's wire-check stages: every heap
//! block is charged to the caller's budget, at the stage locus, before it is
//! requested.
//!
//! Implements: FR-038 "Budget-charged strict read".

use super::budgeted_read::denial;
use super::native_join_budget::{
    NativeJoinBudget, NativeJoinChargeKind, NativeJoinLocus, NativeJoinLocusSource,
    PackageReadStage,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::CheckedOperandEntry;
use crate::checked_package::shared::JsonPointer;
use crate::checked_package::shared::{CheckedNodeId, CheckedNodePathSegment};
use ix_trace_rs::implements;
use std::cell::{RefCell, RefMut};
use std::sync::Arc;

/// The smallest capacity a charged list grows to, and its growth factor: the
/// policy of `filament-walk` and `filament-canonical`, so one account stays exact.
const MINIMUM_CAPACITY: usize = 4;

/// A charge site: the stage, the index its table names and its static form.
#[derive(Clone, Copy, Debug)]
pub(in crate::checked_package) struct Site {
    pub(super) stage: PackageReadStage,
    pub(super) index: usize,
    pub(super) form: &'static str,
}

impl Site {
    pub(in crate::checked_package) fn new(
        stage: PackageReadStage,
        index: usize,
        form: &'static str,
    ) -> Self {
        Self { stage, index, form }
    }

    /// The same site with another form.
    pub(in crate::checked_package) fn form(self, form: &'static str) -> Self {
        Self { form, ..self }
    }

    pub(super) fn locus(self) -> NativeJoinLocus {
        NativeJoinLocus {
            source: NativeJoinLocusSource::PackageRead(self.stage, self.index),
            form: self.form,
        }
    }
}

/// A charge the sink refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::checked_package) struct Denied;

/// Where a read's heap requests are charged: the caller's budget, or a meter
/// with a limit of its own. A request is charged before it is made.
pub(in crate::checked_package) trait ReadStorage {
    /// Optional original-caller admission for standalone node-ID inspections.
    fn node_id_work(&mut self, _units: u128) -> Result<(), Denied> {
        Ok(())
    }

    /// Check a borrowed path spelling against the caller's value limits.
    fn node_id_text(&mut self, _text: &str) -> Result<(), Denied> { Ok(()) }

    /// The read-storage bytes admitted so far, including temporary blocks.
    fn read_storage_consumed(&self) -> u64;

    /// Admits `bytes` of heap about to be requested at `site`, or refuses.
    fn reserve(&mut self, bytes: u128, site: Site) -> Result<(), Denied>;

    /// Release an earlier allocation after its backing block is freed.
    fn release(&mut self, _bytes: u64) {}

    /// Charges validation work before processing a wire row. The pointer is
    /// built only when the charge fails.
    fn charge_work(
        &mut self,
        work: u64,
        site: Site,
        at: &mut dyn FnMut() -> JsonPointer,
    ) -> Result<(), ValidationFailure>;

    /// Pays an owned outcome before construction. Unmetered sinks need only
    /// reserve; actual native budgets also retain its paid/pending identity.
    fn reserve_diagnostic(
        &mut self,
        bytes: u128,
        site: Site,
        _pending: super::CheckedPackagePendingOutcome,
    ) -> Result<(), Denied> {
        self.reserve(bytes, site)
    }

    /// The stop that ends the read after this sink refused a request.
    fn denial(&self) -> ValidationFailure;

    /// The read's shared block holding `text`, when it has one.
    fn known_name(&self, text: &str) -> Option<std::sync::Arc<str>>;
}

/// A shared copy of `text`: the read's own block when its name table holds the
/// text, which requests nothing, else one new block charged first.
#[implements("FR-038-AC-651")]
pub(super) fn shared_text<S: ReadStorage + ?Sized>(
    sink: &mut S,
    site: Site,
    text: &str,
) -> Result<std::sync::Arc<str>, Denied> {
    if let Some(shared) = sink.known_name(text) {
        return Ok(shared);
    }
    sink.reserve(
        crate::checked_package::shared::arc_str_bytes(text.len()) as u128,
        site,
    )?;
    Ok(std::sync::Arc::from(text))
}

impl ReadStorage for NativeJoinBudget {
    fn node_id_work(&mut self, _units: u128) -> Result<(), Denied> {
        if self.poll_read() { Ok(()) } else { Err(Denied) }
    }

    fn node_id_text(&mut self, text: &str) -> Result<(), Denied> {
        super::native_join_storage::check_text_bytes(self.bounds(), text.len())
            .map_err(|stop| { self.record_read_stop(stop); Denied })
    }

    #[implements("FSpec-FR-330-AC-17")]
    fn read_storage_consumed(&self) -> u64 {
        NativeJoinBudget::read_storage_consumed(self)
    }

    fn known_name(&self, text: &str) -> Option<std::sync::Arc<str>> {
        NativeJoinBudget::known_name(self, text)
    }

    fn reserve(&mut self, bytes: u128, site: Site) -> Result<(), Denied> {
        self.set_active_locus(Some(site.locus()));
        if self.charge_read_storage(bytes) {
            Ok(())
        } else {
            Err(Denied)
        }
    }

    fn release(&mut self, bytes: u64) {
        self.release_read_allocation(bytes);
    }

    fn charge_work(
        &mut self,
        work: u64,
        site: Site,
        at: &mut dyn FnMut() -> JsonPointer,
    ) -> Result<(), ValidationFailure> {
        self.bounds().poll().map_err(ValidationFailure::Stopped)?;
        let previous = self.active_locus();
        self.set_active_locus(Some(site.locus()));
        let admitted = self.charge(NativeJoinChargeKind::Work, u128::from(work));
        self.set_active_locus(previous);
        if admitted {
            Ok(())
        } else {
            Err(ValidationFailure::Budget(super::BudgetStop {
                resource: super::PackageReadResource::Work,
                amount: u128::from(work),
                path: Some(at()),
            }))
        }
    }

    fn reserve_diagnostic(
        &mut self,
        bytes: u128,
        site: Site,
        pending: super::CheckedPackagePendingOutcome,
    ) -> Result<(), Denied> {
        match self.reserve(bytes, site.form("diagnostic")) {
            Ok(()) => {
                self.set_paid(pending);
                Ok(())
            }
            Err(stop) => {
                self.set_pending(Some(pending));
                Err(stop)
            }
        }
    }

    fn denial(&self) -> ValidationFailure {
        denial(self)
    }
}

/// Pays a bare term refusal's complete payload before building its pointer,
/// boxed record or single location. The caller's sink retains the final
/// pending/paid outcome through the existing diagnostic reservation contract.
pub(in crate::checked_package) fn refuse_at(
    sink: &mut dyn ReadStorage,
    site: Site,
    code: crate::checked_package::shared::CheckedPackageRefusalCode,
    at: &crate::checked_package::common::Trail<'_>,
) -> ValidationFailure {
    use crate::checked_package::shared::{CheckedPackageRefusal, CheckedPackageRefusalLocation};
    let at = super::stage_storage::Position::Trail(*at);
    let bytes = (std::mem::size_of::<CheckedPackageRefusal>() as u128)
        .saturating_add(std::mem::size_of::<CheckedPackageRefusalLocation>() as u128)
        .saturating_add(at.pointer_len() as u128);
    match sink.reserve_diagnostic(
        bytes,
        site,
        super::CheckedPackagePendingOutcome::Refused(code),
    ) {
        Ok(()) => ValidationFailure::refused(code, at.build()),
        Err(_) => sink.denial(),
    }
}

/// Charges `bytes` of read storage at `site`.
pub(super) fn charge(
    budget: &mut NativeJoinBudget,
    site: Site,
    bytes: u128,
) -> Result<(), ValidationFailure> {
    budget.set_active_locus(Some(site.locus()));
    if budget.charge_read_storage(bytes) {
        Ok(())
    } else {
        Err(denial(budget))
    }
}

/// Charges `count` items of `T`.
pub(super) fn charge_items<T>(
    budget: &mut NativeJoinBudget,
    site: Site,
    count: usize,
) -> Result<(), ValidationFailure> {
    charge(
        budget,
        site,
        (count as u128).saturating_mul(std::mem::size_of::<T>() as u128),
    )
}

/// A vector of exactly `count` items of capacity, charged first.
pub(super) fn with_capacity<T>(
    budget: &mut NativeJoinBudget,
    site: Site,
    count: usize,
) -> Result<Vec<T>, ValidationFailure> {
    let bytes = allocation_size::<T>(count)?;
    charge_items::<T>(budget, site, count)?;
    let mut list = Vec::new();
    if list.try_reserve_exact(count).is_err() {
        budget.release_read_allocation(bytes as u64);
        return Err(allocation_failed(bytes));
    }
    Ok(list)
}

/// A vector of `count` clones of `item`, charged first.
pub(super) fn filled<T: Clone>(
    budget: &mut NativeJoinBudget,
    site: Site,
    count: usize,
    item: T,
) -> Result<Vec<T>, ValidationFailure> {
    let mut list = with_capacity(budget, site, count)?;
    list.resize(count, item);
    Ok(list)
}

/// Pushes `item`, charging the full new capacity first when the list grows
/// (doubling from four, reserved exactly).
pub(super) fn push<T>(
    budget: &mut NativeJoinBudget,
    site: Site,
    list: &mut Vec<T>,
    item: T,
) -> Result<(), ValidationFailure> {
    reserve(budget, site, list, 1)?;
    list.push(item);
    Ok(())
}

/// Pushes one item after charging the full capacity requested by a growth.
pub(super) fn push_charged<T>(
    sink: &mut dyn ReadStorage,
    site: Site,
    list: &mut Vec<T>,
    item: T,
) -> Result<(), ValidationFailure> {
    let needed = list.len().saturating_add(1);
    if needed > list.capacity() {
        let old_bytes = allocation_size::<T>(list.capacity())?;
        let capacity = needed
            .max(list.capacity().saturating_mul(2))
            .max(MINIMUM_CAPACITY);
        let new_bytes = allocation_size::<T>(capacity)?;
        sink.reserve(new_bytes as u128, site)
            .map_err(|_| sink.denial())?;
        if list.try_reserve_exact(capacity - list.len()).is_err() {
            sink.release(new_bytes as u64);
            return Err(allocation_failed(new_bytes));
        }
        sink.release(old_bytes as u64);
    }
    list.push(item);
    Ok(())
}

/// Charges the one buffer a `CheckedNodeId::clone` requests, its path. Its
/// texts and operand nodes are shared.
pub(super) fn charge_node_id_clone(
    sink: &mut dyn ReadStorage,
    site: Site,
    id: &CheckedNodeId,
) -> Result<(), ValidationFailure> {
    let bytes = (id.path.len() as u128)
        .saturating_mul(std::mem::size_of::<CheckedNodePathSegment>() as u128);
    sink.reserve(bytes, site).map_err(|_| sink.denial())
}

/// Makes room for `additional` more items, charging the full new capacity
/// first when the list grows.
pub(super) fn reserve<T>(
    budget: &mut NativeJoinBudget,
    site: Site,
    list: &mut Vec<T>,
    additional: usize,
) -> Result<(), ValidationFailure> {
    let needed = list.len().saturating_add(additional);
    let capacity = list.capacity();
    if needed <= capacity {
        return Ok(());
    }
    let target = needed.max(capacity.saturating_mul(2)).max(MINIMUM_CAPACITY);
    let old_bytes = allocation_size::<T>(capacity)?;
    let new_bytes = allocation_size::<T>(target)?;
    charge_items::<T>(budget, site, target)?;
    if list.try_reserve_exact(target - list.len()).is_err() {
        budget.release_read_allocation(new_bytes as u64);
        return Err(allocation_failed(new_bytes));
    }
    budget.release_read_allocation(old_bytes as u64);
    Ok(())
}

pub(super) fn allocation_size<T>(count: usize) -> Result<usize, ValidationFailure> {
    std::alloc::Layout::array::<T>(count)
        .map(|layout| layout.size())
        .map_err(|_| {
            ValidationFailure::Stopped(filament_exact::Stop::Physical(
                filament_exact::PhysicalStop::Capacity {
                    requested: filament_exact::Needed::from_size(
                        (count as u128).saturating_mul(std::mem::size_of::<T>() as u128),
                    ),
                },
            ))
        })
}

pub(super) fn allocation_failed(bytes: usize) -> ValidationFailure {
    ValidationFailure::Stopped(filament_exact::Stop::Physical(
        filament_exact::PhysicalStop::Allocation {
            requested_bytes: bytes,
        },
    ))
}

/// The bytes of the block `Arc::new` requests for a `T`: the strong and weak
/// counts and the value.
pub(super) fn arc_block_bytes<T>() -> usize {
    let align = std::mem::align_of::<T>().max(std::mem::align_of::<usize>());
    (2 * std::mem::size_of::<usize>() + std::mem::size_of::<T>()).next_multiple_of(align)
}

/// `Arc::new(value)`, its block charged first.
pub(super) fn new_arc<T>(
    budget: &mut NativeJoinBudget,
    site: Site,
    value: T,
) -> Result<Arc<T>, ValidationFailure> {
    charge(budget, site, arc_block_bytes::<T>() as u128)?;
    Ok(Arc::new(value))
}

/// Publish a retained vector's existing allocation and acquire the shared
/// owner allocation under the same caller's storage budget.
pub(super) fn retain_vec<T>(budget: &mut NativeJoinBudget, site: Site, items: Vec<T>) -> Result<filament_exact::StorageBox<super::native_join_storage::Leased<Vec<T>>>, ValidationFailure> {
    budget.set_active_locus(Some(site.locus()));
    let bytes = allocation_size::<T>(items.capacity())?;
    let lease = budget.take_read_allocation(bytes as u64);
    let payload = super::native_join_storage::Leased::new((items, lease));
    filament_exact::StorageBox::admitted(payload, budget.bounds(), budget.storage()).map_err(ValidationFailure::Stopped)
}

/// Sets no active locus: the stage is over.
pub(super) fn end_stage(budget: &mut NativeJoinBudget) {
    budget.set_active_locus(None);
}

/// The caller's budget, shared by the parts of one metered walk: the walker's
/// own stacks and the code that walks (a cursor's steps), each charged before
/// it grows.
pub(super) struct Meter<'b> {
    budget: RefCell<&'b mut NativeJoinBudget>,
}

impl<'b> Meter<'b> {
    pub(super) fn new(budget: &'b mut NativeJoinBudget) -> Self {
        Self {
            budget: RefCell::new(budget),
        }
    }

    /// The budget, for the stage's own charges between walks.
    pub(super) fn budget(&self) -> RefMut<'_, &'b mut NativeJoinBudget> {
        self.budget.borrow_mut()
    }

    /// Charges `bytes` at `site`.
    pub(super) fn charge(&self, site: Site, bytes: u128) -> Result<(), ValidationFailure> {
        charge(&mut self.budget.borrow_mut(), site, bytes)
    }

    /// A reservation for a walk of the check at `check`; the walker's own
    /// growths are charged with the form `"walk"`.
    pub(super) fn reservation(&self, check: Site) -> WalkReservation<'_> {
        WalkReservation {
            meter: self,
            check,
            scratch_bytes: 0,
        }
    }
}

/// What a metered walk charges: the read's budget through a [`Meter`], or any
/// [`ReadStorage`] sink through a [`SinkCell`].
pub(super) trait ChargeAt {
    /// Charges `bytes` at `site`.
    fn charge(&self, site: Site, bytes: u128) -> Result<(), ValidationFailure>;

    fn release(&self, bytes: u64);

    /// Pays an owned outcome through the same caller-owned diagnostic sink.
    fn reserve_diagnostic(
        &self,
        site: Site,
        bytes: u128,
        pending: super::CheckedPackagePendingOutcome,
    ) -> Result<(), Denied>;

    /// The stop that ends the read after a refused charge.
    fn denial(&self) -> ValidationFailure;
}

impl ChargeAt for Meter<'_> {
    fn charge(&self, site: Site, bytes: u128) -> Result<(), ValidationFailure> {
        Meter::charge(self, site, bytes)
    }

    fn release(&self, bytes: u64) {
        self.budget.borrow_mut().release_read_allocation(bytes);
    }

    fn reserve_diagnostic(
        &self,
        site: Site,
        bytes: u128,
        pending: super::CheckedPackagePendingOutcome,
    ) -> Result<(), Denied> {
        self.budget
            .borrow_mut()
            .reserve_diagnostic(bytes, site, pending)
    }

    fn denial(&self) -> ValidationFailure {
        denial(&self.budget())
    }
}

/// A [`ReadStorage`] sink shared by the parts of one metered walk.
pub(super) struct SinkCell<'s> {
    sink: RefCell<&'s mut dyn ReadStorage>,
}

impl<'s> SinkCell<'s> {
    pub(super) fn new(sink: &'s mut dyn ReadStorage) -> Self {
        Self {
            sink: RefCell::new(sink),
        }
    }

    /// A reservation for a walk of the check at `check`.
    pub(super) fn reservation(&self, check: Site) -> WalkReservation<'_> {
        WalkReservation {
            meter: self,
            check,
            scratch_bytes: 0,
        }
    }
}

impl ChargeAt for SinkCell<'_> {
    fn charge(&self, site: Site, bytes: u128) -> Result<(), ValidationFailure> {
        let mut sink = self.sink.borrow_mut();
        sink.reserve(bytes, site).map_err(|_| sink.denial())
    }

    fn release(&self, bytes: u64) {
        self.sink.borrow_mut().release(bytes);
    }

    fn reserve_diagnostic(
        &self,
        site: Site,
        bytes: u128,
        pending: super::CheckedPackagePendingOutcome,
    ) -> Result<(), Denied> {
        self.sink
            .borrow_mut()
            .reserve_diagnostic(bytes, site, pending)
    }

    fn denial(&self) -> ValidationFailure {
        self.sink.borrow().denial()
    }
}

/// A reservation for the walker: its growths charge the budget at the calling
/// check's stage and index with the form `"walk"`.
pub(super) struct WalkReservation<'m> {
    pub(super) meter: &'m dyn ChargeAt,
    /// The calling check's site: its form names the check's own temporaries.
    pub(super) check: Site,
    scratch_bytes: u64,
}

impl filament_walk::Reservation for WalkReservation<'_> {
    fn reserve(&mut self, bytes: usize) -> Result<(), filament_walk::Denied> {
        super::observe_allocation_class("walker_growth", || {
            self.meter
                .charge(self.check.form("walk"), bytes as u128)
                .map_err(|_| filament_walk::Denied)?;
            self.scratch_bytes = self.scratch_bytes.saturating_add(bytes as u64);
            Ok(())
        })
    }
}

impl Drop for WalkReservation<'_> {
    fn drop(&mut self) {
        self.meter.release(self.scratch_bytes);
    }
}

/// Runs `walker` over `root` on a heap stack whose every growth is charged
/// through `reservation`, and returns the denial the budget recorded when a
/// growth is refused.
pub(super) fn walk<W: filament_walk::Walk + ?Sized>(
    walker: &mut W,
    root: W::Node,
    reservation: &mut WalkReservation<'_>,
) -> Result<std::ops::ControlFlow<W::Stop>, ValidationFailure> {
    let result = filament_walk::walk_reserved(walker, root, reservation);
    let scratch = std::mem::take(&mut reservation.scratch_bytes);
    reservation.meter.release(scratch);
    result.map_err(|error| match error {
        filament_walk::Refusal::Denied { .. } => reservation.meter.denial(),
        filament_walk::Refusal::Allocation { requested } => allocation_failed(requested),
    })
}

/// Runs a test-only term oracle with an unlimited reservation.
#[cfg(test)]
pub(super) fn with_unmetered_walk<R>(walk: impl FnOnce(&mut WalkReservation<'_>) -> R) -> R {
    let mut budget = NativeJoinBudget::unlimited();
    let meter = Meter::new(&mut budget);
    let site = Site::new(PackageReadStage::Graph, 0, "walk");
    let mut reservation = meter.reservation(site);
    walk(&mut reservation)
}

/// An [`Ids`](crate::checked_package::common::Ids) charging `sink` at the
/// given stage, index and form, reading operand slots through `row`.
pub(in crate::checked_package) fn ids<'s, 'r>(
    sink: &'s mut dyn ReadStorage,
    stage: PackageReadStage,
    index: usize,
    form: &'static str,
    row: &'r [CheckedOperandEntry],
) -> crate::checked_package::common::Ids<'s, 'r> {
    crate::checked_package::common::Ids {
        sink,
        site: Site::new(stage, index, form),
        row,
    }
}

#[cfg(test)]
mod term_fault_storage_tests {
    use super::*;
    use crate::checked_package::common::{Step, Trail};
    use crate::checked_package::shared::CheckedPackageRefusalCode as Code;
    use ix_trace_rs::trace;

    #[trace("TC-472", "FR-038-AC-510", "FR-038-AC-511")]
    #[test]
    fn bare_term_diagnostic_retains_paid_and_pending_codes() {
        let steps = [
            Step::Key("semantic_graph"),
            Step::Key("nodes"),
            Step::Index(0),
            Step::Key("body"),
        ];
        let at = Trail::Base(&steps);
        for code in [Code::InvalidSemanticGraph, Code::MalformedWire] {
            let run = |budget: &mut NativeJoinBudget| {
                let mut outcome = None;
                let allocated = allocation_counter::measure(|| {
                    outcome = Some(refuse_at(
                        budget,
                        Site::new(PackageReadStage::Graph, 0, "scalar_type"),
                        code,
                        &at,
                    ))
                })
                .bytes_total;
                (outcome.unwrap(), allocated)
            };
            let mut ample = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(u64::MAX);
            let (result, allocated) = run(&mut ample);
            assert!(matches!(result,ValidationFailure::Refused(ref refusal) if refusal.code==code));
            let required = ample.read_storage_consumed();
            assert_eq!(allocated, required);
            assert_eq!(
                ample.take_paid(),
                Some(super::super::CheckedPackagePendingOutcome::Refused(code))
            );
            for limit in [0, required - 1] {
                let mut short = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
                let (result, allocated) = run(&mut short);
                assert!(matches!(result, ValidationFailure::Budget(_)));
                assert_eq!(allocated, 0);
                assert_eq!(short.read_storage_consumed(), 0);
                assert_eq!(
                    short.first_unpaid_read_storage(),
                    Some(u128::from(required))
                );
                assert_eq!(
                    short.take_pending(),
                    Some(super::super::CheckedPackagePendingOutcome::Refused(code))
                );
            }
        }
    }
}
