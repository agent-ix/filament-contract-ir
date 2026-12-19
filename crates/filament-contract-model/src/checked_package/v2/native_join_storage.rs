// SPDX-License-Identifier: AGPL-3.0-or-later
//! Deterministic logical storage footprints for native identity joins.

use super::exact_projection::{
    charge_native_work, ExactTypeProjectionError, SelectedExactDeclarationRow,
    SelectedExactFieldRow, SelectedExactIdentity, SelectedSourceCollectionRow,
    SelectedSourceEnumRow, SelectedSourceRecordRow, SelectedSourceTupleRow, SelectedSourceUnionRow,
};
use super::{CheckedNodeId, CheckedNodePathSegment, NativeJoinBudget};
use filament_exact::{
    Bounds, EffectiveId, EnumShape, LimitKind, MemberId, MemberOwner, Needed, PhysicalStop, QuantityCarrier, Stop,
    StorageBox, StorageBudget, StorageLease, UnitId, ValueType,
};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Admit an IR-owned text buffer using the caller's text dimension.
pub(super) fn check_text_bytes(bounds: &Bounds, length: usize) -> Result<(), Stop> {
    bounds.poll()?;
    let bound = bounds.limits().text_input_bytes;
    if length as u128 > u128::from(bound) {
        return Err(Stop::ValueLimit {
            limit: LimitKind::TextInputBytes,
            bound,
            needed: Needed::from_size(length as u128),
        });
    }
    Ok(())
}

/// Own an independently allocated value together with its live reservation.
#[derive(Debug)]
pub(super) struct Leased<T> {
    value: T,
    _storage: StorageLease,
}

impl<T> Leased<T> {
    pub(super) fn new((value, storage): (T, StorageLease)) -> Self {
        Self { value, _storage: storage }
    }
}

impl<T> std::ops::Deref for Leased<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T: PartialEq> PartialEq for Leased<T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<T: Eq> Eq for Leased<T> {}

/// An owned diagnostic node whose shared backing remains admitted while any
/// copy of the diagnostic retains it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiagnosticNode(StorageBox<Leased<CheckedNodeId>>);

impl DiagnosticNode {
    /// Copy an admitted structural key using the caller's live storage.
    pub fn copy(node: &CheckedNodeId, bounds: &Bounds, owner: &StorageBudget) -> Result<Self, Stop> {
        bounds.poll()?;
        Ok(Self(StorageBox::admitted(Leased::new(copy_node(node, owner)?), bounds, owner)?))
    }
}

impl std::ops::Deref for DiagnosticNode {
    type Target = CheckedNodeId;
    fn deref(&self) -> &CheckedNodeId {
        &self.0
    }
}

/// Immutable diagnostic text backed by the original live storage owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiagnosticText(StorageBox<Leased<Box<str>>>);

impl DiagnosticText {
    /// Copy diagnostic text using the caller's bounds and storage.
    pub fn copy(text: &str, bounds: &Bounds, owner: &StorageBudget) -> Result<Self, Stop> {
        check_text_bytes(bounds, text.len())?;
        Ok(Self(StorageBox::admitted(Leased::new(copy_text(text, owner)?), bounds, owner)?))
    }

    pub(super) fn pair(left: &str, right: &str, bounds: &Bounds, owner: &StorageBudget) -> Result<Self, Stop> {
        let length = left.len().checked_add(right.len()).and_then(|length| length.checked_add(1))
            .ok_or(Stop::Physical(PhysicalStop::Capacity { requested: Needed::Unrepresentable }))?;
        check_text_bytes(bounds, length)?;
        let lease = owner.reserve(length as u64)?;
        let mut text = String::new();
        text.try_reserve_exact(length).map_err(|_| Stop::Physical(PhysicalStop::Allocation { requested_bytes: length }))?;
        text.push_str(left);
        text.push('/');
        text.push_str(right);
        Ok(Self(StorageBox::admitted(Leased::new((text.into_boxed_str(), lease)), bounds, owner)?))
    }
}

impl std::ops::Deref for DiagnosticText {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for DiagnosticText {
    fn as_ref(&self) -> &str {
        self
    }
}

/// An operation-local vector whose allocation and live reservation have the
/// same lifetime, including when a partial result is dropped.
#[derive(Debug)]
pub struct LeasedVec<T> {
    items: Vec<T>,
    storage: StorageLease,
    payload: StorageLease,
}

impl<T> LeasedVec<T> {
    pub(in crate::checked_package) fn with_capacity(owner: &StorageBudget, capacity: usize) -> Result<Self, Stop> {
        let bytes = Self::allocation_size(capacity)?;
        let storage = owner.reserve(bytes as u64)?;
        let payload = owner.reserve(0)?;
        let mut items = Vec::new();
        items.try_reserve_exact(capacity).map_err(|_| Stop::Physical(PhysicalStop::Allocation {
            requested_bytes: bytes,
        }))?;
        Ok(Self { items, storage, payload })
    }

    fn allocation_size(capacity: usize) -> Result<usize, Stop> {
        std::alloc::Layout::array::<T>(capacity).map(|layout| layout.size()).map_err(|_| {
            Stop::Physical(PhysicalStop::Capacity {
                requested: Needed::from_size((capacity as u128).saturating_mul(std::mem::size_of::<T>() as u128)),
            })
        })
    }

    pub(in crate::checked_package) fn push(&mut self, item: T) -> Result<(), Stop> {
        self.room()?;
        self.items.push(item);
        Ok(())
    }

    pub(super) fn insert(&mut self, index: usize, item: T) -> Result<(), Stop> {
        self.room()?;
        self.items.insert(index, item);
        Ok(())
    }

    pub(super) fn replace(&mut self, index: usize, item: T) {
        self.items[index] = item;
    }

    pub(super) fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        self.items.get_mut(index)
    }

    pub(super) fn pop(&mut self) -> Option<T> {
        self.items.pop()
    }

    pub(in crate::checked_package) fn sort_by(&mut self, compare: impl FnMut(&T, &T) -> std::cmp::Ordering) {
        self.items.sort_unstable_by(compare);
    }

    fn room(&mut self) -> Result<(), Stop> {
        if self.items.len() == self.items.capacity() {
            let capacity = self.items.capacity().checked_mul(2).map(|size| size.max(4)).ok_or(
                Stop::Physical(PhysicalStop::Capacity { requested: Needed::Unrepresentable }),
            )?;
            let bytes = Self::allocation_size(capacity)?;
            let old = self.storage.bytes();
            let requested = old.checked_add(bytes as u64).ok_or(Stop::Physical(PhysicalStop::Capacity {
                requested: Needed::from_size(u128::from(old) + bytes as u128),
            }))?;
            self.storage.resize(requested)?;
            if self.items.try_reserve_exact(capacity - self.items.len()).is_err() {
                self.storage.resize(old).expect("shrinking an admitted reservation is infallible");
                return Err(Stop::Physical(PhysicalStop::Allocation { requested_bytes: bytes }));
            }
            self.storage.resize(bytes as u64).expect("shrinking an admitted reservation is infallible");
        }
        Ok(())
    }

    /// Transfer a reservation for an independently owned payload into the
    /// vector's lifetime, after accepting that payload.
    pub(super) fn retain_payload(&mut self, lease: StorageLease) {
        self.payload.merge(lease).expect("retained payload belongs to the caller's storage owner");
    }

