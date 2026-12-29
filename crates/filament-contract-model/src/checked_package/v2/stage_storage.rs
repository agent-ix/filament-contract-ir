// SPDX-License-Identifier: AGPL-3.0-or-later
//! Leased heap requests of the stages that follow the graph: source map,
//! equivalence, extension, capabilities, diagnostics, operation effects and
//! checked-term data, and the owned diagnostics those stages build.
//!
//! Implements: FR-038 strict read storage (stages `SourceMap` to
//! `CheckedTermData`), FR-358.
//!
//! Every request reserves live storage from the read's allocation group at
//! `PackageRead(stage, index)` before it is made, with the size of the whole
//! block requested. Scratch releases its lease when it drops; retained data
//! moves its lease to the published package.
//!
//! A pointer is never built before its storage is reserved: a site names its
//! position as borrowed [`Step`]s, the exact byte length of the pointer is
//! counted from them and reserved, and only then is a block of exactly that
//! length requested.

use super::ReadContext;
use super::native_join_budget::{NativeJoinLocus, NativeJoinLocusSource, PackageReadStage};
use crate::checked_package::common::{Step, Trail, ValidationFailure};
use crate::checked_package::shared::{
    CheckedNodeId, CheckedNodePathSegment, CheckedPackageIncomplete, CheckedPackageLimit,
    CheckedPackageRefusal, CheckedPackageRefusalCause, CheckedPackageRefusalCode,
    CheckedPackageRefusalLocation, JsonPointer, push_index, push_key,
};
use filament_exact::{Needed, PhysicalStop, Stop, StorageLease};
use std::mem::size_of;

/// The locus form of an owned refusal or `incomplete` diagnostic.
const DIAGNOSTIC_FORM: &str = "diagnostic";

/// A position in the package as borrowed RFC 6901 steps, held on the stack.
#[derive(Clone, Copy, Debug)]
pub(super) struct Path<'a> {
    steps: [Step<'a>; Path::CAPACITY],
    len: usize,
}

impl<'a> Path<'a> {
    /// A bounded path for closed shapes; recursively nested inputs use Trail.
    const CAPACITY: usize = 20;

    /// The document root.
    pub(super) const fn root() -> Self {
        Self {
            steps: [Step::Index(0); Self::CAPACITY],
            len: 0,
        }
    }

    /// The holder of a graph path, inspected as typed steps without building
    /// or parsing an owned diagnostic pointer.
    pub(super) fn graph_node_index(&self) -> Option<usize> {
        match self.steps() {
            [
                Step::Key("semantic_graph"),
                Step::Key("nodes"),
                Step::Index(index),
                ..,
            ] => Some(*index),
            _ => None,
        }
    }

    /// This position one object member below.
    pub(super) fn key(mut self, key: &'a str) -> Self {
        self.steps[self.len] = Step::Key(key);
        self.len += 1;
        self
    }

    /// This position one array element below.
    pub(super) fn index(mut self, index: usize) -> Self {
        self.steps[self.len] = Step::Index(index);
        self.len += 1;
        self
    }

    pub(super) fn steps(&self) -> &[Step<'a>] {
        &self.steps[..self.len]
    }

    /// The exact byte length of the pointer to this position.
    pub(super) fn pointer_len(&self) -> usize {
        self.steps()
            .iter()
            .fold(0_usize, |total, step| total.saturating_add(step_len(step)))
    }

    /// The pointer, in a block of exactly its length. The caller has charged
    /// [`Self::pointer_len`] first.
    pub(super) fn build(&self) -> JsonPointer {
        let length = self.pointer_len();
        let mut text = String::with_capacity(length);
        for step in self.steps() {
            match step {
                Step::Key(key) => push_key(&mut text, key),
                Step::Index(index) => push_index(&mut text, *index),
            }
        }
        debug_assert_eq!(text.capacity(), length);
        JsonPointer::from_escaped(text)
    }

    pub(super) fn build_bounded(
        &self,
        bounds: &filament_exact::Bounds,
        owner: &filament_exact::StorageBudget,
    ) -> Result<JsonPointer, Stop> {
        let length = self.pointer_len();
        super::native_join_storage::check_text_bytes(bounds, length)?;
        let lease = owner.reserve(length as u64)?;
        let mut text = String::new();
        text.try_reserve_exact(length).map_err(|_| {
            Stop::Physical(PhysicalStop::Allocation {
                requested_bytes: length,
            })
        })?;
        for step in self.steps() {
            bounds.poll()?;
            match step {
                Step::Key(key) => push_key(&mut text, key),
                Step::Index(index) => push_index(&mut text, *index),
            }
        }
        JsonPointer::from_admitted_escaped(text, lease, bounds, owner)
    }
}

fn decimal_digits(mut value: usize) -> usize {
    let mut digits = 1;
    while value >= 10 {
        value /= 10;
        digits += 1;
    }
    digits
}

/// The byte length of one step's reference token, its `/` included.
fn step_len(step: &Step<'_>) -> usize {
    match step {
        Step::Key(key) => key.chars().fold(1_usize, |length, character| {
            length.saturating_add(match character {
                '~' | '/' => 2,
                other => other.len_utf8(),
            })
        }),
        Step::Index(index) => 1 + decimal_digits(*index),
    }
}

