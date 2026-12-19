//! FR-322 "Model-owned members" and "Reference conformance" (FSpec STD-100,
//! STD-101, STD-102): a `field` or `operation` member whose declaring node is
//! a model declaration node resolves through the domain package the lock
//! selects, because that node's body is `aggregate{[]}` and names no member.
//!
//! The four steps, as this module implements them:
//!
//! 1. **Selection evidence** ([`admit_selection`]). Each `model_root` owner's
//!    identity selects one document, looked up by identity in the caller's
//!    evidence; its own identity is compared with the selected one
//!    (selections bind by identity; no version is read), and its
//!    declarations read ([`read_semantic_ir`]).
//! 2. **Owner recovery** ([`ModelOwners::recover`]). Every object type, record
//!    value type and relationship declaration of each admitted document has its
//!    `ModelDeclarationNode` key recomputed; a declaring node's owner is the
//!    declaration whose key, tag and form all equal the node's, and the node's
//!    fixed members (`semantic_type` is itself, no `declaration`, no
//!    `recursion_group`, an empty body) must hold. An event type is recovered
//!    for an event field projection alone
//!    ([`ModelOwners::recover_event_type`]).
//! 3. **Resolution** ([`DomainModel::resolve`]), charged to the reader's
//!    `work` limit at the selection's row ([`Budget`]): an operation by
//!    every ancestor edge, member and redefinition pair it walks, a field by
//!    one unit per entry of the field table built once at admission
//!    (`model_fields`). The member name resolves among the declaring type's
//!    exposed effective members, own and inherited, less every member a
//!    redefinition hides and every redefining member of a less derived owner
//!    (the most-derived-redefiner rule).
//! 4. **Member type** ([`DomainModel::slot_type`]). The element-type,
//!    multiplicity and presence tables give a [`MemberType`], whose node key
//!    ([`MemberType::node_key`]) is the structural key FSL FR-092 and FR-094
//!    give that type (an owned declaration key for a record), so an application's
//!    `result_type` or argument type is compared by key.
//!
//! Scope. [`read_semantic_ir`] reads the declarations these steps consult:
//! object types, processes, state machines, persistence interfaces,
//! record value types, variant types, systems interfaces,
//! integer value types and relationship declarations, with their cases,
//! fields, operations, supertypes and member redefinitions, and event types
//! with their fields and supertypes. A type of any
//! other FR-208 meaning is recorded as declared,
//! so a `typeRef` naming it resolves to a declaration with no element type,
//! but its own body is not read. Field and operation `redefines` references
//! contribute to the effective-member resolution.

use super::model_fields::{
    DeclarationIndex, DeclaredNode, FieldTables, RecordBinderTypes, Selected,
};
use super::{
    BudgetStop, CheckedNodeOwner, CheckedNodeTag, CheckedSemanticNodeV2, CheckedTerm,
    NativeJoinBudget, NativeJoinChargeKind, NativeJoinLocus, NativeJoinLocusSource,
    PackageReadResource, PackageReadStage, ValidationFailure, WorkMeter,
};
use crate::checked_package::evidence::CheckedPackageEvidence;
use crate::checked_package::shared::{
    CheckedNodeId, CheckedNodePathSegment, CheckedPackageRefusalCause, CheckedPackageRefusalCode,
    JsonPointer,
};
use ix_trace_rs::implements;
use ix_trace_rs::string_edge;
use serde::Deserialize;

/// The fixed declaration body shape in raw intake and admitted typed nodes.
pub(super) trait EmptyAggregateBody {
    fn is_empty_aggregate(&self) -> bool;
}

impl EmptyAggregateBody for CheckedTerm {
    fn is_empty_aggregate(&self) -> bool {
        matches!(self, Self::Aggregate { members, .. } if members.is_empty())
    }
}

impl EmptyAggregateBody for super::CheckedJson {
    fn is_empty_aggregate(&self) -> bool {
        matches!(
            super::TermNode::of(self).view(),
            Some(super::TermView::Aggregate { members }) if members.len() == 0
        )
    }
}

/// The form of the graph-stage requests of the model checks: the tag of the
/// selected package's `model_root` node.
const MODEL: &str = "model";
use std::sync::Arc;

pub(super) type UnitRefs = Arc<SortedMap<Box<str>, CheckedNodeId>>;
pub(super) const DURATION_RESOLVED_PREFIX: &str = "ix://filament/resolved-duration/";

mod charged;
mod derive;
mod document;
mod intake_origin;
mod map_types;
mod option_types;
mod view;
pub(super) use charged::{
    arc_bytes, arc_str_bytes, checked_member_type_bytes, field_decl_bytes, node_id_bytes,
    relationship_decl_bytes, SortedMap, SortedSet,
};
use intake_origin::{retained_origin, IntakeDeclarationOrigin, OriginView};
use view::{List, View};

const NATIVE_PREFIX: &str = "ix://filament/native/";

/// FR-208 meaning ids, as the constructs table of a Semantic IR document
/// binds them.
mod meaning {
    /// Every FR-208 meaning accepted by the selected Semantic IR document.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(super) enum Kind {
        SequenceType,
        MapType,
        OptionType,
        ReferenceType,
        ObjectType,
        ValueType,
        RecordValueType,
        TupleValueType,
        VariantType,
        EventType,
        StateMachine,
        Process,
        PersistenceInterface,
        Namespace,
        Population,
        SystemsPart,
        SystemsPort,
        SystemsInterface,
        SystemsConnection,
        SystemsAllocation,
    }

    impl Kind {
        #[ix_trace_rs::string_edge]
        pub(super) fn from_wire(value: &str) -> Option<Self> {
            match value {
                "filament.meaning.model.object-type/v1" => Some(Self::ObjectType),
                "filament.meaning.model.value-type/v1" => Some(Self::ValueType),
                "filament.meaning.model.record-value-type/v1" => Some(Self::RecordValueType),
                "filament.meaning.model.tuple-value-type/v1" => Some(Self::TupleValueType),
                "filament.meaning.model.variant-type/v1" => Some(Self::VariantType),
                "filament.meaning.model.event-type/v1" => Some(Self::EventType),
                "filament.meaning.model.state-machine/v1" => Some(Self::StateMachine),
                "filament.meaning.model.process/v1" => Some(Self::Process),
                "filament.meaning.model.persistence-interface/v1" => {
                    Some(Self::PersistenceInterface)
                }
                "filament.meaning.model.namespace/v1" => Some(Self::Namespace),
                "filament.meaning.model.population/v1" => Some(Self::Population),
                "filament.meaning.systems.part/v1" => Some(Self::SystemsPart),
                "filament.meaning.systems.port/v1" => Some(Self::SystemsPort),
                "filament.meaning.systems.interface/v1" => Some(Self::SystemsInterface),
                "filament.meaning.systems.connection/v1" => Some(Self::SystemsConnection),
                "filament.meaning.systems.allocation/v1" => Some(Self::SystemsAllocation),
                _ => None,
            }
        }
    }
}

/// A refusal one of the four steps determined, before the caller locates it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ModelRefusal {
    pub(super) code: CheckedPackageRefusalCode,
    pub(super) cause: CheckedPackageRefusalCause,
}

impl ModelRefusal {
    const fn new(code: CheckedPackageRefusalCode, cause: CheckedPackageRefusalCause) -> Self {
        Self { code, cause }
    }

    /// `ill_typed`/`operator-ineligible`.
    pub(super) const fn ineligible() -> Self {
        Self::new(
            CheckedPackageRefusalCode::IllTyped,
            CheckedPackageRefusalCause::OperatorIneligible,
        )
    }

    /// `missing_declaration`/`missing-selection`.
    pub(super) const fn unselected() -> Self {
        Self::new(
            CheckedPackageRefusalCode::MissingDeclaration,
            CheckedPackageRefusalCause::MissingSelection,
        )
    }

    /// `invalid_model_binding`/`malformed-declaration`.
    pub(super) const fn malformed() -> Self {
        Self::new(
            CheckedPackageRefusalCode::InvalidModelBinding,
            CheckedPackageRefusalCause::MalformedDeclaration,
        )
    }

    /// `missing_declaration`/`missing-name`.
    pub(super) const fn missing_name() -> Self {
        Self::new(
            CheckedPackageRefusalCode::MissingDeclaration,
            CheckedPackageRefusalCause::MissingName,
        )
    }

    /// `ambiguous_declaration`/`ambiguous-name`.
    pub(super) const fn ambiguous() -> Self {
        Self::new(
            CheckedPackageRefusalCode::AmbiguousDeclaration,
            CheckedPackageRefusalCause::AmbiguousName,
        )
    }
}

/// `{lower, upper, ordered, unique}`; `upper` is `None` when unbounded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Multiplicity {
    pub(super) lower: u64,
    pub(super) upper: Option<u64>,
    pub(super) ordered: bool,
    pub(super) unique: bool,
}

/// A declared `typeRef` with its multiplicity: a field, parameter or result.
#[derive(Clone, Debug, Eq, PartialEq)]
#[implements("FR-040-AC-40", "FSpec-FR-154-AC-52")]
pub(super) struct TypedSlot {
    /// The declared `name`, when the slot's member carries one: an
    /// operation parameter's name, which FR-346 compares with a frame entry's
    /// `parameters`.
    pub(super) name: Option<Box<str>>,
    /// Operation-parameter presence; fields carry presence on `FieldDecl`.
    pub(super) optional: bool,
    pub(super) type_ref: Option<SelectedTypeRef>,
    /// The bounds of the decimal policy the slot itself carries on a
    /// `typeRef` of the native `Decimal` (FR-322-AC-478): the type of its
    /// element in place of the `typeRef`'s, which has none.
    pub(super) decimal: Option<DecimalBounds>,
    pub(super) multiplicity: Multiplicity,
}

/// The shape of an admitted type name.
enum Admitted<'a> {
    Native,
    Unit(&'a str),
    Declared(&'a str),
    Map(&'a str, &'a str),
}

/// A type reference classified while the selected model document is admitted.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum SelectedTypeRef {
    Native(NativeTypeRef),
    Unit(Box<str>),
    Declared(Box<str>),
    /// A map's value type; retained for timed clock-place resolution.
    Map(Box<str>, Box<str>),
}

/// A core value definition selected by an admitted model document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum SelectedTypeDefinition {
    Sequence(SelectedTypeRef),
    Map(SelectedMap),
    Option(SelectedTypeRef),
    Reference(SelectedTypeRef),
}

/// A package map type's entry-count bound: `upper` is `None` when unbounded,
/// which only a `lower` of 0 declares.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct MapBound {
    pub(super) lower: u64,
    pub(super) upper: Option<u64>,
}

/// A package map type: its scalar key type, value type and bound (FR-154).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SelectedMap {
    /// The key type, after its alias chain.
    pub(super) keys: SelectedTypeRef,
    /// The key reference as authored; a rendering spells it, not the resolved key.
    pub(super) keys_name: Box<str>,
    pub(super) values: SelectedTypeRef,
    pub(super) bound: MapBound,
}

#[derive(Clone, Copy)]
enum SelectedValueLayer {
    Sequence,
    Map,
    Option,
}

/// The closed native names accepted by the selected model grammar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum NativeTypeRef {
    Boolean,
    Integer,
    Rational,
    Decimal,
    Float32,
    Float64,
    Text,
    String,
    Uuid,
    Timestamp,
    Bytes,
    JsonObject,
    Duration,
    Clock,
}

/// A name in the native namespace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum NativeName {
    /// One of the closed native names.
    Known(NativeTypeRef),
    /// A name the selected model grammar lacks.
    Unknown,
}

impl NativeName {
    /// The native-namespace name `identity` spells; `None` outside it.
    #[string_edge]
    pub(super) fn from_identity(identity: &str) -> Option<Self> {
        let name = identity.strip_prefix(NATIVE_PREFIX)?;
        Some(NativeTypeRef::from_name(name).map_or(Self::Unknown, Self::Known))
    }
}

/// How a type definition names another type.
#[derive(Clone, Copy)]
enum NativeNaming {
    /// An `alias` row.
    Alias,
    /// A value type bound by `target` to the native namespace.
    Bound(NativeName),
}

impl SelectedTypeRef {
    #[string_edge]
    fn from_admitted_name(name: &str) -> Option<Self> {
        if let Some(inner) = name.strip_prefix("Map<").and_then(|s| s.strip_suffix('>')) {
            let (key, value) = inner.split_once(", ")?;
            if key.is_empty() || value.is_empty() || value.contains(',') {
                return None;
            }
            return Some(Self::Map(key.into(), value.into()));
        }
        if let Some(unit) = name.strip_prefix("ix://filament/unit/") {
            return (!unit.is_empty()).then(|| Self::Unit(name.into()));
        }
        if let Some(native) = name.strip_prefix(NATIVE_PREFIX) {
            return NativeTypeRef::from_name(native).map(Self::Native);
        }
        if name.is_empty() {
            None
        } else {
            Some(Self::Declared(name.into()))
        }
    }
}

impl SelectedTypeRef {
    /// [`Self::from_admitted_name`] with the owned text requested first.
    fn charged(name: &str, budget: &mut Budget<'_, '_>) -> Result<Option<Self>, ValidationFailure> {
        let owned = match Self::admit(name) {
            None => return Ok(None),
            Some(Admitted::Native) => 0,
            Some(Admitted::Unit(_) | Admitted::Declared(_)) => name.len(),
            Some(Admitted::Map(key, value)) => key.len() + value.len(),
        };
        budget.request(owned, "declarations")?;
        Ok(Self::from_admitted_name(name))
    }

    /// The shape of an admitted type name, without owning any of it.
    #[ix_trace_rs::string_edge]
    fn admit(name: &str) -> Option<Admitted<'_>> {
        if let Some(inner) = name.strip_prefix("Map<").and_then(|s| s.strip_suffix('>')) {
            let (key, value) = inner.split_once(", ")?;
            if key.is_empty() || value.is_empty() || value.contains(',') {
                return None;
            }
            return Some(Admitted::Map(key, value));
        }
        if let Some(unit) = name.strip_prefix("ix://filament/unit/") {
            return (!unit.is_empty()).then_some(Admitted::Unit(name));
        }
        if let Some(native) = name.strip_prefix(NATIVE_PREFIX) {
            return NativeTypeRef::from_name(native).map(|_| Admitted::Native);
        }
        if name.is_empty() {
            None
        } else {
            Some(Admitted::Declared(name))
        }
    }

    /// Whether an admitted type name is a unit reference, which owns nothing.
    #[ix_trace_rs::string_edge]
    fn is_unit_name(name: &str) -> bool {
        name.strip_prefix("Map<")
            .and_then(|s| s.strip_suffix('>'))
            .is_none()
            && name
                .strip_prefix("ix://filament/unit/")
                .is_some_and(|unit| !unit.is_empty())
    }
}

/// Whether `text` is the canonical decimal spelling of `number`.
fn decimal_text_is(number: i64, text: &str) -> bool {
    use std::fmt::Write as _;
    struct Compare<'t>(&'t str);
    impl std::fmt::Write for Compare<'_> {
        fn write_str(&mut self, part: &str) -> std::fmt::Result {
            self.0 = self.0.strip_prefix(part).ok_or(std::fmt::Error)?;
            Ok(())
        }
    }
    let mut remaining = Compare(text);
    write!(remaining, "{number}").is_ok() && remaining.0.is_empty()
}

impl NativeTypeRef {
    #[string_edge]
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Boolean" => Self::Boolean,
            "Integer" => Self::Integer,
            "Rational" => Self::Rational,
            "Decimal" => Self::Decimal,
            "Float32" => Self::Float32,
            "Float64" => Self::Float64,
            "Text" => Self::Text,
            "String" => Self::String,
            "UUID" => Self::Uuid,
            "Timestamp" => Self::Timestamp,
            "Bytes" => Self::Bytes,
            "JsonObject" => Self::JsonObject,
            "Duration" => Self::Duration,
            "Clock" => Self::Clock,
            _ => return None,
        })
    }
}

/// One field member record.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct FieldDecl {
    /// IR node identity, `<owner>/<name>`.
    pub(super) identity: Box<str>,
    pub(super) slot: TypedSlot,
    /// Presence `optional`.
    pub(super) optional: bool,
    /// The IR node identity of the member this one redefines.
    pub(super) redefines: Option<Box<str>>,
}

/// Original selected-model text coordinates for one Filament contract entry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ImportedOperationSource {
    pub(super) position: u64,
    pub(super) clause: Box<str>,
    pub(super) bytes: u64,
}

/// One operation member record.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct OperationDecl {
    /// IR node identity, `<owner>/<name>`.
    pub(super) identity: Box<str>,
    pub(super) parameters: Vec<TypedSlot>,
    pub(super) result: Option<TypedSlot>,
    /// The admitted selected document's declared frame, before carrier comparison.
    pub(super) frame: SourceOperationFrame,
    /// The IR node identity of the member this one redefines.
    pub(super) redefines: Option<Box<str>>,
    /// Original pre-list positions whose clause language is Filament.
    pub(super) imported_preconditions: Vec<ImportedOperationSource>,
    /// Original post-list positions whose clause language is Filament.
    pub(super) imported_postconditions: Vec<ImportedOperationSource>,
}

/// Shallow Semantic IR operation-frame members; absent arrays mean empty effects.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct SourceOperationFrame {
    #[serde(default)]
    pub(super) modifies: Vec<Box<str>>,
    #[serde(default)]
    pub(super) creates: Vec<Box<str>>,
    #[serde(default)]
    pub(super) deletes: Vec<Box<str>>,
    #[serde(default)]
    pub(super) modifies_receiver: Vec<Box<str>>,
    #[serde(default)]
    pub(super) deletes_receiver: bool,
    #[serde(default)]
    pub(super) deletes_parameters: Vec<Box<str>>,
}

/// One object, record value type, event type or systems interface declaration.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct FieldBearingTypeDecl {
    /// Whether it carries `interfaceFeatures` (a systems interface).
    pub(super) interface: bool,
    /// Whether this declaration can occur only as a supertype of an object.
    pub(super) is_abstract: bool,
    pub(super) supertypes: Vec<Box<str>>,
    pub(super) fields: Vec<FieldDecl>,
    pub(super) operations: Vec<OperationDecl>,
}

/// One end of a selected relationship, including its authored role.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct RelationshipEnd {
    pub(super) role: Option<Box<str>>,
    pub(super) type_ref: Box<str>,
    pub(super) multiplicity: Multiplicity,
}

/// An FCD relationship nested under its source object type.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct RelationshipDecl {
    pub(super) source: RelationshipEnd,
    pub(super) target: RelationshipEnd,
    pub(super) direction: RelationshipDirection,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RelationshipDirection {
    SourceToTarget,
    TargetToSource,
    Bidirectional,
    Undirected,
}

impl RelationshipDirection {
    #[string_edge]
    fn from_wire(text: &str) -> Option<Self> {
        match text {
            "source-to-target" => Some(Self::SourceToTarget),
            "target-to-source" => Some(Self::TargetToSource),
            "bidirectional" => Some(Self::Bidirectional),
            "undirected" => Some(Self::Undirected),
            _ => None,
        }
    }

    pub(super) fn admits(self, forward: bool) -> bool {
        matches!(self, Self::Bidirectional | Self::Undirected)
            || (forward && self == Self::SourceToTarget)
            || (!forward && self == Self::TargetToSource)
    }
}

/// The ends a named role selects on a relationship.
#[derive(Clone, Copy, Debug)]
pub(super) struct SelectedEnds<'a> {
    /// The end carrying the named role.
    pub(super) receiver: &'a RelationshipEnd,
    /// The other end.
    pub(super) destination: &'a RelationshipEnd,
    /// Whether the named role is the source end's.
    pub(super) forward: bool,
}

/// Why a role name selects no single end.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum EndSelectionError {
    /// No end carries the role.
    MissingName,
    /// Both ends carry the role.
    Ambiguous,
}

impl RelationshipDecl {
    /// The `(receiver, destination)` ends of a traversal: forward reads from
    /// the source end to the target end, inverse the other way.
    pub(super) fn ends(&self, forward: bool) -> (&RelationshipEnd, &RelationshipEnd) {
        if forward {
            (&self.source, &self.target)
        } else {
            (&self.target, &self.source)
        }
    }

    /// The one role-to-end rule of admission and of the typed accessor: the end
    /// whose authored role equals `name` is the receiver (forward when it is
    /// the source end) and the other end is the destination.
    pub(super) fn select_ends(&self, name: &str) -> Result<SelectedEnds<'_>, EndSelectionError> {
        let forward = match (
            self.source.role.as_deref() == Some(name),
            self.target.role.as_deref() == Some(name),
        ) {
            (true, false) => true,
            (false, true) => false,
            (false, false) => return Err(EndSelectionError::MissingName),
            (true, true) => return Err(EndSelectionError::Ambiguous),
        };
        let (receiver, destination) = self.ends(forward);
        Ok(SelectedEnds {
            receiver,
            destination,
            forward,
        })
    }

    /// FR-152's single destination-multiplicity derivation for a named end.
    pub(super) fn navigation_type(
        &self,
        forward: bool,
        destination_id: CheckedNodeId,
    ) -> Result<MemberType, ModelRefusal> {
        let multiplicity = self.ends(forward).1.multiplicity;
        let Some(upper) = multiplicity.upper else {
            return Err(ModelRefusal::new(
                CheckedPackageRefusalCode::UnsupportedConstruct,
                CheckedPackageRefusalCause::ExpressionForm,
            ));
        };
        if multiplicity.ordered {
            return Err(ModelRefusal::new(
                CheckedPackageRefusalCode::UnsupportedConstruct,
                CheckedPackageRefusalCause::ExpressionForm,
            ));
        }
        let reference = MemberType::Reference(destination_id);
        match (multiplicity.lower, upper) {
            (1, 1) => Ok(reference),
            (0, 1) => Ok(MemberType::Option(Box::new(reference))),
            (lower, upper) => Ok(MemberType::Collection {
                kind: CollectionKind::of(false, multiplicity.unique),
                element: Box::new(reference),
                bounds: Some((lower, upper)),
            }),
        }
    }
}

/// An integer value type bound as `Int[lo, hi]`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct IntegerBounds {
    pub(super) lower: i128,
    pub(super) upper: i128,
}

/// A selected `Text[min, max; profile]` value type.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct TextBounds {
    pub(super) lower: u64,
    pub(super) upper: u64,
    pub(super) profile: Box<str>,
}

/// Exact limits of a selected `Rational[n1, n2; d1, d2]`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct RationalBounds {
    pub(super) numerator_min: i128,
    pub(super) numerator_max: i128,
    pub(super) denominator_min: i128,
    pub(super) denominator_max: i128,
}

/// Exact limits of a selected `Decimal[lo, hi; s1, s2; exact]`: coefficient
/// bounds and the scale range (FR-322 step 4, "decimal subject").
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct DecimalBounds {
    pub(super) coefficient_min: i128,
    pub(super) coefficient_max: i128,
    pub(super) scale_min: i128,
    pub(super) scale_max: i128,
}

impl DecimalBounds {
    /// The exact `Decimal[lo, hi; s1, s2; exact]` these bounds declare, or
    /// `None` when a scale is negative or past what an exact decimal holds, or
    /// a lower bound exceeds its upper.
    pub(super) fn exact_type(
        &self,
        bounds: &filament_exact::Bounds,
        storage: &filament_exact::StorageBudget,
    ) -> Result<Option<filament_exact::DecimalType>, filament_exact::Stop> {
        let (Ok(min_scale), Ok(max_scale)) =
            (u64::try_from(self.scale_min), u64::try_from(self.scale_max))
        else {
            return Ok(None);
        };
        Ok(filament_exact::DecimalType::from_bounds(
            filament_exact::Integer::from(self.coefficient_min),
            filament_exact::Integer::from(self.coefficient_max),
            min_scale,
            max_scale,
            filament_exact::RoundingMode::Exact,
            bounds,
            storage,
        )?
        .ok())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum ValueBounds {
    Integer(IntegerBounds),
    Decimal(DecimalBounds),
    Rational(RationalBounds, Option<CheckedNodeId>),
    Text(TextBounds),
}

/// The declarations of one admitted domain package document that FR-322's
/// model-owned member rule consults.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct DomainModel {
    pub(super) identity: Box<str>,
    /// The package containing the anonymous member type nodes read here.
    pub(super) checked_package: std::sync::Arc<str>,
    /// Node position of this package's `model_root`.
    pub(super) root: usize,
    /// The reader's byte limit for declarations selected from this model.
    pub(super) bytes: u64,
    /// Object types and systems interfaces, by IR node identity.
    pub(super) object_types: SortedMap<Box<str>, FieldBearingTypeDecl>,
    /// State machine declarations share field and operation parsing with object types.
    pub(super) state_machines: SortedSet<Box<str>>,
    /// Process declarations share field and operation parsing with object types.
    pub(super) processes: SortedSet<Box<str>>,
    /// Persistence-interface declarations have a selected owner key.
    pub(super) persistence_interfaces: SortedSet<Box<str>>,
    /// Canonical admitted persistence operation declarations, separate from object types.
    pub(super) persistence_operations: SortedMap<Box<str>, FieldBearingTypeDecl>,
    /// Record value types, with their own and inherited fields.
    pub(super) record_types: SortedMap<Box<str>, FieldBearingTypeDecl>,
    /// Event type declarations, with their own and inherited fields. They
    /// hold no [`ModelOwners`] row.
    pub(super) event_types: SortedMap<Box<str>, FieldBearingTypeDecl>,
    /// Ordered positions of each selected tuple value type.
    pub(super) tuple_types: SortedMap<Box<str>, Vec<SelectedTypeRef>>,
    /// Value types by IR node identity; `None` for an unmapped value type.
    pub(super) value_types: SortedMap<Box<str>, Option<ValueBounds>>,
    /// The value types whose `scalar` is `float32` or `float64`: they have no
    /// member type (`value_types` holds `None`), but FR-726 must still see
    /// the IEEE leaf.
    ieee_value_types: SortedSet<Box<str>>,
    /// Core Semantic IR aliases, resolved before model member type mapping.
    aliases: SortedMap<Box<str>, Box<str>>,
    /// Exact semantic cases, original identities, and authored positions.
    pub(super) variant_types: SortedMap<Box<str>, SortedMap<Box<str>, SelectedVariantCase>>,
    /// Selected FCD dimension declarations by their exact identity.
    pub(super) dimensions: SortedMap<Box<str>, SelectedDimension>,
    /// Selected FCD unit declarations by their exact identity.
    pub(super) units: SortedMap<Box<str>, SelectedUnit>,
    /// Selected sequence, map, option and reference value definitions.
    pub(super) collection_types: SortedMap<Box<str>, SelectedTypeDefinition>,
    /// Checked-package unit `typeRef` to the exact admitted unit node ID.
    pub(super) unit_refs: UnitRefs,
    /// Whether this selection declares its own `s`; such a declaration
    /// prevents a Duration member from falling back to the source unit.
    own_seconds_declared: bool,
    /// Relationship declarations, by IR node identity.
    pub(super) relationships: SortedMap<Box<str>, RelationshipDecl>,
    /// Declared populations, by IR node identity in the selected document.
    pub(super) populations: SortedSet<Box<str>>,
    /// Object type identities covered by each selected population.
    pub(super) population_members: SortedMap<Box<str>, SortedSet<Box<str>>>,
    /// Systems connection declarations that also back relation nodes.
    pub(super) relation_nodes: SortedSet<Box<str>>,
    /// Types of every other FR-208 meaning, by IR node identity.
    other_types: SortedMap<Box<str>, meaning::Kind>,
    /// The field tables of [`Self::object_types`], empty until the lock stage
    /// builds them (`build_field_tables`).
    pub(super) fields: FieldTables,
}

/// One case retained from an admitted selected variant document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SelectedVariantCase {
    pub(super) identity: Box<str>,
    pub(super) position: usize,
    pub(super) payload: Option<SelectedTypeRef>,
}

/// An admitted FCD dimension, retained for its structural checked-node join.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SelectedDimension {
    pub(super) name: Box<str>,
    pub(super) base: bool,
    pub(super) terms: Vec<(Box<str>, Box<str>)>,
}

/// An admitted FCD unit, retained for its structural checked-node join.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SelectedUnit {
    pub(super) name: Box<str>,
    pub(super) dimension: Box<str>,
    pub(super) target: Option<Box<str>>,
    pub(super) scale: Box<str>,
    pub(super) offset: Box<str>,
}

/// A model declaration node's `(node_tag, semantic_form)`.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum DeclarationForm {
    ObjectType,
    StateMachine,
    Process,
    PersistenceInterface,
    RecordValueType,
    TupleValueType,
    VariantType,
    SystemsInterface,
    Relationship,
    Population,
}

impl DeclarationForm {
    pub(super) const fn tag(self) -> &'static str {
        match self {
            Self::ObjectType
            | Self::StateMachine
            | Self::Process
            | Self::PersistenceInterface
            | Self::RecordValueType
            | Self::TupleValueType
            | Self::VariantType
            | Self::SystemsInterface => "model",
            Self::Relationship | Self::Population => "relation",
        }
    }

    pub(super) const fn form(self) -> &'static str {
        match self {
            Self::ObjectType => "object_type",
            Self::StateMachine => "state_machine",
            Self::Process => "process",
            Self::PersistenceInterface => "persistence_interface",
            Self::RecordValueType => "record_value_type",
            Self::TupleValueType => "tuple_value_type",
            Self::VariantType => "variant_type",
            Self::SystemsInterface => "systems_interface",
            Self::Relationship => "relationship",
            Self::Population => "population",
        }
    }
}

/// The structural identity a selected model declaration must carry. The
/// owner join still checks this label against the actual graph node.
#[implements("FR-038-AC-655")]
pub(super) fn declaration_id(identity: &str, form: DeclarationForm, node: &str) -> CheckedNodeId {
    CheckedNodeId {
        package: identity.into(),
        path: vec![
            CheckedNodePathSegment::Name(form.tag().into()),
            CheckedNodePathSegment::Name(form.form().into()),
            CheckedNodePathSegment::Name(node.into()),
        ],
        ordinal: 0,
    }
}

#[implements("FR-038-AC-655")]
pub(super) fn declaration_id_in(
    identity: &str,
    form: DeclarationForm,
    node: &str,
    budget: &mut Budget<'_, '_>,
) -> Result<CheckedNodeId, ValidationFailure> {
    let mut path = budget.vec(3, "member_type")?;
    for text in [form.tag(), form.form(), node] {
        path.push(CheckedNodePathSegment::Name(
            budget.shared_text(text, "member_type")?,
        ));
    }
    Ok(CheckedNodeId {
        package: budget.shared_text(identity, "member_type")?,
        path,
        ordinal: 0,
    })
}

/// The last `/` segment of an IR node identity: a member's name.
pub(super) fn member_name(identity: &str) -> &str {
    identity.rsplit('/').next().unwrap_or(identity)
}

/// A collection form of FR-322 step 4's multiplicity table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CollectionKind {
    Set,
    Bag,
    Sequence,
    OrderedSet,
}

impl CollectionKind {
    pub(super) const fn of(ordered: bool, unique: bool) -> Self {
        match (ordered, unique) {
            (false, true) => Self::Set,
            (false, false) => Self::Bag,
            (true, false) => Self::Sequence,
            (true, true) => Self::OrderedSet,
        }
    }

    pub(super) const fn form(self) -> &'static str {
        match self {
            Self::Set => "set",
            Self::Bag => "bag",
            Self::Sequence => "sequence",
            Self::OrderedSet => "ordered_set",
        }
    }
}

/// Whether a type definition is a name for another type: an `alias`, or a
/// value type bound to a native by `target`, which is that native under its
/// own name exactly as an alias is (FSpec FR-154 "Value types bound to a
/// native by `target`").
fn names_a_native(row: View<'_>, meanings: &SortedMap<(&str, &str), &str>) -> Option<NativeNaming> {
    let kind = row.get("kind")?;
    if kind.as_str() == Some("alias") {
        return Some(NativeNaming::Alias);
    }
    let meaning = kind
        .get("module")
        .and_then(View::as_str)
        .zip(kind.get("name").and_then(View::as_str))
        .and_then(|key| meanings.get(&key).copied())
        .and_then(meaning::Kind::from_wire);
    if meaning != Some(meaning::Kind::ValueType) {
        return None;
    }
    row.get("target")
        .and_then(View::as_str)
        .and_then(NativeName::from_identity)
        .map(NativeNaming::Bound)
}

/// A member type FR-322 step 4 derives.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum MemberType {
    Boolean,
    Integer,
    Float32,
    Float64,
    String,
    Uuid,
    Timestamp,
    Bytes,
    JsonObject,
    /// The timed-model clock marker used by checked clock-place paths.
    Clock,
    /// `Reference<Clock>`, a data value naming one clock place (FSpec FR-154
    /// "Clock reference types").
    ClockReference,
    /// `Int[lo, hi]`.
    IntRange(IntegerBounds),
    /// `Rational[n1, n2; d1, d2]`.
    RationalRange(RationalBounds),
    /// `Decimal[lo, hi; s1, s2; exact]`.
    DecimalRange(DecimalBounds),
    /// `Quantity<u, Rational[n1, n2; d1, d2]>`.
    CarriedRational(RationalBounds, CheckedNodeId),
    /// `Text[min, max; profile]`.
    TextBounds(TextBounds),
    /// `Reference<O>`, over `O`'s model declaration node.
    Reference(CheckedNodeId),
    /// A value record, by its owner-bearing declaration node ID.
    Record(CheckedNodeId),
    /// A selected, self-typed model tuple declaration.
    Tuple(CheckedNodeId),
    /// A selected, self-typed model variant declaration.
    Variant(CheckedNodeId),
    /// `Quantity<u>`, by the checked unit's node ID.
    Quantity(CheckedNodeId),
    /// `Option<X>`.
    Option(Box<MemberType>),
    /// `K<E>`, or `K<E>[l, u]` when bounded.
    Collection {
        kind: CollectionKind,
        element: Box<MemberType>,
        bounds: Option<(u64, u64)>,
    },
}