    /// Transfer a retained vector and its reservation together.
    pub(super) fn into_parts(mut self) -> (Vec<T>, StorageLease) {
        self.storage.merge(self.payload).expect("vector and payload use one owner");
        (self.items, self.storage)
    }
}

/// Sorted map of locally retained entries. Its backing storage is released
/// together with the map, including when a later join refuses.
pub(super) struct LeasedMap<K, V>(LeasedVec<(K, V)>);

impl<K: Ord, V> LeasedMap<K, V> {
    pub(super) fn new(owner: &StorageBudget) -> Result<Self, Stop> {
        Ok(Self(LeasedVec::with_capacity(owner, 0)?))
    }

    pub(super) fn get<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: std::borrow::Borrow<Q>,
    {
        self.0.binary_search_by(|(prior, _)| prior.borrow().cmp(key)).ok().map(|position| &self.0[position].1)
    }

    pub(super) fn contains_key<Q: Ord + ?Sized>(&self, key: &Q) -> bool
    where
        K: std::borrow::Borrow<Q>,
    {
        self.get(key).is_some()
    }

    pub(super) fn insert(&mut self, key: K, value: V) -> Result<Option<V>, Stop> {
        match self.0.binary_search_by(|(prior, _)| prior.cmp(&key)) {
            Ok(position) => Ok(Some(std::mem::replace(&mut self.0.items[position].1, value))),
            Err(position) => {
                self.0.insert(position, (key, value))?;
                Ok(None)
            }
        }
    }
}

impl<T: Ord> LeasedVec<T> {
    pub(super) fn insert_unique(&mut self, item: T) -> Result<bool, Stop> {
        match self.binary_search(&item) {
            Ok(_) => Ok(false),
            Err(index) => {
                self.insert(index, item)?;
                Ok(true)
            }
        }
    }

    pub(super) fn remove_key(&mut self, item: &T) {
        if let Ok(position) = self.binary_search(item) {
            self.items.remove(position);
        }
    }
}

impl LeasedVec<u8> {
    pub(super) fn append_bytes(&mut self, bytes: &[u8]) -> Result<(), Stop> {
        for &byte in bytes {
            self.push(byte)?;
        }
        Ok(())
    }
}

impl<T> std::ops::Deref for LeasedVec<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.items
    }
}

impl<T: PartialEq> PartialEq for LeasedVec<T> {
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items
    }
}

impl<T: Eq> Eq for LeasedVec<T> {}

impl<'a, T> IntoIterator for &'a LeasedVec<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

/// A published immutable row collection; an empty selection owns no heap.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct RetainedRows<T>(Option<StorageBox<LeasedVec<T>>>);

impl<T> Default for RetainedRows<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T> Clone for RetainedRows<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> RetainedRows<T> {
    pub(super) fn publish(rows: LeasedVec<T>, budget: &NativeJoinBudget) -> Result<Self, ExactTypeProjectionError> {
        if rows.is_empty() {
            return Ok(Self::default());
        }
        StorageBox::admitted(rows, budget.bounds(), budget.storage())
            .map(|rows| Self(Some(rows)))
            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))
    }
}

impl<T> std::ops::Deref for RetainedRows<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        self.0.as_ref().map_or(&[], |rows| &***rows)
    }
}

pub(super) trait IdentityRow: Sized {
    fn node(&self) -> &CheckedNodeId;
    fn owned_bytes(&self) -> u64;
    fn copy_for_storage(&self, owner: &StorageBudget) -> Result<(Self, StorageLease), Stop>;
}

/// A sorted immutable index of selected producer rows. New indexes share
/// previously published row owners; only the index's backing storage is
/// copied. Failed updates never publish a partly extended index.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct IdentityRows<T>(RetainedRows<StorageBox<Leased<T>>>);

impl<T> Default for IdentityRows<T> {
    fn default() -> Self {
        Self(RetainedRows::default())
    }
}

impl<T> Clone for IdentityRows<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: IdentityRow> IdentityRows<T> {
    pub(super) fn get(&self, id: &CheckedNodeId) -> Option<&T> {
        self.shared(id).map(|row| &***row)
    }

    pub(super) fn shared(&self, id: &CheckedNodeId) -> Option<&StorageBox<Leased<T>>> {
        self.0.binary_search_by(|row| row.node().cmp(id)).ok().map(|index| &self.0[index])
    }

    pub(super) fn contains_key(&self, id: &CheckedNodeId) -> bool {
        self.get(id).is_some()
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &T> {
        self.0.iter().map(|row| &***row)
    }

    pub(super) fn claims(&self) -> impl Iterator<Item = RowClaim<'_, T>> + '_ {
        self.0.iter().map(|row| RowClaim::Shared(row.clone()))
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&CheckedNodeId, &T)> {
        self.values().map(|row| (row.node(), row))
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &CheckedNodeId> {
        self.values().map(IdentityRow::node)
    }

    pub(super) fn len(&self) -> usize {
        self.0.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn edit(&self, budget: &NativeJoinBudget) -> Result<IdentityRowEdit<T>, ExactTypeProjectionError> {
        let mut rows = LeasedVec::with_capacity(budget.storage(), self.0.len()).map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        for row in self.0.iter() {
            budget.bounds().poll().map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            rows.push(row.clone()).map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        }
        Ok(IdentityRowEdit(rows))
    }
}

/// A newly supplied producer row or one whose original admitted backing is
/// still live during revalidation.
pub(super) enum RowClaim<'a, T> {
    Owned(T),
    Shared(StorageBox<Leased<T>>),
    Borrowed(&'a T),
}

impl<T> std::ops::Deref for RowClaim<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        match self {
            Self::Owned(row) => row,
            Self::Shared(row) => row,
            Self::Borrowed(row) => row,
        }
    }
}

pub(super) struct IdentityRowEdit<T>(LeasedVec<StorageBox<Leased<T>>>);

impl<T: IdentityRow> IdentityRowEdit<T> {
    pub(super) fn get(&self, id: &CheckedNodeId) -> Option<&T> {
        self.0.binary_search_by(|row| row.node().cmp(id)).ok().map(|index| &***(&self.0[index]))
    }
    pub(super) fn values(&self) -> impl Iterator<Item = &T> {
        self.0.iter().map(|row| &***row)
    }

    pub(super) fn contains_key(&self, id: &CheckedNodeId) -> bool {
        self.0.binary_search_by(|row| row.node().cmp(id)).is_ok()
    }

    pub(super) fn insert(&mut self, row: T, budget: &NativeJoinBudget) -> Result<(), ExactTypeProjectionError> {
        let lease = budget.storage().reserve(row.owned_bytes()).map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        self.insert_leased(row, lease, budget)
    }

    pub(super) fn insert_claim(&mut self, row: RowClaim<'_, T>, budget: &NativeJoinBudget) -> Result<(), ExactTypeProjectionError> {
        match row {
            RowClaim::Owned(row) => self.insert(row, budget),
            RowClaim::Shared(row) => self.insert_shared(row, budget),
            RowClaim::Borrowed(row) => {
                let (row, lease) = row.copy_for_storage(budget.storage()).map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                self.insert_leased(row, lease, budget)
            }
        }
    }

