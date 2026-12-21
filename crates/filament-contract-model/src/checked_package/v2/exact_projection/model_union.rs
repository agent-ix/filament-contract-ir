// SPDX-License-Identifier: AGPL-3.0-or-later
//! FR-830: the selected model-union witness rows and the native join that
//! admits them beside the selected model-tuple rows.
//!
//! The reader validates consistency and preserves the producer's opaque
//! identities; it does NOT claim provenance authentication from parsing. A row
//! set that passes every join is admitted whether or not the producer that wrote
//! it held the declaration.

use super::super::model_members::{
    DeclarationForm, MemberType, NativeName, NativeTypeRef, NodeAlloc,
};
use super::super::native_join_storage as storage;
use super::super::{CheckedNodeId, CheckedPackageV2, NativeJoinLocusSource};
use super::{
    ExactTypeProjectionBoundedError, ExactTypeProjectionError, ExactTypeProjectionErrorCode,
    ProjectionBudget, SelectedExactIdentities, SelectedExactIdentity,
    SelectedTupleDeclarationRow,
};
use filament_exact::{
    Bounds, Needed, NodeKey, OriginalDeclarationKey, PhysicalStop, QuantityCarrier, Stop,
    StorageBudget, StorageLease, UnionMember, UnitId, ValueType,
};

type Res<T> = Result<T, ExactTypeProjectionError>;

/// One case's payload, in one of the three closed forms of FR-830.
#[derive(Clone, Debug, Eq, PartialEq)]
#[allow(clippy::large_enum_variant)] // the public row carries the original value type inline
pub enum SelectedModelUnionPayload {
    /// A nullary case with no `payloadType`.
    None,
    /// A case whose alias-resolved payload is any admitted type but Clock.
    Data {
        /// The package node FR-322 step 4 gives the payload type.
        node: CheckedNodeId,
        /// The producer's original value type of the payload.
        original_type: std::sync::Arc<ValueType>,
    },
    /// A case whose payload is Clock: data arity 0, never a nullary case, and
    /// carrying neither a node nor an original value type.
    Clock {
        /// The Clock identity, `ix://filament/native/Clock`.
        payload_type: Box<str>,
    },
}

/// One complete case of a selected model union.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedModelUnionCaseRow {
    /// The case's index in ascending UTF-8 byte order of `name`.
    pub rank: u64,
    /// The case's authored index among the selected document's variants.
    pub position: u64,
    /// The case name.
    pub name: Box<str>,
    /// The selected document's declaration key of the case; never an enum
    /// `VariantId` and never a case node.
    pub original_case: OriginalDeclarationKey,
    /// The sealed union member: `declaration` equals the row's `settled_key`.
    pub member: UnionMember,
    /// The case payload.
    pub payload: SelectedModelUnionPayload,
}

/// One selected model union's producer witness.
///
/// IR validates the structural join, the case census and the payload
/// correspondence. The opaque keys are the producer's: a caller-created row
/// establishes consistency only, never provenance.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedModelUnionRow {
    /// The union's `model`/`variant_type` node.
    pub structural_node: CheckedNodeId,
    /// The identity of the node's `ModelOwner`.
    pub selected_document: Box<str>,
    /// The producer's original composite type key, named by `composite`.
    pub type_handle: NodeKey,
    /// The settled declaration key the sealed members carry.
    pub settled_key: NodeKey,
    /// Every case, in ascending UTF-8 byte order of name.
    pub cases: Vec<SelectedModelUnionCaseRow>,
}

/// The extent of one model-union join.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModelUnionScope<'a> {
    /// Every union-family and tuple node of the package needs its row.
    Full,
    /// Only the closure of this node needs rows.
    Reached(&'a CheckedNodeId),
}

fn fail(
    budget: &mut ProjectionBudget<'_>,
    code: ExactTypeProjectionErrorCode,
    node: &CheckedNodeId,
    pointer: &str,
) -> ExactTypeProjectionError {
    budget.diagnostic(code, node, Some(node), pointer)
}

/// A row names a node the package does not hold: `unknown_node` for a node of
/// this package or of a selected model document, `foreign_node` for any other
/// package. This classification is local to the FR-830 channels; the shared
/// selected-declaration helpers keep their own.
fn absent_node(
    package: &CheckedPackageV2,
    budget: &mut ProjectionBudget<'_>,
    node: &CheckedNodeId,
    pointer: &str,
) -> ExactTypeProjectionError {
    let code = if node.package.as_ref() == package.wire.name.as_ref()
        || package.models.selected_model(&node.package).is_some()
    {
        ExactTypeProjectionErrorCode::UnknownNode
    } else {
        ExactTypeProjectionErrorCode::ForeignNode
    };
    fail(budget, code, node, pointer)
}

/// Admit each text against the caller's text dimension.
fn check_texts(budget: &ProjectionBudget<'_>, texts: &[&str]) -> Res<()> {
    for text in texts {
        storage::check_text_bytes(&budget.bounds, text.len()).map_err(ProjectionBudget::stopped)?;
    }
    Ok(())
}

