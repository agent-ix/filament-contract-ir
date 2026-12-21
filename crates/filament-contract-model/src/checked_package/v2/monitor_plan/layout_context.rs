// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The runtime layout context of a selected monitor closure (FR-361).
//!
//! Every owned value is measured by a counting pass, its encoded bytes are
//! leased from the caller's storage owner, and only then allocated and
//! written. The canonical writer's own scratch growth is leased through the
//! same owner by its reservation hook.

use super::authority::{refusal, SelectedMonitorAuthorityErrorCode};
use super::selected_type_closure::{
    native_error, stopped, SelectedMonitorClosureRows, SelectedMonitorTypeClosureBoundedError,
    SelectedMonitorTypeClosureError,
};
use super::{CheckedMonitorClock, CheckedMonitorClockRead, CheckedMonitorPlanRef};
use crate::checked_package::shared::CheckedSelection;
use crate::checked_package::v2::native_join_budget::read_visit;
use crate::checked_package::v2::native_join_storage::LeasedVec;
use crate::checked_package::v2::timed_model::{
    admitted_time_source, anchor_operation_text, tick_source_references, AdmittedTimeSource,
};
use crate::checked_package::v2::{
    CheckedNodeId, CheckedNodeOwner, CheckedSelectionRole, NativeJoinBudget, NativeJoinLocus,
    NativeJoinLocusSource, SelectedExactIdentity,
};
use filament_canonical::{Encode, Error, Reservation, ReservationDenied, Sink, Writer};
use filament_exact::{
    Bounds, EffectiveId, IdentityText, LimitKind, Needed, NodeKey, PhysicalStop, Stop, StorageBox,
    StorageLease, UnitId,
};

const FORM: &str = "selected_layout_context";
const CLOCK_FORM: &str = "selected_clock_binding";

/// The exact selection values the runtime `Layout` retains for one claim
/// occurrence of the selected monitor clause.
///
/// ```compile_fail
/// use filament_contract_model::SelectedMonitorLayoutContext;
/// fn fabricate(context: &SelectedMonitorLayoutContext<'_>) {
///     let _ = context.subject;
/// }
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedMonitorLayoutContext<'a> {
    root_key: &'a CheckedNodeId,
    entry_keys: [&'a CheckedNodeId; 4],
    clause_key: &'a CheckedNodeId,
    values: StorageBox<LayoutValues>,
}

#[derive(Debug, Eq, PartialEq)]
struct LayoutValues {
    package_lock: LeasedVec<u8>,
    occurrence: LeasedVec<u8>,
    profile: LeasedVec<u8>,
    subject: SubjectText,
    clock_binding: LeasedVec<u8>,
}

impl<'a> SelectedMonitorLayoutContext<'a> {
    /// The resolved structural key of the plan root.
    pub fn root_key(&self) -> &'a CheckedNodeId {
        self.root_key
    }
    /// The resolved keys of `init`, `on_event`, `on_watermark` and `on_gap`.
    pub fn entry_keys(&self) -> [&'a CheckedNodeId; 4] {
        self.entry_keys
    }
    /// The resolved structural key of the admitted clause.
    pub fn clause_key(&self) -> &'a CheckedNodeId {
        self.clause_key
    }
    /// The RFC 8785 encoding of the admitted package lock.
    pub fn package_lock(&self) -> &[u8] {
        &self.values.package_lock
    }
    /// The RFC 8785 encoding of the selected claim occurrence's source-map entry.
    pub fn occurrence(&self) -> &[u8] {
        &self.values.occurrence
    }
    /// The RFC 8785 text of the selected clause profile identity and role.
    pub fn profile(&self) -> &str {
        as_text(&self.values.profile)
    }
    /// The canonical Exact identity text of the clause's model subject.
    pub fn subject(&self) -> &str {
        self.values.subject.as_str()
    }
    /// The canonical `model-time` clock-binding value: UTF-8 RFC 8785 JSON text.
    pub fn clock_binding(&self) -> &[u8] {
        &self.values.clock_binding
    }
}

#[derive(Debug)]
enum SubjectText {
    Record(IdentityText),
    Object(LeasedVec<u8>),
}

impl SubjectText {
    fn as_str(&self) -> &str {
        match self {
            Self::Record(text) => text.as_str(),
            Self::Object(text) => as_text(text),
        }
    }
}