/// Writes `step`'s token into `buffer`, which is exactly [`step_len`] bytes.
fn write_step(step: &Step<'_>, buffer: &mut [u8]) {
    let Some((slash, rest)) = buffer.split_first_mut() else {
        return;
    };
    *slash = b'/';
    match step {
        Step::Key(key) => {
            let mut at = 0;
            for character in key.chars() {
                let mut encoded = [0_u8; 4];
                let bytes: &[u8] = match character {
                    '~' => b"~0",
                    '/' => b"~1",
                    other => other.encode_utf8(&mut encoded).as_bytes(),
                };
                if let Some(slot) = rest.get_mut(at..at + bytes.len()) {
                    slot.copy_from_slice(bytes);
                }
                at += bytes.len();
            }
        }
        Step::Index(index) => {
            let mut value = *index;
            for slot in rest.iter_mut().rev() {
                *slot = b'0' + (value % 10) as u8;
                value /= 10;
            }
        }
    }
}

/// The exact byte length of the pointer to `trail`, counted along its chain
/// without allocating.
fn trail_pointer_len(trail: &Trail<'_>) -> usize {
    let mut total = 0_usize;
    let mut current = trail;
    loop {
        match current {
            Trail::Base(steps) => {
                return steps
                    .iter()
                    .fold(total, |sum, step| sum.saturating_add(step_len(step)));
            }
            Trail::Child(parent, step) => {
                total = total.saturating_add(step_len(step));
                current = parent;
            }
        }
    }
}

/// The pointer to `trail` in one block of exactly [`trail_pointer_len`] bytes.
/// The block is filled from its end, the chain being read leaf first.
fn build_trail_pointer(trail: &Trail<'_>) -> JsonPointer {
    let length = trail_pointer_len(trail);
    let mut bytes = vec![0_u8; length];
    let mut end = length;
    let mut current = trail;
    loop {
        match current {
            Trail::Base(steps) => {
                for step in steps.iter().rev() {
                    let token = step_len(step);
                    end = end.saturating_sub(token);
                    if let Some(block) = bytes.get_mut(end..end + token) {
                        write_step(step, block);
                    }
                }
                break;
            }
            Trail::Child(parent, step) => {
                let token = step_len(step);
                end = end.saturating_sub(token);
                if let Some(block) = bytes.get_mut(end..end + token) {
                    write_step(step, block);
                }
                current = parent;
            }
        }
    }
    JsonPointer::from_escaped(String::from_utf8(bytes).unwrap_or_default())
}

/// A position a charge or a refusal names: a fixed path, or a chain of borrowed
/// steps of any depth.
// A position is built on the stack at the moment a diagnostic is reserved;
// boxing the stack path would be a heap request of its own.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Copy, Debug)]
pub(super) enum Position<'a> {
    Path(Path<'a>),
    Trail(Trail<'a>),
    /// A path already recorded during the charged reference walk.
    Recorded(&'a JsonPointer),
}

impl<'a> From<Path<'a>> for Position<'a> {
    fn from(path: Path<'a>) -> Self {
        Self::Path(path)
    }
}

impl<'a> From<Trail<'a>> for Position<'a> {
    fn from(trail: Trail<'a>) -> Self {
        Self::Trail(trail)
    }
}

impl Position<'_> {
    /// The exact byte length of the pointer to this position.
    pub(super) fn pointer_len(&self) -> usize {
        match self {
            Self::Path(path) => path.pointer_len(),
            Self::Trail(trail) => trail_pointer_len(trail),
            Self::Recorded(pointer) => pointer.as_str().len(),
        }
    }

    /// The pointer, in a block of exactly its length. The caller has charged
    /// [`Self::pointer_len`] first.
    pub(super) fn build(&self) -> JsonPointer {
        match self {
            Self::Path(path) => path.build(),
            Self::Trail(trail) => build_trail_pointer(trail),
            Self::Recorded(pointer) => (*pointer).clone(),
        }
    }
}

/// Where a stage's next request is charged: its locus and the position of the
/// value being read, which a denied request reports.
#[derive(Clone, Copy, Debug)]
pub(super) struct Site<'a> {
    pub(super) stage: PackageReadStage,
    pub(super) index: usize,
    pub(super) form: &'static str,
    pub(super) at: Position<'a>,
}

impl<'a> Site<'a> {
    pub(super) fn new(
        stage: PackageReadStage,
        index: usize,
        form: &'static str,
        at: impl Into<Position<'a>>,
    ) -> Self {
        Self {
            stage,
            index,
            form,
            at: at.into(),
        }
    }

    pub(super) fn locus(&self, form: &'static str) -> NativeJoinLocus {
        NativeJoinLocus {
            source: NativeJoinLocusSource::PackageRead(self.stage, self.index),
            form,
        }
    }
}

/// The context behind a read context.
fn budget<'m, 'b>(cx: &'m mut ReadContext<'b>) -> &'m mut ReadContext<'b> {
    cx
}

/// The failure of a request of `bytes` that the allocator could not provide.
pub(super) fn unavailable(bytes: usize) -> ValidationFailure {
    ValidationFailure::Stopped(Stop::Physical(PhysicalStop::Allocation {
        requested_bytes: bytes,
    }))
}