    pub(super) fn insert_leased(&mut self, row: T, lease: StorageLease, budget: &NativeJoinBudget) -> Result<(), ExactTypeProjectionError> {
        let row = StorageBox::admitted(Leased::new((row, lease)), budget.bounds(), budget.storage())
            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        self.insert_shared(row, budget)
    }

    fn insert_shared(&mut self, row: StorageBox<Leased<T>>, budget: &NativeJoinBudget) -> Result<(), ExactTypeProjectionError> {
        let position = self.0.binary_search_by(|prior| prior.node().cmp(row.node()));
        match position {
            Ok(index) => self.0.replace(index, row),
            Err(index) => self.0.insert(index, row).map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?,
        }
        Ok(())
    }

    pub(super) fn publish(self, budget: &NativeJoinBudget) -> Result<IdentityRows<T>, ExactTypeProjectionError> {
        RetainedRows::publish(self.0, budget).map(IdentityRows)
    }
}

/// Owned bytes of a structural node path. Text and nested operand handles
/// are shared with their original backing owners.
pub(super) fn node_owned_bytes(id: &CheckedNodeId) -> u64 {
    filament_exact::length_amount(id.path.capacity().saturating_mul(std::mem::size_of::<CheckedNodePathSegment>()))
}

pub(super) fn declaration_owned_bytes(row: &SelectedExactDeclarationRow) -> u64 {
    node_owned_bytes(&row.structural_node)
        .saturating_add(filament_exact::length_amount(row.selected_document.len()))
        .saturating_add(filament_exact::length_amount(row.original_identity.len()))
}

pub(super) fn field_owned_bytes(row: &SelectedExactFieldRow) -> u64 {
    node_owned_bytes(&row.record_node)
        .saturating_add(filament_exact::length_amount(row.selected_document.len()))
        .saturating_add(filament_exact::length_amount(row.record_original_identity.len()))
        .saturating_add(filament_exact::length_amount(row.field_original_identity.len()))
}

fn vector_bytes<T>(items: &Vec<T>) -> u64 {
    filament_exact::length_amount(items.capacity().saturating_mul(std::mem::size_of::<T>()))
}

fn text_bytes(text: &str) -> u64 {
    filament_exact::length_amount(text.len())
}

fn optional_text_bytes(text: &Option<Box<str>>) -> u64 {
    text.as_deref().map_or(0, text_bytes)
}

fn optional_node_bytes(node: &Option<CheckedNodeId>) -> u64 {
    node.as_ref().map_or(0, node_owned_bytes)
}

fn qualified_bytes(names: &Vec<Box<str>>) -> u64 {
    names.iter().fold(vector_bytes(names), |bytes, name| bytes.saturating_add(text_bytes(name)))
}

fn source_owner_bytes(node: &CheckedNodeId, authority: &str, identity: &str, qualified: &Vec<Box<str>>) -> u64 {
    node_owned_bytes(node).saturating_add(text_bytes(authority)).saturating_add(text_bytes(identity)).saturating_add(qualified_bytes(qualified))
}

fn collection_bytes(layers: &Vec<super::SelectedClockCollectionLayer>) -> u64 {
    layers.iter().fold(vector_bytes(layers), |bytes, layer| bytes.saturating_add(text_bytes(&layer.kind)).saturating_add(text_bytes(&layer.minimum)).saturating_add(text_bytes(&layer.maximum)))
}

/// Accumulate the storage for independently copied members of a retained row.
pub(super) struct RowCopy<'a> {
    owner: &'a StorageBudget,
    lease: StorageLease,
}

impl<'a> RowCopy<'a> {
    pub(super) fn new(owner: &'a StorageBudget) -> Result<Self, Stop> {
        Ok(Self { owner, lease: owner.reserve(0)? })
    }

    pub(super) fn node(&mut self, node: &CheckedNodeId) -> Result<CheckedNodeId, Stop> {
        let (node, lease) = copy_node(node, self.owner)?;
        self.lease.merge(lease).expect("row storage uses one owner");
        Ok(node)
    }

    pub(super) fn text(&mut self, text: &str) -> Result<Box<str>, Stop> {
        let (text, lease) = copy_text(text, self.owner)?;
        self.lease.merge(lease).expect("row storage uses one owner");
        Ok(text)
    }

    fn vector<T, U>(
        &mut self,
        items: &[T],
        mut copy: impl FnMut(&mut Self, &T) -> Result<U, Stop>,
    ) -> Result<Vec<U>, Stop> {
        let mut out = LeasedVec::with_capacity(self.owner, items.len())?;
        for item in items {
            out.push(copy(self, item)?)?;
        }
        let (out, lease) = out.into_parts();
        self.lease.merge(lease).expect("row storage uses one owner");
        Ok(out)
    }

    pub(super) fn tuple(mut self, row: &super::SelectedTupleDeclarationRow) -> Result<(super::SelectedTupleDeclarationRow, StorageLease), Stop> {
        let row = super::SelectedTupleDeclarationRow {
            structural_node: self.node(&row.structural_node)?,
            selected_document: self.text(&row.selected_document)?,
            original_identity: self.text(&row.original_identity)?,
            node_key: row.node_key.clone(),
        };
        Ok((row, self.lease))
    }

    pub(super) fn unit(mut self, row: &super::SelectedSourceUnitRow) -> Result<(super::SelectedSourceUnitRow, StorageLease), Stop> {
        let row = super::SelectedSourceUnitRow {
            structural_node: self.node(&row.structural_node)?,
            source_authority: self.text(&row.source_authority)?,
            source_identity: self.text(&row.source_identity)?,
            qualified_declaration: self.vector(&row.qualified_declaration, |copy, part| copy.text(part))?,
            unit_id: row.unit_id.clone(),
        };
        Ok((row, self.lease))
    }

    pub(super) fn model_enum(mut self, row: &super::SelectedModelEnumShapeRow) -> Result<(super::SelectedModelEnumShapeRow, StorageLease), Stop> {
        let row = super::SelectedModelEnumShapeRow {
            structural_node: self.node(&row.structural_node)?,
            selected_document: self.text(&row.selected_document)?,
            original_identity: self.text(&row.original_identity)?,
            node_key: row.node_key.clone(),
            shape: row.shape.clone(),
            cases: self.vector(&row.cases, |copy, case| Ok(super::SelectedModelEnumShapeCaseRow {
                case: copy.text(&case.case)?,
                structural_node: copy.node(&case.structural_node)?,
                member_key: case.member_key.clone(),
                member_original_identity: copy.text(&case.member_original_identity)?,
                variant: case.variant.clone(),
            }))?,
        };
        Ok((row, self.lease))
    }

    pub(super) fn enum_declaration(mut self, row: &super::SelectedModelEnumDeclarationRow) -> Result<(super::SelectedModelEnumDeclarationRow, StorageLease), Stop> {
        let row = super::SelectedModelEnumDeclarationRow {
            structural_node: self.node(&row.structural_node)?,
            selected_document: self.text(&row.selected_document)?,
            original_identity: self.text(&row.original_identity)?,
            node_key: row.node_key.clone(),
        };
        Ok((row, self.lease))
    }