/// The allocation hooks of the one structural-id derivation of a member type
/// ([`MemberType::node_id_in`]): every owned path, shared text, wrapper and shared-node
/// block is requested through these before it is allocated, so the reader's
/// work meter and the model-union join's [`NativeJoinBudget`] pay for the same
/// derivation instead of two copies of it.
pub(super) trait NodeAlloc {
    type Error;
    fn text(&mut self, text: &str, form: &'static str) -> Result<std::sync::Arc<str>, Self::Error>;
    fn vec<T>(&mut self, capacity: usize, form: &'static str) -> Result<Vec<T>, Self::Error>;
    fn request(&mut self, bytes: usize, form: &'static str) -> Result<(), Self::Error>;
    fn push<T>(
        &mut self,
        list: &mut Vec<T>,
        item: T,
        form: &'static str,
    ) -> Result<(), Self::Error>;
    fn clone_id(
        &mut self,
        id: &CheckedNodeId,
        form: &'static str,
    ) -> Result<CheckedNodeId, Self::Error>;
}

impl NodeAlloc for Budget<'_, '_> {
    type Error = ValidationFailure;
    fn text(&mut self, text: &str, form: &'static str) -> Result<std::sync::Arc<str>, Self::Error> {
        Budget::shared_text(self, text, form)
    }
    fn vec<T>(&mut self, capacity: usize, form: &'static str) -> Result<Vec<T>, Self::Error> {
        Budget::vec(self, capacity, form)
    }
    fn request(&mut self, bytes: usize, form: &'static str) -> Result<(), Self::Error> {
        Budget::request(self, bytes, form)
    }
    fn push<T>(
        &mut self,
        list: &mut Vec<T>,
        item: T,
        form: &'static str,
    ) -> Result<(), Self::Error> {
        Budget::push(self, list, item, form)
    }
    fn clone_id(
        &mut self,
        id: &CheckedNodeId,
        form: &'static str,
    ) -> Result<CheckedNodeId, Self::Error> {
        Budget::clone_id(self, id, form)
    }
}

impl MemberType {
    /// Whether a resolved member is a clock place without a data part.
    /// Options and collection layers preserve that property; clock references
    /// and declared data-part types remain value slots.
    #[implements("FR-040-AC-40", "FSpec-FR-341-AC-28")]
    pub(super) fn is_clock_only(
        &self,
        budget: &mut Budget<'_, '_>,
    ) -> Result<bool, ValidationFailure> {
        let mut current = self;
        loop {
            budget.charge_form(1, "member_type")?;
            match current {
                Self::Option(inner) | Self::Collection { element: inner, .. } => current = inner,
                Self::Clock => return Ok(true),
                _ => return Ok(false),
            }
        }
    }

    /// Builds the selected member type's structural identity, reserving every
    /// owned path, text, wrapper and shared-node block before construction.
    pub(super) fn node_id_in<A: NodeAlloc>(
        &self,
        package: &str,
        budget: &mut A,
    ) -> Result<Option<CheckedNodeId>, A::Error> {
        use CheckedNodePathSegment as S;
        fn name<A: NodeAlloc>(value: &str, b: &mut A) -> Result<S, A::Error> {
            Ok(S::Name(b.text(value, "member_type")?))
        }
        fn node<A: NodeAlloc>(id: CheckedNodeId, b: &mut A) -> Result<S, A::Error> {
            b.request(
                super::budgeted_read::arc_bytes::<CheckedNodeId>(),
                "member_type",
            )?;
            Ok(S::Node(std::sync::Arc::new(id)))
        }
        fn number<A: NodeAlloc>(value: i128, b: &mut A) -> Result<S, A::Error> {
            let mut digits = [0_u8; 40];
            let mut at = digits.len();
            let mut magnitude = value.unsigned_abs();
            loop {
                at -= 1;
                digits[at] = b'0' + (magnitude % 10) as u8;
                magnitude /= 10;
                if magnitude == 0 {
                    break;
                }
            }
            if value < 0 {
                at -= 1;
                digits[at] = b'-';
            }
            name(
                std::str::from_utf8(&digits[at..]).expect("decimal ASCII"),
                b,
            )
        }
        fn derived<A: NodeAlloc, const N: usize>(
            package: &str,
            tag: &str,
            form: &str,
            extra: [S; N],
            b: &mut A,
        ) -> Result<CheckedNodeId, A::Error> {
            let mut path = b.vec(N + 2, "member_type")?;
            path.push(name(tag, b)?);
            path.push(name(form, b)?);
            path.extend(extra);
            Ok(CheckedNodeId {
                package: b.text(package, "member_type")?,
                path,
                ordinal: 0,
            })
        }
        fn bounded<A: NodeAlloc, const N: usize>(
            package: &str,
            form: &str,
            lower: i128,
            upper: i128,
            tail: [S; N],
            b: &mut A,
        ) -> Result<CheckedNodeId, A::Error> {
            let integer = derived(package, "scalar_type", "integer", [], b)?;
            let mut path = b.vec(7 + N, "member_type")?;
            path.push(name("bounded_domain", b)?);
            path.push(name(form, b)?);
            path.push(name("min", b)?);
            path.push(node(integer, b)?);
            path.push(number(lower, b)?);
            path.push(name("max", b)?);
            path.push(number(upper, b)?);
            path.extend(tail);
            Ok(CheckedNodeId {
                package: b.text(package, "member_type")?,
                path,
                ordinal: 0,
            })
        }
        fn rational<A: NodeAlloc>(
            package: &str,
            bounds: RationalBounds,
            b: &mut A,
        ) -> Result<CheckedNodeId, A::Error> {
            let integer = derived(package, "scalar_type", "integer", [], b)?;
            let extra = [
                name("numerator_min", b)?,
                node(integer, b)?,
                number(bounds.numerator_min, b)?,
                name("numerator_max", b)?,
                number(bounds.numerator_max, b)?,
                name("denominator_min", b)?,
                number(bounds.denominator_min, b)?,
                name("denominator_max", b)?,
                number(bounds.denominator_max, b)?,
            ];
            derived(package, "bounded_domain", "rational_range", extra, b)
        }
        fn decimal<A: NodeAlloc>(
            package: &str,
            bounds: DecimalBounds,
            b: &mut A,
        ) -> Result<CheckedNodeId, A::Error> {
            let integer = derived(package, "scalar_type", "integer", [], b)?;
            let text = derived(package, "scalar_type", "text", [], b)?;
            let scalar = derived(package, "scalar_type", "decimal", [], b)?;
            let extra = [
                name("coefficient_min", b)?,
                node(integer, b)?,
                number(bounds.coefficient_min, b)?,
                name("coefficient_max", b)?,
                number(bounds.coefficient_max, b)?,
                name("scale_min", b)?,
                number(bounds.scale_min, b)?,
                name("scale_max", b)?,
                number(bounds.scale_max, b)?,
                name("rounding", b)?,
                node(text, b)?,
                name("exact", b)?,
                node(scalar, b)?,
            ];
            derived(package, "bounded_domain", "decimal_range", extra, b)
        }
        let mut wrappers = Vec::new();
        let mut current = self;
        loop {
            match current {
                Self::Option(inner) => {
                    budget.push(&mut wrappers, current, "member_type")?;
                    current = inner;
                }
                Self::Collection { element, .. } => {
                    budget.push(&mut wrappers, current, "member_type")?;
                    current = element;
                }
                _ => break,
            }
        }
        let mut id = match current {
            Self::Clock => return Ok(None),
            Self::ClockReference => derived(package, "scalar_type", "clock_reference", [], budget)?,
            Self::Record(id) | Self::Tuple(id) | Self::Variant(id) | Self::Quantity(id) => {
                budget.clone_id(id, "member_type")?
            }
            Self::Reference(id) => {
                let target = budget.clone_id(id, "member_type")?;
                let target = node(target, budget)?;
                derived(package, "composite_type", "reference", [target], budget)?
            }
            Self::IntRange(bounds) => bounded(
                package,
                "integer_range",
                bounds.lower,
                bounds.upper,
                [],
                budget,
            )?,
            Self::RationalRange(bounds) => rational(package, *bounds, budget)?,
            Self::DecimalRange(bounds) => decimal(package, *bounds, budget)?,
            Self::CarriedRational(bounds, unit) => {
                let carrier = rational(package, *bounds, budget)?;
                let unit = budget.clone_id(unit, "member_type")?;
                let text = derived(package, "scalar_type", "text", [], budget)?;
                let extra = [
                    node(unit, budget)?,
                    node(carrier, budget)?,
                    name("rounding", budget)?,
                    node(text, budget)?,
                    name("exact", budget)?,
                ];
                derived(package, "scalar_type", "carried_quantity", extra, budget)?
            }
            Self::TextBounds(bounds) => {
                let text = derived(package, "scalar_type", "text", [], budget)?;
                let tail = [
                    name("text_profile", budget)?,
                    node(text, budget)?,
                    name(&bounds.profile, budget)?,
                ];
                bounded(
                    package,
                    "text_bounds",
                    bounds.lower.into(),
                    bounds.upper.into(),
                    tail,
                    budget,
                )?
            }
            primitive => {
                let form = match primitive {
                    Self::Boolean => "boolean",
                    Self::Integer => "integer",
                    Self::Float32 => "float32",
                    Self::Float64 => "float64",
                    Self::String => "string",
                    Self::Uuid => "uuid",
                    Self::Timestamp => "timestamp",
                    Self::Bytes => "bytes",
                    Self::JsonObject => "json_object",
                    _ => return Ok(None),
                };
                derived(package, "scalar_type", form, [], budget)?
            }
        };
        while let Some(wrapper) = wrappers.pop() {
            id = match wrapper {
                Self::Option(_) => {
                    let inner = node(id, budget)?;
                    derived(package, "composite_type", "option", [inner], budget)?
                }
                Self::Collection { kind, bounds, .. } => {
                    let inner = node(id, budget)?;
                    let collection =
                        derived(package, "composite_type", kind.form(), [inner], budget)?;
                    if let Some((lower, upper)) = bounds {
                        let tail = [node(collection, budget)?];
                        bounded(
                            package,
                            "collection_bounds",
                            (*lower).into(),
                            (*upper).into(),
                            tail,
                            budget,
                        )?
                    } else {
                        collection
                    }
                }
                _ => unreachable!("only unary member wrappers are stacked"),
            };
        }
        Ok(Some(id))
    }
    /// The exact structural ID a selected member type names. A later graph
    /// join requires this ID to exist before admitting the member use.
    #[cfg(test)]
    pub(super) fn node_id(&self, package: &str) -> Option<CheckedNodeId> {
        enum Task<'a> {
            Read(&'a MemberType),
            Option,
            Collection(CollectionKind, Option<(u64, u64)>),
        }
        let mut tasks = vec![Task::Read(self)];
        let mut ids = Vec::new();
        while let Some(task) = tasks.pop() {
            match task {
                Task::Read(Self::Clock) => return None,
                Task::Read(Self::Option(inner)) => {
                    tasks.push(Task::Option);
                    tasks.push(Task::Read(inner));
                }
                Task::Read(Self::Collection {
                    kind,
                    element,
                    bounds,
                }) => {
                    tasks.push(Task::Collection(*kind, *bounds));
                    tasks.push(Task::Read(element));
                }
                Task::Read(Self::Reference(target)) => ids.push(derived_id(
                    package,
                    "composite_type",
                    "reference",
                    vec![CheckedNodePathSegment::Node(std::sync::Arc::new(
                        target.clone(),
                    ))],
                )),
                Task::Read(
                    Self::Record(id) | Self::Tuple(id) | Self::Variant(id) | Self::Quantity(id),
                ) => {
                    ids.push(id.clone());
                }
                Task::Read(Self::IntRange(bounds)) => ids.push(bounded_id(
                    package,
                    "integer_range",
                    bounds.lower.to_string(),
                    bounds.upper.to_string(),
                    None,
                )),
                Task::Read(Self::RationalRange(bounds)) => ids.push(derived_id(
                    package,
                    "bounded_domain",
                    "rational_range",
                    vec![
                        CheckedNodePathSegment::Name("numerator_min".into()),
                        CheckedNodePathSegment::Node(std::sync::Arc::new(derived_id(
                            package,
                            "scalar_type",
                            "integer",
                            Vec::new(),
                        ))),
                        CheckedNodePathSegment::Name(bounds.numerator_min.to_string().into()),
                        CheckedNodePathSegment::Name("numerator_max".into()),
                        CheckedNodePathSegment::Name(bounds.numerator_max.to_string().into()),
                        CheckedNodePathSegment::Name("denominator_min".into()),
                        CheckedNodePathSegment::Name(bounds.denominator_min.to_string().into()),
                        CheckedNodePathSegment::Name("denominator_max".into()),
                        CheckedNodePathSegment::Name(bounds.denominator_max.to_string().into()),
                    ],
                )),
                Task::Read(Self::DecimalRange(bounds)) => {
                    let scalar = |form: &str| {
                        CheckedNodePathSegment::Node(std::sync::Arc::new(derived_id(
                            package,
                            "scalar_type",
                            form,
                            Vec::new(),
                        )))
                    };
                    ids.push(derived_id(
                        package,
                        "bounded_domain",
                        "decimal_range",
                        vec![
                            CheckedNodePathSegment::Name("coefficient_min".into()),
                            scalar("integer"),
                            CheckedNodePathSegment::Name(bounds.coefficient_min.to_string().into()),
                            CheckedNodePathSegment::Name("coefficient_max".into()),
                            CheckedNodePathSegment::Name(bounds.coefficient_max.to_string().into()),
                            CheckedNodePathSegment::Name("scale_min".into()),
                            CheckedNodePathSegment::Name(bounds.scale_min.to_string().into()),
                            CheckedNodePathSegment::Name("scale_max".into()),
                            CheckedNodePathSegment::Name(bounds.scale_max.to_string().into()),
                            CheckedNodePathSegment::Name("rounding".into()),
                            scalar("text"),
                            CheckedNodePathSegment::Name("exact".into()),
                            scalar("decimal"),
                        ],
                    ));
                }
                Task::Read(Self::CarriedRational(bounds, unit)) => {
                    let carrier = Self::RationalRange(*bounds).node_id(package)?;
                    ids.push(derived_id(
                        package,
                        "scalar_type",
                        "carried_quantity",
                        vec![
                            CheckedNodePathSegment::Node(std::sync::Arc::new(unit.clone())),
                            CheckedNodePathSegment::Node(std::sync::Arc::new(carrier)),
                            CheckedNodePathSegment::Name("rounding".into()),
                            CheckedNodePathSegment::Node(std::sync::Arc::new(derived_id(
                                package,
                                "scalar_type",
                                "text",
                                Vec::new(),
                            ))),
                            CheckedNodePathSegment::Name("exact".into()),
                        ],
                    ));
                }
                Task::Read(Self::TextBounds(bounds)) => ids.push(bounded_id(
                    package,
                    "text_bounds",
                    bounds.lower.to_string(),
                    bounds.upper.to_string(),
                    Some(BoundTail::Text(&bounds.profile)),
                )),
                Task::Read(primitive) => {
                    let form = match primitive {
                        Self::Boolean => "boolean",
                        Self::Integer => "integer",
                        Self::Float32 => "float32",
                        Self::Float64 => "float64",
                        Self::String => "string",
                        Self::Uuid => "uuid",
                        Self::Timestamp => "timestamp",
                        Self::Bytes => "bytes",
                        Self::JsonObject => "json_object",
                        Self::ClockReference => "clock_reference",
                        _ => return None,
                    };
                    ids.push(derived_id(package, "scalar_type", form, Vec::new()));
                }
                Task::Option => {
                    let inner = ids.pop()?;
                    ids.push(derived_id(
                        package,
                        "composite_type",
                        "option",
                        vec![CheckedNodePathSegment::Node(std::sync::Arc::new(inner))],
                    ));
                }
                Task::Collection(kind, bounds) => {
                    let collection = derived_id(
                        package,
                        "composite_type",
                        kind.form(),
                        vec![CheckedNodePathSegment::Node(std::sync::Arc::new(
                            ids.pop()?,
                        ))],
                    );
                    ids.push(match bounds {
                        Some((lower, upper)) => bounded_id(
                            package,
                            "collection_bounds",
                            lower.to_string(),
                            upper.to_string(),
                            Some(BoundTail::Collection(&collection)),
                        ),
                        None => collection,
                    });
                }
            }
        }
        ids.pop().filter(|_| ids.is_empty())
    }
}

#[cfg(test)]
fn derived_id(
    package: &str,
    tag: &str,
    form: &str,
    operands: Vec<CheckedNodePathSegment>,
) -> CheckedNodeId {
    let mut path = vec![
        CheckedNodePathSegment::Name(tag.into()),
        CheckedNodePathSegment::Name(form.into()),
    ];
    path.extend(operands);
    CheckedNodeId {
        package: package.into(),
        path,
        ordinal: 0,
    }
}

#[cfg(test)]
fn bounded_id(
    package: &str,
    form: &str,
    lower: String,
    upper: String,
    tail: Option<BoundTail<'_>>,
) -> CheckedNodeId {
    let integer = derived_id(package, "scalar_type", "integer", Vec::new());
    let mut operands = vec![
        CheckedNodePathSegment::Name("min".into()),
        CheckedNodePathSegment::Node(std::sync::Arc::new(integer)),
        CheckedNodePathSegment::Name(lower.into()),
        CheckedNodePathSegment::Name("max".into()),
        CheckedNodePathSegment::Name(upper.into()),
    ];
    match tail {
        Some(BoundTail::Text(profile)) => {
            operands.push(CheckedNodePathSegment::Name("text_profile".into()));
            operands.push(CheckedNodePathSegment::Node(std::sync::Arc::new(
                derived_id(package, "scalar_type", "text", Vec::new()),
            )));
            operands.push(CheckedNodePathSegment::Name(profile.into()));
        }
        Some(BoundTail::Collection(target)) => {
            operands.push(CheckedNodePathSegment::Node(std::sync::Arc::new(
                target.clone(),
            )));
        }
        None => {}
    }
    derived_id(package, "bounded_domain", form, operands)
}

#[cfg(test)]
enum BoundTail<'a> {
    Text(&'a str),
    Collection(&'a CheckedNodeId),
}

/// The member step 3 resolves.
#[derive(Clone, Copy, Debug)]
pub(super) enum Resolved<'m> {
    Field(ResolvedField<'m>),
    Operation(&'m OperationDecl),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ResolvedField<'m> {
    pub(super) declaration: &'m FieldDecl,
    pub(super) member_type: Option<&'m MemberType>,
}

impl std::ops::Deref for ResolvedField<'_> {
    type Target = FieldDecl;

    fn deref(&self) -> &Self::Target {
        self.declaration
    }
}

impl<'m> Resolved<'m> {
    pub(super) fn identity(self) -> &'m str {
        match self {
            Self::Field(field) => &field.declaration.identity,
            Self::Operation(operation) => &operation.identity,
        }
    }
}

/// Which member list a `member` of kind `field` or `operation` names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MemberKind {
    Field,
    Operation,
}

/// Why a model-owned member check stopped: a refusal it determined, or the
/// work limit its charges exhausted.
#[derive(Debug)]
pub(super) enum ModelFailure {
    Refused(ModelRefusal),
    Limit(ValidationFailure),
}

impl From<ModelRefusal> for ModelFailure {
    fn from(refusal: ModelRefusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<ValidationFailure> for ModelFailure {
    fn from(failure: ValidationFailure) -> Self {
        Self::Limit(failure)
    }
}

/// Work charged to the reader's `work` limit on behalf of one
/// selected package root; an exhausted limit is the read's
/// `incomplete` result at that row.
pub(super) struct Budget<'w, 'b> {
    meter: &'w mut WorkMeter<'b>,
    /// Node position of the selected package's `model_root`.
    root: usize,
    /// The reader's byte limit: the ceiling of every encode the row's
    /// document and declarations reach.
    bytes: u64,
    /// The stage and index heap requests and work are located at.
    stage: PackageReadStage,
    index: usize,
    /// The value a refused request reports as the one whose request failed.
    place: Place,
}

/// Where a refused request of a [`Budget`] points.
#[derive(Clone, Copy)]
enum Place {
    /// The selected package's `model_root` owner.
    Owner,
    /// The entry of the lock array `member` at the budget's index.
    Lock(&'static str),
    /// The body of the graph node at the budget's index.
    Node,
    /// The owner of the graph node at the budget's index.
    NodeOwner,
}

impl Place {
    /// The same diagnostic position as borrowed typed steps. A denied
    /// request must pay for the pointer before these steps are materialized.
    fn path(self, root: usize, index: usize) -> super::stage_storage::Path<'static> {
        use super::stage_storage::Path;
        let node = |position| {
            Path::root()
                .key("semantic_graph")
                .key("nodes")
                .index(position)
        };
        match self {
            Self::Owner => node(root).key("owner"),
            Self::Lock(member) => Path::root().key("lock").key(member).index(index),
            Self::Node => node(index).key("body"),
            Self::NodeOwner => node(index).key("owner"),
        }
    }

    fn pointer(self, root: usize, index: usize) -> JsonPointer {
        match self {
            Self::Owner => crate::checked_package::common::node_pointer(root).key("owner"),
            Self::Lock(member) => JsonPointer::root().key("lock").key(member).index(index),
            Self::Node => crate::checked_package::common::node_pointer(index).key("body"),
            Self::NodeOwner => crate::checked_package::common::node_pointer(index).key("owner"),
        }
    }
}

#[derive(Debug)]
pub(super) enum RuntimeTypeBudgetDenied {
    Visits,
    Stopped(filament_exact::Stop),
}

/// Caller-owned charges for the bounded member-type resolver used by funded reads.
pub(super) trait MemberTypeTraversalCost {
    /// The original caller error.
    type Error;

    /// Admit inspection work before it is performed.
    fn work(&mut self, units: u128) -> Result<(), Self::Error>;
    /// Work inside a legacy resolver step, measured separately by funded reads.
    fn detail_work(&mut self, units: u128) -> Result<(), Self::Error> {
        self.work(units)
    }
    fn text_length(&mut self, bytes: usize) -> Result<(), Self::Error> {
        self.detail_work(bytes as u128 + 1)
    }
    /// Admit owned logical storage and byte lengths before retaining or copying values.
    fn storage(&mut self, logical_units: u128, owned_bytes: u128) -> Result<(), Self::Error>;
    /// Admit the original pre-growth reservation request.
    fn reserve(&mut self, bytes: usize) -> Result<(), Self::Error>;

    /// Release temporary allocation when the corresponding buffer is dropped.
    fn release(&mut self, _bytes: usize) {}

    fn grow<T>(&mut self, list: &mut Vec<T>, capacity: usize) -> Result<(), Self::Error>;

    fn compare_text(&mut self, left: &str, right: &str) -> Result<std::cmp::Ordering, Self::Error> {
        let mut left = left.bytes();
        let mut right = right.bytes();
        loop {
            self.detail_work(1)?;
            match (left.next(), right.next()) {
                (Some(left), Some(right)) if left == right => {}
                (left, right) => return Ok(left.cmp(&right)),
            }
        }
    }

    fn lookup<'a, T>(
        &mut self,
        table: &'a SortedMap<Box<str>, T>,
        name: &str,
    ) -> Result<Option<&'a T>, Self::Error> {
        self.detail_work(1)?;
        table.get_using(|key| self.compare_text(key, name))
    }

    fn clone_node(
        &mut self,
        node: &CheckedNodeId,
        extra_logical: u128,
        fixed_bytes: usize,
    ) -> Result<CheckedNodeId, Self::Error> {
        let components = node.path.len() as u128 + 1;
        self.detail_work(components)?;
        let logical = super::native_join_storage::node(node).saturating_add(extra_logical);
        let path_bytes = node_id_bytes(node);
        self.detail_work(components)?;
        self.storage(logical, fixed_bytes as u128 + path_bytes as u128)?;
        if path_bytes != 0 {
            self.reserve(path_bytes)?;
        }
        Ok(node.clone())
    }
}

/// The native resolver's live backing allocations, moved to its result.
pub(super) struct NativeMemberTypeCost<'a> {
    budget: Option<&'a mut NativeJoinBudget>,
    storage: Option<filament_exact::StorageLease>,
}

impl<'a> NativeMemberTypeCost<'a> {
    pub(super) fn new(budget: Option<&'a mut NativeJoinBudget>) -> Self {
        let storage = budget.as_ref().map(|budget| {
            budget.storage().reserve(0).expect("zero storage is admitted")
        });
        Self { budget, storage }
    }

    fn finish(self, value: MemberType) -> super::native_join_storage::Leased<MemberType> {
        super::native_join_storage::Leased::new((value, self.storage.expect("bounded result")))
    }

    fn stopped(&mut self, stop: filament_exact::Stop) -> RuntimeTypeBudgetDenied {
        if let Some(budget) = self.budget.as_deref_mut() {
            budget.record_read_stop(stop.clone());
        }
        RuntimeTypeBudgetDenied::Stopped(stop)
    }
}

impl MemberTypeTraversalCost for NativeMemberTypeCost<'_> {
    type Error = RuntimeTypeBudgetDenied;

    fn work(&mut self, units: u128) -> Result<(), Self::Error> {
        if let Some(budget) = self.budget.as_deref_mut() {
            if let Err(stop) = budget.bounds().poll() {
                return Err(self.stopped(stop));
            }
            if !budget.charge(NativeJoinChargeKind::Work, units) {
                return Err(RuntimeTypeBudgetDenied::Visits);
            }
        }
        Ok(())
    }

    fn detail_work(&mut self, _units: u128) -> Result<(), Self::Error> {
        if let Some(budget) = self.budget.as_ref() {
            if let Err(stop) = budget.bounds().poll() {
                return Err(self.stopped(stop));
            }
        }
        Ok(())
    }

    fn text_length(&mut self, bytes: usize) -> Result<(), Self::Error> {
        if let Some(budget) = self.budget.as_ref() {
            super::native_join_storage::check_text_bytes(budget.bounds(), bytes)
                .map_err(|stop| self.stopped(stop))?;
        }
        Ok(())
    }

    fn storage(&mut self, _logical: u128, _bytes: u128) -> Result<(), Self::Error> {
        Ok(())
    }

    fn reserve(&mut self, bytes: usize) -> Result<(), Self::Error> {
        if let Some(budget) = self.budget.as_ref() {
            let lease = budget.storage().reserve(bytes as u64).map_err(|stop| self.stopped(stop))?;
            self.storage.as_mut().expect("bounded resolver").merge(lease)
                .expect("one resolver storage owner");
        }
        Ok(())
    }

    fn release(&mut self, bytes: usize) {
        if let Some(lease) = &mut self.storage {
            lease.resize(lease.bytes() - bytes as u64).expect("a lease can shrink");
        }
    }

    fn grow<T>(&mut self, list: &mut Vec<T>, capacity: usize) -> Result<(), Self::Error> {
        use filament_exact::{Needed, PhysicalStop, Stop};
        let bytes = std::alloc::Layout::array::<T>(capacity).map_err(|_| {
            self.stopped(Stop::Physical(PhysicalStop::Capacity { requested: Needed::Unrepresentable }))
        })?.size();
        let previous = list.capacity() * size_of::<T>();
        self.reserve(bytes)?;
        list.try_reserve_exact(capacity - list.len()).map_err(|_| {
            self.stopped(Stop::Physical(PhysicalStop::Allocation { requested_bytes: bytes }))
        })?;
        self.release(previous);
        Ok(())
    }

    fn compare_text(&mut self, left: &str, right: &str) -> Result<std::cmp::Ordering, Self::Error> {
        self.text_length(left.len())?;
        self.text_length(right.len())?;
        Ok(left.cmp(right))
    }
}

/// Find a name in a sorted slice, allowing the caller to stop each comparison.
fn search_type_names<T: AsRef<str>, C: MemberTypeTraversalCost>(
    names: &[T],
    name: &str,
    cost: &mut C,
) -> Result<Result<usize, usize>, C::Error> {
    use std::cmp::Ordering;

    cost.detail_work(1)?;
    let (mut low, mut high) = (0, names.len());
    while low < high {
        let mid = low + (high - low) / 2;
        match cost.compare_text(names[mid].as_ref(), name)? {
            Ordering::Less => low = mid + 1,
            Ordering::Greater => high = mid,
            Ordering::Equal => return Ok(Ok(mid)),
        }
    }
    Ok(Err(low))
}

fn grow_type_list<T, C: MemberTypeTraversalCost>(
    list: &mut Vec<T>,
    cost: &mut C,
) -> Result<(), C::Error> {
    if list.len() == list.capacity() {
        cost.detail_work(list.len() as u128 + 1)?;
        cost.grow(list, list.capacity().saturating_mul(2).max(4))?;
    }
    Ok(())
}

fn copy_declaration_text<C: MemberTypeTraversalCost>(
    value: &str,
    cost: &mut C,
) -> Result<Arc<str>, C::Error> {
    cost.text_length(value.len())?;
    cost.storage(0, value.len() as u128)?;
    cost.reserve(arc_str_bytes(value.len()))?;
    Ok(value.into())
}

fn runtime_text_storage(value: &str) -> u128 {
    super::native_join_storage::text_parts(&[value])
}

fn runtime_declaration_storage(identity: &str, form: DeclarationForm, node: &str) -> u128 {
    runtime_text_storage(identity)
        .saturating_add(runtime_text_storage(form.tag()))
        .saturating_add(runtime_text_storage(form.form()))
        .saturating_add(runtime_text_storage(node))
        .saturating_add(1)
}

impl<'w, 'b> Budget<'w, 'b> {
    /// A budget for the selected package whose `model_root` is the graph node
    /// `root`: the graph stage at that node, until [`Budget::at`] says otherwise.
    pub(super) fn new(meter: &'w mut WorkMeter<'b>, root: usize, bytes: u64) -> Self {
        Self {
            meter,
            root,
            bytes,
            stage: PackageReadStage::Graph,
            index: root,
            place: Place::Owner,
        }
    }

    /// A budget for the lock stage, whose refusals point at the entry of the
    /// lock array `member` that [`Budget::at`] names.
    pub(super) fn lock(meter: &'w mut WorkMeter<'b>, member: &'static str) -> Self {
        Self {
            meter,
            root: 0,
            bytes: 0,
            stage: PackageReadStage::Lock,
            index: 0,
            place: Place::Lock(member),
        }
    }

    /// A budget for the lock stage's tables over the graph: charges are
    /// located at `PackageRead(Lock, node)` and refusals point at the body
    /// (`owner` for `owner == true`) of the graph node at `node`.
    pub(super) fn lock_node(meter: &'w mut WorkMeter<'b>, node: usize, owner: bool) -> Self {
        Self {
            meter,
            root: 0,
            bytes: 0,
            stage: PackageReadStage::Lock,
            index: node,
            place: if owner { Place::NodeOwner } else { Place::Node },
        }
    }

    /// A budget for the graph node at `node`, whose refusals point at the
    /// node's body.
    pub(super) fn node(meter: &'w mut WorkMeter<'b>, node: usize) -> Self {
        Self {
            meter,
            root: 0,
            bytes: 0,
            stage: PackageReadStage::Graph,
            index: node,
            place: Place::Node,
        }
    }

    /// Locates this budget's charges at `stage` and `index`.
    pub(super) fn at(mut self, stage: PackageReadStage, index: usize) -> Self {
        self.stage = stage;
        self.index = index;
        self
    }

    pub(super) fn work(&self) -> u64 {
        self.meter.consumed()
    }

    /// Locates this budget's following charges at `index`.
    pub(super) fn set_index(&mut self, index: usize) {
        self.index = index;
    }

    /// The pointer of the root owner this budget is charged at.
    pub(super) fn row(&self) -> JsonPointer {
        self.place.pointer(self.root, self.index)
    }

    fn locus(&self, form: &'static str) -> NativeJoinLocus {
        NativeJoinLocus {
            source: NativeJoinLocusSource::PackageRead(self.stage, self.index),
            form,
        }
    }

    /// Charges `work` at the `"declarations"` form.
    pub(super) fn charge(&mut self, work: u64) -> Result<(), ValidationFailure> {
        self.charge_form(work, "declarations")
    }

    /// Charges `work` at this budget's locus under `form`.
    pub(super) fn charge_form(
        &mut self,
        work: u64,
        form: &'static str,
    ) -> Result<(), ValidationFailure> {
        let locus = self.locus(form);
        if let Some(budget) = self.meter.budget_mut() {
            budget.set_active_locus(Some(locus));
        }
        super::stage_storage::work(
            self.meter,
            &super::stage_storage::Site::new(
                self.stage,
                self.index,
                form,
                self.place.path(self.root, self.index),
            ),
            work,
        )
    }

    /// Charges `work` at this budget's locus under `form`, a failed charge
    /// reporting `at`.
    pub(super) fn charge_at(
        &mut self,
        work: u64,
        form: &'static str,
        at: impl FnOnce() -> JsonPointer,
    ) -> Result<(), ValidationFailure> {
        let locus = self.locus(form);
        if let Some(budget) = self.meter.budget_mut() {
            budget.set_active_locus(Some(locus));
        }
        self.meter.charge(work, at)
    }

    /// Charges work at a borrowed position, paying a denial's pointer before
    /// constructing it. The work request and this budget's original locus stay unchanged.
    pub(super) fn charge_at_position<'p>(
        &mut self,
        work: u64,
        form: &'static str,
        at: impl Into<super::stage_storage::Position<'p>>,
    ) -> Result<(), ValidationFailure> {
        let locus = self.locus(form);
        if let Some(budget) = self.meter.budget_mut() {
            budget.set_active_locus(Some(locus));
        }
        super::stage_storage::work(
            self.meter,
            &super::stage_storage::Site::new(self.stage, self.index, form, at),
            work,
        )
    }

    /// Admits a request for `bytes` of heap at this budget's locus under
    /// `form`, before the request is made. A budget with a work limit of its
    /// own (lowering, unit tests) holds no read storage and admits it.
    pub(super) fn request(
        &mut self,
        bytes: usize,
        form: &'static str,
    ) -> Result<(), ValidationFailure> {
        if bytes == 0 {
            return Ok(());
        }
        let locus = self.locus(form);
        if let Some(budget) = self.meter.budget_mut() {
            budget.set_active_locus(Some(locus));
        }
        super::stage_storage::reserve(
            self.meter,
            &super::stage_storage::Site::new(
                self.stage,
                self.index,
                form,
                self.place.path(self.root, self.index),
            ),
            bytes,
        )
    }

    /// The caller's budget with its locus set to the reader's reservation of
    /// this stage, when there is one.
    pub(super) fn reader_budget(&mut self, form: &'static str) -> Option<&mut NativeJoinBudget> {
        let locus = self.locus(form);
        let budget = self.meter.budget_mut()?;
        budget.set_active_locus(Some(locus));
        Some(budget)
    }

    /// The stop of a denial the shared reader's reservation just met: no
    /// pointer, as the request belongs to the reader's own heap.
    pub(super) fn reader_denial(&mut self) -> ValidationFailure {
        match self.meter.budget_mut() {
            Some(budget) => read_storage_denial(budget, None),
            None => ValidationFailure::Budget(BudgetStop {
                resource: PackageReadResource::ReadStorage,
                amount: 0,
                path: None,
            }),
        }
    }

    /// An empty list with room for `capacity` items, requested first.
    pub(super) fn vec<T>(
        &mut self,
        capacity: usize,
        form: &'static str,
    ) -> Result<Vec<T>, ValidationFailure> {
        self.request(capacity.saturating_mul(std::mem::size_of::<T>()), form)?;
        Ok(Vec::with_capacity(capacity))
    }

    /// Appends `item`, growing the list to twice its capacity (at least four
    /// items) when it is full, with the whole new capacity requested first.
    pub(super) fn push<T>(
        &mut self,
        list: &mut Vec<T>,
        item: T,
        form: &'static str,
    ) -> Result<(), ValidationFailure> {
        if list.len() == list.capacity() {
            let target = list.capacity().saturating_mul(2).max(4);
            self.request(target.saturating_mul(std::mem::size_of::<T>()), form)?;
            list.reserve_exact(target - list.len());
        }
        list.push(item);
        Ok(())
    }

    pub(super) fn concat(
        &mut self,
        parts: &[&str],
        form: &'static str,
    ) -> Result<String, ValidationFailure> {
        let length = parts.iter().map(|part| part.len()).sum();
        self.request(length, form)?;
        let mut text = String::with_capacity(length);
        for part in parts {
            text.push_str(part);
        }
        Ok(text)
    }
    pub(super) fn clone_id(
        &mut self,
        id: &CheckedNodeId,
        form: &'static str,
    ) -> Result<CheckedNodeId, ValidationFailure> {
        let bytes = node_id_bytes(id);
        self.request(bytes, form)?;
        Ok(id.clone())
    }

    /// An owned copy of `text`, requested first.
    pub(super) fn text(
        &mut self,
        text: &str,
        form: &'static str,
    ) -> Result<Box<str>, ValidationFailure> {
        self.request(text.len(), form)?;
        Ok(Box::from(text))
    }

    /// A shared copy of `text`, requested first.
    pub(super) fn shared_text(
        &mut self,
        text: &str,
        form: &'static str,
    ) -> Result<std::sync::Arc<str>, ValidationFailure> {
        if let Some(shared) = super::read_charge::ReadStorage::known_name(&*self.meter, text) {
            return Ok(shared);
        }
        self.request(
            crate::checked_package::shared::arc_str_bytes(text.len()),
            form,
        )?;
        Ok(std::sync::Arc::from(text))
    }
}

