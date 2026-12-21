// SPDX-License-Identifier: AGPL-3.0-or-later
//! The caller context shared by native selected-identity joins and the strict
//! read: value bounds with their cancellation handle, one live storage owner,
//! and a discrete visit limit owned by the join stage.

use filament_exact::{
    Bounds, Cancel, Needed, PhysicalStop, Stop, StorageBudget, StorageClass, StorageLease,
    ValueLimits,
};

/// The read's live allocation group. Growth is reserved before memory is
/// requested; the group shrinks after a scratch phase, and its remaining lease
/// moves into the published package or diagnostic.
#[derive(Debug, Default)]
struct ReadAllocationGroup(Option<StorageLease>);

impl ReadAllocationGroup {
    fn bytes(&self) -> u64 {
        self.0.as_ref().map_or(0, StorageLease::bytes)
    }

    fn reserve(&mut self, owner: &StorageBudget, bytes: u128) -> Result<(), Stop> {
        let bytes = u64::try_from(bytes).map_err(|_| {
            Stop::Physical(PhysicalStop::Capacity {
                requested: Needed::from_size(bytes),
            })
        })?;
        let lease = owner.reserve(bytes)?;
        if let Some(current) = &mut self.0 {
            current
                .merge(lease)
                .expect("reader allocation group has one storage owner");
        } else {
            self.0 = Some(lease);
        }
        Ok(())
    }

    fn shrink_to(&mut self, bytes: u64) {
        if let Some(lease) = &mut self.0 {
            assert!(bytes <= lease.bytes());
            lease
                .resize(bytes)
                .expect("shrinking a live lease cannot fail");
        }
    }
}

/// Value admission and live storage for the original caller's execution.
#[derive(Clone, Debug)]
pub(super) struct JoinExecution {
    pub(super) bounds: Bounds,
    pub(super) storage: StorageBudget,
}

impl JoinExecution {
    pub(super) fn for_reader(limits: super::CheckedPackageReadLimits) -> Self {
        let values = ValueLimits {
            integer_bits: limits.bytes.saturating_mul(4),
            decimal_digits: limits.bytes,
            scale_expansion: limits.bytes,
            text_input_bytes: limits.bytes,
            text_scalars: limits.bytes,
            normalized_scalars: limits.bytes,
            unit_edges: limits.edges,
            value_occurrences: limits.occurrences,
        };
        Self {
            bounds: Bounds::new(values, Cancel::new()),
            storage: StorageBudget::new(StorageClass::Workspace, limits.storage_bound()),
        }
    }
}

/// The first visit refused by the join's discrete visit limit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeJoinVisitDenial {
    /// The visits the refused step needed.
    pub visits: u128,
}

/// Stable caller context identifying a native runtime step without owning a node.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeJoinLocusSource {
    /// The package-wide projection itself.
    Package,
    /// Flattened selected monitor seed in the caller plan.
    MonitorSeed(usize),
    /// Reached reader input row before graph identity resolution.
    ReachedRow(usize),
    /// Index into the admitted package's semantic graph.
    GraphNode(usize),
    /// Index into the admitted model declaration iterator.
    SelectedDeclaration(usize),
    /// Index into the caller's selected Exact declaration rows.
    IdentityDeclaration(usize),
    /// Index into the runtime caller's tuple rows.
    TupleRow(usize),
    /// Row `i` of the model-tuple sidecar channel, by its original sidecar index.
    ModelTupleRow(usize),
    /// Row `i` of the model-union sidecar channel, by its original sidecar index.
    ModelUnionRow(usize),
    /// Index into the runtime caller's source-unit rows.
    SourceUnitRow(usize),
    /// Row `i` of an external adapter's channel being converted into an IR-owned row.
    AdapterRow(usize),
    /// An external preparer building the same-emission authority row.
    AuthorityRow,
    /// Selection comparison `k`, by position in the external preparer's comparison order.
    PreparationSelection(usize),
    /// Owned output item `k` an external preparer allocates after a native read.
    PreparationOutput(usize),
    /// Contract IR's own authority-row inspections before the occurrence is resolved.
    MonitorAuthority,
    /// A step of the strict V2 checked-package read: its stage and the index
    /// FR-038's stage table names for it.
    PackageRead(PackageReadStage, usize),
}