fn preflight_value_type(
    value: &ValueType,
    budget: &mut ProjectionBudget<'_>,
    at: &CheckedNodeId,
) -> Res<()> {
    let mut current = value;
    loop {
        budget.charge(at, at, "native_type_footprint", 1)?;
        match current {
            ValueType::Option(payload) => current = payload.payload(),
            ValueType::Collection(collection) => current = collection.element(),
            ValueType::Map(map) => current = map.values(),
            ValueType::Enum(shape) => {
                for variant in shape.variants() {
                    storage::check_text_bytes(budget.bounds(), variant.case().len())
                        .map_err(ProjectionBudget::stopped)?;
                    budget.charge(at, at, "native_enum_footprint", 1)?;
                }
                return Ok(());
            }
            ValueType::Reference(effective) => {
                for original in effective.owner_chain() {
                    check_texts(budget, &[original.package(), original.node()])?;
                    budget.charge(at, at, "native_effective_footprint", 1)?;
                }
                return Ok(());
            }
            ValueType::Quantity(unit) => return preflight_unit(unit, budget, at),
            ValueType::CarriedQuantity(carried) => {
                preflight_unit(carried.unit(), budget, at)?;
                let work = match carried.carrier() {
                    QuantityCarrier::Decimal(_) | QuantityCarrier::Integer { .. } => 2,
                    QuantityCarrier::Rational(_) => 4,
                };
                budget.charge(at, at, "native_numeric_footprint", work)?;
                return Ok(());
            }
            ValueType::BoundedQuantity(bounded) => {
                preflight_unit(bounded.unit(), budget, at)?;
                for _ in bounded.min().into_iter().chain(bounded.max()) {
                    budget.charge(at, at, "native_quantity_footprint", 2)?;
                }
                return Ok(());
            }
            ValueType::Int(_) | ValueType::Decimal(_) => {
                budget.charge(at, at, "native_numeric_footprint", 2)?;
                return Ok(());
            }
            ValueType::Rational(_) => {
                budget.charge(at, at, "native_numeric_footprint", 4)?;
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

fn preflight_unit(
    unit: &UnitId,
    budget: &mut ProjectionBudget<'_>,
    at: &CheckedNodeId,
) -> Res<()> {
    if let UnitId::Compound(terms) = unit {
        for _ in terms.iter() {
            budget.charge(at, at, "native_unit_footprint", 1)?;
        }
    }
    Ok(())
}

/// The model-union join's allocation hooks for the member-type id derivation:
/// every block is reserved from the caller's live storage owner,
/// before it is allocated, at the payload node it is derived for.
struct PayloadNodeAlloc<'a, 'b> {
    budget: &'a mut ProjectionBudget<'b>,
    at: &'a CheckedNodeId,
    retained: StorageLease,
    scratch: StorageLease,
}

impl NodeAlloc for PayloadNodeAlloc<'_, '_> {
    type Error = ExactTypeProjectionError;

    fn request(&mut self, bytes: usize, form: &'static str) -> Res<()> {
        if bytes == 0 {
            return Ok(());
        }
        self.budget.charge(self.at, self.at, form, 1)?;
        let lease = self
            .budget
            .storage
            .reserve(bytes as u64)
            .map_err(ProjectionBudget::stopped)?;
        self.retained
            .merge(lease)
            .expect("derived node uses one owner");
        Ok(())
    }

    fn text(&mut self, text: &str, form: &'static str) -> Res<std::sync::Arc<str>> {
        self.request(
            crate::checked_package::shared::arc_str_bytes(text.len()),
            form,
        )?;
        Ok(std::sync::Arc::from(text))
    }

    fn vec<T>(&mut self, capacity: usize, form: &'static str) -> Res<Vec<T>> {
        self.request(capacity.saturating_mul(std::mem::size_of::<T>()), form)?;
        let mut result = Vec::new();
        result.try_reserve_exact(capacity).map_err(|_| {
            ProjectionBudget::stopped(
                Stop::Physical(PhysicalStop::Allocation {
                    requested_bytes: capacity.saturating_mul(std::mem::size_of::<T>()),
                }),
            )
        })?;
        Ok(result)
    }

    fn push<T>(&mut self, list: &mut Vec<T>, item: T, form: &'static str) -> Res<()> {
        if list.len() == list.capacity() {
            self.budget.charge(self.at, self.at, form, 1)?;
            let target = list.capacity().saturating_mul(2).max(4);
            let bytes = target
                .checked_mul(std::mem::size_of::<T>())
                .ok_or_else(|| {
                    ProjectionBudget::stopped(
                        Stop::Physical(PhysicalStop::Capacity {
                            requested: Needed::Unrepresentable,
                        }),
                    )
                })?;
            let incoming = self
                .budget
                .storage
                .reserve(bytes as u64)
                .map_err(ProjectionBudget::stopped)?;
            list.try_reserve_exact(target - list.len()).map_err(|_| {
                ProjectionBudget::stopped(
                    Stop::Physical(PhysicalStop::Allocation {
                        requested_bytes: bytes,
                    }),
                )
            })?;
            self.scratch = incoming;
        }
        list.push(item);
        Ok(())
    }

    fn clone_id(&mut self, id: &CheckedNodeId, form: &'static str) -> Res<CheckedNodeId> {
        self.budget.charge(self.at, self.at, form, 1)?;
        let (id, lease) = storage::copy_node(id, &self.budget.storage)
            .map_err(ProjectionBudget::stopped)?;
        self.retained
            .merge(lease)
            .expect("derived node uses one owner");
        Ok(id)
    }
}

#[derive(Debug, Eq, PartialEq)]
enum PayloadNode<'a> {
    Borrowed(&'a CheckedNodeId),
    Owned(storage::Leased<CheckedNodeId>),
}

impl AsRef<CheckedNodeId> for PayloadNode<'_> {
    fn as_ref(&self) -> &CheckedNodeId {
        match self {
            Self::Borrowed(node) => node,
            Self::Owned(node) => node,
        }
    }
}

fn at_locus(
    budget: &mut ProjectionBudget<'_>,
    source: NativeJoinLocusSource,
    form: &'static str,
) {
    budget.set_active_locus(Some(super::super::NativeJoinLocus { source, form }));
}

/// Locate the following closure charges at the admitted graph node being
/// closed: a reached closure walks package nodes, not sidecar rows, so the node
/// is the actual coordinate of the edge examined.
fn at_closure_node(
    package: &CheckedPackageV2,
    budget: &mut ProjectionBudget<'_>,
    node: &CheckedNodeId,
    form: &'static str,
) {
    let _ = (package, node);
    at_locus(budget, NativeJoinLocusSource::Package, form);
}

/// The one package node a member type's edge names, when it names one.
fn member_target(member: &MemberType) -> Option<&CheckedNodeId> {
    let mut current = member;
    loop {
        match current {
            MemberType::Option(inner) => current = inner,
            MemberType::Collection { element, .. } => current = element,
            MemberType::Record(id)
            | MemberType::Tuple(id)
            | MemberType::Variant(id)
            | MemberType::Reference(id) => return Some(id),
            _ => return None,
        }
    }
}

/// The sidecar channel a handle owner row belongs to; tuples are joined first.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Channel {
    Tuple,
    Union,
}

/// The owner of one indexed key handle.
#[derive(Clone, Copy)]
enum Owner<'a> {
    /// A witness this selection already retains, by its structural node.
    Retained(&'a CheckedNodeId),
    /// A supplied row, by channel and its original sidecar index.
    Row(Channel, usize),
}

/// Every key handle of every retained witness and of every supplied tuple and
/// union row, indexed once with borrowed keys.
struct HandleIndex<'a>(storage::LeasedVec<(&'a NodeKey, Owner<'a>)>);

impl<'a> HandleIndex<'a> {
    /// Index one handle: its work, then its container storage, before it lands.
    fn add(
        &mut self,
        first: &CheckedNodeId,
        at: &CheckedNodeId,
        key: &'a NodeKey,
        owner: Owner<'a>,
        form: &'static str,
        budget: &mut ProjectionBudget<'_>,
    ) -> Res<()> {
        budget.charge(first, at, form, 1)?;
        let index = self.0.partition_point(|(prior, _)| *prior <= key);
        self.0
            .insert(index, (key, owner))
            .map_err(ProjectionBudget::stopped)
    }
}

/// The nodes a join inspects: all of them, or a closure.
enum InScope<'c, 'p> {
    Full,
    Walked(storage::LeasedVec<&'p CheckedNodeId>),
    Given(&'c [CheckedNodeId]),
}

impl InScope<'_, '_> {
    fn contains(&self, node: &CheckedNodeId) -> bool {
        match self {
            Self::Full => true,
            Self::Walked(set) => set.binary_search(&node).is_ok(),
            Self::Given(set) => set.binary_search(node).is_ok(),
        }
    }
}

/// The internal extent of one join: the public scope, or a closure the caller
/// already walked under the same budget.
#[derive(Clone, Copy)]
pub(in crate::checked_package::v2) enum Extent<'a> {
    Full,
    Requested(&'a CheckedNodeId),
    Set(&'a [CheckedNodeId]),
}

/// How one coverage node refuses when it has no row.
struct Coverage {
    pointer: &'static str,
    tuple: bool,
}

impl SelectedExactIdentities {
    fn check_model_union_binding(
        &self,
        package: &CheckedPackageV2,
        budget: &mut ProjectionBudget<'_>,
        at: &CheckedNodeId,
    ) -> Res<()> {
        budget.charge(at, at, "identity_package_binding", 1)?;
        let Some(binding) = package.admission_binding.as_ref() else {
            return Err(fail(
                budget,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                at,
                "/admission_binding",
            ));
        };
        if self.binding.as_ref().is_some_and(|claimed| claimed != binding) {
            return Err(fail(
                budget,
                ExactTypeProjectionErrorCode::ForeignNode,
                at,
                "/admission_binding",
            ));
        }
        budget.charge(at, at, "identity_admitted_buffers", 7)?;
        if !binding.retains(package) {
            return Err(fail(
                budget,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                at,
                "/admission_binding",
            ));
        }
        Ok(())
    }

    fn runtime_denied(budget: &ProjectionBudget<'_>, stop: Stop) -> ExactTypeProjectionError {
        let _ = budget;
        ProjectionBudget::stopped(stop)
    }

    /// The members a visited declaration scans: its cases, tuple positions or
    /// effective fields, plus the node itself.
    fn model_union_scan_units(package: &CheckedPackageV2, id: &CheckedNodeId) -> u128 {
        let Some(entry) = package.models.selected_declaration_entry(id) else {
            return 1;
        };
        let Some(model) = package.models.selected_models().get(entry.selection) else {
            return 1;
        };
        let members = match entry.form {
            DeclarationForm::VariantType => model
                .variant_types
                .get(&entry.node)
                .map_or(0, |cases| cases.len()),
            DeclarationForm::TupleValueType => model
                .tuple_types
                .get(&entry.node)
                .map_or(0, |positions| positions.len()),
            DeclarationForm::RecordValueType => package
                .models
                .selected_record_fields(id)
                .map_or(0, |(_, fields)| fields.len()),
            DeclarationForm::ObjectType => package
                .models
                .selected_object_fields(id)
                .map_or(0, |(_, fields)| fields.len()),
            _ => 0,
        };
        1u128.saturating_add(u128::try_from(members).unwrap_or(u128::MAX))
    }

    /// Enter one newly visited declaration: its whole scan (node, cases,
    /// positions or fields) is reserved as work and its set entry and stack slot as
    /// storage before either is made. The node is borrowed from the package.
    fn model_union_enter<'p>(
        package: &CheckedPackageV2,
        target: &'p CheckedNodeId,
        start: &CheckedNodeId,
        visited: &mut storage::LeasedVec<&'p CheckedNodeId>,
        pending: &mut storage::LeasedVec<&'p CheckedNodeId>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Res<()> {
        at_closure_node(package, budget, target, "model_union_closure_node");
        let units = Self::model_union_scan_units(package, target);
        budget.charge(start, target, "model_union_closure_node", units)?;
        visited
            .insert_unique(target)
            .map_err(ProjectionBudget::stopped)?;
        pending
            .push(target)
            .map_err(ProjectionBudget::stopped)?;
        Ok(())
    }

    /// Follow one typed member's edge. One edge per typed member is reserved (a
    /// scalar leaf's edge ends at its type node); only a declaration or
    /// reference target is entered, and the edge is the last charge of its step.
    fn model_union_follow<'p>(
        package: &'p CheckedPackageV2,
        member: &MemberType,
        at: &CheckedNodeId,
        start: &CheckedNodeId,
        visited: &mut storage::LeasedVec<&'p CheckedNodeId>,
        pending: &mut storage::LeasedVec<&'p CheckedNodeId>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Res<()> {
        // A Clock payload names no node: it has no edge.
        if matches!(member, MemberType::Clock) {
            return Ok(());
        }
        if let Some(node) = member_target(member).and_then(|target| package.node(target)) {
            if !visited.binary_search(&&node.node_id).is_ok() {
                Self::model_union_enter(package, &node.node_id, start, visited, pending, budget)?;
            }
        }
        at_closure_node(package, budget, at, "model_union_closure_edge");
        budget.charge(start, at, "model_union_closure_edge", 1)
    }

    /// The closure of `start`: case payloads, tuple positions and record or
    /// object field types, each node expanded once, each edge examined once.
    /// Every set entry and stack slot is reserved before it is made; the nodes are
    /// borrowed from the package, never cloned.
    fn model_union_closure<'p>(
        package: &'p CheckedPackageV2,
        start: &CheckedNodeId,
        budget: &mut ProjectionBudget<'_>,
    ) -> Res<storage::LeasedVec<&'p CheckedNodeId>> {
        let Some(start_node) = package.node(start) else {
            return Err(absent_node(package, budget, start, "/scope/request"));
        };
        at_closure_node(package, budget, start, "model_union_closure");
        let mut visited = storage::LeasedVec::with_capacity(budget.storage(), 0)
            .map_err(ProjectionBudget::stopped)?;
        let mut pending = storage::LeasedVec::with_capacity(budget.storage(), 0)
            .map_err(ProjectionBudget::stopped)?;
        Self::model_union_enter(
            package,
            &start_node.node_id,
            start,
            &mut visited,
            &mut pending,
            budget,
        )?;
        while let Some(id) = pending.pop() {
            let Some(entry) = package.models.selected_declaration_entry(id) else {
                continue;
            };
            let Some(model) = package.models.selected_models().get(entry.selection) else {
                continue;
            };
            match entry.form {
                DeclarationForm::VariantType => {
                    if let Some(cases) = model.variant_types.get(&entry.node) {
                        for case in cases.values() {
                            let Some(payload) = &case.payload else {
                                continue;
                            };
                            at_closure_node(package, budget, id, "model_union_closure_type");
                            let member = model
                                .element_type_runtime_bounded(
                                    payload,
                                    budget.bounds(),
                                    budget.storage(),
                                )
                                .map_err(|stop| Self::runtime_denied(budget, stop))?;
                            if let Some(member) = member {
                                Self::model_union_follow(
                                    package,
                                    &member,
                                    id,
                                    start,
                                    &mut visited,
                                    &mut pending,
                                    budget,
                                )?;
                            }
                        }
                    }
                }
                DeclarationForm::TupleValueType => {
                    if let Some(positions) = model.tuple_types.get(&entry.node) {
                        for position in positions {
                            at_closure_node(package, budget, id, "model_union_closure_type");
                            let member = model
                                .element_type_runtime_bounded(
                                    position,
                                    budget.bounds(),
                                    budget.storage(),
                                )
                                .map_err(|stop| Self::runtime_denied(budget, stop))?;
                            if let Some(member) = member {
                                Self::model_union_follow(
                                    package,
                                    &member,
                                    id,
                                    start,
                                    &mut visited,
                                    &mut pending,
                                    budget,
                                )?;
                            }
                        }
                    }
                }
                DeclarationForm::RecordValueType => {
                    if let Some((_, fields)) = package.models.selected_record_fields(id) {
                        for field in fields {
                            if let Some(member) = field.member_type {
                                Self::model_union_follow(
                                    package,
                                    member,
                                    id,
                                    start,
                                    &mut visited,
                                    &mut pending,
                                    budget,
                                )?;
                            }
                        }
                    }
                }
                DeclarationForm::ObjectType => {
                    if let Some((_, fields)) = package.models.selected_object_fields(id) {
                        for field in fields {
                            if let Some(member) = field.member_type {
                                Self::model_union_follow(
                                    package,
                                    member,
                                    id,
                                    start,
                                    &mut visited,
                                    &mut pending,
                                    budget,
                                )?;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(visited)
    }

    /// Index every retained witness handle and the handles of every supplied
    /// tuple and union row, across both channels, before the first row.
    fn model_union_handle_index<'a>(
        &'a self,
        tuple_rows: &'a [SelectedTupleDeclarationRow],
        union_rows: &'a [SelectedModelUnionRow],
        first: &CheckedNodeId,
        budget: &mut ProjectionBudget<'_>,
    ) -> Res<HandleIndex<'a>> {
        at_locus(
            budget,
            NativeJoinLocusSource::Package,
            "model_union_handle_index",
        );
        let mut index = HandleIndex(
            storage::LeasedVec::with_capacity(budget.storage(), 0)
                .map_err(ProjectionBudget::stopped)?,
        );
        let form = "model_union_handle";
        for row in self.declarations.values() {
            let node = &row.structural_node;
            match &row.exact_identity {
                SelectedExactIdentity::Record(key)
                | SelectedExactIdentity::Union(key)
                | SelectedExactIdentity::DeclaredUnit(UnitId::Declared(key)) => {
                    index.add(first, node, key, Owner::Retained(node), form, budget)?
                }
                _ => budget.charge(first, node, form, 1)?,
            }
        }
        for (id, row) in self.admitted_tuples.iter() {
            index.add(first, id, &row.node_key, Owner::Retained(id), form, budget)?;
        }
        for (id, row) in self.admitted_source_units.iter() {
            if let UnitId::Declared(key) = &row.unit_id {
                index.add(first, id, key, Owner::Retained(id), form, budget)?;
            }
        }
        for (id, row) in self.source_unions.iter() {
            index.add(
                first,
                id,
                &row.type_handle,
                Owner::Retained(id),
                form,
                budget,
            )?;
            index.add(
                first,
                id,
                &row.settled_key,
                Owner::Retained(id),
                form,
                budget,
            )?;
        }
        for (id, row) in self.source_records.iter() {
            index.add(
                first,
                id,
                &row.record_key,
                Owner::Retained(id),
                form,
                budget,
            )?;
        }
        for (id, row) in self.source_tuples.iter() {
            index.add(
                first,
                id,
                &row.type_handle,
                Owner::Retained(id),
                form,
                budget,
            )?;
        }
        for (id, row) in self.source_enums.iter() {
            let key = &row.declaration.node_key;
            index.add(first, id, key, Owner::Retained(id), form, budget)?;
        }
        for (id, row) in self.model_enum_shapes.iter() {
            index.add(first, id, &row.node_key, Owner::Retained(id), form, budget)?;
            for case in &row.cases {
                let node = &case.structural_node;
                let key = &case.member_key;
                index.add(first, node, key, Owner::Retained(node), form, budget)?;
            }
        }
        for (id, row) in self.model_unions.iter() {
            index.add(
                first,
                id,
                &row.type_handle,
                Owner::Retained(id),
                form,
                budget,
            )?;
            index.add(
                first,
                id,
                &row.settled_key,
                Owner::Retained(id),
                form,
                budget,
            )?;
        }
        for (k, row) in tuple_rows.iter().enumerate() {
            at_locus(
                budget,
                NativeJoinLocusSource::ModelTupleRow(k),
                "model_tuple_handle",
            );
            let owner = Owner::Row(Channel::Tuple, k);
            let node = &row.structural_node;
            index.add(
                first,
                node,
                &row.node_key,
                owner,
                "model_tuple_handle",
                budget,
            )?;
        }
        for (k, row) in union_rows.iter().enumerate() {
            at_locus(
                budget,
                NativeJoinLocusSource::ModelUnionRow(k),
                "model_union_handle",
            );
            let owner = Owner::Row(Channel::Union, k);
            let node = &row.structural_node;
            index.add(first, node, &row.type_handle, owner, form, budget)?;
            if row.settled_key != row.type_handle {
                index.add(first, node, &row.settled_key, owner, form, budget)?;
            }
        }
        Ok(index)
    }

    /// Join the selected model-tuple rows and then the selected model-union
    /// rows to this package under the caller's one shared budget.
    ///
    /// Tuple rows are joined first because a union payload reads its tuple's
    /// witness. Under [`ModelUnionScope::Reached`] only rows of the closure of
    /// the requested node are joined, inspected and retained; the preflight
    /// handle index and the common pass still read and visit every supplied row.
    /// The result is published whole or not at all. The caller's budget is
    /// never reset; its previous active locus is restored on return.
    ///
    /// The reader validates consistency and preserves the producer's opaque
    /// identities; it does NOT claim provenance authentication from parsing.
    fn with_model_union_rows_inner(
        &self,
        package: &CheckedPackageV2,
        tuple_rows: &[SelectedTupleDeclarationRow],
        union_rows: &[SelectedModelUnionRow],
        scope: ModelUnionScope<'_>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        let first = match scope {
            ModelUnionScope::Reached(requested) => Some(requested),
            ModelUnionScope::Full => None,
        }
        .or_else(|| tuple_rows.first().map(|row| &row.structural_node))
        .or_else(|| union_rows.first().map(|row| &row.structural_node))
        .or_else(|| package.resolved_graph().nodes.first().map(|n| &n.node_id));
        let Some(first) = first else {
            return Ok(self.clone());
        };
        let extent = match scope {
            ModelUnionScope::Full => Extent::Full,
            ModelUnionScope::Reached(requested) => Extent::Requested(requested),
        };
        self.join_model_unions_framed(package, tuple_rows, union_rows, extent, first, budget)
    }

    /// Join selected model-tuple and model-union rows under the caller's shared budget.
    pub fn with_model_union_rows(
        &self,
        package: &CheckedPackageV2,
        tuple_rows: &[SelectedTupleDeclarationRow],
        union_rows: &[SelectedModelUnionRow],
        scope: ModelUnionScope<'_>,
        budget: &mut super::super::NativeJoinBudget,
    ) -> Result<Self, ExactTypeProjectionError> {
        let mut projection = super::ProjectionBudget::over_native(budget);
        self.with_model_union_rows_inner(package, tuple_rows, union_rows, scope, &mut projection)
    }

    /// Join selected tuple and union rows under kernel value and storage bounds.
    ///
    /// A validation refusal and a kernel stop remain distinct outcomes. The
    /// input witness is unchanged on either outcome.
    pub fn with_model_union_rows_bounded(
        &self,
        package: &CheckedPackageV2,
        tuple_rows: &[SelectedTupleDeclarationRow],
        union_rows: &[SelectedModelUnionRow],
        scope: ModelUnionScope<'_>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, super::ExactTypeProjectionBoundedError> {
        let mut budget = ProjectionBudget::new(bounds, storage);
        self.with_model_union_rows_inner(package, tuple_rows, union_rows, scope, &mut budget)
            .map_err(super::bounded_projection_error)
    }

    /// Join model rows for a caller's already-walked set of reached roots.
    /// This keeps disconnected roots in one atomic join under the same bounds.
    pub(in crate::checked_package::v2) fn with_model_union_rows_reached_set_bounded(
        &self,
        package: &CheckedPackageV2,
        tuple_rows: &[SelectedTupleDeclarationRow],
        union_rows: &[SelectedModelUnionRow],
        reached: &[CheckedNodeId],
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, super::ExactTypeProjectionBoundedError> {
        let first = reached
            .first()
            .or_else(|| tuple_rows.first().map(|row| &row.structural_node))
            .or_else(|| union_rows.first().map(|row| &row.structural_node))
            .or_else(|| package.resolved_graph().nodes.first().map(|node| &node.node_id));
        let Some(first) = first else {
            return Ok(self.clone());
        };
        let mut budget = ProjectionBudget::new(bounds, storage);
        self.join_model_unions_framed(
            package,
            tuple_rows,
            union_rows,
            Extent::Set(reached),
            first,
            &mut budget,
        )
        .map_err(super::bounded_projection_error)
    }

    fn join_model_unions_framed(
        &self,
        package: &CheckedPackageV2,
        tuple_rows: &[SelectedTupleDeclarationRow],
        union_rows: &[SelectedModelUnionRow],
        extent: Extent<'_>,
        first: &CheckedNodeId,
        budget: &mut ProjectionBudget<'_>,
    ) -> Res<Self> {
        self.join_model_unions(package, tuple_rows, union_rows, extent, first, budget)
    }

    fn join_model_unions(
        &self,
        package: &CheckedPackageV2,
        tuple_rows: &[SelectedTupleDeclarationRow],
        union_rows: &[SelectedModelUnionRow],
        extent: Extent<'_>,
        first: &CheckedNodeId,
        budget: &mut ProjectionBudget<'_>,
    ) -> Res<Self> {
        at_locus(budget, NativeJoinLocusSource::Package, "model_union_binding");
        self.check_model_union_binding(package, budget, first)?;

        // Preflight: the handle index of every retained and supplied witness.
        let index = self.model_union_handle_index(tuple_rows, union_rows, first, budget)?;
        // Common pass: every row of both channels, whatever the scope.
        for (k, row) in tuple_rows.iter().enumerate() {
            let id = &row.structural_node;
            at_locus(
                budget,
                NativeJoinLocusSource::ModelTupleRow(k),
                "model_tuples_row",
            );
            budget.charge(id, id, "model_tuples_row", 1)?;
            check_texts(budget, &[&row.selected_document, &row.original_identity])?;
        }
        for (k, row) in union_rows.iter().enumerate() {
            let id = &row.structural_node;
            at_locus(
                budget,
                NativeJoinLocusSource::ModelUnionRow(k),
                "model_unions_row",
            );
            budget.charge(id, id, "model_unions_row", 1)?;
            check_texts(budget, &[&row.selected_document])?;
        }
        let scope = match extent {
            Extent::Full => InScope::Full,
            Extent::Requested(requested) => {
                InScope::Walked(Self::model_union_closure(package, requested, budget)?)
            }
            Extent::Set(set) => InScope::Given(set),
        };
        let in_row = |channel: Channel, k: usize| match channel {
            Channel::Tuple => scope.contains(&tuple_rows[k].structural_node),
            Channel::Union => scope.contains(&union_rows[k].structural_node),
        };
        let mut selected = self.clone();
        if selected.binding.is_none() {
            selected.binding = package.admission_binding.clone();
        }
        selected.join_tuple_stage(package, tuple_rows, &scope, &index, &in_row, first, budget)?;
        selected.join_union_stage(
            self, package, union_rows, &scope, &index, &in_row, first, budget,
        )?;
        selected.check_coverage(package, &scope, extent, first, budget)?;
        Ok(selected)
    }

    /// Whether `key` collides with a handle that an earlier joined row or a
    /// retained witness already owns. A supplied row outside the scope is never
    /// inspected, so its handle is indexed and reserved but never refuses.
    #[allow(clippy::too_many_arguments)]
    fn model_union_collides(
        index: &HandleIndex<'_>,
        key: &NodeKey,
        me: (Channel, usize),
        exempt: Option<&CheckedNodeId>,
        in_row: &dyn Fn(Channel, usize) -> bool,
        first: &CheckedNodeId,
        at: &CheckedNodeId,
        budget: &mut ProjectionBudget<'_>,
    ) -> Res<bool> {
        let start = index.0.partition_point(|(prior, _)| *prior < key);
        let end = index.0.partition_point(|(prior, _)| *prior <= key);
        let owners = &index.0[start..end];
        budget.charge(
            first,
            at,
            "model_union_handle_probe",
            u128::try_from(owners.len()).unwrap_or(u128::MAX),
        )?;
        Ok(owners.iter().any(|(_, owner)| match *owner {
            Owner::Retained(node) => exempt != Some(node),
            Owner::Row(channel, k) => (channel, k) < me && in_row(channel, k),
        }))
    }

    /// The model-tuple stage: every tuple row of the scope, in sidecar order,
    /// with the sidecar pointer of the row's original index.
    #[allow(clippy::too_many_arguments)]
    fn join_tuple_stage(
        &mut self,
        package: &CheckedPackageV2,
        tuple_rows: &[SelectedTupleDeclarationRow],
        scope: &InScope<'_, '_>,
        index: &HandleIndex<'_>,
        in_row: &dyn Fn(Channel, usize) -> bool,
        first: &CheckedNodeId,
        budget: &mut ProjectionBudget<'_>,
    ) -> Res<()> {
        let mut seen = storage::LeasedVec::<&CheckedNodeId>::with_capacity(budget.storage(), 0)
            .map_err(ProjectionBudget::stopped)?;
        let mut edited = self.admitted_tuples.edit_bounded(budget.bounds(), budget.storage())
            .map_err(ProjectionBudget::stopped)?;
        for (k, row) in tuple_rows.iter().enumerate() {
            let id = &row.structural_node;
            if !scope.contains(id) {
                continue;
            }
            at_locus(
                budget,
                NativeJoinLocusSource::ModelTupleRow(k),
                "model_tuple_row",
            );
            let at = |tail: &str| format!("/model_tuples/{k}{tail}");
            budget.charge(id, id, "model_tuple_row", 1)?;
            let Some((document, original, form)) = package.models.selected_declaration(id) else {
                return Err(if package.node(id).is_some() {
                    fail(
                        budget,
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        id,
                        &at("/structural_node"),
                    )
                } else {
                    absent_node(package, budget, id, &at("/structural_node"))
                });
            };
            budget.charge(id, id, "model_tuple_document", 1)?;
            check_texts(budget, &[document, &row.selected_document])?;
            budget.charge(id, id, "model_tuple_original", 1)?;
            check_texts(budget, &[original, &row.original_identity])?;
            for (wrong, tail) in [
                (form != DeclarationForm::TupleValueType, "/structural_node"),
                (
                    document != row.selected_document.as_ref(),
                    "/selected_document",
                ),
                (
                    original != row.original_identity.as_ref(),
                    "/original_identity",
                ),
            ] {
                if wrong {
                    return Err(fail(
                        budget,
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        id,
                        &at(tail),
                    ));
                }
            }
            budget.charge(id, id, "model_tuple_unique", 1)?;
            if seen.binary_search(&id).is_ok() {
                return Err(fail(
                    budget,
                    ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                    id,
                    &at("/structural_node"),
                ));
            }
            seen.insert_unique(id)
                .map_err(ProjectionBudget::stopped)?;
            let mut exempt = None;
            if let Some(prior) = self.admitted_tuples.get(id) {
                budget.charge(id, id, "model_tuple_existing", 1)?;
                check_texts(budget, &[&row.selected_document, &row.original_identity])?;
                if prior != row {
                    return Err(fail(
                        budget,
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        id,
                        &at("/structural_node"),
                    ));
                }
                exempt = Some(id);
            }
            if Self::model_union_collides(
                index,
                &row.node_key,
                (Channel::Tuple, k),
                exempt,
                in_row,
                first,
                id,
                budget,
            )? {
                return Err(fail(
                    budget,
                    ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                    id,
                    &at("/node_key"),
                ));
            }
            if exempt.is_some() {
                continue;
            }
            let (row, lease) = storage::RowCopy::new(budget.storage())
                .and_then(|copy| copy.tuple(row))
                .map_err(ProjectionBudget::stopped)?;
            edited
                .insert_leased_bounded(row, lease, budget.bounds(), budget.storage())
                .map_err(ProjectionBudget::stopped)?;
        }
        self.admitted_tuples = edited
            .publish_bounded(budget.bounds(), budget.storage())
            .map_err(ProjectionBudget::stopped)?;
        Ok(())
    }

    /// The model-union stage. Every in-scope row is first retained as a claim
    /// (its handle is what a payload's `composite` names, in any row order),
    /// then each row is inspected in sidecar order; this value is the local
    /// clone of the caller's identities, so a refusal publishes nothing.
    #[allow(clippy::too_many_arguments)]
    fn join_union_stage(
        &mut self,
        before: &Self,
        package: &CheckedPackageV2,
        union_rows: &[SelectedModelUnionRow],
        scope: &InScope<'_, '_>,
        index: &HandleIndex<'_>,
        in_row: &dyn Fn(Channel, usize) -> bool,
        first: &CheckedNodeId,
        budget: &mut ProjectionBudget<'_>,
    ) -> Res<()> {
        let mut edited = self.model_unions.edit_bounded(budget.bounds(), budget.storage())
            .map_err(ProjectionBudget::stopped)?;
        for (k, row) in union_rows.iter().enumerate() {
            let id = &row.structural_node;
            if !scope.contains(id) {
                continue;
            }
            at_locus(
                budget,
                NativeJoinLocusSource::ModelUnionRow(k),
                "model_union_retain",
            );
            budget.charge(id, id, "model_union_retain", 1)?;
            if edited.contains_key(id) {
                continue;
            }
            let (row, lease) = storage::RowCopy::new(budget.storage())
                .and_then(|copy| copy.model_union(row))
                .map_err(ProjectionBudget::stopped)?;
            edited
                .insert_leased_bounded(row, lease, budget.bounds(), budget.storage())
                .map_err(ProjectionBudget::stopped)?;
        }
        self.model_unions = edited
            .publish_bounded(budget.bounds(), budget.storage())
            .map_err(ProjectionBudget::stopped)?;
        let mut seen = storage::LeasedVec::<&CheckedNodeId>::with_capacity(budget.storage(), 0)
            .map_err(ProjectionBudget::stopped)?;
        for (k, row) in union_rows.iter().enumerate() {
            let id = &row.structural_node;
            if !scope.contains(id) {
                continue;
            }
            at_locus(
                budget,
                NativeJoinLocusSource::ModelUnionRow(k),
                "model_union_row",
            );
            budget.charge(id, id, "model_union_row", 1)?;
            if before.model_unions.contains_key(id) || seen.binary_search(&id).is_ok() {
                return Err(fail(
                    budget,
                    ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                    id,
                    &format!("/model_unions/{k}/structural_node"),
                ));
            }
            seen.insert_unique(id)
                .map_err(ProjectionBudget::stopped)?;
            let handles = |budget: &mut ProjectionBudget<'_>| -> Res<()> {
                let me = (Channel::Union, k);
                for (key, tail) in [
                    (&row.type_handle, "/type_handle"),
                    (&row.settled_key, "/settled_key"),
                ] {
                    if Self::model_union_collides(index, key, me, None, in_row, first, id, budget)?
                    {
                        return Err(fail(
                            budget,
                            ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                            id,
                            &format!("/model_unions/{k}{tail}"),
                        ));
                    }
                }
                Ok(())
            };
            self.validate_union_row(package, k, row, handles, budget)?;
        }
        Ok(())
    }

    /// Coverage, last: every tuple or union-family node the scope needs has its
    /// row. A full scope walks every selected declaration; a reached scope
    /// walks only its closure. Each visited node and each family scan is reserved.
    fn check_coverage(
        &self,
        package: &CheckedPackageV2,
        scope: &InScope<'_, '_>,
        extent: Extent<'_>,
        first: &CheckedNodeId,
        budget: &mut ProjectionBudget<'_>,
    ) -> Res<()> {
        at_locus(
            budget,
            NativeJoinLocusSource::Package,
            "model_union_coverage",
        );
        let visit = |id: &CheckedNodeId, budget: &mut ProjectionBudget<'_>| -> Res<()> {
            budget.charge(first, id, "model_union_coverage", 1)?;
            let Some(entry) = package.models.selected_declaration_entry(id) else {
                return Ok(());
            };
            let need = match entry.form {
                DeclarationForm::TupleValueType => Coverage {
                    pointer: "/model_tuples",
                    tuple: true,
                },
                DeclarationForm::VariantType => {
                    let cases = package
                        .models
                        .selected_models()
                        .get(entry.selection)
                        .and_then(|model| model.variant_types.get(&entry.node))
                        .map_or(0, |cases| cases.len());
                    budget.charge(
                        first,
                        id,
                        "model_union_coverage_family",
                        u128::try_from(cases).unwrap_or(u128::MAX),
                    )?;
                    if package.models.variant_family(id) != Some("union") {
                        return Ok(());
                    }
                    Coverage {
                        pointer: "/model_unions",
                        tuple: false,
                    }
                }
                _ => return Ok(()),
            };
            let present = if need.tuple {
                self.admitted_tuples.contains_key(id)
            } else {
                self.model_unions.contains_key(id)
            };
            if present {
                return Ok(());
            }
            let code = match extent {
                Extent::Full => ExactTypeProjectionErrorCode::IncompleteIdentityWitness,
                Extent::Requested(_) | Extent::Set(_) => {
                    ExactTypeProjectionErrorCode::UnavailableIdentityWitness
                }
            };
            Err(fail(budget, code, id, need.pointer))
        };
        match scope {
            InScope::Full => {
                for (id, _) in package.models.selected_declarations() {
                    visit(id, budget)?;
                }
            }
            InScope::Walked(set) => {
                for id in set {
                    visit(id, budget)?;
                }
            }
            InScope::Given(set) => {
                for id in *set {
                    visit(id, budget)?;
                }
            }
        }
        Ok(())
    }

    /// Steps 3 to 6 of FR-830 for one row against the package and these
    /// identities: node, owner document, the caller's handle check, the case
    /// census, the per-case checks and the payload. `index` is the row's
    /// sidecar position, used only for the refusal pointer. Shared by the join
    /// and by the retained-row validation of `validate_and_rebind`.
    pub(super) fn validate_union_row(
        &self,
        package: &CheckedPackageV2,
        index: usize,
        row: &SelectedModelUnionRow,
        between: impl FnOnce(&mut ProjectionBudget<'_>) -> Res<()>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Res<()> {
        let id = &row.structural_node;
        let at = |tail: &str| format!("/model_unions/{index}{tail}");
        if package.node(id).is_none() {
            return Err(absent_node(package, budget, id, &at("/structural_node")));
        }
        let Some(entry) = package.models.selected_declaration_entry(id) else {
            return Err(fail(
                budget,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                id,
                &at("/structural_node"),
            ));
        };
        if entry.form != DeclarationForm::VariantType
            || package.models.variant_family(id) != Some("union")
        {
            return Err(fail(
                budget,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                id,
                &at("/structural_node"),
            ));
        }
        let Some(model) = package.models.selected_models().get(entry.selection) else {
            return Err(absent_node(package, budget, id, &at("/structural_node")));
        };
        budget.charge(id, id, "model_union_document", 1)?;
        check_texts(budget, &[&row.selected_document, &model.identity])?;
        if row.selected_document.as_ref() != model.identity.as_ref() {
            return Err(fail(
                budget,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                id,
                &at("/selected_document"),
            ));
        }
        between(budget)?;
        let Some(document_cases) = model.variant_types.get(&entry.node) else {
            return Err(absent_node(package, budget, id, &at("/structural_node")));
        };
        // Step 4: the case census.
        let mut seen = storage::LeasedVec::<&str>::with_capacity(budget.storage(), 0)
            .map_err(ProjectionBudget::stopped)?;
        for (j, case) in row.cases.iter().enumerate() {
            budget.charge(id, id, "model_union_census", 1)?;
            check_texts(budget, &[&case.name])?;
            if seen.binary_search(&case.name.as_ref()).is_ok() {
                return Err(fail(
                    budget,
                    ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                    id,
                    &at(&format!("/cases/{j}/name")),
                ));
            }
            if document_cases.get(case.name.as_ref()).is_none() {
                return Err(fail(
                    budget,
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    id,
                    &at(&format!("/cases/{j}/name")),
                ));
            }
            seen.insert_unique(case.name.as_ref())
                .map_err(ProjectionBudget::stopped)?;
        }
        budget.charge(
            id,
            id,
            "model_union_census",
            u128::try_from(document_cases.len()).unwrap_or(u128::MAX),
        )?;
        if seen.len() != document_cases.len() {
            return Err(fail(
                budget,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                id,
                &at("/cases"),
            ));
        }
        for (j, pair) in row.cases.windows(2).enumerate() {
            budget.charge(id, id, "model_union_order", 1)?;
            check_texts(budget, &[&pair[0].name, &pair[1].name])?;
            if pair[0].name.as_bytes() >= pair[1].name.as_bytes() {
                return Err(fail(
                    budget,
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    id,
                    &at(&format!("/cases/{}/name", j + 1)),
                ));
            }
        }
        // Steps 5 and 6, in array order.
        for (j, case) in row.cases.iter().enumerate() {
            let document_case = document_cases
                .get(case.name.as_ref())
                .expect("the census proved the case");
            budget.charge(id, id, "model_union_case", 1)?;
            check_texts(
                budget,
                &[
                    &case.name,
                    case.member.identifier(),
                    document_case.identity.as_ref(),
                    case.original_case.node(),
                    case.original_case.package(),
                ],
            )?;
            let case_at = |tail: &str| at(&format!("/cases/{j}{tail}"));
            if u64::try_from(j) != Ok(case.rank)
                || u64::try_from(document_case.position) != Ok(case.position)
            {
                return Err(fail(
                    budget,
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    id,
                    &case_at(if u64::try_from(j) != Ok(case.rank) {
                        "/rank"
                    } else {
                        "/position"
                    }),
                ));
            }
            if case.original_case.package() != row.selected_document.as_ref()
                || case.original_case.node() != document_case.identity.as_ref()
            {
                return Err(fail(
                    budget,
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    id,
                    &case_at("/original_case"),
                ));
            }
            if case.member.identifier() != case.name.as_ref() {
                return Err(fail(
                    budget,
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    id,
                    &case_at("/member/identifier"),
                ));
            }
            if case.member.declaration() != &row.settled_key {
                return Err(fail(
                    budget,
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    id,
                    &case_at("/member/declaration"),
                ));
            }
            let member = match &document_case.payload {
                None => None,
                Some(type_ref) => model
                    .element_type_runtime_bounded(
                        type_ref,
                        budget.bounds(),
                        budget.storage(),
                    )
                    .map_err(|stop| Self::runtime_denied(budget, stop))?,
            };
            let is_clock = matches!(member.as_deref(), Some(MemberType::Clock));
            match (&case.payload, &document_case.payload) {
                (SelectedModelUnionPayload::None, None) => {}
                (SelectedModelUnionPayload::Clock { payload_type }, Some(_)) if is_clock => {
                    if NativeName::from_identity(payload_type)
                        != Some(NativeName::Known(NativeTypeRef::Clock))
                    {
                        return Err(fail(
                            budget,
                            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                            id,
                            &case_at("/payload/payload_type"),
                        ));
                    }
                }
                (
                    SelectedModelUnionPayload::Data {
                        node,
                        original_type,
                    },
                    Some(_),
                ) if !is_clock => {
                    let Some(member) = member else {
                        return Err(fail(
                            budget,
                            ExactTypeProjectionErrorCode::UnsupportedExactType,
                            id,
                            &case_at("/payload"),
                        ));
                    };
                    let expected = Self::model_union_payload_node(
                        &member,
                        &model.checked_package,
                        id,
                        budget,
                    )?
                    .ok_or_else(|| {
                        fail(
                            budget,
                            ExactTypeProjectionErrorCode::UnsupportedExactType,
                            id,
                            &case_at("/payload"),
                        )
                    })?;
                    // The row names the node as a document does; the derived id is the
                    // node's structural key, so both are compared as structural keys.
                    let Some(supplied) = package.structural_key(node) else {
                        return Err(fail(
                            budget,
                            ExactTypeProjectionErrorCode::UnknownNode,
                            node,
                            &case_at("/payload/node"),
                        ));
                    };
                    budget.charge(id, node, "model_union_payload_node", 1)?;
                    if supplied != expected.as_ref() {
                        return Err(fail(
                            budget,
                            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                            node,
                            &case_at("/payload/node"),
                        ));
                    }
                    let expected_type = self.model_union_expected_type(
                        package,
                        &member,
                        node,
                        &case_at("/payload/node"),
                        budget,
                    )?;
                    preflight_value_type(original_type, budget, node)?;
                    if original_type.as_ref() != &expected_type {
                        return Err(fail(
                            budget,
                            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                            node,
                            &case_at("/payload/original_type"),
                        ));
                    }
                }
                _ => {
                    return Err(fail(
                        budget,
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        id,
                        &case_at("/payload/kind"),
                    ));
                }
            }
        }
        Ok(())
    }

    /// The package node FR-322 step 4 gives a payload member type. A direct
    /// declaration node (record, tuple, variant, unit, object type) is borrowed;
    /// every other form is the one derivation of [`MemberType::node_id_in`],
    /// every owned block of it requested from the caller's budget before it is
    /// allocated. `None` is the Clock marker, which names no node.
    fn model_union_payload_node<'m>(
        member: &'m MemberType,
        checked_package: &str,
        at: &CheckedNodeId,
        budget: &mut ProjectionBudget<'_>,
    ) -> Res<Option<PayloadNode<'m>>> {
        match member {
            MemberType::Clock => return Ok(None),
            MemberType::Record(id)
            | MemberType::Tuple(id)
            | MemberType::Variant(id)
            | MemberType::Quantity(id)
            | MemberType::Reference(id) => return Ok(Some(PayloadNode::Borrowed(id))),
            _ => {}
        }
        let retained = budget
            .storage()
            .reserve(0)
            .map_err(ProjectionBudget::stopped)?;
        let scratch = budget
            .storage()
            .reserve(0)
            .map_err(ProjectionBudget::stopped)?;
        let mut alloc = PayloadNodeAlloc {
            budget,
            at,
            retained,
            scratch,
        };
        let node = member.node_id_in(checked_package, &mut alloc)?;
        Ok(node.map(|node| PayloadNode::Owned(storage::Leased::new((node, alloc.retained)))))
    }

    /// The Exact type one payload's member type has, by the one projection a
    /// record field of that member type has: the wrappers, then the leaf, so an
    /// identical admitted type cannot project differently as a payload and as a
    /// field. A clock-place reference leaf is Exact `ClockReference` in both;
    /// a leaf with no faithful Exact representation is `UnsupportedExactType`
    /// in both.
    fn model_union_expected_type(
        &self,
        package: &CheckedPackageV2,
        member: &MemberType,
        node: &CheckedNodeId,
        locus: &str,
        budget: &mut ProjectionBudget<'_>,
    ) -> Res<ValueType> {
        let _ = locus;
        super::project_wrapped_record_field_type_bounded_core(
            package,
            self,
            node,
            node,
            member,
            budget,
        )
    }

    /// The model-tuple rows this selection retains, keyed by structural node.
    pub fn model_tuple_rows(&self) -> impl Iterator<Item = &SelectedTupleDeclarationRow> {
        self.admitted_tuples.values()
    }

    /// The validated model-union rows, keyed by the full structural node.
    pub fn model_union_rows(&self) -> impl Iterator<Item = &SelectedModelUnionRow> {
        self.model_unions.values()
    }

    /// The model-union row of one `variant_type` node, borrowed.
    pub fn model_union_row(&self, node: &CheckedNodeId) -> Option<&SelectedModelUnionRow> {
        self.model_unions.get(node)
    }
}

impl SelectedExactIdentities {
    /// The same join over a closure the caller already walked and reserved.
    pub(in crate::checked_package::v2) fn with_model_union_rows_over_bounded(
        &self,
        package: &CheckedPackageV2,
        tuple_rows: &[SelectedTupleDeclarationRow],
        union_rows: &[SelectedModelUnionRow],
        closure: &[CheckedNodeId],
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, super::ExactTypeProjectionBoundedError> {
        let Some(first) = closure.iter().next() else {
            return Ok(self.clone());
        };
        let mut budget = ProjectionBudget::new(bounds, storage);
        self.join_model_unions_framed(
            package,
            tuple_rows,
            union_rows,
            Extent::Set(closure),
            first,
            &mut budget,
        )
        .map_err(super::bounded_projection_error)
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::model_members::{
        CollectionKind as Kind, DecimalBounds, IntegerBounds, MemberType, RationalBounds,
        TextBounds,
    };
    use super::super::super::{
        CheckedPackageReadLimits, CheckedPackageV2, CheckedPackageV2ReadResult,
    };
    use super::*;
    use crate::CheckedPackageEvidence;
    use filament_exact::{
        CardinalityBound, CollectionKind, CollectionType, FloatType, IeeeWidth, Integer,
        RoundingMode, TextProfile, TextType,
    };
    use ix_trace_rs::trace;

    const CHECKED: &[u8] =
        include_bytes!("../../../../../../tests/fixtures/model-enum-projection/checked.json");
    const DOMAIN: &[u8] =
        include_bytes!("../../../../../../tests/fixtures/model-enum-projection/domain.json");

    fn package() -> Box<CheckedPackageV2> {
        let mut evidence = CheckedPackageEvidence::new();
        evidence
            .insert_domain_package_document("example/config-version", DOMAIN)
            .unwrap();
        evidence.support_feature("filament.value.complete/v1");
        match CheckedPackageV2::read(
            &crate::checked_package::v2::monitor_plan::genuine_bytes_under_current_rules(CHECKED),
            CheckedPackageReadLimits {
                bytes: 67_108_864,
                nodes: 1_000_000,
                edges: 10_000_000,
                occurrences: 10_000_000,
                diagnostics: 10_000,
                work: 1_000_000_000,
            },
            &evidence,
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("the genuine package must admit: {other:?}"),
        }
    }

    fn at(package: &CheckedPackageV2) -> CheckedNodeId {
        package.resolved_graph().nodes[0].node_id.clone()
    }

    fn ample<'a>(bounds: &'a Bounds, storage: &'a StorageBudget) -> ProjectionBudget<'a> {
        ProjectionBudget::new(bounds, storage)
    }

    fn forms() -> Vec<MemberType> {
        let rational = RationalBounds {
            numerator_min: -3,
            numerator_max: 5,
            denominator_min: 1,
            denominator_max: 9,
        };
        let unit: CheckedNodeId = serde_json::from_value(serde_json::json!({
            "package": "example", "path": ["scalar_type", "unit"], "ordinal": 0
        }))
        .unwrap();
        let wrapped = |member: MemberType| MemberType::Option(Box::new(member));
        let bag = |member: MemberType, bounds| MemberType::Collection {
            kind: Kind::Bag,
            element: Box::new(member),
            bounds,
        };
        vec![
            MemberType::Boolean,
            MemberType::Integer,
            MemberType::Float32,
            MemberType::Float64,
            MemberType::String,
            MemberType::Uuid,
            MemberType::Timestamp,
            MemberType::Bytes,
            MemberType::JsonObject,
            MemberType::ClockReference,
            MemberType::IntRange(IntegerBounds {
                lower: -4,
                upper: 12,
            }),
            MemberType::RationalRange(rational),
            MemberType::DecimalRange(DecimalBounds {
                coefficient_min: 0,
                coefficient_max: 100,
                scale_min: 2,
                scale_max: 2,
            }),
            MemberType::TextBounds(TextBounds {
                lower: 1,
                upper: 8,
                profile: "nfc".into(),
            }),
            MemberType::CarriedRational(rational, unit),
            wrapped(MemberType::Integer),
            wrapped(MemberType::Float64),
            bag(MemberType::String, None),
            bag(MemberType::Bytes, Some((1, 4))),
            wrapped(bag(
                MemberType::IntRange(IntegerBounds { lower: 0, upper: 3 }),
                Some((0, 2)),
            )),
            MemberType::Collection {
                kind: Kind::OrderedSet,
                element: Box::new(wrapped(MemberType::JsonObject)),
                bounds: None,
            },
        ]
    }

    /// The native node builder derives exactly the structural ids the member
    /// types own, for every payload form but the Clock marker.
    #[trace("FR-352-AC-32")]
    #[test]
    fn payload_nodes_are_the_structural_ids_the_member_types_own() {
        let package = package();
        let here = at(&package);
        let bounds = crate::exact_fixture::bounds();
        let storage = crate::exact_fixture::storage();
        for member in forms() {
            let mut budget = ample(&bounds, &storage);
            let built = SelectedExactIdentities::model_union_payload_node(
                &member,
                "example",
                &here,
                &mut budget,
            )
            .expect("an ample budget pays");
            assert_eq!(
                built.map(|node| node.as_ref().clone()),
                member.node_id("example"),
                "{member:?}"
            );
        }
        assert_eq!(
            SelectedExactIdentities::model_union_payload_node(
                &MemberType::Clock,
                "example",
                &here,
                &mut ample(&bounds, &storage)
            )
            .unwrap(),
            None,
            "the Clock marker names no node"
        );
        let direct = MemberType::Record(here.clone());
        assert_eq!(
            SelectedExactIdentities::model_union_payload_node(
                &direct,
                "example",
                &here,
                &mut ample(&bounds, &storage)
            )
            .unwrap(),
            Some(PayloadNode::Borrowed(&here)),
            "a declaration payload is its own node, borrowed"
        );
    }

    /// A storage stop prevents the first owned payload id and releases its lease.
    #[trace("FR-358-AC-20")]
    #[test]
    fn payload_node_allocations_preserve_storage_stops() {
        let package = package();
        let here = at(&package);
        let member = MemberType::Option(Box::new(MemberType::Integer));
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
        let error = SelectedExactIdentities::model_union_payload_node(
            &member,
            "example",
            &here,
            &mut ample(&bounds, &storage),
        )
        .expect_err("the first allocation is denied");
        assert_eq!(error.code, ExactTypeProjectionErrorCode::Stopped);
        assert!(matches!(
            error.stop,
            Some(Stop::Physical(PhysicalStop::WorkspaceLimit { bound: 0, .. }))
        ));
        drop(error);
        assert_eq!(storage.live(), 0, "a denied allocation leaves nothing live");
    }

    fn expected(member: &MemberType) -> Result<ValueType, ExactTypeProjectionError> {
        let package = package();
        let here = at(&package);
        let bounds = crate::exact_fixture::bounds();
        let storage = crate::exact_fixture::storage();
        SelectedExactIdentities::empty().model_union_expected_type(
            &package,
            member,
            &here,
            "/model_unions/0/cases/0/payload/node",
            &mut ample(&bounds, &storage),
        )
    }

    /// Every admitted non-Clock payload form has its Exact value type; the
    /// native leaves are built here and the rest are read from the shared
    /// member-type projection.
    #[trace("FR-352-AC-32", "FR-352-AC-45", "FR-352-AC-46", "TC-494")]
    #[test]
    fn every_admitted_non_clock_payload_form_has_its_exact_value_type() {
        let rational = RationalBounds {
            numerator_min: -3,
            numerator_max: 5,
            denominator_min: 1,
            denominator_max: 9,
        };
        assert_eq!(
            expected(&MemberType::Float32).unwrap(),
            ValueType::Float(FloatType::exact(IeeeWidth::Binary32))
        );
        assert_eq!(
            expected(&MemberType::Float64).unwrap(),
            ValueType::Float(FloatType::exact(IeeeWidth::Binary64))
        );
        assert_eq!(expected(&MemberType::Bytes).unwrap(), ValueType::Bytes);
        assert_eq!(
            expected(&MemberType::JsonObject).unwrap(),
            ValueType::JsonObject
        );
        let domain = crate::exact_fixture::rational_domain(
            crate::exact_fixture::interval(Integer::from(-3i64), Integer::from(5i64)).unwrap(),
            crate::exact_fixture::interval(Integer::from(1i64), Integer::from(9i64)).unwrap(),
        )
        .unwrap();
        assert_eq!(
            expected(&MemberType::RationalRange(rational)).unwrap(),
            ValueType::Rational(domain)
        );
        assert_eq!(
            expected(&MemberType::DecimalRange(DecimalBounds {
                coefficient_min: 0,
                coefficient_max: 100,
                scale_min: 2,
                scale_max: 2,
            }))
            .unwrap(),
            ValueType::Decimal(
                crate::exact_fixture::decimal_type(
                    Integer::from(0i64),
                    Integer::from(100i64),
                    2,
                    2,
                    RoundingMode::Exact
                )
                .unwrap()
            )
        );
        assert_eq!(
            expected(&MemberType::TextBounds(TextBounds {
                lower: 1,
                upper: 8,
                profile: "nfc".into()
            }))
            .unwrap(),
            ValueType::Text(TextType::new(1, 8, TextProfile::Nfc).unwrap())
        );
        let refused = MemberType::TextBounds(TextBounds {
            lower: 1,
            upper: 8,
            profile: "not-a-profile".into(),
        });
        let error = expected(&refused).expect_err("no faithful Exact type");
        assert_eq!(error.code.as_str(), "unsupported_exact_type", "{refused:?}");
        assert_eq!(
            error.form.as_deref(),
            Some("/model_unions/0/cases/0/payload/node")
        );
        assert_eq!(
            expected(&MemberType::ClockReference).unwrap(),
            ValueType::ClockReference
        );
        assert_eq!(
            expected(&MemberType::Collection {
                kind: Kind::Sequence,
                element: Box::new(MemberType::ClockReference),
                bounds: Some((0, 3)),
            })
            .unwrap(),
            crate::exact_fixture::collection(CollectionType::new(
                CollectionKind::Sequence,
                ValueType::ClockReference,
                Some(CardinalityBound::new(0, 3).unwrap())
            ))
        );
        // A plain Clock leaf stays refused, bare and wrapped.
        for member in [
            MemberType::Clock,
            MemberType::Option(Box::new(MemberType::Clock)),
        ] {
            let error = expected(&member).expect_err("Clock has no Exact type");
            assert_eq!(error.code.as_str(), "unsupported_exact_type", "{member:?}");
        }
        // Wrapped payloads: Option and Collection around any leaf.
        assert_eq!(
            expected(&MemberType::Option(Box::new(MemberType::ClockReference))).unwrap(),
            crate::exact_fixture::option(ValueType::ClockReference)
        );
        assert_eq!(
            expected(&MemberType::Option(Box::new(MemberType::Bytes))).unwrap(),
            crate::exact_fixture::option(ValueType::Bytes)
        );
        assert_eq!(
            expected(&MemberType::Collection {
                kind: Kind::Set,
                element: Box::new(MemberType::Float64),
                bounds: Some((1, 3)),
            })
            .unwrap(),
            crate::exact_fixture::collection(CollectionType::new(
                CollectionKind::Set,
                ValueType::Float(FloatType::exact(IeeeWidth::Binary64)),
                Some(CardinalityBound::new(1, 3).unwrap())
            ))
        );
    }

    /// A payload's Exact type is the record field's Exact type for the same
    /// admitted member type: every form `forms()` lists, wrappers included,
    /// Float, Bytes, JsonObject, RationalRange, TextBounds and CarriedRational
    /// among them, projects identically (or is refused with the same code) on
    /// both paths, and none of those forms is refused as a field.
    #[trace("FR-352-AC-32")]
    #[test]
    fn payload_and_record_field_project_every_admitted_type_identically() {
        let package = package();
        let here = at(&package);
        let identities = SelectedExactIdentities::empty();
        let bounds = crate::exact_fixture::bounds();
        let storage = crate::exact_fixture::storage();
        let mut projected = 0;
        for member in forms() {
            let payload = identities.model_union_expected_type(
                &package,
                &member,
                &here,
                "/p",
                &mut ample(&bounds, &storage),
            );
            let field = super::super::project_wrapped_record_field_type_bounded_core(
                &package,
                &identities,
                &here,
                &here,
                &member,
                &mut ample(&bounds, &storage),
            );
            match (payload, field) {
                (Ok(payload), Ok(field)) => {
                    assert_eq!(payload, field, "{member:?}");
                    projected += 1;
                }
                (Err(payload), Err(field)) => assert_eq!(payload.code, field.code, "{member:?}"),
                (payload, field) => panic!("{member:?}: payload {payload:?} but field {field:?}"),
            }
        }
        assert!(projected >= 15, "projected {projected}");
    }

    #[test]
    fn model_union_rows_bounded_distinguishes_refusal_from_stop() {
        let (package, ids) = super::super::super::relationship_end::tests::admitted();
        let witness = SelectedExactIdentities::empty();
        let unknown: CheckedNodeId = serde_json::from_value(serde_json::json!({
            "package": "missing", "path": ["node"], "ordinal": 0
        }))
        .unwrap();
        let storage = crate::exact_fixture::storage();
        let cancelled = crate::exact_fixture::bounds();
        cancelled
            .cancel()
            .cancel(filament_exact::CancelCause::Requested);
        assert!(matches!(
            witness.with_model_union_rows_bounded(
                &package,
                &[],
                &[],
                ModelUnionScope::Reached(&ids[&'a']),
                &cancelled,
                &storage,
            ),
            Err(super::super::ExactTypeProjectionBoundedError::Stopped(
                filament_exact::Stop::Cancelled {
                    cause: filament_exact::CancelCause::Requested
                }
            ))
        ));
        assert!(matches!(
            witness.with_model_union_rows_bounded(
                &package,
                &[],
                &[],
                ModelUnionScope::Reached(&unknown),
                &crate::exact_fixture::bounds(),
                &storage,
            ),
            Err(super::super::ExactTypeProjectionBoundedError::Refused(_))
        ));
    }
}