/// The stop a denied read-storage charge ends the read with.
fn read_storage_denial(budget: &NativeJoinBudget, path: Option<JsonPointer>) -> ValidationFailure {
    if let Some(stop) = budget.read_stop() {
        return ValidationFailure::Stopped(stop.clone());
    }
    let (resource, amount) = budget
        .first_unpaid_resource()
        .unwrap_or((PackageReadResource::ReadStorage, 0));
    ValidationFailure::Budget(BudgetStop {
        resource,
        amount,
        path,
    })
}

pub(super) fn units(len: usize) -> u64 {
    u64::try_from(len).unwrap_or(u64::MAX)
}

/// Test probes: how many ancestor walks ran on this thread.
#[cfg(test)]
pub(super) mod probe {
    use std::cell::Cell;

    thread_local! {
        static WALKS: Cell<u64> = const { Cell::new(0) };
    }

    pub(super) fn walked() {
        WALKS.with(|walks| walks.set(walks.get().saturating_add(1)));
    }

    /// The ancestor walks run on this thread so far.
    pub(in crate::checked_package::v2) fn ancestor_walks() -> u64 {
        WALKS.with(Cell::get)
    }
}

impl DomainModel {
    /// FSpec FR-322 "Named type arguments", rule 4. `None` when `node` names
    /// no alias of this package. Otherwise the node ID of the type the alias
    /// resolves to through every alias it reaches (FR-154), itself `None` for
    /// a chain this reader cannot map to a node.
    pub(super) fn alias_resolved_node(
        &self,
        node: &str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Option<Option<CheckedNodeId>>, ValidationFailure> {
        if self.population_alias_target(node).is_none() {
            return Ok(None);
        }
        let Some(type_ref) = self.selected_type_ref(node, budget)? else {
            return Ok(Some(None));
        };
        let Some(member_type) = self.element_type_in(&type_ref, budget)? else {
            return Ok(Some(None));
        };
        Ok(Some(member_type.node_id_in(&self.checked_package, budget)?))
    }

    /// One admitted alias edge, borrowed from the selected document's retained index.
    pub(super) fn population_alias_target(&self, name: &str) -> Option<&str> {
        self.aliases.get(name).map(AsRef::as_ref)
    }

    /// Number of retained alias edges, bounding a population-member walk.
    pub(super) fn population_alias_count(&self) -> usize {
        self.aliases.len()
    }

    /// Whether this identity names any retained selected declaration, even
    /// when that declaration is not an object type.
    pub(super) fn population_member_declaration_exists(&self, name: &str) -> bool {
        self.object_types.contains_key(name)
            || self.state_machines.contains(name)
            || self.processes.contains(name)
            || self.persistence_interfaces.contains(name)
            || self.persistence_operations.contains_key(name)
            || self.record_types.contains_key(name)
            || self.event_types.contains_key(name)
            || self.tuple_types.contains_key(name)
            || self.value_types.contains_key(name)
            || self.variant_types.contains_key(name)
            || self.collection_types.contains_key(name)
            || self.dimensions.contains_key(name)
            || self.units.contains_key(name)
            || self.relationships.contains_key(name)
            || self.populations.contains(name)
            || self.relation_nodes.contains(name)
            || self.other_types.contains_key(name)
    }

    /// Whether the admitted selected declaration has the systems Port meaning.
    pub(super) fn is_systems_port(&self, node: &str) -> bool {
        self.other_types.get(node) == Some(&meaning::Kind::SystemsPort)
    }

    /// The name an alias chain starting at `name` ends at; `None` when the
    /// chain loops. Allocates nothing: a chain without a loop is at most as
    /// long as the alias table.
    fn resolve_alias<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        let mut current = name;
        let mut followed = 0_usize;
        while let Some(target) = self.aliases.get(current) {
            followed += 1;
            if followed > self.aliases.len() {
                return None;
            }
            current = target;
        }
        Some(current)
    }