    pub(super) fn enum_member(mut self, row: &super::SelectedModelEnumMemberRow) -> Result<(super::SelectedModelEnumMemberRow, StorageLease), Stop> {
        let row = super::SelectedModelEnumMemberRow {
            structural_node: self.node(&row.structural_node)?,
            declaration_node: self.node(&row.declaration_node)?,
            selected_document: self.text(&row.selected_document)?,
            enum_original_identity: self.text(&row.enum_original_identity)?,
            member_original_identity: self.text(&row.member_original_identity)?,
            case: self.text(&row.case)?,
            member_key: row.member_key.clone(),
        };
        Ok((row, self.lease))
    }

    pub(super) fn model_union(mut self, row: &super::SelectedModelUnionRow) -> Result<(super::SelectedModelUnionRow, StorageLease), Stop> {
        use super::SelectedModelUnionPayload::{Clock, Data, None};
        let row = super::SelectedModelUnionRow {
            structural_node: self.node(&row.structural_node)?,
            selected_document: self.text(&row.selected_document)?,
            type_handle: row.type_handle.clone(),
            settled_key: row.settled_key.clone(),
            cases: self.vector(&row.cases, |copy, case| Ok(super::SelectedModelUnionCaseRow {
                rank: case.rank,
                position: case.position,
                name: copy.text(&case.name)?,
                original_case: case.original_case.clone(),
                member: case.member.clone(),
                payload: match &case.payload {
                    None => None,
                    Clock { payload_type } => Clock { payload_type: copy.text(payload_type)? },
                    Data { node, original_type } => Data { node: copy.node(node)?, original_type: original_type.clone() },
                },
            }))?,
        };
        Ok((row, self.lease))
    }

    fn clock_layers(&mut self, layers: &[super::SelectedClockCollectionLayer]) -> Result<Vec<super::SelectedClockCollectionLayer>, Stop> {
        self.vector(layers, |copy, layer| Ok(super::SelectedClockCollectionLayer {
            kind: copy.text(&layer.kind)?,
            minimum: copy.text(&layer.minimum)?,
            maximum: copy.text(&layer.maximum)?,
        }))
    }

    fn source_union(mut self, row: &SelectedSourceUnionRow) -> Result<(SelectedSourceUnionRow, StorageLease), Stop> {
        let row = SelectedSourceUnionRow {
            structural_node: self.node(&row.structural_node)?,
            source_authority: self.text(&row.source_authority)?,
            source_identity: self.text(&row.source_identity)?,
            qualified_declaration: self.vector(&row.qualified_declaration, |copy, part| copy.text(part))?,
            type_handle: row.type_handle.clone(),
            settled_key: row.settled_key.clone(),
            members: self.vector(&row.members, |copy, member| Ok(super::SelectedUnionMemberRow {
                member: member.member.clone(),
                payload_nodes: copy.vector(&member.payload_nodes, |copy, node| copy.node(node))?,
                payload: member.payload.clone(),
                clock_payload: copy.vector(&member.clock_payload, |copy, entry| Ok(super::SelectedUnionClockPayloadRow {
                    ordinal: entry.ordinal,
                    presence: entry.presence,
                    member_type: copy.text(&entry.member_type)?,
                    collections: copy.clock_layers(&entry.collections)?,
                }))?,
            }))?,
        };
        Ok((row, self.lease))
    }

    fn source_record(mut self, row: &SelectedSourceRecordRow) -> Result<(SelectedSourceRecordRow, StorageLease), Stop> {
        let row = SelectedSourceRecordRow {
            structural_node: self.node(&row.structural_node)?,
            source_authority: self.text(&row.source_authority)?,
            source_identity: self.text(&row.source_identity)?,
            qualified_declaration: self.vector(&row.qualified_declaration, |copy, part| copy.text(part))?,
            record_key: row.record_key.clone(),
            members: self.vector(&row.members, |copy, member| Ok(super::SelectedSourceRecordMemberRow {
                original_member_identity: copy.text(&member.original_member_identity)?,
                admitted_name: copy.text(&member.admitted_name)?,
                presence: member.presence,
                type_node: member.type_node.as_ref().map(|node| copy.node(node)).transpose()?,
                value_type: member.value_type.clone(),
                member_type: member.member_type.as_deref().map(|text| copy.text(text)).transpose()?,
                collections: copy.clock_layers(&member.collections)?,
            }))?,
        };
        Ok((row, self.lease))
    }

    fn source_tuple(mut self, row: &SelectedSourceTupleRow) -> Result<(SelectedSourceTupleRow, StorageLease), Stop> {
        let row = SelectedSourceTupleRow {
            structural_node: self.node(&row.structural_node)?,
            source_authority: self.text(&row.source_authority)?,
            source_identity: self.text(&row.source_identity)?,
            qualified_declaration: self.vector(&row.qualified_declaration, |copy, part| copy.text(part))?,
            type_handle: row.type_handle.clone(),
            positions: self.vector(&row.positions, |copy, position| Ok(super::SelectedTuplePositionRow {
                ordinal: position.ordinal,
                type_node: position.type_node.as_ref().map(|node| copy.node(node)).transpose()?,
                value_type: position.value_type.clone(),
                member_type: position.member_type.as_deref().map(|text| copy.text(text)).transpose()?,
                collections: copy.clock_layers(&position.collections)?,
            }))?,
        };
        Ok((row, self.lease))
    }

    fn source_enum(mut self, row: &SelectedSourceEnumRow) -> Result<(SelectedSourceEnumRow, StorageLease), Stop> {
        let declaration = &row.declaration;
        let row = SelectedSourceEnumRow {
            declaration: super::SelectedEnumDeclarationRow {
                structural_node: self.node(&declaration.structural_node)?,
                source_authority: self.text(&declaration.source_authority)?,
                source_identity: self.text(&declaration.source_identity)?,
                qualified_declaration: self.vector(&declaration.qualified_declaration, |copy, part| copy.text(part))?,
                node_key: declaration.node_key.clone(),
                shape: declaration.shape.clone(),
            },
            members: self.vector(&row.members, |copy, member| Ok(super::SelectedEnumMemberRow {
                structural_node: copy.node(&member.structural_node)?,
                source_authority: copy.text(&member.source_authority)?,
                source_identity: copy.text(&member.source_identity)?,
                declaration_node: copy.node(&member.declaration_node)?,
                declaration_qualified_name: copy.vector(&member.declaration_qualified_name, |copy, part| copy.text(part))?,
                case: copy.text(&member.case)?,
                member_key: member.member_key.clone(),
                variant: member.variant.clone(),
            }))?,
        };
        Ok((row, self.lease))
    }

    fn source_collection(mut self, row: &SelectedSourceCollectionRow) -> Result<(SelectedSourceCollectionRow, StorageLease), Stop> {
        let row = SelectedSourceCollectionRow {
            structural_node: self.node(&row.structural_node)?,
            base_node: self.node(&row.base_node)?,
            key_node: row.key_node.as_ref().map(|node| self.node(node)).transpose()?,
            element_node: self.node(&row.element_node)?,
            value_type: row.value_type.clone(),
        };
        Ok((row, self.lease))
    }
}

impl IdentityRow for SelectedSourceUnionRow {
    fn copy_for_storage(&self, owner: &StorageBudget) -> Result<(Self, StorageLease), Stop> {
        RowCopy::new(owner)?.source_union(self)
    }