/// Admits `bytes` of heap at `site` before it is requested.
pub(super) fn reserve(
    cx: &mut ReadContext<'_>,
    site: &Site<'_>,
    bytes: usize,
) -> Result<(), ValidationFailure> {
    if bytes == 0 {
        return Ok(());
    }
    let budget = budget(cx);
    let previous = budget.active_locus();
    budget.set_active_locus(Some(site.locus(site.form)));
    let admitted = budget.reserve_read(bytes as u128);
    budget.set_active_locus(previous);
    if admitted {
        Ok(())
    } else {
        Err(super::read_charge::ReadStorage::denial(budget))
    }
}

/// Admits `count` items of `T` before a block for them is requested.
pub(super) fn reserve_items<T>(
    cx: &mut ReadContext<'_>,
    site: &Site<'_>,
    count: usize,
) -> Result<(), ValidationFailure> {
    reserve(cx, site, count.saturating_mul(size_of::<T>()))
}

/// An empty vector with room for exactly `capacity` items, charged first.
/// The vector owns the lease of its block and returns it when dropped.
pub(super) fn vec<T>(
    cx: &mut ReadContext<'_>,
    site: &Site<'_>,
    capacity: usize,
) -> Result<ScratchVec<T>, ValidationFailure> {
    scratch_vec(cx, site, capacity)
}

/// A reader table that owns the lease of its backing block. The lease
/// follows the block as the read context grows it and is returned to the
/// caller's storage owner when the table is dropped, so row-local scratch
/// holds storage only while it is live.
#[derive(Debug)]
pub(super) struct ScratchVec<T> {
    items: Vec<T>,
    _lease: Option<StorageLease>,
}

impl<T: PartialEq> PartialEq for ScratchVec<T> {
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items
    }
}

impl<T: Eq> Eq for ScratchVec<T> {}

impl<T: PartialEq> PartialEq<Vec<T>> for ScratchVec<T> {
    fn eq(&self, other: &Vec<T>) -> bool {
        self.items == *other
    }
}

impl<T> std::ops::Deref for ScratchVec<T> {
    type Target = Vec<T>;
    fn deref(&self) -> &Vec<T> {
        &self.items
    }
}

impl<T> std::ops::DerefMut for ScratchVec<T> {
    fn deref_mut(&mut self) -> &mut Vec<T> {
        &mut self.items
    }
}

impl<T> AsRef<[T]> for ScratchVec<T> {
    fn as_ref(&self) -> &[T] {
        &self.items
    }
}

/// A vector whose block is charged to the read's retained storage elsewhere.
impl<T> From<Vec<T>> for ScratchVec<T> {
    fn from(items: Vec<T>) -> Self {
        Self {
            items,
            _lease: None,
        }
    }
}

impl<T> Default for ScratchVec<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            _lease: None,
        }
    }
}

impl<'a, T> IntoIterator for &'a ScratchVec<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

pub(super) struct ScratchIntoIter<T> {
    items: std::vec::IntoIter<T>,
    _lease: Option<StorageLease>,
}

impl<T> Iterator for ScratchIntoIter<T> {
    type Item = T;
    fn next(&mut self) -> Option<T> {
        self.items.next()
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.items.size_hint()
    }
}

impl<T> DoubleEndedIterator for ScratchIntoIter<T> {
    fn next_back(&mut self) -> Option<T> {
        self.items.next_back()
    }
}

impl<T> ExactSizeIterator for ScratchIntoIter<T> {}
impl<T> std::iter::FusedIterator for ScratchIntoIter<T> {}

impl<T> IntoIterator for ScratchVec<T> {
    type Item = T;
    type IntoIter = ScratchIntoIter<T>;
    fn into_iter(self) -> Self::IntoIter {
        ScratchIntoIter {
            items: self.items.into_iter(),
            _lease: self._lease,
        }
    }
}

impl<T> ScratchVec<T> {
    pub(super) fn leased(items: Vec<T>, lease: StorageLease) -> Self {
        Self {
            items,
            _lease: Some(lease),
        }
    }

    pub(super) fn into_parts(self) -> (Vec<T>, Option<StorageLease>) {
        (self.items, self._lease)
    }

    /// The vector and the lease of its block, for growth by the read context.
    pub(super) fn parts_mut(&mut self) -> (&mut Vec<T>, &mut Option<StorageLease>) {
        (&mut self.items, &mut self._lease)
    }

    /// Appends `item` within the reserved block; growth goes through the
    /// read context, which reserves the larger block first.
    pub(super) fn push(&mut self, item: T) {
        debug_assert!(
            self.items.len() < self.items.capacity(),
            "reader scratch was sized before use"
        );
        self.items.push(item);
    }
}

pub(super) fn scratch_vec<T>(
    cx: &mut ReadContext<'_>,
    site: &Site<'_>,
    capacity: usize,
) -> Result<ScratchVec<T>, ValidationFailure> {
    let bytes = std::alloc::Layout::array::<T>(capacity)
        .map_err(|_| {
            ValidationFailure::Stopped(Stop::Physical(PhysicalStop::Capacity {
                requested: Needed::from_size(
                    (capacity as u128).saturating_mul(size_of::<T>() as u128),
                ),
            }))
        })?
        .size();
    reserve(cx, site, bytes)?;
    let lease = Some(cx.take_read_allocation(bytes as u64));
    let mut items = Vec::new();
    items.try_reserve_exact(capacity).map_err(|_| {
        ValidationFailure::Stopped(Stop::Physical(PhysicalStop::Allocation {
            requested_bytes: bytes,
        }))
    })?;
    Ok(ScratchVec {
        items,
        _lease: lease,
    })
}

