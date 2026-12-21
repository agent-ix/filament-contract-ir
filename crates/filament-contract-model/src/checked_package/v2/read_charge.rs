// SPDX-License-Identifier: AGPL-3.0-or-later
//! Charging helpers of the strict V2 read's wire-check stages: every heap
//! block is charged to the caller's budget, at the stage locus, before it is
//! requested.

use super::native_join_budget::{
    NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource, PackageReadStage,
};
use super::stage_storage::ScratchVec;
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

/// Where a read's heap requests are charged: the caller's budget, or a read context
/// with a limit of its own. A request is charged before it is made.
pub(in crate::checked_package) trait ReadStorage {
    /// Optional original-caller admission for standalone node-ID inspections.
    fn node_id_work(&mut self, _units: u128) -> Result<(), Denied> {
        Ok(())
    }

    /// Check a borrowed path spelling against the caller's value limits.
    fn node_id_text(&mut self, _text: &str) -> Result<(), Denied> {
        Ok(())
    }

    /// Admits `bytes` of heap about to be requested at `site`, or refuses.
    fn reserve(&mut self, bytes: u128, site: Site) -> Result<(), Denied>;

    /// Release an earlier allocation after its backing block is freed.
    fn release(&mut self, _bytes: u64) {}

    /// Bytes this sink holds for the read so far, when it keeps them in the
    /// read's retained group.
    fn held(&self) -> u64 {
        0
    }

    /// Moves `bytes` this sink holds in the read's retained group into a lease
    /// of their own, released when it drops. `None` when the sink keeps no
    /// such group.
    fn take(&mut self, _bytes: u64) -> Option<filament_exact::StorageLease> {
        None
    }

    /// Retains a separately leased block with this read's admitted storage.
    fn retain(&mut self, _lease: filament_exact::StorageLease) {}

    /// Charges validation work before processing a wire row. The pointer is
    /// built only when the charge fails.
    fn charge_work(
        &mut self,
        work: u64,
        site: Site,
        at: &mut dyn FnMut() -> JsonPointer,
    ) -> Result<(), ValidationFailure>;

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
        if self.poll_read() {
            Ok(())
        } else {
            Err(Denied)
        }
    }

    fn held(&self) -> u64 {
        self.read_allocation_mark()
    }

    fn take(&mut self, bytes: u64) -> Option<filament_exact::StorageLease> {
        Some(self.take_read_allocation(bytes))
    }

    fn node_id_text(&mut self, text: &str) -> Result<(), Denied> {
        super::native_join_storage::check_text_bytes(self.bounds(), text.len()).map_err(|stop| {
            self.record_read_stop(stop);
            Denied
        })
    }

    fn known_name(&self, text: &str) -> Option<std::sync::Arc<str>> {
        NativeJoinBudget::known_name(self, text)
    }

    fn reserve(&mut self, bytes: u128, site: Site) -> Result<(), Denied> {
        self.set_active_locus(Some(site.locus()));
        if self.reserve_read(bytes) {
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
        let admitted = self.visit(u128::from(work));
        self.set_active_locus(previous);
        if admitted {
            Ok(())
        } else {
            Err(visit_denial(self, at()))
        }
    }

    fn denial(&self) -> ValidationFailure {
        native_denial(self)
    }
}

fn native_denial(budget: &NativeJoinBudget) -> ValidationFailure {
    if let Some(stop) = budget.read_stop() {
        return ValidationFailure::Stopped(stop.clone());
    }
    let consumed = budget.visit_denial().map_or_else(
        || u128::from(budget.visits()),
        |denial| u128::from(budget.visits()).saturating_add(denial.visits),
    );
    ValidationFailure::incomplete(
        crate::checked_package::shared::CheckedPackageLimit::Work,
        budget.visit_limit(),
        consumed,
        None,
    )
}

/// Reserves exactly `count` items and returns a leased scratch vector for any
/// read-storage owner, including the direct bounded context.
pub(super) fn with_capacity_on<T, S: ReadStorage + ?Sized>(
    sink: &mut S,
    site: Site,
    count: usize,
) -> Result<ScratchVec<T>, ValidationFailure> {
    let bytes = allocation_size::<T>(count)?;
    sink.reserve(bytes as u128, site).map_err(|_| sink.denial())?;
    let lease = sink.take(bytes as u64).ok_or_else(|| sink.denial())?;
    let mut items = Vec::new();
    if items.try_reserve_exact(count).is_err() {
        return Err(allocation_failed(bytes));
    }
    Ok(ScratchVec::leased(items, lease))
}