    fn node(&self) -> &CheckedNodeId { &self.structural_node }
    fn owned_bytes(&self) -> u64 {
        self.members.iter().fold(
            source_owner_bytes(self.node(), &self.source_authority, &self.source_identity, &self.qualified_declaration).saturating_add(vector_bytes(&self.members)),
            |bytes, member| {
                let bytes = member.payload_nodes.iter().fold(bytes.saturating_add(vector_bytes(&member.payload_nodes)), |bytes, node| bytes.saturating_add(node_owned_bytes(node)));
                member.clock_payload.iter().fold(bytes.saturating_add(vector_bytes(&member.clock_payload)), |bytes, clock| bytes.saturating_add(text_bytes(&clock.member_type)).saturating_add(collection_bytes(&clock.collections)))
            },
        )
    }
}

impl IdentityRow for SelectedSourceRecordRow {
    fn copy_for_storage(&self, owner: &StorageBudget) -> Result<(Self, StorageLease), Stop> {
        RowCopy::new(owner)?.source_record(self)
    }

    fn node(&self) -> &CheckedNodeId { &self.structural_node }
    fn owned_bytes(&self) -> u64 {
        self.members.iter().fold(
            source_owner_bytes(self.node(), &self.source_authority, &self.source_identity, &self.qualified_declaration).saturating_add(vector_bytes(&self.members)),
            |bytes, member| bytes.saturating_add(text_bytes(&member.original_member_identity)).saturating_add(text_bytes(&member.admitted_name)).saturating_add(optional_node_bytes(&member.type_node)).saturating_add(optional_text_bytes(&member.member_type)).saturating_add(collection_bytes(&member.collections)),
        )
    }
}

impl IdentityRow for SelectedSourceTupleRow {
    fn copy_for_storage(&self, owner: &StorageBudget) -> Result<(Self, StorageLease), Stop> {
        RowCopy::new(owner)?.source_tuple(self)
    }

    fn node(&self) -> &CheckedNodeId { &self.structural_node }
    fn owned_bytes(&self) -> u64 {
        self.positions.iter().fold(
            source_owner_bytes(self.node(), &self.source_authority, &self.source_identity, &self.qualified_declaration).saturating_add(vector_bytes(&self.positions)),
            |bytes, member| bytes.saturating_add(optional_node_bytes(&member.type_node)).saturating_add(optional_text_bytes(&member.member_type)).saturating_add(collection_bytes(&member.collections)),
        )
    }
}

impl IdentityRow for SelectedSourceEnumRow {
    fn copy_for_storage(&self, owner: &StorageBudget) -> Result<(Self, StorageLease), Stop> {
        RowCopy::new(owner)?.source_enum(self)
    }

    fn node(&self) -> &CheckedNodeId { &self.declaration.structural_node }
    fn owned_bytes(&self) -> u64 {
        self.members.iter().fold(
            source_owner_bytes(self.node(), &self.declaration.source_authority, &self.declaration.source_identity, &self.declaration.qualified_declaration).saturating_add(vector_bytes(&self.members)),
            |bytes, member| bytes.saturating_add(source_owner_bytes(&member.structural_node, &member.source_authority, &member.source_identity, &member.declaration_qualified_name)).saturating_add(node_owned_bytes(&member.declaration_node)).saturating_add(text_bytes(&member.case)),
        )
    }
}

impl IdentityRow for SelectedSourceCollectionRow {
    fn copy_for_storage(&self, owner: &StorageBudget) -> Result<(Self, StorageLease), Stop> {
        RowCopy::new(owner)?.source_collection(self)
    }

    fn node(&self) -> &CheckedNodeId { &self.structural_node }
    fn owned_bytes(&self) -> u64 {
        node_owned_bytes(self.node()).saturating_add(node_owned_bytes(&self.base_node)).saturating_add(optional_node_bytes(&self.key_node)).saturating_add(node_owned_bytes(&self.element_node))
    }
}

impl IdentityRow for super::SelectedTupleDeclarationRow {
    fn copy_for_storage(&self, owner: &StorageBudget) -> Result<(Self, StorageLease), Stop> {
        RowCopy::new(owner)?.tuple(self)
    }

    fn node(&self) -> &CheckedNodeId { &self.structural_node }
    fn owned_bytes(&self) -> u64 {
        node_owned_bytes(self.node()).saturating_add(text_bytes(&self.selected_document)).saturating_add(text_bytes(&self.original_identity))
    }
}

impl IdentityRow for super::SelectedSourceUnitRow {
    fn copy_for_storage(&self, owner: &StorageBudget) -> Result<(Self, StorageLease), Stop> {
        RowCopy::new(owner)?.unit(self)
    }

    fn node(&self) -> &CheckedNodeId { &self.structural_node }
    fn owned_bytes(&self) -> u64 {
        source_owner_bytes(self.node(), &self.source_authority, &self.source_identity, &self.qualified_declaration)
    }
}

impl IdentityRow for super::SelectedModelEnumShapeRow {
    fn copy_for_storage(&self, owner: &StorageBudget) -> Result<(Self, StorageLease), Stop> {
        RowCopy::new(owner)?.model_enum(self)
    }

    fn node(&self) -> &CheckedNodeId { &self.structural_node }
    fn owned_bytes(&self) -> u64 {
        self.cases.iter().fold(
            node_owned_bytes(self.node()).saturating_add(text_bytes(&self.selected_document)).saturating_add(text_bytes(&self.original_identity)).saturating_add(vector_bytes(&self.cases)),
            |bytes, case| bytes.saturating_add(text_bytes(&case.case)).saturating_add(node_owned_bytes(&case.structural_node)).saturating_add(text_bytes(&case.member_original_identity)),
        )
    }
}

impl IdentityRow for super::SelectedModelEnumDeclarationRow {
    fn node(&self) -> &CheckedNodeId { &self.structural_node }

    fn owned_bytes(&self) -> u64 {
        node_owned_bytes(self.node()).saturating_add(text_bytes(&self.selected_document)).saturating_add(text_bytes(&self.original_identity))
    }

    fn copy_for_storage(&self, owner: &StorageBudget) -> Result<(Self, StorageLease), Stop> {
        RowCopy::new(owner)?.enum_declaration(self)
    }
}

impl IdentityRow for super::SelectedModelEnumMemberRow {
    fn node(&self) -> &CheckedNodeId { &self.structural_node }

    fn owned_bytes(&self) -> u64 {
        node_owned_bytes(self.node()).saturating_add(node_owned_bytes(&self.declaration_node))
            .saturating_add(text_bytes(&self.selected_document))
            .saturating_add(text_bytes(&self.enum_original_identity))
            .saturating_add(text_bytes(&self.member_original_identity))
            .saturating_add(text_bytes(&self.case))
    }

    fn copy_for_storage(&self, owner: &StorageBudget) -> Result<(Self, StorageLease), Stop> {
        RowCopy::new(owner)?.enum_member(self)
    }
}

impl IdentityRow for super::SelectedModelUnionRow {
    fn copy_for_storage(&self, owner: &StorageBudget) -> Result<(Self, StorageLease), Stop> {
        RowCopy::new(owner)?.model_union(self)
    }