/// The position of the first of `keys` that repeats an earlier one, found on a
/// sorted table of exactly `keys.len()` entries charged at `site` first.
pub(super) fn first_repeat<K: Ord>(
    cx: &mut ReadContext<'_>,
    site: &Site<'_>,
    keys: impl ExactSizeIterator<Item = K>,
) -> Result<Option<usize>, ValidationFailure> {
    let mut table: ScratchVec<(K, usize)> = scratch_vec(cx, site, keys.len())?;
    table.extend(keys.enumerate().map(|(position, key)| (key, position)));
    table.sort_unstable();
    Ok(table
        .windows(2)
        .filter(|pair| pair[0].0 == pair[1].0)
        .map(|pair| pair[1].1)
        .min())
}

/// Polls the caller's execution bounds at a validation step. The historical
/// work count and site are retained at call sites for phase context only; they
/// do not debit the public edge allowance or create a synthetic refusal.
pub(super) fn work(
    cx: &mut ReadContext<'_>,
    site: &Site<'_>,
    work: u64,
) -> Result<(), ValidationFailure> {
    let context = budget(cx);
    let previous = context.active_locus();
    context.set_active_locus(Some(site.locus(site.form)));
    let charged = cx.charge(work, || site.at.build());
    budget(cx).set_active_locus(previous);
    charged
}

/// Reserves the owned diagnostic of an outcome: `bytes` at `site`, form
/// `"diagnostic"`. A refusal is the read's stop.
fn diagnostic(
    cx: &mut ReadContext<'_>,
    site: &Site<'_>,
    bytes: usize,
) -> Result<(), ValidationFailure> {
    let budget = budget(cx);
    let previous = budget.active_locus();
    budget.set_active_locus(Some(site.locus(DIAGNOSTIC_FORM)));
    let admitted = budget.reserve_read(bytes as u128);
    budget.set_active_locus(previous);
    if admitted {
        Ok(())
    } else {
        Err(super::read_charge::ReadStorage::denial(budget))
    }
}

/// The heap a clone of `id` requests: its path. Its texts and children are
/// shared by reference and request nothing.
pub(super) fn node_id_clone_bytes(id: &CheckedNodeId) -> usize {
    id.path
        .len()
        .saturating_mul(size_of::<CheckedNodePathSegment>())
}

/// The canonical writer's reservation, charged to a read context at one site. A
/// denial leaves its failure here for the caller.
pub(super) struct WriterCharges<'a, 'm, 'b> {
    cx: &'a mut ReadContext<'b>,
    site: Site<'m>,
    pub(super) failure: Option<ValidationFailure>,
}

impl<'a, 'm, 'b> WriterCharges<'a, 'm, 'b> {
    pub(super) fn new(cx: &'a mut ReadContext<'b>, site: Site<'m>) -> Self {
        Self {
            cx,
            site,
            failure: None,
        }
    }
}

impl filament_canonical::Reservation for WriterCharges<'_, '_, '_> {
    fn reserve(&mut self, bytes: usize) -> Result<(), filament_canonical::ReservationDenied> {
        match reserve(self.cx, &self.site, bytes) {
            Ok(()) => Ok(()),
            Err(failure) => {
                self.failure = Some(failure);
                Err(filament_canonical::ReservationDenied)
            }
        }
    }
}

/// A canonical sink that keeps nothing and counts what it is given.
#[derive(Default)]
pub(super) struct CountingSink(pub(super) usize);

impl filament_canonical::Sink for CountingSink {
    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), filament_canonical::Error> {
        self.0 = self.0.saturating_add(bytes.len());
        Ok(())
    }
}

/// What a refusal is about.
#[derive(Clone, Copy)]
pub(super) struct Refusal<'a> {
    pub(super) code: CheckedPackageRefusalCode,
    pub(super) cause: Option<CheckedPackageRefusalCause>,
    pub(super) path: Position<'a>,
    /// The node a refusal is located at; its clone is part of the diagnostic.
    pub(super) locus: Option<&'a CheckedNodeId>,
    /// Heap the caller adds to the outcome after it is admitted (a detail).
    pub(super) extra: usize,
    /// The refusal of an extension node whose selected definition is not held,
    /// which carries its pointer twice.
    pub(super) unheld_definition: bool,
    /// The package-document position the refusal also names.
    pub(super) document_pointer: Option<Position<'a>>,
}

impl<'a> Refusal<'a> {
    pub(super) fn new(code: CheckedPackageRefusalCode, path: impl Into<Position<'a>>) -> Self {
        Self {
            code,
            cause: None,
            path: path.into(),
            locus: None,
            extra: 0,
            unheld_definition: false,
            document_pointer: None,
        }
    }

    /// Also names the package-document position `pointer`.
    pub(super) fn in_document(mut self, pointer: impl Into<Position<'a>>) -> Self {
        self.document_pointer = Some(pointer.into());
        self
    }

    /// The `unknown_required_capability` refusal of the extension node `locus`
    /// whose selected definition is not held, at `path`.
    pub(super) fn unheld_definition(
        path: impl Into<Position<'a>>,
        locus: &'a CheckedNodeId,
    ) -> Self {
        let mut refusal = Self::new(CheckedPackageRefusalCode::UnknownRequiredCapability, path);
        refusal.locus = Some(locus);
        refusal.unheld_definition = true;
        refusal
    }