/// Makes exactly `count` charged copies of `item` using a direct read sink.
pub(super) fn filled_on<T: Clone, S: ReadStorage + ?Sized>(
    sink: &mut S,
    site: Site,
    count: usize,
    item: T,
) -> Result<ScratchVec<T>, ValidationFailure> {
    let mut items = with_capacity_on(sink, site, count)?;
    items.resize(count, item);
    Ok(items)
}

/// Keeps a leased vector's allocation with a read-storage owner.
pub(super) fn keep_on<T, S: ReadStorage + ?Sized>(sink: &mut S, items: ScratchVec<T>) -> Vec<T> {
    let (items, lease) = items.into_parts();
    if let Some(lease) = lease {
        sink.retain(lease);
    }
    items
}

/// Creates an Arc block through a direct read sink after its storage is held.
pub(super) fn new_arc_on<T, S: ReadStorage + ?Sized>(
    sink: &mut S,
    site: Site,
    value: T,
) -> Result<Arc<T>, ValidationFailure> {
    let bytes = arc_block_bytes::<T>();
    sink.reserve(bytes as u128, site)
        .map_err(|_| sink.denial())?;
    Ok(Arc::new(value))
}

/// Makes room for more items in a directly charged scratch vector.
pub(super) fn reserve_on<T, S: ReadStorage + ?Sized>(
    sink: &mut S,
    site: Site,
    list: &mut ScratchVec<T>,
    additional: usize,
) -> Result<(), ValidationFailure> {
    let (items, lease) = list.parts_mut();
    let needed = items.len().saturating_add(additional);
    let capacity = items.capacity();
    if needed <= capacity {
        return Ok(());
    }
    let target = needed.max(capacity.saturating_mul(2)).max(MINIMUM_CAPACITY);
    let bytes = allocation_size::<T>(target)?;
    sink.reserve(bytes as u128, site).map_err(|_| sink.denial())?;
    let grown = sink.take(bytes as u64).ok_or_else(|| sink.denial())?;
    if items.try_reserve_exact(target - items.len()).is_err() {
        return Err(allocation_failed(bytes));
    }
    *lease = Some(grown);
    Ok(())
}

/// Pushes one item after direct bounded storage admits any required growth.
pub(super) fn push_on<T, S: ReadStorage + ?Sized>(
    sink: &mut S,
    site: Site,
    list: &mut ScratchVec<T>,
    item: T,
) -> Result<(), ValidationFailure> {
    reserve_on(sink, site, list, 1)?;
    list.push(item);
    Ok(())
}

/// Reserves a bare term refusal's complete payload before building its
/// pointer, boxed record or single location.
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
    match sink.reserve(bytes, site.form("diagnostic")) {
        Ok(()) => ValidationFailure::refused(code, at.build()),
        Err(_) => sink.denial(),
    }
}

/// The visit limit's `incomplete` at the value `at`.
pub(super) fn visit_denial(budget: &NativeJoinBudget, at: JsonPointer) -> ValidationFailure {
    match native_denial(budget) {
        ValidationFailure::Incomplete(mut incomplete) => {
            incomplete.path = Some(at);
            ValidationFailure::Incomplete(incomplete)
        }
        other => other,
    }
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

/// Reserves the direct storage request for `count` items of `T`.
pub(super) fn charge_items_on<T, S: ReadStorage + ?Sized>(
    sink: &mut S,
    site: Site,
    count: usize,
) -> Result<(), ValidationFailure> {
    let bytes = allocation_size::<T>(count)?;
    sink.reserve(bytes as u128, site).map_err(|_| sink.denial())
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


/// The caller's budget, shared by the parts of one bounded walk: the walker's
/// own stacks and the code that walks (a cursor's steps), each charged before
/// it grows.
pub(super) struct WalkBudget<'b, B: ReadStorage + ?Sized> {
    budget: RefCell<&'b mut B>,
}

impl<'b, B: ReadStorage + ?Sized> WalkBudget<'b, B> {
    pub(super) fn new(budget: &'b mut B) -> Self {
        Self {
            budget: RefCell::new(budget),
        }
    }

    /// The budget, for the stage's own charges between walks.
    pub(super) fn budget(&self) -> RefMut<'_, &'b mut B> {
        self.budget.borrow_mut()
    }

    /// Charges `bytes` at `site`.
    pub(super) fn charge(&self, site: Site, bytes: u128) -> Result<(), ValidationFailure> {
        let mut budget = self.budget.borrow_mut();
        budget.reserve(bytes, site).map_err(|_| budget.denial())
    }

    /// A reservation for a walk of the check at `check`; the walker's own
    /// growths are charged with the form `"walk"`.
    pub(super) fn reservation(&self, check: Site) -> WalkReservation<'_> {
        WalkReservation {
            cx: self,
            check,
            scratch_bytes: 0,
        }
    }
}

