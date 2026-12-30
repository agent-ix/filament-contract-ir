// SPDX-License-Identifier: AGPL-3.0-or-later
//! Read-only projection of admitted checked types into Exact value types.

use super::extension::integer_range_bounds;
use super::model_members::DeclarationForm;
use super::model_members::{CollectionKind as CheckedCollectionKind, MemberType};
use super::native_join_storage as storage;
use super::structural::{
    reference_type_target_typed, typed_aggregate, typed_binding, typed_reference,
};
use super::{
    BoundedDomainForm, CheckedNodeId, CheckedNodeKind, CheckedNodeOwner, CheckedPackageV2,
    CheckedTerm, CompositeTypeForm, LiteralKind, ModelForm, ScalarTypeForm, ValueForm,
};
use filament_exact::{
    Bounds, CardinalityBound, CarriedQuantityType, CollectionKind, CollectionType, DecimalType,
    EffectiveId, EnumShape, FieldDeclaration, FloatType, IeeeWidth, Integer, IntegerInterval,
    MapType, MemberId, MemberOwner, NodeKey, Presence, QuantityCarrier, RationalDomain,
    RoundingMode, StorageBox, StorageBudget, TextProfile, TextType, UnionMember, UnitId, ValueType,
    VariantId,
};
use ix_trace_rs::implements;
use std::sync::Arc;

mod complete_witness;
mod model_union;
mod quantity;
pub use model_union::{
    ModelUnionScope, SelectedModelUnionCaseRow, SelectedModelUnionPayload, SelectedModelUnionRow,
};

/// The Exact identity produced for one selected declaration form.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SelectedExactIdentity {
    /// A selected record declaration's structural key.
    Record(NodeKey),
    /// A selected object declaration's effective identity.
    Object(EffectiveId),
    /// A declaration-only union key; insufficient for complete projection.
    Union(NodeKey),
    /// A selected declared unit's identity.
    DeclaredUnit(UnitId),
}

/// The selected declaration form paired with its Exact identity.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum SelectedExactDeclarationForm {
    /// `model/record_value_type`.
    RecordValueType,
    /// `model/object_type`.
    ObjectType,
    /// `composite_type/union`.
    Union,
    /// `scalar_type/unit`.
    DeclaredUnit,
}

impl SelectedExactDeclarationForm {
    fn matches(self, identity: &SelectedExactIdentity) -> bool {
        matches!(
            (self, identity),
            (Self::RecordValueType, SelectedExactIdentity::Record(_))
                | (Self::ObjectType, SelectedExactIdentity::Object(_))
                | (Self::Union, SelectedExactIdentity::Union(_))
                | (
                    Self::DeclaredUnit,
                    SelectedExactIdentity::DeclaredUnit(UnitId::Declared(_))
                )
        )
    }

    fn matches_admitted(self, form: AdmittedDeclarationForm) -> bool {
        matches!(
            (self, form),
            (
                Self::RecordValueType,
                AdmittedDeclarationForm::Model(DeclarationForm::RecordValueType)
            ) | (
                Self::ObjectType,
                AdmittedDeclarationForm::Model(DeclarationForm::ObjectType)
            ) | (Self::DeclaredUnit, AdmittedDeclarationForm::DeclaredUnit)
        )
    }
}

#[derive(Clone, Copy)]
enum AdmittedDeclarationForm {
    Model(DeclarationForm),
    DeclaredUnit,
}

fn admitted_selected_declaration<'a>(
    package: &'a CheckedPackageV2,
    key: &CheckedNodeId,
) -> Option<(&'a str, &'a str, AdmittedDeclarationForm)> {
    if let Some((document, original, form)) = package.models.selected_declaration(key) {
        return Some((document, original, AdmittedDeclarationForm::Model(form)));
    }
    if package.node_kind(key) != Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit)) {
        return None;
    }
    let checked = package.node(key)?;
    let CheckedNodeOwner::Model { identity, node } = checked.owner.as_ref()? else {
        return None;
    };
    package
        .models
        .selected_model(identity)
        .is_some_and(|model| model.units.contains_key(node))
        .then_some((identity, node, AdmittedDeclarationForm::DeclaredUnit))
}

fn admitted_selected_declaration_native<'a>(
    package: &'a CheckedPackageV2,
    key: &CheckedNodeId,
    budget: &mut ProjectionBudget<'_>,
) -> Result<Option<(&'a str, &'a str, AdmittedDeclarationForm)>, ExactTypeProjectionError> {
    if let Some((document, original, form)) = package.models.selected_declaration(key) {
        return Ok(Some((
            document,
            original,
            AdmittedDeclarationForm::Model(form),
        )));
    }
    if package.node_kind(key) != Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit)) {
        return Ok(None);
    }
    let Some(checked) = package.node(key) else {
        return Ok(None);
    };
    let Some(CheckedNodeOwner::Model { identity, node }) = checked.owner.as_ref() else {
        return Ok(None);
    };
    poll_bounded_step(budget, key, key, "stage_unit_model", 1)?;
    let Some(model) = package.models.selected_model(identity) else {
        return Ok(None);
    };
    charge_native_text_pair(budget, key, "stage_unit_model", &model.identity, identity)?;
    poll_bounded_step(budget, key, key, "stage_unit_identity", 1)?;
    let Some((original, _)) = model.units.get_key_value(node) else {
        return Ok(None);
    };
    charge_native_text_pair(budget, key, "stage_unit_identity", original, node)?;
    Ok(Some((
        identity,
        node,
        AdmittedDeclarationForm::DeclaredUnit,
    )))
}

/// One FSL-stage declaration row, keyed by selected original IR identity.
///
/// IR validates this row's structural join. The opaque Exact identity's
/// provenance remains a producer fact; constructing a row in another caller
/// does not make that identity authoritative.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedExactDeclarationRow {
    /// The full structural node identity in the admitted package.
    pub structural_node: CheckedNodeId,
    /// The selected domain document identity.
    pub selected_document: Box<str>,
    /// The selected declaration form.
    pub form: SelectedExactDeclarationForm,
    /// The original IR declaration identity in that document.
    pub original_identity: Box<str>,
    /// The identity issued by the FSL checking/model stage.
    pub exact_identity: SelectedExactIdentity,
}

impl SelectedExactDeclarationRow {
    /// Carry a complete producer row; no bare Exact identity is accepted.
    pub fn new(
        structural_node: CheckedNodeId,
        selected_document: impl Into<Box<str>>,
        form: SelectedExactDeclarationForm,
        original_identity: impl Into<Box<str>>,
        exact_identity: SelectedExactIdentity,
    ) -> Self {
        Self {
            structural_node,
            selected_document: selected_document.into(),
            form,
            original_identity: original_identity.into(),
            exact_identity,
        }
    }
}

/// One FSL-stage record field row, keyed by its selected original IR identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedExactFieldRow {
    /// The selected record's structural node identity.
    pub record_node: CheckedNodeId,
    /// The selected domain document identity.
    pub selected_document: Box<str>,
    /// The original IR record declaration identity.
    pub record_original_identity: Box<str>,
    /// The selected IR field identity, including inherited fields.
    pub field_original_identity: Box<str>,
    /// The field identity issued by the FSL checking/model stage.
    pub member_id: MemberId,
}

impl SelectedExactFieldRow {
    /// Carry a complete producer field row; no bare member ID is accepted.
    pub fn new(
        record_node: CheckedNodeId,
        selected_document: impl Into<Box<str>>,
        record_original_identity: impl Into<Box<str>>,
        field_original_identity: impl Into<Box<str>>,
        member_id: MemberId,
    ) -> Self {
        Self {
            record_node,
            selected_document: selected_document.into(),
            record_original_identity: record_original_identity.into(),
            field_original_identity: field_original_identity.into(),
            member_id,
        }
    }
}

/// One selected model tuple's FSL-stage Exact declaration identity.
///
/// The tuple form is fixed by this row type. Construction carries a producer
/// claim; a later admitted join must validate it before a runtime read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedTupleDeclarationRow {
    /// The tuple declaration's admitted structural node.
    pub structural_node: CheckedNodeId,
    /// The selected domain document identity.
    pub selected_document: Box<str>,
    /// The tuple's original identity in that document.
    pub original_identity: Box<str>,
    /// The tuple key issued by the FSL checking/model stage.
    pub node_key: NodeKey,
}

impl SelectedTupleDeclarationRow {
    /// Carry the complete selected tuple identity claim.
    pub fn new(
        structural_node: CheckedNodeId,
        selected_document: impl Into<Box<str>>,
        original_identity: impl Into<Box<str>>,
        node_key: NodeKey,
    ) -> Self {
        Self {
            structural_node,
            selected_document: selected_document.into(),
            original_identity: original_identity.into(),
            node_key,
        }
    }
}

/// One source-owned declared unit's FSL-stage Exact identity.
///
/// The source-unit form is fixed by this row type. An admitted join must
/// verify the selected source, structural node, original declaration and
/// `UnitId::Declared` domain before exposing a unit view.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedSourceUnitRow {
    /// The declared unit's admitted structural node.
    pub structural_node: CheckedNodeId,
    /// Authority of the selected raw source.
    pub source_authority: Box<str>,
    /// Identity of the selected raw source.
    pub source_identity: Box<str>,
    /// Original qualified declaration segments in that source.
    pub qualified_declaration: Vec<Box<str>>,
    /// The declared unit identity issued by the FSL checking stage.
    pub unit_id: UnitId,
}

impl SelectedSourceUnitRow {
    /// Carry the complete selected source-unit identity claim.
    pub fn new(
        structural_node: CheckedNodeId,
        source_authority: impl Into<Box<str>>,
        source_identity: impl Into<Box<str>>,
        qualified_declaration: Vec<Box<str>>,
        unit_id: UnitId,
    ) -> Self {
        Self {
            structural_node,
            source_authority: source_authority.into(),
            source_identity: source_identity.into(),
            qualified_declaration,
            unit_id,
        }
    }
}

/// One source-owned enum declaration's FSL-stage Exact identity.
///
/// The enum-declaration form is fixed by this row type. A later admitted join
/// must verify its selected source and original qualified declaration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedEnumDeclarationRow {
    /// The enum declaration's admitted structural node.
    pub structural_node: CheckedNodeId,
    /// Authority of the selected raw source.
    pub source_authority: Box<str>,
    /// Identity of the selected raw source.
    pub source_identity: Box<str>,
    /// Original qualified declaration segments in that source.
    pub qualified_declaration: Vec<Box<str>>,
    /// The enum key issued by the FSL checking stage.
    pub node_key: NodeKey,
    /// FSL-issued canonical Exact shape, including ordered flag and variants.
    pub shape: EnumShape,
}

impl SelectedEnumDeclarationRow {
    /// Carry the complete selected enum-declaration identity claim.
    pub fn new(
        structural_node: CheckedNodeId,
        source_authority: impl Into<Box<str>>,
        source_identity: impl Into<Box<str>>,
        qualified_declaration: Vec<Box<str>>,
        node_key: NodeKey,
        shape: EnumShape,
    ) -> Self {
        Self {
            structural_node,
            source_authority: source_authority.into(),
            source_identity: source_identity.into(),
            qualified_declaration,
            node_key,
            shape,
        }
    }
}

/// One sealed union member binding and its positional payload types.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedUnionMemberRow {
    /// The FSL-issued sealed member identity.
    pub member: UnionMember,
    /// Final-emission IR payload type nodes in declared position order.
    pub payload_nodes: Vec<CheckedNodeId>,
    /// Payload types in declared position order.
    pub payload: Arc<[ValueType]>,
    /// The clock entries of the payload positions, by ordinal in the declared
    /// payload; `payload_nodes` and `payload` hold the data positions only.
    pub clock_payload: Vec<SelectedUnionClockPayloadRow>,
}

/// One clock payload position of a source union member (FR-367 "Member
/// entries").
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedUnionClockPayloadRow {
    /// The position in the declared payload.
    pub ordinal: u64,
    /// Declared presence.
    pub presence: Presence,
    /// The FSpec FR-789 rendering of the position's type.
    pub member_type: Box<str>,
    /// The collection layers of the position's type, outermost first.
    pub collections: Vec<super::source_object::SelectedClockCollectionLayer>,
}

impl SelectedUnionMemberRow {
    /// Carry one sealed member and its complete positional payload types.
    pub fn new(
        member: UnionMember,
        payload_nodes: Vec<CheckedNodeId>,
        payload: Vec<ValueType>,
    ) -> Self {
        Self {
            member,
            payload_nodes,
            payload: payload.into(),
            clock_payload: Vec::new(),
        }
    }
}

/// One source-owned selected union's complete FSL-stage declaration witness.
///
/// IR validates its structural join and member census. Opaque Exact identities
/// and payload types remain producer facts; caller-created rows are not FSL
/// authority.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedSourceUnionRow {
    /// The union declaration's admitted structural node.
    pub structural_node: CheckedNodeId,
    /// Authority of the selected raw source.
    pub source_authority: Box<str>,
    /// Identity of the selected raw source.
    pub source_identity: Box<str>,
    /// Original qualified declaration segments in that source.
    pub qualified_declaration: Vec<Box<str>>,
    /// FSL's union type handle used by `ValueType::Composite`.
    pub type_handle: NodeKey,
    /// FSL's settled union declaration key used by sealed member bindings.
    pub settled_key: NodeKey,
    /// Every sealed member and ordered payload type, in declaration order.
    pub members: Vec<SelectedUnionMemberRow>,
}

/// One FSL-stage member of a source-owned record, in declaration order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedSourceRecordMemberRow {
    /// Original declared field name in the selected source.
    pub original_member_identity: Box<str>,
    /// Name of the admitted record binding.
    pub admitted_name: Box<str>,
    /// Declared presence, independent of the field's Exact value type.
    pub presence: Presence,
    /// Final emitted type node referenced by the binding; `None` for a clock
    /// entry, which has no node (FR-367 "Member entries").
    pub type_node: Option<CheckedNodeId>,
    /// FSL-issued Exact value type after presence handling; `None` exactly
    /// for a clock entry, which no Exact projection reads.
    pub value_type: Option<Arc<ValueType>>,
    /// The FSpec FR-789 rendering of a clock entry's type; `None` for a data
    /// entry.
    pub member_type: Option<Box<str>>,
    /// The collection layers of a clock entry, outermost first.
    pub collections: Vec<super::source_object::SelectedClockCollectionLayer>,
}

/// One complete FSL-stage source-record declaration and ordered member witness.
///
/// IR checks admitted structural correspondence; caller-created opaque Exact
/// keys and types do not thereby acquire FSL producer authority.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedSourceRecordRow {
    /// Final admitted record declaration node.
    pub structural_node: CheckedNodeId,
    /// Selected raw source authority.
    pub source_authority: Box<str>,
    /// Selected raw source identity.
    pub source_identity: Box<str>,
    /// Original qualified declaration segments.
    pub qualified_declaration: Vec<Box<str>>,
    /// FSL-issued Exact record type handle.
    pub record_key: NodeKey,
    /// Every declared member in producer order.
    pub members: Vec<SelectedSourceRecordMemberRow>,
}

/// One source tuple position, in original zero-based declaration order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedTuplePositionRow {
    /// Original positional identity in the source declaration.
    pub ordinal: u64,
    /// Final emitted IR node of this position's type; `None` for a clock
    /// position, which has no node.
    pub type_node: Option<CheckedNodeId>,
    /// FSL-issued opaque Exact type of this position; `None` exactly for a
    /// clock position.
    pub value_type: Option<Arc<ValueType>>,
    /// The FSpec FR-789 rendering of a clock position's type; `None` for a
    /// data position.
    pub member_type: Option<Box<str>>,
    /// The collection layers of a clock position, outermost first.
    pub collections: Vec<super::source_object::SelectedClockCollectionLayer>,
}

/// Complete selected source tuple declaration and ordered position witness.
///
/// IR verifies structural correspondence. Caller-created opaque Exact values
/// do not thereby acquire FSL producer authority.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedSourceTupleRow {
    /// Final admitted tuple declaration node.
    pub structural_node: CheckedNodeId,
    /// Selected raw source authority.
    pub source_authority: Box<str>,
    /// Selected raw source identity.
    pub source_identity: Box<str>,
    /// Original qualified declaration segments.
    pub qualified_declaration: Vec<Box<str>>,
    /// FSL-issued `AdmittedComposite::key()` Exact type handle.
    pub type_handle: NodeKey,
    /// Every position in original declaration order.
    pub positions: Vec<SelectedTuplePositionRow>,
}

/// One anonymous collection type paired with its final emitted nodes.
///
/// The checked Exact value is a producer fact. This row has no source owner or
/// declaration identity; its admitted structural nodes establish the join.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedSourceCollectionRow {
    /// The collection type node, including bounds when present.
    pub structural_node: CheckedNodeId,
    /// The underlying sequence, set, bag, ordered-set or map node.
    pub base_node: CheckedNodeId,
    /// The map's admitted key type; absent for unary collections.
    pub key_node: Option<CheckedNodeId>,
    /// The base node's element type, or its value type for a map.
    pub element_node: CheckedNodeId,
    /// The checker's complete Exact collection type.
    pub value_type: Arc<ValueType>,
}

impl SelectedSourceUnionRow {
    /// Carry the complete selected source-union claim.
    pub fn new(
        structural_node: CheckedNodeId,
        source_authority: impl Into<Box<str>>,
        source_identity: impl Into<Box<str>>,
        qualified_declaration: Vec<Box<str>>,
        type_handle: NodeKey,
        settled_key: NodeKey,
        members: Vec<SelectedUnionMemberRow>,
    ) -> Self {
        Self {
            structural_node,
            source_authority: source_authority.into(),
            source_identity: source_identity.into(),
            qualified_declaration,
            type_handle,
            settled_key,
            members,
        }
    }
}

fn source_union_row_matches(
    package: &CheckedPackageV2,
    row: &SelectedSourceUnionRow,
    budget: &ProjectionBudget<'_>,
) -> Result<bool, ExactTypeProjectionError> {
    let id = &row.structural_node;
    let Some(node) = package.node(id) else {
        return Ok(false);
    };
    let selected_source = package.lock().sources.iter().any(|source| {
        source.authority == row.source_authority && source.identity == row.source_identity
    });
    let matching_owner = matches!(
        &node.owner,
        Some(CheckedNodeOwner::Source { authority, identity })
            if authority == &row.source_authority && identity == &row.source_identity
    );
    let matching_declaration = node
        .declaration
        .as_ref()
        .is_some_and(|declaration| declaration.qualified_name == row.qualified_declaration);
    let admitted_members = package.term(id).and_then(typed_aggregate);
    for member in &row.members {
        if !clock_payload_holds(member, budget)? {
            return Ok(false);
        }
    }
    Ok(package.node_kind(id) == Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Union))
        && selected_source
        && matching_owner
        && matching_declaration
        && admitted_members.as_ref().is_some_and(|members| {
            members.len() == row.members.len()
                && members
                    .iter()
                    .zip(&row.members)
                    .all(|(admitted, supplied)| {
                        let CheckedTerm::Binding { name, value, .. } = admitted else {
                            return false;
                        };
                    name.as_ref() == supplied.member.identifier()
                        && typed_aggregate(value).is_some_and(|payload| {
                            payload.len() == supplied.payload.len()
                                && payload.len() == supplied.payload_nodes.len()
                                && payload.iter().zip(&supplied.payload_nodes).all(
                                    |(admitted, claimed)| {
                                        matches!(admitted, CheckedTerm::Reference { target } if target == claimed)
                                    },
                                )
                        })
                            && supplied.member.declaration() == &row.settled_key
                            && supplied.member.variant().owner() == &row.settled_key
                        && supplied.member.variant().case() == name.as_ref()
                    })
        }))
}

// The unmetered matcher is also used by the read-only projection. Its native
// caller admits every string it may inspect before entering that matcher.
fn charge_source_union_text(
    package: &CheckedPackageV2,
    row: &SelectedSourceUnionRow,
    budget: &mut ProjectionBudget<'_>,
) -> Result<(), ExactTypeProjectionError> {
    let id = &row.structural_node;
    for source in &package.lock().sources {
        charge_native_text_pair(
            budget,
            id,
            "source_union_source",
            &source.authority,
            &row.source_authority,
        )?;
        charge_native_text_pair(
            budget,
            id,
            "source_union_source",
            &source.identity,
            &row.source_identity,
        )?;
    }
    if let Some(node) = package.node(id) {
        if let Some(CheckedNodeOwner::Source {
            authority,
            identity,
        }) = &node.owner
        {
            charge_native_text_pair(
                budget,
                id,
                "source_union_owner",
                authority,
                &row.source_authority,
            )?;
            charge_native_text_pair(
                budget,
                id,
                "source_union_owner",
                identity,
                &row.source_identity,
            )?;
        }
        if let Some(declaration) = &node.declaration {
            for segment in &declaration.qualified_name {
                check_native_text(budget, segment)?;
                poll_bounded_step(budget, id, id, "source_union_declaration", 1)?;
            }
            for segment in &row.qualified_declaration {
                check_native_text(budget, segment)?;
                poll_bounded_step(budget, id, id, "source_union_declaration", 1)?;
            }
        }
    }
    if let Some(members) = package.term(id).and_then(typed_aggregate) {
        for member in members {
            if let CheckedTerm::Binding { name, .. } = member {
                check_native_text(budget, name)?;
                poll_bounded_step(budget, id, id, "source_union_member", 1)?;
            }
        }
        for member in &row.members {
            poll_bounded_step(
                budget,
                id,
                id,
                "source_union_payload",
                member.payload_nodes.len() as u128,
            )?;
            check_native_text(budget, member.member.identifier())?;
            check_native_text(budget, member.member.variant().case())?;
        }
    }
    Ok(())
}

/// Each entry is exactly a data entry (a type node, no rendering, no layers) or
/// exactly a clock entry (no type node, a rendering): FR-367 "Member entries".
fn clock_entries_are_well_formed<T>(
    entries: &[T],
    parts: impl Fn(
        &T,
    ) -> (
        Option<&CheckedNodeId>,
        Option<&str>,
        &Vec<super::source_object::SelectedClockCollectionLayer>,
    ),
) -> bool {
    entries.iter().all(|entry| {
        let (node, rendering, layers) = parts(entry);
        match (node, rendering) {
            (Some(_), None) => layers.is_empty(),
            (None, Some(_)) => true,
            _ => false,
        }
    })
}

/// FR-367 "Member entries": a clock entry's `member_type` is a rendering
/// whose terminal is the native clock type.
fn clock_entry_terminal(rendering: Option<&str>) -> bool {
    rendering.is_some_and(super::source_object::clock_terminal)
}