    /// Adds `bytes` of heap the caller builds into the outcome.
    pub(super) fn with_extra(mut self, bytes: usize) -> Self {
        self.extra = self.extra.saturating_add(bytes);
        self
    }

    pub(super) fn because(mut self, cause: CheckedPackageRefusalCause) -> Self {
        self.cause = Some(cause);
        self
    }

    pub(super) fn at_node(mut self, locus: &'a CheckedNodeId) -> Self {
        self.locus = Some(locus);
        self
    }

    /// The heap the refusal owns: the boxed record, its one location, the
    /// pointer and the located node's clone.
    pub(super) fn bytes(&self) -> usize {
        size_of::<CheckedPackageRefusal>()
            .saturating_add(size_of::<CheckedPackageRefusalLocation>())
            .saturating_add(self.path.pointer_len())
            .saturating_add(if self.unheld_definition {
                self.path.pointer_len()
            } else {
                0
            })
            .saturating_add(self.locus.map_or(0, node_id_clone_bytes))
            .saturating_add(
                self.document_pointer
                    .map_or(0, |pointer| pointer.pointer_len()),
            )
            .saturating_add(self.extra)
    }

    /// Builds only after the caller has admitted the complete diagnostic.
    pub(super) fn build(self) -> ValidationFailure {
        let path = self.path.build();
        if let (true, Some(locus)) = (self.unheld_definition, self.locus) {
            return ValidationFailure::unknown_extension_definition(path, locus.clone());
        }
        let mut failure = match (self.cause, self.locus) {
            (cause, Some(locus)) => {
                ValidationFailure::refused_at(self.code, path, cause, locus.clone())
            }
            (Some(cause), None) => ValidationFailure::refused_because(self.code, path, cause),
            (None, None) => ValidationFailure::refused(self.code, path),
        };
        if let (ValidationFailure::Refused(refusal), Some(pointer)) =
            (&mut failure, self.document_pointer)
        {
            refusal.building_mut().document_pointer = Some(pointer.build());
        }
        failure
    }
}

/// The refusal, its owned diagnostic charged to the budget before any of it is
/// built.
pub(super) fn refuse(
    cx: &mut ReadContext<'_>,
    site: &Site<'_>,
    refusal: Refusal<'_>,
) -> ValidationFailure {
    let bytes = refusal.bytes();
    let wrapper = match CheckedPackageRefusal::building_storage_bytes() {
        Ok(bytes) => bytes as usize,
        Err(stop) => return ValidationFailure::Stopped(stop),
    };
    let Some(total) = bytes.checked_add(wrapper) else {
        return ValidationFailure::Stopped(Stop::Physical(PhysicalStop::Capacity {
            requested: Needed::from_size((bytes as u128).saturating_add(wrapper as u128)),
        }));
    };
    if let Err(stop) = diagnostic(cx, site, total) {
        return stop;
    }
    let lease = cx.take_read_allocation(total as u64);
    refusal
        .build()
        .retain_building_storage(lease)
        .unwrap_or_else(ValidationFailure::Stopped)
}

/// A refusal whose caller owns only a temporary comparison reservation and
/// explicitly releases that reservation before returning its diagnostic.
pub(super) fn refuse_temporary(
    cx: &mut ReadContext<'_>,
    site: &Site<'_>,
    refusal: Refusal<'_>,
) -> ValidationFailure {
    if let Err(stop) = diagnostic(cx, site, refusal.bytes()) {
        return stop;
    }
    refusal.build()
}

/// Builds an owned refusal after directly reserving its diagnostic under the
/// caller's kernel bounds and storage owner.
pub(super) fn refuse_bounded(
    bounds: &filament_exact::Bounds,
    storage: &filament_exact::StorageBudget,
    refusal: Refusal<'_>,
) -> ValidationFailure {
    if let Err(stop) = bounds.poll() {
        return ValidationFailure::Stopped(stop);
    }
    let wrapper = match CheckedPackageRefusal::building_storage_bytes() {
        Ok(bytes) => bytes as usize,
        Err(stop) => return ValidationFailure::Stopped(stop),
    };
    let requested_bytes = refusal.bytes();
    let Some(total_bytes) = requested_bytes.checked_add(wrapper) else {
        return ValidationFailure::Stopped(Stop::Physical(PhysicalStop::Allocation {
            requested_bytes,
        }));
    };
    let Ok(bytes) = u64::try_from(total_bytes) else {
        return ValidationFailure::Stopped(Stop::Physical(PhysicalStop::Allocation {
            requested_bytes: total_bytes,
        }));
    };
    match storage.reserve(bytes) {
        Ok(lease) => refusal
            .build()
            .retain_building_storage(lease)
            .unwrap_or_else(ValidationFailure::Stopped),
        Err(stop) => ValidationFailure::Stopped(stop),
    }
}

/// A walk's refusal, reserved through its existing caller-owned diagnostic sink
/// before the pointer, record, location or node clone is built.
pub(super) fn refuse_charged(
    cx: &dyn super::read_charge::ChargeAt,
    site: super::read_charge::Site,
    refusal: Refusal<'_>,
) -> ValidationFailure {
    let wrapper = match CheckedPackageRefusal::building_storage_bytes() {
        Ok(bytes) => bytes,
        Err(stop) => return ValidationFailure::Stopped(stop),
    };
    let total = refusal.bytes().saturating_add(wrapper as usize);
    if cx
        .charge(site.form(DIAGNOSTIC_FORM), total as u128)
        .is_err()
    {
        return cx.denial();
    }
    let Some(lease) = cx.take_storage(total as u64) else {
        return cx.denial();
    };
    refusal
        .build()
        .retain_building_storage(lease)
        .unwrap_or_else(ValidationFailure::Stopped)
}