impl PartialEq for SubjectText {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for SubjectText {}

pub(super) fn node_identity_text(
    key: &NodeKey,
    budget: &NativeJoinBudget,
) -> Result<IdentityText, SelectedMonitorTypeClosureError> {
    key.to_identity_text(budget.bounds(), budget.storage())
        .map_err(|stop| stopped(budget, stop))
}

pub(super) fn node_identity_text_bounded(
    key: &NodeKey,
    bounds: &Bounds,
    storage_budget: &filament_exact::StorageBudget,
) -> Result<IdentityText, SelectedMonitorTypeClosureBoundedError> {
    key.to_identity_text(bounds, storage_budget)
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)
}

struct Count(u64);

impl Sink for Count {
    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.0 = self.0.saturating_add(bytes.len() as u64);
        Ok(())
    }
}

struct Pay<'b> {
    bounds: &'b Bounds,
    scratch: StorageLease,
    stop: Option<Stop>,
}

impl Reservation for Pay<'_> {
    fn reserve(&mut self, bytes: usize) -> Result<(), ReservationDenied> {
        let result = self.bounds.poll().and_then(|()| {
            let needed = self
                .scratch
                .bytes()
                .checked_add(bytes as u64)
                .ok_or(Stop::Physical(PhysicalStop::Capacity {
                    requested: Needed::Unrepresentable,
                }))?;
            self.scratch.resize(needed)
        });
        result.map_err(|stop| {
            self.stop = Some(stop);
            ReservationDenied
        })
    }
}

/// `{"authority", "identity", "role"}` of the selected profile.
struct Profile<'a>(&'a CheckedSelection);

fn write_profile<S: Sink + ?Sized>(
    writer: &mut Writer<'_, S>,
    selection: &CheckedSelection,
) -> Result<(), Error> {
    writer.begin_object()?;
    writer.name("authority")?;
    writer.string(&selection.definition.authority)?;
    writer.name("identity")?;
    writer.string(&selection.definition.identity)?;
    writer.name("role")?;
    writer.string(selection.role.as_wire())?;
    writer.end_object()
}

impl Encode for Profile<'_> {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        write_profile(writer, self.0)
    }
}

/// The FR-150 effective declaration identity, as IR's `CheckedEffectiveId` encodes it.
struct Effective<'a>(&'a EffectiveId);

impl Encode for Effective<'_> {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        let chain = self.0.owner_chain();
        for index in (0..chain.len()).rev() {
            writer.begin_object()?;
            writer.name("owner_effective_type")?;
            if index == 0 {
                writer.null()?;
            }
        }
        for original in chain {
            writer.name("original")?;
            writer.begin_object()?;
            writer.name("node")?;
            writer.string(original.node())?;
            writer.name("package")?;
            writer.string(original.package())?;
            writer.end_object()?;
            writer.end_object()?;
        }
        Ok(())
    }
}

/// The `model-time` clock-binding value (FSpec FR-252 key components).
struct Binding<'a> {
    profile: &'a CheckedSelection,
    model: &'a str,
    /// `(operation, period numerator, period denominator)` of a tick source.
    tick: Option<(&'a str, &'a str, &'a str)>,
    unit: &'a str,
}

impl Encode for Binding<'_> {
    fn encode_into<S: Sink + ?Sized>(&self, writer: &mut Writer<'_, S>) -> Result<(), Error> {
        writer.begin_object()?;
        writer.name("binding_kind")?;
        writer.string("model-time")?;
        writer.name("selected_profile_identity")?;
        write_profile(writer, self.profile)?;
        writer.name("time_source")?;
        writer.begin_object()?;
        writer.name("kind")?;
        writer.string(if self.tick.is_some() { "tick" } else { "dense" })?;
        writer.name("model")?;
        writer.string(self.model)?;
        if let Some((operation, _, _)) = self.tick {
            writer.name("operation")?;
            writer.string(operation)?;
        }
        writer.end_object()?;
        writer.name("unit")?;
        writer.string(self.unit)?;
        if let Some((_, numerator, denominator)) = self.tick {
            writer.name("period")?;
            writer.begin_object()?;
            writer.name("denominator")?;
            writer.string(denominator)?;
            writer.name("numerator")?;
            writer.string(numerator)?;
            writer.end_object()?;
        }
        writer.name("sequence_authority")?;
        writer.string("step-order")?;
        writer.end_object()
    }
}

fn work(
    budget: &mut NativeJoinBudget,
    amount: u128,
) -> Result<(), SelectedMonitorTypeClosureError> {
    read_visit(budget, amount).map_err(|_| native_error(budget))
}

fn owned_bytes(
    budget: &NativeJoinBudget,
    length: u64,
) -> Result<LeasedVec<u8>, SelectedMonitorTypeClosureError> {
    let capacity = usize::try_from(length).map_err(|_| {
        stopped(
            budget,
            Stop::Physical(PhysicalStop::Capacity {
                requested: Needed::Exact(length),
            }),
        )
    })?;
    LeasedVec::with_capacity(budget.storage(), capacity).map_err(|stop| stopped(budget, stop))
}