/// The stages of the strict V2 checked-package read, in their order.
///
/// The stage table of FR-038 names each stage's index and static form.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum PackageReadStage {
    /// The shared reader's reservations while reading the package bytes.
    Envelope,
    /// The shared writer's reservations while encoding the comparison.
    Canonical,
    /// The typed decode of the closed wire.
    WireDecode,
    /// The header, owner-schema, flat-wire and interval-bound checks.
    WireChecks,
    /// The shared structural node keys and the node-index checks.
    NodeIndex,
    /// The lock checks and the dependency and model admission.
    Lock,
    /// One selected model document's read and declarations.
    ModelDocument,
    /// The semantic graph validators and sidecar row checks.
    Graph,
    /// The source-map checks.
    SourceMap,
    /// The equivalence-occurrence checks.
    Equivalence,
    /// The extension source-region checks.
    Extension,
    /// The capability-report checks.
    Capabilities,
    /// The diagnostic checks.
    Diagnostics,
    /// The operation-effect checks.
    OperationEffects,
    /// The operation-body checks.
    OperationBodies,
    /// The checked-term-data checks.
    CheckedTermData,
    /// Checked type-invariant row joins and coverage.
    TypeInvariantForms,
    /// The retained structures of the admitted package.
    Retained,
}

/// Fixed-size first-denial metadata, resolved using the original caller context.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeJoinLocus {
    /// Stable input location; no node or key is cloned.
    pub source: NativeJoinLocusSource,
    /// Static native operation or form whose step was refused.
    pub form: &'static str,
}

/// The caller context of native selected-identity joins.
///
/// `visit_limit` bounds the join stage's own discrete visits (structural keys,
/// rows and members inspected). Storage is the caller's live owner: every
/// retained or temporary allocation holds a lease that is released when the
/// allocation is dropped. Cancellation is observed through the bounds.
/// Implements: FR-358.
#[derive(Debug)]
pub struct NativeJoinBudget {
    execution: JoinExecution,
    read_allocations: ReadAllocationGroup,
    read_stop: Option<Stop>,
    visit_limit: u64,
    visits: u64,
    visit_denial: Option<NativeJoinVisitDenial>,
    active_locus: Option<NativeJoinLocus>,
    denied_locus: Option<NativeJoinLocus>,
    /// The shared identity texts of the read in progress; empty outside one.
    names: super::name_table::NameTable,
}

impl NativeJoinBudget {
    /// Construct the local read context from the caller's raw-input caps.
    pub(in crate::checked_package) fn for_reader(limits: super::CheckedPackageReadLimits) -> Self {
        let execution = JoinExecution::for_reader(limits);
        Self::new(limits.work, execution.storage.bound())
            .with_execution(&execution.bounds, &execution.storage)
    }

    /// Holds `names` as the read's shared texts, or drops them when empty.
    pub(super) fn set_names(&mut self, names: super::name_table::NameTable) {
        self.names = names;
    }

    /// The read's shared block holding `text`, when it has one.
    pub(super) fn known_name(&self, text: &str) -> Option<std::sync::Arc<str>> {
        self.names.find(text)
    }

    /// A context with its own cancellation handle, the bounded reader value
    /// limits, `visit_limit` discrete visits and a live storage owner holding
    /// at most `storage_bound` bytes at once.
    pub fn new(visit_limit: u64, storage_bound: u64) -> Self {
        let mut execution = JoinExecution::for_reader(super::CheckedPackageReadLimits::bounded());
        execution.storage = StorageBudget::new(StorageClass::Workspace, storage_bound);
        Self {
            execution,
            read_allocations: ReadAllocationGroup::default(),
            read_stop: None,
            visit_limit,
            visits: 0,
            visit_denial: None,
            active_locus: None,
            denied_locus: None,
            names: Default::default(),
        }
    }

    /// A context with no visits that shares this one's bounds and storage
    /// owner, holding this one's place while it is lent out. It allocates
    /// nothing.
    pub(super) fn stand_in(&self) -> Self {
        Self {
            execution: self.execution.clone(),
            read_allocations: ReadAllocationGroup::default(),
            read_stop: None,
            visit_limit: 0,
            visits: 0,
            visit_denial: None,
            active_locus: None,
            denied_locus: None,
            names: Default::default(),
        }
    }

    /// Bind the context to the original caller's value bounds and live
    /// storage owner. Cloning either handle shares it.
    #[must_use]
    pub fn with_execution(mut self, bounds: &Bounds, storage: &StorageBudget) -> Self {
        self.read_allocations = ReadAllocationGroup::default();
        self.execution = JoinExecution {
            bounds: bounds.clone(),
            storage: storage.clone(),
        };
        self
    }