/// The payload ordinals of a union member's clock entries are unique and
/// within the declared payload, which is its data positions and its clock
/// positions together (FR-367 "Member entries").
fn clock_payload_holds(
    member: &SelectedUnionMemberRow,
    budget: &ProjectionBudget<'_>,
) -> Result<bool, ExactTypeProjectionError> {
    let total = member.payload_nodes.len() + member.clock_payload.len();
    let mut seen = storage::LeasedVec::with_capacity(budget.storage(), member.clock_payload.len())
        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
    for entry in &member.clock_payload {
        budget
            .bounds()
            .poll()
            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        if !clock_entry_terminal(Some(&entry.member_type))
            || !usize::try_from(entry.ordinal).is_ok_and(|ordinal| ordinal < total)
            || !seen
                .insert_unique(entry.ordinal)
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn source_record_row_matches(
    package: &CheckedPackageV2,
    row: &SelectedSourceRecordRow,
    budget: &ProjectionBudget<'_>,
) -> Result<bool, ExactTypeProjectionError> {
    let Some(node) = package.node(&row.structural_node) else {
        return Ok(false);
    };
    let selected_source = package.lock().sources.iter().any(|source| {
        source.authority == row.source_authority && source.identity == row.source_identity
    });
    let matching_owner = matches!(
        &node.owner,
        Some(CheckedNodeOwner::Source { authority, identity })
            if authority == &row.source_authority && identity == &row.source_identity
    );
    let matching_declaration = node
        .declaration
        .as_ref()
        .is_some_and(|declaration| declaration.qualified_name == row.qualified_declaration);
    let Some(bindings) = package.term(&row.structural_node).and_then(typed_aggregate) else {
        return Ok(false);
    };
    let mut original_names = storage::LeasedVec::with_capacity(budget.storage(), row.members.len())
        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
    for member in row
        .members
        .iter()
        .filter(|member| member.type_node.is_some())
    {
        budget
            .bounds()
            .poll()
            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        if !original_names
            .insert_unique(member.original_member_identity.as_ref())
            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?
        {
            return Ok(false);
        }
    }
    Ok(package.node_kind(&row.structural_node)
        == Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Record))
        && selected_source
        && matching_owner
        && matching_declaration
        && clock_entries_are_well_formed(&row.members, |member| {
            (
                member.type_node.as_ref(),
                member.member_type.as_deref(),
                &member.collections,
            )
        })
        && row
            .members
            .iter()
            .filter(|member| member.type_node.is_none())
            .all(|member| {
                clock_entry_terminal(member.member_type.as_deref())
                    && !bindings.iter().any(|binding| {
                        matches!(binding, CheckedTerm::Binding { name, .. }
                            if name.as_ref() == member.admitted_name.as_ref())
                    })
            })
        && bindings.len()
            == row
                .members
                .iter()
                .filter(|member| member.type_node.is_some())
                .count()
        && bindings
            .iter()
            .zip(
                row.members
                    .iter()
                    .filter(|member| member.type_node.is_some()),
            )
            .all(|(binding, supplied)| {
                let CheckedTerm::Binding { name, value, .. } = binding else {
                    return false;
                };
                if supplied.original_member_identity.is_empty()
                    || name.as_ref() != supplied.admitted_name.as_ref()
                {
                    return false;
                }
                let (optional, target) = match value.as_ref() {
                    CheckedTerm::Reference { target } => (false, target),
                    CheckedTerm::Aggregate { members, .. } => {
                        let [CheckedTerm::Binding { name, value, .. }] = members.as_slice() else {
                            return false;
                        };
                        if name.internal_kind() != super::TermBindingName::Optional {
                            return false;
                        }
                        let CheckedTerm::Reference { target } = value.as_ref() else {
                            return false;
                        };
                        (true, target)
                    }
                    _ => return false,
                };
                supplied.type_node.as_ref() == Some(target)
                    && package.node(target).is_some()
                    && optional == (supplied.presence == Presence::Optional)
            }))
}

fn source_tuple_row_matches(package: &CheckedPackageV2, row: &SelectedSourceTupleRow) -> bool {
    let Some(node) = package.node(&row.structural_node) else {
        return false;
    };
    let selected_source = package.lock().sources.iter().any(|source| {
        source.authority == row.source_authority && source.identity == row.source_identity
    });
    let matching_owner = matches!(
        &node.owner,
        Some(CheckedNodeOwner::Source { authority, identity })
            if authority == &row.source_authority && identity == &row.source_identity
    );
    let matching_declaration = node
        .declaration
        .as_ref()
        .is_some_and(|declaration| declaration.qualified_name == row.qualified_declaration);
    let Some(admitted) = package.term(&row.structural_node).and_then(typed_aggregate) else {
        return false;
    };
    package.node_kind(&row.structural_node)
        == Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Tuple))
        && selected_source
        && matching_owner
        && matching_declaration
        && clock_entries_are_well_formed(&row.positions, |position| {
            (position.type_node.as_ref(), position.member_type.as_deref(), &position.collections)
        })
        && row
            .positions
            .iter()
            .filter(|position| position.type_node.is_none())
            .all(|position| clock_entry_terminal(position.member_type.as_deref()))
        && row
            .positions
            .iter()
            .enumerate()
            .all(|(ordinal, position)| u64::try_from(ordinal) == Ok(position.ordinal))
        && admitted.len() == row.positions.iter().filter(|p| p.type_node.is_some()).count()
        && admitted
            .iter()
            .zip(row.positions.iter().filter(|position| position.type_node.is_some()))
            .all(|(term, position)| {
                matches!(term, CheckedTerm::Reference { target }
                    if position.type_node.as_ref() == Some(target) && package.node(target).is_some())
            })
}

/// One source-owned enum case's FSL-stage Exact member identity.
///
/// The enum-member form is fixed by this row type. A later admitted join must
/// verify the parent declaration, its selected source and this exact case.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedEnumMemberRow {
    /// The enum member's admitted structural node.
    pub structural_node: CheckedNodeId,
    /// Authority of the selected raw source declaring its enum.
    pub source_authority: Box<str>,
    /// Identity of the selected raw source declaring its enum.
    pub source_identity: Box<str>,
    /// The selected enum declaration's admitted structural node.
    pub declaration_node: CheckedNodeId,
    /// Original qualified identity of the selected enum declaration.
    pub declaration_qualified_name: Vec<Box<str>>,
    /// The original member case in that enum declaration.
    pub case: Box<str>,
    /// The member key issued by the FSL checking stage.
    pub member_key: NodeKey,
    /// FSL-issued variant identity at this case's canonical rank.
    pub variant: VariantId,
}

impl SelectedEnumMemberRow {
    /// Carry the complete selected enum-member identity claim.
    pub fn new(
        structural_node: CheckedNodeId,
        source_authority: impl Into<Box<str>>,
        source_identity: impl Into<Box<str>>,
        declaration_node: CheckedNodeId,
        declaration_qualified_name: Vec<Box<str>>,
        case: impl Into<Box<str>>,
        member_key: NodeKey,
        variant: VariantId,
    ) -> Self {
        Self {
            structural_node,
            source_authority: source_authority.into(),
            source_identity: source_identity.into(),
            declaration_node,
            declaration_qualified_name,
            case: case.into(),
            member_key,
            variant,
        }
    }
}

/// One complete source enum declaration and its canonical ordered case rows.
///
/// The opaque Exact identities are producer claims. IR verifies their
/// structural correspondence with admitted nodes and the supplied shape.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedSourceEnumRow {
    /// Selected declaration and FSL-issued Exact shape.
    pub declaration: SelectedEnumDeclarationRow,
    /// Every admitted case in canonical order.
    pub members: Vec<SelectedEnumMemberRow>,
}

fn source_enum_error(
    requested: &CheckedNodeId,
    at: &CheckedNodeId,
    code: ExactTypeProjectionErrorCode,
    work: &mut ProjectionBudget<'_>,
) -> ExactTypeProjectionError {
    exact_diagnostic(
        work,
        code,
        requested,
        Some(at),
        ExactDiagnosticForm::Literal("selected_source_enum"),
    )
}

fn validate_source_enum_row(
    package: &CheckedPackageV2,
    row: &SelectedSourceEnumRow,
    requested: &CheckedNodeId,
    work: &mut ProjectionBudget<'_>,
) -> Result<(), ExactTypeProjectionError> {
    let declaration = &row.declaration;
    let id = &declaration.structural_node;
    charge_work(requested, id, "source_enum_row", work)?;
    let node = package
        .node(id)
        .ok_or_else(|| selected_declaration_error_budgeted(package, id, requested, work))?;
    let mut selected_source = false;
    for source in &package.lock().sources {
        charge_work(requested, id, "selected_source", work)?;
        selected_source |= source.authority == declaration.source_authority
            && source.identity == declaration.source_identity;
    }
    for segment in &declaration.qualified_declaration {
        check_native_text(work, segment)?;
        charge_work(requested, id, "enum_declaration", work)?;
    }
    let matching_owner = matches!(&node.owner,
        Some(CheckedNodeOwner::Source { authority, identity })
            if authority == &declaration.source_authority
                && identity == &declaration.source_identity);
    let matching_declaration = node
        .declaration
        .as_ref()
        .is_some_and(|name| name.qualified_name == declaration.qualified_declaration);
    let details = match &node.body {
        CheckedTerm::NominalBody(body) => body.enum_details(),
        _ => None,
    };
    let Some((ordered, cases)) = details else {
        return Err(source_enum_error(
            requested,
            id,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            work,
        ));
    };
    if package.node_kind(id) != Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Enum))
        || !selected_source
        || !matching_owner
        || !matching_declaration
        || declaration.shape.is_ordered() != ordered
        || cases.len() != row.members.len()
    {
        return Err(source_enum_error(
            requested,
            id,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            work,
        ));
    }
    let mut variants = declaration.shape.variants();
    let mut seen_nodes = storage::LeasedVec::with_capacity(work.storage(), row.members.len())
        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
    let mut seen_keys = storage::LeasedVec::with_capacity(work.storage(), row.members.len())
        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
    let mut seen_variants = storage::LeasedVec::with_capacity(work.storage(), row.members.len())
        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
    for (case, member) in cases.iter().zip(&row.members) {
        let at = &member.structural_node;
        charge_work(requested, at, "enum_case", work)?;
        check_native_text(work, case)?;
        check_native_text(work, &member.case)?;
        let Some(variant) = variants.next() else {
            return Err(source_enum_error(
                requested,
                at,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                work,
            ));
        };
        if member.declaration_node != *id
            || member.declaration_qualified_name != declaration.qualified_declaration
            || member.source_authority != declaration.source_authority
            || member.source_identity != declaration.source_identity
            || member.case != *case
            || member.variant != *variant
        {
            return Err(source_enum_error(
                requested,
                at,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                work,
            ));
        }
        if seen_nodes.contains(&at)
            || seen_keys.contains(&&member.member_key)
            || seen_variants.contains(&&member.variant)
            || member.member_key == declaration.node_key
        {
            return Err(source_enum_error(
                requested,
                at,
                ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                work,
            ));
        }
        seen_nodes
            .insert_unique(at)
            .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
        seen_keys
            .insert_unique(&member.member_key)
            .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
        seen_variants
            .insert_unique(&member.variant)
            .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
        let member_node = package
            .node(at)
            .ok_or_else(|| selected_declaration_error_budgeted(package, at, requested, work))?;
        let literal_matches = matches!(
            &member_node.body,
            CheckedTerm::Literal { type_id, value_kind: LiteralKind::Enum, value }
                if type_id == id && value.as_str() == Some(case)
        );
        if package.node_kind(at) != Some(CheckedNodeKind::Value(ValueForm::EnumValue))
            || member_node.semantic_type != *id
            || member_node.occurrences.is_empty()
            || !literal_matches
        {
            return Err(source_enum_error(
                requested,
                at,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                work,
            ));
        }
        // Enum-value nodes are owner-free. Admission requires one source-map
        // entry per occurrence; its regions identify the selected raw source.
        for occurrence in &member_node.occurrences {
            charge_work(requested, at, "enum_case_occurrence", work)?;
            let source_entry = package
                .source_position(at, &occurrence.role, occurrence.ordinal)
                .and_then(|position| package.source_map().get(position));
            let Some(source_entry) = source_entry.filter(|entry| !entry.regions.is_empty()) else {
                return Err(source_enum_error(
                    requested,
                    at,
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    work,
                ));
            };
            for region in &source_entry.regions {
                charge_work(requested, at, "enum_case_source", work)?;
                if region.source.authority != declaration.source_authority
                    || region.source.identity != declaration.source_identity
                {
                    return Err(source_enum_error(
                        requested,
                        at,
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        work,
                    ));
                }
            }
        }
    }
    if variants.next().is_some() {
        return Err(source_enum_error(
            requested,
            id,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            work,
        ));
    }
    Ok(())
}

fn source_collection_error(
    requested: &CheckedNodeId,
    at: &CheckedNodeId,
    code: ExactTypeProjectionErrorCode,
    work: &mut ProjectionBudget<'_>,
) -> ExactTypeProjectionError {
    exact_diagnostic(
        work,
        code,
        requested,
        Some(at),
        ExactDiagnosticForm::Literal("selected_source_collection"),
    )
}

fn exact_collection_kind(form: CompositeTypeForm) -> Option<CollectionKind> {
    match form {
        CompositeTypeForm::Sequence => Some(CollectionKind::Sequence),
        CompositeTypeForm::Set => Some(CollectionKind::Set),
        CompositeTypeForm::Bag => Some(CollectionKind::Bag),
        CompositeTypeForm::OrderedSet => Some(CollectionKind::OrderedSet),
        _ => None,
    }
}