fn write_bounded<S: Sink + ?Sized, T: Encode + ?Sized>(
    sink: &mut S,
    value: &T,
    budget: &NativeJoinBudget,
) -> Result<(), SelectedMonitorTypeClosureError> {
    budget
        .bounds()
        .poll()
        .map_err(|stop| stopped(budget, stop))?;
    let mut reservation = Pay {
        bounds: budget.bounds(),
        scratch: budget
            .storage()
            .reserve(0)
            .map_err(|stop| stopped(budget, stop))?,
        stop: None,
    };
    let limits = filament_canonical::Limits::new(budget.bounds().limits().text_input_bytes);
    let result = filament_canonical::encode_with_reservation(sink, value, limits, &mut reservation);
    if let Some(stop) = reservation.stop.take() {
        return Err(stopped(budget, stop));
    }
    match result {
        Ok(_) => budget.bounds().poll().map_err(|stop| stopped(budget, stop)),
        Err(Error::Allocation { requested }) => Err(stopped(
            budget,
            Stop::Physical(PhysicalStop::Allocation {
                requested_bytes: requested,
            }),
        )),
        Err(Error::Limit(limit)) => Err(stopped(
            budget,
            Stop::ValueLimit {
                limit: LimitKind::TextInputBytes,
                bound: limit.bound,
                needed: Needed::Exact(limit.required),
            },
        )),
        Err(_) => Err(super::selected_type_closure::semantic_error(
            super::SelectedMonitorTypeClosureErrorCode::Authority(
                SelectedMonitorAuthorityErrorCode::LayoutIdentityUnavailable,
            ),
            None,
            budget,
        )),
    }
}

struct Output<'b> {
    bytes: &'b mut LeasedVec<u8>,
    stop: Option<Stop>,
}

impl Sink for Output<'_> {
    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.bytes.append_bytes(bytes).map_err(|stop| {
            self.stop = Some(stop);
            Error::ReservationDenied {
                requested: bytes.len(),
            }
        })
    }
}

/// The canonical encoding of `value`, with temporary writer storage released
/// after each pass and the output lease retained with the bytes.
fn encoded<T: Encode + ?Sized>(
    value: &T,
    budget: &mut NativeJoinBudget,
) -> Result<LeasedVec<u8>, SelectedMonitorTypeClosureError> {
    let mut count = Count(0);
    write_bounded(&mut count, value, budget)?;
    let mut bytes = owned_bytes(budget, count.0)?;
    let mut output = Output {
        bytes: &mut bytes,
        stop: None,
    };
    let result = write_bounded(&mut output, value, budget);
    if let Some(stop) = output.stop {
        return Err(stopped(budget, stop));
    }
    result?;
    Ok(bytes)
}

fn write_bounded_direct<S: Sink + ?Sized, T: Encode + ?Sized>(
    sink: &mut S,
    value: &T,
    bounds: &Bounds,
    storage_budget: &filament_exact::StorageBudget,
) -> Result<(), SelectedMonitorTypeClosureBoundedError> {
    bounds
        .poll()
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    let mut reservation = Pay {
        bounds,
        scratch: storage_budget
            .reserve(0)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?,
        stop: None,
    };
    let limits = filament_canonical::Limits::new(bounds.limits().text_input_bytes);
    let result = filament_canonical::encode_with_reservation(sink, value, limits, &mut reservation);
    if let Some(stop) = reservation.stop.take() {
        return Err(SelectedMonitorTypeClosureBoundedError::Stopped(stop));
    }
    match result {
        Ok(_) => bounds
            .poll()
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped),
        Err(Error::Allocation { requested }) => {
            Err(SelectedMonitorTypeClosureBoundedError::Stopped(
                Stop::Physical(PhysicalStop::Allocation {
                    requested_bytes: requested,
                }),
            ))
        }
        Err(Error::Limit(limit)) => Err(SelectedMonitorTypeClosureBoundedError::Stopped(
            Stop::ValueLimit {
                limit: LimitKind::TextInputBytes,
                bound: limit.bound,
                needed: Needed::Exact(limit.required),
            },
        )),
        Err(_) => Err(SelectedMonitorTypeClosureBoundedError::Refused(
            SelectedMonitorTypeClosureError {
                code: super::SelectedMonitorTypeClosureErrorCode::Authority(
                    SelectedMonitorAuthorityErrorCode::LayoutIdentityUnavailable,
                ),
                at: None,
                occurrence: None,
                denied_locus: None,
                stop: None,
            },
        )),
    }
}

