// SPDX-License-Identifier: AGPL-3.0-or-later
//! Charged heap requests of the graph stage: the read site a request is
//! charged at, exact-capacity containers, sorted lookup tables, and the
//! reservations the walker and the exact-number library ask through.
//!
//! Implements: FR-038 "Budget-charged strict read" (stage `Graph`), FR-358.
//!
//! Every request reserves live storage from the read's context, at
//! `PackageRead(Graph, index)`, before it is made.

use super::checked_json::CheckedJson;
use super::native_join_budget::{NativeJoinLocus, NativeJoinLocusSource, PackageReadStage};
use super::read_charge::{self, Denied, ReadStorage, Site};
use super::stage_storage::ScratchVec;
use super::term_view::{NodeIdRead, TermNode};
use super::ReadContext;
use crate::checked_package::common::{node_pointer, ValidationFailure};
use crate::checked_package::shared::CheckedNodeId;
use crate::checked_package::shared::CheckedOperandEntry;
use filament_exact::{Bounds, PhysicalStop, Stop, StorageBudget};
use ix_trace_rs::implements;
use std::cmp::Ordering;

/// The value of the package being validated when a request is made.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SiteValue {
    /// Not attributable to one package value: a denied request carries no
    /// pointer.
    Package,
    /// The graph node at this position.
    Node(usize),
    /// One row of a sidecar member of the package.
    Row(&'static str, usize),
}

/// Where the graph stage's next request is charged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ReadSite {
    pub(super) index: usize,
    pub(super) form: &'static str,
    pub(super) value: SiteValue,
}

impl ReadSite {
    fn locus(self, form: &'static str) -> NativeJoinLocus {
        NativeJoinLocus {
            source: NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, self.index),
            form,
        }
    }
}

/// The node bodies of the graph being validated as handles into the retained
/// document, and the operand row of each node.
#[derive(Clone, Copy, Debug)]
pub(super) struct BodyTable<'b> {
    handles: &'b [CheckedJson],
    rows: &'b [Vec<CheckedOperandEntry>],
}

/// A read context as the sink the node views charge their heap requests to.
struct ContextSink<'a, 'b> {
    cx: &'a mut ReadContext<'b>,
    failure: Option<ValidationFailure>,
}

impl ReadStorage for ContextSink<'_, '_> {
    fn known_name(&self, text: &str) -> Option<std::sync::Arc<str>> {
        ReadStorage::known_name(&*self.cx, text)
    }

    fn reserve(&mut self, bytes: u128, _site: Site) -> Result<(), Denied> {
        self.cx.reserve_as(bytes, None).map_err(|failure| {
            self.failure = Some(failure);
            Denied
        })
    }

    fn release(&mut self, bytes: u64) {
        self.cx.release(bytes);
    }

    #[implements("FR-038-AC-504")]
    fn charge_work(
        &mut self,
        work: u64,
        site: Site,
        at: &mut dyn FnMut() -> crate::checked_package::shared::JsonPointer,
    ) -> Result<(), ValidationFailure> {
        self.cx.charge_work(work, site, at)
    }

    fn denial(&self) -> ValidationFailure {
        ReadStorage::denial(&*self.cx)
    }
}

impl<'b> ReadContext<'b> {
    /// Gives the read context the node bodies, so a check reads graph node
    /// `position` through [`Self::body`].
    pub(super) fn attach_bodies(
        &mut self,
        handles: &'b [CheckedJson],
        rows: &'b [Vec<CheckedOperandEntry>],
    ) {
        self.bodies = Some(BodyTable { handles, rows });
    }

    /// The body of graph node `position` in the retained document, with the
    /// node's operand row. Reading it allocates nothing.
    pub(super) fn body(
        &self,
        position: usize,
    ) -> Option<(TermNode<'b>, &'b [CheckedOperandEntry])> {
        let table = self.bodies?;
        let handle = table.handles.get(position)?;
        let row = table.rows.get(position).map_or(&[][..], Vec::as_slice);
        Some((TermNode::of(handle), row))
    }

    /// Decodes a node body from its retained document, charging every owned
    /// term allocation through the active package budget when present.
    pub(super) fn decode_body(
        &mut self,
        position: usize,
    ) -> Result<
        Result<super::CheckedTerm, super::typed_terms::TermConversionCause>,
        ValidationFailure,
    > {
        let table = self.bodies.ok_or_else(|| {
            ValidationFailure::refused(
                super::CheckedPackageRefusalCode::InvalidSemanticGraph,
                node_pointer(position).key("body"),
            )
        })?;
        let handle = table.handles.get(position).ok_or_else(|| {
            ValidationFailure::refused(
                super::CheckedPackageRefusalCode::InvalidSemanticGraph,
                node_pointer(position).key("body"),
            )
        })?;
        let row = table.rows.get(position).map_or(&[][..], Vec::as_slice);
        let node = TermNode::of(handle);
        let (budget, site) = self.budget_and_site();
        node.decode_in(handle.document(), budget, site, row)
    }

    /// The node ID `term` spells, its operand slots read through `row`; the
    /// package, path and names are charged at the site now charged before
    /// each is allocated.
    pub(super) fn read_id(
        &mut self,
        term: TermNode<'_>,
        row: &[CheckedOperandEntry],
    ) -> Result<NodeIdRead, ValidationFailure> {
        let site = Site::new(PackageReadStage::Graph, 0, "node_id");
        let mut sink = ContextSink {
            cx: self,
            failure: None,
        };
        match term.node_id_in(&mut sink, site, row) {
            Ok(read) => Ok(read),
            Err(Denied) => Err(sink.failure.take().expect("a denial records its failure")),
        }
    }
}

/// Node body handles attached to a package walk. V2's strict read retains
/// each body in its shared document; V1 and test-only callers construct their
/// handles outside that read.
pub(super) struct OwnedBodies {
    handles: Vec<CheckedJson>,
    rows: Vec<Vec<CheckedOperandEntry>>,
}

impl OwnedBodies {
    /// The bodies of `nodes`; `None` when a body has no canonical encoding.
    pub(super) fn of<'a>(
        nodes: impl IntoIterator<Item = &'a super::RawSemanticNodeV2>,
    ) -> Option<Self> {
        let handles: Vec<CheckedJson> = nodes.into_iter().map(|node| node.body.clone()).collect();
        let rows = vec![Vec::new(); handles.len()];
        Some(Self { handles, rows })
    }

    /// Bodies written as `values`, node `n` having operand row `rows[n]`.
    #[cfg(test)]
    pub(super) fn of_values(
        values: &[serde_json::Value],
        rows: Vec<Vec<CheckedOperandEntry>>,
    ) -> Self {
        let handles = values
            .iter()
            .map(|value| CheckedJson::from_serializable(value).expect("a canonical body"))
            .collect();
        Self { handles, rows }
    }

    pub(super) fn attach<'b>(&'b self, cx: &mut ReadContext<'b>) {
        cx.attach_bodies(&self.handles, &self.rows);
    }
}

impl<'b> ReadContext<'b> {
    /// Charges the requests that follow to graph node `position`, whose wire
    /// `node_tag` is `form`.
    pub(super) fn at_node(&mut self, position: usize, form: &'static str) {
        self.site = Some(ReadSite {
            index: position,
            form,
            value: SiteValue::Node(position),
        });
    }

    /// Charges the requests that follow to row `row` of the sidecar `member`.
    pub(super) fn at_row(&mut self, member: &'static str, row: usize) {
        self.site = Some(ReadSite {
            index: row,
            form: member,
            value: SiteValue::Row(member, row),
        });
    }