#[implements("FR-357-AC-24")]
fn source_map_key_matches(
    package: &CheckedPackageV2,
    row: &SelectedSourceCollectionRow,
    requested: &CheckedNodeId,
    work: &mut ProjectionBudget<'_>,
) -> Result<SourceMapKeyCheck, ExactTypeProjectionError> {
    let Some(key_node) = &row.key_node else {
        return Ok(SourceMapKeyCheck::KeyMismatch);
    };
    let Some([key, value]) = package.term(&row.base_node).and_then(typed_aggregate) else {
        return Ok(SourceMapKeyCheck::ExactMismatch);
    };
    if typed_binding(key, "key").and_then(typed_reference) != Some(key_node) {
        return Ok(SourceMapKeyCheck::KeyMismatch);
    }
    if typed_binding(value, "value").and_then(typed_reference) != Some(&row.element_node) {
        return Ok(SourceMapKeyCheck::ExactMismatch);
    }
    let ValueType::Map(map) = row.value_type.as_ref() else {
        return Ok(SourceMapKeyCheck::ExactMismatch);
    };
    let Some(expected) = package.project_map_key_type(requested, key_node, work)? else {
        return Ok(SourceMapKeyCheck::ExactMismatch);
    };
    Ok(
        if compare_source_collection_value(&expected, map.key(), requested, key_node, work)? {
            SourceMapKeyCheck::Match
        } else {
            SourceMapKeyCheck::KeyMismatch
        },
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SourceMapKeyCheck {
    Match,
    KeyMismatch,
    ExactMismatch,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CollectionKeyErrorPolicy {
    ExactIdentity,
    TypedCollectionKey,
}

/// The Exact key type of a package map whose emitted key node has `kind`: the
/// scalar key types with a canonical key and no further declaration. `Text`
/// is keyed as the native string.
fn map_key_type(kind: Option<CheckedNodeKind>) -> Option<ValueType> {
    match kind? {
        CheckedNodeKind::ScalarType(ScalarTypeForm::Text | ScalarTypeForm::String) => {
            Some(ValueType::String)
        }
        CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean) => Some(ValueType::Boolean),
        CheckedNodeKind::ScalarType(ScalarTypeForm::Integer) => Some(ValueType::Integer),
        CheckedNodeKind::ScalarType(ScalarTypeForm::Bytes) => Some(ValueType::Bytes),
        CheckedNodeKind::ScalarType(ScalarTypeForm::JsonObject) => Some(ValueType::JsonObject),
        CheckedNodeKind::ScalarType(ScalarTypeForm::Uuid) => Some(ValueType::Uuid),
        CheckedNodeKind::ScalarType(ScalarTypeForm::Timestamp) => Some(ValueType::Timestamp),
        _ => None,
    }
}

fn validate_source_collection_row(
    package: &CheckedPackageV2,
    row: &SelectedSourceCollectionRow,
    requested: &CheckedNodeId,
    work: &mut ProjectionBudget<'_>,
    key_policy: CollectionKeyErrorPolicy,
    collection_key_mismatch: &mut bool,
) -> Result<(), ExactTypeProjectionError> {
    let id = &row.structural_node;
    charge_work(requested, id, "source_collection_row", work)?;
    let node = package
        .node(id)
        .ok_or_else(|| selected_declaration_error_budgeted(package, id, requested, work))?;
    charge_work(requested, &row.base_node, "source_collection_base", work)?;
    let base = package.node(&row.base_node).ok_or_else(|| {
        selected_declaration_error_budgeted(package, &row.base_node, requested, work)
    })?;
    let Some(CheckedNodeKind::CompositeType(form)) = package.node_kind(&row.base_node) else {
        return Err(source_collection_error(
            requested,
            &row.base_node,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            work,
        ));
    };
    let kind = exact_collection_kind(form);
    if kind.is_none() && form != CompositeTypeForm::Map {
        return Err(source_collection_error(
            requested,
            &row.base_node,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            work,
        ));
    };
    let bound = if id == &row.base_node {
        if node.semantic_type != *id {
            return Err(source_collection_error(
                requested,
                id,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                work,
            ));
        }
        None
    } else {
        if package.node_kind(id)
            != Some(CheckedNodeKind::BoundedDomain(
                BoundedDomainForm::CollectionBounds,
            ))
            || node.semantic_type != row.base_node
        {
            return Err(source_collection_error(
                requested,
                id,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                work,
            ));
        }
        let (lower, upper) = package
            .term(id)
            .and_then(integer_range_bounds)
            .ok_or_else(|| {
                source_collection_error(
                    requested,
                    id,
                    ExactTypeProjectionErrorCode::UnsupportedExactType,
                    work,
                )
            })?;
        check_native_text(work, lower)?;
        check_native_text(work, upper)?;
        let lower = lower.parse::<u64>().map_err(|_| {
            source_collection_error(
                requested,
                id,
                ExactTypeProjectionErrorCode::UnsupportedExactType,
                work,
            )
        })?;
        let upper = upper.parse::<u64>().map_err(|_| {
            source_collection_error(
                requested,
                id,
                ExactTypeProjectionErrorCode::UnsupportedExactType,
                work,
            )
        })?;
        Some(CardinalityBound::new(lower, upper).map_err(|_| {
            source_collection_error(
                requested,
                id,
                ExactTypeProjectionErrorCode::UnsupportedExactType,
                work,
            )
        })?)
    };
    if form != CompositeTypeForm::Map
        && row.key_node.is_some()
        && key_policy == CollectionKeyErrorPolicy::TypedCollectionKey
    {
        *collection_key_mismatch = true;
        return Err(source_collection_error(
            requested,
            id,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            work,
        ));
    }
    if form == CompositeTypeForm::Map {
        poll_bounded_step(
            work,
            requested,
            row.key_node.as_ref().unwrap_or(id),
            "source_map_key",
            1,
        )?;
        let key_check = source_map_key_matches(package, row, requested, work)?;
        if key_check != SourceMapKeyCheck::Match {
            return Err(match (key_check, key_policy) {
                (SourceMapKeyCheck::KeyMismatch, CollectionKeyErrorPolicy::TypedCollectionKey) => {
                    *collection_key_mismatch = true;
                    source_collection_error(
                        requested,
                        id,
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        work,
                    )
                }
                _ => source_collection_error(
                    requested,
                    id,
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    work,
                ),
            });
        }
    }
    poll_bounded_step(
        work,
        requested,
        &row.element_node,
        if form == CompositeTypeForm::Map {
            "source_map_value"
        } else {
            "source_collection_element"
        },
        1,
    )?;
    if package.node(&row.element_node).is_none() {
        return Err(selected_declaration_error_budgeted(
            package,
            &row.element_node,
            requested,
            work,
        ));
    }
    if form != CompositeTypeForm::Map
        && row.key_node.is_some()
        && key_policy == CollectionKeyErrorPolicy::ExactIdentity
    {
        return Err(source_collection_error(
            requested,
            id,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            work,
        ));
    }
    let shape_matches = match (row.value_type.as_ref(), kind, form) {
        (ValueType::Collection(collection), Some(kind), _) => {
            row.key_node.is_none()
                && reference_type_target_typed(base).as_ref() == Some(&row.element_node)
                && collection.kind() == kind
                && collection.bound() == bound
        }
        (ValueType::Map(map), None, CompositeTypeForm::Map) => map.bound() == bound,
        _ => false,
    };
    if base.semantic_type != row.base_node
        || base.owner.is_some()
        || base.declaration.is_some()
        || node.owner.is_some()
        || node.declaration.is_some()
        || !shape_matches
    {
        return Err(source_collection_error(
            requested,
            id,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            work,
        ));
    }
    Ok(())
}

/// Selected identities supplied by the checking stage alongside a package.
///
/// An empty selection supports scalar reads. Identity-bearing reads refuse
/// until the selected stage supplies a complete identity witness.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SelectedExactIdentities {
    binding: Option<super::AdmissionBinding>,
    declarations: DeclarationRows,
    fields: storage::RetainedRows<SelectedExactFieldRow>,
    admitted_tuples: storage::IdentityRows<SelectedTupleDeclarationRow>,
    admitted_source_units: storage::IdentityRows<SelectedSourceUnitRow>,
    source_unions: storage::IdentityRows<SelectedSourceUnionRow>,
    source_records: storage::IdentityRows<SelectedSourceRecordRow>,
    source_tuples: storage::IdentityRows<SelectedSourceTupleRow>,
    source_enums: storage::IdentityRows<SelectedSourceEnumRow>,
    source_collections: storage::IdentityRows<SelectedSourceCollectionRow>,
    model_enum_shapes: storage::IdentityRows<super::SelectedModelEnumShapeRow>,
    model_unions: storage::IdentityRows<model_union::SelectedModelUnionRow>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct DeclarationRows(storage::RetainedRows<SelectedExactDeclarationRow>);

impl DeclarationRows {
    fn keys(&self) -> impl Iterator<Item = &CheckedNodeId> {
        self.0.iter().map(|row| &row.structural_node)
    }

    fn get(&self, node: &CheckedNodeId) -> Option<&SelectedExactDeclarationRow> {
        self.0
            .binary_search_by(|row| row.structural_node.cmp(node))
            .ok()
            .map(|index| &self.0[index])
    }

    fn contains_key(&self, node: &CheckedNodeId) -> bool {
        self.get(node).is_some()
    }

    fn values(&self) -> impl Iterator<Item = &SelectedExactDeclarationRow> {
        self.0.iter()
    }

    fn iter(&self) -> impl Iterator<Item = (&CheckedNodeId, &SelectedExactDeclarationRow)> {
        self.0.iter().map(|row| (&row.structural_node, row))
    }
}

impl SelectedExactIdentities {
    /// Join complete model enum evidence under caller value and storage bounds.
    pub fn with_admitted_model_enum_rows_bounded(
        self,
        package: &CheckedPackageV2,
        rows: super::SelectedModelEnumRows<'_>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let required = package
            .models
            .selected_declarations()
            .filter_map(|(id, declaration)| {
                (declaration.form == super::model_members::DeclarationForm::VariantType)
                    .then_some(id)
            });
        self.with_admitted_model_enum_rows_for_bounded(package, rows, required, bounds, storage)
    }

    /// Join enum evidence only for the selected variant declarations reached
    /// by a caller's closure. The public complete-package join above keeps its
    /// stronger all-selected-enums contract.
    pub(in crate::checked_package::v2) fn with_admitted_model_enum_rows_for_bounded<'a>(
        self,
        package: &CheckedPackageV2,
        rows: super::SelectedModelEnumRows<'_>,
        required: impl IntoIterator<Item = &'a CheckedNodeId>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        self.with_admitted_model_enum_rows_mode_bounded(
            package, rows, required, bounds, storage, false,
        )
    }

    pub(in crate::checked_package::v2) fn with_admitted_reached_model_enum_rows_bounded<'a>(
        self,
        package: &CheckedPackageV2,
        rows: super::SelectedModelEnumRows<'_>,
        required: impl IntoIterator<Item = &'a CheckedNodeId>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        self.with_admitted_model_enum_rows_mode_bounded(
            package, rows, required, bounds, storage, true,
        )
    }

    fn with_admitted_model_enum_rows_mode_bounded<'a>(
        self,
        package: &CheckedPackageV2,
        rows: super::SelectedModelEnumRows<'_>,
        required: impl IntoIterator<Item = &'a CheckedNodeId>,
        bounds: &Bounds,
        storage: &StorageBudget,
        reached_only: bool,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let mut budget = ProjectionBudget::new(bounds, storage);
        if let Some(first) = package.resolved_graph().nodes.first() {
            self.check_binding(package, &mut budget, &first.node_id)
                .map_err(bounded_projection_error)?;
        }
        let joined = if reached_only {
            super::model_enum_witness::join_shapes_reached_runtime_bounded(
                package, rows, required, bounds, storage,
            )
        } else {
            super::model_enum_witness::join_shapes_runtime_bounded(
                package, rows, required, bounds, storage,
            )
        };
        let shapes = joined.map_err(|error| match error {
            super::SelectedModelEnumBoundedError::Stopped(stop) => {
                ExactTypeProjectionBoundedError::Stopped(stop)
            }
            super::SelectedModelEnumBoundedError::Refused(error) => {
                use super::SelectedModelEnumErrorCode as Code;
                let code = match error.code {
                    Code::ForeignPackage => ExactTypeProjectionErrorCode::ForeignNode,
                    Code::UnknownNode => ExactTypeProjectionErrorCode::UnknownNode,
                    Code::WrongForm | Code::MismatchedWitness => {
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
                    }
                    Code::UnavailableWitness => {
                        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
                    }
                    Code::ConflictingWitness => {
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness
                    }
                    Code::Stopped => ExactTypeProjectionErrorCode::Stopped,
                };
                if let Some(stop) = error.stop {
                    return ExactTypeProjectionBoundedError::Stopped(stop);
                }
                let node = error
                    .node
                    .as_deref()
                    .expect("semantic enum refusal has its admitted locus");
                bounded_projection_error(exact_diagnostic(
                    &mut budget,
                    code,
                    node,
                    Some(node),
                    ExactDiagnosticForm::Literal("selected_model_enum"),
                ))
            }
        })?;
        let mut selected = self
            .with_model_enum_shapes(&shapes, &mut budget)
            .map_err(bounded_projection_error)?;
        selected.binding = package.admission_binding.clone();
        Ok(selected)
    }

    /// Attach only model enum shapes already joined to admitted declaration and case rows.
    pub(in crate::checked_package::v2) fn with_model_enum_shapes(
        mut self,
        rows: &[super::SelectedModelEnumShapeRow],
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        if rows.is_empty() {
            // The existing empty map already represents an empty enum selection.
            return Ok(self);
        }
        let mut shapes = storage::IdentityRows::default()
            .edit_bounded(budget.bounds(), budget.storage())
            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        for row in rows {
            let node = &row.structural_node;
            poll_bounded_step(budget, node, node, "model_enum_shape_index", 1)?;
            for segment in &node.path {
                poll_bounded_step(budget, node, node, "model_enum_shape_index", 1)?;
                if let super::CheckedNodePathSegment::Name(name) = segment {
                    check_native_text(budget, name)?;
                }
            }
            check_native_text(budget, &node.package)?;
            preflight_enum_shape_bounded_core(&row.shape, budget, node)?;
            if let Some(previous) = self.model_enum_shapes.get(node) {
                poll_bounded_step(budget, node, node, "model_enum_rejoin", 1)?;
                if previous != row {
                    return Err(exact_diagnostic(
                        budget,
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        node,
                        Some(node),
                        ExactDiagnosticForm::Literal("model_enum_rejoin"),
                    ));
                }
            }
            self.check_handle(&row.node_key, node, Some(node), budget)?;
            for case in &row.cases {
                self.check_handle(&case.member_key, node, Some(&case.structural_node), budget)?;
            }
            let (row, lease) = storage::RowCopy::new(budget.storage())
                .and_then(|copy| copy.model_enum(row))
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            shapes
                .insert_leased_bounded(row, lease, budget.bounds(), budget.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        }
        self.model_enum_shapes = shapes
            .publish_bounded(budget.bounds(), budget.storage())
            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
        Ok(self)
    }

    pub(super) fn model_enum_rows(
        &self,
    ) -> impl Iterator<Item = &super::SelectedModelEnumShapeRow> {
        self.model_enum_shapes.values()
    }

    /// An empty selection for reads of types without declaration identities.
    pub fn empty() -> Self {
        Self::default()
    }

    fn begin_source_join(
        &self,
        package: &CheckedPackageV2,
        budget: &mut ProjectionBudget<'_>,
        first: &CheckedNodeId,
    ) -> Result<Self, ExactTypeProjectionError> {
        self.check_binding(package, budget, first)?;
        let mut selected = self.clone();
        if selected.binding.is_none() {
            selected.binding = package.admission_binding.clone();
        }
        Ok(selected)
    }

    fn empty_source_join(
        &self,
        package: &CheckedPackageV2,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        if let Some(first) = package
            .resolved_graph()
            .nodes
            .first()
            .map(|node| &node.node_id)
        {
            self.check_binding(package, budget, first)?;
        }
        let mut selected = self.clone();
        if selected.binding.is_none() {
            selected.binding = package.admission_binding.clone();
        }
        Ok(selected)
    }

    /// Validate the stage's selected rows against one admitted package.
    ///
    /// This checks structural, selected-document, form and original-identity
    /// joins. IR cannot authenticate the opaque Exact payload. Production
    /// callers obtain these rows from the FSL checking/model identity stage;
    /// caller-created rows alone grant no authority.
    pub(super) fn from_stage_rows_core(
        package: &CheckedPackageV2,
        declarations: impl IntoIterator<Item = SelectedExactDeclarationRow>,
        fields: impl IntoIterator<Item = SelectedExactFieldRow>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        Self::admit_stage_rows(
            package,
            declarations.into_iter().map(|row| (row, None)),
            fields.into_iter().map(|row| (row, None)),
            budget,
        )
    }

    /// Join selected declaration and field identities under caller bounds.
    pub fn from_stage_rows_bounded(
        package: &CheckedPackageV2,
        declarations: impl IntoIterator<Item = SelectedExactDeclarationRow>,
        fields: impl IntoIterator<Item = SelectedExactFieldRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let mut budget = bounded_projection_budget(bounds, storage);
        Self::from_stage_rows_core(package, declarations, fields, &mut budget)
            .map_err(bounded_projection_error)
    }

    /// Join borrowed producer rows under caller bounds, copying each row only
    /// after its live storage has been reserved.
    pub(super) fn from_stage_rows_ref_bounded<'a>(
        package: &CheckedPackageV2,
        declarations: impl IntoIterator<Item = &'a SelectedExactDeclarationRow>,
        fields: impl IntoIterator<Item = &'a SelectedExactFieldRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let mut declaration_rows = storage::LeasedVec::with_capacity(storage, 0)
            .map_err(ExactTypeProjectionBoundedError::Stopped)?;
        for row in declarations {
            bounds
                .poll()
                .map_err(ExactTypeProjectionBoundedError::Stopped)?;
            let (row, lease) = storage::copy_declaration_row(row, storage)
                .map_err(ExactTypeProjectionBoundedError::Stopped)?;
            declaration_rows
                .push((row, Some(lease)))
                .map_err(ExactTypeProjectionBoundedError::Stopped)?;
        }
        let (declaration_rows, declaration_storage) = declaration_rows.into_parts();

        let mut field_rows = storage::LeasedVec::with_capacity(storage, 0)
            .map_err(ExactTypeProjectionBoundedError::Stopped)?;
        for row in fields {
            bounds
                .poll()
                .map_err(ExactTypeProjectionBoundedError::Stopped)?;
            let (row, lease) = storage::copy_field_row(row, storage)
                .map_err(ExactTypeProjectionBoundedError::Stopped)?;
            field_rows
                .push((row, Some(lease)))
                .map_err(ExactTypeProjectionBoundedError::Stopped)?;
        }
        let (field_rows, field_storage) = field_rows.into_parts();

        let mut budget = bounded_projection_budget(bounds, storage);
        let result = Self::admit_stage_rows(package, declaration_rows, field_rows, &mut budget)
            .map_err(bounded_projection_error);
        drop((declaration_storage, field_storage));
        result
    }

    /// Internal acquisition of rows whose owned storage was admitted during
    /// copying. Their backing leases move into the published selection.
    pub(super) fn admit_stage_rows(
        package: &CheckedPackageV2,
        declarations: impl IntoIterator<
            Item = (
                SelectedExactDeclarationRow,
                Option<filament_exact::StorageLease>,
            ),
        >,
        fields: impl IntoIterator<Item = (SelectedExactFieldRow, Option<filament_exact::StorageLease>)>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        let mut declarations = declarations.into_iter().peekable();
        let mut fields = fields.into_iter().peekable();
        let first = declarations
            .peek()
            .map(|(row, _)| &row.structural_node)
            .or_else(|| fields.peek().map(|(row, _)| &row.record_node))
            .or_else(|| {
                package
                    .resolved_graph()
                    .nodes
                    .first()
                    .map(|node| &node.node_id)
            });
        if let Some(first) = first {
            complete_witness::check_package_binding(None, package, budget, first)?;
        }
        (|| {
            let mut selected = Self::empty();
            selected.binding = package.admission_binding.clone();
            let mut retained_declarations =
                storage::LeasedVec::<SelectedExactDeclarationRow>::with_capacity(
                    budget.storage(),
                    0,
                )
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            let mut node_identities =
                storage::LeasedVec::<NodeKey>::with_capacity(budget.storage(), 0)
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            let mut object_identities =
                storage::LeasedVec::<EffectiveId>::with_capacity(budget.storage(), 0)
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            for (row, retained_storage) in declarations {
                let node = &row.structural_node;
                poll_bounded_step(budget, node, node, "stage_declaration", 1)?;
                let Some((document, original, form)) =
                    admitted_selected_declaration_native(package, node, budget)?
                else {
                    return Err(selected_declaration_error(package, node, budget));
                };
                charge_native_text_pair(
                    budget,
                    node,
                    "stage_document",
                    document,
                    &row.selected_document,
                )?;
                charge_native_text_pair(
                    budget,
                    node,
                    "stage_original",
                    original,
                    &row.original_identity,
                )?;
                if document != row.selected_document.as_ref()
                    || original != row.original_identity.as_ref()
                    || !row.form.matches_admitted(form)
                    || !row.form.matches(&row.exact_identity)
                {
                    return Err(witness_error(
                        node,
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        budget,
                    ));
                }
                let unique_exact = match &row.exact_identity {
                    SelectedExactIdentity::Record(key)
                    | SelectedExactIdentity::Union(key)
                    | SelectedExactIdentity::DeclaredUnit(UnitId::Declared(key)) => {
                        node_identities.binary_search(key).is_err()
                    }
                    SelectedExactIdentity::Object(effective) => {
                        object_identities.binary_search(effective).is_err()
                    }
                    SelectedExactIdentity::DeclaredUnit(UnitId::Compound(_)) => false,
                };
                poll_bounded_step(budget, node, node, "stage_uniqueness", 3)?;
                let mut owner_exists = false;
                for prior in &retained_declarations {
                    poll_bounded_step(budget, node, node, "stage_owner", 1)?;
                    charge_native_text_pair(
                        budget,
                        node,
                        "stage_owner",
                        &prior.selected_document,
                        &row.selected_document,
                    )?;
                    charge_native_text_pair(
                        budget,
                        node,
                        "stage_owner",
                        &prior.original_identity,
                        &row.original_identity,
                    )?;
                    owner_exists |= prior.selected_document == row.selected_document
                        && prior.form == row.form
                        && prior.original_identity == row.original_identity;
                }
                let position =
                    retained_declarations.binary_search_by(|prior| prior.structural_node.cmp(node));
                if !unique_exact || owner_exists || position.is_ok() {
                    return Err(witness_error(
                        node,
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        budget,
                    ));
                }
                match &row.exact_identity {
                    SelectedExactIdentity::Object(id) => {
                        preflight_effective_bounded_core(id, budget, node)?;
                    }
                    SelectedExactIdentity::DeclaredUnit(id) => {
                        preflight_unit_bounded_core(id, budget, node)?;
                    }
                    SelectedExactIdentity::Record(_) | SelectedExactIdentity::Union(_) => {}
                }
                let storage_lease = match retained_storage {
                    Some(lease) => lease,
                    None => budget
                        .storage()
                        .reserve(storage::declaration_owned_bytes(&row))
                        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?,
                };
                match &row.exact_identity {
                    SelectedExactIdentity::Record(key)
                    | SelectedExactIdentity::Union(key)
                    | SelectedExactIdentity::DeclaredUnit(UnitId::Declared(key)) => {
                        let index = node_identities
                            .binary_search(key)
                            .expect_err("checked unique identity");
                        node_identities
                            .insert(index, key.clone())
                            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                    }
                    SelectedExactIdentity::Object(effective) => {
                        let index = object_identities
                            .binary_search(effective)
                            .expect_err("checked unique identity");
                        object_identities
                            .insert(index, effective.clone())
                            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                    }
                    SelectedExactIdentity::DeclaredUnit(UnitId::Compound(_)) => {}
                }
                retained_declarations
                    .insert(position.expect_err("checked unique node"), row)
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                retained_declarations.retain_payload(storage_lease);
            }
            drop(node_identities);
            drop(object_identities);
            selected.declarations = DeclarationRows(
                storage::RetainedRows::publish_bounded(
                    retained_declarations,
                    budget.bounds(),
                    budget.storage(),
                )
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?,
            );
            let mut retained_fields =
                storage::LeasedVec::<SelectedExactFieldRow>::with_capacity(budget.storage(), 0)
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            let mut seen_members =
                storage::LeasedVec::<MemberId>::with_capacity(budget.storage(), 0)
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            for (row, retained_storage) in fields {
                let node = &row.record_node;
                poll_bounded_step(budget, node, node, "stage_field", 1)?;
                let Some((document, original, form)) = package.models.selected_declaration(node)
                else {
                    return Err(selected_declaration_error(package, node, budget));
                };
                charge_native_text_pair(
                    budget,
                    node,
                    "stage_field_document",
                    document,
                    &row.selected_document,
                )?;
                charge_native_text_pair(
                    budget,
                    node,
                    "stage_field_original",
                    original,
                    &row.record_original_identity,
                )?;
                let mut field_matches = false;
                if let Some((_, admitted_fields)) = package.models.selected_record_fields(node) {
                    for field in admitted_fields {
                        poll_bounded_step(budget, node, node, "stage_field_identity", 1)?;
                        charge_native_text_pair(
                            budget,
                            node,
                            "stage_field_identity",
                            field.identity,
                            &row.field_original_identity,
                        )?;
                        field_matches |= field.identity == row.field_original_identity.as_ref();
                    }
                }
                if document != row.selected_document.as_ref()
                    || original != row.record_original_identity.as_ref()
                    || form != DeclarationForm::RecordValueType
                    || !field_matches
                {
                    return Err(witness_error(
                        node,
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        budget,
                    ));
                }
                let Some(declaration) = selected.declarations.get(node) else {
                    return Err(witness_error(
                        node,
                        ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                        budget,
                    ));
                };
                let SelectedExactIdentity::Record(record_key) = &declaration.exact_identity else {
                    return Err(witness_error(
                        node,
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        budget,
                    ));
                };
                if !matches!(row.member_id.owner(), MemberOwner::Node(key) if key == record_key) {
                    return Err(witness_error(
                        node,
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        budget,
                    ));
                }
                poll_bounded_step(budget, node, node, "stage_field_uniqueness", 2)?;
                let mut field_exists = false;
                for prior in &retained_fields {
                    poll_bounded_step(budget, node, node, "stage_field_prior", 1)?;
                    charge_native_text_pair(
                        budget,
                        node,
                        "stage_field_prior",
                        &prior.field_original_identity,
                        &row.field_original_identity,
                    )?;
                    field_exists |= prior.record_node == *node
                        && prior.field_original_identity == row.field_original_identity;
                }
                let member_position = seen_members.binary_search(&row.member_id);
                if field_exists || member_position.is_ok() {
                    return Err(witness_error(
                        node,
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        budget,
                    ));
                }
                let storage_lease = match retained_storage {
                    Some(lease) => lease,
                    None => budget
                        .storage()
                        .reserve(storage::field_owned_bytes(&row))
                        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?,
                };
                seen_members
                    .insert(
                        member_position.expect_err("checked unique member"),
                        row.member_id.clone(),
                    )
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                retained_fields
                    .push(row)
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                retained_fields.retain_payload(storage_lease);
            }
            drop(seen_members);
            selected.fields = storage::RetainedRows::publish_bounded(
                retained_fields,
                budget.bounds(),
                budget.storage(),
            )
            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            Ok(selected)
        })()
    }

    /// The validated declaration rows, keyed by structural node identity.
    pub fn declaration_rows(&self) -> impl Iterator<Item = &SelectedExactDeclarationRow> {
        self.declarations.values()
    }

    /// The validated effective-field rows in producer order.
    pub fn field_rows(&self) -> &[SelectedExactFieldRow] {
        &self.fields
    }

    /// Join complete source-owned union rows to this package's selected lock.
    ///
    /// The source stage supplies opaque keys, sealed members and payload types.
    /// This check establishes only their structural correspondence with the
    /// admitted package; it does not authenticate a caller as that stage.
    fn with_source_union_rows_core(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedSourceUnionRow>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        self.with_source_union_claims(
            package,
            rows.into_iter().map(storage::RowClaim::Owned),
            budget,
        )
    }

    /// Join source-owned union rows under caller bounds.
    pub fn with_source_union_rows_bounded(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedSourceUnionRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let mut budget = bounded_projection_budget(bounds, storage);
        self.with_source_union_rows_core(package, rows, &mut budget)
            .map_err(bounded_projection_error)
    }

    /// Join borrowed source-owned union rows under caller bounds.
    pub(super) fn with_source_union_rows_ref_bounded<'r>(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = &'r SelectedSourceUnionRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let mut budget = bounded_projection_budget(bounds, storage);
        self.with_source_union_claims(
            package,
            rows.into_iter().map(storage::RowClaim::Borrowed),
            &mut budget,
        )
        .map_err(bounded_projection_error)
    }

    pub(super) fn with_source_union_claims<'r>(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = storage::RowClaim<'r, SelectedSourceUnionRow>>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        let mut rows = rows.into_iter().peekable();
        let Some(first) = rows.peek().map(|row| &row.structural_node) else {
            return self.empty_source_join(package, budget);
        };
        let mut selected = self
            .begin_source_join(package, budget, first)?;
        let first = storage::Leased::new(
            storage::copy_node(first, budget.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?,
        );
        (|| {
            let mut edited = selected
                .source_unions
                .edit_bounded(budget.bounds(), budget.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            let mut handles = storage::LeasedVec::with_capacity(budget.storage(), 0)
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            let mut settled_keys = storage::LeasedVec::with_capacity(budget.storage(), 0)
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            for declaration in selected.declarations.values() {
                poll_bounded_step(
                    budget,
                    &first,
                    &declaration.structural_node,
                    "union_prior_handle",
                    1,
                )?;
                let key = match &declaration.exact_identity {
                    SelectedExactIdentity::Record(key)
                    | SelectedExactIdentity::Union(key)
                    | SelectedExactIdentity::DeclaredUnit(UnitId::Declared(key)) => Some(key),
                    _ => None,
                };
                if let Some(key) = key.filter(|key| !handles.contains(*key)) {
                    handles
                        .insert_unique(key.clone())
                        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                }
            }
            for row in edited.values() {
                poll_bounded_step(
                    budget,
                    &first,
                    &row.structural_node,
                    "union_prior_handle",
                    1,
                )?;
                if !settled_keys.contains(&row.settled_key) {
                    settled_keys
                        .insert_unique(row.settled_key.clone())
                        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                }
                if !handles.contains(&row.type_handle) {
                    handles
                        .insert_unique(row.type_handle.clone())
                        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                }
            }
            for (id, key) in selected
                .source_records
                .iter()
                .map(|(id, row)| (id, &row.record_key))
                .chain(
                    selected
                        .source_tuples
                        .iter()
                        .map(|(id, row)| (id, &row.type_handle)),
                )
                .chain(
                    selected
                        .source_enums
                        .iter()
                        .map(|(id, row)| (id, &row.declaration.node_key)),
                )
            {
                poll_bounded_step(budget, &first, id, "union_prior_handle", 1)?;
                if !handles.contains(key) {
                    handles
                        .insert_unique(key.clone())
                        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                }
            }
            for row in rows {
                let id = &row.structural_node;
                poll_bounded_step(budget, id, id, "source_union_row", 1)?;
                poll_bounded_step(
                    budget,
                    id,
                    id,
                    "source_union_shape",
                    u128::try_from(
                        package
                            .lock()
                            .sources
                            .len()
                            .saturating_add(row.members.len()),
                    )
                    .unwrap_or(u128::MAX),
                )?;
                if package.node(id).is_none() {
                    return Err(selected_declaration_error(package, id, budget));
                }
                charge_source_union_text(package, &row, budget)?;
                if !source_union_row_matches(package, &row, budget)? {
                    return Err(witness_error(
                        id,
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        budget,
                    ));
                }
                selected.check_admitted_handle(&row.type_handle, id, budget)?;
                if edited.contains_key(id)
                    || handles.contains(&row.type_handle)
                    || settled_keys.contains(&row.settled_key)
                {
                    return Err(witness_error(
                        id,
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        budget,
                    ));
                }
                for member in &row.members {
                    for value_type in member.payload.iter() {
                        preflight_value_type_bounded_core(value_type, budget, id)?;
                    }
                }
                handles
                    .insert_unique(row.type_handle.clone())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                settled_keys
                    .insert_unique(row.settled_key.clone())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
                edited
                    .insert_claim_bounded(row, budget.bounds(), budget.storage())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            }
            selected.source_unions = edited
                .publish_bounded(budget.bounds(), budget.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            Ok(selected)
        })()
    }

    /// Validated source union rows, keyed by the full admitted structural node.
    pub fn source_union_rows(&self) -> impl Iterator<Item = &SelectedSourceUnionRow> {
        self.source_unions.values()
    }

    /// Join complete source-owned record rows to this package under the caller's visit limit.
    ///
    /// The join checks admitted structural facts. It does not authenticate
    /// caller-created opaque Exact keys or member value types as FSL output.
    fn with_source_record_rows_core(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedSourceRecordRow>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        self.with_source_record_claims(
            package,
            rows.into_iter().map(storage::RowClaim::Owned),
            budget,
        )
    }

    /// Join source-owned record rows under caller bounds.
    pub fn with_source_record_rows_bounded(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedSourceRecordRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let mut budget = bounded_projection_budget(bounds, storage);
        self.with_source_record_rows_core(package, rows, &mut budget)
            .map_err(bounded_projection_error)
    }

    /// Join borrowed source-owned record rows under caller bounds.
    pub(super) fn with_source_record_rows_ref_bounded<'r>(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = &'r SelectedSourceRecordRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let mut budget = bounded_projection_budget(bounds, storage);
        self.with_source_record_claims(
            package,
            rows.into_iter().map(storage::RowClaim::Borrowed),
            &mut budget,
        )
        .map_err(bounded_projection_error)
    }

    pub(super) fn with_source_record_claims<'r>(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = storage::RowClaim<'r, SelectedSourceRecordRow>>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        let mut rows = rows.into_iter().peekable();
        let Some(first) = rows.peek().map(|row| &row.structural_node) else {
            return self.empty_source_join(package, budget);
        };
        let mut selected = self
            .begin_source_join(package, budget, first)?;
        (|| {
            let mut edited = selected
                .source_records
                .edit_bounded(budget.bounds(), budget.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            for row in rows {
                let id = &row.structural_node;
                charge_work(id, id, "source_record_row", budget)?;
                for _ in &package.lock().sources {
                    charge_work(id, id, "selected_source", budget)?;
                }
                for segment in &row.qualified_declaration {
                    check_native_text(budget, segment)?;
                    charge_work(id, id, "record_declaration", budget)?;
                }
                for member in &row.members {
                    let member_node = member.type_node.as_ref().unwrap_or(id);
                    charge_work(id, member_node, "source_record_member", budget)?;
                    check_native_text(budget, &member.original_member_identity)?;
                    check_native_text(budget, &member.admitted_name)?;
                }
                if package.node(id).is_none() {
                    return Err(selected_declaration_error(package, id, budget));
                }
                if !source_record_row_matches(package, &row, budget)? {
                    return Err(witness_error(
                        id,
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        budget,
                    ));
                }
                let mut conflicting_handle = false;
                for declaration in selected.declarations.values() {
                    charge_work(
                        id,
                        &declaration.structural_node,
                        "record_handle_join",
                        budget,
                    )?;
                    conflicting_handle |= matches!(
                        &declaration.exact_identity,
                        SelectedExactIdentity::Record(key)
                            | SelectedExactIdentity::Union(key)
                            | SelectedExactIdentity::DeclaredUnit(UnitId::Declared(key))
                            if key == &row.record_key
                    );
                }
                for union in selected.source_unions.values() {
                    charge_work(id, &union.structural_node, "record_handle_join", budget)?;
                    conflicting_handle |= union.type_handle == row.record_key;
                }
                for record in edited.values() {
                    charge_work(id, &record.structural_node, "record_handle_join", budget)?;
                    conflicting_handle |= record.record_key == row.record_key;
                }
                for tuple in selected.source_tuples.values() {
                    charge_work(id, &tuple.structural_node, "record_handle_join", budget)?;
                    conflicting_handle |= tuple.type_handle == row.record_key;
                }
                for source_enum in selected.source_enums.values() {
                    charge_work(
                        id,
                        &source_enum.declaration.structural_node,
                        "record_handle_join",
                        budget,
                    )?;
                    conflicting_handle |= source_enum.declaration.node_key == row.record_key;
                }
                selected.check_admitted_handle(&row.record_key, id, budget)?;
                if edited.contains_key(id) || conflicting_handle {
                    return Err(witness_error(
                        id,
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        budget,
                    ));
                }
                for member in &row.members {
                    if let Some(value_type) = &member.value_type {
                        preflight_value_type_bounded_core(value_type, budget, id)?;
                    }
                }
                edited
                    .insert_claim_bounded(row, budget.bounds(), budget.storage())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            }
            selected.source_records = edited
                .publish_bounded(budget.bounds(), budget.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            Ok(selected)
        })()
    }

    /// Validated source record rows, keyed by the final admitted node.
    pub fn source_record_rows(&self) -> impl Iterator<Item = &SelectedSourceRecordRow> {
        self.source_records.values()
    }

    /// Join complete source tuple rows under the caller's visit limit.
    ///
    /// This checks structural correspondence; opaque Exact values remain FSL
    /// producer claims and are not authenticated by this join.
    fn with_source_tuple_rows_core(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedSourceTupleRow>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        self.with_source_tuple_claims(
            package,
            rows.into_iter().map(storage::RowClaim::Owned),
            budget,
        )
    }

    /// Join source-owned tuple rows under caller bounds.
    pub fn with_source_tuple_rows_bounded(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedSourceTupleRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let mut budget = bounded_projection_budget(bounds, storage);
        self.with_source_tuple_rows_core(package, rows, &mut budget)
            .map_err(bounded_projection_error)
    }

    /// Join borrowed source-owned tuple rows under caller bounds.
    pub(super) fn with_source_tuple_rows_ref_bounded<'r>(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = &'r SelectedSourceTupleRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let mut budget = bounded_projection_budget(bounds, storage);
        self.with_source_tuple_claims(
            package,
            rows.into_iter().map(storage::RowClaim::Borrowed),
            &mut budget,
        )
        .map_err(bounded_projection_error)
    }

    pub(super) fn with_source_tuple_claims<'r>(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = storage::RowClaim<'r, SelectedSourceTupleRow>>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        let mut rows = rows.into_iter().peekable();
        let Some(first) = rows.peek().map(|row| &row.structural_node) else {
            return self.empty_source_join(package, budget);
        };
        let mut selected = self.begin_source_join(package, budget, first)?;
        (|| {
            let mut edited = selected
                .source_tuples
                .edit_bounded(budget.bounds(), budget.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            for row in rows {
                let id = &row.structural_node;
                charge_work(id, id, "source_tuple_row", budget)?;
                for _ in &package.lock().sources {
                    charge_work(id, id, "selected_source", budget)?;
                }
                for segment in &row.qualified_declaration {
                    check_native_text(budget, segment)?;
                    charge_work(id, id, "tuple_declaration", budget)?;
                }
                for position in &row.positions {
                    charge_work(
                        id,
                        position.type_node.as_ref().unwrap_or(id),
                        "tuple_position",
                        budget,
                    )?;
                }
                if package.node(id).is_none() {
                    return Err(selected_declaration_error(package, id, budget));
                }
                if !source_tuple_row_matches(package, &row) {
                    return Err(witness_error(
                        id,
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        budget,
                    ));
                }
                let mut conflicting_handle = false;
                for declaration in selected.declarations.values() {
                    charge_work(
                        id,
                        &declaration.structural_node,
                        "tuple_handle_join",
                        budget,
                    )?;
                    conflicting_handle |= matches!(&declaration.exact_identity,
                    SelectedExactIdentity::Record(key)
                    | SelectedExactIdentity::Union(key)
                    | SelectedExactIdentity::DeclaredUnit(UnitId::Declared(key))
                    if key == &row.type_handle);
                }
                for union in selected.source_unions.values() {
                    charge_work(id, &union.structural_node, "tuple_handle_join", budget)?;
                    conflicting_handle |= union.type_handle == row.type_handle;
                }
                for record in selected.source_records.values() {
                    charge_work(id, &record.structural_node, "tuple_handle_join", budget)?;
                    conflicting_handle |= record.record_key == row.type_handle;
                }
                for tuple in edited.values() {
                    charge_work(id, &tuple.structural_node, "tuple_handle_join", budget)?;
                    conflicting_handle |= tuple.type_handle == row.type_handle;
                }
                for source_enum in selected.source_enums.values() {
                    charge_work(
                        id,
                        &source_enum.declaration.structural_node,
                        "tuple_handle_join",
                        budget,
                    )?;
                    conflicting_handle |= source_enum.declaration.node_key == row.type_handle;
                }
                selected.check_admitted_handle(&row.type_handle, id, budget)?;
                if edited.contains_key(id) || conflicting_handle {
                    return Err(witness_error(
                        id,
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        budget,
                    ));
                }
                for position in &row.positions {
                    if let Some(value_type) = &position.value_type {
                        preflight_value_type_bounded_core(value_type, budget, id)?;
                    }
                }
                edited
                    .insert_claim_bounded(row, budget.bounds(), budget.storage())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            }
            selected.source_tuples = edited
                .publish_bounded(budget.bounds(), budget.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            Ok(selected)
        })()
    }

    /// Structurally joined source tuple rows, keyed by final admitted node.
    pub fn source_tuple_rows(&self) -> impl Iterator<Item = &SelectedSourceTupleRow> {
        self.source_tuples.values()
    }

    /// Join complete source enum declarations and canonical case rows.
    ///
    /// This bounded check does not authenticate opaque FSL-stage identities.
    fn with_source_enum_rows_core(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedSourceEnumRow>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        self.with_source_enum_claims(
            package,
            rows.into_iter().map(storage::RowClaim::Owned),
            budget,
        )
    }

    /// Join source-owned enum declarations and their ordered cases under caller bounds.
    pub fn with_source_enum_rows_bounded(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedSourceEnumRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let mut budget = bounded_projection_budget(bounds, storage);
        self.with_source_enum_rows_core(package, rows, &mut budget)
            .map_err(bounded_projection_error)
    }

    /// Join borrowed source-owned enum rows under caller bounds.
    pub(super) fn with_source_enum_rows_ref_bounded<'r>(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = &'r SelectedSourceEnumRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let mut budget = bounded_projection_budget(bounds, storage);
        self.with_source_enum_claims(
            package,
            rows.into_iter().map(storage::RowClaim::Borrowed),
            &mut budget,
        )
        .map_err(bounded_projection_error)
    }

    pub(super) fn with_source_enum_claims<'r>(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = storage::RowClaim<'r, SelectedSourceEnumRow>>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        let mut rows = rows.into_iter().peekable();
        let Some(first) = rows.peek().map(|row| &row.declaration.structural_node) else {
            return self.empty_source_join(package, budget);
        };
        let mut selected = self.begin_source_join(package, budget, first)?;
        (|| {
            let mut edited = selected
                .source_enums
                .edit_bounded(budget.bounds(), budget.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            for row in rows {
                let id = &row.declaration.structural_node;
                validate_source_enum_row(package, &row, id, budget)?;
                selected.check_admitted_handle(&row.declaration.node_key, id, budget)?;
                let mut conflicting = edited.contains_key(id);
                for declaration in selected.declarations.values() {
                    charge_work(id, &declaration.structural_node, "enum_handle_join", budget)?;
                    conflicting |= matches!(&declaration.exact_identity,
                    SelectedExactIdentity::Record(key)
                    | SelectedExactIdentity::Union(key)
                    | SelectedExactIdentity::DeclaredUnit(UnitId::Declared(key))
                    if key == &row.declaration.node_key);
                }
                for union in selected.source_unions.values() {
                    charge_work(id, &union.structural_node, "enum_handle_join", budget)?;
                    conflicting |= union.type_handle == row.declaration.node_key;
                }
                for record in selected.source_records.values() {
                    charge_work(id, &record.structural_node, "enum_handle_join", budget)?;
                    conflicting |= record.record_key == row.declaration.node_key;
                }
                for tuple in selected.source_tuples.values() {
                    charge_work(id, &tuple.structural_node, "enum_handle_join", budget)?;
                    conflicting |= tuple.type_handle == row.declaration.node_key;
                }
                for existing in edited.values() {
                    charge_work(
                        id,
                        &existing.declaration.structural_node,
                        "enum_handle_join",
                        budget,
                    )?;
                    conflicting |= existing.declaration.node_key == row.declaration.node_key;
                    for prior in &existing.members {
                        charge_work(
                            id,
                            &prior.structural_node,
                            "enum_member_handle_join",
                            budget,
                        )?;
                        conflicting |= prior.member_key == row.declaration.node_key;
                    }
                    for member in &row.members {
                        charge_work(
                            id,
                            &member.structural_node,
                            "enum_member_handle_join",
                            budget,
                        )?;
                        conflicting |= existing.declaration.node_key == member.member_key;
                        for prior in &existing.members {
                            charge_work(
                                id,
                                &prior.structural_node,
                                "enum_member_handle_join",
                                budget,
                            )?;
                            conflicting |= prior.member_key == member.member_key;
                        }
                    }
                }
                if conflicting {
                    return Err(witness_error(
                        id,
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        budget,
                    ));
                }
                for variant in row.declaration.shape.variants() {
                    check_native_text(budget, variant.case())?;
                    poll_bounded_step(budget, id, id, "native_enum_shape_footprint", 2)?;
                }
                edited
                    .insert_claim_bounded(row, budget.bounds(), budget.storage())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            }
            selected.source_enums = edited
                .publish_bounded(budget.bounds(), budget.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            Ok(selected)
        })()
    }

    /// Structurally joined source enum rows, keyed by admitted declaration.
    pub fn source_enum_rows(&self) -> impl Iterator<Item = &SelectedSourceEnumRow> {
        self.source_enums.values()
    }

    /// Join anonymous collection rows to their final emitted type nodes.
    ///
    /// The join checks admitted shape, kind, element edge and cardinality. It
    /// cannot authenticate the FSL provenance of a caller-created Exact value.
    fn with_source_collection_rows_core(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedSourceCollectionRow>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        self.with_indexed_source_collection_rows(package, rows.into_iter().enumerate(), budget)
    }

    /// Join source-owned collection rows under caller bounds.
    pub fn with_source_collection_rows_bounded(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = SelectedSourceCollectionRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let mut budget = bounded_projection_budget(bounds, storage);
        self.with_source_collection_rows_core(package, rows, &mut budget)
            .map_err(bounded_projection_error)
    }

    /// Join borrowed source-owned collection rows under caller bounds.
    pub(super) fn with_source_collection_rows_ref_bounded<'r>(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = &'r SelectedSourceCollectionRow>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let mut budget = bounded_projection_budget(bounds, storage);
        self.with_indexed_source_collection_claims(
            package,
            rows.into_iter()
                .enumerate()
                .map(|(index, row)| (index, storage::RowClaim::Borrowed(row))),
            &mut budget,
            CollectionKeyErrorPolicy::ExactIdentity,
        )
        .map_err(|(error, _)| bounded_projection_error(error))
    }

    /// Join borrowed source collection rows while preserving their original
    /// producer indices for diagnostics.
    pub(super) fn with_indexed_source_collection_rows_ref_bounded<'r>(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = (usize, &'r SelectedSourceCollectionRow)>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, ExactTypeProjectionBoundedError> {
        let mut budget = bounded_projection_budget(bounds, storage);
        self.with_indexed_source_collection_claims(
            package,
            rows.into_iter()
                .map(|(index, row)| (index, storage::RowClaim::Borrowed(row))),
            &mut budget,
            CollectionKeyErrorPolicy::ExactIdentity,
        )
        .map_err(|(error, _)| bounded_projection_error(error))
    }

    /// Join retained rows without replacing their original producer indices.
    pub(super) fn with_indexed_source_collection_rows(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = (usize, SelectedSourceCollectionRow)>,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<Self, ExactTypeProjectionError> {
        self.with_indexed_source_collection_claims(
            package,
            rows.into_iter()
                .map(|(index, row)| (index, storage::RowClaim::Owned(row))),
            budget,
            CollectionKeyErrorPolicy::ExactIdentity,
        )
        .map_err(|(error, _)| error)
    }

    pub(super) fn with_indexed_source_collection_claims<'r>(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = (usize, storage::RowClaim<'r, SelectedSourceCollectionRow>)>,
        budget: &mut ProjectionBudget<'_>,
        key_policy: CollectionKeyErrorPolicy,
    ) -> Result<Self, (ExactTypeProjectionError, bool)> {
        let mut rows = rows.into_iter().peekable();
        let Some((_, first)) = rows
            .peek()
            .map(|(index, row)| (*index, &row.structural_node))
        else {
            return self
                .empty_source_join(package, budget)
                .map_err(|error| (error, false));
        };
        let mut selected = self
            .begin_source_join(package, budget, first)
            .map_err(|error| (error, false))?;
        let mut collection_key_mismatch = false;
        (|| {
            let mut edited = selected
                .source_collections
                .edit_bounded(budget.bounds(), budget.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            for (_, row) in rows {
                let id = &row.structural_node;
                validate_source_collection_row(
                    package,
                    &row,
                    id,
                    budget,
                    key_policy,
                    &mut collection_key_mismatch,
                )?;
                if edited.contains_key(id) {
                    return Err(source_collection_error(
                        id,
                        id,
                        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
                        budget,
                    ));
                }
                preflight_value_type_bounded_core(&row.value_type, budget, id)?;
                edited
                    .insert_claim_bounded(row, budget.bounds(), budget.storage())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            }
            selected.source_collections = edited
                .publish_bounded(budget.bounds(), budget.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            Ok(selected)
        })()
        .map_err(|error| (error, collection_key_mismatch))
    }

    /// Monitor closure joins preserve a typed key refusal for the caller.
    pub(super) fn with_monitor_source_collection_rows_ref_bounded<'r>(
        &self,
        package: &CheckedPackageV2,
        rows: impl IntoIterator<Item = (usize, &'r SelectedSourceCollectionRow)>,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<Self, (ExactTypeProjectionBoundedError, bool)> {
        let mut budget = bounded_projection_budget(bounds, storage);
        self.with_indexed_source_collection_claims(
            package,
            rows.into_iter()
                .map(|(index, row)| (index, storage::RowClaim::Borrowed(row))),
            &mut budget,
            CollectionKeyErrorPolicy::TypedCollectionKey,
        )
        .map_err(|(error, key_mismatch)| (bounded_projection_error(error), key_mismatch))
    }

    /// Structurally joined collection rows, keyed by final emitted type node.
    pub fn source_collection_rows(&self) -> impl Iterator<Item = &SelectedSourceCollectionRow> {
        self.source_collections.values()
    }

    pub(super) fn declaration_identity(
        &self,
        package: &CheckedPackageV2,
        key: &CheckedNodeId,
    ) -> Result<&SelectedExactIdentity, ExactTypeProjectionErrorCode> {
        let (document, original, form) = admitted_selected_declaration(package, key)
            .ok_or(ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration)?;
        let row = self
            .declarations
            .get(key)
            .ok_or(ExactTypeProjectionErrorCode::UnavailableIdentityWitness)?;
        if document != row.selected_document.as_ref()
            || original != row.original_identity.as_ref()
            || !row.form.matches_admitted(form)
            || !row.form.matches(&row.exact_identity)
        {
            return Err(ExactTypeProjectionErrorCode::MismatchedIdentityWitness);
        }
        Ok(&row.exact_identity)
    }
}

/// One effective field of an admitted selected record.
#[derive(Debug, Eq, PartialEq)]
pub struct SelectedRecordFieldView {
    ir_identity: storage::Leased<Box<str>>,
    name: storage::Leased<Box<str>>,
    member_id: MemberId,
    value_type: ValueType,
    presence: Presence,
}

impl SelectedRecordFieldView {
    /// The selected original IR field identity.
    pub fn ir_identity(&self) -> &str {
        &self.ir_identity
    }

    /// The selected field's display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The witnessed Exact member identity.
    pub fn member_id(&self) -> &MemberId {
        &self.member_id
    }

    /// The complete Exact field type.
    pub fn value_type(&self) -> &ValueType {
        &self.value_type
    }

    /// Whether this field is required or optional.
    pub fn presence(&self) -> Presence {
        self.presence
    }
}

/// A complete admitted selected record in effective declaration order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedRecordView {
    record_key: NodeKey,
    fields: StorageBox<storage::LeasedVec<SelectedRecordFieldView>>,
}