    /// `name` resolved through the aliases, stopping at an alias that is a
    /// decimal subject of its own (FR-322-AC-478), which names its own
    /// member type; `None` when the chain loops.
    #[implements("FR-322-AC-478")]
    fn resolve_type_alias<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        let mut current = name;
        let mut followed = 0_usize;
        while !self.value_types.contains_key(current) {
            let Some(target) = self.aliases.get(current) else {
                break;
            };
            followed += 1;
            if followed > self.aliases.len() {
                return None;
            }
            current = target;
        }
        Some(current)
    }

    /// A slot's own decimal policy (FR-322-AC-478): the bounds it gives a
    /// slot whose `typeRef` is the native `Decimal` itself, and no type, with
    /// no bounds, for a policy on a slot whose walk already passes a decimal
    /// subject or reaches the native through an alias. A slot with no policy
    /// is left as it is.
    #[implements("FR-322-AC-478")]
    fn slot_decimal(
        &self,
        slot: View<'_>,
        written: &str,
        selected: Option<SelectedTypeRef>,
    ) -> (Option<SelectedTypeRef>, Option<DecimalBounds>) {
        if slot.get("decimal").is_none() {
            return (selected, None);
        }
        match &selected {
            Some(SelectedTypeRef::Native(NativeTypeRef::Decimal)) => {
                let bounds = (!self.aliases.contains_key(written))
                    .then(|| decimal_policy(slot))
                    .flatten()
                    .and_then(|bounds| narrowed_decimal(bounds, slot));
                match bounds {
                    Some(bounds) => (selected, Some(bounds)),
                    None => (None, None),
                }
            }
            Some(SelectedTypeRef::Declared(name))
                if matches!(
                    self.value_types.get(name),
                    Some(Some(ValueBounds::Decimal(_)))
                ) =>
            {
                (None, None)
            }
            _ => (selected, None),
        }
    }

    /// `name` resolved through the aliases and admitted as a type reference,
    /// its owned text requested first.
    #[implements("FR-322-AC-478")]
    fn selected_type_ref(
        &self,
        name: &str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Option<SelectedTypeRef>, ValidationFailure> {
        let Some(resolved) = self.resolve_type_alias(name) else {
            return Ok(None);
        };
        SelectedTypeRef::charged(resolved, budget)
    }
    /// The selected object or interface form of a relationship end.
    pub(super) fn end_declaration_form(&self, type_ref: &str) -> Option<DeclarationForm> {
        if self.state_machines.contains(type_ref) || self.processes.contains(type_ref) {
            return None;
        }
        let declared = self.object_types.get(type_ref)?;
        Some(if declared.interface {
            DeclarationForm::SystemsInterface
        } else {
            DeclarationForm::ObjectType
        })
    }

    /// A field-bearing declaration: an object, a value record or an event
    /// type.
    pub(super) fn field_owner(&self, node: &str) -> Option<&FieldBearingTypeDecl> {
        self.object_types
            .get(node)
            .or_else(|| self.record_types.get(node))
            .or_else(|| self.event_types.get(node))
    }
    /// FSpec FR-726: whether the model-owned record, tuple or variant `node`
    /// is not FIFO-key-stable by what this document declares: a `float32`,
    /// `float64` or clock leaf at any depth (through fields own and
    /// inherited, tuple positions, variant payloads, options, sequences, map
    /// keys and values, and value types whose scalar is a float). Every other
    /// type, including a native `Decimal`, `Rational` or `Text` and a value
    /// type over any other scalar, is stable. Each declaration is expanded
    /// once, and each step is charged to `budget`.
    pub(super) fn holds_key_unstable_leaf(
        &self,
        node: &str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<bool, ValidationFailure> {
        enum Item<'a> {
            Ref(&'a SelectedTypeRef),
            Name(&'a str),
        }
        let mut visited: SortedSet<&str> = SortedSet::new();
        let mut pending: Vec<Item<'_>> = budget.vec(1, MODEL)?;
        pending.push(Item::Name(node));
        while let Some(item) = pending.pop() {
            budget.charge(1)?;
            let name = match item {
                Item::Ref(SelectedTypeRef::Native(native)) => {
                    if matches!(
                        native,
                        NativeTypeRef::Float32 | NativeTypeRef::Float64 | NativeTypeRef::Clock
                    ) {
                        return Ok(true);
                    }
                    continue;
                }
                Item::Ref(SelectedTypeRef::Unit(_)) => continue,
                // Unreachable: an inline `Map<K, V>` `typeRef` is refused when
                // the document is read, and a declared map is a
                // `collection_types` definition walked below. Fail closed
                // rather than guess at the raw key and value text.
                Item::Ref(SelectedTypeRef::Map(..)) => return Ok(true),
                Item::Ref(SelectedTypeRef::Declared(name)) => name.as_ref(),
                Item::Name(name) => name,
            };
            if !visited.insert(budget, name, MODEL)? {
                continue;
            }
            // A field's `typeRef` is alias-resolved when the document is read,
            // so no alias name reaches this walk.
            if let Some(definition) = self.collection_types.get(name) {
                match definition {
                    SelectedTypeDefinition::Sequence(inner)
                    | SelectedTypeDefinition::Option(inner) => {
                        budget.push(&mut pending, Item::Ref(inner), MODEL)?;
                    }
                    // A reference compares by identity.
                    SelectedTypeDefinition::Reference(_) => {}
                    SelectedTypeDefinition::Map(map) => {
                        budget.push(&mut pending, Item::Ref(&map.keys), MODEL)?;
                        budget.push(&mut pending, Item::Ref(&map.values), MODEL)?;
                    }
                }
            } else if self.value_types.contains_key(name) {
                if self.ieee_value_types.contains(name) {
                    return Ok(true);
                }
            } else if self.record_types.contains_key(name) {
                let ancestors = self.ancestors(name, budget)?;
                for declaration in std::iter::once(name).chain(ancestors.iter().copied()) {
                    let Some(record) = self.field_owner(declaration) else {
                        continue;
                    };
                    for field in &record.fields {
                        match field.slot.type_ref.as_ref() {
                            Some(type_ref) => {
                                budget.push(&mut pending, Item::Ref(type_ref), MODEL)?;
                            }
                            // The document stage refuses a field without a
                            // `typeRef`, so this is unreachable; fail closed.
                            None => return Ok(true),
                        }
                    }
                }
            } else if let Some(positions) = self.tuple_types.get(name) {
                for type_ref in positions {
                    budget.push(&mut pending, Item::Ref(type_ref), MODEL)?;
                }
            } else if let Some(cases) = self.variant_types.get(name) {
                for case in cases.values() {
                    if let Some(type_ref) = case.payload.as_ref() {
                        budget.push(&mut pending, Item::Ref(type_ref), MODEL)?;
                    }
                }
            } else if !self.object_types.contains_key(name) {
                // The document stage refuses a `typeRef` that names no
                // declaration, so this is unreachable; fail closed.
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether `node` is an event type, or a value of it can hold one at any
    /// depth by what this document declares: through the fields, own and
    /// inherited, of a record value type, tuple positions, variant payloads,
    /// options, sequences and map keys and values. A reference and an object
    /// type hold an identity, and a value type holds a scalar, never an event
    /// value. An inline `Map<Text, V>` holds what `V` holds. A field with no
    /// `typeRef` and any other declaration count as holding one, so the walk
    /// fails closed. Each declaration is expanded once, and each step is
    /// charged to `budget`.
    pub(super) fn holds_event(
        &self,
        node: &str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<bool, ValidationFailure> {
        enum Item<'a> {
            Ref(&'a SelectedTypeRef),
            Name(&'a str),
        }
        let mut visited: SortedSet<&str> = SortedSet::new();
        let mut pending: Vec<Item<'_>> = budget.vec(1, MODEL)?;
        pending.push(Item::Name(node));
        while let Some(item) = pending.pop() {
            budget.charge(1)?;
            let name = match item {
                Item::Ref(SelectedTypeRef::Native(_) | SelectedTypeRef::Unit(_)) => continue,
                // An inline `Map<Text, V>` `typeRef` keeps `V` as authored, so
                // its aliases are followed here. The key is `Text`.
                Item::Ref(SelectedTypeRef::Map(_, value)) => {
                    match self.resolve_alias(value).and_then(SelectedTypeRef::admit) {
                        Some(Admitted::Native | Admitted::Unit(_)) => continue,
                        Some(Admitted::Declared(name)) => name,
                        // The document stage refuses a nested map and a
                        // malformed name, so this is unreachable; fail closed.
                        Some(Admitted::Map(..)) | None => return Ok(true),
                    }
                }
                Item::Ref(SelectedTypeRef::Declared(name)) => name.as_ref(),
                Item::Name(name) => name,
            };
            if !visited.insert(budget, name, MODEL)? {
                continue;
            }
            if self.event_types.contains_key(name) {
                return Ok(true);
            }
            if let Some(definition) = self.collection_types.get(name) {
                match definition {
                    SelectedTypeDefinition::Sequence(inner)
                    | SelectedTypeDefinition::Option(inner) => {
                        budget.push(&mut pending, Item::Ref(inner), MODEL)?;
                    }
                    SelectedTypeDefinition::Reference(_) => {}
                    SelectedTypeDefinition::Map(map) => {
                        budget.push(&mut pending, Item::Ref(&map.keys), MODEL)?;
                        budget.push(&mut pending, Item::Ref(&map.values), MODEL)?;
                    }
                }
            } else if self.record_types.contains_key(name) {
                let ancestors = self.ancestors(name, budget)?;
                for declaration in std::iter::once(name).chain(ancestors.iter().copied()) {
                    let Some(record) = self.field_owner(declaration) else {
                        continue;
                    };
                    for field in &record.fields {
                        match field.slot.type_ref.as_ref() {
                            Some(type_ref) => {
                                budget.push(&mut pending, Item::Ref(type_ref), MODEL)?;
                            }
                            // The document stage refuses a field without a
                            // `typeRef`, so this is unreachable; fail closed.
                            None => return Ok(true),
                        }
                    }
                }
            } else if let Some(positions) = self.tuple_types.get(name) {
                for type_ref in positions {
                    budget.push(&mut pending, Item::Ref(type_ref), MODEL)?;
                }
            } else if let Some(cases) = self.variant_types.get(name) {
                for case in cases.values() {
                    if let Some(type_ref) = case.payload.as_ref() {
                        budget.push(&mut pending, Item::Ref(type_ref), MODEL)?;
                    }
                }
            } else if !self.value_types.contains_key(name) && !self.object_types.contains_key(name)
            {
                // The document stage refuses a `typeRef` that names no
                // declaration, so this is unreachable; fail closed.
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The proper ancestors of `node` along its declared supertypes; one
    /// work unit per supertype edge followed.
    pub(super) fn ancestors(
        &self,
        node: &str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<SortedSet<&str>, ValidationFailure> {
        #[cfg(test)]
        probe::walked();
        let mut reached = SortedSet::new();
        let mut pending: Vec<&str> = match self.field_owner(node) {
            Some(declared) => {
                let mut pending = budget.vec(declared.supertypes.len(), MODEL)?;
                pending.extend(declared.supertypes.iter().map(AsRef::as_ref));
                pending
            }
            None => Vec::new(),
        };
        while let Some(supertype) = pending.pop() {
            budget.charge(1)?;
            if reached.insert(budget, supertype, MODEL)? {
                if let Some(declared) = self.field_owner(supertype) {
                    for next in &declared.supertypes {
                        budget.push(&mut pending, next.as_ref(), MODEL)?;
                    }
                }
            }
        }
        Ok(reached)
    }

    /// Whether `a` and `b` are one type or a chain of declared supertypes
    /// leads from one to the other (FR-151's conformance relation).
    pub(super) fn conforms(
        &self,
        a: &str,
        b: &str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<bool, ValidationFailure> {
        Ok(a == b
            || self.ancestors(a, budget)?.contains(b)
            || self.ancestors(b, budget)?.contains(a))
    }

    /// Whether `sub` is `sup` or a chain of declared supertypes leads from
    /// `sub` to `sup` (FR-151's conformance relation, one way).
    pub(super) fn conforms_to(
        &self,
        sub: &str,
        sup: &str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<bool, ValidationFailure> {
        Ok(sub == sup || self.ancestors(sub, budget)?.contains(sup))
    }

    /// Whether the context's unique effective operation reaches the exact
    /// declared family anchor through retained, ancestry-valid operation links.
    pub(super) fn operation_in_family(
        &self,
        context: &str,
        declaring: &str,
        name: &str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<bool, ValidationFailure> {
        if !self.conforms_to(context, declaring, budget)? {
            return Ok(false);
        }
        let Some(declared) = self.object_types.get(declaring) else {
            return Ok(false);
        };
        let mut anchor = None;
        for operation in &declared.operations {
            budget.charge(1)?;
            if member_name(&operation.identity) == name && anchor.replace(operation).is_some() {
                return Ok(false);
            }
        }
        let Some(anchor) = anchor else {
            return Ok(false);
        };
        let effective = match self.resolve(context, MemberKind::Operation, name, budget) {
            Ok(Resolved::Operation(operation)) => operation,
            Ok(Resolved::Field(_)) | Err(ModelFailure::Refused(_)) => return Ok(false),
            Err(ModelFailure::Limit(failure)) => return Err(failure),
        };
        // Every operation by identity; a repeated identity names its last.
        let total: usize = self
            .object_types
            .values()
            .map(|declared| declared.operations.len())
            .sum();
        let mut operations: Vec<(&str, usize, &str, &OperationDecl)> = budget.vec(total, MODEL)?;
        for (owner, declared) in &self.object_types {
            budget.charge(1)?;
            for operation in &declared.operations {
                budget.charge(1)?;
                operations.push((
                    operation.identity.as_ref(),
                    operations.len(),
                    owner.as_ref(),
                    operation,
                ));
            }
        }
        operations.sort_unstable_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(&b.1)));
        let find = |identity: &str| {
            let after = operations.partition_point(|row| row.0 <= identity);
            let row = operations.get(after.checked_sub(1)?)?;
            (row.0 == identity).then_some((row.2, row.3))
        };
        let mut current = effective.identity.as_ref();
        let mut seen: SortedSet<&str> = SortedSet::new();
        let mut reaches_anchor = false;
        loop {
            budget.charge(1)?;
            if !seen.insert(budget, current, MODEL)? {
                return Ok(false);
            }
            let Some((owner, operation)) = find(current) else {
                return Ok(false);
            };
            reaches_anchor |= operation.identity == anchor.identity;
            let Some(target) = operation.redefines.as_deref() else {
                return Ok(reaches_anchor);
            };
            budget.charge(1)?;
            let Some((target_owner, _)) = find(target) else {
                return Ok(false);
            };
            if owner == target_owner || !self.conforms_to(owner, target_owner, budget)? {
                return Ok(false);
            }
            current = target;
        }
    }

    /// The object type that declares the effective operation `name` of
    /// `context`: the context itself when it redefines the operation, else the
    /// nearest ancestor that does. `None` when the context has no unique
    /// effective operation of that name.
    pub(super) fn effective_operation_owner(
        &self,
        context: &str,
        name: &str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Option<&str>, ValidationFailure> {
        let effective = match self.resolve(context, MemberKind::Operation, name, budget) {
            Ok(Resolved::Operation(operation)) => operation,
            Ok(Resolved::Field(_)) | Err(ModelFailure::Refused(_)) => return Ok(None),
            Err(ModelFailure::Limit(failure)) => return Err(failure),
        };
        for (owner, declared) in &self.object_types {
            budget.charge(1 + units(declared.operations.len()))?;
            if declared
                .operations
                .iter()
                .any(|operation| operation.identity == effective.identity)
            {
                return Ok(Some(owner.as_ref()));
            }
        }
        Ok(None)
    }

    /// FR-322 step 3: the member of `kind` named `name` among the exposed
    /// effective members of the object, record or event type `node`; only an
    /// object type owns an operation. A field is selected from the field table
    /// built at admission, one work unit per exposed or hidden entry of that
    /// table; an operation walks the ancestors, and every ancestor edge, member
    /// and redefinition pair visited is one work unit.
    #[implements("FR-038-AC-640")]
    pub(super) fn resolve(
        &self,
        node: &str,
        kind: MemberKind,
        name: &str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Resolved<'_>, ModelFailure> {
        let Some((owner_node, declared)) = self
            .object_types
            .get_key_value(node)
            .or_else(|| self.record_types.get_key_value(node))
            .or_else(|| self.event_types.get_key_value(node))
        else {
            return Err(ModelRefusal::ineligible().into());
        };
        if kind == MemberKind::Operation && !self.object_types.contains_key(node) {
            return Err(ModelRefusal::ineligible().into());
        }
        if kind == MemberKind::Field {
            let Some(table) = self.fields.of(node) else {
                return Err(ModelRefusal::ineligible().into());
            };
            budget.charge(units(table.entries()))?;
            return match table.select(name) {
                Selected::One(field) => Ok(Resolved::Field(ResolvedField {
                    declaration: &field.decl,
                    member_type: field.member_type.as_ref(),
                })),
                Selected::Ambiguous => Err(ModelRefusal::ambiguous().into()),
                Selected::Absent => Err(ModelRefusal::ineligible().into()),
            };
        }
        let ancestors = self.ancestors(node, budget)?;
        let owners = std::iter::once((owner_node.as_ref(), declared)).chain(
            ancestors
                .iter()
                .filter_map(|ancestor| Some((*ancestor, self.field_owner(ancestor)?))),
        );
        let mut members: SortedMap<&str, Resolved<'_>> = SortedMap::new();
        let mut hidden: SortedSet<&str> = SortedSet::new();
        // (redefined target, order met, redefining member, redefining owner)
        let mut redefiners: Vec<(&str, usize, &str, &str)> = Vec::new();
        for (owner, declared) in owners {
            budget.charge(units(
                declared
                    .fields
                    .len()
                    .saturating_add(declared.operations.len()),
            ))?;
            let fields = declared.fields.iter().map(|field| {
                (
                    Resolved::Field(ResolvedField {
                        declaration: field,
                        member_type: None,
                    }),
                    field.redefines.as_deref(),
                    MemberKind::Field,
                )
            });
            let operations = declared.operations.iter().map(|operation| {
                (
                    Resolved::Operation(operation),
                    operation.redefines.as_deref(),
                    MemberKind::Operation,
                )
            });
            for (member, redefines, member_kind) in fields.chain(operations) {
                let identity = member.identity();
                if let Some(target) = redefines {
                    hidden.insert(budget, target, MODEL)?;
                    let met = redefiners.len();
                    budget.push(&mut redefiners, (target, met, identity, owner), MODEL)?;
                }
                if member_kind == kind {
                    members.insert(budget, identity, member, MODEL)?;
                }
            }
        }
        // The most-derived-redefiner rule: a redefiner of a target that a
        // redefiner in a more derived owner also redefines is hidden.
        redefiners.sort_unstable();
        let mut ancestry: SortedMap<&str, SortedSet<&str>> = SortedMap::new();
        let mut start = 0;
        while let Some(&(target, ..)) = redefiners.get(start) {
            let end = start
                + redefiners
                    .get(start..)
                    .unwrap_or_default()
                    .iter()
                    .take_while(|row| row.0 == target)
                    .count();
            let group = redefiners.get(start..end).unwrap_or_default();
            for (_, _, identity, owner) in group {
                for (_, _, _, other_owner) in group {
                    budget.charge(1)?;
                    if !ancestry.contains_key(other_owner) {
                        let of_other = self.ancestors(other_owner, budget)?;
                        ancestry.insert(budget, other_owner, of_other, MODEL)?;
                    }
                    if ancestry
                        .get(other_owner)
                        .is_some_and(|of_other| of_other.contains(owner))
                    {
                        hidden.insert(budget, identity, MODEL)?;
                    }
                }
            }
            start = end;
        }
        let mut matches = members
            .iter()
            .filter(|(identity, _)| !hidden.contains(**identity) && member_name(identity) == name)
            .map(|(_, member)| *member);
        match (matches.next(), matches.next()) {
            (Some(member), None) => Ok(member),
            (Some(_), Some(_)) => Err(ModelRefusal::ambiguous().into()),
            (None, _) => Err(ModelRefusal::ineligible().into()),
        }
    }

    /// FR-322 step 4's element type of a declared `typeRef`.
    pub(super) fn element_type(&self, type_ref: &SelectedTypeRef) -> Option<MemberType> {
        self.element_type_with_cost(type_ref, &mut NativeMemberTypeCost::new(None))
            .ok()
            .flatten()
    }

    pub(super) fn element_type_runtime(
        &self,
        type_ref: &SelectedTypeRef,
        budget: &mut NativeJoinBudget,
    ) -> Result<Option<super::native_join_storage::Leased<MemberType>>, RuntimeTypeBudgetDenied> {
        let mut cost = NativeMemberTypeCost::new(Some(budget));
        let element = self.element_type_with_cost(type_ref, &mut cost)?;
        Ok(element.map(|element| cost.finish(element)))
    }

    #[implements("FR-038-AC-686", "FR-040-AC-40", "FSpec-FR-341-AC-28")]
    pub(super) fn element_type_with_cost<C: MemberTypeTraversalCost>(
        &self,
        type_ref: &SelectedTypeRef,
        cost: &mut C,
    ) -> Result<Option<MemberType>, C::Error> {
        cost.storage(
            2,
            (size_of::<Vec<&str>>() + size_of::<Vec<SelectedValueLayer>>()) as u128,
        )?;
        let mut current = type_ref;
        let mut seen: Vec<&str> = Vec::new();
        let mut layers = Vec::new();
        let mut clock_reference = false;
        let mut clock_map = false;
        while let SelectedTypeRef::Declared(name) = current {
            cost.work(1)?;
            let Some(definition) = cost.lookup(&self.collection_types, name)? else {
                break;
            };
            // Native joins charged the name and entry together, including on a
            // repeat. Only the new entry's borrowed reference occupies bytes.
            cost.storage(runtime_text_storage(name).saturating_add(1), 0)?;
            let Err(at) = search_type_names(&seen, name, cost)? else {
                return Ok(None);
            };
            cost.detail_work((seen.len() - at) as u128 + 1)?;
            cost.storage(0, size_of::<&str>() as u128)?;
            grow_type_list(&mut seen, cost)?;
            seen.insert(at, name);
            match definition {
                SelectedTypeDefinition::Sequence(inner) | SelectedTypeDefinition::Option(inner) => {
                    let layer = match definition {
                        SelectedTypeDefinition::Sequence(_) => SelectedValueLayer::Sequence,
                        _ => SelectedValueLayer::Option,
                    };
                    cost.detail_work(1)?;
                    cost.storage(1, size_of::<SelectedValueLayer>() as u128)?;
                    grow_type_list(&mut layers, cost)?;
                    layers.push(layer);
                    current = inner;
                }
                // A reference type over `Clock` is a data member of type
                // `Reference<Clock>`, never the clock itself.
                SelectedTypeDefinition::Reference(SelectedTypeRef::Native(
                    NativeTypeRef::Clock,
                )) => {
                    clock_reference = true;
                    break;
                }
                SelectedTypeDefinition::Reference(target) => {
                    current = target;
                }
                SelectedTypeDefinition::Map(map) => {
                    clock_map = true;
                    current = &map.values;
                }
            }
        }
        let seen_bytes = seen.capacity() * size_of::<&str>();
        drop(seen);
        cost.release(seen_bytes);
        let leaf = if clock_reference {
            cost.storage(1, size_of::<MemberType>() as u128)?;
            Some(MemberType::ClockReference)
        } else {
            self.element_type_leaf(current, cost)?
        };
        let Some(mut element) = leaf else {
            return Ok(None);
        };
        if clock_map {
            // A clock-only map has no data node. Keep the resolved clock
            // marker without introducing a map value type; maps with a data
            // leaf retain their existing unresolved value-type outcome.
            let layer_bytes = layers.capacity() * size_of::<SelectedValueLayer>();
            drop(layers);
            cost.release(layer_bytes);
            return Ok(matches!(element, MemberType::Clock).then_some(element));
        }
        while !layers.is_empty() {
            cost.detail_work(1)?;
            let Some(layer) = layers.pop() else { break };
            let wrapper_bytes = size_of::<MemberType>();
            element = match layer {
                SelectedValueLayer::Option => {
                    cost.storage(2, wrapper_bytes as u128)?;
                    cost.reserve(wrapper_bytes)?;
                    MemberType::Option(Box::new(element))
                }
                SelectedValueLayer::Sequence => {
                    cost.storage(2, wrapper_bytes as u128)?;
                    cost.reserve(wrapper_bytes)?;
                    MemberType::Collection {
                        kind: CollectionKind::Sequence,
                        element: Box::new(element),
                        bounds: None,
                    }
                }
                SelectedValueLayer::Map => return Ok(None),
            };
        }
        let layer_bytes = layers.capacity() * size_of::<SelectedValueLayer>();
        drop(layers);
        cost.release(layer_bytes);
        Ok(Some(element))
    }

    /// A Duration member has no type when its chosen owner declares no `s`
    /// node. Distinguish that missing name from a present but invalid `s`.
    pub(super) fn duration_unit_absent(
        &self,
        type_ref: &SelectedTypeRef,
        budget: &mut Budget<'_, '_>,
    ) -> Result<bool, ValidationFailure> {
        let mut current = type_ref;
        let mut seen: Vec<&str> = Vec::new();
        while let SelectedTypeRef::Declared(name) = current {
            if seen.contains(&name.as_ref()) {
                return Ok(false);
            }
            budget.push(&mut seen, name.as_ref(), "member_type")?;
            match self.collection_types.get(name) {
                Some(
                    SelectedTypeDefinition::Sequence(items) | SelectedTypeDefinition::Option(items),
                ) => current = items,
                _ => break,
            }
        }
        if !matches!(current, SelectedTypeRef::Native(NativeTypeRef::Duration)) {
            return Ok(false);
        }
        let unit_name = if self.own_seconds_declared {
            budget.concat(
                &["ix://filament/unit/", &self.identity, "/s"],
                "member_type",
            )?
        } else {
            budget.concat(&["ix://filament/unit/s"], "member_type")?
        };
        Ok(!self.unit_refs.contains_key(unit_name.as_str()))
    }

    fn duration_unit_node<C: MemberTypeTraversalCost>(
        &self,
        cost: &mut C,
    ) -> Result<Option<&CheckedNodeId>, C::Error> {
        const UNIT_PREFIX: &str = "ix://filament/unit/";
        let parts = if self.own_seconds_declared {
            [
                DURATION_RESOLVED_PREFIX,
                UNIT_PREFIX,
                self.identity.as_ref(),
                "/s",
            ]
        } else {
            [DURATION_RESOLVED_PREFIX, UNIT_PREFIX, "", "s"]
        };
        // Compute the single buffer's footprint from borrowed parts. Both its
        // inspection and ownership are payable before construction or lookup.
        let key_storage = super::native_join_storage::text_parts(&parts);
        let bytes = parts.iter().map(|part| part.len()).sum::<usize>();
        cost.work(1)?;
        cost.text_length(bytes)?;
        cost.storage(key_storage, (size_of::<String>() + bytes) as u128)?;
        cost.reserve(bytes)?;
        let key = parts.concat();
        let found = cost.lookup(&self.unit_refs, &key);
        drop(key);
        cost.release(bytes);
        found
    }

    fn element_type_leaf<C: MemberTypeTraversalCost>(
        &self,
        type_ref: &SelectedTypeRef,
        cost: &mut C,
    ) -> Result<Option<MemberType>, C::Error> {
        cost.work(1)?;
        let member_bytes = size_of::<MemberType>();
        let type_ref = match type_ref {
            SelectedTypeRef::Map(_, _) => return Ok(None),
            SelectedTypeRef::Unit(name) => {
                let Some(node) = cost.lookup(&self.unit_refs, name)? else {
                    return Ok(None);
                };
                return Ok(Some(MemberType::Quantity(cost.clone_node(
                    node,
                    1,
                    member_bytes,
                )?)));
            }
            SelectedTypeRef::Native(native) => {
                let scalar: fn() -> MemberType = match native {
                    NativeTypeRef::Boolean => || MemberType::Boolean,
                    NativeTypeRef::Integer => || MemberType::Integer,
                    NativeTypeRef::Float32 => || MemberType::Float32,
                    NativeTypeRef::Float64 => || MemberType::Float64,
                    NativeTypeRef::String => || MemberType::String,
                    NativeTypeRef::Uuid => || MemberType::Uuid,
                    NativeTypeRef::Timestamp => || MemberType::Timestamp,
                    NativeTypeRef::Bytes => || MemberType::Bytes,
                    NativeTypeRef::JsonObject => || MemberType::JsonObject,
                    NativeTypeRef::Clock => || MemberType::Clock,
                    NativeTypeRef::Duration => {
                        let Some(node) = self.duration_unit_node(cost)? else {
                            return Ok(None);
                        };
                        return Ok(Some(MemberType::Quantity(cost.clone_node(
                            node,
                            1,
                            member_bytes,
                        )?)));
                    }
                    NativeTypeRef::Rational | NativeTypeRef::Decimal | NativeTypeRef::Text => {
                        return Ok(None)
                    }
                };
                cost.storage(1, member_bytes as u128)?;
                return Ok(Some(scalar()));
            }
            SelectedTypeRef::Declared(name) => name.as_ref(),
        };
        if let Some(bounds) = cost.lookup(&self.value_types, type_ref)? {
            let Some(bounds) = bounds.as_ref() else {
                return Ok(None);
            };
            return Ok(Some(match bounds {
                ValueBounds::Integer(range) => {
                    cost.storage(1, member_bytes as u128)?;
                    MemberType::IntRange(*range)
                }
                ValueBounds::Decimal(bounds) => {
                    cost.storage(1, member_bytes as u128)?;
                    MemberType::DecimalRange(*bounds)
                }
                ValueBounds::Rational(bounds, None) => {
                    cost.storage(1, member_bytes as u128)?;
                    MemberType::RationalRange(*bounds)
                }
                ValueBounds::Rational(bounds, Some(unit)) => {
                    MemberType::CarriedRational(*bounds, cost.clone_node(unit, 1, member_bytes)?)
                }
                ValueBounds::Text(bounds) => {
                    let bytes = bounds.profile.len();
                    cost.text_length(bytes)?;
                    cost.storage(
                        runtime_text_storage(&bounds.profile).saturating_add(1),
                        member_bytes as u128 + bytes as u128,
                    )?;
                    if bytes != 0 {
                        cost.reserve(bytes)?;
                    }
                    MemberType::TextBounds(bounds.clone())
                }
            }));
        }
        let (form, member): (_, fn(CheckedNodeId) -> MemberType) =
            if cost.lookup(&self.record_types, type_ref)?.is_some() {
                (DeclarationForm::RecordValueType, MemberType::Record)
            } else if cost.lookup(&self.tuple_types, type_ref)?.is_some() {
                (DeclarationForm::TupleValueType, MemberType::Tuple)
            } else if cost.lookup(&self.variant_types, type_ref)?.is_some() {
                (DeclarationForm::VariantType, MemberType::Variant)
            } else if let Some(object) = cost.lookup(&self.object_types, type_ref)? {
                if object.interface {
                    return Ok(None);
                }
                let form = if search_type_names(self.state_machines.as_slice(), type_ref, cost)?
                    .is_ok()
                {
                    DeclarationForm::StateMachine
                } else if search_type_names(self.processes.as_slice(), type_ref, cost)?.is_ok() {
                    DeclarationForm::Process
                } else {
                    DeclarationForm::ObjectType
                };
                (form, MemberType::Reference)
            } else {
                return Ok(None);
            };
        Ok(Some(member(
            self.member_type_declaration(form, type_ref, cost)?,
        )))
    }

    fn member_type_declaration<C: MemberTypeTraversalCost>(
        &self,
        form: DeclarationForm,
        node: &str,
        cost: &mut C,
    ) -> Result<CheckedNodeId, C::Error> {
        // The native logical charge has always covered the complete declaration.
        // Owned bytes and reservations follow the distinct path and text allocations.
        let texts = [form.tag(), form.form(), node];
        cost.storage(
            runtime_declaration_storage(&self.identity, form, node),
            (size_of::<MemberType>() + texts.len() * size_of::<CheckedNodePathSegment>()) as u128,
        )?;
        let mut path = Vec::new();
        cost.grow(&mut path, texts.len())?;
        for text in texts {
            path.push(CheckedNodePathSegment::Name(copy_declaration_text(
                text, cost,
            )?));
        }
        let package = copy_declaration_text(&self.identity, cost)?;
        Ok(CheckedNodeId {
            package,
            path,
            ordinal: 0,
        })
    }

    /// The bound of the package map type `type_ref` names, when it names one.
    pub(super) fn map_bound(&self, type_ref: &SelectedTypeRef) -> Option<MapBound> {
        let SelectedTypeRef::Declared(name) = type_ref else {
            return None;
        };
        match self.collection_types.get(name)? {
            SelectedTypeDefinition::Map(map) => Some(map.bound),
            _ => None,
        }
    }

    /// Render the selected field type used by a timed clock-place path.
    #[ix_trace_rs::string_edge]
    pub(super) fn clock_type_name_in(
        &self,
        type_ref: &SelectedTypeRef,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Option<String>, ValidationFailure> {
        let mut current = type_ref;
        let mut seen: Vec<&str> = Vec::new();
        let mut layers = Vec::new();
        while let SelectedTypeRef::Declared(name) = current {
            let Some(definition) = self.collection_types.get(name) else {
                break;
            };
            if seen.contains(&name.as_ref()) {
                return Ok(None);
            }
            budget.push(&mut seen, name.as_ref(), "clock_type")?;
            match definition {
                SelectedTypeDefinition::Sequence(items) => {
                    budget.push(
                        &mut layers,
                        (SelectedValueLayer::Sequence, ""),
                        "clock_type",
                    )?;
                    current = items;
                }
                SelectedTypeDefinition::Map(map) => {
                    let key = map
                        .keys_name
                        .strip_prefix(NATIVE_PREFIX)
                        .unwrap_or(&map.keys_name);
                    budget.push(&mut layers, (SelectedValueLayer::Map, key), "clock_type")?;
                    current = &map.values;
                }
                SelectedTypeDefinition::Option(_) | SelectedTypeDefinition::Reference(_) => {
                    return Ok(None);
                }
            }
        }
        let Some(mut rendered) = (match current {
            SelectedTypeRef::Native(NativeTypeRef::Clock) => {
                Some(budget.concat(&["ix://filament/native/Clock"], "clock_type")?)
            }
            SelectedTypeRef::Native(NativeTypeRef::Text) => {
                Some(budget.concat(&["ix://filament/native/Text"], "clock_type")?)
            }
            SelectedTypeRef::Native(_) => None,
            SelectedTypeRef::Unit(name) => Some(budget.concat(&[name], "clock_type")?),
            SelectedTypeRef::Map(key, value) => {
                Some(budget.concat(&["Map<", key, ", ", value, ">"], "clock_type")?)
            }
            SelectedTypeRef::Declared(name) => Some(budget.concat(&[name], "clock_type")?),
        }) else {
            return Ok(None);
        };
        for (layer, key) in layers.into_iter().rev() {
            rendered = match layer {
                SelectedValueLayer::Sequence => {
                    budget.concat(&["Sequence<", &rendered, ">"], "clock_type")?
                }
                SelectedValueLayer::Map => {
                    budget.concat(&["Map<", key, ", ", &rendered, ">"], "clock_type")?
                }
                SelectedValueLayer::Option => return Ok(None),
            };
        }
        Ok(Some(rendered))
    }

    /// The member a `tuple(index)` or `union(case)` clock-place step names
    /// under the declaring type `declaring`: its selected identity and the
    /// rendering of its declared type, or `None` when the declaring type has
    /// no such position or case, or the member has no clock-path rendering
    /// (a nullary case, a data type no path continues through).
    #[ix_trace_rs::string_edge]
    pub(super) fn aggregate_step_member(
        &self,
        declaring: &str,
        tuple_index: Option<u64>,
        case: Option<&str>,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Option<(String, String)>, ValidationFailure> {
        let (identity, type_ref) = match (tuple_index, case) {
            (Some(index), None) => {
                let Some(positions) = self.tuple_types.get(declaring) else {
                    return Ok(None);
                };
                let Ok(index) = usize::try_from(index) else {
                    return Ok(None);
                };
                let Some(type_ref) = positions.get(index) else {
                    return Ok(None);
                };
                let ordinal = index.to_string();
                (
                    budget.concat(&[declaring, "/p", &ordinal], "clock_path")?,
                    type_ref,
                )
            }
            (None, Some(case)) => {
                let Some(selected) = self
                    .variant_types
                    .get(declaring)
                    .and_then(|cases| cases.get(case))
                else {
                    return Ok(None);
                };
                let Some(type_ref) = selected.payload.as_ref() else {
                    return Ok(None);
                };
                (
                    budget.concat(&[&selected.identity], "clock_path")?,
                    type_ref,
                )
            }
            _ => return Ok(None),
        };
        Ok(self
            .clock_type_name_in(type_ref, budget)?
            .map(|rendered| (identity, rendered)))
    }

    /// Whether the declared tuple, variant or record `name` carries a `Clock` at any
    /// depth, through nested tuples, variants, options, records and collection
    /// element types.
    /// FR-322 refuses `=` and `!=` over such a value because equality would
    /// read its clocks. Every list the walk grows is paid through `budget`.
    pub(super) fn bears_clock<'a>(
        &'a self,
        name: &'a str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<bool, ValidationFailure> {
        let mut pending: Vec<&'a str> = Vec::new();
        budget.push(&mut pending, name, "clock_bearing")?;
        let mut seen: Vec<&'a str> = Vec::new();
        while let Some(name) = pending.pop() {
            if seen.contains(&name) {
                continue;
            }
            budget.push(&mut seen, name, "clock_bearing")?;
            if let Some(positions) = self.tuple_types.get(name) {
                for position in positions {
                    if self.member_bears_clock(position, &mut pending, budget)? {
                        return Ok(true);
                    }
                }
            }
            if let Some(cases) = self.variant_types.get(name) {
                for payload in cases.values().filter_map(|case| case.payload.as_ref()) {
                    if self.member_bears_clock(payload, &mut pending, budget)? {
                        return Ok(true);
                    }
                }
            }
            if let Some(record) = self.record_types.get(name) {
                for member in record
                    .fields
                    .iter()
                    .filter_map(|f| f.slot.type_ref.as_ref())
                {
                    if self.member_bears_clock(member, &mut pending, budget)? {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// Whether one position or payload type is a `Clock` through its
    /// collection layers; a declared tuple or variant it reaches is queued.
    fn member_bears_clock<'a>(
        &'a self,
        member: &'a SelectedTypeRef,
        pending: &mut Vec<&'a str>,
        budget: &mut Budget<'_, '_>,
    ) -> Result<bool, ValidationFailure> {
        let mut current = member;
        // A collection chain longer than the collection table repeats a layer.
        for _ in 0..=self.collection_types.len() {
            match current {
                SelectedTypeRef::Native(NativeTypeRef::Clock) => return Ok(true),
                SelectedTypeRef::Declared(next) => match self.collection_types.get(next) {
                    Some(SelectedTypeDefinition::Sequence(items)) => current = items,
                    Some(SelectedTypeDefinition::Map(map)) => current = &map.values,
                    Some(SelectedTypeDefinition::Option(inner)) => current = inner,
                    Some(SelectedTypeDefinition::Reference(_)) => return Ok(false),
                    None => {
                        budget.push(pending, next.as_ref(), "clock_bearing")?;
                        return Ok(false);
                    }
                },
                _ => return Ok(false),
            }
        }
        Ok(false)
    }

    /// FR-322 step 4 over one declared `typeRef` and multiplicity; `None`
    /// when the tables give the slot no type.
    pub(super) fn slot_type(&self, slot: &TypedSlot) -> Option<MemberType> {
        self.slot_type_inner(slot, &mut NativeMemberTypeCost::new(None)).ok().flatten()
    }

    #[implements("FR-322-AC-478", "FR-040-AC-40", "FSpec-FR-154-AC-52")]
    fn slot_type_inner(
        &self,
        slot: &TypedSlot,
        cost: &mut NativeMemberTypeCost<'_>,
    ) -> Result<Option<MemberType>, RuntimeTypeBudgetDenied> {
        let Some(type_ref) = slot.type_ref.as_ref() else {
            return Ok(None);
        };
        let element = match slot.decimal {
            Some(bounds) => {
                cost.detail_work(1)?;
                Some(MemberType::DecimalRange(bounds))
            }
            None => self.element_type_with_cost(type_ref, cost)?,
        };
        let Some(element) = element else {
            return Ok(None);
        };
        let multiplicity = slot.multiplicity;
        let mut member = if (multiplicity.lower, multiplicity.upper) == (1, Some(1)) {
            element
        } else {
            let kind = CollectionKind::of(multiplicity.ordered, multiplicity.unique);
            let bounds = match (multiplicity.lower, multiplicity.upper) {
                (0, None) => None,
                (_, None) => return Ok(None),
                (lower, Some(upper)) => Some((lower, upper)),
            };
            cost.reserve(size_of::<MemberType>())?;
            MemberType::Collection {
                kind,
                element: Box::new(element),
                bounds,
            }
        };
        if slot.optional {
            cost.reserve(size_of::<MemberType>())?;
            member = MemberType::Option(Box::new(member));
        }
        Ok(Some(member))
    }

    /// A field's type. Timed clock collections retain optionality on each
    /// selected clock element; other optional fields wrap the whole slot.
    #[cfg(test)]
    pub(super) fn field_type(&self, field: &FieldDecl) -> Option<MemberType> {
        let slot = self.slot_type(&field.slot)?;
        Some(match (field.optional, field.slot.type_ref.as_ref(), slot) {
            (
                true,
                Some(SelectedTypeRef::Native(NativeTypeRef::Clock)),
                MemberType::Collection {
                    kind,
                    element,
                    bounds,
                },
            ) => MemberType::Collection {
                kind,
                element: Box::new(MemberType::Option(element)),
                bounds,
            },
            (true, _, slot) => MemberType::Option(Box::new(slot)),
            (false, _, slot) => slot,
        })
    }

    pub(super) fn slot_type_runtime(
        &self,
        slot: &TypedSlot,
        budget: &mut NativeJoinBudget,
    ) -> Result<Option<super::native_join_storage::Leased<MemberType>>, RuntimeTypeBudgetDenied> {
        let mut cost = NativeMemberTypeCost::new(Some(budget));
        let element = self.slot_type_inner(slot, &mut cost)?;
        Ok(element.map(|element| cost.finish(element)))
    }

    /// Checked binder types of one record in effective field order.
    pub(super) fn record_binder_types(
        &self,
        record: &str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Option<RecordBinderTypes>, ValidationFailure> {
        if !self.record_types.contains_key(record) {
            return Ok(None);
        }
        let Some(fields) = self.fields.of(record) else {
            return Ok(None);
        };
        fields.binder_types(&self.checked_package, budget)
    }

    /// Checked receiver, parameter and optional result binder types of the
    /// effective operation on the named object type, including inheritance.
    /// `with_result` false leaves out the trailing result type (FSpec FR-432
    /// "The binder record of an abstract node": a `recommend` has no `result`).
    pub(super) fn effective_operation_binder_types_with(
        &self,
        object: &str,
        name: &str,
        with_result: bool,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Option<Vec<CheckedNodeId>>, ValidationFailure> {
        if self.state_machines.contains(object) {
            return Ok(None);
        }
        self.model_operation_binder_types_with(object, name, with_result, budget)
    }

    /// Checked receiver and member signature of an effective model operation.
    pub(super) fn model_operation_binder_types(
        &self,
        object: &str,
        name: &str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Option<Vec<CheckedNodeId>>, ValidationFailure> {
        self.model_operation_binder_types_with(object, name, true, budget)
    }

    /// As [`Self::model_operation_binder_types`]; `with_result` false leaves
    /// out the trailing result type.
    pub(super) fn model_operation_binder_types_with(
        &self,
        object: &str,
        name: &str,
        with_result: bool,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Option<Vec<CheckedNodeId>>, ValidationFailure> {
        let Some(declaration) = self.object_types.get(object) else {
            return Ok(None);
        };
        let operation = match self.resolve(object, MemberKind::Operation, name, budget) {
            Ok(Resolved::Operation(operation)) => operation,
            Ok(Resolved::Field(_)) | Err(ModelFailure::Refused(_)) => return Ok(None),
            Err(ModelFailure::Limit(failure)) => return Err(failure),
        };
        let form = if self.state_machines.contains(object) {
            DeclarationForm::StateMachine
        } else if self.processes.contains(object) {
            DeclarationForm::Process
        } else if declaration.interface {
            DeclarationForm::SystemsInterface
        } else {
            DeclarationForm::ObjectType
        };
        let object_id = declaration_id_in(&self.identity, form, object, budget)?;
        let Some(receiver) =
            MemberType::Reference(object_id).node_id_in(&self.checked_package, budget)?
        else {
            return Ok(None);
        };
        let mut types = budget.vec(
            1 + operation.parameters.len() + usize::from(with_result && operation.result.is_some()),
            "operation_binders",
        )?;
        types.push(receiver);
        for parameter in &operation.parameters {
            let Some(parameter_type) =
                self.slot_type_charged(parameter, false, budget, "member_type")?
            else {
                return Ok(None);
            };
            let Some(parameter_type) = parameter_type.node_id_in(&self.checked_package, budget)?
            else {
                return Ok(None);
            };
            types.push(parameter_type);
        }
        if let Some(result) = operation.result.as_ref().filter(|_| with_result) {
            let Some(result_type) = self.slot_type_charged(result, false, budget, "member_type")?
            else {
                return Ok(None);
            };
            let Some(result_type) = result_type.node_id_in(&self.checked_package, budget)? else {
                return Ok(None);
            };
            types.push(result_type);
        }
        Ok(Some(types))
    }

    /// Candidate names, including ambiguous names, before effective-member
    /// resolution, in ascending order without repeats.
    pub(super) fn operation_candidate_names(
        &self,
        object: &str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Vec<Box<str>>, ValidationFailure> {
        let ancestors = self.ancestors(object, budget)?;
        let declared_by = |node: &str| self.object_types.get(node);
        let total: usize = std::iter::once(object)
            .chain(ancestors.iter().copied())
            .filter_map(declared_by)
            .map(|declared| declared.operations.len())
            .sum();
        // The names are borrowed from the declarations until the owned list
        // is made at the exact size the distinct ones need.
        let mut names: Vec<&str> = budget.vec(total, MODEL)?;
        for node in std::iter::once(object).chain(ancestors.iter().copied()) {
            if let Some(declared) = declared_by(node) {
                budget.charge(units(declared.operations.len()))?;
                names.extend(
                    declared
                        .operations
                        .iter()
                        .map(|operation| member_name(&operation.identity)),
                );
            }
        }
        names.sort_unstable();
        names.dedup();
        let mut owned = budget.vec(names.len(), MODEL)?;
        for name in names {
            owned.push(budget.text(name, MODEL)?);
        }
        Ok(owned)
    }

    /// Names of the effective operations reachable from one model type.
    pub(super) fn effective_operation_names(
        &self,
        object: &str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Vec<Box<str>>, ValidationFailure> {
        let mut names = self.operation_candidate_names(object, budget)?;
        let mut kept = 0;
        for at in 0..names.len() {
            let Some(name) = names.get(at) else {
                break;
            };
            match self.resolve(object, MemberKind::Operation, name, budget) {
                Ok(Resolved::Operation(_)) => {
                    names.swap(kept, at);
                    kept += 1;
                }
                Ok(Resolved::Field(_)) | Err(ModelFailure::Refused(_)) => {}
                Err(ModelFailure::Limit(failure)) => return Err(failure),
            }
        }
        names.truncate(kept);
        Ok(names)
    }
}

/// FR-322 step 2's owner of one model declaration node.
#[derive(Clone, Copy, Debug)]
pub(super) struct Owner<'m> {
    pub(super) package: &'m DomainModel,
    pub(super) form: DeclarationForm,
    /// The declaration's IR node identity.
    pub(super) node: &'m str,
    /// The index of `package` among the selected packages.
    pub(super) selection: usize,
}

/// One effective operation of a selected model declaration.
pub(super) struct ModelOperationClass {
    pub(super) object: Box<str>,
    pub(super) operation: Box<str>,
    pub(super) node: CheckedNodeId,
    pub(super) binder_types: Option<Vec<CheckedNodeId>>,
}

/// The authored structural node of one selected declaration, and who owns it.
#[derive(Debug)]
struct DeclaredRow<'m> {
    key: CheckedNodeId,
    owner: Owner<'m>,
    /// The graph position of the authored node.
    position: usize,
}

/// Every selected declaration's model declaration node key: the rows once,
/// and two sorted tables of row numbers, one by key and one by the selected
/// package, declaration and form.
#[derive(Debug, Default)]
pub(super) struct ModelOwners<'m> {
    rows: Vec<DeclaredRow<'m>>,
    by_key: Vec<usize>,
    by_declaration: Vec<usize>,
    /// The identity of every selected domain package, sorted.
    identities: Vec<&'m str>,
    /// Every selected domain package, as read.
    models: &'m [DomainModel],
}

impl<'m> ModelOwners<'m> {
    /// Selected model documents in their authenticated selection order.
    pub(super) fn selected_models(&self) -> impl Iterator<Item = (usize, &'m DomainModel)> + '_ {
        self.models.iter().enumerate()
    }
    #[implements("FSpec-FR-322-AC-553")]
    pub(super) fn variant_is_enum(&self, key: &CheckedNodeId) -> bool {
        let Some(owner) = self.owner_by_key(key) else {
            return false;
        };
        if owner.form != DeclarationForm::VariantType {
            return false;
        }
        owner
            .package
            .variant_types
            .get(owner.node)
            .is_some_and(|cases| cases.values().all(|case| case.payload.is_none()))
    }

    /// The selected variant's family, determined by its retained payload types.
    pub(super) fn variant_family(&self, key: &CheckedNodeId) -> Option<&'static str> {
        let owner = self.owner_by_key(key)?;
        if owner.form != DeclarationForm::VariantType {
            return None;
        }
        let cases = owner.package.variant_types.get(owner.node)?;
        Some(if cases.values().any(|case| case.payload.is_some()) {
            "union"
        } else {
            "enum"
        })
    }

    /// Whether any selected domain package declares an event type.
    pub(super) fn selects_events(&self) -> bool {
        self.models
            .iter()
            .any(|model| !model.event_types.is_empty())
    }

    /// Whether a value of the selected declaration `key` can hold an event
    /// value.
    pub(super) fn holds_event(
        &self,
        key: &CheckedNodeId,
        meter: &mut WorkMeter<'_>,
    ) -> Result<bool, ValidationFailure> {
        let Some(owner) = self.owner_by_key(key) else {
            return Ok(false);
        };
        let mut budget = Budget::new(meter, owner.package.root, owner.package.bytes);
        owner.package.holds_event(owner.node, &mut budget)
    }

    /// Whether the selected tuple or variant `key` carries a `Clock`.
    pub(super) fn bears_clock(
        &self,
        key: &CheckedNodeId,
        meter: &mut WorkMeter<'_>,
    ) -> Result<bool, ValidationFailure> {
        let Some(owner) = self.owner_by_key(key) else {
            return Ok(false);
        };
        if !matches!(
            owner.form,
            DeclarationForm::TupleValueType
                | DeclarationForm::VariantType
                | DeclarationForm::RecordValueType
        ) {
            return Ok(false);
        }
        let mut budget = Budget::new(meter, owner.package.root, owner.package.bytes);
        owner.package.bears_clock(owner.node, &mut budget)
    }

    /// The selected domain package of `identity`.
    pub(super) fn model(&self, identity: &str) -> Option<&'m DomainModel> {
        self.models
            .iter()
            .find(|model| model.identity.as_ref() == identity)
    }

    /// Whether a domain package of `identity` is selected.
    pub(super) fn selects(&self, identity: &str) -> bool {
        self.identities.binary_search(&identity).is_ok()
    }

    /// The row whose key is `key`.
    fn row_by_key(&self, key: &CheckedNodeId) -> Option<&DeclaredRow<'m>> {
        let after = self.by_key.partition_point(|&at| {
            self.rows
                .get(at)
                .is_some_and(|row| row.key.cmp(key) != std::cmp::Ordering::Greater)
        });
        let row = self.rows.get(*self.by_key.get(after.checked_sub(1)?)?)?;
        (row.key.cmp(key) == std::cmp::Ordering::Equal).then_some(row)
    }

    pub(super) fn owner_by_key(&self, key: &CheckedNodeId) -> Option<Owner<'m>> {
        self.row_by_key(key).map(|row| row.owner)
    }

    /// The exact admitted node for a selected model declaration.
    pub(super) fn declaration_id(
        &self,
        identity: &str,
        node: &str,
        form: DeclarationForm,
    ) -> Option<&CheckedNodeId> {
        let order = |row: &DeclaredRow<'_>| {
            (
                row.owner.package.identity.as_ref(),
                row.owner.node,
                row.owner.form,
            )
                .cmp(&(identity, node, form))
        };
        let after = self.by_declaration.partition_point(|&at| {
            self.rows
                .get(at)
                .is_some_and(|row| order(row) != std::cmp::Ordering::Greater)
        });
        let row = self
            .rows
            .get(*self.by_declaration.get(after.checked_sub(1)?)?)?;
        (order(row) == std::cmp::Ordering::Equal).then_some(&row.key)
    }

    /// Effective operation names, declaration nodes and checked binder records
    /// for one selected domain package. A model member has no node of its own.
    pub(super) fn operation_classes(
        &self,
        identity: &str,
        meter: &mut super::WorkMeter,
    ) -> Result<Vec<ModelOperationClass>, ValidationFailure> {
        let mut classes = Vec::new();
        for row in self.by_key.iter().filter_map(|&at| self.rows.get(at)) {
            let (id, owner) = (&row.key, &row.owner);
            if owner.package.identity.as_ref() != identity
                || !matches!(
                    owner.form,
                    DeclarationForm::ObjectType
                        | DeclarationForm::StateMachine
                        | DeclarationForm::Process
                        | DeclarationForm::SystemsInterface
                )
            {
                continue;
            }
            let mut budget = Budget::new(meter, owner.package.root, owner.package.bytes);
            let names = owner
                .package
                .effective_operation_names(owner.node, &mut budget)?;
            for name in names {
                let binder =
                    owner
                        .package
                        .model_operation_binder_types(owner.node, &name, &mut budget)?;
                let object = budget.text(member_name(owner.node), "operation_class")?;
                let node = budget.clone_id(id, "operation_class")?;
                budget.push(
                    &mut classes,
                    ModelOperationClass {
                        object,
                        operation: name,
                        node,
                        binder_types: binder,
                    },
                    "operation_class",
                )?;
            }
        }
        Ok(classes)
    }
    pub(super) fn refinement_object_fields(
        &self,
        key: &crate::checked_package::shared::CheckedNodeId,
    ) -> Option<&[Box<str>]> {
        let owner = &self.row_by_key(key)?.owner;
        if owner.form != DeclarationForm::ObjectType {
            return None;
        }
        owner.package.fields.exposed_names(owner.node)
    }
    #[cfg(test)]
    /// Recomputes the key of every selected model declaration
    /// of each admitted document; `charge` is called once per key. Nothing
    /// is charged to a read-storage budget.
    pub(super) fn new<Body>(
        models: &'m [DomainModel],
        nodes: &[CheckedSemanticNodeV2<Body>],
        mut charge: impl FnMut(usize) -> Result<(), ValidationFailure>,
    ) -> Result<Self, ValidationFailure> {
        let mut meter = WorkMeter::new(u64::MAX);
        let mut budget = Budget::node(&mut meter, 0);
        Self::build(models, nodes, &mut budget, |_, root| charge(root))
    }

    /// [`Self::new`], with every allocation requested of `budget` at
    /// `PackageRead(Graph, node)` before it is made: the tables at the
    /// first node, each owned key at the node it names. `visit` is called
    /// once per key with the selected package's root.
    pub(super) fn build<Body>(
        models: &'m [DomainModel],
        nodes: &[CheckedSemanticNodeV2<Body>],
        budget: &mut Budget<'_, '_>,
        mut visit: impl FnMut(&mut Budget<'_, '_>, usize) -> Result<(), ValidationFailure>,
    ) -> Result<Self, ValidationFailure> {
        const F: &str = "model";
        let owned = |candidate: &CheckedSemanticNodeV2<Body>| {
            matches!(candidate.owner, Some(CheckedNodeOwner::Model { .. }))
        };
        budget.set_index(0);
        // The authored nodes by (package, declaration) and graph position.
        let mut authored: Vec<(&str, &str, usize)> =
            budget.vec(nodes.iter().filter(|candidate| owned(candidate)).count(), F)?;
        for (position, candidate) in nodes.iter().enumerate() {
            if let Some(CheckedNodeOwner::Model { identity, node }) = &candidate.owner {
                authored.push((identity.as_ref(), node.as_ref(), position));
            }
        }
        authored.sort_unstable();
        let declared: usize = models
            .iter()
            .map(|package| {
                package.object_types.len()
                    + package.relationships.len()
                    + package.relation_nodes.len()
                    + package.record_types.len()
                    + package.tuple_types.len()
                    + package.variant_types.len()
                    + package.populations.len()
                    + package.persistence_interfaces.len()
            })
            .sum();
        let mut identities: Vec<&str> = budget.vec(models.len(), F)?;
        let mut rows: Vec<DeclaredRow<'m>> = budget.vec(declared, F)?;
        for (index, package) in models.iter().enumerate() {
            identities.push(package.identity.as_ref());
            let objects = package.object_types.iter().map(|(node, declared)| {
                let form = if package.state_machines.contains(node.as_ref()) {
                    DeclarationForm::StateMachine
                } else if package.processes.contains(node.as_ref()) {
                    DeclarationForm::Process
                } else if declared.interface {
                    DeclarationForm::SystemsInterface
                } else {
                    DeclarationForm::ObjectType
                };
                (node, form)
            });
            let relationships = package
                .relationships
                .keys()
                .chain(&package.relation_nodes)
                .map(|node| (node, DeclarationForm::Relationship));
            let records = package
                .record_types
                .keys()
                .map(|node| (node, DeclarationForm::RecordValueType));
            let tuples = package
                .tuple_types
                .keys()
                .map(|node| (node, DeclarationForm::TupleValueType));
            let variants = package
                .variant_types
                .keys()
                .map(|node| (node, DeclarationForm::VariantType));
            let populations = package
                .populations
                .iter()
                .map(|node| (node, DeclarationForm::Population));
            let persistence_interfaces = package
                .persistence_interfaces
                .iter()
                .map(|node| (node, DeclarationForm::PersistenceInterface));
            for (node, form) in objects
                .chain(records)
                .chain(tuples)
                .chain(variants)
                .chain(relationships)
                .chain(populations)
                .chain(persistence_interfaces)
            {
                budget.set_index(package.root);
                visit(budget, package.root)?;
                let key = (package.identity.as_ref(), node.as_ref());
                let first = authored.partition_point(|row| (row.0, row.1) < key);
                for &(_, _, position) in authored
                    .get(first..)
                    .unwrap_or_default()
                    .iter()
                    .take_while(|row| (row.0, row.1) == key)
                {
                    let Some(candidate) = nodes.get(position) else {
                        continue;
                    };
                    if candidate.node_tag.as_ref() == form.tag()
                        && candidate.semantic_form.as_ref() == form.form()
                    {
                        budget.set_index(position);
                        budget.request(node_id_bytes(&candidate.node_id), form.tag())?;
                        rows.push(DeclaredRow {
                            key: candidate.node_id.clone(),
                            owner: Owner {
                                package,
                                form,
                                node,
                                selection: index,
                            },
                            position,
                        });
                    }
                }
            }
        }
        budget.set_index(0);
        identities.sort_unstable();
        identities.dedup();
        let mut by_key: Vec<usize> = budget.vec(rows.len(), F)?;
        by_key.extend(0..rows.len());
        by_key.sort_unstable_by(|&a, &b| match (rows.get(a), rows.get(b)) {
            (Some(a_row), Some(b_row)) => a_row.key.cmp(&b_row.key).then(a.cmp(&b)),
            _ => a.cmp(&b),
        });
        // A key held twice names its last row.
        let mut kept = 0;
        for at in 0..by_key.len() {
            let repeated = by_key
                .get(at + 1)
                .zip(by_key.get(at))
                .and_then(|(&next, &this)| Some(rows.get(next)?.key == rows.get(this)?.key))
                .unwrap_or(false);
            if !repeated {
                by_key.swap(kept, at);
                kept += 1;
            }
        }
        by_key.truncate(kept);
        let mut by_declaration: Vec<usize> = budget.vec(rows.len(), F)?;
        by_declaration.extend(0..rows.len());
        let declaration = |at: usize| {
            rows.get(at).map(|row| {
                (
                    row.owner.package.identity.as_ref(),
                    row.owner.node,
                    row.owner.form,
                )
            })
        };
        by_declaration
            .sort_unstable_by(|&a, &b| declaration(a).cmp(&declaration(b)).then(a.cmp(&b)));
        Ok(Self {
            rows,
            by_key,
            by_declaration,
            identities,
            models,
        })
    }

    /// Whether `node` is a model declaration node: a `model` or `relation`
    /// node that carries no `declaration`, or whose key is a selected
    /// declaration's model declaration node key.
    pub(super) fn is_model_declaration_node<Body>(
        &self,
        node: &CheckedSemanticNodeV2<Body>,
        tag: CheckedNodeTag,
    ) -> bool {
        matches!(tag, CheckedNodeTag::Model | CheckedNodeTag::Relation)
            && (node.declaration.is_none() || self.row_by_key(&node.node_id).is_some())
    }

    /// FR-322 step 2 over one wire node.
    pub(super) fn recover<Body: EmptyAggregateBody>(
        &self,
        node: &CheckedSemanticNodeV2<Body>,
    ) -> Result<Owner<'m>, ModelRefusal> {
        let owner = self
            .owner_by_key(&node.node_id)
            .ok_or_else(ModelRefusal::unselected)?;
        check_declaration_node(owner.form, node, node.body.is_empty_aggregate())?;
        Ok(owner)
    }

    /// FR-322 step 2 for an event field projection, the one check that
    /// recovers an event type's declaration: the selected package and event
    /// type that `node`'s `ModelOwner` names. Event types hold no row, so
    /// [`Self::recover`] and every key lookup leave an event type unmatched.
    #[implements("FR-038-AC-640")]
    pub(super) fn recover_event_type<Body: EmptyAggregateBody>(
        &self,
        node: &CheckedSemanticNodeV2<Body>,
    ) -> Result<(&'m DomainModel, &'m str), ModelRefusal> {
        let Some(CheckedNodeOwner::Model {
            identity,
            node: declaration,
        }) = &node.owner
        else {
            return Err(ModelRefusal::unselected());
        };
        let package = self.model(identity).ok_or_else(ModelRefusal::unselected)?;
        let (declared, _) = package
            .event_types
            .get_key_value(declaration.as_ref())
            .ok_or_else(ModelRefusal::unselected)?;
        check_declaration_shape("model", "event_type", node, node.body.is_empty_aggregate())?;
        Ok((package, declared))
    }

    /// Implements: FR-347. the record value type whose model declaration node key is
    /// `key`, `None` when `key` names no selected record.
    pub(super) fn record_by_key(&self, key: &CheckedNodeId) -> Option<Owner<'m>> {
        self.owner_by_key(key)
            .filter(|owner| owner.form == DeclarationForm::RecordValueType)
    }

    #[cfg(test)]
    /// An owned copy of the key index, which an admitted package retains
    /// after the documents it borrows are gone. Nothing is charged to a
    /// read-storage budget.
    pub(super) fn index(&self) -> DeclarationIndex {
        let mut meter = WorkMeter::new(u64::MAX);
        let mut budget = Budget::node(&mut meter, 0);
        self.index_charged(&mut budget)
            .unwrap_or_else(|_| unreachable!("an unmetered budget admits every request"))
    }

    /// [`Self::index`], each owned key and node text requested at
    /// `PackageRead(Graph, node)` before it is made.
    pub(super) fn index_charged(
        &self,
        budget: &mut Budget<'_, '_>,
    ) -> Result<DeclarationIndex, ValidationFailure> {
        const F: &str = "model";
        budget.set_index(0);
        let mut entries = budget.vec(self.by_key.len(), F)?;
        for row in self.by_key.iter().filter_map(|&at| self.rows.get(at)) {
            budget.set_index(row.position);
            let form = row.owner.form.tag();
            budget.request(
                node_id_bytes(&row.key).saturating_add(row.owner.node.len()),
                form,
            )?;
            entries.push((
                row.key.clone(),
                DeclaredNode {
                    form: row.owner.form,
                    selection: row.owner.selection,
                    node: row.owner.node.into(),
                },
            ));
        }
        Ok(DeclarationIndex(SortedMap::from_sorted(entries)))
    }
}

/// FR-322 step 2 over one wire node whose key names a declaration of `form`:
/// the node's tag and form are the declaration's (`missing_declaration`/
/// `missing-selection` otherwise), and its fixed members hold, `semantic_type`
/// itself, no `declaration`, no `recursion_group`, an empty body
/// (`invalid_package`/`invalid-derived-shape` otherwise). The one statement of the
/// rule: [`ModelOwners::recover`] at admission and the field accessor of an
/// admitted package both apply it.
pub(super) fn check_declaration_node<Body>(
    form: DeclarationForm,
    node: &CheckedSemanticNodeV2<Body>,
    body_is_empty_aggregate: bool,
) -> Result<(), ModelRefusal> {
    let fixed_dependencies = form != DeclarationForm::Population || node.dependencies.is_empty();
    check_declaration_shape(
        form.tag(),
        form.form(),
        node,
        body_is_empty_aggregate && fixed_dependencies,
    )
}

/// [`check_declaration_node`] for a declaration node of `node_tag` and
/// `semantic_form`; `fixed_content` is whether the members particular to that
/// form hold.
fn check_declaration_shape<Body>(
    node_tag: &str,
    semantic_form: &str,
    node: &CheckedSemanticNodeV2<Body>,
    fixed_content: bool,
) -> Result<(), ModelRefusal> {
    if node_tag != node.node_tag.as_ref() || semantic_form != node.semantic_form.as_ref() {
        return Err(ModelRefusal::unselected());
    }
    let exact_owner_id = matches!(
        &node.owner,
        Some(CheckedNodeOwner::Model { identity, node: declaration })
            if node.node_id.package.as_ref() == identity.as_ref()
                && matches!(node.node_id.path.as_slice(),
                    [CheckedNodePathSegment::Name(tag),
                     CheckedNodePathSegment::Name(form),
                     CheckedNodePathSegment::Name(path)]
                        if tag.as_ref() == node_tag
                            && form.as_ref() == semantic_form
                            && path.as_ref() == declaration.as_ref())
    );
    let fixed = exact_owner_id
        && node.semantic_type == node.node_id
        && node.declaration.is_none()
        && node.recursion_group.is_none()
        && fixed_content;
    if fixed {
        Ok(())
    } else {
        Err(ModelRefusal::new(
            CheckedPackageRefusalCode::InvalidPackage,
            CheckedPackageRefusalCause::InvalidDerivedShape,
        ))
    }
}

impl<'m> ModelOwners<'m> {
    /// FR-322 steps 2 and 3 for the member of `kind` named `name` on the
    /// model declaration node `node`: the recovered owner and the member,
    /// or the refusal the first failing step determined. Step 3's charges
    /// go to `meter` at the owner's selection row; an exhausted limit is the
    /// outer error.
    pub(super) fn resolve_member<Body: EmptyAggregateBody>(
        &self,
        node: &CheckedSemanticNodeV2<Body>,
        kind: MemberKind,
        name: &str,
        meter: &mut WorkMeter,
    ) -> Result<Result<(Owner<'m>, Resolved<'m>), ModelRefusal>, ValidationFailure> {
        let owner = match self.recover(node) {
            Ok(owner) => owner,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if owner.form == DeclarationForm::Population {
            return Ok(Err(ModelRefusal::ineligible()));
        }
        let mut budget = Budget::new(meter, owner.package.root, owner.package.bytes);
        match owner.package.resolve(owner.node, kind, name, &mut budget) {
            Ok(member) => Ok(Ok((owner, member))),
            Err(ModelFailure::Refused(refusal)) => Ok(Err(refusal)),
            Err(ModelFailure::Limit(failure)) => Err(failure),
        }
    }
}

impl Owner<'_> {
    /// The object type (or systems interface) this owner declares, `None`
    /// for a relationship.
    pub(super) fn object_type(&self) -> Option<&FieldBearingTypeDecl> {
        self.package.object_types.get(self.node)
    }
}

/// How many bytes of a domain package document one work unit covers.
/// Informational tuning: nothing but the reader's own `work` limit reads it.
const DOCUMENT_BYTES_PER_WORK: usize = 1024;

/// A step 1 refusal and the member of the selection row it is about
/// (`None`: the row itself).
#[derive(Debug, Eq, PartialEq)]
pub(super) struct SelectionRefusal {
    pub(super) refusal: ModelRefusal,
    pub(super) member: Option<&'static str>,
    pub(super) declaration_identity: Option<Box<str>>,
    pub(super) declaration_origin: Option<IntakeDeclarationOrigin>,
    /// Member path within the selected type definition, retained privately.
    pub(super) declaration_path: Option<SegPath>,
    /// A selected-document pointer that the public refusal contract locates.
    pub(super) document_pointer: Option<JsonPointer>,
}

impl SelectionRefusal {
    const fn at(
        code: CheckedPackageRefusalCode,
        cause: CheckedPackageRefusalCause,
        member: Option<&'static str>,
    ) -> Self {
        Self {
            refusal: ModelRefusal::new(code, cause),
            member,
            declaration_identity: None,
            declaration_origin: None,
            declaration_path: None,
            document_pointer: None,
        }
    }

    fn located<'n>(
        refusal: ModelRefusal,
        node: impl Into<Option<View<'n>>>,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Self, ValidationFailure> {
        let node = node.into();
        let identity = node
            .and_then(|node| node.get("identity"))
            .and_then(View::as_str);
        budget.charge(1_u64.saturating_add(identity.map_or(0, |value| units(value.len()))))?;
        let declaration_identity = identity
            .map(|identity| budget.text(identity, "declarations"))
            .transpose()?;
        Ok(Self {
            refusal,
            member: None,
            declaration_identity,
            declaration_origin: retained_origin(node.and_then(|node| node.get("origin")), budget)?,
            declaration_path: None,
            document_pointer: None,
        })
    }

    fn group(
        refusal: ModelRefusal,
        nodes: &[(&str, usize, View<'_>)],
        budget: &mut Budget<'_, '_>,
    ) -> Result<Self, ValidationFailure> {
        let Some((_, _, first)) = nodes.first() else {
            return Ok(Self::at(refusal.code, refusal.cause, None));
        };
        let mut retained = Self::located(refusal, *first, budget)?;
        let mut agrees = retained.declaration_origin.is_some();
        for (_, _, node) in nodes.iter().skip(1) {
            budget.charge(1)?;
            let origin = retained_origin(node.get("origin"), budget)?;
            agrees &= origin.is_some() && origin == retained.declaration_origin;
        }
        if !agrees {
            retained.declaration_origin = None;
        }
        Ok(retained)
    }
}

/// FR-322 selected variant payload refusals name both the selection row and
/// the exact payload member in the selected Semantic IR document.
fn unsupported_variant_payload(
    case: View<'_>,
    type_index: usize,
    case_index: usize,
    budget: &mut Budget<'_, '_>,
) -> Result<SelectionRefusal, ValidationFailure> {
    let mut refusal = SelectionRefusal::located(
        ModelRefusal::new(
            CheckedPackageRefusalCode::UnsupportedConstruct,
            CheckedPackageRefusalCause::DeclarationForm,
        ),
        case,
        budget,
    )?;
    refusal.document_pointer = Some(
        JsonPointer::root()
            .key("types")
            .index(type_index)
            .key("variants")
            .index(case_index)
            .key("payloadType"),
    );
    Ok(refusal)
}

/// FR-069: a selected tuple refusal names the offending type or position in
/// the full Semantic IR document as well as the package's model selection row.
fn selected_tuple_refusal(
    refusal: ModelRefusal,
    node: View<'_>,
    type_index: usize,
    position_index: Option<usize>,
    budget: &mut Budget<'_, '_>,
) -> Result<SelectionRefusal, ValidationFailure> {
    let mut selected = SelectionRefusal::located(refusal, node, budget)?;
    let mut pointer = JsonPointer::root().key("types").index(type_index);
    if let Some(position_index) = position_index {
        pointer = pointer.key("positions").index(position_index);
    }
    selected.document_pointer = Some(pointer);
    Ok(selected)
}

/// Why FR-322 step 1 stopped at one selected package: a refusal, or a
/// reader limit exhausted while reading its document.
#[derive(Debug)]
pub(super) enum SelectionFailure {
    Refused(Box<SelectionRefusal>),
    Limit(ValidationFailure),
    /// The document holds a number with no exact RFC 8785 spelling:
    /// `noncanonical_wire` at the root owner's `identity`, with the pointer of the
    /// first such number in the document and the cause `inexact-integer` or
    /// `inexact-number`.
    InexactNumber {
        document_pointer: JsonPointer,
        cause: CheckedPackageRefusalCause,
    },
}

impl SelectionFailure {
    /// Pays the private carrier before retaining a bare selected-model fault.
    /// The public diagnostic is reserved separately when this fault is projected.
    fn bare_charged(refusal: ModelRefusal, budget: &mut Budget<'_, '_>) -> Self {
        if let Err(stop) = budget.request(std::mem::size_of::<SelectionRefusal>(), "diagnostic") {
            if let Some(reader) = budget.reader_budget("diagnostic") {
                reader.set_pending(Some(super::CheckedPackagePendingOutcome::Refused(
                    refusal.code,
                )));
            }
            return Self::Limit(stop);
        }
        Self::Refused(Box::new(SelectionRefusal::at(
            refusal.code,
            refusal.cause,
            None,
        )))
    }
}

impl From<SelectionRefusal> for SelectionFailure {
    fn from(refusal: SelectionRefusal) -> Self {
        Self::Refused(Box::new(refusal))
    }
}

impl From<ValidationFailure> for SelectionFailure {
    fn from(failure: ValidationFailure) -> Self {
        Self::Limit(failure)
    }
}

impl From<ModelRefusal> for SelectionFailure {
    fn from(refusal: ModelRefusal) -> Self {
        Self::Refused(Box::new(SelectionRefusal::at(
            refusal.code,
            refusal.cause,
            None,
        )))
    }
}

/// A Semantic IR 2.0.0 document's own `package.identity`. The document's
/// `package.version` is neither required nor read: a selection binds by
/// identity alone.
pub(super) fn admit_selection(
    identity: &str,
    checked_package: &str,
    evidence: &CheckedPackageEvidence,
    budget: &mut Budget<'_, '_>,
    unit_refs: &UnitRefs,
) -> Result<(DomainModel, Arc<filament_canonical::Document>), SelectionFailure> {
    let selected =
        document::admit_document(identity, evidence.domain_package_document(identity), budget)?;
    let model = read_semantic_ir(View::root(&selected), checked_package, budget, unit_refs)?;
    Ok((model, selected))
}

/// Whether `text` is an FR-154 artifact id, `^[A-Za-z][A-Za-z0-9_-]*$`.
fn is_artifact_id(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// Whether `text` is an FR-154 member name, `^[A-Za-z][A-Za-z0-9_]*$`.
fn is_member_name(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// An optional array member: absent reads as empty.
fn list<'v>(value: View<'v>, member: &str) -> Result<List<'v>, ModelRefusal> {
    match value.get(member) {
        None => Ok(List::empty()),
        Some(items) => items.as_array().ok_or_else(ModelRefusal::malformed),
    }
}

fn text<'v>(value: View<'v>, member: &str) -> Result<&'v str, ModelRefusal> {
    value
        .get(member)
        .and_then(View::as_str)
        .ok_or_else(ModelRefusal::malformed)
}

/// A Semantic IR multiplicity's shape, `upper` absent when unbounded.
fn semantic_ir_multiplicity(value: View<'_>) -> Result<Multiplicity, ModelRefusal> {
    let multiplicity = value
        .get("multiplicity")
        .ok_or_else(ModelRefusal::malformed)?;
    let lower = multiplicity
        .get("lower")
        .and_then(View::as_u64)
        .ok_or_else(ModelRefusal::malformed)?;
    let upper = match multiplicity.get("upper") {
        None => None,
        Some(upper) => Some(upper.as_u64().ok_or_else(ModelRefusal::malformed)?),
    };
    let flag = |member: &str| {
        multiplicity
            .get(member)
            .and_then(View::as_bool)
            .ok_or_else(ModelRefusal::malformed)
    };
    Ok(Multiplicity {
        lower,
        upper,
        ordered: flag("ordered")?,
        unique: flag("unique")?,
    })
}

/// A member's IR node identity, which FR-154 requires to be
/// `<owner>/<name>`.
// Reads a selected domain package document's member identity text.
fn member_identity<'v>(member: View<'v>, owner: &str) -> Result<&'v str, ModelRefusal> {
    let identity = text(member, "identity")?;
    let name = identity
        .strip_prefix(owner)
        .and_then(|rest| rest.strip_prefix('/'))
        .ok_or_else(ModelRefusal::malformed)?;
    if name.is_empty() || name.contains('/') {
        return Err(ModelRefusal::malformed());
    }
    Ok(identity)
}

/// Records FR-154's member-name refusal under `row` at `path`.`name`, naming
/// `named`, when `member`'s identity is `<owner>/<segment>` and its `name` is not a
/// member name equal to that segment. A member whose identity has another
/// shape is left to the identity check.
#[implements("FR-154-AC-14", "FR-154-AC-20")]
fn check_member_name<'v>(
    member: View<'v>,
    owner: &str,
    named: View<'v>,
    path: &[Segment],
    row: Row,
    defects: &mut Defects<'v>,
) {
    let Some(segment) = member
        .get("identity")
        .and_then(View::as_str)
        .and_then(|identity| identity.strip_prefix(owner))
        .and_then(|rest| rest.strip_prefix('/'))
    else {
        return;
    };
    let name = member.get("name").and_then(View::as_str);
    if !name.is_some_and(|name| is_member_name(name) && name == segment) {
        defects.context(named);
        defects.push(
            row,
            &joined(path, Segment::Name("name")),
            ModelRefusal::malformed(),
        );
    }
}

type RationalValueError = (ModelRefusal, RationalPath);

/// Where in a Rational value type a refusal points: a member of the type, or
/// a member of one of its constraints.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RationalPath {
    head: &'static str,
    constraint: Option<(usize, &'static str)>,
}

impl RationalPath {
    const fn member(name: &'static str) -> Self {
        Self {
            head: name,
            constraint: None,
        }
    }

    const fn constraint(index: usize, name: &'static str) -> Self {
        Self {
            head: "constraints",
            constraint: Some((index, name)),
        }
    }

    fn segments(self) -> SegPath {
        let path = SegPath::from_slice(&[Segment::Name(self.head)]);
        match self.constraint {
            Some((index, name)) => path.then(Segment::Index(index)).then(Segment::Name(name)),
            None => path,
        }
    }
}

/// FR-154's ordered Rational value-type grammar and selected-unit resolution.
fn rational_value_type(
    value: View<'_>,
    unit_refs: &UnitRefs,
) -> Result<Option<ValueBounds>, RationalValueError> {
    let malformed = |path: RationalPath| (ModelRefusal::malformed(), path);
    let unsupported = |path: RationalPath| {
        (
            ModelRefusal::new(
                CheckedPackageRefusalCode::UnsupportedConstruct,
                CheckedPackageRefusalCause::DeclarationForm,
            ),
            path,
        )
    };
    let constraints =
        list(value, "constraints").map_err(|_| malformed(RationalPath::member("constraints")))?;
    let identity =
        text(value, "identity").map_err(|_| malformed(RationalPath::member("identity")))?;
    let keywords = [
        "minNumerator",
        "maxNumerator",
        "minDenominator",
        "maxDenominator",
    ];
    // The constraint of each keyword, with its position among the constraints.
    let mut found: [Option<(usize, View<'_>)>; 4] = [None; 4];
    for (index, constraint) in constraints.iter().enumerate() {
        let keyword = constraint
            .get("keyword")
            .and_then(View::as_str)
            .unwrap_or("");
        let Some(slot) = keywords.iter().position(|candidate| *candidate == keyword) else {
            return Err(unsupported(RationalPath::constraint(index, "keyword")));
        };
        if constraint.get("appliesTo").and_then(View::as_str) != Some(identity) {
            return Err(malformed(RationalPath::constraint(index, "appliesTo")));
        }
        if found
            .get_mut(slot)
            .is_none_or(|entry| entry.replace((index, constraint)).is_some())
        {
            return Err(malformed(RationalPath::constraint(index, "keyword")));
        }
    }
    if !constraints.is_empty() && found.iter().any(Option::is_none) {
        return Err(malformed(RationalPath::member("constraints")));
    }
    let mut numbers = [0_i128; 4];
    let mut read = 0;
    for entry in found.iter().flatten() {
        let (index, constraint) = entry;
        let operands = constraint.get("operands").and_then(View::as_object);
        let number = operands
            .filter(|operands| operands.len() == 1)
            .and_then(|operands| operands.get("value"))
            .and_then(|value| match value.node() {
                filament_canonical::Node::Number(_) => value
                    .as_i64()
                    .filter(|number| number.unsigned_abs() <= (1_u64 << 53)),
                filament_canonical::Node::String(text) => text
                    .parse::<i64>()
                    .ok()
                    .filter(|number| decimal_text_is(*number, text)),
                _ => None,
            })
            .ok_or_else(|| malformed(RationalPath::constraint(*index, "operands")))?;
        if let Some(slot) = numbers.get_mut(read) {
            *slot = i128::from(number);
        }
        read += 1;
    }
    let bounds = if read == 0 {
        None
    } else {
        let [numerator_min, numerator_max, denominator_min, denominator_max] = numbers;
        let bounds = RationalBounds {
            numerator_min,
            numerator_max,
            denominator_min,
            denominator_max,
        };
        if bounds.numerator_min > bounds.numerator_max
            || bounds.denominator_min <= 0
            || bounds.denominator_min > bounds.denominator_max
        {
            return Err(unsupported(RationalPath::member("constraints")));
        }
        Some(bounds)
    };
    let unit = match value.get("unit") {
        None => None,
        Some(unit) => match unit.as_str() {
            Some(name) if SelectedTypeRef::is_unit_name(name) => Some(
                unit_refs
                    .get(name)
                    .cloned()
                    .ok_or_else(|| (ModelRefusal::missing_name(), RationalPath::member("unit")))?,
            ),
            _ => return Err(malformed(RationalPath::member("unit"))),
        },
    };
    Ok(bounds.map(|bounds| ValueBounds::Rational(bounds, unit)))
}

/// `10^exponent`, or `None` past `i128`.
fn ten_pow(exponent: u32) -> Option<i128> {
    10_i128.checked_pow(exponent)
}

/// The coefficient of the decimal text `text` at exactly `scale` fractional
/// digits (`m x 10^s`), or `None` when the text is not a plain decimal
/// numeral or has a non-zero digit past `scale`.
fn scaled_coefficient(text: &str, scale: u32) -> Option<i128> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty()
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let scale = usize::try_from(scale).ok()?;
    let (kept, dropped) = fraction.split_at(fraction.len().min(scale));
    if dropped.bytes().any(|byte| byte != b'0') {
        return None;
    }
    let mut magnitude: i128 = 0;
    for byte in whole.bytes().chain(kept.bytes()) {
        magnitude = magnitude
            .checked_mul(10)?
            .checked_add(i128::from(byte - b'0'))?;
    }
    for _ in kept.len()..scale {
        magnitude = magnitude.checked_mul(10)?;
    }
    Some(if negative { -magnitude } else { magnitude })
}

/// The constraint keywords that bound a decimal value type.
#[derive(Clone, Copy)]
enum DecimalBoundKeyword {
    Min,
    ExclusiveMin,
    Max,
    ExclusiveMax,
}

impl DecimalBoundKeyword {
    /// Intake of the wire keyword spelling; other keywords bound nothing.
    #[string_edge]
    fn from_wire(keyword: &str) -> Option<Self> {
        match keyword {
            "min" => Some(Self::Min),
            "exclusiveMin" => Some(Self::ExclusiveMin),
            "max" => Some(Self::Max),
            "exclusiveMax" => Some(Self::ExclusiveMax),
            _ => None,
        }
    }
}

/// FR-322 step 4, "decimal subject", for a value type whose `scalar` is
/// `decimal`: `Decimal[lo, hi; s, s; exact]` from the policy `{precision: p,
/// scale: s}` and every `min`, `max`, `exclusiveMin` and `exclusiveMax`,
/// shifted exactly to scale `s`. A value type with no policy, a bound not
/// exact at scale `s`, or `lo > hi` has no member type.
#[implements("FR-322-AC-478")]
fn decimal_value_type(value: View<'_>) -> Option<ValueBounds> {
    narrowed_decimal(decimal_policy(value)?, value).map(ValueBounds::Decimal)
}

/// `Decimal[-(10^p - 1), 10^p - 1; s, s; exact]` of the policy `{precision: p,
/// scale: s}` the declaration `value` carries; `None` with no policy or one
/// that is not `0 <= s <= p`-shaped.
#[implements("FR-322-AC-478")]
fn decimal_policy(value: View<'_>) -> Option<DecimalBounds> {
    let policy = value.get("decimal")?;
    let precision = u32::try_from(policy.get("precision")?.as_i64()?).ok()?;
    let scale = u32::try_from(policy.get("scale")?.as_i64()?).ok()?;
    if precision == 0 || scale > precision {
        return None;
    }
    let extent = ten_pow(precision)?.checked_sub(1)?;
    Some(DecimalBounds {
        coefficient_min: -extent,
        coefficient_max: extent,
        scale_min: i128::from(scale),
        scale_max: i128::from(scale),
    })
}

/// `bounds` narrowed by every `min`, `max`, `exclusiveMin` and
/// `exclusiveMax` of the declaration `value`, each shifted exactly to the
/// scale of `bounds`, the tighter bound winning; `None` for a bound not exact
/// at that scale or a range left empty.
#[implements("FR-322-AC-478")]
fn narrowed_decimal(bounds: DecimalBounds, value: View<'_>) -> Option<DecimalBounds> {
    let scale = u32::try_from(bounds.scale_min).ok()?;
    let unit = ten_pow(scale)?;
    let (mut lower, mut upper) = (bounds.coefficient_min, bounds.coefficient_max);
    for constraint in list(value, "constraints").ok()? {
        let keyword = constraint.get("keyword").and_then(View::as_str)?;
        // Keywords the decimal type does not use (`enumValues`, ...) do not
        // affect its bounds.
        let Some(keyword) = DecimalBoundKeyword::from_wire(keyword) else {
            continue;
        };
        let operand = constraint.get("operands")?.get("value")?;
        let coefficient = match operand.node() {
            filament_canonical::Node::String(text) => scaled_coefficient(text, scale)?,
            filament_canonical::Node::Number(_) => {
                i128::from(operand.as_i64()?).checked_mul(unit)?
            }
            _ => return None,
        };
        match keyword {
            DecimalBoundKeyword::Min => lower = lower.max(coefficient),
            DecimalBoundKeyword::ExclusiveMin => lower = lower.max(coefficient.checked_add(1)?),
            DecimalBoundKeyword::Max => upper = upper.min(coefficient),
            DecimalBoundKeyword::ExclusiveMax => upper = upper.min(coefficient.checked_sub(1)?),
        }
    }
    (lower <= upper).then_some(DecimalBounds {
        coefficient_min: lower,
        coefficient_max: upper,
        ..bounds
    })
}

/// The `alias` rows of a selected document by identity, each with its row.
type AliasRows<'d> = Vec<(&'d str, View<'d>)>;

/// The alias rows `start`'s chain passes, outermost first, each charged by
/// its size before it is read, and the name the chain ends at; `None` for a
/// chain that loops.
#[implements("FR-322-AC-478")]
fn alias_chain<'m, 'd>(
    model: &'m DomainModel,
    rows: &AliasRows<'d>,
    start: &str,
    budget: &mut Budget<'_, '_>,
    mut visit: impl FnMut(View<'d>),
) -> Result<Option<&'m str>, ValidationFailure> {
    let row_of = |name: &str| {
        rows.binary_search_by(|(identity, _)| (*identity).cmp(name))
            .ok()
            .map(|at| rows[at].1)
    };
    let mut current = start;
    let mut followed = 0_usize;
    loop {
        let Some(row) = row_of(current) else {
            return Ok(None);
        };
        followed += 1;
        if followed > rows.len() {
            return Ok(None);
        }
        budget.charge(node_size(row))?;
        visit(row);
        let Some(target) = model.aliases.get(current) else {
            return Ok(None);
        };
        if row_of(target).is_none() {
            return Ok(Some(target));
        }
        current = target;
    }
}

/// FR-322-AC-478 for the alias `start`: `None` when it is not a decimal
/// subject of its own (a plain name for its target, which has the target's
/// type or none), `Some(None)` when its walk gives no type (two policies or
/// an empty or inexact range), and `Some(bounds)` otherwise. The policy sits
/// on the alias that carries it or on the decimal value type it ends at, and
/// every alias on the walk narrows the bounds by its own.
#[implements("FR-322-AC-478")]
fn alias_decimal(
    model: &DomainModel,
    rows: &AliasRows<'_>,
    start: &str,
    budget: &mut Budget<'_, '_>,
) -> Result<Option<Option<DecimalBounds>>, ValidationFailure> {
    let (mut policies, mut bounded) = (0_usize, false);
    let terminal = alias_chain(model, rows, start, budget, |row| {
        policies += usize::from(row.get("decimal").is_some());
        bounded |= list(row, "constraints").is_ok_and(|constraints| !constraints.is_empty());
    })?;
    let Some(terminal) = terminal else {
        return Ok(None);
    };
    let base = match model.value_types.get(terminal) {
        Some(Some(ValueBounds::Decimal(bounds))) => Some(*bounds),
        Some(_) => return Ok(None),
        None if matches!(
            SelectedTypeRef::from_admitted_name(terminal),
            Some(SelectedTypeRef::Native(NativeTypeRef::Decimal))
        ) =>
        {
            None
        }
        None => return Ok(None),
    };
    match (base.is_some(), policies, bounded) {
        // A plain name for a decimal value type, or for the native with no
        // policy anywhere: the target's type, or none.
        (true, 0, false) | (false, 0, _) => return Ok(None),
        (true, 0, true) | (false, 1, _) => {}
        _ => return Ok(Some(None)),
    }
    let mut bounds = base;
    let mut failed = false;
    alias_chain(model, rows, start, budget, |row| {
        if bounds.is_none() {
            bounds = decimal_policy(row);
            failed |= bounds.is_none() && row.get("decimal").is_some();
        }
    })?;
    // The policy row is found; every row narrows, the tighter bound winning.
    let mut narrowed = bounds;
    alias_chain(model, rows, start, budget, |row| {
        narrowed = narrowed.and_then(|bounds| narrowed_decimal(bounds, row));
    })?;
    Ok(Some(if failed { None } else { narrowed }))
}

/// An FCD value type bound as `Int[lo, hi]`, Rational, or `Text[min, max; profile]`.
// Reads a selected domain package document's value type.
#[ix_trace_rs::string_edge]
fn semantic_ir_value_type_charged(
    value: View<'_>,
    unit_refs: &UnitRefs,
    budget: &mut Budget<'_, '_>,
) -> Result<Option<ValueBounds>, ValidationFailure> {
    let mut denied = None;
    let value = (|| {
        let constraint = |keyword: &str| -> Option<View<'_>> {
            let mut found = list(value, "constraints")
                .ok()?
                .iter()
                .filter(|constraint| {
                    constraint.get("keyword").and_then(View::as_str) == Some(keyword)
                });
            let constraint = found.next()?;
            if found.next().is_some() {
                return None;
            }
            Some(constraint)
        };
        let integer = |keyword| -> Option<i128> {
            let value = constraint(keyword)?.get("operands")?.get("value")?;
            match value.node() {
                filament_canonical::Node::Number(_) => value.as_i64().map(i128::from),
                filament_canonical::Node::String(text) => text.parse().ok(),
                _ => None,
            }
        };
        let scalar = value.get("scalar").and_then(View::as_str)?;
        if scalar != "rational" && value.get("unit").is_some() {
            return None;
        }
        match scalar {
            "integer" => {
                let (lower, upper) = (integer("min")?, integer("max")?);
                (lower <= upper).then_some(ValueBounds::Integer(IntegerBounds { lower, upper }))
            }
            "rational" => rational_value_type(value, unit_refs).ok().flatten(),
            "decimal" => decimal_value_type(value),
            "string" => {
                let (lower, upper) = (
                    u64::try_from(integer("minLength")?).ok()?,
                    u64::try_from(integer("maxLength")?).ok()?,
                );
                let name = constraint("format")?
                    .get("operands")?
                    .get("name")?
                    .as_str()?;
                let profile = name.strip_prefix("text-profile:")?;
                if lower > upper
                    || !matches!(
                        profile,
                        "unicode-scalars" | "nfc" | "nfd" | "nfkc" | "nfkd" | "binary-utf8"
                    )
                {
                    return None;
                }
                Some(ValueBounds::Text(TextBounds {
                    lower,
                    upper,
                    profile: match budget.text(profile, "declarations") {
                        Ok(profile) => profile,
                        Err(stop) => {
                            denied = Some(stop);
                            return None;
                        }
                    },
                }))
            }
            _ => None,
        }
    })();
    match denied {
        Some(stop) => Err(stop),
        None => Ok(value),
    }
}

#[cfg(test)]
fn semantic_ir_value_type(value: View<'_>, unit_refs: &UnitRefs) -> Option<ValueBounds> {
    let mut meter = WorkMeter::new(u64::MAX);
    let mut budget = Budget::node(&mut meter, 0);
    semantic_ir_value_type_charged(value, unit_refs, &mut budget).expect("unmetered fixture")
}

/// FR-154's declaration-refusal order for one node. Within one operation,
/// parameter collisions and parameter names precede reference checks
/// (FR-154-AC-14); a field or operation collision and its name check keep
/// the table's later "Two nodes share one identity" row.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Row {
    /// The node is not valid for its meaning, including a reference that
    /// names a node of the wrong meaning.
    Meaning,
    /// A repeated operation parameter identity suppresses checks of both names.
    ParameterDuplicate,
    /// An operation parameter's declared name is invalid for its identity.
    ParameterName,
    /// A reference names no node or member of the package.
    Reference,
    /// Parameter presence follows its name and type-reference refusals.
    ParameterPresence,
    /// A field, operation, clause, state, transition or step repeats the
    /// identity of an earlier member of its owner.
    MemberDuplicate,
    /// A relationship identity names a declaration already read in this document.
    Duplicate,
    /// A field's or operation's declared name is invalid for its identity,
    /// checked after the repeated-identity rows.
    MemberName,
    /// A multiplicity has `lower > upper`.
    Multiplicity,
}

/// A member path segment: a member name, or a list index. A name orders
/// before an index and names by their UTF-8 bytes (FR-154).
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Segment {
    Name(&'static str),
    Index(usize),
}

/// The deepest member path of a declaration: a list item's member's item's member.
const SEGMENT_DEPTH: usize = 8;

/// A member path held inline: no allocation, ordered as the list of its
/// segments is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct SegPath {
    len: usize,
    segments: [Segment; SEGMENT_DEPTH],
}

impl SegPath {
    pub(super) fn from_slice(segments: &[Segment]) -> Self {
        let mut path = Self {
            len: 0,
            segments: [Segment::Index(0); SEGMENT_DEPTH],
        };
        for segment in segments {
            path = path.then(*segment);
        }
        path
    }

    /// This path followed by `tail`.
    pub(super) fn then(mut self, tail: Segment) -> Self {
        if let Some(slot) = self.segments.get_mut(self.len) {
            *slot = tail;
            self.len += 1;
        }
        self
    }
}

impl std::ops::Deref for SegPath {
    type Target = [Segment];

    fn deref(&self) -> &[Segment] {
        self.segments.get(..self.len).unwrap_or_default()
    }
}

impl Ord for SegPath {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (**self).cmp(&**other)
    }
}

impl PartialOrd for SegPath {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// One failure inside one node, ordered by table row and then member path.
struct Defect<'v> {
    row: Row,
    path: SegPath,
    refusal: ModelRefusal,
    /// The value the failure is about; `None` for an absent member, which
    /// reads as `null`.
    declaration: Option<View<'v>>,
}

/// The failures of one node: only the one FR-154 reports is kept, first by
/// table row, then by member path, so recording failures allocates nothing.
struct Defects<'v> {
    first: Option<Defect<'v>>,
    declaration: Option<View<'v>>,
}

impl<'v> Defects<'v> {
    fn new(declaration: View<'v>) -> Self {
        Self {
            first: None,
            declaration: Some(declaration),
        }
    }
    fn context(&mut self, declaration: View<'v>) {
        self.declaration = Some(declaration);
    }
    /// The context of a member the declaration lacks.
    fn context_absent(&mut self) {
        self.declaration = None;
    }
    fn push(&mut self, row: Row, path: &[Segment], refusal: ModelRefusal) {
        let path = SegPath::from_slice(path);
        if self
            .first
            .as_ref()
            .is_none_or(|first| (row, path) < (first.row, first.path))
        {
            self.first = Some(Defect {
                row,
                path,
                refusal,
                declaration: self.declaration,
            });
        }
    }

    /// The failure FR-154 reports for the node: first by table row, then by
    /// member path.
    fn first(self) -> Option<Defect<'v>> {
        self.first
    }
}

fn joined(base: &[Segment], tail: Segment) -> SegPath {
    SegPath::from_slice(base).then(tail)
}

/// Require a non-empty meaning member without accepting an absent or malformed list.
fn required_items<'v>(
    value: View<'v>,
    member: &'static str,
    defects: &mut Defects<'v>,
) -> List<'v> {
    match list(value, member) {
        Ok(items) if !items.is_empty() => items,
        _ => {
            defects.context(value);
            defects.push(
                Row::Meaning,
                &[Segment::Name(member)],
                ModelRefusal::malformed(),
            );
            List::empty()
        }
    }
}

fn meaning_reference<'v>(
    value: Option<View<'v>>,
    expected: &SortedSet<&str>,
    declared: &SortedSet<&str>,
    path: &[Segment],
    defects: &mut Defects<'v>,
) {
    match value {
        Some(value) => defects.context(value),
        None => defects.context_absent(),
    }
    match value.and_then(View::as_str) {
        Some(name) if expected.contains(name) => {}
        Some(name) if declared.contains(name) => {
            defects.push(Row::Meaning, path, ModelRefusal::malformed());
        }
        Some(_) => defects.push(Row::Reference, path, ModelRefusal::missing_name()),
        None if value.is_none_or(View::is_null) => {
            defects.push(Row::Reference, path, ModelRefusal::missing_name());
        }
        None => defects.push(Row::Meaning, path, ModelRefusal::malformed()),
    }
}

/// The identities of `items` that carry the string member `member`, in order.
fn identity_set<'v>(
    items: &List<'v>,
    member: &str,
    budget: &mut Budget<'_, '_>,
) -> Result<SortedSet<&'v str>, ValidationFailure> {
    let mut set = SortedSet::with_capacity(budget, items.len(), SET_FORM)?;
    for item in items.iter() {
        if let Some(identity) = item.get(member).and_then(View::as_str) {
            set.insert(budget, identity, SET_FORM)?;
        }
    }
    Ok(set)
}

/// The locus form of the declaration reader's tables.
const SET_FORM: &str = "declarations";

/// FR-208's required members are checked before a selected declaration can
/// contribute an authenticated Process, StateMachine or PersistenceInterface key.
#[implements("FR-379-AC-5")]
fn check_selected_meaning<'v>(
    value: View<'v>,
    meaning: meaning::Kind,
    scope: &Scope<'_>,
    defects: &mut Defects<'v>,
    budget: &mut Budget<'_, '_>,
) -> Result<(), ValidationFailure> {
    if !matches!(
        meaning,
        meaning::Kind::Process | meaning::Kind::StateMachine | meaning::Kind::PersistenceInterface
    ) {
        return Ok(());
    }
    let declared = &scope.all_types;
    match meaning {
        meaning::Kind::Process => {
            let fields = list(value, "fields").unwrap_or_default();
            let identities = identity_set(&fields, "identity", budget)?;
            for (index, field) in required_items(value, "identityFields", defects)
                .iter()
                .enumerate()
            {
                if !field
                    .as_str()
                    .is_some_and(|identity| identities.contains(identity))
                {
                    defects.context(value);
                    defects.push(
                        Row::Meaning,
                        &[Segment::Name("identityFields"), Segment::Index(index)],
                        ModelRefusal::malformed(),
                    );
                }
            }
            let steps = required_items(value, "steps", defects);
            let mut names = SortedSet::with_capacity(budget, steps.len(), SET_FORM)?;
            for (index, step) in steps.iter().enumerate() {
                let base = [Segment::Name("steps"), Segment::Index(index)];
                defects.context(step);
                let name = step.get("name").and_then(View::as_str);
                if let Some(name) = name.filter(|name| is_member_name(name)) {
                    // Two steps with one name are FR-154's "Two nodes share
                    // one identity" row, which follows the reference rows.
                    if !names.insert(budget, name, SET_FORM)? {
                        defects.push(
                            Row::MemberDuplicate,
                            &base,
                            ModelRefusal::new(
                                CheckedPackageRefusalCode::InvalidModelBinding,
                                CheckedPackageRefusalCause::ConflictingBinding,
                            ),
                        );
                    }
                } else {
                    defects.push(Row::Meaning, &base, ModelRefusal::malformed());
                }
                if !matches!(
                    step.get("stepKind").and_then(View::as_str),
                    Some("command" | "event" | "decision" | "compensation" | "wait")
                ) {
                    defects.push(
                        Row::Meaning,
                        &joined(&base, Segment::Name("stepKind")),
                        ModelRefusal::malformed(),
                    );
                }
                check_event_lists(
                    step,
                    &base,
                    &["consumes", "emits"],
                    scope,
                    declared,
                    defects,
                );
            }
        }
        meaning::Kind::StateMachine => {
            required_items(value, "operations", defects);
            let listed = required_items(value, "states", defects);
            let mut states = SortedSet::with_capacity(budget, listed.len(), SET_FORM)?;
            for (index, state) in listed.iter().enumerate() {
                let path = [Segment::Name("states"), Segment::Index(index)];
                defects.context(state);
                // A repeated state identity is refused by the owner's
                // repeated-identity row in `semantic_ir_object_type`.
                match state.get("identity").and_then(View::as_str) {
                    Some(identity) => {
                        states.insert(budget, identity, SET_FORM)?;
                    }
                    None => defects.push(Row::Meaning, &path, ModelRefusal::malformed()),
                }
            }
            let operations = identity_set(
                &list(value, "operations").unwrap_or_default(),
                "identity",
                budget,
            )?;
            let authored = list(value, "clauses").unwrap_or_default();
            let mut clauses: SortedMap<&str, View<'_>> =
                SortedMap::with_capacity(budget, authored.len(), SET_FORM)?;
            for clause in authored.iter() {
                if let Some(id) = clause.get("clauseId").and_then(View::as_str) {
                    clauses.insert(budget, id, clause, SET_FORM)?;
                }
            }
            for (index, transition) in required_items(value, "transitions", defects)
                .iter()
                .enumerate()
            {
                let base = [Segment::Name("transitions"), Segment::Index(index)];
                for (member, expected) in
                    [("from", &states), ("to", &states), ("trigger", &operations)]
                {
                    let path = joined(&base, Segment::Name(member));
                    meaning_reference(transition.get(member), expected, declared, &path, defects);
                }
                if let Some(guard) = transition.get("guard") {
                    let path = joined(&base, Segment::Name("guard"));
                    defects.context(transition);
                    // FR-208: the guard is the clause id; the clause owns the language.
                    let clause = guard.as_str().and_then(|id| clauses.get(id).copied());
                    match clause {
                        None if guard.as_str().is_none() => {
                            defects.push(Row::Meaning, &path, ModelRefusal::malformed());
                        }
                        None => defects.push(Row::Reference, &path, ModelRefusal::missing_name()),
                        Some(clause)
                            if clause.get("language").and_then(View::as_str)
                                != Some("filament") =>
                        {
                            defects.push(Row::Meaning, &path, ModelRefusal::malformed());
                        }
                        Some(_) => {}
                    }
                }
                check_event_lists(transition, &base, &["emits"], scope, declared, defects);
            }
        }
        meaning::Kind::PersistenceInterface => {
            if !list(value, "fields").unwrap_or_default().is_empty() {
                defects.context(value);
                defects.push(
                    Row::Meaning,
                    &[Segment::Name("fields")],
                    ModelRefusal::malformed(),
                );
            }
            required_items(value, "operations", defects);
            if !list(value, "supertypes").unwrap_or_default().is_empty() {
                defects.context(value);
                defects.push(
                    Row::Meaning,
                    &[Segment::Name("supertypes")],
                    ModelRefusal::new(
                        CheckedPackageRefusalCode::UnsupportedConstruct,
                        CheckedPackageRefusalCause::DeclarationForm,
                    ),
                );
            }
            if !list(value, "clauses").unwrap_or_default().is_empty() {
                defects.context(value);
                defects.push(
                    Row::Meaning,
                    &[Segment::Name("clauses")],
                    ModelRefusal::new(
                        CheckedPackageRefusalCode::UnsupportedConstruct,
                        CheckedPackageRefusalCause::DeclarationForm,
                    ),
                );
            }
            for (index, operation) in list(value, "operations")
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                if operation
                    .get("pre")
                    .is_some_and(|pre| !pre.is_empty_array())
                    || operation
                        .get("post")
                        .is_some_and(|post| !post.is_empty_array())
                {
                    defects.context(operation);
                    defects.push(
                        Row::Meaning,
                        &[Segment::Name("operations"), Segment::Index(index)],
                        ModelRefusal::new(
                            CheckedPackageRefusalCode::UnsupportedConstruct,
                            CheckedPackageRefusalCause::DeclarationForm,
                        ),
                    );
                }
            }
            for (index, persisted) in required_items(value, "persists", defects)
                .iter()
                .enumerate()
            {
                meaning_reference(
                    Some(persisted),
                    &scope.object_types,
                    declared,
                    &[Segment::Name("persists"), Segment::Index(index)],
                    defects,
                );
            }
        }
        _ => {}
    }
    Ok(())
}