    /// The structural ranks of every key of `lists` under the original
    /// execution owner. None when an operand is not itself a listed key.
    #[implements("FR-038-AC-673")]
    pub(super) fn structural_ranks<'k>(
        &mut self,
        lists: &[&'k [std::sync::Arc<CheckedNodeId>]],
    ) -> Result<Option<filament_exact::NodeRankTable<'k, CheckedNodeId>>, ValidationFailure> {
        let ranks = super::node_index::structural_ranks(
            lists,
            &self.execution.bounds,
            &self.execution.storage,
        );
        let (budget, site) = self.budget_and_site();
        budget.set_active_locus(Some(site.locus()));
        if let Err(ValidationFailure::Stopped(stop)) = &ranks {
            budget.record_stop(stop);
        }
        ranks
    }

    /// The rank in `ranks` of the identity equal to `id`, ranking the nodes of
    /// `id` outside the table as a probe under the same execution owner.
    /// None when no identity equals id.
    #[implements("FR-038-AC-673")]
    pub(super) fn probe_rank(
        &mut self,
        ranks: &filament_exact::NodeRankTable<'_, CheckedNodeId>,
        id: &CheckedNodeId,
    ) -> Result<Option<usize>, ValidationFailure> {
        let probe = ranks.rank_probe_bounded(id, &self.execution.bounds, &self.execution.storage);
        let (budget, site) = self.budget_and_site();
        budget.set_active_locus(Some(site.locus()));
        probe.map_err(|stop| {
            budget.record_stop(&stop);
            ValidationFailure::Stopped(stop)
        })
    }

    /// The read's context and the site now reserved, for a library that
    /// reserves on a context directly.
    pub(super) fn budget_and_site(
        &mut self,
    ) -> (&mut super::NativeJoinBudget, super::read_charge::Site) {
        let (index, form) = self
            .site
            .map_or((0, "graph_ranks"), |site| (site.index, site.form));
        (
            self.source.budget_mut(),
            super::read_charge::Site::new(PackageReadStage::Graph, index, form),
        )
    }

    /// The site now charged.
    pub(super) fn site(&self) -> Option<ReadSite> {
        self.site
    }

    /// Restores a site returned by [`Self::site`].
    pub(super) fn restore_site(&mut self, site: Option<ReadSite>) {
        self.site = site;
    }

    /// Admits `bytes` of heap at the current site before it is requested, with
    /// the site's own form or `form` when the request belongs to a library the
    /// check calls.
    pub(super) fn reserve_as(
        &mut self,
        bytes: u128,
        form: Option<&'static str>,
    ) -> Result<(), ValidationFailure> {
        let site = self.site.unwrap_or(ReadSite {
            index: 0,
            form: "graph",
            value: SiteValue::Package,
        });
        let budget = self.source.budget_mut();
        let previous = budget.active_locus();
        budget.set_active_locus(Some(site.locus(form.unwrap_or(site.form))));
        let admitted = budget.reserve_read(bytes);
        budget.set_active_locus(previous);
        if admitted {
            Ok(())
        } else {
            Err(super::budgeted_read::denial(budget))
        }
    }

    /// Admits `bytes` of heap before the check requests it.
    pub(super) fn reserve(&mut self, bytes: usize) -> Result<(), ValidationFailure> {
        if bytes == 0 {
            return Ok(());
        }
        self.reserve_as(bytes as u128, None)
    }

    /// Admits `count` items of `T` before the check requests a block for them.
    pub(super) fn reserve_items<T>(&mut self, count: usize) -> Result<(), ValidationFailure> {
        let bytes = (count as u128).saturating_mul(std::mem::size_of::<T>() as u128);
        if bytes == 0 {
            return Ok(());
        }
        self.reserve_as(bytes, None)
    }

    /// An empty vector with room for exactly `capacity` items, charged first.
    /// The vector owns the lease of its block and returns it when dropped.
    pub(super) fn vec<T>(&mut self, capacity: usize) -> Result<ScratchVec<T>, ValidationFailure> {
        let bytes = read_charge::allocation_size::<T>(capacity)?;
        self.reserve_items::<T>(capacity)?;
        let lease = self.budget_mut().take_read_allocation(bytes as u64);
        let mut items = Vec::new();
        if items.try_reserve_exact(capacity).is_err() {
            return Err(read_charge::allocation_failed(bytes));
        }
        Ok(ScratchVec::leased(items, lease))
    }

    /// Moves `items` into a structure the read retains: its lease joins the
    /// read's retained storage.
    pub(super) fn retained<T>(&mut self, items: ScratchVec<T>) -> Vec<T> {
        let (items, lease) = items.into_parts();
        if let Some(lease) = lease {
            self.budget_mut().keep_read_allocation(lease);
        }
        items
    }

    /// Appends `item`, growing a full vector to double its capacity (at
    /// least four) after charging that whole new block.
    pub(super) fn push<T>(
        &mut self,
        items: &mut ScratchVec<T>,
        item: T,
    ) -> Result<(), ValidationFailure> {
        self.room(items, 1)?;
        items.push(item);
        Ok(())
    }

    /// Makes room in `items` for `additional` more, growing to the larger of
    /// the needed length and double the capacity (at least four), charging
    /// the whole new block before it is requested. The new block's lease
    /// replaces the old one, which is released.
    pub(super) fn room<T>(
        &mut self,
        items: &mut ScratchVec<T>,
        additional: usize,
    ) -> Result<(), ValidationFailure> {
        let (vector, lease) = items.parts_mut();
        self.room_leased(vector, lease, additional)
    }

    /// [`Self::room`] for a vector whose block lease `lease` is held beside it.
    pub(super) fn room_leased<T>(
        &mut self,
        items: &mut Vec<T>,
        lease: &mut Option<filament_exact::StorageLease>,
        additional: usize,
    ) -> Result<(), ValidationFailure> {
        let needed = items.len().saturating_add(additional);
        if needed <= items.capacity() {
            return Ok(());
        }
        let target = needed.max(items.capacity().saturating_mul(2)).max(4);
        let new_bytes = read_charge::allocation_size::<T>(target)?;
        self.reserve_items::<T>(target)?;
        let grown = self.budget_mut().take_read_allocation(new_bytes as u64);
        if items.try_reserve_exact(target - items.len()).is_err() {
            return Err(read_charge::allocation_failed(new_bytes));
        }
        *lease = Some(grown);
        Ok(())
    }

    /// Puts `item` into the sorted `items`, growing a full vector under the
    /// read context; `false` when an equal item was already there.
    pub(super) fn insert_sorted<T: Ord>(
        &mut self,
        items: &mut ScratchVec<T>,
        item: T,
    ) -> Result<bool, ValidationFailure> {
        match items.binary_search(&item) {
            Ok(_) => Ok(false),
            Err(at) => {
                self.room(items, 1)?;
                items.insert(at, item);
                Ok(true)
            }
        }
    }

    /// Native order under the strict reader's validation-visit work rules.
    /// Comparison scratch retains the original allocator reservation owner.
    #[implements("FR-038-AC-508", "FR-358-AC-12", "FR-358-AC-13")]
    pub(super) fn compare_ids(
        &mut self,
        left: &CheckedNodeId,
        right: &CheckedNodeId,
    ) -> Result<Ordering, ValidationFailure> {
        use crate::checked_package::shared::NodeComparisonEvent;
        left.cmp_bounded(right, &mut |event| match event {
            NodeComparisonEvent::Reserve(bytes) => self.reserve(bytes),
            NodeComparisonEvent::Step => self
                .budget_mut()
                .bounds()
                .poll()
                .map_err(ValidationFailure::Stopped),
        })
    }

    /// Where `id` belongs in `items`, sorted by `CheckedNodeId::cmp`: `Ok`
    /// the place of an equal entry, `Err` the insertion slot. Each
    /// comparison reserves a nested key's frame list before growing it.
    pub(super) fn search_ids(
        &mut self,
        items: &[CheckedNodeId],
        id: &CheckedNodeId,
    ) -> Result<Result<usize, usize>, ValidationFailure> {
        let (mut low, mut high) = (0, items.len());
        while low < high {
            let middle = low + (high - low) / 2;
            match self.compare_ids(&items[middle], id)? {
                Ordering::Less => low = middle + 1,
                Ordering::Greater => high = middle,
                Ordering::Equal => return Ok(Ok(middle)),
            }
        }
        Ok(Err(low))
    }

    /// Inserts a copy of `id` into the sorted `items` unless one is there;
    /// the copy and the room for it are charged before they are made.
    pub(super) fn insert_id(
        &mut self,
        items: &mut ScratchVec<CheckedNodeId>,
        id: &CheckedNodeId,
    ) -> Result<bool, ValidationFailure> {
        let Err(at) = self.search_ids(items, id)? else {
            return Ok(false);
        };
        self.room(items, 1)?;
        let copy = self.clone_id(id)?;
        items.insert(at, copy);
        Ok(true)
    }

    /// Inserts an `id` the caller already owns (and charged) into the sorted
    /// `items` unless one is there; the room for it is charged first.
    pub(super) fn insert_owned_id(
        &mut self,
        items: &mut ScratchVec<CheckedNodeId>,
        id: CheckedNodeId,
    ) -> Result<bool, ValidationFailure> {
        let Err(at) = self.search_ids(items, &id)? else {
            return Ok(false);
        };
        self.room(items, 1)?;
        items.insert(at, id);
        Ok(true)
    }

    /// A copy of `id` (its path list and the name and package text it holds;
    /// nested nodes are shared), charged first.
    pub(super) fn clone_id(
        &mut self,
        id: &CheckedNodeId,
    ) -> Result<CheckedNodeId, ValidationFailure> {
        self.charge_id_memory(id)?;
        Ok(id.clone())
    }

    /// Charges the memory a copy of `id` requests: its path.
    pub(super) fn charge_id_memory(&mut self, id: &CheckedNodeId) -> Result<(), ValidationFailure> {
        use crate::checked_package::shared::CheckedNodePathSegment as Segment;
        self.reserve(id.path.len().saturating_mul(std::mem::size_of::<Segment>()))
    }

    /// A vector of `count` copies of `value`, charged first.
    pub(super) fn filled<T: Clone>(
        &mut self,
        count: usize,
        value: T,
    ) -> Result<ScratchVec<T>, ValidationFailure> {
        let mut items = self.vec(count)?;
        items.resize(count, value);
        Ok(items)
    }

    /// A vector of `count` values made by `value`, charged first.
    pub(super) fn filled_with<T>(
        &mut self,
        count: usize,
        value: impl FnMut() -> T,
    ) -> Result<ScratchVec<T>, ValidationFailure> {
        let mut items = self.vec(count)?;
        items.resize_with(count, value);
        Ok(items)
    }

    /// A string with room for exactly `capacity` bytes, charged first.
    pub(super) fn string(&mut self, capacity: usize) -> Result<String, ValidationFailure> {
        self.reserve(capacity)?;
        Ok(String::with_capacity(capacity))
    }

    /// An owned copy of `text` at its exact length, charged first.
    #[allow(dead_code)] // part of the charging toolkit the other read groups fold in
    pub(super) fn boxed_str(&mut self, text: &str) -> Result<Box<str>, ValidationFailure> {
        self.reserve(text.len())?;
        Ok(Box::from(text))
    }

    /// `arguments` rendered into a block of exactly its length, charged
    /// first. The length is counted by rendering into nothing.
    pub(super) fn formatted(
        &mut self,
        arguments: std::fmt::Arguments<'_>,
    ) -> Result<Box<str>, ValidationFailure> {
        use std::fmt::Write;
        struct Count(usize);
        impl Write for Count {
            fn write_str(&mut self, text: &str) -> std::fmt::Result {
                self.0 = self.0.saturating_add(text.len());
                Ok(())
            }
        }
        let mut count = Count(0);
        let _ = count.write_fmt(arguments);
        let mut text = self.string(count.0)?;
        let _ = text.write_fmt(arguments);
        Ok(text.into_boxed_str())
    }

    /// A copy of `items` at its exact length, charged first.
    #[allow(dead_code)] // part of the charging toolkit the other read groups fold in
    pub(super) fn copy_slice<T: Clone>(
        &mut self,
        items: &[T],
    ) -> Result<ScratchVec<T>, ValidationFailure> {
        let mut copy = self.vec(items.len())?;
        copy.extend_from_slice(items);
        Ok(copy)
    }

    /// The reservation a term walk asks before each growth of its lists.
    pub(super) fn walk_reservation<'m>(&'m mut self) -> ContextReservation<'m, 'b> {
        ContextReservation::new(self.reborrow_for_reservation(), Some("walk"))
    }

    /// Runs `walker` over `root` on a walk whose list growths are charged to
    /// the read context, form `"walk"`.
    pub(super) fn walk<W: filament_walk::Walk + ?Sized>(
        &mut self,
        walker: &mut W,
        root: W::Node,
    ) -> Result<std::ops::ControlFlow<W::Stop>, ValidationFailure> {
        let mut reservation = self.walk_reservation();
        match filament_walk::walk_reserved(walker, root, &mut reservation) {
            Ok(flow) => Ok(flow),
            Err(filament_walk::Refusal::Allocation { requested }) => {
                Err(read_charge::allocation_failed(requested))
            }
            Err(filament_walk::Refusal::Denied { requested }) => {
                let denied = reservation.into_denial();
                Err(denied.unwrap_or_else(|| {
                    ValidationFailure::Stopped(filament_exact::Stop::Physical(
                        filament_exact::PhysicalStop::Capacity {
                            requested: filament_exact::Needed::from_size(requested as u128),
                        },
                    ))
                }))
            }
        }
    }

    /// Parse an exact canonical integer under the original execution bounds.
    pub(super) fn exact_integer(
        &mut self,
        text: &str,
    ) -> Result<Option<filament_exact::Integer>, ValidationFailure> {
        match filament_exact::Integer::parse_canonical(
            text,
            &self.execution.bounds,
            &self.execution.storage,
        ) {
            Ok(value) => Ok(Some(value)),
            Err(filament_exact::Stop::Semantic(filament_exact::SemanticStop::IntegerSpelling)) => {
                Ok(None)
            }
            Err(stop) => Err(ValidationFailure::Stopped(stop)),
        }
    }

    /// Canonical reduced rational with a positive denominator.
    pub(super) fn canonical_rational(
        &mut self,
        text: &str,
    ) -> Result<Option<(filament_exact::Integer, filament_exact::Integer)>, ValidationFailure> {
        let Some((numerator, denominator)) = text.split_once('/') else {
            return Ok(self
                .exact_integer(text)?
                .map(|numerator| (numerator, filament_exact::Integer::one())));
        };
        let (Some(numerator), Some(denominator)) = (
            self.exact_integer(numerator)?,
            self.exact_integer(denominator)?,
        ) else {
            return Ok(None);
        };
        if denominator <= filament_exact::Integer::one() {
            return Ok(None);
        }
        let reduced = self.exact_rational(&numerator, &denominator)?;
        Ok(
            (reduced.numerator() == &numerator && reduced.denominator() == &denominator)
                .then_some((numerator, denominator)),
        )
    }

    pub(super) fn exact_rational(
        &self,
        numerator: &filament_exact::Integer,
        denominator: &filament_exact::Integer,
    ) -> Result<filament_exact::Rational, ValidationFailure> {
        filament_exact::Rational::from_parts(
            numerator,
            denominator,
            &self.execution.bounds,
            &self.execution.storage,
        )
        .map_err(ValidationFailure::Stopped)
    }

    fn integer_arithmetic(
        &self,
        operation: filament_exact::IntegerArithmetic<'_>,
    ) -> Result<filament_exact::Integer, ValidationFailure> {
        match filament_exact::evaluate_integer_arithmetic(
            operation,
            None,
            &self.execution.bounds,
            &self.execution.storage,
        ) {
            filament_exact::Outcome::Completed(value) => Ok(value),
            filament_exact::Outcome::Stopped(stop) => Err(ValidationFailure::Stopped(stop)),
        }
    }

    pub(super) fn exact_add(
        &self,
        left: &filament_exact::Integer,
        right: &filament_exact::Integer,
    ) -> Result<filament_exact::Integer, ValidationFailure> {
        self.integer_arithmetic(filament_exact::IntegerArithmetic::Add(left, right))
    }

    pub(super) fn exact_sub(
        &self,
        left: &filament_exact::Integer,
        right: &filament_exact::Integer,
    ) -> Result<filament_exact::Integer, ValidationFailure> {
        self.integer_arithmetic(filament_exact::IntegerArithmetic::Subtract(left, right))
    }

    /// The quotient toward zero, or None for a zero divisor.
    pub(super) fn exact_div(
        &self,
        dividend: &filament_exact::Integer,
        divisor: &filament_exact::Integer,
    ) -> Result<Option<filament_exact::Integer>, ValidationFailure> {
        self.execution
            .bounds
            .poll()
            .map_err(ValidationFailure::Stopped)?;
        if divisor.is_zero() {
            return Ok(None);
        }
        match filament_exact::divide(
            filament_exact::DivisionProfile::Truncating,
            filament_exact::DivisionMember::Quotient,
            dividend,
            divisor,
            &filament_exact::IntegerDomain::Mathematical,
            &self.execution.bounds,
            &self.execution.storage,
        ) {
            filament_exact::Outcome::Completed(value) => Ok(Some(value)),
            filament_exact::Outcome::Stopped(stop) => Err(ValidationFailure::Stopped(stop)),
        }
    }

    pub(super) fn exact_clone(
        &self,
        value: &filament_exact::Integer,
    ) -> Result<filament_exact::Integer, ValidationFailure> {
        value
            .checked_copy(&self.execution.bounds, &self.execution.storage)
            .map_err(ValidationFailure::Stopped)
    }

    pub(super) fn exact_mul(
        &self,
        left: &filament_exact::Integer,
        right: &filament_exact::Integer,
    ) -> Result<filament_exact::Integer, ValidationFailure> {
        self.integer_arithmetic(filament_exact::IntegerArithmetic::Multiply(left, right))
    }

    fn reborrow_for_reservation(&mut self) -> &mut Self {
        self
    }
}