impl SelectedRecordView {
    /// The witnessed Exact record declaration identity.
    pub fn record_key(&self) -> &NodeKey {
        &self.record_key
    }

    /// Every effective field, including inherited and unread fields.
    pub fn fields(&self) -> &[SelectedRecordFieldView] {
        &self.fields
    }

    /// Complete Exact field declarations for supplied-record checking.
    pub fn field_declarations(
        &self,
        bounds: &filament_exact::Bounds,
        storage: &filament_exact::StorageBudget,
    ) -> Result<storage::LeasedVec<FieldDeclaration>, filament_exact::Stop> {
        let mut declarations = storage::LeasedVec::with_capacity(storage, self.fields.len())?;
        for field in self.fields.iter() {
            bounds.poll()?;
            let (name, _copy_storage) = storage::copy_text(field.name(), storage)?;
            declarations.push(FieldDeclaration::construct(
                field.member_id.clone(),
                name.into(),
                field.value_type.checked_copy(bounds, storage)?,
                field.presence,
                bounds,
                storage,
            )?)?;
        }
        Ok(declarations)
    }
}

/// One complete Exact value type read from an admitted package.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExactTypeProjection {
    data: StorageBox<ExactProjectionData>,
}

#[derive(Debug, Eq, PartialEq)]
struct ExactProjectionData {
    node: storage::Leased<CheckedNodeId>,
    type_node: storage::Leased<CheckedNodeId>,
    value_type: ValueType,
    record_view: Option<SelectedRecordView>,
    source_record_view: Option<StorageBox<storage::Leased<SelectedSourceRecordRow>>>,
    source_tuple_view: Option<StorageBox<storage::Leased<SelectedSourceTupleRow>>>,
    source_enum_view: Option<StorageBox<storage::Leased<SelectedSourceEnumRow>>>,
}

impl ExactTypeProjection {
    /// The requested structural node.
    pub fn node(&self) -> &CheckedNodeId {
        &self.data.node
    }

    /// The semantic type node resolved from the admitted graph.
    pub fn type_node(&self) -> &CheckedNodeId {
        &self.data.type_node
    }

    /// The complete Exact type.
    pub fn value_type(&self) -> &ValueType {
        &self.data.value_type
    }

    /// The complete selected record view, when this projection is a record.
    pub fn record_view(&self) -> Option<&SelectedRecordView> {
        self.data.record_view.as_ref()
    }

    /// Complete structurally joined source record row, when this type is a source record.
    ///
    /// Its opaque key and member types remain FSL producer claims.
    pub fn source_record_view(&self) -> Option<&SelectedSourceRecordRow> {
        self.data.source_record_view.as_ref().map(|row| &***row)
    }

    /// Complete structurally joined source tuple row, when this type is a source tuple.
    pub fn source_tuple_view(&self) -> Option<&SelectedSourceTupleRow> {
        self.data.source_tuple_view.as_ref().map(|row| &***row)
    }

    /// Complete structurally joined source enum row, including canonical cases.
    pub fn source_enum_view(&self) -> Option<&SelectedSourceEnumRow> {
        self.data.source_enum_view.as_ref().map(|row| &***row)
    }
}

/// Stable reason a checked type cannot be projected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExactTypeProjectionErrorCode {
    /// The request does not resolve in this admitted package.
    UnknownNode,
    /// The node belongs to a different package.
    ForeignNode,
    /// A selected declaration has no authoritative identity row.
    UnavailableIdentityWitness,
    /// The complete package-local identity domain is not covered.
    IncompleteIdentityWitness,
    /// A selected declaration row disagrees with admission-retained facts.
    MismatchedIdentityWitness,
    /// Competing rows claim one selected declaration or structural node.
    ConflictingIdentityWitness,
    /// The selected declaration is not resolved in the admitted package.
    UnresolvedSelectedDeclaration,
    /// The requested type has no faithful Exact representation yet.
    UnsupportedExactType,
    /// Bounded execution stopped before a complete projection.
    Stopped,
}