/// The position of `/semantic_graph/nodes/{position}` on the stack.
pub(super) fn node_path(position: usize) -> Path<'static> {
    Path::root()
        .key("semantic_graph")
        .key("nodes")
        .index(position)
}

/// A refusal located at `node`, its whole owned diagnostic charged before any
/// of it is built.
pub(super) fn refuse_at<'a>(
    cx: &mut ReadContext<'_>,
    code: CheckedPackageRefusalCode,
    cause: Option<CheckedPackageRefusalCause>,
    at: impl Into<Position<'a>>,
    node: &'a CheckedNodeId,
) -> ValidationFailure {
    let at = at.into();
    let site = super::natural::site(cx, at);
    let mut refusal = Refusal::new(code, at).at_node(node);
    refusal.cause = cause;
    refuse(cx, &site, refusal)
}

/// A refusal about the value at `at`, not located at any node.
pub(super) fn refuse_unlocated<'a>(
    cx: &mut ReadContext<'_>,
    code: CheckedPackageRefusalCode,
    at: impl Into<Position<'a>>,
) -> ValidationFailure {
    let at = at.into();
    let site = super::natural::site(cx, at);
    refuse(cx, &site, Refusal::new(code, at))
}

/// Admits one visit at `at`; a denial reserves its pointer first.
pub(super) fn charge_at(cx: &mut ReadContext<'_>, at: Path<'_>) -> Result<(), ValidationFailure> {
    charge_amount_at(cx, at, 1)
}

/// Admits `amount` visits at `at`; a denial reserves its pointer first.
pub(super) fn charge_amount_at(
    cx: &mut ReadContext<'_>,
    at: Path<'_>,
    amount: u64,
) -> Result<(), ValidationFailure> {
    let site = super::natural::site(cx, at);
    super::natural::work_at(cx, site, amount)
}

/// Moves a pointer whose String buffer was already reserved by the canonical
/// reader. Only new record/location storage and an actual String-to-Box shrink
/// request are charged here; the original buffer is never charged twice.
pub(super) fn refuse_held_pointer(
    cx: &mut ReadContext<'_>,
    site: &Site<'_>,
    code: CheckedPackageRefusalCode,
    pointer: String,
) -> ValidationFailure {
    let shrink = if pointer.capacity() == pointer.len() {
        0
    } else {
        pointer.len()
    };
    let bytes = size_of::<CheckedPackageRefusal>()
        .saturating_add(size_of::<CheckedPackageRefusalLocation>())
        .saturating_add(shrink);
    if let Err(stop) = diagnostic(cx, site, bytes) {
        return stop;
    }
    ValidationFailure::refused(code, JsonPointer::from_escaped(pointer))
}

/// A structural `incomplete` at `path`, its pointer charged before it is built.
pub(super) fn incomplete(
    cx: &mut ReadContext<'_>,
    site: &Site<'_>,
    limit_kind: CheckedPackageLimit,
    limit: u64,
    consumed: u64,
    path: Path<'_>,
) -> ValidationFailure {
    if let Err(stop) = diagnostic(cx, site, path.pointer_len()) {
        return stop;
    }
    ValidationFailure::Incomplete(CheckedPackageIncomplete {
        limit_kind,
        limit,
        consumed,
        path: Some(path.build()),
    })
}