/// A reservation over the read context's read storage, remembering the denial it
/// returned so the check can end its read with it.
pub(super) struct ContextReservation<'m, 'b> {
    cx: &'m mut ReadContext<'b>,
    form: Option<&'static str>,
    denial: Option<ValidationFailure>,
    scratch_bytes: u64,
}

impl<'m, 'b> ContextReservation<'m, 'b> {
    fn new(cx: &'m mut ReadContext<'b>, form: Option<&'static str>) -> Self {
        Self {
            cx,
            form,
            denial: None,
            scratch_bytes: 0,
        }
    }

    /// The denial this reservation returned, if any.
    pub(super) fn into_denial(mut self) -> Option<ValidationFailure> {
        self.denial.take()
    }

    fn ask(&mut self, bytes: usize) -> Result<(), ()> {
        match self.cx.reserve_as(bytes as u128, self.form) {
            Ok(()) => {
                self.scratch_bytes = self.scratch_bytes.saturating_add(bytes as u64);
                Ok(())
            }
            Err(denial) => {
                self.denial = Some(denial);
                Err(())
            }
        }
    }
}

impl Drop for ContextReservation<'_, '_> {
    fn drop(&mut self) {
        self.cx.release(self.scratch_bytes);
    }
}

impl filament_walk::Reservation for ContextReservation<'_, '_> {
    fn reserve(&mut self, bytes: usize) -> Result<(), filament_walk::Denied> {
        self.ask(bytes).map_err(|()| filament_walk::Denied)
    }
}