impl ExactTypeProjectionErrorCode {
    /// Stable machine-readable spelling of the refusal.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnknownNode => "unknown_node",
            Self::ForeignNode => "foreign_node",
            Self::UnavailableIdentityWitness => "unavailable_identity_witness",
            Self::IncompleteIdentityWitness => "incomplete_identity_witness",
            Self::MismatchedIdentityWitness => "mismatched_identity_witness",
            Self::ConflictingIdentityWitness => "conflicting_identity_witness",
            Self::UnresolvedSelectedDeclaration => "unresolved_selected_declaration",
            Self::UnsupportedExactType => "unsupported_exact_type",
            Self::Stopped => "stopped",
        }
    }

    /// Every refusal code exposed by this projection.
    pub const fn all() -> &'static [Self] {
        &[
            Self::UnknownNode,
            Self::ForeignNode,
            Self::UnavailableIdentityWitness,
            Self::IncompleteIdentityWitness,
            Self::MismatchedIdentityWitness,
            Self::ConflictingIdentityWitness,
            Self::UnresolvedSelectedDeclaration,
            Self::UnsupportedExactType,
            Self::Stopped,
        ]
    }

    /// Decodes an exact stable refusal spelling.
    pub fn from_code(code: &str) -> Option<Self> {
        Self::all()
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == code)
    }
}

/// A typed refusal or incomplete read; no partial value type is returned.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("Exact type projection refused: {code:?} at {form:?}")]
pub struct ExactTypeProjectionError {
    /// Stable refusal category.
    pub code: ExactTypeProjectionErrorCode,
    /// The structural node the caller requested, absent when the refusal has no admitted locus.
    pub requested: Option<storage::DiagnosticNode>,
    /// First type node whose projection failed, if it resolved.
    pub at: Option<storage::DiagnosticNode>,
    /// Admitted form at the failure locus, or `unknown_node`; absent when the refusal has no admitted locus.
    pub form: Option<storage::DiagnosticText>,
    /// Original kernel stop, when bounded execution interrupted the projection.
    pub stop: Option<filament_exact::Stop>,
}

impl ExactTypeProjectionError {
    pub(super) fn stopped(_budget: &ProjectionBudget<'_>, stop: filament_exact::Stop) -> Self {
        Self {
            code: ExactTypeProjectionErrorCode::Stopped,
            requested: None,
            at: None,
            form: None,
            stop: Some(stop),
        }
    }
}

/// A bounded projection either completes, refuses the selected identity, or stops.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum ExactTypeProjectionBoundedError {
    /// The admitted package or selected identity does not support the request.
    #[error(transparent)]
    Refused(ExactTypeProjectionError),
    /// Kernel value, cancellation, or storage bounds stopped the operation.
    #[error("Exact type projection stopped: {0:?}")]
    Stopped(filament_exact::Stop),
}

fn bounded_projection_error(
    mut error: ExactTypeProjectionError,
) -> ExactTypeProjectionBoundedError {
    match error.stop.take() {
        Some(stop) => ExactTypeProjectionBoundedError::Stopped(stop),
        None => ExactTypeProjectionBoundedError::Refused(error),
    }
}

fn bounded_projection_budget<'a>(
    bounds: &'a Bounds,
    storage: &'a StorageBudget,
) -> ProjectionBudget<'a> {
    ProjectionBudget::new(bounds, storage)
}

/// Direct execution context for the bounded exact projection core.
///
/// This context carries only kernel value and live storage bounds. Bounded
/// projection does not synthesize the retired native visit allowance.
pub(super) struct ProjectionBudget<'a> {
    pub(super) bounds: &'a Bounds,
    pub(super) storage: &'a StorageBudget,
}

impl<'a> ProjectionBudget<'a> {
    pub(super) fn new(bounds: &'a Bounds, storage: &'a StorageBudget) -> Self {
        Self { bounds, storage }
    }

    pub(super) fn bounds(&self) -> &Bounds {
        &self.bounds
    }

    pub(super) fn storage(&self) -> &StorageBudget {
        &self.storage
    }

    pub(super) fn stopped(stop: filament_exact::Stop) -> ExactTypeProjectionError {
        ExactTypeProjectionError {
            code: ExactTypeProjectionErrorCode::Stopped,
            requested: None,
            at: None,
            form: None,
            stop: Some(stop),
        }
    }

    pub(super) fn check_text(&self, text: &str) -> Result<(), ExactTypeProjectionError> {
        storage::check_text_bytes(self.bounds, text.len()).map_err(Self::stopped)
    }

    pub(super) fn diagnostic(
        &self,
        code: ExactTypeProjectionErrorCode,
        requested: &CheckedNodeId,
        at: Option<&CheckedNodeId>,
        form: &str,
    ) -> ExactTypeProjectionError {
        let admitted = (|| {
            let requested = storage::DiagnosticNode::copy(requested, &self.bounds, &self.storage)?;
            let at = match at {
                Some(at) if at == &*requested => Some(requested.clone()),
                Some(at) => Some(storage::DiagnosticNode::copy(
                    at,
                    &self.bounds,
                    &self.storage,
                )?),
                None => None,
            };
            let form = storage::DiagnosticText::copy(form, &self.bounds, &self.storage)?;
            Ok::<_, filament_exact::Stop>((requested, at, form))
        })();
        match admitted {
            Ok((requested, at, form)) => ExactTypeProjectionError {
                code,
                requested: Some(requested),
                at,
                form: Some(form),
                stop: None,
            },
            Err(stop) => Self::stopped(stop),
        }
    }

    pub(super) fn diagnostic_pair(
        &self,
        code: ExactTypeProjectionErrorCode,
        requested: &CheckedNodeId,
        at: Option<&CheckedNodeId>,
        tag: &str,
        semantic: &str,
    ) -> ExactTypeProjectionError {
        let admitted = (|| {
            let requested = storage::DiagnosticNode::copy(requested, &self.bounds, &self.storage)?;
            let at = match at {
                Some(at) if at == &*requested => Some(requested.clone()),
                Some(at) => Some(storage::DiagnosticNode::copy(
                    at,
                    &self.bounds,
                    &self.storage,
                )?),
                None => None,
            };
            let form = storage::DiagnosticText::pair(tag, semantic, &self.bounds, &self.storage)?;
            Ok::<_, filament_exact::Stop>((requested, at, form))
        })();
        match admitted {
            Ok((requested, at, form)) => ExactTypeProjectionError {
                code,
                requested: Some(requested),
                at,
                form: Some(form),
                stop: None,
            },
            Err(stop) => Self::stopped(stop),
        }
    }
}

pub(super) fn project_record_field_type_bounded_core(
    package: &CheckedPackageV2,
    identities: &SelectedExactIdentities,
    member_type: &MemberType,
    requested: &CheckedNodeId,
    budget: &mut ProjectionBudget<'_>,
) -> Result<ValueType, ExactTypeProjectionError> {
    let refusal = |code, target| budget.diagnostic(code, requested, target, "record_field_type");
    let value = match member_type {
        MemberType::Boolean => ValueType::Boolean,
        MemberType::Integer => ValueType::Integer,
        MemberType::String => ValueType::String,
        MemberType::Uuid => ValueType::Uuid,
        MemberType::Timestamp => ValueType::Timestamp,
        MemberType::IntRange(bounds) => {
            let interval = IntegerInterval::construct(
                bounds.lower.into(),
                bounds.upper.into(),
                &budget.bounds,
            )
            .map_err(ProjectionBudget::stopped)?;
            return Ok(ValueType::Int(interval));
        }
        MemberType::Reference(target) => {
            if package.node_kind(target) != Some(CheckedNodeKind::Model(ModelForm::ObjectType)) {
                return Err(refusal(
                    ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                    Some(target),
                ));
            }
            let identity = identities
                .declaration_identity(package, target)
                .map_err(|code| refusal(code, Some(target)))?;
            let SelectedExactIdentity::Object(effective) = identity else {
                return Err(refusal(
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    Some(target),
                ));
            };
            for original in effective.owner_chain() {
                budget.check_text(original.package())?;
                budget.check_text(original.node())?;
            }
            return Ok(ValueType::Reference(effective.clone()));
        }
        MemberType::Record(target) => {
            if package.node_kind(target) != Some(CheckedNodeKind::Model(ModelForm::RecordValueType))
            {
                return Err(refusal(
                    ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                    Some(target),
                ));
            }
            let identity = identities
                .declaration_identity(package, target)
                .map_err(|code| refusal(code, Some(target)))?;
            let SelectedExactIdentity::Record(key) = identity else {
                return Err(refusal(
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    Some(target),
                ));
            };
            return Ok(ValueType::Composite(key.clone()));
        }
        MemberType::Quantity(target) => {
            if package.node_kind(target) != Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit))
            {
                return Err(refusal(
                    ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                    Some(target),
                ));
            }
            let unit = if let Some(row) = identities.admitted_source_units.get(target) {
                &row.unit_id
            } else {
                let identity = identities
                    .declaration_identity(package, target)
                    .map_err(|code| refusal(code, Some(target)))?;
                let SelectedExactIdentity::DeclaredUnit(unit @ UnitId::Declared(_)) = identity
                else {
                    return Err(refusal(
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        Some(target),
                    ));
                };
                unit
            };
            if let UnitId::Compound(terms) = unit {
                for _ in terms.iter() {
                    budget.bounds.poll().map_err(ProjectionBudget::stopped)?;
                }
            }
            return Ok(ValueType::Quantity(unit.clone()));
        }
        MemberType::Tuple(target) => {
            let row = identities.admitted_tuples.get(target).ok_or_else(|| {
                refusal(
                    ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                    Some(target),
                )
            })?;
            return Ok(ValueType::Composite(row.node_key.clone()));
        }
        MemberType::Variant(target) => {
            if package.node_kind(target) != Some(CheckedNodeKind::Model(ModelForm::VariantType)) {
                return Err(refusal(
                    ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                    Some(target),
                ));
            }
            if package.models.variant_family(target) == Some("union") {
                let row = identities.model_unions.get(target).ok_or_else(|| {
                    refusal(
                        ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                        Some(target),
                    )
                })?;
                return Ok(ValueType::Composite(row.type_handle.clone()));
            }
            let shape = identities.model_enum_shapes.get(target).ok_or_else(|| {
                refusal(
                    ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                    Some(target),
                )
            })?;
            for variant in shape.shape.variants() {
                budget.check_text(variant.case())?;
            }
            return Ok(ValueType::Enum(shape.shape.clone()));
        }
        MemberType::ClockReference => ValueType::ClockReference,
        MemberType::Float32 => ValueType::Float(FloatType::exact(IeeeWidth::Binary32)),
        MemberType::Float64 => ValueType::Float(FloatType::exact(IeeeWidth::Binary64)),
        MemberType::Bytes => ValueType::Bytes,
        MemberType::JsonObject => ValueType::JsonObject,
        MemberType::DecimalRange(bounds) => {
            let decimal = bounds
                .exact_type(&budget.bounds)
                .map_err(ProjectionBudget::stopped)?
                .ok_or_else(|| {
                    refusal(
                        ExactTypeProjectionErrorCode::UnsupportedExactType,
                        Some(requested),
                    )
                })?;
            return Ok(ValueType::Decimal(decimal));
        }
        MemberType::RationalRange(bounds) => {
            let numerator = IntegerInterval::construct(
                Integer::from(bounds.numerator_min),
                Integer::from(bounds.numerator_max),
                &budget.bounds,
            )
            .map_err(ProjectionBudget::stopped)?;
            let denominator = IntegerInterval::construct(
                Integer::from(bounds.denominator_min),
                Integer::from(bounds.denominator_max),
                &budget.bounds,
            )
            .map_err(ProjectionBudget::stopped)?;
            return RationalDomain::construct(numerator, denominator, &budget.bounds)
                .map(ValueType::Rational)
                .map_err(ProjectionBudget::stopped);
        }
        MemberType::TextBounds(bounds) => {
            let text =
                exact_text_type(bounds.lower, bounds.upper, &bounds.profile).ok_or_else(|| {
                    refusal(
                        ExactTypeProjectionErrorCode::UnsupportedExactType,
                        Some(requested),
                    )
                })?;
            return Ok(ValueType::Text(text));
        }
        MemberType::CarriedRational(bounds, unit_node) => {
            let identity = identities
                .declaration_identity(package, unit_node)
                .map_err(|code| refusal(code, Some(unit_node)))?;
            let SelectedExactIdentity::DeclaredUnit(UnitId::Declared(unit)) = identity else {
                return Err(refusal(
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    Some(unit_node),
                ));
            };
            let numerator = IntegerInterval::construct(
                Integer::from(bounds.numerator_min),
                Integer::from(bounds.numerator_max),
                &budget.bounds,
            )
            .map_err(ProjectionBudget::stopped)?;
            let denominator = IntegerInterval::construct(
                Integer::from(bounds.denominator_min),
                Integer::from(bounds.denominator_max),
                &budget.bounds,
            )
            .map_err(ProjectionBudget::stopped)?;
            let domain = RationalDomain::construct(numerator, denominator, &budget.bounds)
                .map_err(ProjectionBudget::stopped)?;
            return ValueType::carried_quantity(
                CarriedQuantityType::new(
                    UnitId::Declared(unit.clone()),
                    QuantityCarrier::Rational(domain),
                ),
                &budget.bounds,
                &budget.storage,
            )
            .map_err(ProjectionBudget::stopped);
        }
        MemberType::Clock | MemberType::Option(_) | MemberType::Collection { .. } => {
            return Err(refusal(
                ExactTypeProjectionErrorCode::UnsupportedExactType,
                Some(requested),
            ));
        }
    };
    Ok(value)
}

enum ExactDiagnosticForm<'a> {
    Literal(&'a str),
    Node(&'a str, &'a str),
}

impl ExactDiagnosticForm<'_> {
    fn copy(
        self,
        budget: &ProjectionBudget<'_>,
    ) -> Result<storage::DiagnosticText, filament_exact::Stop> {
        match self {
            Self::Literal(value) => {
                storage::DiagnosticText::copy(value, budget.bounds(), budget.storage())
            }
            Self::Node(tag, form) => {
                storage::DiagnosticText::pair(tag, form, budget.bounds(), budget.storage())
            }
        }
    }
}

fn exact_diagnostic(
    budget: &mut ProjectionBudget<'_>,
    code: ExactTypeProjectionErrorCode,
    requested: &CheckedNodeId,
    at: Option<&CheckedNodeId>,
    form: ExactDiagnosticForm<'_>,
) -> ExactTypeProjectionError {
    let admitted = (|| {
        let requested =
            storage::DiagnosticNode::copy(requested, budget.bounds(), budget.storage())?;
        let at = match at {
            Some(at) if at == &*requested => Some(requested.clone()),
            Some(at) => Some(storage::DiagnosticNode::copy(
                at,
                budget.bounds(),
                budget.storage(),
            )?),
            None => None,
        };
        let form = form.copy(budget)?;
        Ok::<_, filament_exact::Stop>((requested, at, form))
    })();
    match admitted {
        Ok((requested, at, form)) => ExactTypeProjectionError {
            code,
            requested: Some(requested),
            at,
            form: Some(form),
            stop: None,
        },
        // A diagnostic that cannot be built returns the stop that prevented it.
        Err(stop) => ExactTypeProjectionError::stopped(budget, stop),
    }
}

fn witness_error(
    node: &CheckedNodeId,
    code: ExactTypeProjectionErrorCode,
    budget: &mut ProjectionBudget<'_>,
) -> ExactTypeProjectionError {
    exact_diagnostic(
        budget,
        code,
        node,
        Some(node),
        ExactDiagnosticForm::Literal("selected_identity"),
    )
}

fn witness_error_with_budget(
    node: &CheckedNodeId,
    code: ExactTypeProjectionErrorCode,
    budget: &mut ProjectionBudget<'_>,
) -> ExactTypeProjectionError {
    witness_error(node, code, budget)
}

fn selected_declaration_error(
    package: &CheckedPackageV2,
    node: &CheckedNodeId,
    budget: &mut ProjectionBudget<'_>,
) -> ExactTypeProjectionError {
    let code = if package.node(node).is_some() {
        ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration
    } else if node.package.as_ref() == package.wire.name.as_ref() {
        ExactTypeProjectionErrorCode::UnknownNode
    } else {
        ExactTypeProjectionErrorCode::ForeignNode
    };
    witness_error(node, code, budget)
}

fn selected_declaration_error_budgeted(
    package: &CheckedPackageV2,
    node: &CheckedNodeId,
    requested: &CheckedNodeId,
    work: &mut ProjectionBudget<'_>,
) -> ExactTypeProjectionError {
    let code = if node.package.as_ref() == package.wire.name.as_ref() {
        ExactTypeProjectionErrorCode::UnknownNode
    } else {
        ExactTypeProjectionErrorCode::ForeignNode
    };
    exact_diagnostic(
        work,
        code,
        requested,
        Some(node),
        ExactDiagnosticForm::Literal("selected_identity"),
    )
}

pub(super) fn poll_bounded_step(
    budget: &mut ProjectionBudget<'_>,
    requested: &CheckedNodeId,
    at: &CheckedNodeId,
    form: &'static str,
    visits: u128,
) -> Result<(), ExactTypeProjectionError> {
    let _ = (requested, at, form, visits);
    budget
        .bounds()
        .poll()
        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))
}

/// Poll the kernel before a bounded projection inspection. This has no
/// visit-count contract; the supplied locus values only identify diagnostics.
pub(super) fn poll_projection_step(
    budget: &mut ProjectionBudget<'_>,
    requested: &CheckedNodeId,
    at: &CheckedNodeId,
    form: &'static str,
    _units: u128,
) -> Result<(), ExactTypeProjectionError> {
    poll_bounded_step(budget, requested, at, form, 1)
}

fn charge_native_text_pair(
    budget: &mut ProjectionBudget<'_>,
    _at: &CheckedNodeId,
    form: &'static str,
    left: &str,
    right: &str,
) -> Result<(), ExactTypeProjectionError> {
    budget
        .bounds()
        .poll()
        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
    for text in [left, right] {
        check_native_text(budget, text)?;
    }
    Ok(())
}

fn check_native_text(
    budget: &ProjectionBudget<'_>,
    text: &str,
) -> Result<(), ExactTypeProjectionError> {
    storage::check_text_bytes(budget.bounds(), text.len())
        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))
}

fn preflight_enum_shape_bounded_core(
    shape: &EnumShape,
    budget: &mut ProjectionBudget<'_>,
    at: &CheckedNodeId,
) -> Result<(), ExactTypeProjectionError> {
    for variant in shape.variants() {
        check_native_text(budget, variant.case())?;
        poll_bounded_step(budget, at, at, "native_enum_footprint", 1)?;
    }
    Ok(())
}

fn preflight_unit_bounded_core(
    unit: &UnitId,
    budget: &mut ProjectionBudget<'_>,
    at: &CheckedNodeId,
) -> Result<(), ExactTypeProjectionError> {
    if let UnitId::Compound(terms) = unit {
        for _ in terms.iter() {
            poll_bounded_step(budget, at, at, "native_unit_footprint", 1)?;
        }
    }
    Ok(())
}

fn preflight_effective_bounded_core(
    effective: &EffectiveId,
    budget: &mut ProjectionBudget<'_>,
    at: &CheckedNodeId,
) -> Result<(), ExactTypeProjectionError> {
    for original in effective.owner_chain() {
        check_native_text(budget, original.package())?;
        check_native_text(budget, original.node())?;
        poll_bounded_step(budget, at, at, "native_effective_footprint", 1)?;
    }
    Ok(())
}

fn preflight_value_type_bounded_core(
    value: &ValueType,
    budget: &mut ProjectionBudget<'_>,
    at: &CheckedNodeId,
) -> Result<(), ExactTypeProjectionError> {
    let mut current = value;
    loop {
        poll_bounded_step(budget, at, at, "native_type_footprint", 1)?;
        match current {
            ValueType::Option(payload) => current = payload.payload(),
            ValueType::Collection(collection) => current = collection.element(),
            ValueType::Map(map) => current = map.values(),
            ValueType::Enum(shape) => return preflight_enum_shape_bounded_core(shape, budget, at),
            ValueType::Reference(effective) => {
                return preflight_effective_bounded_core(effective, budget, at);
            }
            ValueType::Quantity(unit) => return preflight_unit_bounded_core(unit, budget, at),
            ValueType::CarriedQuantity(carried) => {
                preflight_unit_bounded_core(carried.unit(), budget, at)?;
                let amount = match carried.carrier() {
                    QuantityCarrier::Decimal(_) | QuantityCarrier::Integer { .. } => 2,
                    QuantityCarrier::Rational(_) => 4,
                };
                poll_bounded_step(budget, at, at, "native_numeric_footprint", amount)?;
                return Ok(());
            }
            ValueType::BoundedQuantity(bounded) => {
                preflight_unit_bounded_core(bounded.unit(), budget, at)?;
                for _ in bounded.min().into_iter().chain(bounded.max()) {
                    poll_bounded_step(budget, at, at, "native_quantity_footprint", 2)?;
                }
                return Ok(());
            }
            ValueType::Int(_) | ValueType::Decimal(_) => {
                poll_bounded_step(budget, at, at, "native_numeric_footprint", 2)?;
                return Ok(());
            }
            ValueType::Rational(_) => {
                poll_bounded_step(budget, at, at, "native_numeric_footprint", 4)?;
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

fn charge_work(
    requested: &CheckedNodeId,
    at: &CheckedNodeId,
    form: &str,
    work: &mut ProjectionBudget<'_>,
) -> Result<(), ExactTypeProjectionError> {
    let _ = (requested, at, form);
    work.bounds()
        .poll()
        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))
}

fn exact_integer_interval(
    lower: &str,
    upper: &str,
    budget: &ProjectionBudget<'_>,
) -> Result<IntegerInterval, ExactTypeProjectionError> {
    let lower = Integer::parse_canonical(lower, budget.bounds())
        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
    let upper = Integer::parse_canonical(upper, budget.bounds())
        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
    IntegerInterval::construct(lower, upper, budget.bounds())
        .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))
}

fn copy_enum_value_type(
    shape: &EnumShape,
    _requested: &CheckedNodeId,
    at: &CheckedNodeId,
    _form: &'static str,
    budget: &mut ProjectionBudget<'_>,
) -> Result<ValueType, ExactTypeProjectionError> {
    preflight_enum_shape_bounded_core(shape, budget, at)?;
    Ok(ValueType::Enum(shape.clone()))
}