    /// The original value bounds and cancellation handle.
    pub fn bounds(&self) -> &Bounds {
        &self.execution.bounds
    }

    /// The original owner of live storage.
    pub fn storage(&self) -> &StorageBudget {
        &self.execution.storage
    }

    pub(super) fn execution(&self) -> &JoinExecution {
        &self.execution
    }

    pub(super) fn begin_read_storage(&mut self) {
        self.read_allocations = ReadAllocationGroup::default();
        self.read_stop = None;
    }

    /// Live bytes of the read in progress.
    pub(super) fn read_allocation_mark(&self) -> u64 {
        self.read_allocations.bytes()
    }

    pub(super) fn release_read_scratch(&mut self, retained: u64) {
        self.read_allocations.shrink_to(retained);
    }

    pub(super) fn release_read_allocation(&mut self, bytes: u64) {
        let retained = self
            .read_allocations
            .bytes()
            .checked_sub(bytes)
            .expect("released allocation was reserved by the read");
        self.read_allocations.shrink_to(retained);
    }

    /// Move ownership of an admitted retained backing allocation out of the
    /// reader's temporary collection without another reservation.
    pub(super) fn take_read_allocation(&mut self, bytes: u64) -> StorageLease {
        if bytes == 0 {
            return self
                .execution
                .storage
                .reserve(0)
                .expect("zero storage is always admitted");
        }
        self.read_allocations
            .0
            .as_mut()
            .and_then(|lease| lease.split(bytes))
            .expect("retained backing allocation was admitted by the reader")
    }

    /// Return the lease of a block the read retains to its retained storage.
    pub(super) fn keep_read_allocation(&mut self, lease: StorageLease) {
        if let Some(current) = &mut self.read_allocations.0 {
            current
                .merge(lease)
                .expect("reader allocation group has one storage owner");
        } else {
            self.read_allocations.0 = Some(lease);
        }
    }

    pub(super) fn take_read_storage(&mut self) -> Option<StorageLease> {
        self.read_allocations.0.take()
    }

    pub(super) fn read_stop(&self) -> Option<&Stop> {
        self.read_stop.as_ref()
    }

    /// Record the read's first stop at the active locus.
    pub(super) fn record_read_stop(&mut self, stop: Stop) {
        if self.read_stop.is_none() {
            self.denied_locus = self.denied_locus.or(self.active_locus);
            self.read_stop = Some(stop);
        }
    }

    /// Record a stop raised outside the read's own reservations, such as a
    /// leased result's, at the active locus.
    pub(super) fn record_stop(&mut self, stop: &Stop) {
        self.record_read_stop(stop.clone());
    }

    pub(super) fn poll_read(&mut self) -> bool {
        if self.read_stop.is_some() {
            return false;
        }
        match self.execution.bounds.poll() {
            Ok(()) => true,
            Err(stop) => {
                self.record_read_stop(stop);
                false
            }
        }
    }

    /// A context whose visit limit and storage bound are the largest
    /// representable values. The caller chooses this explicitly; it is
    /// never a default.
    #[must_use]
    pub fn unlimited() -> Self {
        Self::new(u64::MAX, u64::MAX)
    }

    /// The configured discrete visit limit.
    #[must_use]
    pub fn visit_limit(&self) -> u64 {
        self.visit_limit
    }

    /// Visits admitted so far by this context's join stage.
    #[must_use]
    pub fn visits(&self) -> u64 {
        self.visits
    }

    /// The first visit refused by the most recent operation.
    pub fn visit_denial(&self) -> Option<NativeJoinVisitDenial> {
        self.visit_denial
    }

    /// The first refused step's non-owning caller location.
    pub fn denial_locus(&self) -> Option<NativeJoinLocus> {
        self.denied_locus
    }

    pub(super) fn active_locus(&self) -> Option<NativeJoinLocus> {
        self.active_locus
    }
    pub(super) fn set_active_locus(&mut self, locus: Option<NativeJoinLocus>) {
        self.active_locus = locus;
    }
    pub(super) fn set_locus_form(&mut self, form: &'static str) {
        if let Some(locus) = &mut self.active_locus {
            locus.form = form;
        }
    }
    pub(super) fn set_locus_source(&mut self, source: NativeJoinLocusSource) {
        if let Some(locus) = &mut self.active_locus {
            locus.source = source;
        }
    }