struct IndexSort<'m, 'b> {
    cx: &'m mut ReadContext<'b>,
}
impl super::use_location_walk::Charge for IndexSort<'_, '_> {
    type Error = ValidationFailure;
    /// Sorting prepares validation and counts no validation visits; it only
    /// observes cancellation.
    #[implements("FR-038-AC-508")]
    fn visit(&mut self, _: super::CheckedUseLocationLocus, _: u64) -> Result<(), Self::Error> {
        self.cx
            .budget_mut()
            .bounds()
            .poll()
            .map_err(ValidationFailure::Stopped)
    }
    fn storage(
        &mut self,
        _: super::CheckedUseLocationLocus,
        bytes: usize,
    ) -> Result<(), Self::Error> {
        self.cx.reserve(bytes)
    }
    fn release(&mut self, bytes: usize) {
        self.cx.release(bytes as u64);
    }
    fn unavailable(&mut self, bytes: usize) -> Self::Error {
        read_charge::allocation_failed(bytes)
    }
}

/// The ordered table of the graph: every node's id and position, sorted by id
/// then position, searched by binary search.
///
/// It replaces the ordered map the graph stage built node by node. Iteration is
/// in id order, as the map's was.
pub(super) struct GraphIndex<'g> {
    entries: Box<[(&'g CheckedNodeId, usize)]>,
    /// One stamp per entry: the walk of a type chain that last visited it.
    /// A chain walk asks for no memory of its own; it stamps this table.
    walked: std::cell::RefCell<Vec<u32>>,
    walk: std::cell::Cell<u32>,
    /// Each node's rank among the graph's structural keys, by position,
    /// once `with_ranks` has built it.
    ranks: Option<Box<[usize]>>,
    /// The index exists only during structural validation. The actual
    /// table blocks are returned to the owner when the index is dropped.
    _scratch: Option<filament_exact::StorageLease>,
}

#[allow(dead_code)] // map-shaped accessors the other read groups fold in
impl<'g> GraphIndex<'g> {
    /// Builds the table of `ids` (in position order), charging its exact
    /// block first.
    #[implements("FR-038-AC-508", "FR-038-AC-597", "FR-038-AC-663", "FR-358-AC-13")]
    pub(super) fn build(
        ids: impl ExactSizeIterator<Item = &'g CheckedNodeId>,
        cx: &mut ReadContext,
    ) -> Result<Self, ValidationFailure> {
        let entries = cx.vec::<(&CheckedNodeId, usize)>(ids.len())?;
        let mut entries = cx.retained(entries);
        entries.extend(ids.enumerate().map(|(position, id)| (id, position)));
        // Native-ordered input needs no second ordering pass. Prove that
        // once, retaining the same native comparator and scratch owner.
        let mut sorted = true;
        for pair in entries.windows(2) {
            if cx.compare_ids(pair[0].0, pair[1].0)?.is_gt() {
                sorted = false;
                break;
            }
        }
        if !sorted {
            let buffer = cx.vec::<(&CheckedNodeId, usize)>(entries.len())?;
            let buffer = cx.retained(buffer);
            let bytes = buffer
                .capacity()
                .saturating_mul(std::mem::size_of::<(&CheckedNodeId, usize)>());
            entries = super::use_location_walk::sort_prepared_values(
                entries,
                buffer,
                &mut IndexSort { cx },
                |left, right, cost| {
                    cost.cx
                        .compare_ids(left.0, right.0)
                        .map(|order| order.then_with(|| left.1.cmp(&right.1)))
                },
            )?;
            cx.release(bytes as u64);
        }
        let walked = cx.filled(entries.len(), 0_u32)?;
        let walked = cx.retained(walked);
        let bytes = entries
            .capacity()
            .saturating_mul(std::mem::size_of::<(&CheckedNodeId, usize)>())
            .saturating_add(walked.capacity().saturating_mul(std::mem::size_of::<u32>()));
        let scratch = Some(cx.budget_mut().take_read_allocation(bytes as u64));
        Ok(Self {
            entries: entries.into_boxed_slice(),
            walked: std::cell::RefCell::new(walked),
            walk: std::cell::Cell::new(0),
            ranks: None,
            _scratch: scratch,
        })
    }

    /// Builds a graph index under kernel bounds and a live storage owner.
    ///
    /// The complete retained tables are reserved before allocation. Every
    /// comparison polls the caller's bounds, and a kernel stop is returned
    /// without being converted into a validation refusal.
    pub(super) fn build_bounded(
        ids: impl ExactSizeIterator<Item = &'g CheckedNodeId>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, Stop> {
        bounds.poll()?;
        let count = ids.len();
        let entry_bytes = count
            .checked_mul(std::mem::size_of::<(&CheckedNodeId, usize)>())
            .ok_or(Stop::Physical(PhysicalStop::Allocation {
                requested_bytes: usize::MAX,
            }))?;
        let walked_bytes = count
            .checked_mul(std::mem::size_of::<u32>())
            .ok_or(Stop::Physical(PhysicalStop::Allocation {
                requested_bytes: usize::MAX,
            }))?;
        let bytes = entry_bytes
            .checked_add(walked_bytes)
            .ok_or(Stop::Physical(PhysicalStop::Allocation {
                requested_bytes: usize::MAX,
            }))?;
        let lease = storage.reserve(u64::try_from(bytes).map_err(|_| {
            Stop::Physical(PhysicalStop::Allocation {
                requested_bytes: bytes,
            })
        })?)?;

        let mut entries = Vec::new();
        entries
            .try_reserve_exact(count)
            .map_err(|_| Stop::Physical(PhysicalStop::Allocation {
                requested_bytes: entry_bytes,
            }))?;
        entries.extend(ids.enumerate().map(|(position, id)| (id, position)));
        let mut stop = None;
        entries.sort_unstable_by(|left, right| {
            if let Err(error) = bounds.poll() {
                stop.get_or_insert(error);
            }
            left.0
                .cmp(right.0)
                .then_with(|| left.1.cmp(&right.1))
        });
        if let Some(stop) = stop {
            return Err(stop);
        }
        bounds.poll()?;
        let mut walked = Vec::new();
        walked
            .try_reserve_exact(count)
            .map_err(|_| Stop::Physical(PhysicalStop::Allocation {
                requested_bytes: walked_bytes,
            }))?;
        walked.resize(count, 0_u32);
        Ok(Self {
            entries: entries.into_boxed_slice(),
            walked: std::cell::RefCell::new(walked),
            walk: std::cell::Cell::new(0),
            ranks: None,
            _scratch: Some(lease),
        })
    }

    /// Adds the graph's key ranks, built once and charged here; a comparison
    /// of two graph keys then reads two integers rather than walking
    /// operand chains.
    pub(super) fn with_ranks(
        mut self,
        structural_keys: &[std::sync::Arc<CheckedNodeId>],
        cx: &mut ReadContext,
    ) -> Result<Self, ValidationFailure> {
        let table = cx.structural_ranks(&[structural_keys])?;
        // `None`: an operand is not itself a key, which leaves every
        // comparison of this graph on `CheckedNodeId::cmp`.
        let Some(table) = table else {
            return Ok(self);
        };
        let ranks = cx.vec(structural_keys.len())?;
        let mut ranks = cx.retained(ranks);
        let bytes = ranks
            .capacity()
            .saturating_mul(std::mem::size_of::<usize>());
        let scratch = Some(cx.budget_mut().take_read_allocation(bytes as u64));
        for key in structural_keys {
            let Some(rank) = table.rank_index(key) else {
                return Ok(self);
            };
            ranks.push(rank);
        }
        self.ranks = Some(ranks.into_boxed_slice());
        if let Some(scratch) = scratch {
            match &mut self._scratch {
                Some(lease) => lease.merge(scratch).expect("graph scratch uses one owner"),
                None => self._scratch = Some(scratch),
            }
        }
        Ok(self)
    }

    /// The structural key of the node `id` names, ordered by its rank.
    /// An id the graph does not hold keeps its own order.
    pub(super) fn resolved<'a>(
        &self,
        id: &'a CheckedNodeId,
        structural_keys: &'a [std::sync::Arc<CheckedNodeId>],
    ) -> ResolvedKey<'a> {
        match self
            .get(id)
            .and_then(|&position| Some((structural_keys.get(position)?, position)))
        {
            Some((key, position)) => ResolvedKey {
                id: key.as_ref(),
                rank: self
                    .ranks
                    .as_ref()
                    .and_then(|ranks| ranks.get(position))
                    .copied(),
            },
            None => ResolvedKey::foreign(id),
        }
    }

    /// The structural key at graph `position`, ordered by its rank.
    pub(super) fn resolved_at<'a>(
        &self,
        position: usize,
        structural_keys: &'a [std::sync::Arc<CheckedNodeId>],
    ) -> ResolvedKey<'a> {
        ResolvedKey {
            id: structural_keys[position].as_ref(),
            rank: self.rank_at(position),
        }
    }

    /// The rank of the key at graph `position`, when the graph ranked its keys.
    pub(super) fn rank_at(&self, position: usize) -> Option<usize> {
        self.ranks.as_ref()?.get(position).copied()
    }

    /// Starts a new chain walk: no node counts as visited by it yet.
    pub(super) fn begin_walk(&self) {
        let next = self.walk.get().wrapping_add(1);
        if next == 0 {
            self.walked.borrow_mut().fill(0);
            self.walk.set(1);
        } else {
            self.walk.set(next);
        }
    }

    /// Marks the node with this id visited by the current walk; `false` when
    /// it already was. A node outside the index cannot repeat.
    pub(super) fn first_visit(&self, id: &CheckedNodeId) -> bool {
        let at = self
            .entries
            .partition_point(|(entry, _)| entry.cmp(&id) == Ordering::Less);
        if self.entries.get(at).is_none_or(|(entry, _)| *entry != id) {
            return true;
        }
        let mut walked = self.walked.borrow_mut();
        let Some(stamp) = walked.get_mut(at) else {
            return true;
        };
        let first = *stamp != self.walk.get();
        *stamp = self.walk.get();
        first
    }

    /// The position of the first node with this id, as a map lookup.
    pub(super) fn get(&self, id: &CheckedNodeId) -> Option<&usize> {
        let at = self
            .entries
            .partition_point(|(entry, _)| entry.cmp(&id) == Ordering::Less);
        self.entries
            .get(at)
            .filter(|(entry, _)| *entry == id)
            .map(|(_, position)| position)
    }

    /// The position of the node with this id, charging every key comparison.
    pub(super) fn get_charged(
        &self,
        id: &CheckedNodeId,
        cx: &mut ReadContext,
    ) -> Result<Option<usize>, ValidationFailure> {
        self.find_using(id, |_, left, right| cx.compare_ids(left, right))
    }

    /// Reuse the graph's reserved ordered entries with the caller's comparison
    /// accounting, without constructing another graph index.
    #[implements("FR-038-AC-663")]
    pub(super) fn find_using<E>(
        &self,
        id: &CheckedNodeId,
        mut compare: impl FnMut(usize, &CheckedNodeId, &CheckedNodeId) -> Result<Ordering, E>,
    ) -> Result<Option<usize>, E> {
        let mut lower = 0;
        let mut upper = self.entries.len();
        while lower < upper {
            let middle = lower + (upper - lower) / 2;
            match compare(self.entries[middle].1, self.entries[middle].0, id)? {
                Ordering::Less => lower = middle + 1,
                Ordering::Greater => upper = middle,
                Ordering::Equal => return Ok(Some(self.entries[middle].1)),
            }
        }
        Ok(None)
    }

    pub(super) fn contains_key(&self, id: &CheckedNodeId) -> bool {
        self.get(id).is_some()
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Positions in ascending id order.
    pub(super) fn values(&self) -> impl Iterator<Item = &usize> + '_ {
        self.entries.iter().map(|(_, position)| position)
    }

    /// Ids and positions in ascending id order.
    pub(super) fn iter(&self) -> impl Iterator<Item = (&&'g CheckedNodeId, &usize)> + '_ {
        self.entries.iter().map(|(id, position)| (id, position))
    }

    /// Ids in ascending order.
    pub(super) fn keys(&self) -> impl Iterator<Item = &&'g CheckedNodeId> + '_ {
        self.entries.iter().map(|(id, _)| id)
    }

    /// The position of the first node whose id repeats an earlier node's.
    pub(super) fn first_repeat(&self) -> Option<usize> {
        self.entries
            .windows(2)
            .filter(|pair| pair[0].0 == pair[1].0)
            .map(|pair| pair[1].1)
            .min()
    }
}