/// What a bounded walk charges: the read's budget through a [`WalkBudget`], or any
/// [`ReadStorage`] sink through a [`SinkCell`].
pub(super) trait ChargeAt {
    /// Charges `bytes` at `site`.
    fn charge(&self, site: Site, bytes: u128) -> Result<(), ValidationFailure>;

    fn release(&self, bytes: u64);

    /// The stop that ends the read after a refused charge.
    fn denial(&self) -> ValidationFailure;
}

impl<B: ReadStorage + ?Sized> ChargeAt for WalkBudget<'_, B> {
    fn charge(&self, site: Site, bytes: u128) -> Result<(), ValidationFailure> {
        WalkBudget::charge(self, site, bytes)
    }

    fn release(&self, bytes: u64) {
        self.budget.borrow_mut().release(bytes);
    }

    fn denial(&self) -> ValidationFailure {
        self.budget.borrow().denial()
    }
}

/// A [`ReadStorage`] sink shared by the parts of one bounded walk.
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
            cx: self,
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

    fn denial(&self) -> ValidationFailure {
        self.sink.borrow().denial()
    }
}

/// A reservation for the walker: its growths charge the budget at the calling
/// check's stage and index with the form `"walk"`.
pub(super) struct WalkReservation<'m> {
    pub(super) cx: &'m dyn ChargeAt,
    /// The calling check's site: its form names the check's own temporaries.
    pub(super) check: Site,
    scratch_bytes: u64,
}

impl filament_walk::Reservation for WalkReservation<'_> {
    fn reserve(&mut self, bytes: usize) -> Result<(), filament_walk::Denied> {
        self.cx
            .charge(self.check.form("walk"), bytes as u128)
            .map_err(|_| filament_walk::Denied)?;
        self.scratch_bytes = self.scratch_bytes.saturating_add(bytes as u64);
        Ok(())
    }
}

impl Drop for WalkReservation<'_> {
    fn drop(&mut self) {
        self.cx.release(self.scratch_bytes);
    }
}

/// The scratch of one bounded walk over one body: its cursor's steps and its
/// walker's stack. Each charge admitted through it is counted, and every
/// counted byte is released when it drops, on success, refusal or stop alike,
/// so a walk run once per node holds one walk's scratch at a time and leaves
/// none of it in the read's storage.
pub(in crate::checked_package) struct WalkScratch<'r> {
    release: &'r dyn Fn(u64),
    bytes: std::cell::Cell<u64>,
}

impl<'r> WalkScratch<'r> {
    /// Scratch whose bytes `release` returns to the read's storage.
    pub(in crate::checked_package) fn new(release: &'r dyn Fn(u64)) -> Self {
        Self {
            release,
            bytes: std::cell::Cell::new(0),
        }
    }

    /// Runs the charge `admit` of `bytes` and counts them when it admits.
    pub(in crate::checked_package) fn charged<E>(
        &self,
        bytes: usize,
        admit: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        admit()?;
        self.bytes
            .set(self.bytes.get().saturating_add(bytes as u64));
        Ok(())
    }
}