fn check_event_lists<'v>(
    value: View<'v>,
    base: &[Segment],
    members: &[&'static str],
    scope: &Scope<'_>,
    declared: &SortedSet<&str>,
    defects: &mut Defects<'v>,
) {
    for &member in members {
        if let Ok(events) = list(value, member) {
            for (index, event) in events.iter().enumerate() {
                let path = joined(&joined(base, Segment::Name(member)), Segment::Index(index));
                meaning_reference(Some(event), &scope.events, declared, &path, defects);
            }
        } else {
            defects.context(value);
            defects.push(
                Row::Meaning,
                &joined(base, Segment::Name(member)),
                ModelRefusal::malformed(),
            );
        }
    }
}

/// One declared type node: its declaration and meaning, or the refusal it draws.
type ClassifiedType<'v> = Result<(View<'v>, meaning::Kind), ModelRefusal>;

/// The document-wide sets a node's references are checked against. All are
/// known before any node's body is read, so no reference outcome depends on
/// the order the nodes are read in.
struct Scope<'v> {
    /// Every classified type identity, for wrong-kind versus absent references.
    all_types: SortedSet<&'v str>,
    /// Named option definitions, known before any member body is read.
    option_types: SortedSet<&'v str>,
    /// Reference types over `Clock` (through aliases), known before any member
    /// body is read: a data member of type `Reference<Clock>`.
    clock_references: SortedSet<&'v str>,
    /// Declared value-definition forms, including yet-unread option/collection bodies.
    value_definitions: SortedSet<&'v str>,
    /// Object-identity forms accepted as declared field types.
    objects: SortedSet<&'v str>,
    /// Object and systems-interface supertypes, excluding process/state forms.
    nominal_objects: SortedSet<&'v str>,
    /// Object types alone may occur in a persistence interface's `persists` list.
    object_types: SortedSet<&'v str>,
    /// Event types alone may be consumed or emitted by steps and transitions.
    events: SortedSet<&'v str>,
    /// Process and state-machine supertypes must stay within their meanings.
    processes: SortedSet<&'v str>,
    state_machines: SortedSet<&'v str>,
    /// Record value types, which carry value fields without object identity.
    records: SortedSet<&'v str>,
    /// Meanings forbidden as a record field's declared type.
    record_field_forbidden: SortedSet<&'v str>,
    /// Type nodes whose own declaration is refused; a reference to one is
    /// not reported again, its own refusal stands for it (FR-154).
    refused: SortedSet<&'v str>,
    /// Field and operation members of selected field-bearing declarations.
    members: SortedSet<&'v str>,
    /// Relationship identities are collected before any declaration body is read.
    relationships: SortedSet<&'v str>,
}