#[implements("FR-352-AC-43")]
pub(super) fn project_record_field_type(
    package: &CheckedPackageV2,
    identities: &SelectedExactIdentities,
    member_type: &MemberType,
    requested: &CheckedNodeId,
    budget: &mut ProjectionBudget<'_>,
) -> Result<ValueType, ExactTypeProjectionError> {
    macro_rules! refuse {
        ($code:expr, $target:expr) => {
            exact_diagnostic(
                budget,
                $code,
                requested,
                $target,
                ExactDiagnosticForm::Literal("record_field_type"),
            )
        };
    }
    let value = match member_type {
        MemberType::Boolean => ValueType::Boolean,
        MemberType::Integer => ValueType::Integer,
        MemberType::String => ValueType::String,
        MemberType::Uuid => ValueType::Uuid,
        MemberType::Timestamp => ValueType::Timestamp,
        MemberType::IntRange(bounds) => {
            let interval = IntegerInterval::construct(
                bounds.lower.into(),
                bounds.upper.into(),
                budget.bounds(),
            )
            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            return Ok(ValueType::Int(interval));
        }
        MemberType::Reference(target) => {
            if package.node_kind(target) != Some(CheckedNodeKind::Model(ModelForm::ObjectType)) {
                return Err(refuse!(
                    ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                    Some(target)
                ));
            }
            let identity = identities
                .declaration_identity(package, target)
                .map_err(|code| refuse!(code, Some(target)))?;
            let SelectedExactIdentity::Object(effective) = identity else {
                return Err(refuse!(
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    Some(target)
                ));
            };
            preflight_effective_bounded_core(effective, budget, requested)?;

            return Ok(ValueType::Reference(effective.clone()));
        }
        MemberType::Record(target) => {
            if package.node_kind(target) != Some(CheckedNodeKind::Model(ModelForm::RecordValueType))
            {
                return Err(refuse!(
                    ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                    Some(target)
                ));
            }
            let identity = identities
                .declaration_identity(package, target)
                .map_err(|code| refuse!(code, Some(target)))?;
            let SelectedExactIdentity::Record(key) = identity else {
                return Err(refuse!(
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    Some(target)
                ));
            };

            return Ok(ValueType::Composite(key.clone()));
        }
        MemberType::Quantity(target) => {
            if package.node_kind(target) != Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit))
            {
                return Err(refuse!(
                    ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                    Some(target)
                ));
            }
            let unit = if let Some(row) = identities.admitted_source_units.get(target) {
                &row.unit_id
            } else {
                let identity = identities
                    .declaration_identity(package, target)
                    .map_err(|code| refuse!(code, Some(target)))?;
                let SelectedExactIdentity::DeclaredUnit(unit @ UnitId::Declared(_)) = identity
                else {
                    return Err(refuse!(
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        Some(target)
                    ));
                };
                unit
            };
            preflight_unit_bounded_core(unit, budget, requested)?;

            return Ok(ValueType::Quantity(unit.clone()));
        }
        MemberType::Tuple(target) => {
            let row = identities.admitted_tuples.get(target).ok_or_else(|| {
                refuse!(
                    ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                    Some(target)
                )
            })?;

            return Ok(ValueType::Composite(row.node_key.clone()));
        }
        MemberType::Variant(target) => {
            if package.node_kind(target) != Some(CheckedNodeKind::Model(ModelForm::VariantType)) {
                return Err(refuse!(
                    ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                    Some(target)
                ));
            }
            if package.models.variant_family(target) == Some("union") {
                let row = identities.model_unions.get(target).ok_or_else(|| {
                    refuse!(
                        ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                        Some(target)
                    )
                })?;

                return Ok(ValueType::Composite(row.type_handle.clone()));
            }
            let shape = identities.model_enum_shapes.get(target).ok_or_else(|| {
                refuse!(
                    ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                    Some(target)
                )
            })?;
            return copy_enum_value_type(
                &shape.shape,
                requested,
                requested,
                "record_field_variant",
                budget,
            );
        }
        MemberType::ClockReference => ValueType::ClockReference,
        MemberType::Float32 => ValueType::Float(FloatType::exact(IeeeWidth::Binary32)),
        MemberType::Float64 => ValueType::Float(FloatType::exact(IeeeWidth::Binary64)),
        MemberType::Bytes => ValueType::Bytes,
        MemberType::JsonObject => ValueType::JsonObject,
        MemberType::DecimalRange(bounds) => {
            let decimal = bounds
                .exact_type(budget.bounds())
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?
                .ok_or_else(|| {
                    refuse!(
                        ExactTypeProjectionErrorCode::UnsupportedExactType,
                        Some(requested)
                    )
                })?;
            return Ok(ValueType::Decimal(decimal));
        }
        MemberType::RationalRange(bounds) => {
            let domain = rational_domain(bounds, budget)
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            return Ok(ValueType::Rational(domain));
        }
        MemberType::TextBounds(bounds) => {
            let text =
                exact_text_type(bounds.lower, bounds.upper, &bounds.profile).ok_or_else(|| {
                    refuse!(
                        ExactTypeProjectionErrorCode::UnsupportedExactType,
                        Some(requested)
                    )
                })?;
            return Ok(ValueType::Text(text));
        }
        MemberType::CarriedRational(bounds, unit) => {
            let quantity = project_record_field_type(
                package,
                identities,
                &MemberType::Quantity(unit.clone()),
                requested,
                budget,
            )?;
            let ValueType::Quantity(unit) = &quantity else {
                return Err(refuse!(
                    ExactTypeProjectionErrorCode::UnsupportedExactType,
                    Some(unit)
                ));
            };

            let domain = rational_domain(bounds, budget)
                .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?;
            return ValueType::carried_quantity(
                CarriedQuantityType::new(unit.clone(), QuantityCarrier::Rational(domain)),
                budget.bounds(),
                budget.storage(),
            )
            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop));
        }
        MemberType::Clock | MemberType::Option(_) | MemberType::Collection { .. } => {
            return Err(refuse!(
                ExactTypeProjectionErrorCode::UnsupportedExactType,
                Some(requested)
            ));
        }
    };
    Ok(value)
}

enum FieldWrapper {
    Option,
    Collection(CheckedCollectionKind, Option<(u64, u64)>),
}

#[implements("FR-352-AC-45")]
pub(super) fn project_wrapped_record_field_type_bounded_core(
    package: &CheckedPackageV2,
    identities: &SelectedExactIdentities,
    requested: &CheckedNodeId,
    record: &CheckedNodeId,
    member_type: &MemberType,
    budget: &mut ProjectionBudget<'_>,
) -> Result<ValueType, ExactTypeProjectionError> {
    let mut wrappers =
        storage::LeasedVec::with_capacity(&budget.storage, 0).map_err(ProjectionBudget::stopped)?;
    let mut leaf = member_type;
    loop {
        match leaf {
            MemberType::Option(inner) => {
                poll_bounded_step(budget, requested, record, "record_field_option", 1)?;
                wrappers
                    .push(FieldWrapper::Option)
                    .map_err(ProjectionBudget::stopped)?;
                leaf = inner;
            }
            MemberType::Collection {
                kind,
                element,
                bounds,
            } => {
                poll_bounded_step(budget, requested, record, "record_field_collection", 1)?;
                wrappers
                    .push(FieldWrapper::Collection(*kind, *bounds))
                    .map_err(ProjectionBudget::stopped)?;
                leaf = element;
            }
            _ => break,
        }
    }
    if let MemberType::Reference(target)
    | MemberType::Record(target)
    | MemberType::Quantity(target)
    | MemberType::Tuple(target)
    | MemberType::Variant(target) = leaf
    {
        poll_bounded_step(budget, requested, target, "record_field_target", 1)?;
    }
    let mut value = project_record_field_type_bounded_core(
        package, identities, leaf, record, budget,
    )
    .map_err(|error| {
        if error.stop.is_some() {
            return error;
        }
        let at = error.at.as_deref().unwrap_or(record);
        match package.node(at) {
            Some(node) if at != record => budget.diagnostic_pair(
                error.code,
                requested,
                Some(at),
                &node.node_tag,
                &node.semantic_form,
            ),
            Some(_) => {
                budget.diagnostic(error.code, requested, Some(at), "model/record_value_type")
            }
            None => budget.diagnostic(
                error.code,
                requested,
                Some(at),
                "unresolved_selected_declaration",
            ),
        }
    })?;
    while let Some(wrapper) = wrappers.pop() {
        value = match wrapper {
            FieldWrapper::Option => ValueType::option(value, &budget.bounds, &budget.storage)
                .map_err(ProjectionBudget::stopped)?,
            FieldWrapper::Collection(kind, bounds) => {
                let kind = match kind {
                    CheckedCollectionKind::Sequence => CollectionKind::Sequence,
                    CheckedCollectionKind::Set => CollectionKind::Set,
                    CheckedCollectionKind::Bag => CollectionKind::Bag,
                    CheckedCollectionKind::OrderedSet => CollectionKind::OrderedSet,
                };
                let bound = match bounds {
                    Some((lower, upper)) => Some(
                        CardinalityBound::new(lower, upper)
                            .expect("an admitted collection has valid cardinality"),
                    ),
                    None => None,
                };
                ValueType::collection(
                    CollectionType::new(kind, value, bound),
                    &budget.bounds,
                    &budget.storage,
                )
                .map_err(ProjectionBudget::stopped)?
            }
        };
    }
    Ok(value)
}

pub(super) fn project_wrapped_record_field_type(
    package: &CheckedPackageV2,
    identities: &SelectedExactIdentities,
    requested: &CheckedNodeId,
    record: &CheckedNodeId,
    member_type: &MemberType,
    work: &mut ProjectionBudget<'_>,
) -> Result<ValueType, ExactTypeProjectionError> {
    let mut wrappers = storage::LeasedVec::with_capacity(work.storage(), 0)
        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
    let mut leaf = member_type;
    loop {
        match leaf {
            MemberType::Option(inner) => {
                charge_work(requested, record, "record_field_option", work)?;

                wrappers
                    .push(FieldWrapper::Option)
                    .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
                leaf = inner;
            }
            MemberType::Collection {
                kind,
                element,
                bounds,
            } => {
                charge_work(requested, record, "record_field_collection", work)?;

                wrappers
                    .push(FieldWrapper::Collection(*kind, *bounds))
                    .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
                leaf = element;
            }
            _ => break,
        }
    }
    if let MemberType::Reference(target)
    | MemberType::Record(target)
    | MemberType::Quantity(target)
    | MemberType::Tuple(target)
    | MemberType::Variant(target) = leaf
    {
        charge_work(requested, target, "record_field_target", work)?;
    }
    let mut value =
        project_record_field_type(package, identities, leaf, record, work).map_err(|error| {
            if error.stop.is_some() {
                return error;
            }
            let at = error.at.as_deref().unwrap_or(record);
            let form = if at == record {
                ExactDiagnosticForm::Literal("model/record_value_type")
            } else {
                package.node(at).map_or(
                    ExactDiagnosticForm::Literal("unresolved_selected_declaration"),
                    |node| ExactDiagnosticForm::Node(&node.node_tag, &node.semantic_form),
                )
            };
            exact_diagnostic(work, error.code, requested, Some(at), form)
        })?;
    while let Some(wrapper) = wrappers.pop() {
        value = match wrapper {
            FieldWrapper::Option => ValueType::option(value, work.bounds(), work.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?,
            FieldWrapper::Collection(kind, bounds) => {
                let kind = match kind {
                    CheckedCollectionKind::Sequence => CollectionKind::Sequence,
                    CheckedCollectionKind::Set => CollectionKind::Set,
                    CheckedCollectionKind::Bag => CollectionKind::Bag,
                    CheckedCollectionKind::OrderedSet => CollectionKind::OrderedSet,
                };
                let bound = bounds
                    .map(|(lower, upper)| CardinalityBound::new(lower, upper))
                    .transpose()
                    .map_err(|_| {
                        exact_diagnostic(
                            work,
                            ExactTypeProjectionErrorCode::UnsupportedExactType,
                            requested,
                            Some(record),
                            ExactDiagnosticForm::Literal("record_field_collection"),
                        )
                    })?;

                ValueType::collection(
                    CollectionType::new(kind, value, bound),
                    work.bounds(),
                    work.storage(),
                )
                .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?
            }
        };
    }
    Ok(value)
}

fn charge_exact_value(
    requested: &CheckedNodeId,
    at: &CheckedNodeId,
    value: &ValueType,
    work: &mut ProjectionBudget<'_>,
) -> Result<(), ExactTypeProjectionError> {
    let mut next = Some(value);
    while let Some(current) = next {
        charge_work(requested, at, "source_collection_value", work)?;
        next = match current {
            ValueType::Option(inner) => Some(inner.payload()),
            ValueType::Collection(collection) => Some(collection.element()),
            ValueType::Map(map) => Some(map.values()),
            _ => None,
        };
    }
    Ok(())
}

fn project_collection_element(
    package: &CheckedPackageV2,
    identities: &SelectedExactIdentities,
    requested: &CheckedNodeId,
    at: &CheckedNodeId,
    work: &mut ProjectionBudget<'_>,
) -> Result<ValueType, ExactTypeProjectionError> {
    let node = package.node(at).ok_or_else(|| {
        source_collection_error(
            requested,
            at,
            ExactTypeProjectionErrorCode::UnknownNode,
            work,
        )
    })?;
    let kind = package.node_kind(at);
    if let Some(CheckedNodeKind::BoundedDomain(
        form @ (BoundedDomainForm::IntegerRange
        | BoundedDomainForm::RationalRange
        | BoundedDomainForm::DecimalRange),
    )) = kind
    {
        return package
            .project_numeric_domain(requested, at, form, work)
            .map(NumericDomain::into_value_type);
    }
    if node.semantic_type != *at && !projects_declared_type_node(kind) {
        return Err(source_collection_error(
            requested,
            at,
            ExactTypeProjectionErrorCode::UnsupportedExactType,
            work,
        ));
    }
    let projection = package
        .project_exact_type_inner(at, identities, work)
        .map_err(|mut error| {
            if error.requested.is_some() {
                error.requested =
                    match storage::DiagnosticNode::copy(requested, work.bounds(), work.storage()) {
                        Ok(node) => Some(node),
                        Err(stop) => return ExactTypeProjectionError::stopped(work, stop),
                    };
            }
            error
        })?;
    preflight_value_type_bounded_core(projection.value_type(), work, at)?;
    projection
        .value_type()
        .checked_copy(work.bounds(), work.storage())
        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))
}

#[implements("FR-352-AC-21", "FR-352-AC-50")]
fn compare_source_collection_value(
    mut expected: &ValueType,
    mut actual: &ValueType,
    requested: &CheckedNodeId,
    at: &CheckedNodeId,
    budget: &mut ProjectionBudget<'_>,
) -> Result<bool, ExactTypeProjectionError> {
    loop {
        poll_bounded_step(budget, requested, at, "source_collection_comparison", 1)?;
        match (expected, actual) {
            (ValueType::Option(left), ValueType::Option(right)) => {
                (expected, actual) = (left.payload(), right.payload());
            }
            (ValueType::Collection(left), ValueType::Collection(right)) => {
                if left.kind() != right.kind() || left.bound() != right.bound() {
                    return Ok(false);
                }
                (expected, actual) = (left.element(), right.element());
            }
            (ValueType::Map(left), ValueType::Map(right)) => {
                // A map key is a leaf. Only the value can extend this walk.
                if left.bound() != right.bound()
                    || !compare_source_collection_value(
                        left.key(),
                        right.key(),
                        requested,
                        at,
                        budget,
                    )?
                {
                    return Ok(false);
                }
                (expected, actual) = (left.values(), right.values());
            }
            (ValueType::Int(left), ValueType::Int(right)) => {
                return left
                    .try_eq_bounded(right, budget.bounds())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop));
            }
            (ValueType::Rational(left), ValueType::Rational(right)) => {
                return left
                    .try_eq_bounded(right, budget.bounds())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop));
            }
            (ValueType::Decimal(left), ValueType::Decimal(right)) => {
                return left
                    .try_eq_bounded(right, budget.bounds())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop));
            }
            (ValueType::BoundedQuantity(_), ValueType::BoundedQuantity(_))
            | (ValueType::CarriedQuantity(_), ValueType::CarriedQuantity(_))
            | (
                ValueType::Quantity(UnitId::Declared(_)),
                ValueType::Quantity(UnitId::Declared(_)),
            ) => {
                return expected
                    .try_eq_bounded(actual, budget.bounds(), budget.storage())
                    .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop));
            }
            (
                ValueType::Quantity(UnitId::Compound(_)),
                ValueType::Quantity(UnitId::Compound(_)),
            ) => {
                // A compound unit still requires an authoritative projection.
                return Err(source_collection_error(
                    requested,
                    at,
                    ExactTypeProjectionErrorCode::UnsupportedExactType,
                    budget,
                ));
            }
            _ => return Ok(expected == actual),
        }
    }
}

#[implements("FR-352-AC-48", "FR-352-AC-7", "FR-352-AC-20", "FR-352-AC-21")]
fn project_source_collection(
    package: &CheckedPackageV2,
    identities: &SelectedExactIdentities,
    first: &SelectedSourceCollectionRow,
    requested: &CheckedNodeId,
    work: &mut ProjectionBudget<'_>,
) -> Result<ValueType, ExactTypeProjectionError> {
    let mut row = first;
    let mut seen = storage::LeasedVec::with_capacity(work.storage(), 0)
        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
    loop {
        validate_source_collection_row(
            package,
            row,
            requested,
            work,
            CollectionKeyErrorPolicy::ExactIdentity,
            &mut false,
        )?;
        if !seen
            .insert_unique(&row.structural_node)
            .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?
        {
            return Err(source_collection_error(
                requested,
                &row.structural_node,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                work,
            ));
        }
        let element_value = match row.value_type.as_ref() {
            ValueType::Collection(collection) => collection.element(),
            ValueType::Map(map) => map.values(),
            _ => {
                return Err(source_collection_error(
                    requested,
                    &row.structural_node,
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    work,
                ));
            }
        };
        let mut element = &row.element_node;
        let mut expected = Some(element_value);
        let mut next_kind = package.node_kind(element);
        while next_kind == Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Option)) {
            charge_work(requested, element, "source_collection_option", work)?;
            element = package
                .term(element)
                .and_then(typed_aggregate)
                .and_then(|members| {
                    let [inner] = members else { return None };
                    typed_reference(inner)
                })
                .ok_or_else(|| {
                    source_collection_error(
                        requested,
                        element,
                        ExactTypeProjectionErrorCode::UnsupportedExactType,
                        work,
                    )
                })?;
            expected = expected.and_then(|value| match value {
                ValueType::Option(inner) => Some(inner.payload()),
                _ => None,
            });
            next_kind = package.node_kind(element);
        }
        if matches!(
            next_kind,
            Some(CheckedNodeKind::CompositeType(
                CompositeTypeForm::Map
                    | CompositeTypeForm::Sequence
                    | CompositeTypeForm::Set
                    | CompositeTypeForm::Bag
                    | CompositeTypeForm::OrderedSet
            )) | Some(CheckedNodeKind::BoundedDomain(
                BoundedDomainForm::CollectionBounds
            ))
        ) {
            let next = identities.source_collections.get(element).ok_or_else(|| {
                source_collection_error(
                    requested,
                    element,
                    ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                    work,
                )
            })?;
            charge_exact_value(requested, element, element_value, work)?;
            charge_exact_value(requested, element, &next.value_type, work)?;
            if match expected {
                Some(expected) => !compare_source_collection_value(
                    expected,
                    &next.value_type,
                    requested,
                    element,
                    work,
                )?,
                None => true,
            } {
                return Err(source_collection_error(
                    requested,
                    element,
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    work,
                ));
            }
            row = next;
        } else {
            let actual = project_collection_element(package, identities, requested, element, work)?;
            charge_exact_value(requested, element, element_value, work)?;
            charge_exact_value(requested, element, &actual, work)?;
            if match expected {
                Some(expected) => {
                    !compare_source_collection_value(expected, &actual, requested, element, work)?
                }
                None => true,
            } {
                return Err(source_collection_error(
                    requested,
                    element,
                    ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                    work,
                ));
            }
            break;
        }
    }
    charge_work(
        requested,
        &first.structural_node,
        "source_collection_copy",
        work,
    )?;
    preflight_value_type_bounded_core(&first.value_type, work, &first.structural_node)?;
    first
        .value_type
        .checked_copy(work.bounds(), work.storage())
        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))
}

enum NumericDomain {
    Integer(IntegerInterval),
    Rational(RationalDomain),
    Decimal(DecimalType),
}

impl NumericDomain {
    fn into_value_type(self) -> ValueType {
        match self {
            Self::Integer(domain) => ValueType::Int(domain),
            Self::Rational(domain) => ValueType::Rational(domain),
            Self::Decimal(domain) => ValueType::Decimal(domain),
        }
    }
}