    /// Start an operation: clear the previous operation's denial.
    pub(super) fn begin(&mut self) {
        self.read_stop = None;
        self.visit_denial = None;
        self.denied_locus = None;
    }

    /// Reserve `bytes` of heap the strict read is about to request, at the
    /// active locus. A refusal records the read's stop once.
    pub(super) fn reserve_read(&mut self, bytes: u128) -> bool {
        if self.read_stop.is_some() {
            return false;
        }
        let admission = self.execution.bounds.poll().and_then(|()| {
            self.read_allocations
                .reserve(&self.execution.storage, bytes)
        });
        match admission {
            Ok(()) => true,
            Err(stop) => {
                self.denied_locus = self.denied_locus.or(self.active_locus);
                self.read_stop = Some(stop);
                false
            }
        }
    }

    /// Admit `visits` discrete visits before performing them.
    pub(super) fn visit(&mut self, visits: u128) -> bool {
        if self.visit_denial.is_some() {
            return false;
        }
        let next = u128::from(self.visits)
            .checked_add(visits)
            .filter(|next| *next <= u128::from(self.visit_limit));
        if let Some(next) = next {
            self.visits = u64::try_from(next).expect("admitted visits fit the limit");
            true
        } else {
            self.denied_locus = self.denied_locus.or(self.active_locus);
            self.visit_denial = Some(NativeJoinVisitDenial { visits });
            false
        }
    }
}

/// Compact private refusal; the context records its cause.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct NativeReadDenied;

/// Poll cancellation and admit `visits` discrete visits.
pub(super) fn read_visit(
    budget: &mut NativeJoinBudget,
    visits: u128,
) -> Result<(), NativeReadDenied> {
    if budget.poll_read() && budget.visit(visits) {
        Ok(())
    } else {
        Err(NativeReadDenied)
    }
}