fn encoded_bounded<T: Encode + ?Sized>(
    value: &T,
    bounds: &Bounds,
    storage_budget: &filament_exact::StorageBudget,
) -> Result<LeasedVec<u8>, SelectedMonitorTypeClosureBoundedError> {
    let mut count = Count(0);
    write_bounded_direct(&mut count, value, bounds, storage_budget)?;
    let capacity = usize::try_from(count.0).map_err(|_| {
        SelectedMonitorTypeClosureBoundedError::Stopped(Stop::Physical(PhysicalStop::Capacity {
            requested: Needed::Exact(count.0),
        }))
    })?;
    let mut bytes = LeasedVec::with_capacity(storage_budget, capacity)
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    let mut output = Output {
        bytes: &mut bytes,
        stop: None,
    };
    let result = write_bounded_direct(&mut output, value, bounds, storage_budget);
    if let Some(stop) = output.stop {
        return Err(SelectedMonitorTypeClosureBoundedError::Stopped(stop));
    }
    result?;
    Ok(bytes)
}

fn as_text(bytes: &[u8]) -> &str {
    // The canonical writer emits only escaped `&str` content, so it is UTF-8.
    std::str::from_utf8(bytes).expect("canonical JSON is UTF-8")
}

#[derive(Debug)]
pub(super) enum DeclaredName<'a> {
    Borrowed(&'a str),
    Owned(LeasedVec<u8>),
}

impl AsRef<str> for DeclaredName<'_> {
    fn as_ref(&self) -> &str {
        match self {
            Self::Borrowed(text) => text,
            Self::Owned(bytes) => as_text(bytes),
        }
    }
}

/// A model or operation node's name: its declaration path joined by '.', or
/// the original identity of its owning model declaration, verbatim.
pub(super) fn declared_name<'p>(
    package: &'p crate::CheckedPackageV2,
    node: &CheckedNodeId,
    budget: &mut NativeJoinBudget,
) -> Result<DeclaredName<'p>, SelectedMonitorTypeClosureError> {
    work(budget, 1)?;
    let Some(admitted) = package.node(node) else {
        return Err(refusal(
            SelectedMonitorAuthorityErrorCode::LayoutIdentityUnavailable,
            node,
            None,
            budget,
        ));
    };
    if let Some(declaration) = &admitted.declaration {
        let mut length = declaration.qualified_name.len().saturating_sub(1);
        for segment in &declaration.qualified_name {
            work(budget, 1)?;
            length = length.checked_add(segment.len()).ok_or_else(|| {
                stopped(
                    budget,
                    Stop::Physical(PhysicalStop::Capacity {
                        requested: Needed::Unrepresentable,
                    }),
                )
            })?;
        }
        super::super::native_join_storage::check_text_bytes(budget.bounds(), length)
            .map_err(|stop| stopped(budget, stop))?;
        let mut joined = owned_bytes(budget, length as u64)?;
        for (index, segment) in declaration.qualified_name.iter().enumerate() {
            if index > 0 {
                joined.push(b'.').map_err(|stop| stopped(budget, stop))?;
            }
            joined
                .append_bytes(segment.as_bytes())
                .map_err(|stop| stopped(budget, stop))?;
        }
        return Ok(DeclaredName::Owned(joined));
    }
    if let Some(CheckedNodeOwner::Model { node, .. }) = &admitted.owner {
        return Ok(DeclaredName::Borrowed(node));
    }
    // An `operation_anchor` has no declaration: its own `operation` text names it.
    work(budget, 1)?;
    if let Some(name) = anchor_operation_text(package, node) {
        return Ok(DeclaredName::Borrowed(name));
    }
    Err(refusal(
        SelectedMonitorAuthorityErrorCode::LayoutIdentityUnavailable,
        node,
        None,
        budget,
    ))
}