impl Drop for WalkScratch<'_> {
    fn drop(&mut self) {
        (self.release)(self.bytes.take());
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
    reservation.cx.release(scratch);
    result.map_err(|error| match error {
        filament_walk::Refusal::Denied { .. } => reservation.cx.denial(),
        filament_walk::Refusal::Allocation { requested } => allocation_failed(requested),
    })
}

/// Runs a test-only term oracle with an unlimited reservation.
#[cfg(test)]
pub(super) fn with_unmetered_walk<R>(walk: impl FnOnce(&mut WalkReservation<'_>) -> R) -> R {
    let bounds = crate::checked_package::v2::test_unbounded_bounds();
    let storage = filament_exact::StorageBudget::new(
        filament_exact::StorageClass::Workspace,
        u64::MAX,
    );
    let mut budget = super::ReadContext::bounded(&bounds, &storage);
    let cx = WalkBudget::new(&mut budget);
    let site = Site::new(PackageReadStage::Graph, 0, "walk");
    let mut reservation = cx.reservation(site);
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
    fn a_bare_term_diagnostic_reserves_its_bytes_or_stops() {
        let steps = [
            Step::Key("semantic_graph"),
            Step::Key("nodes"),
            Step::Index(0),
            Step::Key("body"),
        ];
        let at = Trail::Base(&steps);
        for code in [Code::InvalidSemanticGraph, Code::MalformedWire] {
            let run = |bound: u64| {
                let bounds = crate::checked_package::v2::test_unbounded_bounds();
                let storage = filament_exact::StorageBudget::new(
                    filament_exact::StorageClass::Workspace,
                    bound,
                );
                let mut cx = super::super::ReadContext::bounded(&bounds, &storage);
                let result = refuse_at(
                    &mut cx,
                    Site::new(PackageReadStage::Graph, 0, "scalar_type"),
                    code,
                    &at,
                );
                let held = storage.live();
                (result, held, cx.read_stop(), storage)
            };
            let (result, required, _, ample) = run(u64::MAX);
            assert!(
                matches!(result, ValidationFailure::Refused(ref refusal) if refusal.code == code)
            );
            assert!(required > 0);
            assert_eq!(ample.live(), required);
            drop(ample);
            for bound in [0, required - 1] {
                let (result, held, stop, short) = run(bound);
                assert_eq!(held, 0);
                assert_eq!(short.live(), 0);
                assert!(matches!(
                    stop,
                    Some(filament_exact::Stop::Physical(
                        filament_exact::PhysicalStop::WorkspaceLimit { .. }
                    ))
                ));
                assert!(!matches!(result, ValidationFailure::Refused(_)));
            }
        }
    }
}

#[cfg(test)]
mod scratch_lease_tests {
    use super::*;
    use filament_exact::{PhysicalStop, Stop};
    use ix_trace_rs::trace;

    fn site() -> Site {
        Site::new(PackageReadStage::Graph, 3, "per_node")
    }

    /// The per-node temporaries of `nodes` nodes, each a list grown item by
    /// item and a filled table, dropped before the next node.
    fn per_node_temporaries<S: ReadStorage + ?Sized>(
        budget: &mut S,
        nodes: usize,
    ) -> Result<(), ValidationFailure> {
        for node in 0..nodes {
            let mut list = with_capacity_on::<u64, _>(budget, site(), 1)?;
            for item in 0..100 {
                push_on(budget, site(), &mut list, item + node as u64)?;
            }
            let table = filled_on(budget, site(), 50, 0_u64)?;
            drop((list, table));
        }
        Ok(())
    }

    /// The least storage bound under which `nodes` nodes' temporaries pass.
    fn least_bound(nodes: usize) -> u64 {
        let passes = |bound: u64| {
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let storage = filament_exact::StorageBudget::new(
                filament_exact::StorageClass::Workspace,
                bound,
            );
            per_node_temporaries(&mut super::super::ReadContext::bounded(&bounds, &storage), nodes)
                .is_ok()
        };
        let (mut low, mut high) = (0_u64, 1 << 24);
        assert!(passes(high));
        while low < high {
            let middle = low + (high - low) / 2;
            if passes(middle) {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
    }

    /// Each node's temporaries release their storage when they drop, so many
    /// nodes need only the bound one node needs: the peak, not the sum.
    #[trace("TC-472", "FR-038-AC-496", "FR-038-AC-679")]
    #[test]
    fn per_node_temporaries_need_the_peak_not_the_sum() {
        let one = least_bound(1);
        assert!(one > 0);
        assert_eq!(least_bound(64), one);

        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            one,
        );
        per_node_temporaries(
            &mut super::super::ReadContext::bounded(&bounds, &storage),
            64,
        )
        .expect("the peak bound admits every node");
        assert_eq!(storage.live(), 0, "every temporary released its lease");

        let short_storage = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            one - 1,
        );
        let failure = per_node_temporaries(
            &mut super::super::ReadContext::bounded(&bounds, &short_storage),
            64,
        )
        .expect_err("one byte short stops");
        assert!(matches!(
            failure,
            ValidationFailure::Stopped(Stop::Physical(PhysicalStop::WorkspaceLimit { .. }))
        ));
        assert_eq!(short_storage.live(), 0);
    }

    /// A list grown by doubling holds only its current block: each larger
    /// block's lease replaces the previous one.
    #[trace("TC-472", "FR-038-AC-496", "FR-038-AC-679")]
    #[test]
    fn a_grown_list_holds_only_its_current_block() {
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            u64::MAX,
        );
        let mut cx = super::super::ReadContext::bounded(&bounds, &storage);
        let mut list = with_capacity_on::<u64, _>(&mut cx, site(), 0).unwrap();
        for item in 0..1000 {
            push_on(&mut cx, site(), &mut list, item).unwrap();
            let block = allocation_size::<u64>(list.capacity()).unwrap() as u64;
            assert_eq!(storage.live(), block);
        }
        drop(list);
        assert_eq!(storage.live(), 0);
    }

    /// A kept list's lease joins the read's retained storage: it stays live
    /// after the list moves into a retained structure, and is released with
    /// the owner of that storage.
    #[trace("TC-472", "FR-038-AC-496", "FR-038-AC-679")]
    #[test]
    fn a_kept_list_stays_live_with_the_read_retained_storage() {
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            u64::MAX,
        );
        let mut cx = super::super::ReadContext::bounded(&bounds, &storage);
        let mut retained = Vec::new();
        for node in 0..64 {
            let mut list = with_capacity_on::<u64, _>(&mut cx, site(), 2).unwrap();
            push_on(&mut cx, site(), &mut list, node).unwrap();
            let scratch = filled_on(&mut cx, site(), 10, 0_u64).unwrap();
            drop(scratch);
            retained.push(keep_on(&mut cx, list));
        }
        let held = retained
            .iter()
            .map(|list| allocation_size::<u64>(list.capacity()).unwrap() as u64)
            .sum::<u64>();
        assert_eq!(storage.live(), held);
        drop(cx);
        assert_eq!(storage.live(), 0);
        drop(retained);
    }

    /// Checking the identities of many nodes, each with a nested operand
    /// identity, needs only one identity's worklist.
    #[trace("TC-472", "FR-038-AC-496")]
    #[test]
    fn node_identity_worklists_need_the_peak_not_the_sum() {
        use crate::checked_package::shared::CheckedNodePathSegment as Segment;
        let leaf = CheckedNodeId {
            package: "test/p".into(),
            path: vec![Segment::Name("leaf".into())],
            ordinal: 0,
        };
        let operand = || Segment::Node(Arc::new(leaf.clone()));
        let id = CheckedNodeId {
            package: "test/p".into(),
            path: vec![Segment::Name("map".into()), operand(), operand(), operand()],
            ordinal: 0,
        };
        let check = |bound: u64, nodes: usize| {
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let storage = filament_exact::StorageBudget::new(
                filament_exact::StorageClass::Workspace,
                bound,
            );
            let mut cx = super::super::ReadContext::bounded(&bounds, &storage);
            let passed = (0..nodes).all(|_| {
                super::super::node_id_is_valid(&id, &mut cx, site()).is_ok_and(|valid| valid)
            });
            (passed, storage.live())
        };
        let mut one = 0;
        while !check(one, 1).0 {
            one += 1;
        }
        assert!(one > 0, "the operand worklist reserves storage");
        assert_eq!(check(one, 256), (true, 0));
        assert!(!check(one - 1, 256).0);
    }
}