/// Pays the boxed byte-stream refusal before constructing it, without a path.
pub(super) fn refuse_bytes(
    cx: &mut ReadContext<'_>,
    site: &Site<'_>,
    code: CheckedPackageRefusalCode,
) -> ValidationFailure {
    if let Err(stop) = diagnostic(
        cx,
        site,
        size_of::<CheckedPackageRefusal>() + size_of::<CheckedPackageRefusalLocation>(),
    ) {
        return stop;
    }
    ValidationFailure::refused_bytes(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked_package::common::storage_probe::{is_storage_failure, smallest_unstopped};
    use crate::checked_package::evidence::CheckedPackageEvidence;
    use crate::checked_package::v2::{
        CheckedNodeKind, ExtensionForm, RawCheckedPackageWireV2, ValueForm, test_support::node_id,
    };
    use ix_trace_rs::trace;
    use serde_json::{Value, json};

    fn wire(report: &[&str], required: &[&str]) -> RawCheckedPackageWireV2 {
        let definition = json!({"authority": "test", "identity": "stage"});
        let report: Vec<Value> = report
            .iter()
            .map(|feature| json!({"feature": feature, "disposition": "available"}))
            .collect();
        serde_json::from_value(json!({
            "contract_version": super::super::CHECKED_PACKAGE_V2,
            "name": "test/stage",
            "lock": {"sources": [], "edition": {"role": "edition", "definition": definition},
                "profile_selections": [], "definition_selections": [definition],
                "required_features": required, "dependency_selections": []},
            "semantic_graph": {"graph_version": "filament.checked-semantic-graph/v2",
                "nodes": [], "operand_rows": []},
            "source_map": [], "capability_report": report,
            "diagnostics": {"catalog": definition, "entries": []}
        }))
        .expect("private stage wire")
    }

    fn budget(limit: u64) -> (filament_exact::Bounds, filament_exact::StorageBudget) {
        (
            crate::exact_fixture::bounds(),
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, limit),
        )
    }

    #[trace("TC-472", "FR-038-AC-510")]
    #[test]
    fn graph_holder_prefix_uses_typed_steps_without_pointer_escaping() {
        let graph = Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(17)
            .key("body")
            .key("/~é");
        let measured =
            allocation_counter::measure(|| assert_eq!(graph.graph_node_index(), Some(17)));
        assert_eq!(measured.bytes_total, 0);
        assert_eq!(
            Path::root()
                .key("semantic_graph")
                .key("nodes")
                .graph_node_index(),
            None
        );
        assert_eq!(
            Path::root()
                .key("semantic_graph/nodes")
                .index(17)
                .graph_node_index(),
            None
        );
        assert_eq!(
            Path::root()
                .key("semantic_graph")
                .key("nodes/~")
                .index(17)
                .graph_node_index(),
            None
        );
        assert_eq!(
            Path::root().key("diagnostics").index(17).graph_node_index(),
            None
        );
    }

    #[trace("TC-472", "FR-038-AC-510")]
    #[test]
    fn closed_task_value_path_preserves_all_twelve_steps() {
        let at = Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(17)
            .key("body")
            .key("members")
            .index(4)
            .key("value")
            .key("members")
            .index(2)
            .key("members")
            .index(5)
            .key("value");
        let expected = "/semantic_graph/nodes/17/body/members/4/value/members/2/members/5/value";
        assert_eq!(at.pointer_len(), expected.len());
        assert_eq!(at.build().as_str(), expected);
    }

    #[trace("TC-472", "FR-038-AC-505")]
    #[test]
    fn pointer_length_counts_escapes_and_digits_and_the_block_has_exactly_that_length() {
        let at = Path::root()
            .key("a~b")
            .key("c/d")
            .index(0)
            .index(10)
            .key("é");
        // "/a~0b" + "/c~1d" + "/0" + "/10" + "/é"
        let expected = "/a~0b/c~1d/0/10/é";
        assert_eq!(at.pointer_len(), expected.len());
        let built = at.build();
        assert_eq!(built.as_str(), expected);
        assert_eq!(Path::root().pointer_len(), 0);
        assert_eq!(Path::root().build().as_str(), "");
    }

    #[trace("TC-472", "FR-038-AC-505")]
    #[test]
    fn built_pointer_is_one_block_of_exactly_its_charged_length() {
        let at = Path::root().key("source_map").index(12345).key("regions");
        let length = at.pointer_len();
        let measured = allocation_counter::measure(|| drop(at.build()));
        assert_eq!(measured.bytes_total, length as u64);
        assert_eq!(measured.count_total, 1, "no reallocation while it is built");
    }

    #[trace("TC-472", "FR-038-AC-505")]
    #[test]
    fn capability_table_is_scratch_released_when_the_stage_ends() {
        let wire = wire(&["b", "a", "c"], &[]);
        let (bounds, storage) = budget(u64::MAX);
        let result = {
            let mut cx = ReadContext::bounded(&bounds, &storage);
            super::super::validate_capabilities(&wire, &CheckedPackageEvidence::new(), &mut cx)
        };
        assert!(result.is_ok());
        assert_eq!(storage.live(), 0);
    }

    #[trace("TC-472", "FR-038-AC-505")]
    #[test]
    fn capability_table_one_byte_short_stops_and_sufficient_bound_admits() {
        let wire = wire(&["b", "a", "c"], &[]);
        let run = |limit: u64| {
            let (bounds, storage) = budget(limit);
            let result = {
                let mut cx = ReadContext::bounded(&bounds, &storage);
                super::super::validate_capabilities(&wire, &CheckedPackageEvidence::new(), &mut cx)
            };
            (result, storage)
        };
        let needed =
            smallest_unstopped(|limit| run(limit).0.as_ref().is_err_and(is_storage_failure));
        assert!(needed > 0);
        assert!(run(needed).0.is_ok());
        let (stop, short) = run(needed - 1);
        assert!(stop.as_ref().is_err_and(is_storage_failure), "{stop:?}");
        // The denial is the typed stop: no pointer is built, nothing is live.
        assert_eq!(short.live(), 0);
    }

    #[trace("TC-472", "FR-038-AC-505")]
    #[test]
    fn repeated_capability_refusal_reserves_its_diagnostic_before_building_it() {
        let wire = wire(&["a", "b", "a"], &[]);
        let pointer = "/capability_report/2/feature";
        let run = |limit: u64| {
            let (bounds, storage) = budget(limit);
            let result = {
                let mut cx = ReadContext::bounded(&bounds, &storage);
                super::super::validate_capabilities(&wire, &CheckedPackageEvidence::new(), &mut cx)
            };
            (result, storage)
        };
        let (result, roomy) = run(u64::MAX);
        let ValidationFailure::Refused(refusal) = result.expect_err("a repeated feature refuses")
        else {
            panic!("a refusal");
        };
        assert_eq!(
            refusal.loci[0].path.as_ref().map(JsonPointer::as_str),
            Some(pointer)
        );
        // The refusal holds its diagnostic's live storage until it is dropped.
        assert!(roomy.live() > 0);
        let storage = roomy.clone();
        drop(refusal);
        drop(roomy);
        assert_eq!(storage.live(), 0);

        let needed =
            smallest_unstopped(|limit| run(limit).0.as_ref().is_err_and(is_storage_failure));
        assert!(matches!(run(needed).0, Err(ValidationFailure::Refused(_))));
        let (stop, short) = run(needed - 1);
        assert!(stop.as_ref().is_err_and(is_storage_failure), "{stop:?}");
        let storage = short.clone();
        drop(short);
        assert_eq!(storage.live(), 0, "a stopped read leaves nothing live");
    }

    /// A graph of three nodes, the third an extension, with a source-map entry
    /// of two regions for the extension.
    fn extension_with_two_regions() -> (RawCheckedPackageWireV2, Vec<CheckedNodeKind>) {
        let mut wire = wire(&[], &[]);
        let node = |id: char, kind: CheckedNodeKind| {
            serde_json::from_value(json!({
                "node_id": node_id(id), "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": kind.tag().as_wire(), "semantic_form": kind.form_wire(),
                "semantic_type": node_id(id), "dependencies": [], "occurrences": [],
                "body": {"term": "aggregate", "members": []}
            }))
            .expect("private graph node")
        };
        let kinds = vec![
            CheckedNodeKind::Value(ValueForm::Parameter),
            CheckedNodeKind::Extension(ExtensionForm::ExtensionForm),
        ];
        wire.semantic_graph.nodes = vec![node('0', kinds[0]), node('1', kinds[1])];
        let source = json!({"authority": "a", "identity": "i"});
        wire.source_map = serde_json::from_value(json!([{
            "node_id": node_id('1'), "role": "declaration", "ordinal": 0,
            "regions": [{"source": source, "start": 0, "end": 1},
                {"source": source, "start": 2, "end": 3}]
        }]))
        .expect("source map");
        (wire, kinds)
    }

    #[trace("TC-472", "FR-038-AC-505")]
    #[test]
    fn extension_region_table_stops_one_byte_short_and_refuses_at_sufficient_bound() {
        let (wire, kinds) = extension_with_two_regions();
        let run = |limit: u64| {
            let (bounds, storage) = budget(limit);
            let result = {
                let mut cx = ReadContext::bounded(&bounds, &storage);
                super::super::extension::validate_source_regions(&wire, &kinds, &mut cx)
            };
            (result, storage)
        };
        let (result, unlimited) = run(u64::MAX);
        let ValidationFailure::Refused(refusal) =
            result.expect_err("two regions on an extension refuse")
        else {
            panic!("a refusal");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidSourceMap);
        assert_eq!(refusal.locus.as_ref(), Some(&node_id('1')));
        assert_eq!(
            refusal.loci[0].path.as_ref().map(JsonPointer::as_str),
            Some("/source_map/0/regions")
        );
        assert!(unlimited.live() > 0, "the refusal holds its diagnostic");
        let storage = unlimited.clone();
        drop(refusal);
        drop(unlimited);
        assert_eq!(storage.live(), 0);
        let needed =
            smallest_unstopped(|limit| run(limit).0.as_ref().is_err_and(is_storage_failure));
        assert!(needed > 0);
        assert!(matches!(run(needed).0, Err(ValidationFailure::Refused(_))));
        let (stop, short) = run(needed - 1);
        assert!(stop.as_ref().is_err_and(is_storage_failure), "{stop:?}");
        let storage = short.clone();
        drop(short);
        assert_eq!(storage.live(), 0, "a stopped read leaves nothing live");
    }

    #[trace("TC-472", "FR-038-AC-510")]
    #[test]
    fn bounded_refusal_keeps_its_wrapper_and_payload_lease_until_drop() {
        let bounds = crate::exact_fixture::bounds();
        let storage = crate::exact_fixture::storage();
        let failure = super::refuse_bounded(
            &bounds,
            &storage,
            Refusal::new(
                CheckedPackageRefusalCode::InvalidPackage,
                Path::root().key("diagnostic"),
            ),
        );
        let ValidationFailure::Refused(refusal) = failure else {
            panic!("the unbounded workspace admits this refusal: {failure:?}")
        };
        assert!(storage.live() > 0, "the returned refusal owns its lease");
        let owner = storage.clone();
        drop(refusal);
        assert_eq!(owner.live(), 0, "dropping the refusal releases its lease");
    }

    /// The stages that order node ids reserve a table sized to the entries and
    /// release it when the stage ends, since identity comparison allocates
    /// nothing.
    #[trace("TC-472", "FR-038-AC-505")]
    #[test]
    fn extension_stage_reserves_its_table_and_releases_it() {
        let (mut wire, kinds) = extension_with_two_regions();
        wire.source_map[0].regions.truncate(1);
        let run = |limit: u64| {
            let (bounds, storage) = budget(limit);
            let result = {
                let mut cx = ReadContext::bounded(&bounds, &storage);
                super::super::extension::validate_source_regions(&wire, &kinds, &mut cx)
            };
            (result, storage)
        };
        let (result, budget) = run(u64::MAX);
        result.expect("one region admits");
        let storage = budget.clone();
        drop(budget);
        assert_eq!(storage.live(), 0);
        let needed =
            smallest_unstopped(|limit| run(limit).0.as_ref().is_err_and(is_storage_failure));
        assert!(needed > 0);
        run(needed).0.expect("the smallest sufficient bound admits");
    }
}