pub(super) fn declared_name_bounded<'p>(
    package: &'p crate::CheckedPackageV2,
    node: &CheckedNodeId,
    bounds: &Bounds,
    storage_budget: &filament_exact::StorageBudget,
) -> Result<DeclaredName<'p>, SelectedMonitorTypeClosureBoundedError> {
    bounds
        .poll()
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    let Some(admitted) = package.node(node) else {
        return Err(layout_unavailable_bounded(node, bounds, storage_budget));
    };
    if let Some(declaration) = &admitted.declaration {
        let mut length = declaration.qualified_name.len().saturating_sub(1);
        for segment in &declaration.qualified_name {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            length = length.checked_add(segment.len()).ok_or_else(|| {
                SelectedMonitorTypeClosureBoundedError::Stopped(Stop::Physical(
                    PhysicalStop::Capacity {
                        requested: Needed::Unrepresentable,
                    },
                ))
            })?;
        }
        super::super::native_join_storage::check_text_bytes(bounds, length)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        let capacity = u64::try_from(length).map_err(|_| {
            SelectedMonitorTypeClosureBoundedError::Stopped(Stop::Physical(
                PhysicalStop::Capacity {
                    requested: Needed::Unrepresentable,
                },
            ))
        })?;
        let capacity = usize::try_from(capacity).map_err(|_| {
            SelectedMonitorTypeClosureBoundedError::Stopped(Stop::Physical(
                PhysicalStop::Capacity {
                    requested: Needed::Exact(u64::MAX),
                },
            ))
        })?;
        let mut joined = LeasedVec::with_capacity(storage_budget, capacity)
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        for (index, segment) in declaration.qualified_name.iter().enumerate() {
            if index > 0 {
                joined
                    .push(b'.')
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            }
            joined
                .append_bytes(segment.as_bytes())
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        }
        return Ok(DeclaredName::Owned(joined));
    }
    if let Some(CheckedNodeOwner::Model { node, .. }) = &admitted.owner {
        return Ok(DeclaredName::Borrowed(node));
    }
    bounds
        .poll()
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
    if let Some(name) = anchor_operation_text(package, node) {
        return Ok(DeclaredName::Borrowed(name));
    }
    Err(layout_unavailable_bounded(node, bounds, storage_budget))
}

fn layout_unavailable_bounded(
    at: &CheckedNodeId,
    bounds: &Bounds,
    storage_budget: &filament_exact::StorageBudget,
) -> SelectedMonitorTypeClosureBoundedError {
    match super::super::DiagnosticNode::copy(at, bounds, storage_budget) {
        Ok(at) => {
            SelectedMonitorTypeClosureBoundedError::Refused(SelectedMonitorTypeClosureError {
                code: super::SelectedMonitorTypeClosureErrorCode::Authority(
                    SelectedMonitorAuthorityErrorCode::LayoutIdentityUnavailable,
                ),
                at: Some(at),
                occurrence: None,
                denied_locus: None,
                stop: None,
            })
        }
        Err(stop) => SelectedMonitorTypeClosureBoundedError::Stopped(stop),
    }
}