    fn node(&self) -> &CheckedNodeId { &self.structural_node }
    fn owned_bytes(&self) -> u64 {
        self.cases.iter().fold(
            node_owned_bytes(self.node()).saturating_add(text_bytes(&self.selected_document)).saturating_add(vector_bytes(&self.cases)),
            |bytes, case| bytes.saturating_add(text_bytes(&case.name)).saturating_add(match &case.payload {
                super::SelectedModelUnionPayload::None => 0,
                super::SelectedModelUnionPayload::Data { node, .. } => node_owned_bytes(node),
                super::SelectedModelUnionPayload::Clock { payload_type } => text_bytes(payload_type),
            }),
        )
    }
}

/// Copy an immutable text into an independently owned backing buffer.
pub(super) fn copy_text(value: &str, owner: &StorageBudget) -> Result<(Box<str>, StorageLease), Stop> {
    let lease = owner.reserve(value.len() as u64)?;
    let mut text = String::new();
    text.try_reserve_exact(value.len()).map_err(|_| Stop::Physical(PhysicalStop::Allocation {
        requested_bytes: value.len(),
    }))?;
    text.push_str(value);
    Ok((text.into_boxed_str(), lease))
}

/// Copy a structural key's owned path while sharing its immutable segments.
pub(super) fn copy_node(value: &CheckedNodeId, owner: &StorageBudget) -> Result<(CheckedNodeId, StorageLease), Stop> {
    let mut path = LeasedVec::with_capacity(owner, value.path.len())?;
    for segment in &value.path {
        path.push(segment.clone())?;
    }
    let (path, lease) = path.into_parts();
    Ok((CheckedNodeId { package: value.package.clone(), path, ordinal: value.ordinal }, lease))
}

pub(super) fn copy_declaration_row(row: &SelectedExactDeclarationRow, owner: &StorageBudget) -> Result<(SelectedExactDeclarationRow, StorageLease), Stop> {
    let (structural_node, mut lease) = copy_node(&row.structural_node, owner)?;
    let (selected_document, document) = copy_text(&row.selected_document, owner)?;
    let (original_identity, original) = copy_text(&row.original_identity, owner)?;
    lease.merge(document).expect("copied row uses one owner");
    lease.merge(original).expect("copied row uses one owner");
    Ok((SelectedExactDeclarationRow {
        structural_node,
        selected_document,
        form: row.form,
        original_identity,
        exact_identity: row.exact_identity.clone(),
    }, lease))
}

pub(super) fn copy_field_row(row: &SelectedExactFieldRow, owner: &StorageBudget) -> Result<(SelectedExactFieldRow, StorageLease), Stop> {
    let (record_node, mut lease) = copy_node(&row.record_node, owner)?;
    let (selected_document, document) = copy_text(&row.selected_document, owner)?;
    let (record_original_identity, record) = copy_text(&row.record_original_identity, owner)?;
    let (field_original_identity, field) = copy_text(&row.field_original_identity, owner)?;
    lease.merge(document).expect("copied row uses one owner");
    lease.merge(record).expect("copied row uses one owner");
    lease.merge(field).expect("copied row uses one owner");
    Ok((SelectedExactFieldRow {
        record_node,
        selected_document,
        record_original_identity,
        field_original_identity,
        member_id: row.member_id.clone(),
    }, lease))
}

fn length(value: usize) -> u128 {
    u128::try_from(value).unwrap_or(u128::MAX)
}

fn add(left: u128, right: u128) -> u128 {
    left.saturating_add(right)
}

/// One owned text buffer assembled from borrowed parts, including its container.
pub(super) fn text_parts(parts: &[&str]) -> u128 {
    parts
        .iter()
        .try_fold(1_u128, |units, part| units.checked_add(length(part.len())))
        .unwrap_or(u128::MAX)
}

fn text(value: &str) -> u128 {
    text_parts(&[value])
}

fn text_vec(values: &[Box<str>]) -> u128 {
    values
        .iter()
        .fold(1, |units, value| add(units, text(value)))
}

pub(super) fn node(value: &CheckedNodeId) -> u128 {
    value
        .path
        .iter()
        .fold(add(2, length(value.package.len())), |units, segment| {
            add(
                units,
                match segment {
                    CheckedNodePathSegment::Name(name) => text(name),
                    CheckedNodePathSegment::Node(_)
                    | CheckedNodePathSegment::Index(_)
                    | CheckedNodePathSegment::Operand(_)
                    | CheckedNodePathSegment::Dependency { .. } => 1,
                },
            )
        })
}

pub(super) fn enum_shape(value: &EnumShape) -> u128 {
    value
        .variants()
        .fold(1, |units, variant| add(units, add(1, text(variant.case()))))
}

pub(super) fn preflight_enum_shape(
    value: &EnumShape,
    budget: &mut NativeJoinBudget,
    at: &CheckedNodeId,
) -> Result<(), ExactTypeProjectionError> {
    for variant in value.variants() {
        check_text_bytes(budget.bounds(), variant.case().len()).map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        charge_native_work(
            budget,
            at,
            at,
            "native_enum_footprint",
            1,
        )?;
    }
    Ok(())
}

fn integer(value: &filament_exact::Integer) -> u128 {
    // FR-358 counts logical magnitude bytes, independently of inline storage
    // or physical limb reservation. Exact inspects even cold digits in place.
    add(1, u128::from(value.magnitude_bits()).div_ceil(8))
}

fn interval(value: &filament_exact::IntegerInterval) -> u128 {
    add(integer(value.lower()), integer(value.upper()))
}

fn effective(value: &EffectiveId) -> u128 {
    value.owner_chain().iter().fold(1, |units, original| {
        add(units, add(text(original.package()), text(original.node())))
    })
}

pub(super) fn effective_identity(value: &EffectiveId) -> u128 {
    effective(value)
}

pub(super) fn member_identity(value: &MemberId) -> u128 {
    add(
        text(value.member()),
        match value.owner() {
            MemberOwner::Node(_) => 1,
            MemberOwner::Effective(id) => effective(id),
        },
    )
}

pub(super) fn unit(value: &UnitId) -> u128 {
    match value {
        UnitId::Declared(_) => 1,
        UnitId::Compound(terms) => terms.iter().fold(1, |units, (_, exponent)| {
            add(units, add(1, integer(exponent)))
        }),
    }
}

/// Visit each nested type before using the producer witness.
pub(super) fn preflight_value_type(
    value: &ValueType,
    budget: &mut NativeJoinBudget,
    at: &CheckedNodeId,
) -> Result<(), ExactTypeProjectionError> {
    let mut current = value;
    loop {
        charge_native_work(budget, at, at, "native_type_footprint", 1)?;
        match current {
            ValueType::Option(payload) => current = payload,
            ValueType::Collection(collection) => current = collection.element(),
            ValueType::Map(map) => current = map.values(),
            ValueType::Enum(shape) => {
                return preflight_enum_shape(shape, budget, at);
            }
            ValueType::Reference(effective) => {
                preflight_effective(effective, budget, at)?;
                return Ok(());
            }
            ValueType::Quantity(unit_id) => {
                preflight_unit(unit_id, budget, at)?;
                return Ok(());
            }
            ValueType::CarriedQuantity(carried) => {
                preflight_unit(carried.unit(), budget, at)?;
                let numeric_work = match carried.carrier() {
                    QuantityCarrier::Decimal(_) | QuantityCarrier::Integer { .. } => 2,
                    QuantityCarrier::Rational(_) => 4,
                };
                charge_native_work(budget, at, at, "native_numeric_footprint", numeric_work)?;
                return Ok(());
            }
            ValueType::BoundedQuantity(bounded) => {
                preflight_unit(bounded.unit(), budget, at)?;
                for _ in bounded.min().into_iter().chain(bounded.max()) {
                    charge_native_work(budget, at, at, "native_quantity_footprint", 2)?;
                }
                return Ok(());
            }
            ValueType::Int(_) | ValueType::Decimal(_) => {
                charge_native_work(budget, at, at, "native_numeric_footprint", 2)?;
                return Ok(());
            }
            ValueType::Rational(_) => {
                charge_native_work(budget, at, at, "native_numeric_footprint", 4)?;
                return Ok(());
            }
            ValueType::Boolean
            | ValueType::Integer
            | ValueType::Float(_)
            | ValueType::Text(_)
            | ValueType::Bytes
            | ValueType::JsonObject
            | ValueType::ClockReference
            | ValueType::String
            | ValueType::Uuid
            | ValueType::Timestamp
            | ValueType::Composite(_)
            | ValueType::Population(_) => return Ok(()),
        }
    }
}