#[cfg(test)]
impl<'g> FromIterator<(&'g CheckedNodeId, usize)> for GraphIndex<'g> {
    fn from_iter<I: IntoIterator<Item = (&'g CheckedNodeId, usize)>>(entries: I) -> Self {
        let mut entries: Vec<_> = entries.into_iter().collect();
        entries.sort_unstable_by(|left, right| left.0.cmp(right.0).then(left.1.cmp(&right.1)));
        Self {
            walked: std::cell::RefCell::new(vec![0; entries.len()]),
            walk: std::cell::Cell::new(0),
            ranks: None,
            entries: entries.into_boxed_slice(),
            _scratch: None,
        }
    }
}

impl<'a, 'g> IntoIterator for &'a GraphIndex<'g> {
    type Item = (&'a &'g CheckedNodeId, &'a usize);
    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, (&'g CheckedNodeId, usize)>,
        fn(&'a (&'g CheckedNodeId, usize)) -> (&'a &'g CheckedNodeId, &'a usize),
    >;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter().map(|(id, position)| (id, position))
    }
}

/// A sorted exact-capacity table of keyed entries, searched by binary search,
/// that stands for an ordered map the stage would otherwise build.
pub(super) struct SortedTable<K, V> {
    /// Held as the caller's charged vector: dropping duplicates leaves its
    /// capacity, since shrinking would request a block the caller did not charge.
    entries: ScratchVec<(K, V)>,
}

impl<K, V> Default for SortedTable<K, V> {
    fn default() -> Self {
        Self {
            entries: ScratchVec::default(),
        }
    }
}

#[allow(dead_code)] // map-shaped accessors the other read groups fold in
impl<K: Ord, V> SortedTable<K, V> {
    /// An empty table. Its first insertion asks the read context for storage.
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Sets an entry, charging the whole replacement block before growth.
    pub(super) fn insert(
        &mut self,
        key: K,
        value: V,
        cx: &mut ReadContext,
    ) -> Result<(), ValidationFailure> {
        match self.entries.binary_search_by(|(entry, _)| entry.cmp(&key)) {
            Ok(at) => self.entries[at].1 = value,
            Err(at) => {
                cx.room(&mut self.entries, 1)?;
                self.entries.insert(at, (key, value));
            }
        }
        Ok(())
    }

    pub(super) fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        let at = self
            .entries
            .binary_search_by(|(entry, _)| entry.cmp(key))
            .ok()?;
        self.entries.get_mut(at).map(|(_, value)| value)
    }

    /// Removes an entry without changing the table's charged capacity.
    pub(super) fn remove(&mut self, key: &K) -> Option<V> {
        let at = self
            .entries
            .binary_search_by(|(entry, _)| entry.cmp(key))
            .ok()?;
        Some(self.entries.remove(at).1)
    }

    /// Builds the table from `entries` held in an exact-capacity vector the
    /// caller charged. Of entries with one key, the one `tie` orders first
    /// is kept. The sort is in place (never a stable sort's scratch block).
    pub(super) fn from_vec(
        entries: impl Into<ScratchVec<(K, V)>>,
        tie: impl Fn(&V, &V) -> Ordering,
    ) -> Self {
        let mut entries = entries.into();
        entries.sort_unstable_by(|left, right| {
            left.0.cmp(&right.0).then_with(|| tie(&left.1, &right.1))
        });
        entries.dedup_by(|later, earlier| later.0 == earlier.0);
        Self { entries }
    }