/// How many declarations of each kind a document holds: the capacity every
/// table the reader builds is requested at.
#[derive(Default)]
struct Counts {
    classified: usize,
    refused: usize,
    value_definitions: usize,
    options: usize,
    objects: usize,
    nominal_objects: usize,
    object_types: usize,
    events: usize,
    processes: usize,
    state_machines: usize,
    records: usize,
    record_field_forbidden: usize,
    persistence_interfaces: usize,
    value_types: usize,
    tuple_types: usize,
    variant_types: usize,
    collection_types: usize,
    relation_nodes: usize,
    other_types: usize,
    members: usize,
    relationships: usize,
}

impl Counts {
    fn of(classified: &[(&str, ClassifiedType<'_>)]) -> Self {
        let mut counts = Self {
            classified: classified.len(),
            ..Self::default()
        };
        for (_, entry) in classified {
            let Ok((declared, meaning)) = entry else {
                counts.refused += 1;
                continue;
            };
            let members = |name| list(*declared, name).map_or(0, |items| items.len());
            match meaning {
                meaning::Kind::SequenceType
                | meaning::Kind::MapType
                | meaning::Kind::ReferenceType => {
                    counts.value_definitions += 1;
                    counts.collection_types += 1;
                }
                meaning::Kind::OptionType => {
                    counts.value_definitions += 1;
                    counts.options += 1;
                    counts.collection_types += 1;
                }
                meaning::Kind::ObjectType
                | meaning::Kind::StateMachine
                | meaning::Kind::Process
                | meaning::Kind::SystemsInterface
                | meaning::Kind::RecordValueType => {
                    if *meaning == meaning::Kind::RecordValueType {
                        counts.records += 1;
                    } else {
                        counts.objects += 1;
                        match meaning {
                            meaning::Kind::Process => counts.processes += 1,
                            meaning::Kind::StateMachine => counts.state_machines += 1,
                            _ => {
                                counts.nominal_objects += 1;
                                if *meaning == meaning::Kind::ObjectType {
                                    counts.object_types += 1;
                                }
                            }
                        }
                    }
                    if matches!(
                        meaning,
                        meaning::Kind::Process | meaning::Kind::StateMachine
                    ) {
                        counts.record_field_forbidden += 1;
                    }
                    counts.members += members("fields") + members("operations");
                    counts.relationships += members("relationships");
                }
                meaning::Kind::ValueType => counts.value_types += 1,
                meaning::Kind::TupleValueType => counts.tuple_types += 1,
                meaning::Kind::VariantType => counts.variant_types += 1,
                meaning::Kind::SystemsConnection => {
                    counts.relation_nodes += 1;
                    counts.relationships += 1;
                }
                meaning::Kind::EventType
                | meaning::Kind::PersistenceInterface
                | meaning::Kind::Namespace
                | meaning::Kind::Population
                | meaning::Kind::SystemsPart
                | meaning::Kind::SystemsPort
                | meaning::Kind::SystemsAllocation => {
                    counts.other_types += 1;
                    if matches!(
                        meaning,
                        meaning::Kind::EventType
                            | meaning::Kind::PersistenceInterface
                            | meaning::Kind::Namespace
                    ) {
                        counts.record_field_forbidden += 1;
                    }
                    if *meaning == meaning::Kind::EventType {
                        counts.events += 1;
                        counts.members += members("fields");
                    }
                    if *meaning == meaning::Kind::PersistenceInterface {
                        counts.persistence_interfaces += 1;
                    }
                }
            }
        }
        counts
    }
}

impl<'v> Scope<'v> {
    fn new(counts: &Counts, budget: &mut Budget<'_, '_>) -> Result<Self, ValidationFailure> {
        let mut set = |capacity| SortedSet::with_capacity(budget, capacity, SET_FORM);
        Ok(Self {
            all_types: set(counts.classified - counts.refused)?,
            option_types: set(counts.options)?,
            clock_references: set(counts.value_definitions)?,
            value_definitions: set(counts.value_definitions)?,
            objects: set(counts.objects)?,
            nominal_objects: set(counts.nominal_objects)?,
            object_types: set(counts.object_types)?,
            events: set(counts.events)?,
            processes: set(counts.processes)?,
            state_machines: set(counts.state_machines)?,
            records: set(counts.records)?,
            record_field_forbidden: set(counts.record_field_forbidden)?,
            refused: set(counts.refused + counts.relationships)?,
            members: set(counts.members)?,
            relationships: set(counts.relationships)?,
        })
    }
}

/// A node's own refusal, from its identity, its kind and whether another
/// node shares its identity, in FR-154's table order.
// Reads a selected domain package document's node id prefix.
#[ix_trace_rs::string_edge]
fn classify<'v>(
    prefix: &str,
    meanings: &SortedMap<(&str, &str), &'v str>,
    declared: &[(&'v str, usize, View<'v>)],
    node: &str,
) -> ClassifiedType<'v> {
    let one = |declared: View<'v>| -> ClassifiedType<'v> {
        if !node.strip_prefix(prefix).is_some_and(is_artifact_id) {
            return Err(ModelRefusal::malformed());
        }
        let meaning = match declared.get("kind") {
            Some(kind) if kind.as_str() == Some("sequence") => Some(meaning::Kind::SequenceType),
            Some(kind) if kind.as_str() == Some("map") => Some(meaning::Kind::MapType),
            Some(kind) if kind.as_str() == Some("option") => Some(meaning::Kind::OptionType),
            Some(kind) if kind.as_str() == Some("reference") => Some(meaning::Kind::ReferenceType),
            Some(kind) if kind.is_object() => {
                let module = kind.get("module").and_then(View::as_str);
                let name = kind.get("name").and_then(View::as_str);
                module
                    .zip(name)
                    .and_then(|(module, name)| meanings.get(&(module, name)).copied())
                    .and_then(meaning::Kind::from_wire)
            }
            _ => None,
        };
        meaning
            .map(|meaning| (declared, meaning))
            .ok_or_else(ModelRefusal::malformed)
    };
    let mut single = None;
    for (_, _, declared) in declared {
        single = Some(one(*declared)?);
    }
    match (declared.len(), single) {
        (1, Some(single)) => Ok(single),
        _ => Err(ModelRefusal::new(
            CheckedPackageRefusalCode::InvalidModelBinding,
            CheckedPackageRefusalCause::ConflictingBinding,
        )),
    }
}

/// The work of reading one type node: itself and every member list entry.
fn node_size(value: View<'_>) -> u64 {
    let len = |value: View<'_>, member: &str| {
        value
            .get(member)
            .and_then(View::as_array)
            .map_or(0, |items| items.len())
    };
    let mut total = 1_usize;
    for member in [
        "fields",
        "identityFields",
        "operations",
        "clauses",
        "states",
        "transitions",
        "steps",
        "persists",
        "supertypes",
        "relationships",
        "positions",
        "variants",
    ] {
        total = total.saturating_add(len(value, member));
    }
    if matches!(
        value.get("kind").and_then(View::as_str),
        Some("sequence" | "map" | "option" | "reference")
    ) {
        total = total.saturating_add(1);
    }
    let members = |name: &str| value.get(name).and_then(View::as_array).unwrap_or_default();
    for operation in members("operations") {
        total = total.saturating_add(len(operation, "params"));
    }
    for step in members("steps") {
        total = total
            .saturating_add(len(step, "consumes"))
            .saturating_add(len(step, "emits"));
    }
    for transition in members("transitions") {
        total = total.saturating_add(len(transition, "emits"));
    }
    units(total)
}

/// The type nodes of a document in identity order, each declaration with its
/// position in the document.
struct Declared<'v> {
    rows: Vec<(&'v str, usize, View<'v>)>,
}

impl<'v> Declared<'v> {
    /// Every declaration of `node`, in document order.
    fn group(&self, node: &str) -> &[(&'v str, usize, View<'v>)] {
        let start = self.rows.partition_point(|row| row.0 < node);
        let rest = self.rows.get(start..).unwrap_or_default();
        let len = rest.partition_point(|row| row.0 == node);
        rest.get(..len).unwrap_or_default()
    }

    /// The document position of the first declaration of `node`.
    fn position(&self, node: &str) -> Option<usize> {
        self.group(node).first().map(|row| row.1)
    }
}

/// [`read_semantic_ir`] over a retained document, for a test outside this
/// module.
#[cfg(test)]
pub(super) fn read_semantic_ir_of(
    document: &filament_canonical::Document,
    checked_package: &str,
    budget: &mut Budget<'_, '_>,
    unit_refs: &UnitRefs,
) -> Result<DomainModel, SelectionFailure> {
    read_semantic_ir(View::root(document), checked_package, budget, unit_refs)
}

/// Reads an admitted Semantic IR 2.0.0 document's declarations (FR-154),
/// with tuple declarations in document order before variants, then the
/// remaining nodes in ascending IR identity; each node's own failures report
/// in FR-154's table order.
/// Every node and every member read is charged to `budget`.
#[implements("FR-322-AC-478", "FR-038-AC-681", "FR-040-AC-40")]
pub(super) fn read_semantic_ir(
    document: View<'_>,
    checked_package: &str,
    budget: &mut Budget<'_, '_>,
    unit_refs: &UnitRefs,
) -> Result<DomainModel, SelectionFailure> {
    const F: &str = SET_FORM;
    let identity = document::identity_of(document).ok_or_else(ModelRefusal::malformed)?;
    let constructs = list(document, "constructs")?;
    let mut meanings: SortedMap<(&str, &str), &str> =
        SortedMap::with_capacity(budget, constructs.len(), F)?;
    for construct in constructs {
        let kind = construct.get("kind").ok_or_else(ModelRefusal::malformed)?;
        let meaning = construct
            .get("construct")
            .map_or(Err(ModelRefusal::malformed()), |inner| {
                text(inner, "meaning")
            })?;
        meanings.insert(
            budget,
            (text(kind, "module")?, text(kind, "name")?),
            meaning,
            F,
        )?;
    }
    let prefix_len = "ix://".len() + identity.len() + 1;
    budget.request(prefix_len, F)?;
    let mut prefix = String::with_capacity(prefix_len);
    prefix.push_str("ix://");
    prefix.push_str(identity);
    prefix.push('/');
    let declared_types = list(document, "types")?;
    let alias_count = declared_types
        .iter()
        .filter(|declared| names_a_native(*declared, &meanings).is_some())
        .count();
    let mut aliases: SortedMap<Box<str>, Box<str>> =
        SortedMap::with_capacity(budget, alias_count, F)?;
    let mut seen: SortedSet<&str> =
        SortedSet::with_capacity(budget, declared_types.len() - alias_count, F)?;
    let mut declared: Declared<'_> = Declared {
        rows: budget.vec(declared_types.len() - alias_count, F)?,
    };
    let mut alias_rows: AliasRows<'_> = budget.vec(alias_count, F)?;
    for (position, row) in declared_types.iter().enumerate() {
        // A node with no identity has none to share and is malformed on its
        // own; the empty identity orders before every other.
        let Some(node) = row.get("identity").and_then(View::as_str) else {
            return Err(SelectionRefusal::located(ModelRefusal::malformed(), row, budget)?.into());
        };
        if let Some(naming) = names_a_native(row, &meanings) {
            if let NativeNaming::Bound(native) = naming {
                // A value type bound to a native by `target`: an unknown
                // native, or a second binding by `scalar`, is malformed.
                let member = if native == NativeName::Unknown {
                    Some("target")
                } else if row.get("scalar").is_some() {
                    Some("scalar")
                } else {
                    None
                };
                if let Some(member) = member {
                    let mut refusal =
                        SelectionRefusal::located(ModelRefusal::malformed(), row, budget)?;
                    refusal.document_pointer =
                        Some(JsonPointer::root().key("types").index(position).key(member));
                    return Err(refusal.into());
                }
                // Native-target value types retain their raw constraints for
                // the checker. Intake validates only the keyword vocabulary;
                // Clock bounds are interpreted by the owning checker.
                let clock = native == NativeName::Known(NativeTypeRef::Clock);
                for (index, constraint) in list(row, "constraints")?.iter().enumerate() {
                    if !clock
                        || !matches!(
                            constraint.get("keyword").and_then(View::as_str),
                            Some("min" | "max")
                        )
                    {
                        let mut refusal =
                            SelectionRefusal::located(ModelRefusal::malformed(), row, budget)?;
                        refusal.document_pointer = Some(
                            JsonPointer::root()
                                .key("types")
                                .index(position)
                                .key("constraints")
                                .index(index)
                                .key("keyword"),
                        );
                        return Err(refusal.into());
                    }
                }
            }
            if matches!(naming, NativeNaming::Alias) {
                alias_rows.push((node, row));
            }
            budget.charge(node_size(row))?;
            let target = text(row, "target")?;
            let key = budget.text(node, F)?;
            let value = budget.text(target, F)?;
            if aliases.insert(budget, key, value, F)?.is_some() || seen.contains(node) {
                return Err(
                    SelectionRefusal::located(ModelRefusal::malformed(), row, budget)?.into(),
                );
            }
            continue;
        }
        if aliases.contains_key(node) {
            return Err(SelectionRefusal::located(ModelRefusal::malformed(), row, budget)?.into());
        }
        seen.insert(budget, node, F)?;
        declared.rows.push((node, position, row));
    }
    drop(seen);
    // Rows are ordered by identity, then by document position.
    declared
        .rows
        .sort_unstable_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(&b.1)));
    // Each node's meaning, or the refusal its own identity, uniqueness or
    // kind draws; read before any body so a reference check sees every
    // declared node.
    let distinct = declared
        .rows
        .iter()
        .enumerate()
        .filter(|(at, row)| {
            *at == 0
                || declared
                    .rows
                    .get(at - 1)
                    .is_none_or(|prior| prior.0 != row.0)
        })
        .count();
    let mut classified: Vec<(&str, ClassifiedType)> = budget.vec(distinct, F)?;
    let mut at = 0;
    while let Some(first) = declared.rows.get(at) {
        let node = first.0;
        let group = declared.group(node);
        classified.push((node, classify(&prefix, &meanings, group, node)));
        at += group.len();
    }
    classified.sort_unstable_by_key(|(node, classified)| match classified {
        Ok((_, meaning::Kind::TupleValueType)) => (0, declared.position(node).unwrap_or(0), *node),
        Ok((_, meaning::Kind::VariantType)) => (1, declared.position(node).unwrap_or(0), *node),
        _ => (2, 0, *node),
    });
    let counts = Counts::of(&classified);
    let dimension_rows = list(document, "dimensions")?;
    let mut dimensions: SortedMap<Box<str>, SelectedDimension> =
        SortedMap::with_capacity(budget, dimension_rows.len(), F)?;
    for dimension in dimension_rows {
        budget.charge(node_size(dimension))?;
        let identity = text(dimension, "identity")?;
        let name = text(dimension, "name")?;
        let base = dimension
            .get("base")
            .and_then(View::as_bool)
            .ok_or_else(ModelRefusal::malformed)?;
        let term_rows = list(dimension, "terms")?;
        let mut terms = budget.vec(term_rows.len(), F)?;
        for term in term_rows {
            let pair = (
                budget.text(text(term, "dimension")?, F)?,
                budget.text(text(term, "exponent")?, F)?,
            );
            terms.push(pair);
        }
        if base && !terms.is_empty() {
            return Err(ModelRefusal::malformed().into());
        }
        let key = budget.text(identity, F)?;
        let selected = SelectedDimension {
            name: budget.text(name, F)?,
            base,
            terms,
        };
        if dimensions.insert(budget, key, selected, F)?.is_some() {
            return Err(ModelRefusal::malformed().into());
        }
    }
    let unit_rows = list(document, "units")?;
    let mut units: SortedMap<Box<str>, SelectedUnit> =
        SortedMap::with_capacity(budget, unit_rows.len(), F)?;
    for unit in unit_rows.iter() {
        budget.charge(node_size(unit))?;
        let identity = text(unit, "identity")?;
        let target = unit
            .get("target")
            .map(|_| text(unit, "target"))
            .transpose()?;
        let target = target.map(|target| budget.text(target, F)).transpose()?;
        let selected = SelectedUnit {
            name: budget.text(text(unit, "name")?, F)?,
            dimension: budget.text(text(unit, "dimension")?, F)?,
            target,
            scale: budget.text(text(unit, "scale")?, F)?,
            offset: budget.text(text(unit, "offset")?, F)?,
        };
        let key = budget.text(identity, F)?;
        if units.insert(budget, key, selected, F)?.is_some() {
            return Err(ModelRefusal::malformed().into());
        }
    }
    let population_rows = list(document, "populations")?;
    let mut model = DomainModel {
        identity: budget.text(identity, F)?,
        checked_package: budget.shared_text(checked_package, F)?,
        root: budget.root,
        bytes: budget.bytes,
        object_types: SortedMap::with_capacity(budget, counts.objects, F)?,
        state_machines: SortedSet::with_capacity(budget, counts.state_machines, F)?,
        processes: SortedSet::with_capacity(budget, counts.processes, F)?,
        persistence_interfaces: SortedSet::with_capacity(budget, counts.persistence_interfaces, F)?,
        persistence_operations: SortedMap::with_capacity(budget, counts.persistence_interfaces, F)?,
        record_types: SortedMap::with_capacity(budget, counts.records, F)?,
        event_types: SortedMap::with_capacity(budget, counts.events, F)?,
        tuple_types: SortedMap::with_capacity(budget, counts.tuple_types, F)?,
        value_types: SortedMap::with_capacity(budget, counts.value_types, F)?,
        ieee_value_types: SortedSet::with_capacity(budget, counts.value_types, F)?,
        aliases,
        variant_types: SortedMap::with_capacity(budget, counts.variant_types, F)?,
        dimensions,
        units,
        collection_types: SortedMap::with_capacity(budget, counts.collection_types, F)?,
        unit_refs: unit_refs.clone(),
        own_seconds_declared: list(document, "units")?
            .iter()
            .any(|unit| unit.get("name").and_then(View::as_str) == Some("s")),
        relationships: SortedMap::with_capacity(budget, counts.relationships, F)?,
        populations: SortedSet::with_capacity(budget, population_rows.len(), F)?,
        population_members: SortedMap::with_capacity(budget, population_rows.len(), F)?,
        relation_nodes: SortedSet::with_capacity(budget, counts.relation_nodes, F)?,
        other_types: SortedMap::with_capacity(budget, counts.other_types, F)?,
        fields: FieldTables::default(),
    };
    for population in population_rows {
        budget.charge(node_size(population))?;
        let node = text(population, "identity")
            .map_err(|refusal| SelectionFailure::bare_charged(refusal, budget))?;
        if population.get("node").is_some() {
            return Err(SelectionFailure::bare_charged(
                ModelRefusal::malformed(),
                budget,
            ));
        }
        let group = [(node, 0, population)];
        let (_, meaning) = classify(&prefix, &meanings, &group, node)
            .map_err(|refusal| SelectionFailure::bare_charged(refusal, budget))?;
        let key = budget.text(node, F)?;
        if meaning != meaning::Kind::Population {
            return Err(SelectionFailure::bare_charged(
                ModelRefusal::malformed(),
                budget,
            ));
        }
        let population_key = budget.text(node, F)?;
        if !model.populations.insert(budget, population_key, F)? {
            return Err(SelectionFailure::bare_charged(
                ModelRefusal::malformed(),
                budget,
            ));
        }
        let member_rows = list(population, "members")
            .map_err(|refusal| SelectionFailure::bare_charged(refusal, budget))?;
        let mut members = SortedSet::with_capacity(budget, member_rows.len(), F)?;
        for member in member_rows {
            let member = member
                .as_str()
                .ok_or_else(ModelRefusal::malformed)
                .map_err(|refusal| SelectionFailure::bare_charged(refusal, budget))?;
            let member = budget.text(member, F)?;
            members.insert(budget, member, F)?;
        }
        model.population_members.insert(budget, key, members, F)?;
    }
    let mut scope = Scope::new(&counts, budget)?;
    for (node, classified) in &classified {
        let (declared_node, meaning) = match classified {
            Ok(classified) => *classified,
            Err(_) => {
                scope.refused.insert(budget, node, F)?;
                continue;
            }
        };
        scope.all_types.insert(budget, node, F)?;
        match meaning {
            meaning::Kind::SequenceType | meaning::Kind::MapType => {
                scope.value_definitions.insert(budget, node, F)?;
            }
            meaning::Kind::ReferenceType => {
                scope.value_definitions.insert(budget, node, F)?;
                let target = declared_node.get("target").and_then(View::as_str);
                if let Some(target) = target {
                    let resolved = option_types::reference(&model, target, budget)?;
                    if matches!(
                        resolved,
                        Some(SelectedTypeRef::Native(NativeTypeRef::Clock))
                    ) {
                        scope.clock_references.insert(budget, node, F)?;
                    }
                }
            }
            meaning::Kind::OptionType => {
                scope.value_definitions.insert(budget, node, F)?;
                scope.option_types.insert(budget, node, F)?;
            }
            meaning::Kind::ObjectType
            | meaning::Kind::StateMachine
            | meaning::Kind::Process
            | meaning::Kind::SystemsInterface
            | meaning::Kind::RecordValueType => {
                if meaning == meaning::Kind::RecordValueType {
                    scope.records.insert(budget, node, F)?;
                } else {
                    scope.objects.insert(budget, node, F)?;
                    if meaning == meaning::Kind::Process {
                        scope.processes.insert(budget, node, F)?;
                    } else if meaning == meaning::Kind::StateMachine {
                        scope.state_machines.insert(budget, node, F)?;
                    } else {
                        scope.nominal_objects.insert(budget, node, F)?;
                        if meaning == meaning::Kind::ObjectType {
                            scope.object_types.insert(budget, node, F)?;
                        }
                    }
                }
                if matches!(
                    meaning,
                    meaning::Kind::Process | meaning::Kind::StateMachine
                ) {
                    scope.record_field_forbidden.insert(budget, node, F)?;
                }
                // Members and relationships are collected from every object
                // type before any is read: a reference to one resolves the
                // same whichever node declares it first.
                for member in ["fields", "operations"] {
                    for item in list(declared_node, member).unwrap_or_default() {
                        if let Ok(identity) = member_identity(item, node) {
                            scope.members.insert(budget, identity, F)?;
                        }
                    }
                }
                for item in list(declared_node, "relationships").unwrap_or_default() {
                    if let Some(identity) = item.get("identity").and_then(View::as_str) {
                        if !valid_relationship_identity(&model.identity, identity) {
                            scope.refused.insert(budget, identity, F)?;
                        }
                        scope.relationships.insert(budget, identity, F)?;
                    }
                }
            }
            meaning::Kind::ValueType => {
                if declared_node.get("unit").is_some()
                    && declared_node.get("scalar").and_then(View::as_str) != Some("rational")
                {
                    let mut selected = SelectionRefusal::located(
                        ModelRefusal::malformed(),
                        declared_node,
                        budget,
                    )?;
                    let type_index = declared
                        .position(node)
                        .ok_or_else(ModelRefusal::malformed)?;
                    selected.document_pointer = Some(
                        JsonPointer::root()
                            .key("types")
                            .index(type_index)
                            .key("unit"),
                    );
                    return Err(selected.into());
                }
                let bounds = if declared_node.get("scalar").and_then(View::as_str)
                    == Some("rational")
                {
                    match rational_value_type(declared_node, &model.unit_refs) {
                        Ok(bounds) => bounds,
                        Err((refusal, path)) => {
                            let mut selected =
                                SelectionRefusal::located(refusal, declared_node, budget)?;
                            let type_index = declared
                                .position(node)
                                .ok_or_else(ModelRefusal::malformed)?;
                            let mut pointer = JsonPointer::root().key("types").index(type_index);
                            for segment in path.segments().iter() {
                                pointer = match segment {
                                    Segment::Name(name) => pointer.key(name),
                                    Segment::Index(index) => pointer.index(*index),
                                };
                            }
                            selected.document_pointer = Some(pointer);
                            return Err(selected.into());
                        }
                    }
                } else {
                    semantic_ir_value_type_charged(declared_node, &model.unit_refs, budget)?
                };
                if matches!(
                    declared_node.get("scalar").and_then(View::as_str),
                    Some("float32" | "float64")
                ) {
                    let key = budget.text(node, F)?;
                    model.ieee_value_types.insert(budget, key, F)?;
                }
                let key = budget.text(node, F)?;
                model.value_types.insert(budget, key, bounds, F)?;
            }
            meaning::Kind::TupleValueType => {
                let key = budget.text(node, F)?;
                model.tuple_types.insert(budget, key, Vec::new(), F)?;
            }
            meaning::Kind::VariantType => {
                let key = budget.text(node, F)?;
                model
                    .variant_types
                    .insert(budget, key, SortedMap::new(), F)?;
            }
            meaning::Kind::SystemsConnection => {
                let key = budget.text(node, F)?;
                model.relation_nodes.insert(budget, key, F)?;
                scope.relationships.insert(budget, node, F)?;
            }
            meaning::Kind::EventType
            | meaning::Kind::PersistenceInterface
            | meaning::Kind::Namespace
            | meaning::Kind::Population
            | meaning::Kind::SystemsPart
            | meaning::Kind::SystemsPort
            | meaning::Kind::SystemsAllocation => {
                let key = budget.text(node, F)?;
                model.other_types.insert(budget, key, meaning, F)?;
                if matches!(
                    meaning,
                    meaning::Kind::EventType
                        | meaning::Kind::PersistenceInterface
                        | meaning::Kind::Namespace
                ) {
                    scope.record_field_forbidden.insert(budget, node, F)?;
                }
                if meaning == meaning::Kind::EventType {
                    let key = budget.text(node, F)?;
                    model
                        .event_types
                        .insert(budget, key, FieldBearingTypeDecl::default(), F)?;
                    scope.events.insert(budget, node, F)?;
                    for item in list(declared_node, "fields").unwrap_or_default() {
                        if let Ok(identity) = member_identity(item, node) {
                            scope.members.insert(budget, identity, F)?;
                        }
                    }
                }
                if meaning == meaning::Kind::PersistenceInterface {
                    let key = budget.text(node, F)?;
                    model.persistence_interfaces.insert(budget, key, F)?;
                }
            }
        }
    }
    // An alias that is a decimal subject of its own names its own member type
    // (FR-322-AC-478); it is read once every value type it may end at is.
    alias_rows.sort_unstable_by_key(|(name, _)| *name);
    for (name, _) in &alias_rows {
        if let Some(bounds) = alias_decimal(&model, &alias_rows, name, budget)? {
            let key = budget.text(name, F)?;
            model
                .value_types
                .insert(budget, key, bounds.map(ValueBounds::Decimal), F)?;
        }
    }
    let mut objects: Vec<(&str, FieldBearingTypeDecl)> = budget.vec(counts.objects, F)?;
    let mut records: Vec<(&str, FieldBearingTypeDecl)> = budget.vec(counts.records, F)?;
    let mut relationships: SortedMap<Box<str>, RelationshipDecl> =
        SortedMap::with_capacity(budget, counts.relationships, F)?;
    // Clock shape and event checks follow authored edges before any member
    // bodies are read, including collections that sort after their owner.
    let events = !scope.events.as_slice().is_empty();
    let value_capacity = counts.collection_types
        + if events {
            counts.records + counts.tuple_types + counts.variant_types
        } else {
            0
        };
    let mut value_declarations = SortedMap::with_capacity(budget, value_capacity, F)?;
    for (node, classified) in &classified {
        budget.charge(1)?;
        if let Ok((declaration, kind)) = classified {
            let collection = matches!(
                kind,
                meaning::Kind::SequenceType
                    | meaning::Kind::MapType
                    | meaning::Kind::OptionType
                    | meaning::Kind::ReferenceType
            );
            let event_value = events
                && matches!(
                    kind,
                    meaning::Kind::RecordValueType
                        | meaning::Kind::TupleValueType
                        | meaning::Kind::VariantType
                );
            if collection || event_value {
                value_declarations.insert(budget, *node, (*declaration, *kind), F)?;
            }
        }
    }
    for (node, classified_row) in classified.iter().copied() {
        let (declared_node, meaning) = match classified_row {
            Ok(value) => value,
            Err(refusal) => {
                let candidates = declared.group(node);
                return Err(SelectionRefusal::group(refusal, candidates, budget)?.into());
            }
        };
        budget.charge(node_size(declared_node))?;
        match meaning {
            meaning::Kind::OptionType | meaning::Kind::ReferenceType => {
                let type_index = declared
                    .position(node)
                    .ok_or_else(ModelRefusal::malformed)?;
                let definition =
                    option_types::read(declared_node, meaning, type_index, &model, &scope, budget)?;
                let key = budget.text(node, F)?;
                model.collection_types.insert(budget, key, definition, F)?;
            }
            meaning::Kind::MapType => {
                let type_index = declared
                    .position(node)
                    .ok_or_else(ModelRefusal::malformed)?;
                let map =
                    map_types::read(declared_node, type_index, &model, &scope, &declared, budget)?;
                let key = budget.text(node, F)?;
                model
                    .collection_types
                    .insert(budget, key, SelectedTypeDefinition::Map(map), F)?;
            }
            meaning::Kind::SequenceType => {
                let type_index = declared
                    .position(node)
                    .ok_or_else(ModelRefusal::malformed)?;
                map_types::forbid_map_members(declared_node, type_index, budget)?;
                let reference = text(declared_node, "items")?;
                let selected = model
                    .selected_type_ref(reference, budget)?
                    .ok_or_else(ModelRefusal::malformed)?;
                if let Some(refusal) = map_types::member_refusal(&selected, &model, &scope) {
                    return Err(SelectionRefusal::located(refusal, declared_node, budget)?.into());
                }
                let key = budget.text(node, F)?;
                model.collection_types.insert(
                    budget,
                    key,
                    SelectedTypeDefinition::Sequence(selected),
                    F,
                )?;
            }
            meaning::Kind::ObjectType
            | meaning::Kind::StateMachine
            | meaning::Kind::Process
            | meaning::Kind::SystemsInterface
            | meaning::Kind::RecordValueType
            | meaning::Kind::EventType => {
                let mut defects = Defects::new(declared_node);
                check_selected_meaning(declared_node, meaning, &scope, &mut defects, budget)?;
                let (object, declared_relationships) = semantic_ir_object_type(
                    declared_node,
                    node,
                    meaning == meaning::Kind::SystemsInterface,
                    meaning,
                    &References {
                        model: &model,
                        scope: &scope,
                        value_declarations: &value_declarations,
                    },
                    &relationships,
                    &mut defects,
                    budget,
                )?;
                if let Some(refusal) = defects.first() {
                    let mut selected =
                        SelectionRefusal::located(refusal.refusal, refusal.declaration, budget)?;
                    let mut pointer = JsonPointer::root().key("types").index(
                        declared
                            .position(node)
                            .ok_or_else(ModelRefusal::malformed)?,
                    );
                    for step in refusal.path.iter() {
                        pointer = match step {
                            Segment::Name(name) => pointer.key(name),
                            Segment::Index(index) => pointer.index(*index),
                        };
                    }
                    selected.document_pointer = Some(pointer);
                    selected.declaration_path = Some(refusal.path);
                    if matches!(refusal.row, Row::ParameterDuplicate | Row::MemberDuplicate) {
                        selected.declaration_origin = None;
                    }
                    return Err(selected.into());
                }
                if meaning == meaning::Kind::EventType {
                    // The first pass inserted this event type's key.
                    *model
                        .event_types
                        .get_mut(node)
                        .ok_or_else(ModelRefusal::malformed)? = object;
                } else if meaning == meaning::Kind::RecordValueType {
                    records.push((node, object));
                } else {
                    if meaning == meaning::Kind::StateMachine {
                        let key = budget.text(node, F)?;
                        model.state_machines.insert(budget, key, F)?;
                    } else if meaning == meaning::Kind::Process {
                        let key = budget.text(node, F)?;
                        model.processes.insert(budget, key, F)?;
                    }
                    objects.push((node, object));
                }
                for (identity, relationship) in declared_relationships {
                    // Unreachable for an admitted object: semantic_ir_object_type
                    // records every known/local duplicate at the later actual
                    // relationship before defects.first returns. AC-196 tests
                    // pin both same-owner and cross-owner first-refusal contexts.
                    // This defensive insertion check must not replace that pass.
                    if relationships
                        .insert(budget, identity, relationship, F)?
                        .is_some()
                    {
                        return Err(ModelRefusal::new(
                            CheckedPackageRefusalCode::InvalidModelBinding,
                            CheckedPackageRefusalCause::ConflictingBinding,
                        )
                        .into());
                    }
                }
            }
            meaning::Kind::ValueType => {
                // Bounds were read with the classified declarations, before
                // variant payload references are checked.
            }
            meaning::Kind::TupleValueType => {
                let Some(type_index) = declared.position(node) else {
                    return Err(ModelRefusal::malformed().into());
                };
                let positions = match list(declared_node, "positions") {
                    Ok(positions) => positions,
                    Err(refusal) => {
                        return Err(selected_tuple_refusal(
                            refusal,
                            declared_node,
                            type_index,
                            None,
                            budget,
                        )?
                        .into());
                    }
                };
                let mut types = budget.vec(positions.len(), F)?;
                let mut seen: SortedSet<&str> =
                    SortedSet::with_capacity(budget, positions.len(), F)?;
                for (ordinal, position) in positions.iter().enumerate() {
                    let identity = match text(position, "identity") {
                        Ok(identity) => identity,
                        Err(refusal) => {
                            return Err(selected_tuple_refusal(
                                refusal,
                                position,
                                type_index,
                                Some(ordinal),
                                budget,
                            )?
                            .into());
                        }
                    };
                    if !seen.insert(budget, identity, F)? {
                        return Err(selected_tuple_refusal(
                            ModelRefusal::new(
                                CheckedPackageRefusalCode::InvalidModelBinding,
                                CheckedPackageRefusalCause::ConflictingBinding,
                            ),
                            position,
                            type_index,
                            Some(ordinal),
                            budget,
                        )?
                        .into());
                    }
                }
                drop(seen);
                if [
                    "fields",
                    "identityFields",
                    "operations",
                    "supertypes",
                    "clauses",
                ]
                .iter()
                .any(|member| declared_node.get(member).is_some())
                {
                    return Err(selected_tuple_refusal(
                        ModelRefusal::malformed(),
                        declared_node,
                        type_index,
                        None,
                        budget,
                    )?
                    .into());
                }
                if positions.is_empty() {
                    return Err(selected_tuple_refusal(
                        ModelRefusal::malformed(),
                        declared_node,
                        type_index,
                        None,
                        budget,
                    )?
                    .into());
                }
                for (ordinal, position) in positions.iter().enumerate() {
                    let identity = text(position, "identity")?;
                    if !is_position_identity(identity, node, ordinal) {
                        return Err(selected_tuple_refusal(
                            ModelRefusal::malformed(),
                            position,
                            type_index,
                            Some(ordinal),
                            budget,
                        )?
                        .into());
                    }
                    let type_ref = match text(position, "typeRef") {
                        Ok(type_ref) => type_ref,
                        Err(refusal) => {
                            return Err(selected_tuple_refusal(
                                refusal,
                                position,
                                type_index,
                                Some(ordinal),
                                budget,
                            )?
                            .into());
                        }
                    };
                    let Some(admitted) = model.selected_type_ref(type_ref, budget)? else {
                        return Err(selected_tuple_refusal(
                            ModelRefusal::malformed(),
                            position,
                            type_index,
                            Some(ordinal),
                            budget,
                        )?
                        .into());
                    };
                    let mapped = match &admitted {
                        SelectedTypeRef::Native(
                            NativeTypeRef::Rational | NativeTypeRef::Decimal | NativeTypeRef::Text,
                        )
                        | SelectedTypeRef::Map(..) => false,
                        SelectedTypeRef::Declared(name)
                            if model.value_types.get(name).is_some_and(Option::is_none) =>
                        {
                            false
                        }
                        SelectedTypeRef::Declared(name)
                            if scope.all_types.contains(name.as_ref())
                                && !scope.records.contains(name.as_ref())
                                && !model.tuple_types.contains_key(name)
                                && !model.variant_types.contains_key(name)
                                && !model.value_types.contains_key(name)
                                && !scope.option_types.contains(name.as_ref())
                                && !scope.clock_references.contains(name.as_ref()) =>
                        {
                            false
                        }
                        _ => true,
                    };
                    if !mapped {
                        return Err(selected_tuple_refusal(
                            ModelRefusal::malformed(),
                            position,
                            type_index,
                            Some(ordinal),
                            budget,
                        )?
                        .into());
                    }
                    types.push(admitted);
                }
                for (ordinal, (position, admitted)) in positions.iter().zip(&types).enumerate() {
                    let resolved = match admitted {
                        SelectedTypeRef::Native(_) => true,
                        SelectedTypeRef::Unit(name) => model.unit_refs.contains_key(name),
                        SelectedTypeRef::Declared(name) => {
                            model.value_types.contains_key(name)
                                || scope.records.contains(name.as_ref())
                                || model.tuple_types.contains_key(name)
                                || model.variant_types.contains_key(name)
                                || scope.option_types.contains(name.as_ref())
                                || scope.clock_references.contains(name.as_ref())
                        }
                        SelectedTypeRef::Map(..) => false,
                    };
                    if !resolved {
                        return Err(selected_tuple_refusal(
                            ModelRefusal::missing_name(),
                            position,
                            type_index,
                            Some(ordinal),
                            budget,
                        )?
                        .into());
                    }
                }
                let key = budget.text(node, F)?;
                model.tuple_types.insert(budget, key, types, F)?;
            }
            meaning::Kind::PersistenceInterface => {
                let mut defects = Defects::new(declared_node);
                check_selected_meaning(declared_node, meaning, &scope, &mut defects, budget)?;
                let (operations, _) = semantic_ir_object_type(
                    declared_node,
                    node,
                    true,
                    meaning,
                    &References {
                        model: &model,
                        scope: &scope,
                        value_declarations: &value_declarations,
                    },
                    &relationships,
                    &mut defects,
                    budget,
                )?;
                if let Some(refusal) = defects.first() {
                    let mut selected =
                        SelectionRefusal::located(refusal.refusal, refusal.declaration, budget)?;
                    let mut pointer = JsonPointer::root().key("types").index(
                        declared
                            .position(node)
                            .ok_or_else(ModelRefusal::malformed)?,
                    );
                    for step in refusal.path.iter() {
                        pointer = match step {
                            Segment::Name(name) => pointer.key(name),
                            Segment::Index(index) => pointer.index(*index),
                        };
                    }
                    selected.document_pointer = Some(pointer);
                    selected.declaration_path = Some(refusal.path);
                    return Err(selected.into());
                }
                let key = budget.text(node, F)?;
                model
                    .persistence_operations
                    .insert(budget, key, operations, F)?;
            }
            meaning::Kind::VariantType => {
                let Some(type_index) = declared.position(node) else {
                    return Err(ModelRefusal::malformed().into());
                };
                let cases = match list(declared_node, "variants") {
                    Ok(cases) => cases,
                    Err(refusal) => {
                        return Err(
                            SelectionRefusal::located(refusal, declared_node, budget)?.into()
                        );
                    }
                };
                let mut names: SortedMap<Box<str>, SelectedVariantCase> =
                    SortedMap::with_capacity(budget, cases.len(), F)?;
                for (case_index, case) in cases.iter().enumerate() {
                    let name = match text(case, "name") {
                        Ok(name) => name,
                        Err(refusal) => {
                            return Err(
                                SelectionRefusal::located(refusal, declared_node, budget)?.into()
                            );
                        }
                    };
                    if name.is_empty() || names.contains_key(name) {
                        return Err(SelectionRefusal::located(
                            ModelRefusal::malformed(),
                            declared_node,
                            budget,
                        )?
                        .into());
                    }
                    let identity = match text(case, "identity") {
                        Ok(identity) if !identity.is_empty() => identity,
                        _ => {
                            return Err(SelectionRefusal::located(
                                ModelRefusal::malformed(),
                                case,
                                budget,
                            )?
                            .into());
                        }
                    };
                    let payload = match case.get("payloadType") {
                        None => None,
                        Some(payload) if payload.is_null() => None,
                        Some(payload) => match payload.as_str() {
                            Some(reference) => {
                                let Some(resolved) = model.selected_type_ref(reference, budget)?
                                else {
                                    return Err(unsupported_variant_payload(
                                        case, type_index, case_index, budget,
                                    )?
                                    .into());
                                };
                                Some(resolved)
                            }
                            None => {
                                return Err(SelectionRefusal::located(
                                    ModelRefusal::malformed(),
                                    case,
                                    budget,
                                )?
                                .into());
                            }
                        },
                    };
                    if let Some(reference) = &payload {
                        let valid = match reference {
                            SelectedTypeRef::Native(
                                NativeTypeRef::Boolean
                                | NativeTypeRef::Integer
                                | NativeTypeRef::Float32
                                | NativeTypeRef::Float64
                                | NativeTypeRef::String
                                | NativeTypeRef::Uuid
                                | NativeTypeRef::Timestamp
                                | NativeTypeRef::Bytes
                                | NativeTypeRef::JsonObject
                                | NativeTypeRef::Duration
                                | NativeTypeRef::Clock,
                            ) => true,
                            SelectedTypeRef::Native(
                                NativeTypeRef::Rational
                                | NativeTypeRef::Decimal
                                | NativeTypeRef::Text,
                            )
                            | SelectedTypeRef::Map(..) => false,
                            SelectedTypeRef::Unit(name) => model.unit_refs.contains_key(name),
                            SelectedTypeRef::Declared(name) => {
                                model.value_types.get(name).is_some_and(Option::is_some)
                                    || scope.records.contains(name.as_ref())
                                    || scope.object_types.contains(name.as_ref())
                                    || model.tuple_types.contains_key(name)
                                    || model.variant_types.contains_key(name)
                                    || scope.option_types.contains(name.as_ref())
                                    || scope.clock_references.contains(name.as_ref())
                            }
                        };
                        if !valid {
                            return Err(unsupported_variant_payload(
                                case, type_index, case_index, budget,
                            )?
                            .into());
                        }
                    }
                    let key = budget.text(name, F)?;
                    let selected = SelectedVariantCase {
                        identity: budget.text(identity, F)?,
                        position: case_index,
                        payload,
                    };
                    names.insert(budget, key, selected, F)?;
                }
                if names.is_empty() {
                    return Err(SelectionRefusal::located(
                        ModelRefusal::malformed(),
                        declared_node,
                        budget,
                    )?
                    .into());
                }
                let key = budget.text(node, F)?;
                model.variant_types.insert(budget, key, names, F)?;
            }
            meaning::Kind::Namespace
            | meaning::Kind::Population
            | meaning::Kind::SystemsPart
            | meaning::Kind::SystemsPort
            | meaning::Kind::SystemsConnection
            | meaning::Kind::SystemsAllocation => {}
        }
    }
    for (node, object) in objects {
        let key = budget.text(node, F)?;
        model.object_types.insert(budget, key, object, F)?;
    }
    for (node, record) in records {
        let key = budget.text(node, F)?;
        model.record_types.insert(budget, key, record, F)?;
    }
    model.relationships = relationships;
    option_types::check_constraints(document, &model, &scope, budget)?;
    Ok(model)
}