pub(super) fn preflight_effective(
    value: &EffectiveId,
    budget: &mut NativeJoinBudget,
    at: &CheckedNodeId,
) -> Result<(), ExactTypeProjectionError> {
    for original in value.owner_chain() {
        for text in [original.package(), original.node()] {
            check_text_bytes(budget.bounds(), text.len()).map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        }
        charge_native_work(
            budget,
            at,
            at,
            "native_effective_footprint",
            1,
        )?;
    }
    Ok(())
}

pub(super) fn preflight_unit(
    value: &UnitId,
    budget: &mut NativeJoinBudget,
    at: &CheckedNodeId,
) -> Result<(), ExactTypeProjectionError> {
    if let UnitId::Compound(terms) = value {
        for _ in terms.iter() {
            charge_native_work(budget, at, at, "native_unit_footprint", 1)?;
        }
    }
    Ok(())
}

pub(super) fn value_type(value: &ValueType) -> u128 {
    let mut units = 0_u128;
    let mut at = value;
    loop {
        units = add(units, 1);
        match at {
            ValueType::Int(bounds) => return add(units, interval(bounds)),
            ValueType::Rational(bounds) => {
                return add(
                    units,
                    add(interval(bounds.numerator()), interval(bounds.denominator())),
                );
            }
            ValueType::Decimal(bounds) => {
                return add(units, add(integer(bounds.lower()), integer(bounds.upper())));
            }
            ValueType::Enum(shape) => {
                return shape.variants().fold(add(units, 1), |sum, variant| {
                    add(sum, add(1, text(variant.case())))
                });
            }
            ValueType::Option(payload) => {
                units = add(units, 1);
                at = payload;
            }
            ValueType::Collection(collection) => {
                units = add(units, 2);
                at = collection.element();
            }
            ValueType::Map(map) => {
                units = add(units, 2);
                at = map.values();
            }
            ValueType::BoundedQuantity(bounded) => {
                let bounds = bounded.min().into_iter().chain(bounded.max());
                return bounds.fold(add(units, unit(bounded.unit())), |sum, quantity| {
                    let magnitude = quantity.magnitude();
                    add(
                        sum,
                        add(
                            integer(magnitude.numerator()),
                            integer(magnitude.denominator()),
                        ),
                    )
                });
            }
            ValueType::Quantity(unit_id) => return add(units, unit(unit_id)),
            ValueType::CarriedQuantity(carried) => {
                let carrier = match carried.carrier() {
                    QuantityCarrier::Decimal(bounds) => {
                        add(integer(bounds.lower()), integer(bounds.upper()))
                    }
                    QuantityCarrier::Integer { domain, .. } => interval(domain),
                    QuantityCarrier::Rational(bounds) => {
                        add(interval(bounds.numerator()), interval(bounds.denominator()))
                    }
                };
                return add(units, add(unit(carried.unit()), add(1, carrier)));
            }
            ValueType::Reference(id) => return add(units, effective(id)),
            ValueType::Boolean
            | ValueType::Integer
            | ValueType::String
            | ValueType::Uuid
            | ValueType::Timestamp
            | ValueType::Float(_)
            | ValueType::Text(_)
            | ValueType::Bytes
            | ValueType::JsonObject
            | ValueType::ClockReference
            | ValueType::Composite(_)
            | ValueType::Population(_) => return units,
        }
    }
}

pub(super) fn stage_declaration(row: &SelectedExactDeclarationRow) -> u128 {
    let base = add(
        add(
            add(2, node(&row.structural_node)),
            text(&row.selected_document),
        ),
        text(&row.original_identity),
    );
    add(
        base,
        match &row.exact_identity {
            SelectedExactIdentity::Object(id) => effective(id),
            SelectedExactIdentity::DeclaredUnit(id) => unit(id),
            SelectedExactIdentity::Record(_) | SelectedExactIdentity::Union(_) => 1,
        },
    )
}

pub(super) fn stage_owner_key(row: &SelectedExactDeclarationRow) -> u128 {
    add(
        add(1, text(&row.selected_document)),
        text(&row.original_identity),
    )
}

pub(super) fn stage_field(row: &SelectedExactFieldRow) -> u128 {
    add(
        add(
            add(add(2, node(&row.record_node)), text(&row.selected_document)),
            text(&row.record_original_identity),
        ),
        add(
            text(&row.field_original_identity),
            text(row.member_id.member()),
        ),
    )
}

pub(super) fn stage_field_key(row: &SelectedExactFieldRow) -> u128 {
    add(
        add(1, node(&row.record_node)),
        text(&row.field_original_identity),
    )
}

pub(super) fn source_union(row: &SelectedSourceUnionRow) -> u128 {
    let mut units = add(4, node(&row.structural_node));
    units = add(units, text(&row.source_authority));
    units = add(units, text(&row.source_identity));
    units = add(units, text_vec(&row.qualified_declaration));
    units = add(units, 1);
    for member in &row.members {
        units = add(
            units,
            add(
                2,
                add(
                    text(member.member.identifier()),
                    text(member.member.variant().case()),
                ),
            ),
        );
        units = add(
            units,
            member
                .payload_nodes
                .iter()
                .fold(1, |sum, id| add(sum, node(id))),
        );
        units = add(
            units,
            member
                .payload
                .iter()
                .fold(1, |sum, value| add(sum, value_type(value))),
        );
    }
    units
}

pub(super) fn source_record(row: &SelectedSourceRecordRow) -> u128 {
    let mut units = add(3, node(&row.structural_node));
    units = add(units, text(&row.source_authority));
    units = add(units, text(&row.source_identity));
    units = add(units, text_vec(&row.qualified_declaration));
    units = add(units, 1);
    for member in &row.members {
        units = add(units, 2);
        units = add(units, text(&member.original_member_identity));
        units = add(units, text(&member.admitted_name));
        if let Some(type_node) = &member.type_node {
            units = add(units, node(type_node));
        }
        if let Some(exact) = &member.value_type {
            units = add(units, value_type(exact));
        }
        units = add(units, member.member_type.as_deref().map_or(0, text));
        units = add(units, member.collections.len() as u128);
    }
    units
}