/// Admit each structural-key visit before using the key in a native join.
pub(super) fn read_node_work(
    budget: &mut NativeJoinBudget,
    node: &super::CheckedNodeId,
) -> Result<(), NativeReadDenied> {
    read_visit(budget, 1)?;
    super::native_join_storage::check_text_bytes(budget.bounds(), node.package.len()).map_err(
        |stop| {
            budget.record_read_stop(stop);
            NativeReadDenied
        },
    )?;
    for segment in &node.path {
        read_visit(budget, 1)?;
        if let super::CheckedNodePathSegment::Name(name) = segment {
            super::native_join_storage::check_text_bytes(budget.bounds(), name.len()).map_err(
                |stop| {
                    budget.record_read_stop(stop);
                    NativeReadDenied
                },
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use filament_exact::{CancelCause, StorageClass};
    use ix_trace_rs::trace;

    fn owned(bound: u64) -> (Bounds, StorageBudget, NativeJoinBudget) {
        let bounds =
            JoinExecution::for_reader(super::super::CheckedPackageReadLimits::bounded()).bounds;
        let storage = StorageBudget::new(StorageClass::Workspace, bound);
        let budget = NativeJoinBudget::new(4, u64::MAX).with_execution(&bounds, &storage);
        (bounds, storage, budget)
    }

    #[test]
    #[trace("FR-358-AC-4", "FR-358-AC-18")]
    fn discrete_visits_stop_at_the_limit_and_keep_admitted_counts() {
        let mut budget = NativeJoinBudget::new(4, 0);
        let locus = NativeJoinLocus {
            source: NativeJoinLocusSource::GraphNode(7),
            form: "visit",
        };
        budget.set_active_locus(Some(locus));
        assert!(budget.visit(3));
        assert!(!budget.visit(2));
        assert_eq!(budget.visits(), 3);
        assert_eq!(
            budget.visit_denial(),
            Some(NativeJoinVisitDenial { visits: 2 })
        );
        assert_eq!(budget.denial_locus(), Some(locus));
        // The first denial is kept until the next operation begins.
        assert!(!budget.visit(1));
        budget.begin();
        assert_eq!(budget.visit_denial(), None);
        assert!(budget.visit(1));
        assert_eq!(budget.visits(), 4);
        assert!(!budget.visit(1));
    }

    /// An external adapter's or preparer's refused step keeps its original
    /// coordinate as the denial locus, and resolving it allocates nothing: the
    /// storage bound is zero and no storage is live.
    #[test]
    #[trace("TC-471", "FR-358-AC-10")]
    fn external_loci_keep_their_original_coordinate_without_allocating() {
        let sources = [
            NativeJoinLocusSource::AdapterRow(4),
            NativeJoinLocusSource::AuthorityRow,
            NativeJoinLocusSource::PreparationSelection(7),
            NativeJoinLocusSource::PreparationOutput(9),
            NativeJoinLocusSource::MonitorAuthority,
        ];
        for source in sources {
            let locus = NativeJoinLocus {
                source,
                form: "external form",
            };
            let mut exact = NativeJoinBudget::new(2 + 5, 0);
            exact.set_active_locus(Some(locus));
            assert!(exact.visit(2) && exact.visit(5));
            assert_eq!((exact.visit_denial(), exact.denial_locus()), (None, None));

            let mut short = NativeJoinBudget::new(2 + 5 - 1, 0);
            short.set_active_locus(Some(locus));
            assert!(short.visit(2));
            assert!(!short.visit(5));
            assert_eq!(short.visits(), 2);
            assert_eq!(
                short.visit_denial(),
                Some(NativeJoinVisitDenial { visits: 5 })
            );
            assert_eq!(short.denial_locus(), Some(locus));
            assert_eq!(short.storage().live(), 0);
        }
    }

    #[test]
    #[trace("FR-358-AC-12", "FR-358-AC-14")]
    fn read_storage_is_a_live_lease_released_on_drop_and_transferred_on_publish() {
        let (_bounds, storage, mut budget) = owned(64);
        budget.begin_read_storage();
        assert!(budget.reserve_read(40));
        assert_eq!(storage.live(), 40);
        // Scratch shrinks the group back to the retained bytes.
        budget.release_read_scratch(16);
        assert_eq!(storage.live(), 16);
        assert!(budget.reserve_read(48));
        assert_eq!(storage.live(), 64);
        budget.release_read_allocation(48);
        assert_eq!(storage.live(), 16);
        // A retained allocation moves out with its own lease.
        let retained = budget.take_read_allocation(10);
        assert_eq!(retained.bytes(), 10);
        assert_eq!(budget.read_allocation_mark(), 6);
        let rest = budget.take_read_storage().expect("the read holds storage");
        assert_eq!(storage.live(), 16);
        drop(rest);
        assert_eq!(storage.live(), 10);
        drop(retained);
        assert_eq!(storage.live(), 0);
    }

    #[test]
    #[trace("FR-358-AC-8", "FR-358-AC-13", "FR-358-AC-14")]
    fn a_denied_reservation_is_a_typed_stop_that_adds_no_live_storage() {
        let (_bounds, storage, mut budget) = owned(32);
        budget.begin_read_storage();
        assert!(budget.reserve_read(24));
        assert!(!budget.reserve_read(9));
        assert_eq!(storage.live(), 24);
        assert!(matches!(
            budget.read_stop(),
            Some(Stop::Physical(PhysicalStop::WorkspaceLimit {
                bound: 32,
                ..
            }))
        ));
        // The first stop is kept; later requests do not replace it.
        assert!(!budget.reserve_read(1));
        assert!(matches!(
            budget.read_stop(),
            Some(Stop::Physical(PhysicalStop::WorkspaceLimit {
                bound: 32,
                ..
            }))
        ));
        drop(budget);
        assert_eq!(storage.live(), 0);
    }

    #[test]
    #[trace("FR-358-AC-2", "FR-358-AC-8")]
    fn cancellation_stops_the_read_before_any_reservation() {
        let (bounds, storage, mut budget) = owned(64);
        budget.begin_read_storage();
        bounds.cancel().cancel(CancelCause::Deadline);
        assert!(!budget.reserve_read(8));
        assert_eq!(storage.live(), 0);
        assert_eq!(
            budget.read_stop(),
            Some(&Stop::Cancelled {
                cause: CancelCause::Deadline
            })
        );
        assert!(read_visit(&mut budget, 1).is_err());
        assert_eq!(budget.visits(), 0);
    }

    #[test]
    #[trace("FR-358-AC-14")]
    fn the_context_shares_the_original_bounds_and_storage_owner() {
        let (bounds, storage, budget) = owned(64);
        assert_eq!(budget.storage().bound(), 64);
        let lease = budget.storage().reserve(5).expect("room");
        assert_eq!(storage.live(), 5);
        drop(lease);
        bounds.cancel().cancel(CancelCause::Deadline);
        assert!(budget.bounds().poll().is_err());
    }
}