/// Whether `identity` is the identity of position `ordinal` of tuple `node`,
/// `<node>/p<ordinal>`.
fn is_position_identity(identity: &str, node: &str, ordinal: usize) -> bool {
    use std::fmt::Write as _;
    struct Expect<'t>(&'t str);
    impl std::fmt::Write for Expect<'_> {
        fn write_str(&mut self, part: &str) -> std::fmt::Result {
            self.0 = self.0.strip_prefix(part).ok_or(std::fmt::Error)?;
            Ok(())
        }
    }
    let mut remaining = Expect(identity);
    write!(remaining, "{node}/p{ordinal}").is_ok() && remaining.0.is_empty()
}

/// What a node's references are checked against.
struct References<'a> {
    model: &'a DomainModel,
    scope: &'a Scope<'a>,
    value_declarations: &'a SortedMap<&'a str, (View<'a>, meaning::Kind)>,
}

enum CheckedTypeRefInput {
    Unit,
    Native,
    Declared,
    Malformed,
}

impl CheckedTypeRefInput {
    #[implements("FR-038-AC-682", "FR-154-AC-50")]
    #[ix_trace_rs::string_edge]
    fn from_wire(value: &str) -> Self {
        match SelectedTypeRef::admit(value) {
            Some(Admitted::Map(..)) => Self::Malformed,
            Some(Admitted::Unit(_)) => Self::Unit,
            Some(Admitted::Native) => Self::Native,
            Some(Admitted::Declared(name)) if valid_semantic_identity(name) => Self::Declared,
            Some(Admitted::Declared(_)) | None => Self::Malformed,
        }
    }
}

impl References<'_> {
    /// Follow authored value edges before per-node validation, so a field's
    /// meaning refusal keeps its declaration and FR-154 row order. Object
    /// and reference targets contribute identities, not their target's value.
    #[implements("FR-038-AC-681")]
    fn field_holds_event<'a>(
        &'a self,
        name: &'a str,
        budget: &mut Budget<'_, '_>,
    ) -> Result<bool, ValidationFailure> {
        if self.scope.events.as_slice().is_empty()
            || matches!(
                SelectedTypeRef::admit(name),
                Some(Admitted::Native | Admitted::Unit(_))
            )
        {
            return Ok(false);
        }
        let mut seen = SortedSet::new();
        let mut pending = budget.vec(1, MODEL)?;
        pending.push(name);
        while let Some(name) = pending.pop() {
            budget.charge(1)?;
            if !seen.insert(budget, name, MODEL)? {
                continue;
            }
            if self.scope.events.contains(name) {
                return Ok(true);
            }
            if let Some(target) = self.model.aliases.get(name) {
                budget.push(&mut pending, target.as_ref(), MODEL)?;
                continue;
            }
            let Some(&(declaration, kind)) = self.value_declarations.get(name) else {
                continue;
            };
            let members: &[(&str, Option<&str>)] = match kind {
                meaning::Kind::RecordValueType => {
                    &[("fields", Some("typeRef")), ("supertypes", None)]
                }
                meaning::Kind::TupleValueType => &[("positions", Some("typeRef"))],
                meaning::Kind::VariantType => &[("variants", Some("payloadType"))],
                meaning::Kind::SequenceType
                | meaning::Kind::OptionType
                | meaning::Kind::MapType => {
                    let references: &[&str] = match kind {
                        meaning::Kind::SequenceType => &["items"],
                        meaning::Kind::OptionType => &["inner"],
                        _ => &["keys", "values"],
                    };
                    for member in references {
                        budget.charge(1)?;
                        if let Some(target) = declaration.get(member).and_then(View::as_str) {
                            budget.push(&mut pending, target, MODEL)?;
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            for (member, reference) in members {
                for item in list(declaration, member).unwrap_or_default() {
                    budget.charge(1)?;
                    let target = match reference {
                        Some(reference) => item.get(reference).and_then(View::as_str),
                        None => item.as_str(),
                    };
                    if let Some(target) = target {
                        budget.push(&mut pending, target, MODEL)?;
                    }
                }
            }
        }
        Ok(false)
    }

    fn object_ref(&self, type_ref: &str) -> Result<(), (Row, ModelRefusal)> {
        if self.scope.objects.contains(type_ref) || self.scope.refused.contains(type_ref) {
            Ok(())
        } else if self.declared_elsewhere(type_ref) {
            Err((Row::Meaning, ModelRefusal::malformed()))
        } else {
            Err((Row::Reference, ModelRefusal::missing_name()))
        }
    }

    /// Whether the document declares `node`, as a type of any meaning or as a
    /// relationship. The answer comes from the classification of the whole
    /// document, not from the tables still being filled, so it does not depend
    /// on where `node` sorts.
    #[implements("FR-208-AC-12")]
    fn declared_elsewhere(&self, node: &str) -> bool {
        self.scope.all_types.contains(node) || self.scope.relationships.contains(node)
    }

    /// A field type or parameter or result type (FR-154 rows 3 and 4): a
    /// native value type, or a type of the document that is not a
    /// relationship.
    // Reads a selected domain package document's type reference prefix.
    #[implements("FR-038-AC-682")]
    fn check_type_ref(&self, type_ref: &str, path: &[Segment], defects: &mut Defects) {
        let path = joined(path, Segment::Name("typeRef"));
        let resolved = self
            .model
            .resolve_alias(type_ref)
            .and_then(SelectedTypeRef::admit);
        let resolved_name = match &resolved {
            Some(Admitted::Declared(name) | Admitted::Unit(name)) => name,
            _ => type_ref,
        };
        let input = match resolved {
            Some(Admitted::Native) => CheckedTypeRefInput::Native,
            _ => CheckedTypeRefInput::from_wire(resolved_name),
        };
        match input {
            CheckedTypeRefInput::Unit if self.model.unit_refs.contains_key(resolved_name) => {}
            CheckedTypeRefInput::Unit => {
                defects.push(Row::Reference, &path, ModelRefusal::missing_name());
            }
            CheckedTypeRefInput::Native => {}
            CheckedTypeRefInput::Malformed => {
                defects.push(Row::Meaning, &path, ModelRefusal::malformed());
            }
            CheckedTypeRefInput::Declared if self.scope.relationships.contains(resolved_name) => {
                defects.push(Row::Meaning, &path, ModelRefusal::malformed());
            }
            CheckedTypeRefInput::Declared if self.scope.all_types.contains(resolved_name) => {}
            CheckedTypeRefInput::Declared if self.scope.refused.contains(resolved_name) => {}
            CheckedTypeRefInput::Declared => {
                defects.push(Row::Reference, &path, ModelRefusal::missing_name());
            }
        }
    }

    /// A supertype names a type of the document of the declaring type's own
    /// family: a record value type, a process, a state machine, an event type
    /// or, for every other declaration, a nominal object.
    #[implements("FR-038-AC-643", "FR-208-AC-12")]
    fn check_supertype(
        &self,
        supertype: &str,
        meaning: meaning::Kind,
        path: &[Segment],
        defects: &mut Defects,
    ) {
        let eligible = match meaning {
            meaning::Kind::RecordValueType => &self.scope.records,
            meaning::Kind::Process => &self.scope.processes,
            meaning::Kind::StateMachine => &self.scope.state_machines,
            meaning::Kind::EventType => &self.scope.events,
            _ => &self.scope.nominal_objects,
        };
        if eligible.contains(supertype) || self.scope.refused.contains(supertype) {
            return;
        }
        if self.declared_elsewhere(supertype) {
            defects.push(Row::Meaning, path, ModelRefusal::malformed());
        } else {
            defects.push(Row::Reference, path, ModelRefusal::missing_name());
        }
    }

    /// A `redefines` names a member of the document (a member of a refused
    /// type is left to that type's own refusal).
    fn check_redefines(&self, target: &str, path: &[Segment], defects: &mut Defects) {
        let of_refused = target
            .rsplit_once('/')
            .is_some_and(|(owner, _)| self.scope.refused.contains(owner));
        if !self.scope.members.contains(target) && !of_refused {
            defects.push(Row::Reference, path, ModelRefusal::missing_name());
        }
    }

    /// Reads a field or operation's optional redefinition reference.
    fn redefinition(
        &self,
        member: View<'_>,
        base: &[Segment],
        defects: &mut Defects,
        budget: &mut Budget<'_, '_>,
    ) -> Result<Option<Box<str>>, ValidationFailure> {
        let path = joined(base, Segment::Name("redefines"));
        match member.get("redefines").map(View::as_str) {
            None => Ok(None),
            Some(Some(target)) => {
                self.check_redefines(target, &path, defects);
                Ok(Some(budget.text(target, "declarations")?))
            }
            Some(None) => {
                defects.push(Row::Meaning, &path, ModelRefusal::malformed());
                Ok(None)
            }
        }
    }

    /// A `typeRef` with a multiplicity: a field, parameter or result.
    fn slot(
        &self,
        value: View<'_>,
        base: &[Segment],
        defects: &mut Defects,
        budget: &mut Budget<'_, '_>,
    ) -> Result<TypedSlot, ValidationFailure> {
        let type_ref = match text(value, "typeRef") {
            Ok(type_ref) => {
                self.check_type_ref(type_ref, base, defects);
                type_ref
            }
            Err(refusal) => {
                defects.push(
                    Row::Meaning,
                    &joined(base, Segment::Name("typeRef")),
                    refusal,
                );
                ""
            }
        };
        let path = joined(base, Segment::Name("multiplicity"));
        let multiplicity = match semantic_ir_multiplicity(value) {
            Ok(multiplicity) => {
                if multiplicity
                    .upper
                    .is_some_and(|upper| multiplicity.lower > upper)
                {
                    defects.push(
                        Row::Multiplicity,
                        &path,
                        ModelRefusal::new(
                            CheckedPackageRefusalCode::InvalidModelBinding,
                            CheckedPackageRefusalCause::UnpreservedModelMeaning,
                        ),
                    );
                }
                multiplicity
            }
            Err(refusal) => {
                defects.push(Row::Meaning, &path, refusal);
                Multiplicity {
                    lower: 1,
                    upper: Some(1),
                    ordered: false,
                    unique: true,
                }
            }
        };
        let name = value
            .get("name")
            .and_then(View::as_str)
            .map(|name| budget.text(name, "declarations"))
            .transpose()?;
        let selected = self.model.selected_type_ref(type_ref, budget)?;
        let (type_ref, decimal) = self.model.slot_decimal(value, type_ref, selected);
        Ok(TypedSlot {
            name,
            optional: false,
            type_ref,
            decimal,
            multiplicity,
        })
    }

    #[implements("FR-040-AC-40", "FSpec-FR-154-AC-40", "FSpec-FR-154-AC-52")]
    fn member_presence(
        &self,
        value: View<'_>,
        slot: &TypedSlot,
        row: Row,
        base: &[Segment],
        defects: &mut Defects,
    ) -> bool {
        let optional = match value.get("presence").and_then(View::as_str) {
            Some("required") => false,
            Some("optional") => true,
            _ => {
                defects.push(
                    row,
                    &joined(base, Segment::Name("presence")),
                    ModelRefusal::malformed(),
                );
                false
            }
        };
        if optional
            && (slot.multiplicity.lower, slot.multiplicity.upper) == (1, Some(1))
            && matches!(&slot.type_ref, Some(SelectedTypeRef::Declared(name)) if self.scope.option_types.contains(name.as_ref()))
        {
            defects.push(
                row,
                &joined(base, Segment::Name("presence")),
                ModelRefusal::malformed(),
            );
        }
        optional
    }

    /// Resolve clock-only collection edges from the complete authored index,
    /// without validating a later declaration ahead of its own refusal turn.
    #[implements("FR-040-AC-40", "FSpec-FR-341-AC-28", "FSpec-FR-154-AC-23")]
    fn clock_slot_type(
        &self,
        slot: &TypedSlot,
        budget: &mut Budget<'_, '_>,
    ) -> Result<bool, ValidationFailure> {
        let mut name = match slot.type_ref.as_ref() {
            Some(SelectedTypeRef::Native(NativeTypeRef::Clock)) => return Ok(true),
            Some(SelectedTypeRef::Declared(name)) => name.as_ref(),
            _ => return Ok(false),
        };
        // Every followed edge names an alias or collection; a longer path
        // repeats a node. Each lookup is paid before it is inspected.
        let limit = self.model.aliases.len() + self.value_declarations.len();
        for _ in 0..=limit {
            budget.charge_form(1, SET_FORM)?;
            if let Some(target) = self.model.aliases.get(name) {
                name = target;
                continue;
            }
            match SelectedTypeRef::admit(name) {
                Some(Admitted::Native) => return Ok(name == "ix://filament/native/Clock"),
                Some(Admitted::Declared(_)) => {}
                _ => return Ok(false),
            }
            let Some(&(declaration, kind)) = self.value_declarations.get(name) else {
                return Ok(false);
            };
            let member = match kind {
                meaning::Kind::SequenceType => "items",
                meaning::Kind::MapType => "values",
                meaning::Kind::OptionType => "inner",
                // Reference<Clock> and every type with a data part remain data.
                _ => return Ok(false),
            };
            let Some(target) = declaration.get(member).and_then(View::as_str) else {
                return Ok(false);
            };
            name = target;
        }
        Ok(false)
    }

    #[implements("FR-040-AC-40", "FSpec-FR-341-AC-28", "FSpec-FR-154-AC-23")]
    fn clock_slot_shape(
        &self,
        value: View<'_>,
        slot: &TypedSlot,
        parameter: bool,
        base: &[Segment],
        defects: &mut Defects,
        budget: &mut Budget<'_, '_>,
    ) -> Result<(), ValidationFailure> {
        if !self.clock_slot_type(slot, budget)? {
            return Ok(());
        }
        if value.get("nullable").and_then(View::as_bool) != Some(false) {
            defects.push(
                Row::Meaning,
                &joined(base, Segment::Name("nullable")),
                ModelRefusal::malformed(),
            );
        }
        let default = value.get("defaultKind").and_then(View::as_str);
        if (parameter || value.get("defaultKind").is_some()) && default != Some("none") {
            defects.push(
                Row::Meaning,
                &joined(base, Segment::Name("defaultKind")),
                ModelRefusal::malformed(),
            );
        }
        for member in ["defaultValue", "unit", "decimal", "textProfile"] {
            if value.get(member).is_some() {
                defects.push(
                    Row::Meaning,
                    &joined(base, Segment::Name(member)),
                    ModelRefusal::malformed(),
                );
            }
        }
        if value.get("constraints").is_some_and(|constraints| {
            !constraints.as_array().is_some_and(|items| items.is_empty())
        }) {
            defects.push(
                Row::Meaning,
                &joined(base, Segment::Name("constraints")),
                ModelRefusal::malformed(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum RelationshipMember {
    Identity,
    Category,
    Composite,
    Direction,
    Origin,
    SourceEnd,
    TargetEnd,
}

impl RelationshipMember {
    #[string_edge]
    fn from_wire(text: &str) -> Option<Self> {
        match text {
            "identity" => Some(Self::Identity),
            "category" => Some(Self::Category),
            "composite" => Some(Self::Composite),
            "direction" => Some(Self::Direction),
            "origin" => Some(Self::Origin),
            "sourceEnd" => Some(Self::SourceEnd),
            "targetEnd" => Some(Self::TargetEnd),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum RelationshipCategory {
    Structural,
    Behavioral,
    Dataflow,
    Dependency,
    Realization,
    Governance,
    Traceability,
}

impl RelationshipCategory {
    #[string_edge]
    fn from_wire(text: &str) -> Option<Self> {
        match text {
            "structural" => Some(Self::Structural),
            "behavioral" => Some(Self::Behavioral),
            "dataflow" => Some(Self::Dataflow),
            "dependency" => Some(Self::Dependency),
            "realization" => Some(Self::Realization),
            "governance" => Some(Self::Governance),
            "traceability" => Some(Self::Traceability),
            _ => None,
        }
    }
}

/// Closed authored relationship metadata and ends, read at the selection row.
fn semantic_ir_relationship(
    value: View<'_>,
    owner: &str,
    base: &[Segment],
    references: &References<'_>,
    defects: &mut Defects,
    budget: &mut Budget<'_, '_>,
) -> Result<Option<(Box<str>, RelationshipDecl)>, ValidationFailure> {
    let parsed = (|| {
        let members = value.as_object()?;
        if !members
            .keys()
            .all(|key| RelationshipMember::from_wire(key).is_some())
        {
            return None;
        }
        let identity = value.get("identity")?.as_str()?;
        if !valid_relationship_identity(&references.model.identity, identity) {
            return None;
        }
        let direction = RelationshipDirection::from_wire(value.get("direction")?.as_str()?)?;
        if value
            .get("category")
            .and_then(View::as_str)
            .and_then(RelationshipCategory::from_wire)
            .is_none()
            || value.get("composite").and_then(View::as_bool).is_none()
            || !valid_relationship_origin(value.get("origin")?)
        {
            return None;
        }
        let source = relationship_end(value.get("sourceEnd")?, true)?;
        let target = relationship_end(value.get("targetEnd")?, false)?;
        Some((identity, source, target, direction))
    })();
    let Some((identity, source, target, direction)) = parsed else {
        defects.push(Row::Meaning, base, ModelRefusal::malformed());
        return Ok(None);
    };
    for (end, member) in [(&source, "sourceEnd"), (&target, "targetEnd")] {
        if let Err((row, refusal)) = references.object_ref(end.type_ref) {
            defects.push(row, &joined(base, Segment::Name(member)), refusal);
            return Ok(None);
        }
    }
    if source.type_ref != owner {
        defects.push(Row::Meaning, base, ModelRefusal::malformed());
        return Ok(None);
    }
    for (end, member) in [(&source, "sourceEnd"), (&target, "targetEnd")] {
        if end
            .multiplicity
            .upper
            .is_some_and(|upper| end.multiplicity.lower > upper)
        {
            defects.push(
                Row::Multiplicity,
                &joined(base, Segment::Name(member)),
                ModelRefusal::new(
                    CheckedPackageRefusalCode::InvalidModelBinding,
                    CheckedPackageRefusalCause::UnpreservedModelMeaning,
                ),
            );
            return Ok(None);
        }
    }
    let form = "declarations";
    let key = budget.text(identity, form)?;
    let mut own = |end: RelationshipEndView<'_>| -> Result<RelationshipEnd, ValidationFailure> {
        Ok(RelationshipEnd {
            role: end.role.map(|role| budget.text(role, form)).transpose()?,
            type_ref: budget.text(end.type_ref, form)?,
            multiplicity: end.multiplicity,
        })
    };
    let source = own(source)?;
    let target = own(target)?;
    Ok(Some((
        key,
        RelationshipDecl {
            source,
            target,
            direction,
        },
    )))
}

#[ix_trace_rs::string_edge]
fn valid_relationship_identity(package: &str, identity: &str) -> bool {
    identity
        .strip_prefix("ix://")
        .and_then(|rest| rest.strip_prefix(package))
        .and_then(|rest| rest.strip_prefix("/relationship/"))
        .is_some_and(|name| {
            !name.is_empty() && !name.contains('/') && valid_semantic_identity(identity)
        })
}

/// One end of a relationship as the document spells it.
struct RelationshipEndView<'v> {
    role: Option<&'v str>,
    type_ref: &'v str,
    multiplicity: Multiplicity,
}

fn relationship_end(value: View<'_>, required_role: bool) -> Option<RelationshipEndView<'_>> {
    let members = value.as_object()?;
    if !members
        .keys()
        .all(|key| matches!(key, "type" | "role" | "multiplicity"))
    {
        return None;
    }
    let role = match members.get("role") {
        Some(role) => match role.as_str() {
            Some(role) if !role.is_empty() => Some(role),
            _ => return None,
        },
        None if !required_role => None,
        None => return None,
    };
    let multiplicity = value.get("multiplicity")?.as_object()?;
    if !multiplicity
        .keys()
        .all(|key| matches!(key, "lower" | "upper" | "ordered" | "unique"))
    {
        return None;
    }
    Some(RelationshipEndView {
        role,
        type_ref: value
            .get("type")?
            .as_str()
            .filter(|id| valid_semantic_identity(id))?,
        multiplicity: semantic_ir_multiplicity(value).ok()?,
    })
}

fn valid_relationship_origin(value: View<'_>) -> bool {
    OriginView::decode(value).is_some()
}

#[ix_trace_rs::string_edge]
fn valid_semantic_identity(identity: &str) -> bool {
    let Some((org, path)) = identity
        .strip_prefix("ix://")
        .and_then(|rest| rest.split_once('/'))
    else {
        return false;
    };
    org.as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && org.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
        })
        && path
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && path.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b':' | b'/' | b'-')
        })
}

#[ix_trace_rs::string_edge]
fn valid_source_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains('\0')
        && !(path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && path.as_bytes().get(1) == Some(&b':'))
        && !path.split('/').any(|segment| segment == "..")
}

fn valid_semver(version: &str) -> bool {
    let (before_build, build) = version
        .split_once('+')
        .map_or((version, None), |(core, suffix)| (core, Some(suffix)));
    let (core, pre) = before_build
        .split_once('-')
        .map_or((before_build, None), |(core, suffix)| (core, Some(suffix)));
    let parts = core.split('.').collect::<Vec<_>>();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty()
                && (part.len() == 1 || !part.starts_with('0'))
                && part.bytes().all(|byte| byte.is_ascii_digit())
        })
        && [pre, build].into_iter().flatten().all(|suffix| {
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        })
}

/// One member list of the node, or the failure of a member that is not a list.
fn items<'v>(value: View<'v>, member: &'static str, defects: &mut Defects) -> List<'v> {
    items_at(value, member, &[Segment::Name(member)], defects)
}

/// One member identity, or the failure of one that is not `<owner>/<name>`.
fn identity_of(
    member: View<'_>,
    owner: &str,
    path: &[Segment],
    defects: &mut Defects,
    budget: &mut Budget<'_, '_>,
) -> Result<Box<str>, ValidationFailure> {
    match member_identity(member, owner) {
        Ok(identity) => budget.text(identity, "declarations"),
        Err(refusal) => {
            defects.push(
                Row::Meaning,
                &joined(path, Segment::Name("identity")),
                refusal,
            );
            Ok(Box::from(""))
        }
    }
}

/// The frame an operation declares: the closed members of
/// [`SourceOperationFrame`], each absent one empty. `None` when a member is
/// unknown or of the wrong kind.
fn operation_frame(
    raw: View<'_>,
    budget: &mut Budget<'_, '_>,
) -> Result<Option<SourceOperationFrame>, ValidationFailure> {
    let Some(members) = raw.as_object() else {
        return Ok(None);
    };
    if !members.keys().all(|key| {
        matches!(
            key,
            "modifies"
                | "creates"
                | "deletes"
                | "modifies_receiver"
                | "deletes_receiver"
                | "deletes_parameters"
        )
    }) {
        return Ok(None);
    }
    let mut names = |member: &str| -> Result<Option<Vec<Box<str>>>, ValidationFailure> {
        let Some(value) = members.get(member) else {
            return Ok(Some(Vec::new()));
        };
        let Some(items) = value.as_array() else {
            return Ok(None);
        };
        let mut owned = budget.vec(items.len(), "declarations")?;
        for item in items {
            let Some(text) = item.as_str() else {
                return Ok(None);
            };
            owned.push(budget.text(text, "declarations")?);
        }
        Ok(Some(owned))
    };
    let (Some(modifies), Some(creates), Some(deletes), Some(modifies_receiver)) = (
        names("modifies")?,
        names("creates")?,
        names("deletes")?,
        names("modifies_receiver")?,
    ) else {
        return Ok(None);
    };
    let Some(deletes_parameters) = names("deletes_parameters")? else {
        return Ok(None);
    };
    let deletes_receiver = match members.get("deletes_receiver") {
        None => false,
        Some(flag) => match flag.as_bool() {
            Some(flag) => flag,
            None => return Ok(None),
        },
    };
    Ok(Some(SourceOperationFrame {
        modifies,
        creates,
        deletes,
        modifies_receiver,
        deletes_receiver,
        deletes_parameters,
    }))
}

#[string_edge]
#[implements("FR-379-AC-5")]
fn valid_clause_language(language: &str) -> bool {
    if matches!(language, "filament" | "ocl" | "sysml" | "fretish") {
        return true;
    }
    let Some((namespace, name)) = language.split_once(':') else {
        return false;
    };
    namespace
        .bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && namespace.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-')
        })
        && name
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Retain only original pre/post indices whose referenced clause is Filament.
/// The checked subset is independent of submitted checked-package rows.
#[implements("FSpec-FR-341-AC-24", "FSpec-FR-341-AC-26")]
fn imported_operation_positions<'v>(
    operation: View<'v>,
    clauses: &List<'v>,
    member: &'static str,
    base: &[Segment],
    defects: &mut Defects<'v>,
    budget: &mut Budget<'_, '_>,
) -> Result<Vec<ImportedOperationSource>, ValidationFailure> {
    let entries = items_at(
        operation,
        member,
        &joined(base, Segment::Name(member)),
        defects,
    );
    let mut positions = budget.vec(entries.len(), SET_FORM)?;
    for (position, entry) in entries.iter().enumerate() {
        budget.charge(1)?;
        let mut found = None;
        for clause in clauses.iter() {
            budget.charge(
                1_u64
                    .saturating_add(entry.as_str().map_or(0, |id| units(id.len())))
                    .saturating_add(
                        clause
                            .get("clauseId")
                            .and_then(View::as_str)
                            .map_or(0, |id| units(id.len())),
                    ),
            )?;
            if entry.as_str().is_some()
                && clause.get("clauseId").and_then(View::as_str) == entry.as_str()
            {
                found = Some(clause);
                break;
            }
        }
        match found {
            Some(clause) if clause.get("language").and_then(View::as_str) == Some("filament") => {
                if let (Ok(position), Some(text)) = (
                    u64::try_from(position),
                    clause.get("text").and_then(View::as_str),
                ) {
                    let Some(key) = clause.get("identity").and_then(View::as_str) else {
                        continue;
                    };
                    positions.push(ImportedOperationSource {
                        position,
                        clause: budget.text(key, SET_FORM)?,
                        bytes: units(text.len()),
                    });
                } else {
                    defects.context(clause);
                    defects.push(Row::Meaning, base, ModelRefusal::malformed());
                }
            }
            Some(_) => {}
            None => {
                defects.context(operation);
                defects.push(
                    if entry.as_str().is_some() {
                        Row::Reference
                    } else {
                        Row::Meaning
                    },
                    &joined(
                        &joined(base, Segment::Name(member)),
                        Segment::Index(position),
                    ),
                    if entry.as_str().is_some() {
                        ModelRefusal::missing_name()
                    } else {
                        ModelRefusal::malformed()
                    },
                );
            }
        }
    }
    Ok(positions)
}