    pub(super) fn get(&self, key: &K) -> Option<&V> {
        self.entries
            .binary_search_by(|(entry, _)| entry.cmp(key))
            .ok()
            .and_then(|at| self.entries.get(at))
            .map(|(_, value)| value)
    }

    /// The value of the entry `probe` finds equal, where `probe` orders each
    /// key against the one sought. The sought key need not outlive the table.
    pub(super) fn find(&self, probe: impl Fn(&K) -> Ordering) -> Option<&V> {
        self.entries
            .binary_search_by(|(entry, _)| probe(entry))
            .ok()
            .and_then(|at| self.entries.get(at))
            .map(|(_, value)| value)
    }

    pub(super) fn contains_key(&self, key: &K) -> bool {
        self.get(key).is_some()
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &(K, V)> + '_ {
        self.entries.iter()
    }
}

/// The index of the first key of `keys` equal to an earlier one, found by
/// sorting an exact-capacity table of the keys (charged first).
pub(super) fn first_repeat<K: Ord>(
    keys: impl ExactSizeIterator<Item = K>,
    cx: &mut ReadContext,
) -> Result<Option<usize>, ValidationFailure> {
    let mut keyed = cx.vec::<(K, usize)>(keys.len())?;
    keyed.extend(keys.enumerate().map(|(position, key)| (key, position)));
    keyed.sort_unstable();
    Ok(keyed
        .windows(2)
        .filter(|pair| pair[0].0 == pair[1].0)
        .map(|pair| pair[1].1)
        .min())
}

/// Visited marks over node positions that a repeated walk reuses: each walk
/// starts a new generation instead of clearing or rebuilding the table.
pub(super) struct Stamps {
    marks: ScratchVec<u32>,
    generation: u32,
}

impl Stamps {
    /// A table for `len` positions, charged first.
    pub(super) fn new(len: usize, cx: &mut ReadContext) -> Result<Self, ValidationFailure> {
        Ok(Self {
            marks: cx.filled(len, 0_u32)?,
            generation: 0,
        })
    }

    /// Starts a walk: no position counts as visited yet.
    pub(super) fn next(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.marks.fill(0);
            self.generation = 1;
        }
    }

    /// Marks `position` visited; `false` when it already was this walk.
    pub(super) fn insert(&mut self, position: usize) -> bool {
        match self.marks.get_mut(position) {
            Some(mark) if *mark == self.generation => false,
            Some(mark) => {
                *mark = self.generation;
                true
            }
            None => true,
        }
    }
}

/// The static wire spelling of a node's `node_tag`, for a request's form.
/// A graph id resolved to its structural key, ordered by the key's rank when
/// the graph ranked it and by `CheckedNodeId::cmp` otherwise. The two orders
/// agree on every pair the graph ranks, so a ranked pair never walks an
/// operand chain.
#[derive(Clone, Copy, Debug)]
pub(super) struct ResolvedKey<'a> {
    id: &'a CheckedNodeId,
    rank: Option<usize>,
}

impl<'a> ResolvedKey<'a> {
    /// A key of another graph, or an id the graph does not hold.
    pub(super) fn foreign(id: &'a CheckedNodeId) -> Self {
        Self { id, rank: None }
    }
}

impl ResolvedKey<'_> {
    /// The order of two keys. Two keys of this graph compare by rank; any
    /// other pair (a key of another graph, an id the graph does not hold, an
    /// unranked graph) compares through the read context, which charges the frame
    /// list `CheckedNodeId::cmp` allocates on two distinct operand IDs.
    pub(super) fn order(
        &self,
        other: &Self,
        cx: &mut ReadContext,
    ) -> Result<Ordering, ValidationFailure> {
        match (self.rank, other.rank) {
            (Some(left), Some(right)) => Ok(left.cmp(&right)),
            _ => cx.compare_ids(self.id, other.id),
        }
    }
}

impl PartialEq for ResolvedKey<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for ResolvedKey<'_> {}

impl PartialOrd for ResolvedKey<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ResolvedKey<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.rank, other.rank) {
            (Some(left), Some(right)) => left.cmp(&right),
            _ => self.id.cmp(other.id),
        }
    }
}

pub(super) fn node_form(tag: &str) -> &'static str {
    super::CheckedNodeTag::from_wire(tag).map_or("node", super::CheckedNodeTag::as_wire)
}

#[cfg(test)]
mod chain_walk_tests {
    use super::GraphIndex;
    use crate::checked_package::shared::{CheckedNodeId, CheckedNodePathSegment};
    use ix_trace_rs::trace;

    fn id(name: &str) -> CheckedNodeId {
        CheckedNodeId {
            package: "p".into(),
            path: vec![CheckedNodePathSegment::Name(name.into())],
            ordinal: 0,
        }
    }

    /// A type-chain walk finds its first repeat by stamping the index's own
    /// table, and each walk starts clean, so the walk asks for no memory
    /// (FR-038-AC-504).
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn chain_walks_stamp_the_index_and_each_starts_clean() {
        let (a, b, outside) = (id("a"), id("b"), id("z"));
        let index: GraphIndex<'_> = [(&a, 0), (&b, 1)].into_iter().collect();
        index.begin_walk();
        assert!(index.first_visit(&a));
        assert!(index.first_visit(&b));
        assert!(!index.first_visit(&a));
        assert!(index.first_visit(&outside) && index.first_visit(&outside));
        index.begin_walk();
        assert!(index.first_visit(&a) && !index.first_visit(&a));
        index.walk.set(u32::MAX);
        index.begin_walk();
        assert!(index.first_visit(&b) && !index.first_visit(&b));
    }

    /// A sorted set that grows under the read context refuses a block it cannot
    /// reserve before allocating it, and reports a repeated item (the
    /// replacement for the ordered sets the validators held).
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn sorted_inserts_are_reserved_before_the_block_grows() {
        use super::super::ReadContext;
        use crate::checked_package::common::storage_probe::{
            is_storage_failure, smallest_unstopped,
        };
        use crate::NativeJoinBudget;
        let run = |limit: u64| {
            let mut budget = NativeJoinBudget::new(u64::MAX, limit);
            let mut cx = ReadContext::over(&mut budget);
            let mut items: super::ScratchVec<u64> = super::ScratchVec::default();
            let mut outcome = Vec::new();
            let mut stopped = false;
            for item in [5_u64, 1, 9, 5, 3, 1, 7] {
                match cx.insert_sorted(&mut items, item) {
                    Ok(first) => outcome.push(first),
                    Err(failure) => {
                        stopped = is_storage_failure(&failure);
                        return (None, items, stopped);
                    }
                }
            }
            (Some(outcome), items, stopped)
        };
        let (outcome, items, _) = run(u64::MAX);
        assert_eq!(
            outcome.unwrap(),
            [true, true, true, false, true, false, true]
        );
        assert_eq!(items[..], [1, 3, 5, 7, 9]);
        let needed = smallest_unstopped(|limit| run(limit).2);
        assert!(needed > 0);
        assert!(run(needed).0.is_some());
        let (refused, partial, stopped) = run(needed - 1);
        assert!(
            refused.is_none() && stopped,
            "the short run stops with the storage bound"
        );
        assert!(partial.len() < 5, "the short run did not complete");
    }

    /// Row-local scratch returns its lease when it is dropped, so the least
    /// storage bound a read of many rows needs is one row's peak, not the
    /// sum over the rows. A block the read keeps holds its lease until the
    /// read's retained storage is released.
    #[trace("TC-472", "FR-038-AC-496", "FR-038-AC-679")]
    #[test]
    fn row_scratch_is_released_on_drop_so_the_bound_is_the_peak_not_the_sum() {
        use super::super::ReadContext;
        use crate::checked_package::common::storage_probe::{
            is_storage_failure, smallest_unstopped,
        };
        use crate::NativeJoinBudget;
        const ITEMS: u64 = 40;
        let rows = |count: usize, limit: u64| {
            let mut budget = NativeJoinBudget::new(u64::MAX, limit);
            let storage = budget.storage().clone();
            let mut cx = ReadContext::over(&mut budget);
            for _ in 0..count {
                let mut row = cx.vec::<u64>(0)?;
                for item in 0..ITEMS {
                    cx.push(&mut row, item)?;
                }
                assert!(storage.live() > 0, "the row's block is leased while held");
                drop(row);
                assert_eq!(storage.live(), 0, "a dropped row returns its lease");
            }
            Ok::<_, crate::checked_package::common::ValidationFailure>(())
        };
        let least = |count: usize| {
            smallest_unstopped(|limit| {
                rows(count, limit).is_err_and(|failure| is_storage_failure(&failure))
            })
        };
        let one = least(1);
        assert!(one > 0);
        assert_eq!(least(64), one, "sixty-four rows need one row's peak");
        assert!(rows(64, one - 1).is_err_and(|failure| is_storage_failure(&failure)));

        // A kept block joins the read's retained storage and stays leased.
        let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let storage = budget.storage().clone();
        let mut cx = ReadContext::over(&mut budget);
        let mut row = cx.vec::<u64>(0).expect("room");
        cx.push(&mut row, 7).expect("room");
        let held = storage.live();
        let kept = cx.retained(row);
        assert_eq!(
            storage.live(),
            held,
            "retaining moves the lease without a second reservation"
        );
        assert_eq!(kept, [7]);
        drop(kept);
        assert_eq!(
            storage.live(),
            held,
            "the retained lease outlives the vector it covered"
        );
        drop(cx);
        drop(budget);
        assert_eq!(storage.live(), 0);
    }
}