impl CheckedPackageV2 {
    /// Read one admitted node's semantic type without reparsing its source.
    ///
    /// The caller's bounds constrain each inspection and owned result.
    /// Selected identities are required for declaration-bearing types. A
    /// refusal never exposes a partial Exact type.
    pub(super) fn project_exact_type_core(
        &self,
        requested: &CheckedNodeId,
        identities: &SelectedExactIdentities,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<ExactTypeProjection, ExactTypeProjectionError> {
        self.project_exact_type_inner(requested, identities, budget)
    }

    /// Read one admitted node's semantic type using caller bounds and storage.
    pub fn project_exact_type_bounded(
        &self,
        requested: &CheckedNodeId,
        identities: &SelectedExactIdentities,
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<ExactTypeProjection, ExactTypeProjectionBoundedError> {
        let mut budget = bounded_projection_budget(bounds, storage);
        self.project_exact_type_core(requested, identities, &mut budget)
            .map_err(bounded_projection_error)
    }

    #[implements("FR-357-AC-24")]
    fn project_map_key_type(
        &self,
        requested: &CheckedNodeId,
        key_node: &CheckedNodeId,
        work: &mut ProjectionBudget<'_>,
    ) -> Result<Option<ValueType>, ExactTypeProjectionError> {
        match self.node_kind(key_node) {
            Some(CheckedNodeKind::BoundedDomain(
                form @ (BoundedDomainForm::IntegerRange
                | BoundedDomainForm::RationalRange
                | BoundedDomainForm::DecimalRange),
            )) => self
                .project_numeric_domain(requested, key_node, form, work)
                .map(|domain| Some(domain.into_value_type())),
            Some(CheckedNodeKind::BoundedDomain(BoundedDomainForm::TextBounds)) => self
                .project_text_bounds(requested, key_node, work)
                .map(Some),
            kind => Ok(map_key_type(kind)),
        }
    }

    fn project_text_bounds(
        &self,
        requested: &CheckedNodeId,
        type_id: &CheckedNodeId,
        work: &mut ProjectionBudget<'_>,
    ) -> Result<ValueType, ExactTypeProjectionError> {
        let unsupported = |work: &mut ProjectionBudget<'_>| {
            exact_diagnostic(
                work,
                ExactTypeProjectionErrorCode::UnsupportedExactType,
                requested,
                Some(type_id),
                ExactDiagnosticForm::Literal("bounded_domain/text_bounds"),
            )
        };
        let (lower, upper, profile) = self
            .term(type_id)
            .and_then(super::equality_projection::text_bounds)
            .ok_or_else(|| unsupported(work))?;
        for text in [lower, upper, profile] {
            check_native_text(work, text)?;
        }
        let lower = lower.parse::<u64>().map_err(|_| unsupported(work))?;
        let upper = upper.parse::<u64>().map_err(|_| unsupported(work))?;
        let text = exact_text_type(lower, upper, profile).ok_or_else(|| unsupported(work))?;
        Ok(ValueType::Text(text))
    }

    fn project_numeric_domain(
        &self,
        requested: &CheckedNodeId,
        type_id: &CheckedNodeId,
        form: BoundedDomainForm,
        work: &mut ProjectionBudget<'_>,
    ) -> Result<NumericDomain, ExactTypeProjectionError> {
        macro_rules! unsupported {
            () => {
                exact_diagnostic(
                    work,
                    ExactTypeProjectionErrorCode::UnsupportedExactType,
                    requested,
                    Some(type_id),
                    self.node(type_id)
                        .map_or(ExactDiagnosticForm::Literal("unknown_node"), |node| {
                            ExactDiagnosticForm::Node(&node.node_tag, &node.semantic_form)
                        }),
                )
            };
        }
        let value = match form {
            BoundedDomainForm::IntegerRange => {
                let (lower, upper) = self
                    .term(type_id)
                    .and_then(integer_range_bounds)
                    .ok_or_else(|| unsupported!())?;
                check_native_text(work, lower)?;
                check_native_text(work, upper)?;
                NumericDomain::Integer(exact_integer_interval(lower, upper, work)?)
            }
            BoundedDomainForm::RationalRange => {
                let [nmin, nmax, dmin, dmax] = self
                    .term(type_id)
                    .and_then(typed_aggregate)
                    .ok_or_else(|| unsupported!())?
                else {
                    return Err(unsupported!());
                };
                let mut endpoint = |term, name| {
                    let text = bound_text(term, name, LiteralKind::Integer)
                        .ok_or_else(|| unsupported!())?;
                    check_native_text(work, text)?;
                    Ok(text)
                };
                let nmin = endpoint(nmin, "numerator_min")?;
                let nmax = endpoint(nmax, "numerator_max")?;
                let dmin = endpoint(dmin, "denominator_min")?;
                let dmax = endpoint(dmax, "denominator_max")?;
                let numerator = exact_integer_interval(nmin, nmax, work)?;
                let denominator = exact_integer_interval(dmin, dmax, work)?;
                let domain = RationalDomain::construct(numerator, denominator, work.bounds())
                    .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
                NumericDomain::Rational(domain)
            }
            BoundedDomainForm::DecimalRange => {
                let [cmin, cmax, smin, smax, rounding] = self
                    .term(type_id)
                    .and_then(typed_aggregate)
                    .ok_or_else(|| unsupported!())?
                else {
                    return Err(unsupported!());
                };
                let cmin = bound_text(cmin, "coefficient_min", LiteralKind::Integer)
                    .ok_or_else(|| unsupported!())?;
                let cmax = bound_text(cmax, "coefficient_max", LiteralKind::Integer)
                    .ok_or_else(|| unsupported!())?;
                let smin = bound_text(smin, "scale_min", LiteralKind::Integer)
                    .ok_or_else(|| unsupported!())?;
                let smax = bound_text(smax, "scale_max", LiteralKind::Integer)
                    .ok_or_else(|| unsupported!())?;
                let rounding = bound_text(rounding, "rounding", LiteralKind::Text)
                    .ok_or_else(|| unsupported!())?;
                for text in [cmin, cmax, smin, smax, rounding] {
                    check_native_text(work, text)?;
                }
                let rounding = RoundingMode::from_code(rounding).ok_or_else(|| unsupported!())?;
                let minimum_scale = smin.parse::<u64>().map_err(|_| unsupported!())?;
                let maximum_scale = smax.parse::<u64>().map_err(|_| unsupported!())?;
                let coefficient_minimum = Integer::parse_canonical(cmin, work.bounds())
                    .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
                let coefficient_maximum = Integer::parse_canonical(cmax, work.bounds())
                    .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
                let decimal = DecimalType::from_bounds(
                    coefficient_minimum,
                    coefficient_maximum,
                    minimum_scale,
                    maximum_scale,
                    rounding,
                    work.bounds(),
                )
                .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?
                .map_err(|_| unsupported!())?;
                NumericDomain::Decimal(decimal)
            }
            _ => return Err(unsupported!()),
        };
        Ok(value)
    }

    #[implements(
        "FR-352-AC-47",
        "FR-352-AC-48",
        "FR-352-AC-49",
        "FR-352-AC-50",
        "FR-352-AC-7"
    )]
    fn project_exact_type_inner(
        &self,
        requested: &CheckedNodeId,
        identities: &SelectedExactIdentities,
        budget: &mut ProjectionBudget<'_>,
    ) -> Result<ExactTypeProjection, ExactTypeProjectionError> {
        let work = budget;
        charge_work(requested, requested, "node", work)?;
        let (_, node) = self.node_with_position(requested).ok_or_else(|| {
            let code = if requested.package.as_ref() == self.wire.name.as_ref() {
                ExactTypeProjectionErrorCode::UnknownNode
            } else {
                ExactTypeProjectionErrorCode::ForeignNode
            };
            exact_diagnostic(
                work,
                code,
                requested,
                None,
                ExactDiagnosticForm::Literal("unknown_node"),
            )
        })?;
        // These declaration nodes name their own type. Their semantic edges
        // lead to the carrier or dimension.
        let requested_kind = self.node_kind(requested);
        let is_bounded_map = requested_kind
            == Some(CheckedNodeKind::BoundedDomain(
                BoundedDomainForm::CollectionBounds,
            ))
            && self.node_kind(&node.semantic_type)
                == Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Map));
        let original_type_id = if projects_declared_type_node(requested_kind) || is_bounded_map {
            requested
        } else {
            &node.semantic_type
        };
        let mut type_id = original_type_id;
        // A short-lived walk layer: boxing the bounds would allocate outside
        // the read's storage owner.
        #[allow(clippy::large_enum_variant)]
        enum MapProjectionLayer {
            Value(ValueType),
            Bounds(CardinalityBound),
        }
        let collection_row = |at: &CheckedNodeId| {
            (at == original_type_id
                && self.node_kind(requested)
                    == Some(CheckedNodeKind::BoundedDomain(
                        BoundedDomainForm::CollectionBounds,
                    )))
            .then_some(requested)
            .and_then(|wrapper| identities.source_collections.get(wrapper))
            .or_else(|| identities.source_collections.get(at))
        };
        macro_rules! refuse_type {
            () => {
                exact_diagnostic(
                    work,
                    ExactTypeProjectionErrorCode::UnsupportedExactType,
                    requested,
                    Some(type_id),
                    self.node(type_id)
                        .map_or(ExactDiagnosticForm::Literal("unknown_node"), |node| {
                            ExactDiagnosticForm::Node(&node.node_tag, &node.semantic_form)
                        }),
                )
            };
        }
        let mut option_depth = 0_u64;
        let mut map_layers = storage::LeasedVec::with_capacity(work.storage(), 0)
            .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
        // Bounded execution no longer carries a visit allowance. Keep semantic
        // traversal finite by detecting repeated graph nodes directly. The
        // leased vector stores references, so cycle tracking uses only its
        // pointer capacity and does not clone graph identities.
        let mut visited = storage::LeasedVec::with_capacity(work.storage(), 0)
            .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
        loop {
            if visited.iter().any(|prior| *prior == type_id) {
                return Err(refuse_type!());
            }
            visited
                .push(type_id)
                .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
            charge_work(requested, type_id, "semantic_type", work)?;
            match self.node_kind(type_id) {
                Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Option)) => {
                    let inner = self
                        .term(type_id)
                        .and_then(typed_aggregate)
                        .and_then(|members| {
                            let [inner] = members else { return None };
                            typed_reference(inner)
                        })
                        .ok_or_else(|| refuse_type!())?;

                    // Every layer has already reserved one visit, so the depth cannot
                    // overflow before the finite shared work allowance is exhausted.
                    option_depth += 1;
                    type_id = inner;
                }
                Some(CheckedNodeKind::BoundedDomain(BoundedDomainForm::CollectionBounds))
                    if collection_row(type_id).is_none()
                        && self.node(type_id).is_some_and(|node| {
                            self.node_kind(&node.semantic_type)
                                == Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Map))
                        }) =>
                {
                    let (lower, upper) = self
                        .term(type_id)
                        .and_then(integer_range_bounds)
                        .ok_or_else(|| refuse_type!())?;
                    check_native_text(work, lower)?;
                    check_native_text(work, upper)?;
                    let bound = CardinalityBound::new(
                        lower.parse::<u64>().map_err(|_| refuse_type!())?,
                        upper.parse::<u64>().map_err(|_| refuse_type!())?,
                    )
                    .map_err(|_| refuse_type!())?;

                    map_layers
                        .push((option_depth, type_id, MapProjectionLayer::Bounds(bound)))
                        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
                    option_depth = 0;
                    type_id = &self
                        .node(type_id)
                        .ok_or_else(|| refuse_type!())?
                        .semantic_type;
                }
                Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Map))
                    if collection_row(type_id).is_none() =>
                {
                    let [key, value] = self
                        .term(type_id)
                        .and_then(typed_aggregate)
                        .ok_or_else(|| refuse_type!())?
                    else {
                        return Err(refuse_type!());
                    };
                    let key = typed_binding(key, "key")
                        .and_then(typed_reference)
                        .ok_or_else(|| refuse_type!())?;
                    let value = typed_binding(value, "value")
                        .and_then(typed_reference)
                        .ok_or_else(|| refuse_type!())?;
                    charge_work(requested, key, "map_key", work)?;
                    let key = self
                        .project_map_key_type(requested, key, work)?
                        .ok_or_else(|| refuse_type!())?;

                    map_layers
                        .push((option_depth, type_id, MapProjectionLayer::Value(key)))
                        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
                    option_depth = 0;
                    type_id = value;
                }
                _ => break,
            }
        }
        let type_node = self.node(type_id).ok_or_else(|| {
            exact_diagnostic(
                work,
                ExactTypeProjectionErrorCode::UnknownNode,
                requested,
                Some(type_id),
                ExactDiagnosticForm::Literal("unknown_node"),
            )
        })?;
        let kind = self.node_kind(type_id).ok_or_else(|| {
            exact_diagnostic(
                work,
                ExactTypeProjectionErrorCode::UnknownNode,
                requested,
                Some(type_id),
                ExactDiagnosticForm::Literal("unknown_node"),
            )
        })?;
        macro_rules! refuse {
            ($code:expr) => {
                exact_diagnostic(
                    work,
                    $code,
                    requested,
                    Some(type_id),
                    ExactDiagnosticForm::Node(&type_node.node_tag, &type_node.semantic_form),
                )
            };
        }
        let mut record_view = None;
        let mut source_record_view = None;
        let mut source_tuple_view = None;
        let mut source_enum_view = None;
        let value_type = match kind {
            CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean) => ValueType::Boolean,
            CheckedNodeKind::ScalarType(ScalarTypeForm::Integer) => ValueType::Integer,
            CheckedNodeKind::ScalarType(ScalarTypeForm::String) => ValueType::String,
            CheckedNodeKind::ScalarType(ScalarTypeForm::Uuid) => ValueType::Uuid,
            CheckedNodeKind::ScalarType(ScalarTypeForm::Timestamp) => ValueType::Timestamp,
            CheckedNodeKind::ScalarType(ScalarTypeForm::Bytes) => ValueType::Bytes,
            CheckedNodeKind::ScalarType(ScalarTypeForm::JsonObject) => ValueType::JsonObject,
            CheckedNodeKind::ScalarType(ScalarTypeForm::ClockReference) => {
                ValueType::ClockReference
            }
            CheckedNodeKind::ScalarType(ScalarTypeForm::Float32) => {
                ValueType::Float(FloatType::exact(IeeeWidth::Binary32))
            }
            CheckedNodeKind::ScalarType(ScalarTypeForm::Float64) => {
                ValueType::Float(FloatType::exact(IeeeWidth::Binary64))
            }
            CheckedNodeKind::BoundedDomain(BoundedDomainForm::FloatRounding) => {
                let [rounding] = self
                    .term(type_id)
                    .and_then(typed_aggregate)
                    .ok_or_else(|| refuse!(ExactTypeProjectionErrorCode::UnsupportedExactType))?
                else {
                    return Err(refuse!(ExactTypeProjectionErrorCode::UnsupportedExactType));
                };
                let rounding = bound_text(rounding, "rounding", LiteralKind::Text)
                    .ok_or_else(|| refuse!(ExactTypeProjectionErrorCode::UnsupportedExactType))?;
                check_native_text(work, rounding)?;
                let rounding = RoundingMode::from_code(rounding)
                    .ok_or_else(|| refuse!(ExactTypeProjectionErrorCode::UnsupportedExactType))?;
                charge_work(requested, &type_node.semantic_type, "float_carrier", work)?;
                let width = match self.node_kind(&type_node.semantic_type) {
                    Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Float32)) => {
                        IeeeWidth::Binary32
                    }
                    Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Float64)) => {
                        IeeeWidth::Binary64
                    }
                    _ => return Err(refuse!(ExactTypeProjectionErrorCode::UnsupportedExactType)),
                };
                ValueType::Float(FloatType::new(width, rounding))
            }
            CheckedNodeKind::BoundedDomain(
                form @ (BoundedDomainForm::IntegerRange
                | BoundedDomainForm::RationalRange
                | BoundedDomainForm::DecimalRange),
            ) => self
                .project_numeric_domain(requested, type_id, form, work)?
                .into_value_type(),
            CheckedNodeKind::ScalarType(ScalarTypeForm::Enum) => {
                let row = identities.source_enums.get(type_id).ok_or_else(|| {
                    refuse!(ExactTypeProjectionErrorCode::UnavailableIdentityWitness)
                })?;
                validate_source_enum_row(self, row, requested, work)?;
                let value = copy_enum_value_type(
                    &row.declaration.shape,
                    requested,
                    type_id,
                    "source_enum_projection",
                    work,
                )?;
                source_enum_view = identities.source_enums.shared(type_id).cloned();
                value
            }
            CheckedNodeKind::BoundedDomain(BoundedDomainForm::TextBounds) => {
                self.project_text_bounds(requested, type_id, work)?
            }
            CheckedNodeKind::CompositeType(
                CompositeTypeForm::Sequence
                | CompositeTypeForm::Set
                | CompositeTypeForm::Bag
                | CompositeTypeForm::OrderedSet,
            )
            | CheckedNodeKind::BoundedDomain(BoundedDomainForm::CollectionBounds)
            | CheckedNodeKind::CompositeType(CompositeTypeForm::Map) => {
                let row = collection_row(type_id).ok_or_else(|| {
                    refuse!(ExactTypeProjectionErrorCode::UnavailableIdentityWitness)
                })?;
                project_source_collection(self, identities, row, requested, work)?
            }
            CheckedNodeKind::CompositeType(CompositeTypeForm::Reference) => {
                let CheckedTerm::Aggregate { members, .. } = &type_node.body else {
                    return Err(refuse!(
                        ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration
                    ));
                };
                let [CheckedTerm::Reference { target }] = members.as_slice() else {
                    return Err(refuse!(
                        ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration
                    ));
                };
                charge_work(requested, target, "reference_target", work)?;
                macro_rules! refuse_target {
                    ($code:expr) => {
                        exact_diagnostic(
                            work,
                            $code,
                            requested,
                            Some(&target),
                            self.node(&target).map_or(
                                ExactDiagnosticForm::Literal("unresolved_selected_declaration"),
                                |node| {
                                    ExactDiagnosticForm::Node(&node.node_tag, &node.semantic_form)
                                },
                            ),
                        )
                    };
                }
                if self.node_kind(target) != Some(CheckedNodeKind::Model(ModelForm::ObjectType)) {
                    return Err(refuse_target!(
                        ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration
                    ));
                }
                match identities
                    .declaration_identity(self, target)
                    .map_err(|code| refuse_target!(code))?
                {
                    SelectedExactIdentity::Object(effective) => {
                        preflight_effective_bounded_core(effective, work, type_id)?;

                        ValueType::Reference(effective.clone())
                    }
                    _ => {
                        return Err(refuse_target!(
                            ExactTypeProjectionErrorCode::MismatchedIdentityWitness
                        ));
                    }
                }
            }
            CheckedNodeKind::Model(ModelForm::VariantType)
                if self.models.variant_family(type_id) == Some("union") =>
            {
                identities.check_binding(self, work, type_id)?;
                let row = identities.model_unions.get(type_id).ok_or_else(|| {
                    refuse!(ExactTypeProjectionErrorCode::UnavailableIdentityWitness)
                })?;

                ValueType::Composite(row.type_handle.clone())
            }
            CheckedNodeKind::Model(ModelForm::VariantType) => {
                identities.check_binding(self, work, type_id)?;
                let shape = identities.model_enum_shapes.get(type_id).ok_or_else(|| {
                    refuse!(ExactTypeProjectionErrorCode::UnavailableIdentityWitness)
                })?;
                copy_enum_value_type(
                    &shape.shape,
                    requested,
                    type_id,
                    "model_enum_projection",
                    work,
                )?
            }
            CheckedNodeKind::Model(ModelForm::RecordValueType) => {
                let identity = identities
                    .declaration_identity(self, type_id)
                    .map_err(|code| refuse!(code))?;
                let SelectedExactIdentity::Record(record_key) = identity else {
                    return Err(refuse!(
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
                    ));
                };
                let (ambiguous, fields) =
                    self.models.selected_record_fields(type_id).ok_or_else(|| {
                        refuse!(ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration)
                    })?;
                if ambiguous.is_some() {
                    return Err(refuse!(ExactTypeProjectionErrorCode::UnsupportedExactType));
                }
                let mut member_rows =
                    storage::LeasedVec::<(&str, &MemberId)>::with_capacity(work.storage(), 0)
                        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
                for row in identities.fields.iter() {
                    charge_work(requested, type_id, "record_field_witness", work)?;
                    if row.record_node == *type_id {
                        let entry = (row.field_original_identity.as_ref(), &row.member_id);
                        match member_rows.binary_search_by(|(name, _)| name.cmp(&entry.0)) {
                            Ok(index) => member_rows.replace(index, entry),
                            Err(index) => member_rows
                                .insert(index, entry)
                                .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?,
                        }
                    }
                }
                let mut projected_fields = storage::LeasedVec::with_capacity(work.storage(), 0)
                    .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
                for field in fields {
                    charge_work(requested, type_id, "record_field", work)?;
                    let member_id = member_rows
                        .binary_search_by(|(name, _)| name.cmp(&field.identity))
                        .ok()
                        .map(|index| member_rows[index].1)
                        .ok_or_else(|| {
                            refuse!(ExactTypeProjectionErrorCode::UnavailableIdentityWitness)
                        })?;
                    let member_type = field.member_type.ok_or_else(|| {
                        refuse!(ExactTypeProjectionErrorCode::UnsupportedExactType)
                    })?;
                    let member_type = if field.optional {
                        match member_type {
                            MemberType::Option(inner) => inner.as_ref(),
                            _ => {
                                return Err(refuse!(
                                    ExactTypeProjectionErrorCode::UnsupportedExactType
                                ));
                            }
                        }
                    } else {
                        member_type
                    };
                    let value_type = project_wrapped_record_field_type(
                        self,
                        identities,
                        requested,
                        type_id,
                        member_type,
                        work,
                    )?;
                    if let MemberOwner::Effective(effective) = member_id.owner() {
                        preflight_effective_bounded_core(effective, work, type_id)?;
                    }
                    let ir_identity = storage::Leased::new(
                        storage::copy_text(field.identity, work.storage())
                            .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?,
                    );
                    let name = storage::Leased::new(
                        storage::copy_text(field.name, work.storage())
                            .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?,
                    );
                    projected_fields
                        .push(SelectedRecordFieldView {
                            ir_identity,
                            name,
                            member_id: member_id.clone(),
                            value_type,
                            presence: if field.optional {
                                Presence::Optional
                            } else {
                                Presence::Required
                            },
                        })
                        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
                }
                record_view = Some(SelectedRecordView {
                    record_key: record_key.clone(),
                    fields: StorageBox::admitted(projected_fields, work.bounds(), work.storage())
                        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?,
                });

                ValueType::Composite(record_key.clone())
            }
            CheckedNodeKind::CompositeType(CompositeTypeForm::Record) => {
                let row = identities.source_records.get(type_id).ok_or_else(|| {
                    refuse!(ExactTypeProjectionErrorCode::UnavailableIdentityWitness)
                })?;
                charge_work(requested, type_id, "source_record", work)?;
                for _ in &self.lock().sources {
                    charge_work(requested, type_id, "selected_source", work)?;
                }
                for segment in &row.qualified_declaration {
                    check_native_text(work, segment)?;
                    charge_work(requested, type_id, "record_declaration", work)?;
                }
                for member in &row.members {
                    let member_node = member.type_node.as_ref().unwrap_or(requested);
                    charge_work(requested, member_node, "source_record_member", work)?;
                    check_native_text(work, &member.original_member_identity)?;
                    check_native_text(work, &member.admitted_name)?;
                }

                if !source_record_row_matches(self, row, work)? {
                    return Err(refuse!(
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
                    ));
                }

                source_record_view = identities.source_records.shared(type_id).cloned();
                ValueType::Composite(row.record_key.clone())
            }
            CheckedNodeKind::CompositeType(CompositeTypeForm::Union) => {
                let row = identities.source_unions.get(type_id).ok_or_else(|| {
                    refuse!(ExactTypeProjectionErrorCode::UnavailableIdentityWitness)
                })?;
                for member in &row.members {
                    charge_work(requested, type_id, "union_member", work)?;
                    for _ in &member.payload_nodes {
                        charge_work(requested, type_id, "union_payload", work)?;
                    }
                }
                if !source_union_row_matches(self, row, work)? {
                    return Err(refuse!(
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
                    ));
                }

                ValueType::Composite(row.type_handle.clone())
            }
            CheckedNodeKind::CompositeType(CompositeTypeForm::Tuple) => {
                let row = identities.source_tuples.get(type_id).ok_or_else(|| {
                    refuse!(ExactTypeProjectionErrorCode::UnavailableIdentityWitness)
                })?;
                charge_work(requested, type_id, "source_tuple", work)?;
                for _ in &self.lock().sources {
                    charge_work(requested, type_id, "selected_source", work)?;
                }
                for segment in &row.qualified_declaration {
                    check_native_text(work, segment)?;
                    charge_work(requested, type_id, "tuple_declaration", work)?;
                }
                for position in &row.positions {
                    charge_work(
                        requested,
                        position.type_node.as_ref().unwrap_or(requested),
                        "tuple_position",
                        work,
                    )?;
                }
                if !source_tuple_row_matches(self, row) {
                    return Err(refuse!(
                        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
                    ));
                }

                source_tuple_view = identities.source_tuples.shared(type_id).cloned();
                ValueType::Composite(row.type_handle.clone())
            }
            CheckedNodeKind::ScalarType(ScalarTypeForm::Unit) => ValueType::Quantity(
                self.project_quantity_unit(requested, type_id, identities, work)?
                    .clone(),
            ),
            CheckedNodeKind::ScalarType(ScalarTypeForm::CarriedQuantity) => {
                self.project_carried_quantity(requested, type_id, identities, work)?
            }
            CheckedNodeKind::ScalarType(ScalarTypeForm::BoundedQuantity) => {
                self.project_bounded_quantity(requested, type_id, identities, work)?
            }
            _ => return Err(refuse!(ExactTypeProjectionErrorCode::UnsupportedExactType)),
        };

        let has_wrappers = option_depth != 0 || !map_layers.is_empty();
        let mut value_type = value_type;
        for _ in 0..option_depth {
            value_type = ValueType::option(value_type, work.bounds(), work.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
        }
        while let Some((options, at, layer)) = map_layers.pop() {
            value_type = match layer {
                MapProjectionLayer::Value(key) => ValueType::map(
                    MapType::new(key, value_type, None).expect("a scalar map key is a leaf"),
                    work.bounds(),
                    work.storage(),
                )
                .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?,
                MapProjectionLayer::Bounds(bound) => {
                    let ValueType::Map(map) = &value_type else {
                        return Err(exact_diagnostic(
                            work,
                            ExactTypeProjectionErrorCode::UnsupportedExactType,
                            requested,
                            Some(at),
                            ExactDiagnosticForm::Literal("map_bounds"),
                        ));
                    };
                    preflight_value_type_bounded_core(&value_type, work, at)?;

                    let map = bounded_map_type(map, bound, work)?;
                    ValueType::map(map, work.bounds(), work.storage())
                        .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?
                }
            };
            for _ in 0..options {
                value_type = ValueType::option(value_type, work.bounds(), work.storage())
                    .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?;
            }
        }
        if has_wrappers {
            record_view = None;
            source_record_view = None;
            source_tuple_view = None;
            source_enum_view = None;
        }
        let node = storage::Leased::new(
            storage::copy_node(requested, work.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?,
        );
        let projected_type_id =
            collection_row(original_type_id).map_or(original_type_id, |row| &row.base_node);
        let type_node = storage::Leased::new(
            storage::copy_node(projected_type_id, work.storage())
                .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?,
        );
        Ok(ExactTypeProjection {
            data: StorageBox::admitted(
                ExactProjectionData {
                    node,
                    type_node,
                    value_type,
                    record_view,
                    source_record_view,
                    source_tuple_view,
                    source_enum_view,
                },
                work.bounds(),
                work.storage(),
            )
            .map_err(|stop| ExactTypeProjectionError::stopped(work, stop))?,
        })
    }
}