pub(super) fn source_tuple(row: &SelectedSourceTupleRow) -> u128 {
    let mut units = add(3, node(&row.structural_node));
    units = add(units, text(&row.source_authority));
    units = add(units, text(&row.source_identity));
    units = add(units, text_vec(&row.qualified_declaration));
    units = add(units, 1);
    for position in &row.positions {
        units = add(units, 1);
        if let Some(type_node) = &position.type_node {
            units = add(units, node(type_node));
        }
        if let Some(exact) = &position.value_type {
            units = add(units, value_type(exact));
        }
        units = add(units, position.member_type.as_deref().map_or(0, text));
        units = add(units, position.collections.len() as u128);
    }
    units
}

pub(super) fn source_enum(row: &SelectedSourceEnumRow) -> u128 {
    let declaration = &row.declaration;
    let mut units = add(4, node(&declaration.structural_node));
    units = add(units, text(&declaration.source_authority));
    units = add(units, text(&declaration.source_identity));
    units = add(units, text_vec(&declaration.qualified_declaration));
    units = declaration
        .shape
        .variants()
        .fold(units, |sum, variant| add(sum, add(1, text(variant.case()))));
    for member in &row.members {
        units = add(units, 3);
        units = add(units, node(&member.structural_node));
        units = add(units, text(&member.source_authority));
        units = add(units, text(&member.source_identity));
        units = add(units, node(&member.declaration_node));
        units = add(units, text_vec(&member.declaration_qualified_name));
        units = add(units, text(&member.case));
        units = add(units, text(member.variant.case()));
    }
    units
}

pub(super) fn source_collection(row: &SelectedSourceCollectionRow) -> u128 {
    add(
        add(
            add(1, node(&row.structural_node)),
            add(node(&row.base_node), node(&row.element_node)),
        ),
        add(
            row.key_node.as_ref().map_or(0, node),
            value_type(&row.value_type),
        ),
    )
}

/// One new map plus every copied key, entry and shared row handle.
pub(super) fn prior_arc_map<T>(map: &BTreeMap<CheckedNodeId, Arc<T>>) -> u128 {
    map.keys()
        .fold(1, |units, key| add(units, add(2, node(key))))
}

/// One selected value with its nine shared maps/vectors and admission handle.
pub(super) const fn selected_clone() -> u128 {
    10
}

/// Nine newly owned map/vector containers and their nine Arc handles, five
/// temporary uniqueness containers, and the retained admission-binding handle.
pub(super) const fn stage_selection() -> u128 {
    9 * 2 + 5 + 1
}

pub(super) fn runtime_tuple(row: &super::SelectedTupleDeclarationRow) -> u128 {
    add(
        add(
            add(node(&row.structural_node), text(&row.selected_document)),
            text(&row.original_identity),
        ),
        2,
    )
}
pub(super) fn runtime_source_unit(row: &super::SelectedSourceUnitRow) -> u128 {
    add(
        add(
            add(
                add(node(&row.structural_node), text(&row.source_authority)),
                text(&row.source_identity),
            ),
            text_vec(&row.qualified_declaration),
        ),
        add(unit(&row.unit_id), 1),
    )
}
pub(super) fn model_enum_declaration(row: &super::SelectedModelEnumDeclarationRow) -> u128 {
    add(
        add(
            add(node(&row.structural_node), text(&row.selected_document)),
            text(&row.original_identity),
        ),
        2,
    )
}
pub(super) fn model_enum_member(row: &super::SelectedModelEnumMemberRow) -> u128 {
    let base = add(node(&row.structural_node), node(&row.declaration_node));
    [
        &row.selected_document,
        &row.enum_original_identity,
        &row.member_original_identity,
        &row.case,
    ]
    .iter()
    .fold(add(base, 2), |units, value| add(units, text(value)))
}
pub(super) fn model_enum_shape(row: &super::SelectedModelEnumShapeRow) -> u128 {
    let base = add(
        add(
            add(node(&row.structural_node), text(&row.selected_document)),
            text(&row.original_identity),
        ),
        add(enum_shape(&row.shape), 3),
    );
    row.cases.iter().fold(base, |units, case| {
        add(
            units,
            add(
                add(
                    add(node(&case.structural_node), text(&case.case)),
                    text(&case.member_original_identity),
                ),
                add(2, text(case.variant.case())),
            ),
        )
    })
}

/// One staged model-union row: its node, texts, the shared type handle and settled
/// key (one handle unit each), cases (each with its shared member declaration
/// handle) and payloads.
pub(super) fn model_union(row: &super::exact_projection::SelectedModelUnionRow) -> u128 {
    use super::exact_projection::SelectedModelUnionPayload as Payload;
    let mut units = add(8, node(&row.structural_node));
    units = add(units, text(&row.selected_document));
    for case in &row.cases {
        units = add(units, 7);
        units = add(units, text(&case.name));
        units = add(units, text(case.original_case.package()));
        units = add(units, text(case.original_case.node()));
        units = add(units, text(case.member.identifier()));
        units = add(
            units,
            match &case.payload {
                Payload::None => 1,
                Payload::Clock { payload_type } => text(payload_type),
                Payload::Data {
                    node: payload,
                    original_type,
                } => add(node(payload), value_type(original_type)),
            },
        );
    }
    units
}

#[cfg(test)]
mod map_copy_tests {
    use super::*;
    use filament_exact::{Integer, IntegerInterval, MapType};
    use ix_trace_rs::trace;

    #[trace("TC-473", "FR-357-AC-20")]
    #[test]
    fn cold_map_integer_logical_inspection_allocates_nothing_and_distinguishes_owned_copy() {
        for lower in [
            "170141183460469231731687303715884105728",
            "-170141183460469231731687303715884105729",
        ] {
            let lower = crate::exact_fixture::integer(lower);
            let upper =
                crate::exact_fixture::integer("999999999999999999999999999999999999999999999");
            let endpoints = crate::exact_fixture::interval(lower, upper).unwrap();
            // Integer's clone uses its fallible owned-copy representation, leaving
            // a cold lazy image even when interval construction compared endpoints.
            let cold = crate::exact_fixture::map(
                MapType::new(ValueType::String, ValueType::Int(endpoints), None)
                    .expect("a string map key is a leaf"),
            );
            let ValueType::Map(map) = &cold else {
                panic!("map")
            };
            let ValueType::Int(interval) = map.values() else {
                panic!("bounded integer")
            };
            let payload =
                interval.lower().copy_footprint().bytes + interval.upper().copy_footprint().bytes;
            assert!(payload > 0);
            let mut units = 0;
            let inspection = allocation_counter::measure(|| units = value_type(&cold));
            assert_eq!(
                inspection.count_total, 0,
                "cold storage inspection must not materialize integer caches"
            );
            let owner = crate::exact_fixture::storage();
            let copied = interval
                .checked_copy(&crate::exact_fixture::bounds(), &owner)
                .unwrap();
            assert!(owner.live() >= u64::try_from(payload).unwrap());
            assert_eq!(&copied, interval);
            drop(copied);
            assert_eq!(owner.live(), 0);
            assert_eq!(
                units,
                6 + 16 + 19,
                "map, interval and endpoint slots plus logical magnitude bytes"
            );
            assert_eq!(interval.lower().magnitude_bits(), 128);
            assert_eq!(interval.upper().magnitude_bits(), 150);
            assert_eq!(payload, 16 + 20, "owned copies reserve whole limbs");
        }
    }
}