impl<'a> CheckedMonitorPlanRef<'a> {
    /// Read the layout context of the selected claim occurrence at `index` in `clocks()`.
    pub(super) fn layout_context(
        &self,
        rows: &SelectedMonitorClosureRows<'_>,
        clock: &CheckedMonitorClockRead<'a>,
        index: usize,
        budget: &mut NativeJoinBudget,
    ) -> Result<SelectedMonitorLayoutContext<'a>, SelectedMonitorTypeClosureError> {
        budget.set_active_locus(Some(NativeJoinLocus {
            source: NativeJoinLocusSource::MonitorSeed(index),
            form: FORM,
        }));
        let unavailable = |at: &CheckedNodeId, budget: &mut NativeJoinBudget| {
            refusal(
                SelectedMonitorAuthorityErrorCode::LayoutIdentityUnavailable,
                at,
                None,
                budget,
            )
        };
        let CheckedMonitorClock::ModelTime {
            model,
            source,
            unit,
            ..
        } = clock.clock()
        else {
            return Err(unavailable(self.clause(), budget));
        };
        let package = self.package;
        // The borrowed structural keys: one inspection each.
        work(budget, 6)?;
        let entry_keys = [
            self.init().structural_key(),
            self.on_event().structural_key(),
            self.on_watermark().structural_key(),
            self.on_gap().structural_key(),
        ];
        let package_lock = encoded(package.lock(), budget)?;
        // The selected claim occurrence's own source-map entry.
        let mut entry = None;
        for candidate in package.source_map() {
            work(budget, 1)?;
            if candidate.node_id == *self.clause()
                && candidate.role == clock.occurrence().role
                && candidate.ordinal == clock.occurrence().ordinal
            {
                entry = Some(candidate);
                break;
            }
        }
        let Some(entry) = entry else {
            return Err(unavailable(self.clause(), budget));
        };
        let occurrence = encoded(entry, budget)?;
        // The clause profile: its one law joined to the lock's selection row.
        work(budget, 1)?;
        let law = match package.term(self.clause()) {
            Some(crate::CheckedTerm::Application { operation, .. }) => {
                operation.law_definitions().ok().and_then(<[_]>::first)
            }
            _ => None,
        };
        let Some(law) = law else {
            return Err(unavailable(self.clause(), budget));
        };
        let mut selection = None;
        for candidate in &package.lock().profile_selections {
            work(budget, 1)?;
            if candidate.role == CheckedSelectionRole::TemporalProfile
                && candidate.definition == *law
            {
                selection = Some(candidate);
                break;
            }
        }
        let Some(selection) = selection else {
            return Err(unavailable(self.clause(), budget));
        };
        let profile = encoded(&Profile(selection), budget)?;
        // The subject: one declaration row of the clause's model.
        let mut found = None;
        let mut count = 0_u64;
        for row in rows.declarations {
            work(budget, 1)?;
            if row.structural_node == *model {
                count += 1;
                found = Some(&row.exact_identity);
            }
        }
        let subject = match (count, found) {
            (1, Some(SelectedExactIdentity::Record(key))) => {
                SubjectText::Record(node_identity_text(key, budget)?)
            }
            (1, Some(SelectedExactIdentity::Object(effective))) => {
                SubjectText::Object(encoded(&Effective(effective), budget)?)
            }
            _ => return Err(unavailable(model, budget)),
        };
        // The unit: exactly one Declared-domain row, among declarations and source units.
        let mut found = None;
        let mut count = 0_u64;
        for row in rows.declarations {
            work(budget, 1)?;
            if row.structural_node == *unit {
                if let SelectedExactIdentity::DeclaredUnit(id) = &row.exact_identity {
                    count += 1;
                    found = Some(id);
                } else {
                    count += 1;
                }
            }
        }
        for row in rows.source_units {
            work(budget, 1)?;
            if row.structural_node == *unit {
                count += 1;
                found = Some(&row.unit_id);
            }
        }
        let unit_bytes = match (count, found) {
            (1, Some(UnitId::Declared(key))) => key,
            _ => return Err(unavailable(unit, budget)),
        };
        let unit_text = node_identity_text(unit_bytes, budget)?;
        let unit_text = unit_text.as_str();
        // The clock-binding value.
        budget.set_locus_form(CLOCK_FORM);
        work(budget, 1)?;
        let Some(admitted) = admitted_time_source(package, source) else {
            return Err(unavailable(source, budget));
        };
        let (model_name, tick) = match admitted {
            AdmittedTimeSource::Dense => (declared_name(package, model, budget)?, None),
            AdmittedTimeSource::Tick { period } => {
                work(budget, 1)?;
                let Some((source_model, operation)) = tick_source_references(package, source)
                else {
                    return Err(unavailable(source, budget));
                };
                let model_name = declared_name(package, source_model, budget)?;
                let operation = declared_name(package, operation, budget)?;
                let (numerator, denominator) = period.split_once('/').unwrap_or((period, "1"));
                (model_name, Some((operation, numerator, denominator)))
            }
        };
        let clock_binding = encoded(
            &Binding {
                profile: selection,
                model: model_name.as_ref(),
                tick: tick.as_ref().map(|(operation, numerator, denominator)| {
                    (operation.as_ref(), *numerator, *denominator)
                }),
                unit: unit_text,
            },
            budget,
        )?;
        let Some(clause_key) = package
            .node_with_position(self.clause())
            .and_then(|(position, _)| package.structural_key_at(position))
        else {
            return Err(unavailable(self.clause(), budget));
        };
        Ok(SelectedMonitorLayoutContext {
            root_key: self.structural_key(),
            entry_keys,
            clause_key,
            values: StorageBox::admitted(
                LayoutValues {
                    package_lock,
                    occurrence,
                    profile,
                    subject,
                    clock_binding,
                },
                budget.bounds(),
                budget.storage(),
            )
            .map_err(|stop| stopped(budget, stop))?,
        })
    }

    pub(super) fn layout_context_bounded(
        &self,
        rows: &SelectedMonitorClosureRows<'_>,
        clock: &CheckedMonitorClockRead<'a>,
        _index: usize,
        bounds: &Bounds,
        storage_budget: &filament_exact::StorageBudget,
    ) -> Result<SelectedMonitorLayoutContext<'a>, SelectedMonitorTypeClosureBoundedError> {
        bounds
            .poll()
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        let CheckedMonitorClock::ModelTime {
            model,
            source,
            unit,
            ..
        } = clock.clock()
        else {
            return Err(layout_unavailable_bounded(
                self.clause(),
                bounds,
                storage_budget,
            ));
        };
        let package = self.package;
        let entry_keys = [
            self.init().structural_key(),
            self.on_event().structural_key(),
            self.on_watermark().structural_key(),
            self.on_gap().structural_key(),
        ];
        let package_lock = encoded_bounded(package.lock(), bounds, storage_budget)?;
        let mut entry = None;
        for candidate in package.source_map() {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            if candidate.node_id == *self.clause()
                && candidate.role == clock.occurrence().role
                && candidate.ordinal == clock.occurrence().ordinal
            {
                entry = Some(candidate);
                break;
            }
        }
        let Some(entry) = entry else {
            return Err(layout_unavailable_bounded(
                self.clause(),
                bounds,
                storage_budget,
            ));
        };
        let occurrence = encoded_bounded(entry, bounds, storage_budget)?;
        bounds
            .poll()
            .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        let law = match package.term(self.clause()) {
            Some(crate::CheckedTerm::Application { operation, .. }) => {
                operation.law_definitions().ok().and_then(<[_]>::first)
            }
            _ => None,
        };
        let Some(law) = law else {
            return Err(layout_unavailable_bounded(
                self.clause(),
                bounds,
                storage_budget,
            ));
        };
        let mut selection = None;
        for candidate in &package.lock().profile_selections {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            if candidate.role == CheckedSelectionRole::TemporalProfile
                && candidate.definition == *law
            {
                selection = Some(candidate);
                break;
            }
        }
        let Some(selection) = selection else {
            return Err(layout_unavailable_bounded(
                self.clause(),
                bounds,
                storage_budget,
            ));
        };
        let profile = encoded_bounded(&Profile(selection), bounds, storage_budget)?;
        let mut found = None;
        let mut count = 0_u64;
        for row in rows.declarations {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            if row.structural_node == *model {
                count = count.saturating_add(1);
                found = Some(&row.exact_identity);
            }
        }
        let subject = match (count, found) {
            (1, Some(SelectedExactIdentity::Record(key))) => {
                SubjectText::Record(node_identity_text_bounded(key, bounds, storage_budget)?)
            }
            (1, Some(SelectedExactIdentity::Object(effective))) => SubjectText::Object(
                encoded_bounded(&Effective(effective), bounds, storage_budget)?,
            ),
            _ => return Err(layout_unavailable_bounded(model, bounds, storage_budget)),
        };
        let mut found = None;
        let mut count = 0_u64;
        for row in rows.declarations {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            if row.structural_node == *unit {
                count = count.saturating_add(1);
                if let SelectedExactIdentity::DeclaredUnit(id) = &row.exact_identity {
                    found = Some(id);
                }
            }
        }
        for row in rows.source_units {
            bounds
                .poll()
                .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
            if row.structural_node == *unit {
                count = count.saturating_add(1);
                found = Some(&row.unit_id);
            }
        }
        let unit_bytes = match (count, found) {
            (1, Some(UnitId::Declared(key))) => key,
            _ => return Err(layout_unavailable_bounded(unit, bounds, storage_budget)),
        };
        let unit_text = node_identity_text_bounded(unit_bytes, bounds, storage_budget)?;
        let Some(admitted) = admitted_time_source(package, source) else {
            return Err(layout_unavailable_bounded(source, bounds, storage_budget));
        };
        let (model_name, tick) = match admitted {
            AdmittedTimeSource::Dense => (
                declared_name_bounded(package, model, bounds, storage_budget)?,
                None,
            ),
            AdmittedTimeSource::Tick { period } => {
                bounds
                    .poll()
                    .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
                let Some((source_model, operation)) = tick_source_references(package, source)
                else {
                    return Err(layout_unavailable_bounded(source, bounds, storage_budget));
                };
                let model_name =
                    declared_name_bounded(package, source_model, bounds, storage_budget)?;
                let operation = declared_name_bounded(package, operation, bounds, storage_budget)?;
                let (numerator, denominator) = period.split_once('/').unwrap_or((period, "1"));
                (model_name, Some((operation, numerator, denominator)))
            }
        };
        let clock_binding = encoded_bounded(
            &Binding {
                profile: selection,
                model: model_name.as_ref(),
                tick: tick.as_ref().map(|(operation, numerator, denominator)| {
                    (operation.as_ref(), *numerator, *denominator)
                }),
                unit: unit_text.as_str(),
            },
            bounds,
            storage_budget,
        )?;
        let Some(clause_key) = package
            .node_with_position(self.clause())
            .and_then(|(position, _)| package.structural_key_at(position))
        else {
            return Err(layout_unavailable_bounded(
                self.clause(),
                bounds,
                storage_budget,
            ));
        };
        let values = StorageBox::admitted(
            LayoutValues {
                package_lock,
                occurrence,
                profile,
                subject,
                clock_binding,
            },
            bounds,
            storage_budget,
        )
        .map_err(SelectedMonitorTypeClosureBoundedError::Stopped)?;
        Ok(SelectedMonitorLayoutContext {
            root_key: self.structural_key(),
            entry_keys,
            clause_key,
            values,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CheckedPackageEvidence, CheckedPackageReadLimits, CheckedPackageV2};
    use ix_trace_rs::trace;

    fn selection() -> CheckedSelection {
        CheckedSelection {
            role: CheckedSelectionRole::TemporalProfile,
            definition: crate::CheckedArtifactRef {
                authority: "agent-ix".into(),
                identity: "filament.temporal.timed/v1".into(),
            },
        }
    }

    const PROFILE: &str = r#"{"authority":"agent-ix","identity":"filament.temporal.timed/v1","role":"temporal_profile"}"#;

    fn bytes(value: &impl Encode) -> String {
        let mut out = Vec::new();
        filament_canonical::encode(&mut out, value, filament_canonical::Limits::new(u64::MAX))
            .unwrap();
        String::from_utf8(out).unwrap()
    }

    #[trace("TC-471", "FR-361-AC-3")]
    #[test]
    fn the_clock_binding_has_exactly_the_specified_members_and_each_change_alters_it() {
        let selection = selection();
        let tick = |model, operation, numerator, denominator, unit| Binding {
            profile: &selection,
            model,
            tick: Some((operation, numerator, denominator)),
            unit,
        };
        let base = bytes(&tick("m.M", "m.M.op", "2", "1", "u"));
        assert_eq!(
            base,
            format!(
                r#"{{"binding_kind":"model-time","period":{{"denominator":"1","numerator":"2"}},"selected_profile_identity":{PROFILE},"sequence_authority":"step-order","time_source":{{"kind":"tick","model":"m.M","operation":"m.M.op"}},"unit":"u"}}"#
            )
        );
        for changed in [
            tick("m.N", "m.M.op", "2", "1", "u"),
            tick("m.M", "m.M.other", "2", "1", "u"),
            tick("m.M", "m.M.op", "3", "1", "u"),
            tick("m.M", "m.M.op", "2", "2", "u"),
            tick("m.M", "m.M.op", "2", "1", "v"),
        ] {
            assert_ne!(bytes(&changed), base);
        }
        let dense = Binding {
            profile: &selection,
            model: "m.M",
            tick: None,
            unit: "u",
        };
        assert_ne!(bytes(&dense), base);
        let mut other = selection.clone();
        other.definition.identity = "filament.temporal.other/v1".into();
        let changed = Binding {
            profile: &other,
            model: "m.M",
            tick: None,
            unit: "u",
        };
        assert_ne!(bytes(&changed), bytes(&dense));
    }

    #[trace("TC-471", "FR-361-AC-3")]
    #[test]
    fn the_genuine_tick_source_names_its_model_operation_and_period() {
        let mut evidence = CheckedPackageEvidence::new();
        evidence.support_feature("filament.value.complete/v1");
        evidence
            .insert_domain_package_document(
                "example/config-version",
                include_bytes!(
                    "../../../../../../tests/fixtures/fold-binders/config-version-domain.json"
                )
                .to_vec(),
            )
            .unwrap();
        let limits = CheckedPackageReadLimits {
            bytes: 1 << 26,
            nodes: 1_000_000,
            edges: 10_000_000,
            occurrences: 10_000_000,
            diagnostics: 10_000,
            work: 1_000_000_000,
        };
        let crate::CheckedPackageV2ReadResult::Admitted(package) = CheckedPackageV2::read(
            &super::super::genuine_bytes_under_current_rules(include_bytes!(
                "../../../../../../tests/fixtures/fold-binders/monitor-base.json"
            )),
            limits,
            &evidence,
        ) else {
            panic!("the genuine monitor package admits");
        };
        let source = package
            .graph()
            .nodes()
            .find(|node| node.semantic_form().as_ref() == "time_source")
            .expect("genuine time source")
            .node_id
            .clone();
        let Some(AdmittedTimeSource::Tick { period }) = admitted_time_source(&package, &source)
        else {
            panic!("the genuine source is a tick source");
        };
        assert_eq!(period.split_once('/'), Some(("2", "1")));
        let (model, operation) = tick_source_references(&package, &source).unwrap();
        let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
        assert_eq!(
            declared_name(&package, model, &mut budget)
                .unwrap()
                .as_ref(),
            "ix://example/config-version/ConfigVersion"
        );
        let operation = declared_name(&package, operation, &mut budget).unwrap();
        assert!(
            operation.as_ref() == "attemptUpdate",
            "the operation's own identity: {}",
            operation.as_ref(),
        );
    }
}