/// `projected` with `bound` declared; its key and values carry over unchanged.
fn bounded_map_type(
    projected: &MapType,
    bound: CardinalityBound,
    budget: &ProjectionBudget<'_>,
) -> Result<MapType, ExactTypeProjectionError> {
    Ok(MapType::new(
        projected
            .key()
            .checked_copy(budget.bounds(), budget.storage())
            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?,
        projected
            .values()
            .checked_copy(budget.bounds(), budget.storage())
            .map_err(|stop| ExactTypeProjectionError::stopped(budget, stop))?,
        Some(bound),
    )
    .expect("a projected map key is a leaf"))
}

#[implements("FR-352-AC-43", "FR-352-AC-47")]
fn exact_text_type(lower: u64, upper: u64, profile: &str) -> Option<TextType> {
    TextProfile::from_code(profile).and_then(|profile| TextType::new(lower, upper, profile).ok())
}

fn projects_declared_type_node(kind: Option<CheckedNodeKind>) -> bool {
    matches!(
        kind,
        Some(CheckedNodeKind::BoundedDomain(
            BoundedDomainForm::RationalRange
                | BoundedDomainForm::DecimalRange
                | BoundedDomainForm::FloatRounding
                | BoundedDomainForm::TextBounds,
        )) | Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit))
    )
}

fn bound_text<'a>(term: &'a CheckedTerm, name: &str, kind: LiteralKind) -> Option<&'a str> {
    let CheckedTerm::Literal {
        value_kind, value, ..
    } = typed_binding(term, name)?
    else {
        return None;
    };
    if *value_kind != kind {
        return None;
    }
    value.as_str()
}

/// The Exact rational domain a bounded rational member type names, when its
/// numerator and denominator intervals are valid.
fn rational_domain(
    bounds: &super::model_members::RationalBounds,
    budget: &ProjectionBudget<'_>,
) -> Result<RationalDomain, filament_exact::Stop> {
    let numerator = IntegerInterval::construct(
        Integer::from(bounds.numerator_min),
        Integer::from(bounds.numerator_max),
        budget.bounds(),
    )?;
    let denominator = IntegerInterval::construct(
        Integer::from(bounds.denominator_min),
        Integer::from(bounds.denominator_max),
        budget.bounds(),
    )?;
    RationalDomain::construct(numerator, denominator, budget.bounds())
}

#[cfg(test)]
mod model_enum_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked_package::v2::{CheckedPackageWireV2, RetainedModels};
    use ix_trace_rs::trace;
    use serde_json::{Value, json};

    #[test]
    fn bounded_map_rebuild_forwards_the_key_values_and_bound() {
        let bound = CardinalityBound::new(1, 3).unwrap();
        for key in [ValueType::String, ValueType::Integer, ValueType::Boolean] {
            let projected = MapType::new(
                crate::exact_fixture::copy_value(&key),
                ValueType::Boolean,
                None,
            )
            .unwrap();
            let bounds = crate::exact_fixture::bounds();
            let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
            let rebuilt =
                bounded_map_type(&projected, bound, &ProjectionBudget::new(&bounds, &storage))
                    .unwrap();
            assert_eq!(rebuilt.key(), &key);
            assert_eq!(rebuilt.values(), &ValueType::Boolean);
            assert_eq!(rebuilt.bound(), Some(bound));
        }
    }

    #[trace("TC-473", "FR-357-AC-20")]
    #[test]
    fn numeric_map_comparison_uses_original_bounds_and_direct_stops() {
        let low = crate::exact_fixture::integer("170141183460469231731687303715884105728");
        let high = crate::exact_fixture::integer("680564733841876926926749214863536422913");
        let interval = crate::exact_fixture::interval(low, high).unwrap();
        let actual = ValueType::Int(crate::exact_fixture::copy_interval(&interval));
        let expected = ValueType::Int(interval);
        let requested: CheckedNodeId = serde_json::from_value(serde_json::json!({
            "package":"exact-test", "path":["map"], "ordinal":0,
        }))
        .expect("node");
        let scope = crate::exact_fixture::bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
        let mut budget = ProjectionBudget::new(&scope, &storage);
        assert_eq!(
            compare_source_collection_value(
                &expected,
                &actual,
                &requested,
                &requested,
                &mut budget
            ),
            Ok(true)
        );
        assert_eq!(storage.live(), 0);
        let mut limits = *scope.limits();
        limits.integer_bits = 128;
        let short = filament_exact::Bounds::new(limits, filament_exact::Cancel::new());
        let mut budget = ProjectionBudget::new(&short, &storage);
        let error = compare_source_collection_value(
            &expected,
            &actual,
            &requested,
            &requested,
            &mut budget,
        )
        .unwrap_err();
        assert!(matches!(
            error.stop,
            Some(filament_exact::Stop::ValueLimit {
                limit: filament_exact::LimitKind::IntegerBits,
                bound: 128,
                ..
            })
        ));
        short
            .cancel()
            .cancel(filament_exact::CancelCause::Requested);
        let error = compare_source_collection_value(
            &expected,
            &actual,
            &requested,
            &requested,
            &mut budget,
        )
        .unwrap_err();
        assert_eq!(
            error.stop,
            Some(filament_exact::Stop::Cancelled {
                cause: filament_exact::CancelCause::Requested
            })
        );
    }

    fn id(path: &str) -> Value {
        json!({"package":"exact-test","path":[path],"ordinal":0})
    }

    #[trace("TC-473", "FR-352-AC-47")]
    #[test]
    fn bounded_projection_distinguishes_refusal_from_kernel_stop() {
        let package = fixture();
        let unknown: CheckedNodeId = serde_json::from_value(id("missing")).unwrap();
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let refusal = package
            .project_exact_type_bounded(
                &unknown,
                &SelectedExactIdentities::empty(),
                &bounds,
                &storage,
            )
            .expect_err("unknown node is a validation refusal");
        assert!(matches!(
            refusal,
            ExactTypeProjectionBoundedError::Refused(ExactTypeProjectionError {
                code: ExactTypeProjectionErrorCode::UnknownNode,
                ..
            })
        ));

        let requested: CheckedNodeId = serde_json::from_value(id("boolean")).unwrap();
        bounds
            .cancel()
            .cancel(filament_exact::CancelCause::Requested);
        let stop = package
            .project_exact_type_bounded(
                &requested,
                &SelectedExactIdentities::empty(),
                &bounds,
                &storage,
            )
            .expect_err("cancelled kernel bounds stop projection");
        assert_eq!(
            stop,
            ExactTypeProjectionBoundedError::Stopped(filament_exact::Stop::Cancelled {
                cause: filament_exact::CancelCause::Requested
            })
        );
    }

    #[test]
    fn bounded_projection_storage_stop_releases_temporary_leases() {
        let package = fixture();
        let requested: CheckedNodeId = serde_json::from_value(id("boolean")).unwrap();
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
        let stop = package
            .project_exact_type_bounded(
                &requested,
                &SelectedExactIdentities::empty(),
                &bounds,
                &storage,
            )
            .expect_err("diagnostic and result storage exceed the zero-byte owner");
        assert!(matches!(
            stop,
            ExactTypeProjectionBoundedError::Stopped(filament_exact::Stop::Physical(
                filament_exact::PhysicalStop::WorkspaceLimit { bound: 0, .. }
            ))
        ));
        assert_eq!(storage.live(), 0);
    }

    #[test]
    fn bounded_projection_refuses_semantic_type_cycles() {
        let package = fixture();
        let requested = checked_id("cycle-option");
        let result = package
            .project_exact_type_bounded(
                &requested,
                &SelectedExactIdentities::empty(),
                &crate::exact_fixture::bounds(),
                &crate::exact_fixture::storage(),
            )
            .expect_err("semantic cycles are refused without a visit counter");
        assert!(matches!(
            result,
            ExactTypeProjectionBoundedError::Refused(ExactTypeProjectionError {
                code: ExactTypeProjectionErrorCode::UnsupportedExactType,
                ..
            })
        ));
    }

    #[trace("TC-473", "FR-352-AC-47")]
    #[test]
    fn bounded_source_enum_join_distinguishes_refusal_from_kernel_stop() {
        let package = fixture();
        let declaration = SelectedEnumDeclarationRow::new(
            serde_json::from_value(id("boolean")).unwrap(),
            "test",
            "source",
            vec!["MissingEnum".into()],
            crate::exact_fixture::node_key(
                "source",
                vec![filament_exact::PathSegment::Text("MissingEnum".into())],
                0,
            )
            .unwrap(),
            crate::exact_fixture::enum_shape(false, []),
        );
        let row = SelectedSourceEnumRow {
            declaration,
            members: Vec::new(),
        };
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let refusal = SelectedExactIdentities::empty()
            .with_source_enum_rows_bounded(&package, [row], &bounds, &storage)
            .expect_err("a Boolean node cannot witness a source enum");
        assert!(matches!(
            refusal,
            ExactTypeProjectionBoundedError::Refused(ExactTypeProjectionError {
                code: ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                ..
            })
        ));

        bounds
            .cancel()
            .cancel(filament_exact::CancelCause::Requested);
        let stop = SelectedExactIdentities::empty()
            .with_source_enum_rows_bounded(&package, [], &bounds, &storage)
            .expect_err("cancelled kernel bounds stop the empty join");
        assert_eq!(
            stop,
            ExactTypeProjectionBoundedError::Stopped(filament_exact::Stop::Cancelled {
                cause: filament_exact::CancelCause::Requested
            })
        );
    }

    #[trace("TC-473", "FR-352-AC-47")]
    #[test]
    fn bounded_admitted_type_rows_propagate_kernel_stop() {
        let package = fixture();
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let selected = SelectedExactIdentities::empty()
            .with_admitted_type_rows_bounded(&package, &[], &[], &bounds, &storage)
            .expect("empty selected rows bind to the admitted package");
        assert_eq!(selected.declaration_rows().count(), 0);

        bounds
            .cancel()
            .cancel(filament_exact::CancelCause::Requested);
        let stop = SelectedExactIdentities::empty()
            .with_admitted_type_rows_bounded(&package, &[], &[], &bounds, &storage)
            .expect_err("cancelled kernel bounds stop the identity join");
        assert_eq!(
            stop,
            ExactTypeProjectionBoundedError::Stopped(filament_exact::Stop::Cancelled {
                cause: filament_exact::CancelCause::Requested
            })
        );
    }

    fn node(path: &str, tag: &str, form: &str, type_path: &str, body: Value) -> Value {
        json!({
            "node_id":id(path),
            "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":tag,"semantic_form":form,"semantic_type":id(type_path),
            "dependencies":[],"occurrences":[],"body":body,
        })
    }

    fn fixture() -> CheckedPackageV2 {
        let empty = json!({"term":"aggregate","members":[]});
        let map = |path: &str, key: &str| {
            node(
                path,
                "composite_type",
                "map",
                path,
                json!({
                    "term":"aggregate","members":[
                        {"term":"binding","name":"key","value":{"term":"reference","target":id(key)}},
                        {"term":"binding","name":"value","value":{"term":"reference","target":id("boolean")}}
                    ]
                }),
            )
        };
        let range = |path: &str, lower: &str, upper: &str| {
            node(
                path,
                "bounded_domain",
                "integer_range",
                "integer",
                json!({
                    "term":"aggregate","members":[
                        {"term":"binding","name":"min","value":{"term":"literal","type":id("integer"),"value_kind":"integer","value":lower}},
                        {"term":"binding","name":"max","value":{"term":"literal","type":id("integer"),"value_kind":"integer","value":upper}},
                    ]
                }),
            )
        };
        let wire: CheckedPackageWireV2 = super::super::test_support::private_wire(json!({
            "contract_version":"filament.checked-package/v2","name":"exact-test",
            "lock":{"sources":[],"edition":{"role":"edition","definition":{"authority":"test","identity":"edition"}},
                "profile_selections":[],"definition_selections":[],"required_features":[],"dependency_selections":[]},
            "semantic_graph":{"graph_version":"filament.checked-semantic-graph/v2","nodes":[
                node("boolean","scalar_type","boolean","boolean",empty.clone()),
                node("integer","scalar_type","integer","integer",empty.clone()),
                node("string","scalar_type","string","string",empty.clone()),
                node("bytes","scalar_type","bytes","bytes",empty.clone()),
                node("json_object","scalar_type","json_object","json_object",empty.clone()),
                map("bytes-map","bytes"),
                map("json-map","json_object"),
                node("sequence","composite_type","sequence","sequence",
                    json!({"term":"aggregate","members":[{"term":"reference","target":id("boolean")}]})
                ),
                node("uuid","scalar_type","uuid","uuid",empty.clone()),
                node("timestamp","scalar_type","timestamp","timestamp",empty.clone()),
                range("range1000","0","1000"),
                range("range3","0","3"),
                range("range9","0","9"),
                node("total","value","parameter","range1000",empty.clone()),
                node("tally","value","parameter","range3",empty.clone()),
                node("count","value","parameter","range9",empty.clone()),
                node("receipt","model","record_value_type","receipt",empty.clone()),
                node("alias","composite_type","alias","alias",empty),
                node("cycle-option","composite_type","option","cycle-option",
                    json!({"term":"aggregate","members":[{"term":"reference","target":id("cycle-map")}]})
                ),
                node("cycle-map","composite_type","map","cycle-map",
                    json!({"term":"aggregate","members":[
                        {"term":"binding","name":"key","value":{"term":"reference","target":id("integer")}},
                        {"term":"binding","name":"value","value":{"term":"reference","target":id("cycle-option")}}
                    ]})
                ),
            ]},
            "source_map":[],"capability_report":[],
            "diagnostics":{"catalog":{"authority":"test","identity":"diagnostics"},"entries":[]},
        }));
        let kinds = wire
            .semantic_graph
            .nodes
            .iter()
            .map(|node| {
                CheckedNodeKind::decode(
                    super::super::CheckedNodeTag::from_wire(&node.node_tag).expect("known tag"),
                    &node.semantic_form,
                )
                .expect("known form")
            })
            .collect();
        CheckedPackageV2 {
            use_location_roots: None,
            correlation: Default::default(),
            protocol_requirement_joins: crate::checked_package::v2::retained_vector(Vec::new()),
            schedulability_claim_index: crate::checked_package::v2::retained_vector(Vec::new()),
            body_rows: crate::checked_package::v2::retained_body_rows(&wire),
            slot_positions: crate::checked_package::v2::retained_slot_positions(&wire),
            monitor_plan_index: crate::checked_package::v2::retained_vector(Vec::new()),
            terminal_rows: std::sync::Arc::new(Vec::new()),
            probabilistic_claims: std::sync::Arc::new(Vec::new()),
            timed_model_roots: crate::checked_package::v2::retained_vector(Vec::new()),
            node_index: std::sync::Arc::new(super::super::retained_node_index(&wire)),
            structural_keys: crate::checked_package::v2::retained_vector(Vec::new()),
            slot_view: Default::default(),
            source_index: std::sync::Arc::new(super::super::retained_source_index(&wire)),
            lowering_facts: crate::checked_package::v2::retained_vector(Vec::new()),
            wire: std::sync::Arc::new(wire),
            kinds: std::sync::Arc::new(kinds),
            bytes: 1 << 20,
            models: std::sync::Arc::new(RetainedModels::default()),
            selected_documents: std::sync::Arc::new(Vec::new()),
            direct_dependencies: Vec::new(),
            closure_index: Default::default(),
            catalog: crate::checked_package::v2::operation_catalog::owned_operation_catalog(),
            admission_binding: Default::default(),
        }
        .retain_original_admission()
    }

    fn checked_id(path: &str) -> CheckedNodeId {
        serde_json::from_value(id(path)).expect("fixture identity")
    }

    #[test]
    #[trace("TC-473", "FR-357-AC-24")]
    fn byte_and_json_map_keys_keep_their_original_domains() {
        let package = fixture();
        let identities = SelectedExactIdentities::empty();
        let bounds = crate::exact_fixture::bounds();
        let storage = crate::exact_fixture::storage();
        for (path, key_node, expected, wrong) in [
            (
                "bytes-map",
                "bytes",
                ValueType::Bytes,
                ValueType::JsonObject,
            ),
            (
                "json-map",
                "json_object",
                ValueType::JsonObject,
                ValueType::Bytes,
            ),
        ] {
            let map_node = checked_id(path);
            let projection = package
                .project_exact_type_bounded(&map_node, &identities, &bounds, &storage)
                .expect("the original map key projects");
            let ValueType::Map(map) = projection.value_type() else {
                panic!("projected map type");
            };
            assert_eq!(map.key(), &expected);
            assert_eq!(map.values(), &ValueType::Boolean);
            assert_eq!(map.bound(), None);

            let row = |key| SelectedSourceCollectionRow {
                structural_node: map_node.clone(),
                base_node: map_node.clone(),
                key_node: Some(checked_id(key_node)),
                element_node: checked_id("boolean"),
                value_type: crate::exact_fixture::map(
                    MapType::new(key, ValueType::Boolean, None).expect("leaf key"),
                )
                .into(),
            };
            identities
                .with_source_collection_rows_bounded(&package, [row(expected)], &bounds, &storage)
                .expect("the matching row joins");
            let wrong = identities.with_source_collection_rows_bounded(
                &package,
                [row(wrong)],
                &bounds,
                &storage,
            );
            assert!(matches!(
                wrong,
                Err(ExactTypeProjectionBoundedError::Refused(
                    ExactTypeProjectionError {
                        code: ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                        ..
                    }
                ))
            ));
        }
    }

    #[test]
    fn missing_collection_element_precedes_an_extra_key_on_a_non_map_row() {
        let package = fixture();
        let identities = SelectedExactIdentities::empty();
        let bounds = crate::exact_fixture::bounds();
        let storage = crate::exact_fixture::storage();
        let sequence = checked_id("sequence");
        let row = SelectedSourceCollectionRow {
            structural_node: sequence.clone(),
            base_node: sequence.clone(),
            key_node: Some(checked_id("bytes")),
            element_node: checked_id("missing-element"),
            value_type: crate::exact_fixture::collection(CollectionType::new(
                CollectionKind::Sequence,
                ValueType::Boolean,
                None,
            ))
            .into(),
        };
        let error = identities
            .with_source_collection_rows_bounded(&package, [row], &bounds, &storage)
            .expect_err("the missing element keeps its original Exact refusal precedence");
        assert!(matches!(
            error,
            ExactTypeProjectionBoundedError::Refused(ExactTypeProjectionError {
                code: ExactTypeProjectionErrorCode::UnknownNode,
                ..
            })
        ));
    }

    #[test]
    fn scalar_and_inclusive_range_projection() {
        let package = fixture();
        let identities = SelectedExactIdentities::empty();
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        for (path, expected) in [
            ("boolean", ValueType::Boolean),
            ("integer", ValueType::Integer),
            ("string", ValueType::String),
            ("uuid", ValueType::Uuid),
            ("timestamp", ValueType::Timestamp),
        ] {
            let projected = package
                .project_exact_type_bounded(&checked_id(path), &identities, &bounds, &storage)
                .expect("scalar");
            assert_eq!(projected.value_type(), &expected, "{path}");
        }
        for (path, upper) in [("total", 1000_i64), ("tally", 3), ("count", 9)] {
            let projected = package
                .project_exact_type_bounded(&checked_id(path), &identities, &bounds, &storage)
                .expect("range");
            let expected = ValueType::Int(
                crate::exact_fixture::interval(Integer::from(0_i64), Integer::from(upper))
                    .expect("ordered"),
            );
            assert_eq!(projected.value_type(), &expected, "{path}");
        }
    }

    #[test]
    fn unknown_foreign_unsupported_refusals_are_distinct() {
        let package = fixture();
        let identities = SelectedExactIdentities::empty();
        let bounds = crate::exact_fixture::bounds();
        let storage = StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let refusal = |id: CheckedNodeId| {
            package
                .project_exact_type_bounded(&id, &identities, &bounds, &storage)
                .expect_err("refused")
        };
        let mut changed = checked_id("boolean");
        changed.ordinal = 1;
        assert!(matches!(
            refusal(changed),
            ExactTypeProjectionBoundedError::Refused(ExactTypeProjectionError {
                code: ExactTypeProjectionErrorCode::UnknownNode,
                ..
            })
        ));
        assert!(matches!(
            refusal(checked_id("different-path")),
            ExactTypeProjectionBoundedError::Refused(ExactTypeProjectionError {
                code: ExactTypeProjectionErrorCode::UnknownNode,
                ..
            })
        ));
        let mut foreign = checked_id("boolean");
        foreign.package = "another-package".into();
        assert!(matches!(
            refusal(foreign),
            ExactTypeProjectionBoundedError::Refused(ExactTypeProjectionError {
                code: ExactTypeProjectionErrorCode::ForeignNode,
                ..
            })
        ));
        assert!(matches!(
            refusal(checked_id("alias")),
            ExactTypeProjectionBoundedError::Refused(ExactTypeProjectionError {
                code: ExactTypeProjectionErrorCode::UnsupportedExactType,
                ..
            })
        ));
        assert!(matches!(
            refusal(checked_id("receipt")),
            ExactTypeProjectionBoundedError::Refused(ExactTypeProjectionError {
                code: ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration,
                ..
            })
        ));
        assert_eq!(
            package.project_exact_type_bounded(
                &checked_id("total"),
                &identities,
                &bounds,
                &storage,
            ),
            package.clone().project_exact_type_bounded(
                &checked_id("total"),
                &identities,
                &bounds,
                &storage,
            )
        );
    }
}