/// One object type or systems interface; every failure of the node is
/// recorded in `defects`, and the declaration returned is meaningful only
/// when there is none.
// Reads a selected domain package document's supertype references.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
#[implements(
    "FR-038-AC-643",
    "FR-038-AC-680",
    "FR-038-AC-681",
    "FR-154-AC-12",
    "FR-154-AC-20",
    "FR-379-AC-5",
    "FR-040-AC-40",
    "FSpec-FR-154-AC-23",
    "FSpec-FR-154-AC-52"
)]
fn semantic_ir_object_type<'v>(
    value: View<'v>,
    node: &str,
    interface: bool,
    meaning: meaning::Kind,
    references: &References<'_>,
    known_relationships: &SortedMap<Box<str>, RelationshipDecl>,
    defects: &mut Defects<'v>,
    budget: &mut Budget<'_, '_>,
) -> Result<(FieldBearingTypeDecl, Vec<(Box<str>, RelationshipDecl)>), ValidationFailure> {
    const F: &str = SET_FORM;
    let event = meaning == meaning::Kind::EventType;
    if event {
        for member in ["operations", "relationships"] {
            defects.context(value);
            if let Some(declaration) = items(value, member, defects).iter().next() {
                defects.context(declaration);
                defects.push(
                    Row::Meaning,
                    &[Segment::Name(member), Segment::Index(0)],
                    ModelRefusal::malformed(),
                );
            }
        }
        defects.context(value);
    }
    let field_rows = items(value, "fields", defects);
    defects.context(value);
    let operation_rows = if event {
        List::empty()
    } else {
        items(value, "operations", defects)
    };
    let fields_path = [Segment::Name("fields")];
    let operations_path = [Segment::Name("operations")];
    // A clause, state, transition or step nests under its owner like a field
    // or an operation, so reusing a field or operation name repeats its
    // identity; these lists follow the operations in the one sequence.
    let nested = |member: &'static str| {
        if event {
            List::empty()
        } else {
            list(value, member).unwrap_or_default()
        }
    };
    let clause_rows = nested("clauses");
    let state_rows = nested("states");
    let transition_rows = nested("transitions");
    let step_rows = nested("steps");
    let clauses_path = [Segment::Name("clauses")];
    let states_path = [Segment::Name("states")];
    let transitions_path = [Segment::Name("transitions")];
    let steps_path = [Segment::Name("steps")];
    let repeated_members = repeated_identities(
        &[
            (&fields_path, &field_rows),
            (&operations_path, &operation_rows),
            (&clauses_path, &clause_rows),
            (&states_path, &state_rows),
            (&transitions_path, &transition_rows),
            (&steps_path, &step_rows),
        ],
        Row::MemberDuplicate,
        false,
        defects,
        budget,
    )?;
    for (index, clause) in list(value, "clauses")
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        defects.context(clause);
        let base = [Segment::Name("clauses"), Segment::Index(index)];
        let id = clause.get("clauseId").and_then(View::as_str);
        let identity_bytes = clause
            .get("identity")
            .and_then(View::as_str)
            .map_or(0, |identity| units(identity.len()));
        budget.charge(
            identity_bytes
                .saturating_add(units(node.len()))
                .saturating_add(id.map_or(0, |id| units(id.len()))),
        )?;
        let identity = identity_of(clause, node, &base, defects, budget)?;
        if !id.is_some_and(|id| is_member_name(id) && identity.rsplit('/').next() == Some(id)) {
            defects.push(
                Row::MemberName,
                &joined(&base, Segment::Name("clauseId")),
                ModelRefusal::malformed(),
            );
        }
        if !clause
            .get("language")
            .and_then(View::as_str)
            .is_some_and(valid_clause_language)
        {
            defects.context(clause);
            defects.push(
                Row::Meaning,
                &[
                    Segment::Name("clauses"),
                    Segment::Index(index),
                    Segment::Name("language"),
                ],
                ModelRefusal::malformed(),
            );
        }
    }
    let mut fields = budget.vec(field_rows.len(), F)?;
    for (index, field) in field_rows.iter().enumerate() {
        defects.context(field);
        let base = [Segment::Name("fields"), Segment::Index(index)];
        if field
            .get("typeRef")
            .and_then(View::as_str)
            .is_some_and(|name| references.scope.record_field_forbidden.contains(name))
        {
            defects.push(
                Row::Meaning,
                &joined(&base, Segment::Name("typeRef")),
                ModelRefusal::malformed(),
            );
        }
        if let Some(name) = field.get("typeRef").and_then(View::as_str) {
            if references.field_holds_event(name, budget)? {
                defects.push(
                    Row::Meaning,
                    &joined(&base, Segment::Name("typeRef")),
                    ModelRefusal::malformed(),
                );
            }
        }
        let redefines = references.redefinition(field, &base, defects, budget)?;
        let slot = references.slot(field, &base, defects, budget)?;
        let optional = references.member_presence(field, &slot, Row::Meaning, &base, defects);
        if !repeated_members.contains(&(0, index)) {
            check_member_name(field, node, field, &base, Row::MemberName, defects);
        }
        fields.push(FieldDecl {
            identity: identity_of(field, node, &base, defects, budget)?,
            slot,
            optional,
            redefines,
        });
    }
    let mut operations = budget.vec(operation_rows.len(), F)?;
    for (index, operation) in operation_rows.iter().enumerate() {
        defects.context(operation);
        let base = [Segment::Name("operations"), Segment::Index(index)];
        let operation_identity = identity_of(operation, node, &base, defects, budget)?;
        if !repeated_members.contains(&(1, index)) {
            check_member_name(operation, node, operation, &base, Row::MemberName, defects);
        }
        let params_path = joined(&base, Segment::Name("params"));
        let declared = items_at(operation, "params", &params_path, defects);
        let mut parameters = budget.vec(declared.len(), F)?;
        let colliding_params = repeated_identities(
            &[(&params_path, &declared)],
            Row::ParameterDuplicate,
            true,
            defects,
            budget,
        )?;
        for (position, parameter) in declared.iter().enumerate() {
            defects.context(parameter);
            let at = joined(&params_path, Segment::Index(position));
            let repeated = colliding_params.contains(&(0, position));
            if !repeated && parameter.get("identity").is_some() {
                identity_of(parameter, &operation_identity, &at, defects, budget)?;
            }
            if !repeated {
                check_member_name(
                    parameter,
                    &operation_identity,
                    operation,
                    &at,
                    Row::ParameterName,
                    defects,
                );
            }
            let mut slot = references.slot(parameter, &at, defects, budget)?;
            defects.context(operation);
            slot.optional =
                references.member_presence(parameter, &slot, Row::ParameterPresence, &at, defects);
            defects.context(parameter);
            references.clock_slot_shape(parameter, &slot, true, &at, defects, budget)?;
            parameters.push(slot);
        }
        drop(colliding_params);
        defects.context(operation);
        let result = match operation.get("returns") {
            Some(returns) => {
                let at = joined(&base, Segment::Name("returns"));
                let slot = references.slot(returns, &at, defects, budget)?;
                references.clock_slot_shape(returns, &slot, false, &at, defects, budget)?;
                Some(slot)
            }
            None => None,
        };
        let frame = match operation.get("frame") {
            Some(raw) => match operation_frame(raw, budget)? {
                Some(frame) => frame,
                None => {
                    defects.push(
                        Row::Meaning,
                        &joined(&base, Segment::Name("frame")),
                        ModelRefusal::malformed(),
                    );
                    SourceOperationFrame::default()
                }
            },
            None => SourceOperationFrame::default(),
        };
        operations.push(OperationDecl {
            identity: operation_identity,
            parameters,
            result,
            frame,
            redefines: references.redefinition(operation, &base, defects, budget)?,
            imported_preconditions: imported_operation_positions(
                operation,
                &clause_rows,
                "pre",
                &base,
                defects,
                budget,
            )?,
            imported_postconditions: imported_operation_positions(
                operation,
                &clause_rows,
                "post",
                &base,
                defects,
                budget,
            )?,
        });
    }
    defects.context(value);
    let relationship_rows = if event {
        List::empty()
    } else {
        items(value, "relationships", defects)
    };
    let mut relationships = budget.vec(relationship_rows.len(), F)?;
    let mut local_relationships: SortedSet<&str> =
        SortedSet::with_capacity(budget, relationship_rows.len(), F)?;
    for (index, relationship) in relationship_rows.iter().enumerate() {
        defects.context(relationship);
        let base = [Segment::Name("relationships"), Segment::Index(index)];
        if let Some(identity) = relationship
            .get("identity")
            .and_then(View::as_str)
            .filter(|identity| valid_relationship_identity(&references.model.identity, identity))
        {
            if known_relationships.contains_key(identity)
                || !local_relationships.insert(budget, identity, F)?
            {
                defects.push(
                    Row::Duplicate,
                    &joined(&base, Segment::Name("identity")),
                    ModelRefusal::new(
                        CheckedPackageRefusalCode::InvalidModelBinding,
                        CheckedPackageRefusalCause::ConflictingBinding,
                    ),
                );
            }
        }
        if let Some(declared) =
            semantic_ir_relationship(relationship, node, &base, references, defects, budget)?
        {
            relationships.push(declared);
        }
    }
    drop(local_relationships);
    defects.context(value);
    let is_abstract = match value.get("abstract") {
        None => false,
        Some(value) => match value.as_bool() {
            Some(is_abstract) => is_abstract,
            None => {
                defects.push(
                    Row::Meaning,
                    &[Segment::Name("abstract")],
                    ModelRefusal::malformed(),
                );
                false
            }
        },
    };
    let supertype_rows = items(value, "supertypes", defects);
    let mut supertypes = budget.vec(supertype_rows.len(), F)?;
    for (index, supertype) in supertype_rows.iter().enumerate() {
        let path = [Segment::Name("supertypes"), Segment::Index(index)];
        match supertype.as_str() {
            Some(supertype) => {
                references.check_supertype(supertype, meaning, &path, defects);
                supertypes.push(budget.text(supertype, F)?);
            }
            None => defects.push(Row::Meaning, &path, ModelRefusal::malformed()),
        }
    }
    drop(repeated_members);
    Ok((
        FieldBearingTypeDecl {
            interface,
            is_abstract,
            supertypes,
            fields,
            operations,
        },
        relationships,
    ))
}

/// FR-154's repeated-identity row over one owner's member lists, read in
/// order as one sequence: a member whose identity an earlier member declares
/// refuses under `row` as a conflicting binding at its own path, naming that
/// identity. Returns the (list, position) of every refused member, and of
/// the earlier member it repeats when `with_first`; the caller skips the name
/// check of each.
#[implements("FR-154-AC-13")]
fn repeated_identities<'v>(
    lists: &[(&[Segment], &List<'v>)],
    row: Row,
    with_first: bool,
    defects: &mut Defects<'v>,
    budget: &mut Budget<'_, '_>,
) -> Result<SortedSet<(usize, usize)>, ValidationFailure> {
    const F: &str = SET_FORM;
    let total = lists.iter().map(|(_, members)| members.len()).sum();
    let mut seen: SortedMap<&str, (usize, usize)> = SortedMap::with_capacity(budget, total, F)?;
    let mut colliding = SortedSet::with_capacity(budget, total, F)?;
    for (list, (path, members)) in lists.iter().enumerate() {
        for (position, member) in members.iter().enumerate() {
            let Some(identity) = member.get("identity").and_then(View::as_str) else {
                continue;
            };
            if let Some(&first) = seen.get(identity) {
                if with_first {
                    colliding.insert(budget, first, F)?;
                }
                colliding.insert(budget, (list, position), F)?;
                defects.context(member);
                defects.push(
                    row,
                    &joined(path, Segment::Index(position)),
                    ModelRefusal::new(
                        CheckedPackageRefusalCode::InvalidModelBinding,
                        CheckedPackageRefusalCause::ConflictingBinding,
                    ),
                );
            } else {
                seen.insert(budget, identity, (list, position), F)?;
            }
        }
    }
    Ok(colliding)
}

/// A member list nested at `path`, or the failure of one that is not a list.
fn items_at<'v>(
    value: View<'v>,
    member: &'static str,
    path: &[Segment],
    defects: &mut Defects,
) -> List<'v> {
    list(value, member).unwrap_or_else(|refusal| {
        defects.push(Row::Meaning, path, refusal);
        List::empty()
    })
}

/// A fixture value as the view the reader takes, kept alive for the test run.
#[cfg(test)]
pub(in crate::checked_package::v2) fn view_of(value: &serde_json::Value) -> View<'static> {
    let bytes = serde_json::to_vec(value).expect("encode fixture");
    let document = filament_canonical::read(&bytes, 1 << 30).expect("read fixture");
    View::root(Box::leak(Box::new(document)))
}

#[cfg(test)]
pub(super) mod tests;

#[cfg(test)]
mod structural_member_type_tests {
    use super::{declaration_id, CollectionKind, DeclarationForm, IntegerBounds, MemberType};
    use serde_json::json;

    #[ix_trace_rs::trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn member_type_identity_allocates_only_reserved_storage() {
        use super::{Budget, RationalBounds, TextBounds};
        use crate::checked_package::v2::{native_join_budget::NativeJoinBudget, WorkMeter};
        let target = declaration_id("model", DeclarationForm::ObjectType, "Thing");
        let bounds = RationalBounds {
            numerator_min: i128::MIN,
            numerator_max: i128::MAX,
            denominator_min: 1,
            denominator_max: 99,
        };
        let cases = [
            MemberType::Integer,
            MemberType::Reference(target.clone()),
            MemberType::Record(target.clone()),
            MemberType::IntRange(IntegerBounds {
                lower: i128::MIN,
                upper: i128::MAX,
            }),
            MemberType::RationalRange(bounds),
            MemberType::CarriedRational(bounds, target),
            MemberType::TextBounds(TextBounds {
                lower: 0,
                upper: u64::MAX,
                profile: "nfc".into(),
            }),
            MemberType::Option(Box::new(MemberType::Collection {
                kind: CollectionKind::Set,
                element: Box::new(MemberType::Boolean),
                bounds: Some((0, u64::MAX)),
            })),
        ];
        for member in cases {
            let expected = member.node_id("checked");
            let run = |limit| {
                let mut native = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
                let mut result = None;
                let measured = allocation_counter::measure(|| {
                    let mut meter = WorkMeter::over(&mut native);
                    let mut budget = Budget::new(&mut meter, 0, u64::MAX);
                    result = Some(member.node_id_in("checked", &mut budget));
                });
                (
                    result.expect("ran"),
                    measured.bytes_total,
                    native.read_storage_consumed(),
                )
            };
            let (actual, allocated, charged) = run(u64::MAX);
            assert_eq!(actual.expect("unlimited"), expected);
            assert!(charged > 0);
            assert_eq!(allocated, charged, "{member:?}");
            assert_eq!(run(charged).0.expect("exact limit"), expected);
            assert!(run(charged - 1).0.is_err(), "one short: {member:?}");
        }
    }

    /// Trace: FR-038-AC-364, FR-322-AC-62.
    #[test]
    fn selected_member_types_use_structural_paths() {
        let object = declaration_id(
            "acme/orders",
            DeclarationForm::ObjectType,
            "ix://acme/orders/Order",
        );
        let reference = MemberType::Reference(object.clone())
            .node_id("example")
            .expect("reference type");
        assert_eq!(
            serde_json::to_value(&reference).expect("encode reference"),
            json!({"package":"example","path":["composite_type","reference",
                {"package":"acme/orders","path":["model","object_type","ix://acme/orders/Order"],"ordinal":0}
            ],"ordinal":0})
        );
        let bounded = MemberType::Collection {
            kind: CollectionKind::Sequence,
            element: Box::new(MemberType::Reference(object)),
            bounds: Some((0, 3)),
        }
        .node_id("example")
        .expect("bounded sequence");
        assert_eq!(bounded.path.len(), 8);
        assert_eq!(
            bounded.path[0],
            super::CheckedNodePathSegment::Name("bounded_domain".into())
        );
        let integer_range = MemberType::IntRange(IntegerBounds {
            lower: -9,
            upper: 9,
        })
        .node_id("example")
        .expect("integer range");
        assert_eq!(
            serde_json::to_value(&integer_range).expect("encode range")["path"],
            json!(["bounded_domain","integer_range","min",
                {"package":"example","path":["scalar_type","integer"],"ordinal":0},
                "-9","max","9"])
        );
    }

    /// Trace: FR-322-AC-478.
    #[test]
    fn selected_decimal_policy_and_bounds_name_the_scaled_decimal_range() {
        let declared = |policy: serde_json::Value, constraints: serde_json::Value| {
            let mut value = json!({"identity":"ix://example/Soc","scalar":"decimal",
                "constraints":constraints});
            if !policy.is_null() {
                value["decimal"] = policy;
            }
            value
        };
        let bound = |keyword: &str, value: &str| json!({"keyword":keyword,"appliesTo":"ix://example/Soc","operands":{"value":value}});
        let unit_refs = crate::checked_package::v2::model_members::UnitRefs::default();
        let read = |value: serde_json::Value| {
            super::semantic_ir_value_type(super::view_of(&value), &unit_refs)
        };
        let bounds_of = |value: Option<super::ValueBounds>| match value {
            Some(super::ValueBounds::Decimal(bounds)) => (
                bounds.coefficient_min,
                bounds.coefficient_max,
                bounds.scale_min,
            ),
            other => panic!("expected decimal bounds, got {other:?}"),
        };
        // `Soc`, `Price`, `Margin` of FR-322-AC-478 and a scale-3 `Tax`.
        assert_eq!(
            bounds_of(read(declared(
                json!({"precision":5,"scale":2}),
                json!([bound("min", "0"), bound("max", "1")])
            ))),
            (0, 100, 2)
        );
        assert_eq!(
            bounds_of(read(declared(json!({"precision":10,"scale":2}), json!([])))),
            (-9_999_999_999, 9_999_999_999, 2)
        );
        assert_eq!(
            bounds_of(read(declared(
                json!({"precision":4,"scale":1}),
                json!([bound("exclusiveMin", "-1"), bound("exclusiveMax", "1")])
            ))),
            (-9, 9, 1)
        );
        assert_eq!(
            bounds_of(read(declared(
                json!({"precision":3,"scale":3}),
                json!([bound("min", "0.125")])
            ))),
            (125, 999, 3)
        );
        // The tighter of a bound and the precision wins; trailing zeros beyond
        // the scale are exact.
        assert_eq!(
            bounds_of(read(declared(
                json!({"precision":3,"scale":1}),
                json!([bound("max", "1000"), bound("min", "-2.50")])
            ))),
            (-25, 999, 1)
        );
        // A keyword the decimal type does not use (`enumValues` holds `values`,
        // not `value`) leaves the type typed.
        assert_eq!(
            bounds_of(read(declared(
                json!({"precision":5,"scale":2}),
                json!([
                    {"keyword":"enumValues","appliesTo":"ix://example/Soc","operands":{"values":["0.5","1"]}},
                    bound("max", "1")
                ])
            ))),
            (-99999, 100, 2)
        );
        // No policy, a bound inexact at the scale, and a reversed range keep
        // no type.
        assert!(read(declared(json!(null), json!([]))).is_none());
        assert!(read(declared(
            json!({"precision":5,"scale":2}),
            json!([bound("min", "0.005")])
        ))
        .is_none());
        assert!(read(declared(
            json!({"precision":5,"scale":2}),
            json!([bound("min", "2"), bound("max", "1")])
        ))
        .is_none());
        // The node is the structural `decimal_range` of the equal source form.
        let id = MemberType::DecimalRange(super::DecimalBounds {
            coefficient_min: 0,
            coefficient_max: 100,
            scale_min: 2,
            scale_max: 2,
        })
        .node_id("example")
        .expect("decimal range");
        let scalar =
            |form: &str| json!({"package":"example","path":["scalar_type",form],"ordinal":0});
        assert_eq!(
            serde_json::to_value(&id).expect("encode decimal range")["path"],
            json!([
                "bounded_domain",
                "decimal_range",
                "coefficient_min",
                scalar("integer"),
                "0",
                "coefficient_max",
                "100",
                "scale_min",
                "2",
                "scale_max",
                "2",
                "rounding",
                scalar("text"),
                "exact",
                scalar("decimal")
            ])
        );
    }

    /// Trace: FR-069-AC-8, FR-322-AC-380.
    #[test]
    fn selected_rational_bounds_require_four_integer_carriers_and_name_the_rational_shape() {
        let declared = |value: serde_json::Value| {
            json!({"identity":"ix://example/Ratio",
            "scalar":"rational","constraints":value})
        };
        let constraints = |nmin: serde_json::Value| {
            json!([
                {"keyword":"minNumerator","appliesTo":"ix://example/Ratio","operands":{"value":nmin}},
                {"keyword":"maxNumerator","appliesTo":"ix://example/Ratio","operands":{"value":7}},
                {"keyword":"minDenominator","appliesTo":"ix://example/Ratio","operands":{"value":1}},
                {"keyword":"maxDenominator","appliesTo":"ix://example/Ratio","operands":{"value":12}}
            ])
        };
        let unit_refs = crate::checked_package::v2::model_members::UnitRefs::default();
        let value = super::semantic_ir_value_type(
            super::view_of(&declared(constraints(json!(-3)))),
            &unit_refs,
        )
        .expect("bounded Rational");
        let super::ValueBounds::Rational(bounds, None) = value else {
            panic!("Rational value type must retain Rational bounds");
        };
        let id = MemberType::RationalRange(bounds)
            .node_id("example")
            .expect("rational range");
        assert_eq!(
            serde_json::to_value(&id).expect("encode rational range")["path"],
            json!(["bounded_domain","rational_range","numerator_min",
                {"package":"example","path":["scalar_type","integer"],"ordinal":0},
                "-3","numerator_max","7","denominator_min","1","denominator_max","12"])
        );
        let unit = super::derived_id("example", "scalar_type", "unit", Vec::new());
        let mut refs = std::collections::BTreeMap::new();
        refs.insert("ix://filament/unit/m".into(), unit.clone());
        let refs = super::tests::unit_refs_of(refs);
        let mut with_unit = declared(constraints(json!(-3)));
        with_unit["unit"] = json!("ix://filament/unit/m");
        let super::ValueBounds::Rational(carried_bounds, Some(actual_unit)) =
            super::semantic_ir_value_type(super::view_of(&with_unit), &refs)
                .expect("unit-bearing Rational")
        else {
            panic!("unit-bearing Rational must retain its unit");
        };
        assert_eq!(actual_unit, unit);
        let carried = MemberType::CarriedRational(carried_bounds, actual_unit)
            .node_id("example")
            .expect("carried Rational");
        assert_eq!(
            serde_json::to_value(carried).expect("encode carried rational")["path"],
            json!(["scalar_type", "carried_quantity", unit, id, "rounding",
                {"package":"example","path":["scalar_type","text"],"ordinal":0}, "exact"])
        );
        for bad in [json!(-3.5), json!(null)] {
            assert!(
                super::semantic_ir_value_type(
                    super::view_of(&declared(constraints(bad.clone()))),
                    &unit_refs
                )
                .is_none(),
                "wrong bound carrier must not become a bounded type"
            );
            let (refusal, path) =
                super::rational_value_type(super::view_of(&declared(constraints(bad))), &unit_refs)
                    .expect_err("wrong carrier must refuse before tuple or payload admission");
            assert_eq!(refusal, super::ModelRefusal::malformed());
            assert_eq!(path, super::RationalPath::constraint(0, "operands"));
        }
        assert!(
            super::semantic_ir_value_type(super::view_of(&declared(json!([]))), &unit_refs)
                .is_none(),
            "unbounded Rational must remain unmapped"
        );
    }

    /// Trace: FR-038-AC-487, FR-322-AC-380, TC-981 (RV-01..RV-03).
    #[test]
    fn selected_rational_bounds_preserve_canonical_signed_64_values() {
        use super::{
            document::admit_document, Budget, CheckedPackageRefusalCause, ModelRefusal,
            RationalValueError, SelectionFailure, UnitRefs, ValueBounds, View, WorkMeter,
        };

        let selected = |lower: serde_json::Value, upper: serde_json::Value| {
            json!({
                "package":{"identity":"test/orders"},
                "types":[{"identity":"ix://test/orders/Ratio","scalar":"rational",
                    "constraints":[
                        {"keyword":"minNumerator","appliesTo":"ix://test/orders/Ratio","operands":{"value":lower}},
                        {"keyword":"maxNumerator","appliesTo":"ix://test/orders/Ratio","operands":{"value":upper}},
                        {"keyword":"minDenominator","appliesTo":"ix://test/orders/Ratio","operands":{"value":1}},
                        {"keyword":"maxDenominator","appliesTo":"ix://test/orders/Ratio","operands":{"value":12}}
                    ]}]
            })
        };
        let read = |document: &serde_json::Value| {
            let bytes = serde_json::to_vec(document).expect("selected document");
            let mut meter = WorkMeter::new(u64::MAX);
            let mut budget = Budget::new(&mut meter, 0, u64::MAX);
            admit_document("test/orders", Some(&bytes), &mut budget)
        };
        let unit_refs = UnitRefs::default();
        for (lower, upper, expected_lower, expected_upper) in [
            (
                json!(-9_007_199_254_740_992_i64),
                json!(9_007_199_254_740_992_i64),
                -9_007_199_254_740_992_i128,
                9_007_199_254_740_992_i128,
            ),
            (
                json!("-9223372036854775808"),
                json!("9223372036854775807"),
                i128::from(i64::MIN),
                i128::from(i64::MAX),
            ),
            (json!("-3"), json!("7"), -3, 7),
        ] {
            let document = read(&selected(lower, upper)).expect("canonical selected document");
            let Some(ValueBounds::Rational(bounds, None)) = super::rational_value_type(
                View::root(&document)
                    .get("types")
                    .and_then(View::as_array)
                    .and_then(|types| types.iter().next())
                    .expect("first type"),
                &unit_refs,
            )
            .expect("selected Rational bounds") else {
                panic!("selected Rational bounds must remain exact");
            };
            assert_eq!(
                (bounds.numerator_min, bounds.numerator_max),
                (expected_lower, expected_upper)
            );
            let id = super::MemberType::RationalRange(bounds)
                .node_id("test/orders")
                .expect("rational range node");
            let path = serde_json::to_value(id).expect("structural node key")["path"]
                .as_array()
                .expect("rational range path")
                .clone();
            assert_eq!(path[4], json!(expected_lower.to_string()));
            assert_eq!(path[6], json!(expected_upper.to_string()));
        }

        for bad in [
            "01",
            "+1",
            "-0",
            "3/4",
            "9223372036854775808",
            "-9223372036854775809",
        ] {
            let document =
                read(&selected(json!(-3), json!(bad))).expect("well-shaped selected document");
            let (refusal, path): RationalValueError = super::rational_value_type(
                View::root(&document)
                    .get("types")
                    .and_then(View::as_array)
                    .and_then(|types| types.iter().next())
                    .expect("first type"),
                &unit_refs,
            )
            .expect_err("non-canonical or out-of-range decimal refuses");
            assert_eq!(refusal, ModelRefusal::malformed(), "{bad}");
            assert_eq!(
                path,
                super::RationalPath::constraint(1, "operands"),
                "{bad}"
            );
        }
        for (constraint, unsafe_integer) in [
            (1, 9_007_199_254_740_993_i64),
            (1, 9_007_199_254_740_994_i64),
            (0, -9_007_199_254_740_994_i64),
        ] {
            let (lower, upper) = if constraint == 0 {
                (json!(unsafe_integer), json!(7))
            } else {
                (json!(-3), json!(unsafe_integer))
            };
            let result = read(&selected(lower, upper));
            let Err(SelectionFailure::InexactNumber {
                document_pointer,
                cause,
            }) = result
            else {
                panic!("unsafe JSON integer must refuse before selected-model typing: {result:?}");
            };
            assert_eq!(cause, CheckedPackageRefusalCause::InexactInteger);
            assert_eq!(
                document_pointer.to_string(),
                format!("/types/0/constraints/{constraint}/operands/value")
            );
        }
    }
}

#[cfg(test)]
mod model_work_position_tests {
    use super::*;
    use ix_trace_rs::trace;
    #[test]
    #[trace("TC-472", "FR-038-AC-511")]
    fn model_owner_work_denial_prepays_exact_pointer_before_construction() {
        let path = super::super::stage_storage::Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(4)
            .key("owner");
        let length = "/semantic_graph/nodes/4/owner".len() as u64;
        let run = |work, storage| {
            let mut caller = NativeJoinBudget::new(work, 0).with_read_storage_limit(storage);
            let mut stop = None;
            let allocated = allocation_counter::measure(|| {
                let mut meter = WorkMeter::over(&mut caller);
                stop = Some(Budget::node(&mut meter, 4).charge_at_position(1, "model", path));
            });
            (stop.expect("charge"), caller, allocated.bytes_total)
        };
        let (result, caller, allocated) = run(1, 0);
        assert!(result.is_ok());
        assert_eq!(allocated, 0);
        assert_eq!(caller.consumed().work, 1);
        let (result, mut caller, allocated) = run(0, length);
        let Err(ValidationFailure::Budget(stop)) = result else {
            panic!("work denial");
        };
        assert_eq!(stop.resource, super::super::PackageReadResource::Work);
        assert_eq!(stop.amount, 1);
        assert_eq!(
            stop.path.as_ref().map(JsonPointer::as_str),
            Some("/semantic_graph/nodes/4/owner")
        );
        assert_eq!(allocated, length);
        assert_eq!(caller.read_storage_consumed(), length);
        assert_eq!(
            caller.first_unpaid_locus(),
            Some(NativeJoinLocus {
                source: NativeJoinLocusSource::PackageRead(PackageReadStage::Graph, 4),
                form: "model"
            })
        );
        assert_eq!(caller.take_prepaid_diagnostic(), Some(true));
        let (result, mut caller, allocated) = run(0, length - 1);
        let Err(ValidationFailure::Budget(stop)) = result else {
            panic!("work denial without affordable pointer");
        };
        assert!(stop.path.is_none());
        assert_eq!(stop.amount, 1);
        assert_eq!(allocated, 0);
        assert_eq!(caller.read_storage_consumed(), 0);
        assert_eq!(caller.take_prepaid_diagnostic(), Some(false));
    }
}

#[cfg(test)]
mod declaration_id_rows {
    use super::{declaration_id, DeclarationForm};
    use crate::checked_package::shared::CheckedNodePathSegment;
    use ix_trace_rs::trace;

    /// One row per form: the form's `[tag, form, node]` path (node: the IR node
    /// identity), ordinal 0, as the owner join expects a selected model declaration to carry it.
    #[test]
    #[trace("FR-038-AC-655")]
    fn each_declaration_form_has_its_tag_form_node_path() {
        let rows = [
            (DeclarationForm::ObjectType, "model", "object_type"),
            (DeclarationForm::StateMachine, "model", "state_machine"),
            (DeclarationForm::Process, "model", "process"),
            (
                DeclarationForm::PersistenceInterface,
                "model",
                "persistence_interface",
            ),
            (
                DeclarationForm::RecordValueType,
                "model",
                "record_value_type",
            ),
            (DeclarationForm::TupleValueType, "model", "tuple_value_type"),
            (DeclarationForm::VariantType, "model", "variant_type"),
            (
                DeclarationForm::SystemsInterface,
                "model",
                "systems_interface",
            ),
            (DeclarationForm::Relationship, "relation", "relationship"),
            (DeclarationForm::Population, "relation", "population"),
        ];
        for (form, tag, semantic_form) in rows {
            let id = declaration_id("acme/dom", form, "ix://acme/orders/Order");
            let name = |text: &str| CheckedNodePathSegment::Name(text.into());
            assert_eq!(id.package.as_ref(), "acme/dom");
            assert_eq!(
                id.path,
                vec![
                    name(tag),
                    name(semantic_form),
                    name("ix://acme/orders/Order")
                ]
            );
            assert_eq!(id.ordinal, 0);
        }
    }
}