#[cfg(test)]
mod rank_tests {
    use crate::checked_package::common::storage_probe::smallest_unstopped;
    use crate::checked_package::shared::node_order_tests::corpus;
    use crate::checked_package::shared::{CheckedNodeId, CheckedNodePathSegment as Segment};
    use crate::checked_package::v2::native_join_budget::NativeJoinBudget;
    use crate::checked_package::v2::ReadContext;
    use ix_trace_rs::trace;
    use std::sync::Arc;

    /// Every distinct allocation reachable from `ids`: the corpus ids and each
    /// nested operand, so each key's children are keys too.
    fn keys_of(ids: &[CheckedNodeId]) -> Vec<Arc<CheckedNodeId>> {
        let mut keys: Vec<Arc<CheckedNodeId>> = ids.iter().cloned().map(Arc::new).collect();
        let mut seen: std::collections::HashSet<*const CheckedNodeId> =
            keys.iter().map(Arc::as_ptr).collect();
        let mut pending: Vec<Arc<CheckedNodeId>> = keys.clone();
        while let Some(key) = pending.pop() {
            for segment in &key.path {
                if let Segment::Node(child) = segment {
                    if seen.insert(Arc::as_ptr(child)) {
                        keys.push(Arc::clone(child));
                        pending.push(Arc::clone(child));
                    }
                }
            }
        }
        keys
    }

    fn ranks_of(keys: &[Arc<CheckedNodeId>]) -> Vec<usize> {
        let budget = NativeJoinBudget::unlimited();
        let table = filament_exact::NodeRankTable::build_bounded(
            keys.iter().map(|key| &**key),
            keys.len(),
            budget.bounds(),
            budget.storage(),
        )
        .expect("graph keys rank");
        keys.iter()
            .map(|key| table.rank_index(key).expect("every key is in the table"))
            .collect()
    }

    fn assert_ranks_match_order(keys: &[Arc<CheckedNodeId>]) {
        let ranks = ranks_of(keys);
        assert_eq!(ranks.len(), keys.len());
        for (left, a) in keys.iter().enumerate() {
            for (right, b) in keys.iter().enumerate() {
                assert_eq!(
                    ranks[left].cmp(&ranks[right]),
                    a.as_ref().cmp(b.as_ref()),
                    "rank order differs from CheckedNodeId::cmp at ({left}, {right})"
                );
            }
        }
    }

    /// The per-graph ranks order every pair of the adversarial corpus, and of
    /// every operand it nests, as `CheckedNodeId::cmp` does.
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn graph_ranks_equal_the_node_id_order_on_the_adversarial_corpus() {
        let keys = keys_of(&corpus());
        assert!(keys.len() > 700, "corpus size {}", keys.len());
        assert_ranks_match_order(&keys);
    }

    /// Keys rebuilt from document-held ids by the reader's own key builder,
    /// with shared operands, repeated ids and every segment kind.
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn graph_ranks_equal_the_node_id_order_on_reader_rebuilt_keys() {
        let mut ids: Vec<CheckedNodeId> = Vec::new();
        for position in 0_u64..240 {
            let mut path = vec![Segment::Name(
                ["a", "b", "ab"][(position % 3) as usize].into(),
            )];
            if position > 0 {
                path.push(Segment::Index((position * 31 + 5) % position));
                if position % 4 == 0 {
                    path.push(Segment::Index(position / 2));
                }
            }
            ids.push(CheckedNodeId {
                package: if position % 5 == 0 { "q" } else { "p" }.into(),
                path,
                ordinal: position % 3,
            });
        }
        let keys = crate::checked_package::v2::node_index::rebuild_keys(
            ids.len(),
            |position| &ids[position],
            |_, _| crate::checked_package::shared::JsonPointer::root(),
            |_| unreachable!("acyclic table"),
            &mut NativeJoinBudget::unlimited(),
        )
        .expect("keys rebuild");
        assert_ranks_match_order(&keys);
    }

    /// The graph's rank table is reserved through the caller's budget before
    /// it is made: the smallest sufficient bound admits the index with its
    /// ranks, one byte fewer is refused, and nothing stays live once the index
    /// and its context drop.
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn graph_ranks_reserve_every_block_first() {
        let keys = keys_of(&corpus());
        let run = |limit: u64| {
            let mut budget = NativeJoinBudget::new(u64::MAX, limit);
            let mut cx = ReadContext::over(&mut budget);
            cx.at_node(0, "node");
            let index = super::GraphIndex::build(keys.iter().map(AsRef::as_ref), &mut cx)
                .and_then(|index| index.with_ranks(&keys, &mut cx));
            let ranked = index.as_ref().is_ok_and(|index| index.rank_at(0).is_some());
            let failed = index.is_err();
            drop(index);
            let storage = budget.storage().clone();
            drop(budget);
            (ranked, failed, storage.live())
        };
        let (ranked, failed, live_after) = run(u64::MAX);
        assert!(ranked && !failed);
        assert_eq!(live_after, 0);
        let needed = smallest_unstopped(|limit| run(limit).1);
        assert!(needed > 0);
        assert!(
            run(needed).0,
            "the smallest sufficient bound admits the ranks"
        );
        let (_, failed, live_after) = run(needed - 1);
        assert!(failed, "one byte fewer is refused");
        assert_eq!(live_after, 0);
    }

    /// A probe of the graph ranks reserves at the Graph site before each
    /// request: a roomy bound admits, a zero bound is refused with the typed
    /// storage stop and no rank, and an ID whose operand is built apart from
    /// the table's still gets the rank of the key equal to it.
    #[trace("TC-472", "FR-038-AC-673")]
    #[test]
    fn a_reserved_probe_admits_and_is_refused_by_a_zero_bound_at_the_graph_site() {
        use filament_exact::{PhysicalStop, Stop, StorageBudget, StorageClass};
        let leaf = Arc::new(CheckedNodeId {
            package: "p".into(),
            path: vec![Segment::Name("leaf".into())],
            ordinal: 0,
        });
        let holder = Arc::new(CheckedNodeId {
            package: "p".into(),
            path: vec![
                Segment::Name("holder".into()),
                Segment::Node(Arc::clone(&leaf)),
            ],
            ordinal: 0,
        });
        let keys = [leaf, Arc::clone(&holder)];
        let context = NativeJoinBudget::unlimited();
        let table = filament_exact::NodeRankTable::build_bounded(
            keys.iter().map(|key| &**key),
            keys.len(),
            context.bounds(),
            context.storage(),
        )
        .expect("the table builds");
        // Equal to `holder`, sharing none of its storage.
        let probe = CheckedNodeId {
            package: "p".into(),
            path: vec![
                Segment::Name("holder".into()),
                Segment::Node(Arc::new(CheckedNodeId {
                    package: "p".into(),
                    path: vec![Segment::Name("leaf".into())],
                    ordinal: 0,
                })),
            ],
            ordinal: 0,
        };
        let run = |limit: u64| {
            let owner = StorageBudget::new(StorageClass::Workspace, limit);
            let mut budget = NativeJoinBudget::unlimited().with_execution(context.bounds(), &owner);
            let rank = {
                let mut cx = ReadContext::over(&mut budget);
                cx.at_node(3, "dependency_order");
                cx.probe_rank(&table, &probe)
            };
            assert_eq!(owner.live(), 0, "probe scratch is released on return");
            rank
        };
        assert_eq!(run(1 << 20).ok(), Some(table.rank_index(&holder)));
        assert!(matches!(
            run(0),
            Err(super::ValidationFailure::Stopped(Stop::Physical(
                PhysicalStop::WorkspaceLimit { bound: 0, .. }
            )))
        ));
        // A member is ranked by its storage and requests nothing.
        let (rank, member) = {
            let owner = StorageBudget::new(StorageClass::Workspace, 0);
            let mut budget = NativeJoinBudget::unlimited().with_execution(context.bounds(), &owner);
            let rank = ReadContext::over(&mut budget).probe_rank(&table, &holder);
            (rank, budget)
        };
        assert_eq!(rank.ok(), Some(table.rank_index(&holder)));
        assert_eq!(member.storage().live(), 0);
    }

    /// A 16,000-level shared chain ranks with every child before its parent
    /// and no comparison deeper than one segment.
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn sixteen_thousand_nested_ids_rank_child_before_parent() {
        let mut keys = vec![Arc::new(CheckedNodeId {
            package: "p".into(),
            path: vec![Segment::Name("leaf".into())],
            ordinal: 0,
        })];
        for _ in 0..16_000 {
            let child = Arc::clone(keys.last().expect("first key exists"));
            keys.push(Arc::new(CheckedNodeId {
                package: "p".into(),
                path: vec![Segment::Name("option".into()), Segment::Node(child)],
                ordinal: 0,
            }));
        }
        assert!(ranks_of(&keys).iter().copied().eq(0..keys.len()));
    }
}

#[cfg(test)]
mod denial_pointer_tests {
    use super::super::native_join_budget::NativeJoinBudget;
    use super::*;
    use filament_exact::{PhysicalStop, Stop};
    use ix_trace_rs::trace;

    #[trace("TC-472", "FR-038-AC-510")]
    #[test]
    fn graph_denial_is_the_typed_stop_and_never_replaces_the_first_request() {
        for value in [
            SiteValue::Package,
            SiteValue::Node(12345),
            SiteValue::Row("rows/~é", 41),
        ] {
            for limit in [0, 27] {
                let request = u128::from(limit) + 1;
                let mut budget = NativeJoinBudget::new(u64::MAX, limit);
                let result = {
                    let mut cx = ReadContext::over(&mut budget);
                    cx.restore_site(Some(ReadSite {
                        index: 7,
                        form: "claim",
                        value,
                    }));
                    let first = cx.reserve_as(request, None);
                    // A later request at another site keeps the first denial.
                    cx.at_node(99, "later");
                    assert!(cx.reserve_as(request, None).is_err());
                    first
                };
                let Err(ValidationFailure::Stopped(Stop::Physical(PhysicalStop::WorkspaceLimit {
                    bound,
                    ..
                }))) = result
                else {
                    panic!("oversized request must stop: {result:?}");
                };
                assert_eq!(bound, limit);
                let locus = budget.denial_locus().expect("first locus");
                assert_eq!(
                    locus.source,
                    NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, 7)
                );
                assert_eq!(locus.form, "claim");
                assert_eq!(budget.storage().live(), 0);
            }
        }
        let mut budget = NativeJoinBudget::new(u64::MAX, 0);
        let mut cx = ReadContext::over(&mut budget);
        cx.at_node(8, "claim");
        let failure = cx.reserve_as(1, Some("exact_number")).unwrap_err();
        assert!(
            matches!(failure, ValidationFailure::Stopped(_)),
            "{failure:?}"
        );
        assert_eq!(
            budget.denial_locus().expect("library locus").form,
            "exact_number"
        );
    }
}

#[cfg(test)]
mod comparison_bound_tests {
    use super::super::stage_storage::Path;
    use super::super::NativeJoinBudget;
    use super::*;
    use ix_trace_rs::trace;

    fn id(name: &str) -> CheckedNodeId {
        CheckedNodeId {
            package: "p".into(),
            path: vec![super::super::CheckedNodePathSegment::Name(name.into())],
            ordinal: 0,
        }
    }

    #[test]
    #[trace("FR-038-AC-597", "FR-038-AC-663", "FR-038-AC-508")]
    fn strict_graph_index_keeps_native_runs_and_only_reserves_allocator_blocks() {
        fn build(len: usize, reversed: bool, work: u64) -> Result<(u64, u64), ValidationFailure> {
            let ids: Vec<_> = (0..len)
                .map(|ordinal| {
                    let mut key = id("one-shared-name");
                    key.ordinal = ordinal as u64;
                    key
                })
                .collect();
            let mut input: Vec<_> = ids.iter().collect();
            if reversed {
                input.reverse();
            } else {
                input.rotate_left(len / 2);
            }
            let mut budget = NativeJoinBudget::new(work, 1_000_000);
            let mut cx = ReadContext::over(&mut budget);
            let index = GraphIndex::build(input.iter().copied(), &mut cx)?;
            assert_eq!(
                index.entries.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
                ids.iter().collect::<Vec<_>>()
            );
            Ok((budget.visits(), budget.storage().live()))
        }
        for reversed in [false, true] {
            let (small, small_storage) = build(100, reversed, 100_000).unwrap();
            let (large, large_storage) = build(200, reversed, 100_000).unwrap();
            eprintln!("native index runs reversed={reversed}: work {small}->{large}, storage {small_storage}->{large_storage}");
            assert!(
                large <= 2 * small + 100,
                "native comparator work: {small} -> {large}"
            );
            assert!(large_storage <= 2 * small_storage + 100);
            assert_eq!((small, large), (0, 0));
            assert_eq!(build(200, reversed, 0).unwrap().0, 0);
        }
    }

    #[test]
    #[trace("FR-038-AC-508", "FR-358-AC-12", "FR-358-AC-13")]
    fn strict_graph_comparison_preserves_validation_work_and_allocator_ownership() {
        let (left, right) = (id("first"), id("second"));
        let mut budget = NativeJoinBudget::new(0, 0);
        let mut cx = ReadContext::over(&mut budget);
        cx.at_node(7, "expression");
        assert!(cx.compare_ids(&left, &right).unwrap().is_lt());
        assert_eq!(budget.visits(), 0);
        assert_eq!(budget.storage().live(), 0);
        assert_eq!(budget.visit_denial(), None);

        let mut own = ReadContext::new(0);
        assert!(own.compare_ids(&left, &right).unwrap().is_lt());
        assert_eq!(own.consumed(), 0);
    }

    #[test]
    #[trace("FR-038-AC-508", "FR-358-AC-11")]
    fn strict_work_adapter_keeps_actual_site_and_restores_prior_locus() {
        let previous = NativeJoinLocus {
            source: NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, 9),
            form: "previous",
        };
        let site = Site::new(PackageReadStage::CheckedTermData, 3, "actual-row");
        for earlier in [false, true] {
            let mut budget = NativeJoinBudget::new(1, 0);
            budget.set_active_locus(Some(previous));
            if earlier {
                assert!(!budget.visit(2));
            }
            let mut cx = ReadContext::over(&mut budget);
            // An earlier denial is sticky: no later visit is admitted.
            let first = ReadStorage::charge_work(&mut cx, 1, site, &mut || Path::root().build());
            assert_eq!(first.is_err(), earlier);
            let failure = ReadStorage::charge_work(&mut cx, 1, site, &mut || {
                Path::root().key("actual").index(3).build()
            })
            .unwrap_err();
            assert!(matches!(failure, ValidationFailure::Incomplete(
                    crate::checked_package::shared::CheckedPackageIncomplete { path: Some(ref path), .. })
                if path.as_str() == "/actual/3"));
            assert_eq!(budget.visits(), if earlier { 0 } else { 1 });
            assert_eq!(budget.active_locus(), Some(previous));
            assert_eq!(
                budget.denial_locus(),
                Some(if earlier { previous } else { site.locus() })
            );
            assert_eq!(
                budget.visit_denial().unwrap().visits,
                if earlier { 2 } else { 1 }
            );
        }
    }

    #[test]
    #[trace("FR-038-AC-508", "FR-038-AC-663", "FR-038-AC-664")]
    fn graph_index_reuses_an_admitted_native_order_and_keeps_fallback_order_exact() {
        let ids: Vec<_> = (0..64)
            .map(|position| id(&format!("key-{position:03}")))
            .collect();
        let ascending: Vec<_> = ids.iter().collect();
        let reversed: Vec<_> = ids.iter().rev().collect();
        fn read<'a>(input: &[&'a CheckedNodeId]) -> (Vec<&'a CheckedNodeId>, u64) {
            let mut budget = NativeJoinBudget::new(1_000_000, 1_000_000);
            let mut cx = ReadContext::over(&mut budget);
            let index = GraphIndex::build(input.iter().copied(), &mut cx).unwrap();
            let ordered: Vec<_> = index.entries.iter().map(|(id, _)| *id).collect();
            (ordered, budget.visits())
        }
        let (first, fast) = read(&ascending);
        let (second, fallback) = read(&reversed);
        assert_eq!(first, ascending);
        assert_eq!(second, ascending);
        assert_eq!(
            (fast, fallback),
            (0, 0),
            "graph preparation precedes validation visits"
        );
    }
}
