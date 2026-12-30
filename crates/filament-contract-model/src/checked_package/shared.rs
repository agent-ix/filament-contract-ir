//! Version-neutral I04 `CheckedPackage` vocabulary.
//!
//! These types carry no contract-version-specific shape of their own: they
//! are the caller-facing limits, refusal/incomplete outcomes, and locked
//! source/occurrence records that the current reader and its lowering
//! pipeline both use unchanged.

use filament_canonical::{Encode, Error as CanonicalError, FixedShape, Sink, Writer};
use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The bytes one shared `Arc<str>` of `len` text bytes requests: the strong
/// and weak counts and the text, rounded up to the counts' alignment.
pub(crate) const fn arc_str_bytes(len: usize) -> usize {
    let header = 2 * std::mem::size_of::<usize>();
    let align = std::mem::align_of::<usize>();
    header.saturating_add(len).saturating_add(align - 1) / align * align
}

fn triomphe_arc_allocation_bytes<T>() -> Result<u64, filament_exact::Stop> {
    let header = std::alloc::Layout::new::<std::sync::atomic::AtomicUsize>()
        .extend(std::alloc::Layout::new::<T>())
        .map(|(layout, _)| layout)
        .map_err(|_| {
            filament_exact::Stop::Physical(filament_exact::PhysicalStop::Capacity {
                requested: filament_exact::Needed::Unrepresentable,
            })
        })?;
    u64::try_from(header.pad_to_align().size()).map_err(|_| {
        filament_exact::Stop::Physical(filament_exact::PhysicalStop::Capacity {
            requested: filament_exact::Needed::Unrepresentable,
        })
    })
}

fn try_refusal_arc_with<T, E>(
    value: T,
    requested_bytes: u64,
    allocate: impl FnOnce(T) -> Result<triomphe::Arc<T>, E>,
) -> Result<triomphe::Arc<T>, filament_exact::Stop> {
    allocate(value).map_err(|_| {
        filament_exact::Stop::Physical(filament_exact::PhysicalStop::Allocation {
            requested_bytes: usize::try_from(requested_bytes).unwrap_or(usize::MAX),
        })
    })
}

/// [`deserialize_arc_str`] for a map value read by hand.
struct SharedText;

impl<'de> serde::de::DeserializeSeed<'de> for SharedText {
    type Value = std::sync::Arc<str>;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserialize_arc_str(deserializer)
    }
}

#[cfg(test)]
mod refusal_backing_allocation_tests {
    use super::*;
    use ix_trace_rs::trace;

    fn refusal() -> CheckedPackageRefusal {
        CheckedPackageRefusal::new(RefusalFields {
            code: CheckedPackageRefusalCode::MalformedWire,
            path: None,
            cause: None,
            locus: None,
            contract_version: None,
            document_pointer: None,
        })
    }

    fn refusal_with_pointers() -> CheckedPackageRefusal {
        CheckedPackageRefusal::new(RefusalFields {
            code: CheckedPackageRefusalCode::MalformedWire,
            path: Some(JsonPointer::parse("/path").unwrap()),
            cause: None,
            locus: None,
            contract_version: None,
            document_pointer: Some(JsonPointer::parse("/document").unwrap()),
        })
    }

    fn admitted_refusal_with_pointers(
        owner: &filament_exact::StorageBudget,
    ) -> CheckedPackageRefusal {
        let bounds = crate::exact_fixture::bounds();
        let mut value = refusal_with_pointers();
        let payload = value.owned_bytes();
        value
            .with_building_storage(owner.reserve(payload).unwrap())
            .unwrap();
        value
            .retain_building_pointer_storage(&bounds, owner)
            .unwrap();
        value
            .retain_storage(owner.reserve(0).unwrap(), &bounds, owner)
            .unwrap()
    }

    fn pointer_backing_bytes(text: &str) -> u64 {
        let owner =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 4096);
        let bounds = crate::exact_fixture::bounds();
        let pointer = JsonPointer::from_admitted_escaped(
            text.to_owned(),
            owner.reserve(text.len() as u64).unwrap(),
            &bounds,
            &owner,
        )
        .unwrap();
        let held = owner.live();
        drop(pointer);
        assert_eq!(owner.live(), 0);
        held
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn retained_refusal_clone_keeps_its_reservation_until_the_last_clone() {
        let owner =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 4096);
        let value = admitted_refusal_with_pointers(&owner);
        let held = owner.live();
        assert!(held > 0);
        let clone = value.clone();
        drop(value);
        assert_eq!(owner.live(), held);
        assert_eq!(clone.primary_path().unwrap().as_str(), "/path");
        drop(clone);
        assert_eq!(owner.live(), 0);
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn extracted_refusal_pointers_keep_only_their_shared_backing_alive() {
        let owner =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 4096);
        let value = admitted_refusal_with_pointers(&owner);
        let held = owner.live();
        let path_address = value.primary_path().unwrap().as_str().as_ptr();
        let document_address = value.document_pointer().unwrap().as_str().as_ptr();
        let path = value.primary_path().unwrap().clone();
        let document = value.document_pointer().unwrap().clone();
        assert_eq!(path.as_str().as_ptr(), path_address);
        assert_eq!(document.as_str().as_ptr(), document_address);
        assert_eq!(owner.live(), held);

        drop(value);
        let pointers_held = owner.live();
        let expected_path = pointer_backing_bytes("/path");
        let expected_document = pointer_backing_bytes("/document");
        assert_eq!(pointers_held, expected_path + expected_document);
        assert!(pointers_held < held);
        assert_eq!(path.as_str(), "/path");
        assert_eq!(document.as_str(), "/document");
        let path_clone = path.clone();
        drop(path);
        assert_eq!(owner.live(), pointers_held);
        drop(path_clone);
        assert_eq!(owner.live(), expected_document);
        drop(document);
        assert_eq!(owner.live(), 0);
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn both_building_allocations_fail_typed_and_release_the_lease() {
        for fail_data in [false, true] {
            let owner =
                filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 4096);
            let lease = owner.reserve(filament_exact::length_amount(16)).unwrap();
            let mut value = refusal();
            let stop = if fail_data {
                value.with_building_storage_with(lease, triomphe::Arc::try_new, |_| Err(()))
            } else {
                value.with_building_storage_with(lease, |_| Err(()), triomphe::Arc::try_new)
            }
            .expect_err("injected allocation fails in the real construction path");
            let requested = if fail_data {
                triomphe_arc_allocation_bytes::<CheckedPackageRefusalData>().unwrap()
            } else {
                triomphe_arc_allocation_bytes::<filament_exact::StorageLease>().unwrap()
            };
            assert!(matches!(
                stop,
                filament_exact::Stop::Physical(filament_exact::PhysicalStop::Allocation {
                    requested_bytes
                }) if requested_bytes as u64 == requested
            ));
            assert_eq!(
                owner.live(),
                0,
                "failed backing allocation releases its lease"
            );
        }
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn retained_refusal_allocation_failure_is_typed_and_releases_the_lease() {
        let owner =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 4096);
        let lease = owner.reserve(filament_exact::length_amount(16)).unwrap();
        let bounds = crate::exact_fixture::bounds();
        let stop = refusal()
            .retain_storage_with(lease, &bounds, &owner, |_| Err(()))
            .expect_err("injected allocation fails in retained refusal construction");
        let requested = triomphe_arc_allocation_bytes::<CheckedPackageRefusalData>().unwrap();
        assert!(matches!(
            stop,
            filament_exact::Stop::Physical(filament_exact::PhysicalStop::Allocation {
                requested_bytes
            }) if requested_bytes as u64 == requested
        ));
        assert_eq!(
            owner.live(),
            0,
            "failed retained backing releases its lease"
        );
    }
}

/// A shared string member. The wire decode charges its one block before the
/// string is built; any other deserializer passes straight through.
pub(crate) fn deserialize_arc_str<'de, D>(deserializer: D) -> Result<Arc<str>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct Shared;
    impl<'de> serde::de::Visitor<'de> for Shared {
        type Value = Arc<str>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a string")
        }

        fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Arc<str>, E> {
            Ok(Arc::from(value))
        }

        // The document deserializer's own block for a text it already holds.
        fn visit_unit<E: serde::de::Error>(self) -> Result<Arc<str>, E> {
            crate::checked_package::v2::document_de::take_arc_str()
                .ok_or_else(|| E::custom("missing shared text"))
        }

        fn visit_newtype_struct<D2: serde::Deserializer<'de>>(
            self,
            inner: D2,
        ) -> Result<Arc<str>, D2::Error> {
            inner.deserialize_str(self)
        }
    }
    deserializer.deserialize_newtype_struct(
        crate::checked_package::v2::document_de::ARC_STR_TOKEN,
        Shared,
    )
}

/// [`deserialize_arc_str`] for an optional member.
pub(crate) fn deserialize_optional_arc_str<'de, D>(
    deserializer: D,
) -> Result<Option<Arc<str>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    struct Shared(#[serde(deserialize_with = "deserialize_arc_str")] Arc<str>);
    Option::<Shared>::deserialize(deserializer).map(|value| value.map(|Shared(text)| text))
}

/// Caller-supplied structural ceilings for a checked-package read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CheckedPackageReadLimits {
    /// Maximum canonical wire bytes.
    ///
    /// There is no fixed depth limit. Structural node paths and canonical
    /// encoding use heap worklists bounded by this byte ceiling.
    pub bytes: u64,
    /// Maximum semantic graph nodes.
    pub nodes: u64,
    /// Maximum graph dependency edges.
    pub edges: u64,
    /// Maximum semantic occurrences and source-map entries combined.
    pub occurrences: u64,
    /// Maximum diagnostic entries.
    pub diagnostics: u64,
}

impl CheckedPackageReadLimits {
    /// A finite default appropriate for one local request.
    pub const fn bounded() -> Self {
        Self {
            bytes: 1 << 20,
            nodes: 10_000,
            edges: 100_000,
            occurrences: 100_000,
            diagnostics: 10_000,
        }
    }

    /// The live storage bound a plain read holds itself to: one MiB for the
    /// operation catalog and the read's fixed tables, plus 64 times `bytes`
    /// for the retained document, its decoded tables and the scratch of the
    /// largest validation phase.
    pub const fn storage_bound(&self) -> u64 {
        self.bytes.saturating_mul(64).saturating_add(1 << 20)
    }
}

/// A named discrete limit in the closed I04 incomplete outcome.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(rename_all = "snake_case")]
pub enum CheckedPackageLimit {
    /// Wire byte budget.
    Bytes,
    /// Graph node budget.
    Nodes,
    /// Graph edge budget.
    Edges,
    /// Occurrence and source-map budget.
    Occurrences,
    /// Diagnostic budget.
    Diagnostics,
}

/// Stable machine code for a refused I04 read.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(rename_all = "snake_case")]
pub enum CheckedPackageRefusalCode {
    /// An unrecognized contract version was supplied.
    UnknownContractVersion,
    /// The byte stream cannot be interpreted as the selected wire.
    MalformedWire,
    /// A decoded object repeated a member name.
    DuplicateMember,
    /// A decoded object carried a member outside the closed schema.
    UnknownMember,
    /// The parsed value was not RFC-8785-style canonical JSON bytes.
    NoncanonicalWire,
    /// A required capability was absent or non-available.
    UnknownRequiredCapability,
    /// Graph identity, reference, form, or source correspondence was invalid.
    InvalidSemanticGraph,
    /// The source occurrence map was invalid or incomplete.
    InvalidSourceMap,
    /// The selected graph contained a tag unknown to the current contract.
    UnsupportedNodeTag,
    /// A well-formed relationship end asks for a traversal form its bounds cannot express.
    UnsupportedConstruct,
    /// A frame entry named no declared dependency of its frame node.
    MissingDeclaration,
    /// A frame entry named a declared dependency of a meaning its member
    /// does not admit.
    InvalidModelBinding,
    /// An application node's `operation` failed catalog validation.
    InvalidPackage,
    /// An application node's argument, member or leaf is ill-typed against
    /// its catalogued operation.
    IllTyped,
    /// Two nodes carry the same declared `qualified_name`, or a model-owned
    /// member's name resolves to two exposed effective members.
    AmbiguousDeclaration,
    /// The caller supplied no domain package document under a
    /// selected domain package identity (FR-154 admission, FR-322 "Model-owned
    /// members" step 1).
    MissingImport,
    /// `unknown_profile`: a temporal clause's `temporal_profile` law names no
    /// member of FSpec FR-250's Values table (FSpec FR-272). Paired with
    /// [`CheckedPackageRefusalCause::UnsupportedSelection`] or
    /// [`CheckedPackageRefusalCause::WrongSelectionRole`].
    UnknownProfile,
    /// A decision reads a fact unavailable in its owner's observation.
    WrongSnapshot,
    /// A schedulability task set violates its policy premises.
    InvalidTimedModel,
}

/// Stable machine cause paired with a [`CheckedPackageRefusalCode`] under
/// FR-322's closed `DiagnosticCausePairing` (`schema.json`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(rename_all = "kebab-case")]
pub enum CheckedPackageRefusalCause {
    /// Malformed JSON document.
    MalformedJson,
    /// A required member is missing.
    MissingMember,
    /// An unknown member is present.
    UnknownMember,
    /// A member has the wrong JSON kind.
    WrongValueKind,
    /// Selected definitions form a cycle.
    DefinitionCycle,
    /// Selected definitions disagree.
    IncompatibleDefinition,
    /// Selected feature sets disagree.
    FeatureSetMismatch,
    /// A resource charge could not be made.
    InsufficientNextCharge,
    /// `missing-name`: an entry naming no node of the graph, or a node that
    /// is not a declared dependency of the frame node that names it.
    MissingName,
    /// A decision reads a fact of another role, an ineligible kind, or an unlisted fact.
    WrongObservation,
    /// `malformed-declaration`: an entry naming a declared dependency whose
    /// tag and semantic form its member does not admit.
    MalformedDeclaration,
    /// `wrong-export`: a protocol `related.relationship` target is not a
    /// `relation`/`relationship` declaration of the selected model.
    WrongExport,
    /// `invalid-derived-shape`: a correctly keyed derived node has an
    /// inadmissible semantic target.
    InvalidDerivedShape,
    /// `unknown-operation`: an `operation.identity` absent from the catalog.
    UnknownOperation,
    /// `operation-class-mismatch`: the application's `operator` does not
    /// equal the catalogued entry's operator class.
    OperationClassMismatch,
    /// `operation-law-missing`: `operation.laws` (or a required `leaves`
    /// entry) is shorter than the catalogued entry requires.
    OperationLawMissing,
    /// `operation-law-mismatch`: a declared law names a role or definition
    /// the catalogued entry (or its law-role table) does not admit.
    OperationLawMismatch,
    /// `operation-law-unselected`: a declared law's definition is a
    /// catalogued member of its role but is absent from the package lock's
    /// own selections.
    OperationLawUnselected,
    /// `operation-mode-mismatch`: `operation.mode`'s presence or kind
    /// disagrees with the catalogued entry's mode kind.
    OperationModeMismatch,
    /// `operation-mode-type-mismatch`: `operation.mode`'s value disagrees
    /// with the value an operand or leaf's own type pins.
    OperationModeTypeMismatch,
    /// `operation-member-mismatch`: `operation.member`'s presence or kind
    /// disagrees with the catalogued entry's member kind.
    OperationMemberMismatch,
    /// `operator-ineligible`: an argument's arity, type or named member does
    /// not fit the catalogued entry's operands, constraints or member.
    OperatorIneligible,
    /// `expression-form`: a relationship destination has an unbounded or ordered multiplicity.
    ExpressionForm,
    /// `declaration-form`: a protocol control's selected profile cannot admit
    /// the awaited event or a repeat body with a path that makes no step.
    DeclarationForm,
    /// `declaration-nominal-mismatch`: a node's declared `qualified_name`
    /// differs from its declaration's `qualified_name` path.
    DeclarationNominalMismatch,
    /// `ambiguous-name`: another node carries the same declared
    /// `qualified_name`, or a model-owned member's name matches two exposed
    /// effective members of its declaring type.
    AmbiguousName,
    /// `missing-selection`: no document is supplied under a selected domain
    /// package identity, or a model declaration node's owner names no
    /// `model_root`.
    MissingSelection,
    /// `wrong-model-selection`: a supplied domain package document's own
    /// identity differs from its selection's.
    WrongModelSelection,
    /// `conflicting-binding`: two declarations of one domain package share
    /// one IR node identity.
    ConflictingBinding,
    /// `unpreserved-model-meaning`: a domain package multiplicity has
    /// `lower > upper`.
    UnpreservedModelMeaning,
    /// `conflicting-definition`: two `dependency_selections` entries name one
    /// library identity.
    ConflictingDefinition,
    /// `invalid-semantic-graph`: sidecar rows violate structural declaration order.
    InvalidSemanticGraph,
    /// `invalid-value`: a `dependency_selections` entry's identity is not
    /// strictly after its predecessor's in UTF-8 byte order.
    InvalidValue,
    /// `duplicate-member`: a `composite_type`/`union` node whose body names
    /// one member twice (FSpec FR-440 reader join 1); paired with
    /// `invalid_package`. The wire-level repeated object member is the code
    /// [`CheckedPackageRefusalCode::DuplicateMember`], not this cause.
    DuplicateMember,
    /// `type-mismatch`: a `value`/`union_value` node that is no construction
    /// of a member of its union type (FSpec FR-440 reader join 2); paired with
    /// `ill_typed`.
    TypeMismatch,
    /// `unit-mismatch`: an aggregate window or threshold uses a unit or
    /// window form incompatible with the clause's temporal clock or value.
    UnitMismatch,
    /// `non-boolean-root`: a hybrid invariant, guard or initial condition is not Boolean.
    NonBooleanRoot,
    /// `missing-timed-model`: timed clauses have no root.
    MissingTimedModel,
    /// `timed-node-reference`: unresolved or wrong-form timed target.
    TimedNodeReference,
    /// `duplicate-clock-place`: a model repeats a clock place.
    DuplicateClockPlace,
    /// `malformed-clock-place`: a clock path is not canonical.
    MalformedClockPlace,
    /// `invalid-time-quantity`: a clock quantity is not exact nonnegative time.
    InvalidTimeQuantity,
    /// `clock-without-dense-time`: a tick time source owns a clock place.
    ClockWithoutDenseTime,
    /// `unsupported-selection`: a clause's `temporal_profile` law names an
    /// identity that is no member of FSpec FR-250's Values table and that the
    /// package's own lock selects under no other role; paired with
    /// `unknown_profile`.
    UnsupportedSelection,
    /// `wrong-selection-role`: a clause's `temporal_profile` law names an
    /// identity the package's own lock selects under a role other than
    /// `temporal_profile`; paired with `unknown_profile`.
    WrongSelectionRole,
    /// `inexact-integer`: a selected model document holds a number whose text
    /// denotes a whole value past 2^53, however spelled; paired with
    /// `noncanonical_wire` (FSpec FR-272).
    InexactInteger,
    /// `inexact-number`: a selected model document holds a number whose exact
    /// value its RFC 8785 encoding loses; paired with `noncanonical_wire`
    /// (FSpec FR-272).
    InexactNumber,
    /// A schedulability task set violates its declared premises.
    InvalidTaskSet,
    /// `invalid-package`: a protocol clause's resolved `owner_model` edge
    /// differs from the owner-model operand retained in its structural path.
    StaleNodeKey,
    /// `clock-read-outside-constraint`: a clock is read in a value position
    /// rather than as the clock operand of an atomic clock constraint;
    /// paired with `invalid_timed_model` (FSpec FR-272).
    ClockReadOutsideConstraint,
}

/// An RFC 6901 JSON pointer into the checked-package document the reader
/// was given.
///
/// The reader builds every pointer from its own traversal position, with
/// concrete array indices and `~0`/`~1` escaping, and every pointer it
/// returns resolves in that document: a refusal about a member the document
/// lacks points at the object that lacks it. The empty pointer names the whole
/// document.
#[derive(Clone)]
pub struct JsonPointer(PointerText);

#[derive(Clone, Debug)]
enum PointerText {
    Plain(Box<str>),
    Admitted(filament_exact::StorageBox<PointerAllocation>),
}

#[derive(Debug)]
struct PointerAllocation {
    text: Box<str>,
    _storage: filament_exact::StorageLease,
}

impl Default for JsonPointer {
    fn default() -> Self {
        Self(PointerText::Plain(Box::default()))
    }
}

impl std::fmt::Debug for JsonPointer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("JsonPointer")
            .field(&self.as_str())
            .finish()
    }
}

impl Eq for JsonPointer {}

impl PartialEq for JsonPointer {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Ord for JsonPointer {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl PartialOrd for JsonPointer {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl std::hash::Hash for JsonPointer {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(self.as_str(), state);
    }
}

impl FixedShape for JsonPointer {
    const DEPTH: usize = 0;
}

impl Serialize for JsonPointer {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for JsonPointer {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Box::<str>::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| serde::de::Error::custom("invalid JSON pointer"))
    }
}

impl JsonPointer {
    /// The pointer to the whole document.
    pub fn root() -> Self {
        Self::default()
    }

    /// Parses an RFC 6901 pointer: empty, or `/`-prefixed reference tokens in
    /// which every `~` begins `~0` or `~1`.
    // Parses the RFC 6901 pointer text of a refusal.
    pub fn parse(pointer: &str) -> Option<Self> {
        if !pointer.is_empty() && !pointer.starts_with('/') {
            return None;
        }
        let mut bytes = pointer.bytes();
        while let Some(byte) = bytes.next() {
            if byte == b'~' && !matches!(bytes.next(), Some(b'0' | b'1')) {
                return None;
            }
        }
        Some(Self(PointerText::Plain(pointer.into())))
    }

    /// Wraps text the reader assembled with [`push_key`]/[`push_index`].
    pub(super) fn from_escaped(text: String) -> Self {
        Self(PointerText::Plain(text.into()))
    }

    /// A bounded reader pointer whose backing allocation follows every clone.
    pub(super) fn from_admitted_escaped(
        text: String,
        storage: filament_exact::StorageLease,
        bounds: &filament_exact::Bounds,
        owner: &filament_exact::StorageBudget,
    ) -> Result<Self, filament_exact::Stop> {
        let value = PointerAllocation {
            text: text.into_boxed_str(),
            _storage: storage,
        };
        filament_exact::StorageBox::admitted(value, bounds, owner)
            .map(|value| Self(PointerText::Admitted(value)))
    }

    /// Transfer the already-admitted flat pointer into shared storage.
    pub(super) fn retain_storage(
        &mut self,
        storage: filament_exact::StorageLease,
        bounds: &filament_exact::Bounds,
        owner: &filament_exact::StorageBudget,
    ) -> Result<(), filament_exact::Stop> {
        match std::mem::take(self).0 {
            PointerText::Plain(text) => {
                let value = PointerAllocation {
                    text,
                    _storage: storage,
                };
                self.0 = PointerText::Admitted(filament_exact::StorageBox::admitted(
                    value, bounds, owner,
                )?);
            }
            PointerText::Admitted(value) => self.0 = PointerText::Admitted(value),
        }
        Ok(())
    }

    /// Move this plain pointer's already-reserved text bytes into a shared
    /// allocation. The shared wrapper reserves its own header on admission.
    fn retain_building_storage(
        &mut self,
        building: &mut filament_exact::StorageLease,
        bounds: &filament_exact::Bounds,
        owner: &filament_exact::StorageBudget,
    ) -> Result<u64, filament_exact::Stop> {
        match std::mem::take(self).0 {
            PointerText::Plain(text) => {
                let text_bytes = text.len() as u64;
                let text_storage = building.split(text_bytes).ok_or_else(|| {
                    filament_exact::Stop::Physical(filament_exact::PhysicalStop::Capacity {
                        requested: filament_exact::Needed::Unrepresentable,
                    })
                })?;
                let value = PointerAllocation {
                    text,
                    _storage: text_storage,
                };
                self.0 = PointerText::Admitted(filament_exact::StorageBox::admitted(
                    value, bounds, owner,
                )?);
                Ok(text_bytes)
            }
            PointerText::Admitted(value) => {
                self.0 = PointerText::Admitted(value);
                Ok(0)
            }
        }
    }

    pub(super) fn unowned_bytes(&self) -> u64 {
        match &self.0 {
            PointerText::Plain(text) => text.len() as u64,
            PointerText::Admitted(_) => 0,
        }
    }

    /// The pointer text.
    pub fn as_str(&self) -> &str {
        match &self.0 {
            PointerText::Plain(text) => text,
            PointerText::Admitted(value) => &value.text,
        }
    }

    /// This pointer extended by one object member name, escaped per RFC 6901.
    pub fn key(self, key: &str) -> Self {
        let mut text = String::from(self.as_str());
        push_key(&mut text, key);
        Self::from_escaped(text)
    }

    /// This pointer extended by one array index.
    pub fn index(self, index: usize) -> Self {
        let mut text = String::from(self.as_str());
        push_index(&mut text, index);
        Self::from_escaped(text)
    }
}

pub(super) fn push_key(text: &mut String, key: &str) {
    text.push('/');
    for character in key.chars() {
        match character {
            '~' => text.push_str("~0"),
            '/' => text.push_str("~1"),
            other => text.push(other),
        }
    }
}

pub(super) fn push_index(text: &mut String, index: usize) {
    use std::fmt::Write as _;
    // Writing to a `String` cannot fail.
    let _ = write!(text, "/{index}");
}

impl std::fmt::Display for JsonPointer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl AsRef<str> for JsonPointer {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

/// Clause information carried by an extension reader refusal.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CheckedExtensionRefusalDetail {
    /// The clause or first absent member.
    pub member: Box<str>,
    /// The required type, when a clause type differs.
    pub expected_type: Option<Box<str>>,
    /// The encountered type, when a clause type differs.
    pub actual_type: Option<Box<str>>,
    /// The referenced subnode's exact semantic type identity at a mismatch.
    pub actual_semantic_type: Option<CheckedNodeId>,
}

/// The node ids a named type argument's `alias` resolution refused on
/// (FR-322 "Named type arguments" rule 4).
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CheckedTypeArgumentRefusalDetail {
    /// The node of the type the alias resolves to, absent when the reader
    /// cannot map the resolution to a node.
    pub expected: Option<CheckedNodeId>,
    /// The `declaration` the `type_argument` member names, absent when the
    /// member names none.
    pub actual: Option<CheckedNodeId>,
}

/// Protocol control information retained at a typed reader refusal.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub enum CheckedProtocolRefusalDetail {
    /// A role's supplied selected member does not name an eligible Port.
    ModelMember {
        /// The supplied selected package identity.
        package: Box<str>,
        /// The supplied original declaration identity.
        node: Box<str>,
    },
    /// A protocol expression reads a binder outside its stage's readable set.
    BinderScope {
        /// The binder's declared name.
        name: Box<str>,
        /// The slot stage.
        stage: Box<str>,
        /// The clause or compensation template owning the slot.
        owner: CheckedNodeId,
        /// Whether the read is forward, foreign or unavailable at this stage.
        read: Box<str>,
    },
    /// A binders-only slot reaches model state, or a decision reads a bare record binder.
    ModelStateRead {
        /// The slot that bars model state.
        slot: Box<str>,
    },
    /// A choice or repeat decision reads a fact outside its visible observation.
    DecisionFact {
        /// The field-read expression node.
        node: CheckedNodeId,
        /// The role making the decision.
        owner: CheckedNodeId,
        /// The record binder and field read by the expression.
        read: CheckedProtocolDecisionRead,
        /// `other-role`, `ineligible-kind`, or `unlisted`.
        reason: Box<str>,
    },
    /// Controls participating in a derived causal cycle, in control-tree order.
    CausalCycle {
        /// The controls on the cycle.
        controls: Vec<CheckedNodeId>,
    },
    /// A repeat body has a path that does not take a step.
    RepeatProgress {
        /// The offending repeat control.
        control: CheckedNodeId,
        /// The lock-selected protocol profile.
        profile: CheckedArtifactRef,
    },
    /// A payload binder differs from the channel's carried type.
    PayloadType {
        /// The channel's carried type.
        expected: CheckedNodeId,
        /// The binder's declared type.
        actual: CheckedNodeId,
    },
    /// A protocol relationship end term does not conform to its selected end.
    RelatedEndType {
        /// The relationship whose end was checked.
        relationship: CheckedNodeId,
        /// The offending end, `from` or `to`.
        end: Box<str>,
        /// The selected relationship end's object type declaration.
        expected: CheckedNodeId,
        /// The end term's semantic type, when it has one.
        actual: Option<CheckedNodeId>,
    },
    /// A present `protocol_correlation_occurrences` leaves a canonical
    /// `related` position of a control occurrence uncovered (FSpec FR-831).
    CorrelationCoverage {
        /// The control whose `related` position no row names.
        control: CheckedNodeId,
        /// Its `declaration` occurrence.
        occurrence: CheckedOccurrence,
        /// The first uncovered zero-based canonical position.
        canonical_index: u64,
    },
    /// A present authored carrier leaves a structural requirement uncovered.
    RequirementCoverage {
        /// Protocol declaration node owning the requirement.
        protocol: CheckedNodeId,
        /// The owning protocol's exact declaration occurrence.
        occurrence: CheckedOccurrence,
        /// The first uncovered structural temporal target.
        required_temporal: CheckedNodeId,
    },
    /// An awaited control cannot produce the event shape the profile requires.
    AwaitedEvent {
        /// The offending control operator.
        form: Box<str>,
        /// The lock-selected protocol profile.
        profile: CheckedArtifactRef,
    },
    /// A commit is unconditionally taken before its paired forward effect.
    CommitPosition {
        /// The lock-selected protocol profile.
        profile: CheckedArtifactRef,
        /// The offending template member.
        member: Box<str>,
        /// The commit control.
        commit: CheckedNodeId,
        /// The forward effect control.
        effect: CheckedNodeId,
        /// The stable reason for rejecting this placement.
        reason: Box<str>,
    },
    /// An action behind an observe-only boundary (FSpec FR-465, FR-466, FR-822).
    ObserveOnlyBoundary {
        /// The offending form: `attempt`, `effect`, `send`, `commit`, `event-for`
        /// or `compensate`.
        action: Box<str>,
        /// The innermost observe-only control above the action, else the
        /// observe-only role that performs it.
        boundary: CheckedNodeId,
    },
    /// A control interval has its bounds in reverse order.
    Interval {
        /// The argument holding the interval.
        member: Box<str>,
        /// The required order of the bounds.
        expected: Box<str>,
        /// The interval bounds as written.
        actual: Box<str>,
    },
}

/// The record binder and field named by a decision-fact read.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CheckedProtocolDecisionRead {
    /// The record binder node.
    pub binder: CheckedNodeId,
    /// The field selected from that binder.
    pub field: Box<str>,
}

/// One exact location of a typed refusal.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CheckedPackageRefusalLocation {
    /// RFC 6901 pointer of the value; absent only for a byte-stream defect.
    pub path: Option<JsonPointer>,
    /// Exact admitted source region of this value, when one exists.
    pub source_region: Option<CheckedSourceRegion>,
}

/// The immutable data of a typed refusal, borrowed from its owning result.
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct CheckedPackageRefusalData {
    /// The condition callers can distinguish without parsing prose.
    pub code: CheckedPackageRefusalCode,
    /// Nonempty locations in declaration order; the first is primary.
    pub loci: Vec<CheckedPackageRefusalLocation>,
    /// The cause tag paired with `code` under FR-322's `DiagnosticCausePairing`,
    /// present exactly when this reader determined one.
    pub cause: Option<CheckedPackageRefusalCause>,
    /// The node key of the offending entry or node, present whenever this
    /// reader located the refusal at a specific graph node.
    pub locus: Option<CheckedNodeId>,
    /// The `contract_version` string the reader read, present exactly when
    /// `code` is [`CheckedPackageRefusalCode::UnknownContractVersion`].
    pub contract_version: Option<Box<str>>,
    /// The RFC 6901 pointer supplied by a requirement in addition to `path`:
    /// into a selected model document for its noncanonical number or an
    /// unsupported variant payload, or into the checked package for an
    /// unheld extension definition (FR-469).
    pub document_pointer: Option<JsonPointer>,
    /// Extension clause information at a missing-member or type-mismatch refusal.
    pub extension_detail: Option<Box<CheckedExtensionRefusalDetail>>,
    /// Protocol event, type or interval context for a control refusal.
    pub protocol_detail: Option<Box<CheckedProtocolRefusalDetail>>,
    /// The resolved and named type nodes at a named type argument's
    /// `type-mismatch` refusal.
    pub type_argument_detail: Option<Box<CheckedTypeArgumentRefusalDetail>>,
    /// Checker name of the selected function with missing body locations.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_function_name: Option<Box<str>>,
    /// Exact claim occurrence of an incomplete clause population contract.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clause_occurrence: Option<CheckedOccurrence>,
}

/// A typed refusal whose admitted diagnostic remains live through its last copy.
pub struct CheckedPackageRefusal(RefusalBacking);

enum RefusalBacking {
    Building(Option<CheckedPackageRefusalData>),
    BuildingLeased {
        data: triomphe::Arc<CheckedPackageRefusalData>,
        reservation: triomphe::Arc<filament_exact::StorageLease>,
        credited_payload_bytes: u64,
    },
    Admitted(filament_exact::StorageBox<RefusalAllocation>),
}

struct RefusalAllocation {
    data: triomphe::Arc<CheckedPackageRefusalData>,
    _storage: filament_exact::StorageLease,
    _building_reservation: Option<triomphe::Arc<filament_exact::StorageLease>>,
}

impl std::ops::Deref for CheckedPackageRefusal {
    type Target = CheckedPackageRefusalData;

    fn deref(&self) -> &Self::Target {
        match &self.0 {
            RefusalBacking::Building(data) => {
                data.as_ref().expect("building refusal data is present")
            }
            RefusalBacking::BuildingLeased { data, .. } => data,
            RefusalBacking::Admitted(value) => &value.data,
        }
    }
}

impl Clone for CheckedPackageRefusal {
    fn clone(&self) -> Self {
        match &self.0 {
            RefusalBacking::Admitted(value) => Self(RefusalBacking::Admitted(value.clone())),
            RefusalBacking::Building(data) => Self(RefusalBacking::Building(Some(
                data.as_ref()
                    .expect("building refusal data is present")
                    .cloned_with_loci(data.as_ref().expect("building data").loci.clone()),
            ))),
            RefusalBacking::BuildingLeased {
                data,
                reservation,
                credited_payload_bytes,
            } => Self(RefusalBacking::BuildingLeased {
                data: triomphe::Arc::clone(data),
                reservation: reservation.clone(),
                credited_payload_bytes: *credited_payload_bytes,
            }),
        }
    }
}

impl CheckedPackageRefusalData {
    /// A copy of every field but the locations, which are the ones given.
    fn cloned_with_loci(&self, loci: Vec<CheckedPackageRefusalLocation>) -> Self {
        Self {
            code: self.code,
            loci,
            cause: self.cause,
            locus: self.locus.clone(),
            contract_version: self.contract_version.clone(),
            document_pointer: self.document_pointer.clone(),
            extension_detail: self.extension_detail.clone(),
            protocol_detail: self.protocol_detail.clone(),
            type_argument_detail: self.type_argument_detail.clone(),
            selected_function_name: self.selected_function_name.clone(),
            clause_occurrence: self.clause_occurrence.clone(),
        }
    }
}

impl PartialEq for CheckedPackageRefusal {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for CheckedPackageRefusal {}

impl std::fmt::Debug for CheckedPackageRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&**self, formatter)
    }
}

impl Serialize for CheckedPackageRefusal {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (**self).serialize(serializer)
    }
}

impl std::fmt::Display for CheckedPackageRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, formatter)
    }
}

/// Named fields for constructing a refusal inside this crate.
pub(crate) struct RefusalFields {
    pub(crate) code: CheckedPackageRefusalCode,
    pub(crate) path: Option<JsonPointer>,
    pub(crate) cause: Option<CheckedPackageRefusalCause>,
    pub(crate) locus: Option<CheckedNodeId>,
    pub(crate) contract_version: Option<Box<str>>,
    pub(crate) document_pointer: Option<JsonPointer>,
}

impl CheckedPackageRefusal {
    pub(crate) fn new(fields: RefusalFields) -> Self {
        let mut loci = Vec::with_capacity(1);
        Self::new_in(fields, &mut loci)
    }

    pub(crate) fn try_new(fields: RefusalFields) -> Result<Self, filament_exact::Stop> {
        let mut loci = Vec::new();
        loci.try_reserve_exact(1).map_err(|_| {
            filament_exact::Stop::Physical(filament_exact::PhysicalStop::Allocation {
                requested_bytes: std::mem::size_of::<CheckedPackageRefusalLocation>(),
            })
        })?;
        Ok(Self::new_in(fields, &mut loci))
    }

    fn new_in(fields: RefusalFields, loci: &mut Vec<CheckedPackageRefusalLocation>) -> Self {
        loci.push(CheckedPackageRefusalLocation {
            path: fields.path,
            source_region: None,
        });
        Self(RefusalBacking::Building(Some(CheckedPackageRefusalData {
            code: fields.code,
            loci: std::mem::take(loci),
            cause: fields.cause,
            locus: fields.locus,
            contract_version: fields.contract_version,
            document_pointer: fields.document_pointer,
            extension_detail: None,
            protocol_detail: None,
            type_argument_detail: None,
            selected_function_name: None,
            clause_occurrence: None,
        })))
    }

    /// Admit caller-built refusal data under the caller's bounds and storage
    /// owner. The retained bytes of `data`, the keys and texts it shares and
    /// the shared allocation are leased from `storage` and follow the last
    /// clone. The caller supplies nonempty `data.loci`; the first is primary.
    ///
    /// # Errors
    /// Returns the cancellation, storage-limit or allocation stop that denied
    /// the admission. A denied admission retains nothing: `storage` holds the
    /// bytes it held before the call.
    #[implements("FR-038-AC-686")]
    pub fn from_data(
        data: CheckedPackageRefusalData,
        bounds: &filament_exact::Bounds,
        storage: &filament_exact::StorageBudget,
    ) -> Result<Self, filament_exact::Stop> {
        bounds.poll()?;
        let building = Self(RefusalBacking::Building(Some(data)));
        let shared = building.shared_bytes(bounds, storage)?;
        let lease = storage.reserve(building.owned_bytes().saturating_add(shared))?;
        building.retain_storage(lease, bounds, storage)
    }

    /// Rebuild this refusal with `loci` in place of its locations, leaving
    /// every other field as it was.
    ///
    /// The admitted data may be shared by clones, so it cannot move out. The
    /// new refusal's bytes, computed from the old fields and the new
    /// locations, are leased like those of [`Self::from_data`] before the
    /// other fields are copied into it. The old lease is released when its last
    /// clone drops. The lease counts the old key paths at their capacity, which
    /// the copy may shrink, so it can exceed the copy's exact size.
    ///
    /// # Errors
    /// Returns the stop that denied the admission, as [`Self::from_data`] does;
    /// nothing is retained and `self` drops.
    #[implements("FR-038-AC-686")]
    pub fn with_loci(
        self,
        loci: Vec<CheckedPackageRefusalLocation>,
        bounds: &filament_exact::Bounds,
        storage: &filament_exact::StorageBudget,
    ) -> Result<Self, filament_exact::Stop> {
        bounds.poll()?;
        let shared = self.shared_bytes(bounds, storage)?;
        let bytes = Self::owned_bytes_without_loci(&*self)
            .saturating_add(Self::loci_bytes(&loci))
            .saturating_add(shared);
        let lease = storage.reserve(bytes)?;
        Self(RefusalBacking::Building(Some(self.cloned_with_loci(loci))))
            .retain_storage(lease, bounds, storage)
    }

    /// Stable typed refusal code.
    pub fn code(&self) -> CheckedPackageRefusalCode {
        self.code
    }

    /// Ordered locations, borrowed from this diagnostic.
    pub fn locations(&self) -> &[CheckedPackageRefusalLocation] {
        &self.loci
    }

    /// The paired typed cause, when determined.
    pub fn cause(&self) -> Option<CheckedPackageRefusalCause> {
        self.cause
    }

    /// The offending node key, when the reader located one.
    pub fn locus(&self) -> Option<&CheckedNodeId> {
        self.locus.as_ref()
    }

    /// The unknown contract version, when present.
    pub fn contract_version(&self) -> Option<&str> {
        self.contract_version.as_deref()
    }

    /// The additional document pointer, when required.
    pub fn document_pointer(&self) -> Option<&JsonPointer> {
        self.document_pointer.as_ref()
    }

    /// The extension clause's typed detail.
    pub fn extension_detail(&self) -> Option<&CheckedExtensionRefusalDetail> {
        self.extension_detail.as_deref()
    }

    /// The protocol control's typed detail.
    pub fn protocol_detail(&self) -> Option<&CheckedProtocolRefusalDetail> {
        self.protocol_detail.as_deref()
    }

    /// The two named type argument nodes at a mismatch.
    pub fn type_argument_detail(&self) -> Option<&CheckedTypeArgumentRefusalDetail> {
        self.type_argument_detail.as_deref()
    }

    /// The selected function's checker name, when its body locations are missing.
    pub fn selected_function_name(&self) -> Option<&str> {
        self.selected_function_name.as_deref()
    }

    /// The exact missing clause population claim occurrence.
    pub fn clause_occurrence(&self) -> Option<&CheckedOccurrence> {
        self.clause_occurrence.as_ref()
    }

    pub(crate) fn building_mut(&mut self) -> &mut CheckedPackageRefusalData {
        match &mut self.0 {
            RefusalBacking::Building(data) => {
                data.as_mut().expect("building refusal data is present")
            }
            RefusalBacking::BuildingLeased { data, .. } => triomphe::Arc::get_mut(data)
                .expect("leased refusal data is immutable after it is shared"),
            RefusalBacking::Admitted(_) => unreachable!("a completed refusal is immutable"),
        }
    }

    /// The backing buffers that move into the completed refusal. Pointers
    /// with their own live owners are excluded from this group.
    pub(crate) fn owned_bytes(&self) -> u64 {
        Self::owned_bytes_without_loci(&**self).saturating_add(Self::loci_bytes(&self.loci))
    }

    pub(crate) fn pending_storage_bytes(&self) -> u64 {
        match &self.0 {
            RefusalBacking::BuildingLeased { reservation, .. } => reservation.bytes(),
            RefusalBacking::Building(_) | RefusalBacking::Admitted(_) => 0,
        }
    }

    /// Move each plain pointer's text bytes out of an already-leased refusal
    /// into independently cloneable backing. A pointer can outlive the refusal
    /// that exposed it, so leaving it as `Plain` would let a cloned pointer
    /// outlive the lease for its text. Splitting the existing reservation
    /// avoids charging the text bytes twice.
    pub(crate) fn retain_building_pointer_storage(
        &mut self,
        bounds: &filament_exact::Bounds,
        owner: &filament_exact::StorageBudget,
    ) -> Result<(), filament_exact::Stop> {
        let RefusalBacking::BuildingLeased {
            data,
            reservation,
            credited_payload_bytes,
        } = &mut self.0
        else {
            return Ok(());
        };
        let data =
            triomphe::Arc::get_mut(data).expect("leased refusal data is unique while building");
        let reservation = triomphe::Arc::get_mut(reservation)
            .expect("building refusal reservation is unique before publication");
        let mut transferred = 0_u64;
        data.loci
            .iter_mut()
            .filter_map(|location| location.path.as_mut())
            .chain(data.document_pointer.as_mut())
            .try_for_each(|pointer| {
                transferred = transferred.saturating_add(pointer.retain_building_storage(
                    reservation,
                    bounds,
                    owner,
                )?);
                Ok::<(), filament_exact::Stop>(())
            })?;
        *credited_payload_bytes = credited_payload_bytes.saturating_sub(transferred);
        Ok(())
    }

    /// Payload bytes already covered by the read allocation transferred into
    /// the building reservation. The reservation also owns Arc bookkeeping,
    /// which is not part of the refusal payload and must not be subtracted
    /// from a later payload-plus-shared estimate.
    pub(crate) fn credited_payload_bytes(&self) -> u64 {
        match &self.0 {
            RefusalBacking::BuildingLeased {
                credited_payload_bytes,
                ..
            } => *credited_payload_bytes,
            RefusalBacking::Building(_) | RefusalBacking::Admitted(_) => 0,
        }
    }

    pub(crate) fn building_storage_bytes() -> Result<u64, filament_exact::Stop> {
        triomphe_arc_allocation_bytes::<filament_exact::StorageLease>()
    }

    pub(crate) fn with_building_storage(
        &mut self,
        storage: filament_exact::StorageLease,
    ) -> Result<(), filament_exact::Stop> {
        self.with_building_storage_with(storage, triomphe::Arc::try_new, triomphe::Arc::try_new)
    }

    fn with_building_storage_with<LeaseError, DataError>(
        &mut self,
        storage: filament_exact::StorageLease,
        allocate_reservation: impl FnOnce(
            filament_exact::StorageLease,
        ) -> Result<
            triomphe::Arc<filament_exact::StorageLease>,
            LeaseError,
        >,
        allocate_data: impl FnOnce(
            CheckedPackageRefusalData,
        )
            -> Result<triomphe::Arc<CheckedPackageRefusalData>, DataError>,
    ) -> Result<(), filament_exact::Stop> {
        let RefusalBacking::Building(data) = &mut self.0 else {
            if matches!(self.0, RefusalBacking::BuildingLeased { .. }) {
                return Err(filament_exact::Stop::Physical(
                    filament_exact::PhysicalStop::Allocation {
                        requested_bytes: std::mem::size_of::<filament_exact::StorageLease>(),
                    },
                ));
            }
            return Ok(());
        };
        let building_data = data.as_ref().expect("building refusal data is present");
        let credited_payload_bytes = Self::owned_bytes_without_loci(building_data)
            .saturating_add(Self::loci_bytes(&building_data.loci));
        let extra = triomphe_arc_allocation_bytes::<CheckedPackageRefusalData>()?;
        let mut storage = storage;
        let requested = storage.bytes().checked_add(extra).ok_or_else(|| {
            filament_exact::Stop::Physical(filament_exact::PhysicalStop::Capacity {
                requested: filament_exact::Needed::Unrepresentable,
            })
        })?;
        storage.resize(requested)?;
        let reservation_bytes = Self::building_storage_bytes()?;
        let reservation = try_refusal_arc_with(storage, reservation_bytes, allocate_reservation)?;
        let data = data.take().expect("building refusal data is present");
        let data = try_refusal_arc_with(data, extra, allocate_data)?;
        self.0 = RefusalBacking::BuildingLeased {
            data,
            reservation,
            credited_payload_bytes,
        };
        Ok(())
    }

    /// The backing buffers of the locations, the vector and what each holds.
    fn loci_bytes(loci: &Vec<CheckedPackageRefusalLocation>) -> u64 {
        loci.iter().fold(
            (loci.capacity() as u64)
                .saturating_mul(std::mem::size_of::<CheckedPackageRefusalLocation>() as u64),
            |bytes, location| {
                let path = location.path.as_ref().map_or(0, JsonPointer::unowned_bytes);
                let region = location.source_region.as_ref().map_or(0, |region| {
                    (region.source.authority.len() as u64)
                        .saturating_add(region.source.identity.len() as u64)
                });
                bytes.saturating_add(path).saturating_add(region)
            },
        )
    }

    fn owned_bytes_without_loci(data: &CheckedPackageRefusalData) -> u64 {
        fn text(value: Option<&str>) -> u64 {
            value.map_or(0, |value| value.len() as u64)
        }
        fn node(value: Option<&CheckedNodeId>) -> u64 {
            value.map_or(0, |value| {
                (value.path.capacity() as u64)
                    .saturating_mul(std::mem::size_of::<CheckedNodePathSegment>() as u64)
            })
        }
        fn profile(value: &CheckedArtifactRef) -> u64 {
            text(Some(&value.authority)).saturating_add(text(Some(&value.identity)))
        }
        fn sum(parts: &[u64]) -> u64 {
            parts.iter().copied().fold(0, u64::saturating_add)
        }
        let extension = data.extension_detail.as_ref().map_or(0, |detail| {
            sum(&[
                std::mem::size_of::<CheckedExtensionRefusalDetail>() as u64,
                text(Some(&detail.member)),
                text(detail.expected_type.as_deref()),
                text(detail.actual_type.as_deref()),
                node(detail.actual_semantic_type.as_ref()),
            ])
        });
        let type_argument = data.type_argument_detail.as_ref().map_or(0, |detail| {
            sum(&[
                std::mem::size_of::<CheckedTypeArgumentRefusalDetail>() as u64,
                node(detail.expected.as_ref()),
                node(detail.actual.as_ref()),
            ])
        });
        let protocol = data.protocol_detail.as_ref().map_or(0, |detail| {
            use CheckedProtocolRefusalDetail::*;
            let payload = match detail.as_ref() {
                ModelMember {
                    package,
                    node: original,
                } => sum(&[text(Some(package)), text(Some(original))]),
                BinderScope {
                    name,
                    stage,
                    owner,
                    read,
                } => sum(&[
                    text(Some(name)),
                    text(Some(stage)),
                    node(Some(owner)),
                    text(Some(read)),
                ]),
                ModelStateRead { slot } => text(Some(slot)),
                DecisionFact {
                    node: expression,
                    owner,
                    read,
                    reason,
                } => sum(&[
                    node(Some(expression)),
                    node(Some(owner)),
                    node(Some(&read.binder)),
                    text(Some(&read.field)),
                    text(Some(reason)),
                ]),
                CausalCycle { controls } => controls.iter().fold(
                    (controls.capacity() as u64)
                        .saturating_mul(std::mem::size_of::<CheckedNodeId>() as u64),
                    |bytes, control| bytes.saturating_add(node(Some(control))),
                ),
                RepeatProgress {
                    control,
                    profile: selected,
                } => sum(&[node(Some(control)), profile(selected)]),
                PayloadType { expected, actual } => {
                    sum(&[node(Some(expected)), node(Some(actual))])
                }
                RelatedEndType {
                    relationship,
                    end,
                    expected,
                    actual,
                } => sum(&[
                    node(Some(relationship)),
                    text(Some(end)),
                    node(Some(expected)),
                    node(actual.as_ref()),
                ]),
                CorrelationCoverage { control, .. } => node(Some(control)),
                RequirementCoverage {
                    protocol,
                    required_temporal,
                    ..
                } => sum(&[node(Some(protocol)), node(Some(required_temporal))]),
                AwaitedEvent {
                    form,
                    profile: selected,
                } => sum(&[text(Some(form)), profile(selected)]),
                CommitPosition {
                    profile: selected,
                    member,
                    commit,
                    effect,
                    reason,
                } => sum(&[
                    profile(selected),
                    text(Some(member)),
                    node(Some(commit)),
                    node(Some(effect)),
                    text(Some(reason)),
                ]),
                ObserveOnlyBoundary { action, boundary } => {
                    sum(&[text(Some(action)), node(Some(boundary))])
                }
                Interval {
                    member,
                    expected,
                    actual,
                } => sum(&[text(Some(member)), text(Some(expected)), text(Some(actual))]),
            };
            payload.saturating_add(std::mem::size_of::<CheckedProtocolRefusalDetail>() as u64)
        });
        sum(&[
            node(data.locus.as_ref()),
            text(data.contract_version.as_deref()),
            data.document_pointer
                .as_ref()
                .map_or(0, JsonPointer::unowned_bytes),
            extension,
            type_argument,
            protocol,
            text(data.selected_function_name.as_deref()),
        ])
    }

    /// Account for the shared keys and texts a retained diagnostic can keep
    /// alive after the reader's graph and name table have dropped. Walk the
    /// key DAG iteratively and count each shared allocation once.
    pub(crate) fn shared_bytes(
        &self,
        bounds: &filament_exact::Bounds,
        owner: &filament_exact::StorageBudget,
    ) -> Result<u64, filament_exact::Stop> {
        use super::v2::LeasedVec;
        fn add_text<'a>(
            text: &'a Arc<str>,
            texts: &mut LeasedVec<&'a Arc<str>>,
            bytes: &mut u64,
            bounds: &filament_exact::Bounds,
        ) -> Result<(), filament_exact::Stop> {
            bounds.poll()?;
            for held in &*texts {
                bounds.poll()?;
                if Arc::ptr_eq(held, text) {
                    return Ok(());
                }
            }
            *bytes = bytes.saturating_add(arc_str_bytes(text.len()) as u64);
            texts.push(text)
        }
        let mut roots = LeasedVec::with_capacity(owner, 0)?;
        if let Some(node) = &self.locus {
            roots.push(node)?;
        }
        if let Some(detail) = &self.extension_detail {
            if let Some(node) = &detail.actual_semantic_type {
                roots.push(node)?;
            }
        }
        if let Some(detail) = &self.type_argument_detail {
            if let Some(node) = &detail.expected {
                roots.push(node)?;
            }
            if let Some(node) = &detail.actual {
                roots.push(node)?;
            }
        }
        if let Some(detail) = &self.protocol_detail {
            use CheckedProtocolRefusalDetail::*;
            match detail.as_ref() {
                BinderScope { owner, .. } => roots.push(owner)?,
                DecisionFact {
                    node, owner, read, ..
                } => {
                    roots.push(node)?;
                    roots.push(owner)?;
                    roots.push(&read.binder)?;
                }
                CausalCycle { controls } => {
                    for control in controls {
                        roots.push(control)?;
                    }
                }
                RepeatProgress { control, .. } | CorrelationCoverage { control, .. } => {
                    roots.push(control)?
                }
                PayloadType { expected, actual } => {
                    roots.push(expected)?;
                    roots.push(actual)?;
                }
                RelatedEndType {
                    relationship,
                    expected,
                    actual,
                    ..
                } => {
                    roots.push(relationship)?;
                    roots.push(expected)?;
                    if let Some(actual) = actual {
                        roots.push(actual)?;
                    }
                }
                RequirementCoverage {
                    protocol,
                    required_temporal,
                    ..
                } => {
                    roots.push(protocol)?;
                    roots.push(required_temporal)?;
                }
                CommitPosition { commit, effect, .. } => {
                    roots.push(commit)?;
                    roots.push(effect)?;
                }
                ObserveOnlyBoundary { boundary, .. } => roots.push(boundary)?,
                ModelMember { .. }
                | ModelStateRead { .. }
                | AwaitedEvent { .. }
                | Interval { .. } => {}
            }
        }
        let mut texts = LeasedVec::<&Arc<str>>::with_capacity(owner, 0)?;
        let mut nested = LeasedVec::<&Arc<CheckedNodeId>>::with_capacity(owner, 0)?;
        let mut bytes = 0_u64;
        let mut next = 0;
        let mut current = roots.iter().copied();
        loop {
            let key = match current.next() {
                Some(key) => key,
                None => {
                    let Some(shared) = nested.get(next).copied() else {
                        break;
                    };
                    next += 1;
                    let header = (2 * std::mem::size_of::<usize>()
                        + std::mem::size_of::<CheckedNodeId>())
                        as u64;
                    let path =
                        (shared.path.capacity() as u64)
                            .saturating_mul(std::mem::size_of::<CheckedNodePathSegment>() as u64);
                    bytes = bytes.saturating_add(header).saturating_add(path);
                    shared.as_ref()
                }
            };
            add_text(&key.package, &mut texts, &mut bytes, bounds)?;
            for segment in &key.path {
                bounds.poll()?;
                match segment {
                    CheckedNodePathSegment::Name(text) => {
                        add_text(text, &mut texts, &mut bytes, bounds)?
                    }
                    CheckedNodePathSegment::Dependency { package, .. } => {
                        add_text(package, &mut texts, &mut bytes, bounds)?
                    }
                    CheckedNodePathSegment::Node(child) => {
                        let mut seen = false;
                        for held in &nested {
                            bounds.poll()?;
                            if Arc::ptr_eq(held, child) {
                                seen = true;
                                break;
                            }
                        }
                        if !seen {
                            nested.push(child)?;
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(bytes)
    }

    pub(crate) fn retain_storage(
        self,
        storage: filament_exact::StorageLease,
        bounds: &filament_exact::Bounds,
        owner: &filament_exact::StorageBudget,
    ) -> Result<Self, filament_exact::Stop> {
        self.retain_storage_with(storage, bounds, owner, triomphe::Arc::try_new)
    }

    fn retain_storage_with<E>(
        self,
        storage: filament_exact::StorageLease,
        bounds: &filament_exact::Bounds,
        owner: &filament_exact::StorageBudget,
        allocate_data: impl FnOnce(
            CheckedPackageRefusalData,
        ) -> Result<triomphe::Arc<CheckedPackageRefusalData>, E>,
    ) -> Result<Self, filament_exact::Stop> {
        match self.0 {
            RefusalBacking::Building(Some(data)) => {
                let arc_bytes = triomphe_arc_allocation_bytes::<CheckedPackageRefusalData>()?;
                let mut storage = storage;
                let requested = storage.bytes().checked_add(arc_bytes).ok_or_else(|| {
                    filament_exact::Stop::Physical(filament_exact::PhysicalStop::Capacity {
                        requested: filament_exact::Needed::Unrepresentable,
                    })
                })?;
                storage.resize(requested)?;
                let value = RefusalAllocation {
                    data: try_refusal_arc_with(data, arc_bytes, allocate_data)?,
                    _storage: storage,
                    _building_reservation: None,
                };
                filament_exact::StorageBox::admitted(value, bounds, owner)
                    .map(|value| Self(RefusalBacking::Admitted(value)))
            }
            RefusalBacking::Building(None) => Err(filament_exact::Stop::Physical(
                filament_exact::PhysicalStop::Capacity {
                    requested: filament_exact::Needed::Unrepresentable,
                },
            )),
            RefusalBacking::BuildingLeased {
                data, reservation, ..
            } => {
                let value = RefusalAllocation {
                    data,
                    _storage: storage,
                    _building_reservation: Some(reservation),
                };
                filament_exact::StorageBox::admitted(value, bounds, owner)
                    .map(|value| Self(RefusalBacking::Admitted(value)))
            }
            RefusalBacking::Admitted(value) => Ok(Self(RefusalBacking::Admitted(value))),
        }
    }

    /// The primary RFC 6901 pointer, if this is a value refusal.
    pub(crate) fn primary_path(&self) -> Option<&JsonPointer> {
        self.loci
            .first()
            .and_then(|location| location.path.as_ref())
    }

    /// Replace the primary value pointer after a more precise decode locates it.
    pub(crate) fn set_primary_path(&mut self, path: Option<JsonPointer>) {
        self.building_mut().loci[0].path = path;
    }

    /// Add another independently identified refusal location in declaration order.
    pub(crate) fn push_path(&mut self, path: JsonPointer) {
        self.building_mut()
            .loci
            .push(CheckedPackageRefusalLocation {
                path: Some(path),
                source_region: None,
            });
    }
}

/// A typed non-conclusive outcome caused by the first exhausted limit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedPackageIncomplete {
    /// The first measured resource that could not be charged.
    pub limit_kind: CheckedPackageLimit,
    /// Caller-selected ceiling.
    pub limit: u64,
    /// Counter value at the failed charge.
    pub consumed: u64,
    /// The RFC 6901 pointer of the value whose charge failed; present for
    /// every limit except [`CheckedPackageLimit::Bytes`], which is charged
    /// before any value is parsed.
    pub path: Option<JsonPointer>,
}

/// The nominal identity of one source artifact.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct CheckedArtifactLocator {
    /// Artifact identity authority.
    pub authority: Box<str>,
    /// Artifact identity.
    pub identity: Box<str>,
}

/// One segment of a checked node's structural path.
///
/// Segments order as FSpec FR-322 orders path components: names, then index
/// segments, operand slots, dependency positions and nested keys, each kind by
/// its own members and a nested key by [`CheckedNodeId`] order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckedNodePathSegment {
    /// An authored or derived path spelling.
    Name(std::sync::Arc<str>),
    /// An operand node's structural identity.
    Node(std::sync::Arc<CheckedNodeId>),
    /// A document-held graph index on the V2 wire, before key resolution.
    Index(u64),
    /// A node-held operand slot on the V2 wire: entry `k` of the holding
    /// node's operand row, before key resolution.
    Operand(u64),
    /// The graph position `node` in the graph of the directly selected
    /// dependency `package`: what an operand slot resolves to when its row
    /// entry is a [`CheckedOperandEntry::Dependency`]. The wire carries it
    /// only as a row entry, never as a path segment.
    Dependency {
        /// The selected dependency whose graph `node` indexes.
        package: std::sync::Arc<str>,
        /// The position in that dependency's graph.
        node: u64,
    },
}

/// One entry of a node's operand row.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(untagged)]
pub enum CheckedOperandEntry {
    /// A position in the importing package's own graph.
    Node(u64),
    /// A position in the graph of a directly selected dependency, for an id
    /// that names one of that dependency's nodes by its own operands.
    Dependency(CheckedDependencyOperand),
}

impl<'de> Deserialize<'de> for CheckedOperandEntry {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Entry;
        impl<'de> serde::de::Visitor<'de> for Entry {
            type Value = CheckedOperandEntry;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a graph index or a closed dependency position")
            }
            fn visit_u64<E: serde::de::Error>(self, node: u64) -> Result<Self::Value, E> {
                Ok(CheckedOperandEntry::Node(node))
            }
            fn visit_i64<E: serde::de::Error>(self, node: i64) -> Result<Self::Value, E> {
                u64::try_from(node)
                    .map(CheckedOperandEntry::Node)
                    .map_err(E::custom)
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<Self::Value, A::Error> {
                CheckedDependencyOperand::deserialize(serde::de::value::MapAccessDeserializer::new(
                    map,
                ))
                .map(CheckedOperandEntry::Dependency)
            }
        }
        deserializer.deserialize_any(Entry)
    }
}

/// A position in a selected dependency's graph: `{package, node}`.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedDependencyOperand {
    /// The selected dependency's identity.
    #[serde(deserialize_with = "deserialize_arc_str")]
    pub package: std::sync::Arc<str>,
    /// The position in that dependency's graph.
    pub node: u64,
}

impl<'de> Deserialize<'de> for CheckedNodePathSegment {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::{MapAccess, Visitor};
        #[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
        #[serde(field_identifier, rename_all = "snake_case")]
        enum Field {
            Node,
            Operand,
            Package,
        }
        struct SegmentVisitor;
        impl<'de> Visitor<'de> for SegmentVisitor {
            type Value = CheckedNodePathSegment;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a flat path segment")
            }
            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(CheckedNodePathSegment::Name(value.into()))
            }
            fn visit_string<E: serde::de::Error>(self, value: String) -> Result<Self::Value, E> {
                Ok(CheckedNodePathSegment::Name(value.into()))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let first = map
                    .next_key::<Field>()?
                    .ok_or_else(|| serde::de::Error::missing_field("node"))?;
                let (node, package, operand) = match first {
                    Field::Package => {
                        let package = map.next_value_seed(SharedText)?;
                        if map.next_key::<Field>()? != Some(Field::Node) {
                            return Err(serde::de::Error::missing_field("node"));
                        }
                        (map.next_value::<u64>()?, Some(package), false)
                    }
                    Field::Node | Field::Operand => {
                        let node = map.next_value::<u64>()?;
                        let next = map.next_key::<Field>()?;
                        let package = match (first, next) {
                            (Field::Node, Some(Field::Package)) => {
                                Some(map.next_value_seed(SharedText)?)
                            }
                            (_, None) => None,
                            _ => {
                                return Err(serde::de::Error::custom(
                                    "duplicate or extra path segment member",
                                ));
                            }
                        };
                        (node, package, first == Field::Operand)
                    }
                };
                if node > 9_007_199_254_740_991 {
                    return Err(serde::de::Error::custom(
                        "path segment exceeds I-JSON bound",
                    ));
                }
                if map.next_key::<Field>()?.is_some() {
                    return Err(serde::de::Error::custom(
                        "duplicate or extra path segment member",
                    ));
                }
                Ok(match package {
                    Some(package) => CheckedNodePathSegment::Dependency { package, node },
                    None if operand => CheckedNodePathSegment::Operand(node),
                    None => CheckedNodePathSegment::Index(node),
                })
            }
        }
        deserializer.deserialize_any(SegmentVisitor)
    }
}

impl Serialize for CheckedNodePathSegment {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        match self {
            Self::Name(name) => serializer.serialize_str(name),
            Self::Index(index) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("node", index)?;
                map.end()
            }
            Self::Operand(slot) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("operand", slot)?;
                map.end()
            }
            Self::Dependency { package, node } => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("node", node)?;
                map.serialize_entry("package", package)?;
                map.end()
            }
            Self::Node(node) => node.serialize(serializer),
        }
    }
}

/// A checked semantic graph node identity.
#[derive(Serialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedNodeId {
    /// The name of the owning package.
    pub package: std::sync::Arc<str>,
    /// Nonempty declared or derived path.
    pub path: Vec<CheckedNodePathSegment>,
    /// Position among nodes sharing the package and path.
    pub ordinal: u64,
}

/// One iterative Debug view of roots and their shared structural children.
pub(crate) struct CheckedNodeTableDebug<'a> {
    roots: Vec<&'a CheckedNodeId>,
}

impl<'a> CheckedNodeTableDebug<'a> {
    pub(crate) fn new(roots: impl IntoIterator<Item = &'a CheckedNodeId>) -> Self {
        Self {
            roots: roots.into_iter().collect(),
        }
    }
}

impl std::fmt::Debug for CheckedNodeTableDebug<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use std::collections::HashMap;

        let mut nodes = Vec::new();
        let mut positions = HashMap::<*const CheckedNodeId, usize>::new();
        for root in &self.roots {
            let pointer = std::ptr::from_ref(*root);
            if let std::collections::hash_map::Entry::Vacant(entry) = positions.entry(pointer) {
                entry.insert(nodes.len());
                nodes.push(*root);
            }
        }
        let mut at = 0;
        while at < nodes.len() {
            for segment in &nodes[at].path {
                if let CheckedNodePathSegment::Node(child) = segment {
                    let pointer = std::sync::Arc::as_ptr(child);
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        positions.entry(pointer)
                    {
                        entry.insert(nodes.len());
                        nodes.push(child);
                    }
                }
            }
            at += 1;
        }

        formatter.write_str("NodeTable { roots: [")?;
        for (at, root) in self.roots.iter().enumerate() {
            if at != 0 {
                formatter.write_str(", ")?;
            }
            write!(formatter, "#{}", positions[&std::ptr::from_ref(*root)])?;
        }
        formatter.write_str("], nodes: [")?;
        for (at, node) in nodes.iter().enumerate() {
            if at != 0 {
                formatter.write_str(", ")?;
            }
            write!(formatter, "#{at} {{ package: {:?}, path: [", node.package)?;
            for (part, segment) in node.path.iter().enumerate() {
                if part != 0 {
                    formatter.write_str(", ")?;
                }
                match segment {
                    CheckedNodePathSegment::Name(name) => write!(formatter, "Name({name:?})")?,
                    CheckedNodePathSegment::Index(index) => write!(formatter, "Index({index})")?,
                    CheckedNodePathSegment::Operand(slot) => write!(formatter, "Operand({slot})")?,
                    CheckedNodePathSegment::Dependency { package, node } => {
                        write!(formatter, "Dependency({package:?}, {node})")?
                    }
                    CheckedNodePathSegment::Node(child) => write!(
                        formatter,
                        "Node(#{})",
                        positions[&std::sync::Arc::as_ptr(child)]
                    )?,
                }
            }
            write!(formatter, "], ordinal: {} }}", node.ordinal)?;
        }
        formatter.write_str("] }")
    }
}

impl std::fmt::Debug for CheckedNodeId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("CheckedNodeId")
            .field(&CheckedNodeTableDebug::new(std::iter::once(self)))
            .finish()
    }
}

impl<'de> Deserialize<'de> for CheckedNodeId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::{MapAccess, Visitor};

        // Wire paths are flat: an operand is an index, never a nested ID.
        // Decode into the final segment vector so the document decoder's
        // reservation covers the only outer allocation.
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct WireNodeId {
            #[serde(deserialize_with = "deserialize_arc_str")]
            package: std::sync::Arc<str>,
            path: Vec<CheckedNodePathSegment>,
            ordinal: u64,
        }
        struct NodeVisitor;
        impl<'de> Visitor<'de> for NodeVisitor {
            type Value = WireNodeId;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a flat node ID object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<WireNodeId, A::Error> {
                WireNodeId::deserialize(serde::de::value::MapAccessDeserializer::new(map))
            }
        }
        struct NodeTokenVisitor;
        impl<'de> Visitor<'de> for NodeTokenVisitor {
            type Value = CheckedNodeId;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a flat node ID object")
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                crate::checked_package::v2::document_de::take_node_id()
                    .ok_or_else(|| E::custom("missing decoded node ID"))
            }
            fn visit_newtype_struct<D: serde::Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Self::Value, D::Error> {
                let wire = deserializer.deserialize_map(NodeVisitor)?;
                Ok(CheckedNodeId {
                    package: wire.package,
                    path: wire.path,
                    ordinal: wire.ordinal,
                })
            }
        }
        deserializer.deserialize_newtype_struct(
            crate::checked_package::v2::document_de::NODE_ID_TOKEN,
            NodeTokenVisitor,
        )
    }
}

impl CheckedNodeId {
    /// Read a V2 node ID already held as JSON without accepting nested IDs
    /// in its path. The supplied-value boundary also validates the root's
    /// nonempty package/path and exact ordinal bounds.
    pub(crate) fn from_value(value: &serde_json::Value) -> Option<Self> {
        let node = Self::deserialize(value).ok()?;
        node.is_well_formed().then_some(node)
    }

    /// Whether the package, path and every segment of this ID, which holds
    /// no nested ID, are within the V2 wire bounds.
    fn is_flat_well_formed(&self) -> bool {
        !self.package.is_empty()
            && !self.path.is_empty()
            && self.ordinal <= 9_007_199_254_740_991
            && self.path.iter().all(|segment| match segment {
                CheckedNodePathSegment::Name(_) => true,
                CheckedNodePathSegment::Index(index) | CheckedNodePathSegment::Operand(index) => {
                    *index <= 9_007_199_254_740_991
                }
                CheckedNodePathSegment::Dependency { package, node } => {
                    !package.is_empty() && *node <= 9_007_199_254_740_991
                }
                CheckedNodePathSegment::Node(_) => false,
            })
    }

    /// Whether every segment and nested operand is within the V2 wire bounds.
    pub(crate) fn is_well_formed(&self) -> bool {
        // An ID with no nested ID in its path is checked without a stack.
        if !self
            .path
            .iter()
            .any(|segment| matches!(segment, CheckedNodePathSegment::Node(_)))
        {
            return self.is_flat_well_formed();
        }
        let mut pending = vec![self];
        while let Some(candidate) = pending.pop() {
            if candidate.package.is_empty()
                || candidate.path.is_empty()
                || candidate.ordinal > 9_007_199_254_740_991
            {
                return false;
            }
            for segment in &candidate.path {
                match segment {
                    CheckedNodePathSegment::Name(_) => {}
                    CheckedNodePathSegment::Index(index) if *index <= 9_007_199_254_740_991 => {}
                    CheckedNodePathSegment::Index(_) => return false,
                    CheckedNodePathSegment::Operand(slot) if *slot <= 9_007_199_254_740_991 => {}
                    CheckedNodePathSegment::Operand(_) => return false,
                    CheckedNodePathSegment::Dependency { package, node }
                        if !package.is_empty() && *node <= 9_007_199_254_740_991 => {}
                    CheckedNodePathSegment::Dependency { .. } => return false,
                    CheckedNodePathSegment::Node(node) => pending.push(node),
                }
            }
        }
        true
    }
}

impl Drop for CheckedNodeId {
    fn drop(&mut self) {
        let mut pending = std::mem::take(&mut self.path);
        let mut current = pending.pop();
        while let Some(segment) = current {
            if let CheckedNodePathSegment::Node(mut node) = segment {
                if let Some(inner) = std::sync::Arc::get_mut(&mut node) {
                    let mut children = std::mem::take(&mut inner.path);
                    if pending.is_empty() {
                        // With no siblings there is no continuation to keep.
                        // This also releases the continuation after its child
                        // buffer has been exhausted.
                        pending = children;
                        current = pending.pop();
                        continue;
                    }
                    if let Some(next) = children.pop() {
                        // The popped child leaves one slot for this existing
                        // Arc, whose path now holds the parent's continuation.
                        // No path buffer grows and no recursive drop is needed.
                        inner.path = std::mem::take(&mut pending);
                        // Visit the children before returning to the parent.
                        // Every original path shifts once; a continuation is
                        // recognized by the empty-pending case above.
                        children.insert(0, CheckedNodePathSegment::Node(node));
                        pending = children;
                        current = Some(next);
                        continue;
                    }
                } else if let Ok(mut inner) = std::sync::Arc::try_unwrap(node) {
                    // A unique strong owner with public Weak observers cannot
                    // lend its Arc mutably. Preserve its existing iterative
                    // destruction; the strict reader never creates Weak.
                    pending.append(&mut inner.path);
                }
            }
            current = pending.pop();
        }
    }
}

impl Clone for CheckedNodeId {
    fn clone(&self) -> Self {
        Self {
            package: self.package.clone(),
            path: self.path.clone(),
            ordinal: self.ordinal,
        }
    }
}

impl PartialEq for CheckedNodeId {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == std::cmp::Ordering::Equal
    }
}

impl Eq for CheckedNodeId {}

impl PartialOrd for CheckedNodeId {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The kind position of a nested operand key among path segment kinds.
const NODE_SEGMENT_KIND: u8 = 4;

/// The position of a segment's kind in FSpec FR-322's path component order:
/// names, then index segments, operand slots, dependency positions and
/// nested keys. Every structural order of segments reads its kinds here.
fn segment_kind(segment: &CheckedNodePathSegment) -> u8 {
    match segment {
        CheckedNodePathSegment::Name(_) => 0,
        CheckedNodePathSegment::Index(_) => 1,
        CheckedNodePathSegment::Operand(_) => 2,
        CheckedNodePathSegment::Dependency { .. } => 3,
        CheckedNodePathSegment::Node(_) => NODE_SEGMENT_KIND,
    }
}

/// The order of two path segments short of comparing nested operand keys:
/// names, then index segments, operand slots, dependency positions and
/// nested keys, each kind by its own members. Two nested keys compare equal
/// here and are compared by the caller.
fn segment_order(
    left: &CheckedNodePathSegment,
    right: &CheckedNodePathSegment,
) -> std::cmp::Ordering {
    use CheckedNodePathSegment as Segment;
    segment_kind(left)
        .cmp(&segment_kind(right))
        .then_with(|| match (left, right) {
            (Segment::Name(a), Segment::Name(b)) => a.cmp(b),
            (Segment::Index(a), Segment::Index(b)) | (Segment::Operand(a), Segment::Operand(b)) => {
                a.cmp(b)
            }
            (
                Segment::Dependency {
                    package: a,
                    node: x,
                },
                Segment::Dependency {
                    package: b,
                    node: y,
                },
            ) => a.cmp(b).then(x.cmp(y)),
            _ => std::cmp::Ordering::Equal,
        })
}

impl Ord for CheckedNodePathSegment {
    /// [`segment_order`] for the kinds and their members; two nested keys
    /// compare in [`CheckedNodeId`] order.
    #[implements("FR-038-AC-673")]
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match (self, other) {
            (CheckedNodePathSegment::Node(a), CheckedNodePathSegment::Node(b)) => a.cmp(b),
            _ => segment_order(self, other),
        }
    }
}

impl PartialOrd for CheckedNodePathSegment {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The direct path segments of a [`CheckedNodeId`] as the shared rank table
/// reads them.
pub struct CheckedNodeSegments<'a> {
    segments: std::slice::Iter<'a, CheckedNodePathSegment>,
}

impl<'a> Iterator for CheckedNodeSegments<'a> {
    type Item = filament_exact::RankedSegment<'a, CheckedNodeId>;

    fn next(&mut self) -> Option<Self::Item> {
        use filament_exact::RankedSegment;
        let segment = self.segments.next()?;
        let kind = segment_kind(segment);
        Some(match segment {
            CheckedNodePathSegment::Name(text) => RankedSegment::Leaf {
                kind,
                text,
                number: 0,
            },
            CheckedNodePathSegment::Index(number) | CheckedNodePathSegment::Operand(number) => {
                RankedSegment::Leaf {
                    kind,
                    text: "",
                    number: *number,
                }
            }
            CheckedNodePathSegment::Dependency { package, node } => RankedSegment::Leaf {
                kind,
                text: package,
                number: *node,
            },
            CheckedNodePathSegment::Node(child) => RankedSegment::Child(child),
        })
    }
}

/// A checked node ID orders in the shared rank table exactly as
/// [`CheckedNodeId`]'s `Ord` does: package, then segments by
/// [`segment_order`] with nested keys by rank, a proper prefix first, then
/// ordinal. A node's sharing address is its own: a key held in an `Arc` is
/// found by the `Arc`'s address.
impl filament_exact::RankedNode for CheckedNodeId {
    const CHILD_KIND: u8 = NODE_SEGMENT_KIND;

    type Segments<'a> = CheckedNodeSegments<'a>;

    fn package(&self) -> &str {
        &self.package
    }

    fn ordinal(&self) -> u64 {
        self.ordinal
    }

    #[implements("FR-038-AC-673")]
    fn segments(&self) -> Self::Segments<'_> {
        CheckedNodeSegments {
            segments: self.path.iter(),
        }
    }

    fn sharing_address(&self) -> *const () {
        std::ptr::from_ref(self).cast()
    }
}

/// A lookup key for a node ID of an importing document against a map keyed by
/// the IDs a selected dependency's own graph holds. A `{package, node}`
/// segment naming the dependency compares as the index segment `node` the
/// dependency holds, so the lookup neither clones the ID nor builds a
/// translated copy.
pub(crate) trait NodeKeyProbe {
    /// The ID being compared.
    fn id(&self) -> &CheckedNodeId;
    /// The selected dependency whose positions the ID's dependency segments
    /// name, when the ID is read as that dependency's own.
    fn foreign(&self) -> Option<&str>;
}

impl NodeKeyProbe for CheckedNodeId {
    fn id(&self) -> &CheckedNodeId {
        self
    }
    fn foreign(&self) -> Option<&str> {
        None
    }
}

impl NodeKeyProbe for &CheckedNodeId {
    fn id(&self) -> &CheckedNodeId {
        self
    }
    fn foreign(&self) -> Option<&str> {
        None
    }
}

/// A node ID read as the own ID of the dependency package `foreign`.
pub(crate) struct ForeignNodeKey<'a> {
    id: &'a CheckedNodeId,
    foreign: &'a str,
}

impl<'a> ForeignNodeKey<'a> {
    /// Read `id` as the own ID of the dependency `foreign`.
    pub(crate) fn new(id: &'a CheckedNodeId, foreign: &'a str) -> Self {
        Self { id, foreign }
    }
}

impl NodeKeyProbe for ForeignNodeKey<'_> {
    fn id(&self) -> &CheckedNodeId {
        self.id
    }
    fn foreign(&self) -> Option<&str> {
        Some(self.foreign)
    }
}

impl<'a> std::borrow::Borrow<dyn NodeKeyProbe + 'a> for CheckedNodeId {
    fn borrow(&self) -> &(dyn NodeKeyProbe + 'a) {
        self
    }
}

impl<'a, 'e: 'a> std::borrow::Borrow<dyn NodeKeyProbe + 'a> for &'e CheckedNodeId {
    fn borrow(&self) -> &(dyn NodeKeyProbe + 'a) {
        self
    }
}

impl PartialEq for dyn NodeKeyProbe + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == std::cmp::Ordering::Equal
    }
}

impl Eq for dyn NodeKeyProbe + '_ {}

impl PartialOrd for dyn NodeKeyProbe + '_ {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The order of two segments after reading each dependency position of its
/// side's `foreign` package as the index segment it names. An `Index` holds
/// only an integer, so the reading allocates nothing.
fn held_segment_order(
    left: &CheckedNodePathSegment,
    left_foreign: Option<&str>,
    right: &CheckedNodePathSegment,
    right_foreign: Option<&str>,
) -> std::cmp::Ordering {
    let held = |segment: &CheckedNodePathSegment, foreign: Option<&str>| match segment {
        CheckedNodePathSegment::Dependency { package, node }
            if foreign == Some(package.as_ref()) =>
        {
            Some(*node)
        }
        _ => None,
    };
    match (held(left, left_foreign), held(right, right_foreign)) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(a), None) => segment_order(&CheckedNodePathSegment::Index(a), right),
        (None, Some(b)) => segment_order(left, &CheckedNodePathSegment::Index(b)),
        (None, None) => segment_order(left, right),
    }
}

impl Ord for dyn NodeKeyProbe + '_ {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let (left, right) = (self.id(), other.id());
        left.package
            .cmp(&right.package)
            .then_with(|| {
                for (a, b) in left.path.iter().zip(&right.path) {
                    let order = match (a, b) {
                        (CheckedNodePathSegment::Node(a), CheckedNodePathSegment::Node(b)) => {
                            a.cmp(b)
                        }
                        _ => held_segment_order(a, self.foreign(), b, other.foreign()),
                    };
                    if order.is_ne() {
                        return order;
                    }
                }
                left.path.len().cmp(&right.path.len())
            })
            .then_with(|| left.ordinal.cmp(&right.ordinal))
    }
}

impl Ord for CheckedNodeId {
    /// Orders by package, then path segment by segment (names, then document
    /// indices, then operand slots, then operand IDs), then ordinal. An operand
    /// ID is compared in full before the rest of its parent's path. The walk
    /// is iterative; its frame list is allocated only on meeting two distinct
    /// operand IDs, so flat IDs (names, indices and slots only) compare
    /// without allocating.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // Without a read context nothing refuses a spill, so the comparison cannot
        // fail. The read path charges its comparisons (`cmp_growing` through
        // the read context) or compares graph ranks; this plain order serves keys
        // after admission, and a debug build can be told to refuse a frame
        // allocation on one thread so a test proves a read never reaches it.
        match self.cmp_growing(other, &mut |_| {
            #[cfg(debug_assertions)]
            forbid_plain_spill();
            Ok::<(), std::convert::Infallible>(())
        }) {
            Ok(order) => order,
            Err(never) => match never {},
        }
    }
}

/// Debug builds only: names the thread (by `std::thread` name) on which an
/// uncharged `Ord::cmp` frame allocation must panic. Tests set it to their
/// own thread around a full read to prove the read path never reaches a
/// plain comparison of two distinct deep operand chains. `*` names every
/// thread.
#[cfg(debug_assertions)]
pub const FORBID_PLAIN_SPILL_ENV: &str = "FILAMENT_FORBID_PLAIN_CMP_SPILL_ON";

#[cfg(debug_assertions)]
fn forbid_plain_spill() {
    if let Ok(name) = std::env::var(FORBID_PLAIN_SPILL_ENV) {
        assert!(
            name != "*" && std::thread::current().name() != Some(name.as_str()),
            "an uncharged CheckedNodeId::cmp frame allocation on the read path"
        );
    }
}

/// Continuations of the existing structural-ID order. Borrowing input
/// slices lets a reserved sort reuse one exact block without cloning identities.
struct NodeIdComparisonFrame<'a> {
    left: &'a [CheckedNodePathSegment],
    right: &'a [CheckedNodePathSegment],
    ordinals: (u64, u64),
}

/// Borrowed top-level interpretation already used by wire/foreign lookups.
#[derive(Clone, Copy)]
pub(crate) enum NodeComparisonProjection<'a> {
    Direct,
    Slots(&'a [CheckedOperandEntry]),
    Foreign(&'a str),
}

/// Original inverse slot resolver, shared by wire restoration and reserved probes.
#[implements("FR-038-AC-666", "FR-038-AC-669")]
pub(crate) fn restored_segment_slot<E>(
    segment: &CheckedNodePathSegment,
    row: &[CheckedOperandEntry],
    mut step: impl FnMut() -> Result<(), E>,
) -> Result<Option<u64>, E> {
    for (slot, entry) in row.iter().enumerate() {
        step()?;
        let matches = match (segment, entry) {
            (CheckedNodePathSegment::Index(index), CheckedOperandEntry::Node(held)) => {
                index == held
            }
            (
                CheckedNodePathSegment::Dependency { package, node },
                CheckedOperandEntry::Dependency(held),
            ) => {
                step()?;
                package == &held.package && node == &held.node
            }
            _ => false,
        };
        if matches {
            return Ok(u64::try_from(slot).ok());
        }
    }
    Ok(None)
}

#[implements("FR-038-AC-666", "FR-038-AC-669")]
fn projected_segment<E>(
    segment: &CheckedNodePathSegment,
    projection: NodeComparisonProjection<'_>,
    step: &mut impl FnMut(NodeComparisonEvent) -> Result<(), E>,
) -> Result<Option<CheckedNodePathSegment>, E> {
    Ok(match projection {
        NodeComparisonProjection::Direct => None,
        NodeComparisonProjection::Slots(row) => {
            restored_segment_slot(segment, row, || step(NodeComparisonEvent::Step))?
                .map(CheckedNodePathSegment::Operand)
        }
        NodeComparisonProjection::Foreign(foreign) => match segment {
            CheckedNodePathSegment::Dependency { package, node } => {
                step(NodeComparisonEvent::Step)?;
                (package.as_ref() == foreign).then_some(CheckedNodePathSegment::Index(*node))
            }
            _ => None,
        },
    })
}

/// Events emitted by the structural comparison: a comparison step, at which
/// the caller observes cancellation, or the live bytes of continuation-frame
/// growth, which the caller reserves before the frames grow.
pub(crate) enum NodeComparisonEvent {
    Step,
    Reserve(usize),
}
pub(crate) enum NodeComparisonFailure<E> {
    Caller(E),
    Allocation { requested: usize },
}

/// Caller-reserved comparison scratch for authenticated structural-ID DAGs.
/// The caller establishes a maximum continuation depth before sorting. Other
/// callers keep the fallible growing comparison below.
pub(crate) struct CheckedNodeIdOrder<'a> {
    frames: Vec<NodeIdComparisonFrame<'a>>,
}
impl<'a> CheckedNodeIdOrder<'a> {
    pub(crate) fn bytes(capacity: usize) -> usize {
        capacity.saturating_mul(std::mem::size_of::<NodeIdComparisonFrame<'_>>())
    }
    /// The caller must reserve `bytes(capacity)` before this allocation.
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        Self {
            frames: Vec::with_capacity(capacity),
        }
    }
    /// `capacity` is a checked upper bound on the authenticated input DAG's
    /// depth. No allocation or fallible comparator runs inside the sort.
    pub(crate) fn compare_bounded(
        &mut self,
        left: &'a CheckedNodeId,
        right: &'a CheckedNodeId,
    ) -> std::cmp::Ordering {
        match self.compare_growing(left, right, &mut |_| -> Result<
            (),
            std::convert::Infallible,
        > {
            unreachable!("authenticated identity depth exceeds its reserved bound")
        }) {
            Ok(order) => order,
            Err(never) => match never {},
        }
    }
    fn compare_growing<E>(
        &mut self,
        left: &'a CheckedNodeId,
        right: &'a CheckedNodeId,
        grow: &mut dyn FnMut(usize) -> Result<(), E>,
    ) -> Result<std::cmp::Ordering, E> {
        match self.compare_using(
            left,
            right,
            &mut |event| match event {
                NodeComparisonEvent::Reserve(bytes) => grow(bytes),
                NodeComparisonEvent::Step => Ok(()),
            },
            false,
            (
                NodeComparisonProjection::Direct,
                NodeComparisonProjection::Direct,
            ),
        ) {
            Ok(order) => Ok(order),
            Err(NodeComparisonFailure::Caller(error)) => Err(error),
            Err(NodeComparisonFailure::Allocation { .. }) => {
                unreachable!("legacy reserve is infallible")
            }
        }
    }
    #[implements("FR-038-AC-666", "FR-038-AC-669")]
    fn compare_using<E>(
        &mut self,
        left_key: &'a CheckedNodeId,
        right_key: &'a CheckedNodeId,
        charge: &mut dyn FnMut(NodeComparisonEvent) -> Result<(), E>,
        fallible: bool,
        projections: (NodeComparisonProjection<'a>, NodeComparisonProjection<'a>),
    ) -> Result<std::cmp::Ordering, NodeComparisonFailure<E>> {
        use std::cmp::Ordering;
        let mut step = |event| charge(event).map_err(NodeComparisonFailure::Caller);
        step(NodeComparisonEvent::Step)?;
        self.frames.clear();
        let frames = &mut self.frames;
        let (mut left, mut right) = (left_key.path.as_slice(), right_key.path.as_slice());
        let mut ordinals = (left_key.ordinal, right_key.ordinal);
        #[cfg(test)]
        checked_node_comparisons::visited();
        if !std::ptr::eq(left_key, right_key)
            || !matches!(
                projections,
                (
                    NodeComparisonProjection::Direct,
                    NodeComparisonProjection::Direct
                )
            )
        {
            step(NodeComparisonEvent::Step)?;
            match left_key.package.cmp(&right_key.package) {
                Ordering::Equal => {}
                order => return Ok(order),
            }
        } else {
            left = &[];
            right = &[];
        }
        loop {
            step(NodeComparisonEvent::Step)?;
            match (left.split_first(), right.split_first()) {
                (None, None) => {
                    match ordinals.0.cmp(&ordinals.1) {
                        Ordering::Equal => {}
                        order => return Ok(order),
                    }
                    let Some(frame) = frames.pop() else {
                        return Ok(Ordering::Equal);
                    };
                    (left, right, ordinals) = (frame.left, frame.right, frame.ordinals);
                }
                (None, Some(_)) => return Ok(Ordering::Less),
                (Some(_), None) => return Ok(Ordering::Greater),
                (Some((head_left, rest_left)), Some((head_right, rest_right))) => {
                    (left, right) = (rest_left, rest_right);
                    let active = if frames.is_empty() {
                        projections
                    } else {
                        (
                            NodeComparisonProjection::Direct,
                            NodeComparisonProjection::Direct,
                        )
                    };
                    let projected_left = projected_segment(head_left, active.0, &mut step)?;
                    let projected_right = projected_segment(head_right, active.1, &mut step)?;
                    let original_left = head_left;
                    let original_right = head_right;
                    let head_left = projected_left.as_ref().unwrap_or(original_left);
                    let head_right = projected_right.as_ref().unwrap_or(original_right);
                    match (head_left, head_right) {
                        (CheckedNodePathSegment::Name(a), CheckedNodePathSegment::Name(b)) => {
                            step(NodeComparisonEvent::Step)?;
                            match a.cmp(b) {
                                Ordering::Equal => {}
                                order => return Ok(order),
                            }
                        }
                        (CheckedNodePathSegment::Name(_), _) => return Ok(Ordering::Less),
                        (_, CheckedNodePathSegment::Name(_)) => return Ok(Ordering::Greater),
                        (CheckedNodePathSegment::Index(a), CheckedNodePathSegment::Index(b))
                        | (
                            CheckedNodePathSegment::Operand(a),
                            CheckedNodePathSegment::Operand(b),
                        ) => match a.cmp(b) {
                            Ordering::Equal => {}
                            order => return Ok(order),
                        },
                        (CheckedNodePathSegment::Index(_), _) => return Ok(Ordering::Less),
                        (CheckedNodePathSegment::Operand(_), CheckedNodePathSegment::Index(_)) => {
                            return Ok(Ordering::Greater);
                        }
                        (CheckedNodePathSegment::Operand(_), CheckedNodePathSegment::Node(_)) => {
                            return Ok(Ordering::Less);
                        }
                        (
                            CheckedNodePathSegment::Operand(_),
                            CheckedNodePathSegment::Dependency { .. },
                        ) => return Ok(Ordering::Less),
                        (
                            CheckedNodePathSegment::Dependency {
                                package: a,
                                node: x,
                            },
                            CheckedNodePathSegment::Dependency {
                                package: b,
                                node: y,
                            },
                        ) => {
                            step(NodeComparisonEvent::Step)?;
                            match a.cmp(b).then(x.cmp(y)) {
                                Ordering::Equal => {}
                                order => return Ok(order),
                            }
                        }
                        (
                            CheckedNodePathSegment::Dependency { .. },
                            CheckedNodePathSegment::Node(_),
                        ) => return Ok(Ordering::Less),
                        (CheckedNodePathSegment::Dependency { .. }, _) => {
                            return Ok(Ordering::Greater);
                        }
                        (CheckedNodePathSegment::Node(_), _) => {
                            if let (
                                CheckedNodePathSegment::Node(a),
                                CheckedNodePathSegment::Node(b),
                            ) = (original_left, original_right)
                            {
                                if !std::sync::Arc::ptr_eq(a, b) {
                                    #[cfg(test)]
                                    checked_node_comparisons::visited();
                                    step(NodeComparisonEvent::Step)?;
                                    match a.package.cmp(&b.package) {
                                        Ordering::Equal => {}
                                        order => return Ok(order),
                                    }
                                    step(NodeComparisonEvent::Step)?;
                                    if frames.len() == frames.capacity() {
                                        step(NodeComparisonEvent::Step)?;
                                        let target = frames.capacity().saturating_mul(2).max(4);
                                        let bytes = target.saturating_mul(std::mem::size_of::<
                                            NodeIdComparisonFrame<'_>,
                                        >(
                                        ));
                                        step(NodeComparisonEvent::Reserve(bytes))?;
                                        if fallible {
                                            frames
                                                .try_reserve_exact(target - frames.len())
                                                .map_err(|_| NodeComparisonFailure::Allocation {
                                                    requested: bytes,
                                                })?;
                                        } else {
                                            frames.reserve_exact(target - frames.len());
                                        }
                                    }
                                    frames.push(NodeIdComparisonFrame {
                                        left,
                                        right,
                                        ordinals,
                                    });
                                    (left, right) = (a.path.as_slice(), b.path.as_slice());
                                    ordinals = (a.ordinal, b.ordinal);
                                }
                            } else {
                                return Ok(Ordering::Greater);
                            }
                        }
                    }
                }
            }
        }
    }
}

impl CheckedNodeId {
    /// The `Ord` order, reserving every whole continuation block before a
    /// growing comparison allocates it. Flat IDs request no scratch.
    pub(crate) fn cmp_growing<E>(
        &self,
        other: &Self,
        grow: &mut dyn FnMut(usize) -> Result<(), E>,
    ) -> Result<std::cmp::Ordering, E> {
        CheckedNodeIdOrder::with_capacity(0).compare_growing(self, other, grow)
    }
}

impl CheckedNodeId {
    /// Run the same native order with original-owner admission before every
    /// inspection, stored continuation and allocator reservation.
    #[implements("FR-038-AC-666", "FR-038-AC-669")]
    pub(crate) fn cmp_charged<E>(
        &self,
        other: &Self,
        charge: &mut dyn FnMut(NodeComparisonEvent) -> Result<(), E>,
    ) -> Result<std::cmp::Ordering, NodeComparisonFailure<E>> {
        self.cmp_projected_charged(
            other,
            (
                NodeComparisonProjection::Direct,
                NodeComparisonProjection::Direct,
            ),
            charge,
        )
    }
}

impl CheckedNodeId {
    #[implements("FR-038-AC-666", "FR-038-AC-669")]
    pub(crate) fn cmp_projected_charged<'a, E>(
        &'a self,
        other: &'a Self,
        projections: (NodeComparisonProjection<'a>, NodeComparisonProjection<'a>),
        charge: &mut dyn FnMut(NodeComparisonEvent) -> Result<(), E>,
    ) -> Result<std::cmp::Ordering, NodeComparisonFailure<E>> {
        CheckedNodeIdOrder::with_capacity(0).compare_using(self, other, charge, true, projections)
    }
}

impl CheckedNodeId {
    /// Existing strict-reader allocation policy with complete comparison work
    /// events. Native caller-bounded APIs use the fallible allocation entry.
    #[implements("FR-038-AC-663", "FR-038-AC-669")]
    pub(crate) fn cmp_bounded<E>(
        &self,
        other: &Self,
        charge: &mut dyn FnMut(NodeComparisonEvent) -> Result<(), E>,
    ) -> Result<std::cmp::Ordering, E> {
        match CheckedNodeIdOrder::with_capacity(0).compare_using(
            self,
            other,
            charge,
            false,
            (
                NodeComparisonProjection::Direct,
                NodeComparisonProjection::Direct,
            ),
        ) {
            Ok(order) => Ok(order),
            Err(NodeComparisonFailure::Caller(error)) => Err(error),
            Err(NodeComparisonFailure::Allocation { .. }) => {
                unreachable!("the existing reader reserve policy is infallible")
            }
        }
    }
}

impl Encode for CheckedNodeId {
    fn encode_into<S: Sink + ?Sized>(
        &self,
        writer: &mut Writer<'_, S>,
    ) -> Result<(), CanonicalError> {
        enum Event<'a> {
            Node(&'a CheckedNodeId),
            Segment(&'a CheckedNodePathSegment),
            EndNode(u64),
        }
        // Every stack allocation and growth is asked of the writer's
        // reservation first, so a bounded writer charges and refuses it.
        let mut pending = Vec::new();
        writer.reserve_list(&mut pending, 1)?;
        pending.push(Event::Node(self));
        while let Some(event) = pending.pop() {
            match event {
                Event::Node(node) => {
                    writer.begin_object()?;
                    writer.name("package")?;
                    writer.string(&node.package)?;
                    writer.name("path")?;
                    writer.begin_array()?;
                    writer.reserve_list(&mut pending, node.path.len().saturating_add(1))?;
                    pending.push(Event::EndNode(node.ordinal));
                    pending.extend(node.path.iter().rev().map(Event::Segment));
                }
                Event::Segment(CheckedNodePathSegment::Name(name)) => writer.string(name)?,
                Event::Segment(CheckedNodePathSegment::Index(index)) => {
                    writer.begin_object()?;
                    writer.name("node")?;
                    writer.integer(i128::from(*index))?;
                    writer.end_object()?;
                }
                Event::Segment(CheckedNodePathSegment::Operand(slot)) => {
                    writer.begin_object()?;
                    writer.name("operand")?;
                    writer.integer(i128::from(*slot))?;
                    writer.end_object()?;
                }
                Event::Segment(CheckedNodePathSegment::Dependency { package, node }) => {
                    writer.begin_object()?;
                    writer.name("node")?;
                    writer.integer(i128::from(*node))?;
                    writer.name("package")?;
                    writer.string(package)?;
                    writer.end_object()?;
                }
                Event::Segment(CheckedNodePathSegment::Node(node)) => {
                    writer.reserve_list(&mut pending, 1)?;
                    pending.push(Event::Node(node));
                }
                Event::EndNode(ordinal) => {
                    writer.end_array()?;
                    writer.name("ordinal")?;
                    writer.integer(i128::from(ordinal))?;
                    writer.end_object()?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod checked_node_comparisons {
    use std::cell::Cell;

    thread_local! {
        static COUNT: Cell<u64> = const { Cell::new(0) };
    }

    pub(crate) fn visited() {
        COUNT.with(|count| count.set(count.get().saturating_add(1)));
    }

    pub(crate) fn reset() {
        COUNT.with(|count| count.set(0));
    }

    pub(crate) fn count() -> u64 {
        COUNT.with(Cell::get)
    }
}

#[cfg(test)]
mod structural_node_identity_tests {
    use super::{
        CheckedNodeId, CheckedNodePathSegment, CheckedPackageRefusal, CheckedPackageRefusalCode,
        JsonPointer, RefusalFields,
    };

    /// Ranks of `keys` in `CheckedNodeId::cmp` order, from the shared rank
    /// table with every request admitted.
    fn rank_checked_node_ids(keys: &[std::sync::Arc<CheckedNodeId>]) -> Vec<usize> {
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let table = filament_exact::NodeRankTable::build_bounded(
            keys.iter().map(|key| &**key),
            keys.len(),
            &bounds,
            &storage,
        )
        .expect("the table builds");
        keys.iter()
            .map(|key| table.rank_index(key).expect("every key is in the table"))
            .collect()
    }

    /// Trace: FR-038-AC-185, TC-048.
    #[test]
    fn refusal_public_forms_retain_only_the_reported_structural_locus() {
        let pre_graph = CheckedPackageRefusal::new(RefusalFields {
            code: CheckedPackageRefusalCode::MalformedWire,
            path: None,
            cause: None,
            locus: None,
            contract_version: None,
            document_pointer: None,
        });
        let pre_graph_json = serde_json::to_value(&pre_graph).expect("serialize refusal");
        assert!(pre_graph_json["locus"].is_null());
        assert!(pre_graph.to_string().contains("locus: None"));

        let id = CheckedNodeId {
            package: "example".into(),
            path: vec![CheckedNodePathSegment::Name("declaration".into())],
            ordinal: 7,
        };
        let located = CheckedPackageRefusal::new(RefusalFields {
            code: CheckedPackageRefusalCode::InvalidSemanticGraph,
            path: JsonPointer::parse("/semantic_graph/nodes/1/node_id"),
            cause: None,
            locus: Some(id.clone()),
            contract_version: None,
            document_pointer: None,
        });
        let cloned = located.clone();
        assert_eq!(cloned.locus, Some(id.clone()));
        let encoded = serde_json::to_value(&located).expect("serialize located refusal");
        assert_eq!(
            encoded["locus"],
            serde_json::to_value(&id).expect("serialize ID")
        );
        assert_eq!(
            encoded["loci"][0]["path"],
            "/semantic_graph/nodes/1/node_id"
        );
        assert!(located.to_string().contains("declaration"));
        assert!(encoded.get("expected_node_id").is_none());
        assert!(encoded.get("actual_digest").is_none());
    }

    /// Trace: FR-038-AC-377, FR-322-AC-278.
    #[test]
    fn supplied_node_id_value_requires_the_exact_structural_shape() {
        let valid = serde_json::json!({"package":"p","path":["owner",{"node":0}],"ordinal":1});
        let parsed = CheckedNodeId::from_value(&valid).expect("indexed structural ID");
        assert_eq!(serde_json::to_value(&parsed).expect("encode ID"), valid);
        for malformed in [
            serde_json::json!(["p", ["owner"], 0]),
            serde_json::json!("p/owner"),
            serde_json::json!({"package":"p","path":[],"ordinal":0}),
            serde_json::json!({"package":"p","path":["owner"],"ordinal":"0"}),
            serde_json::json!({"package":"p","path":["owner"],"ordinal":0,"version":1}),
            serde_json::json!({"package":"p","path":[{"package":"q","path":[],"ordinal":0}],"ordinal":0}),
            serde_json::json!({"package":"p","path":[{"package":"q","path":["type"],"ordinal":0}],"ordinal":0}),
            serde_json::json!({"package":"p","path":[{"node":0,"extra":1}],"ordinal":0}),
        ] {
            assert!(
                CheckedNodeId::from_value(&malformed).is_none(),
                "{malformed}"
            );
        }
    }

    /// A reservation that admits growth while the total stays within `limit`.
    struct Provision {
        limit: usize,
        charged: usize,
    }

    impl filament_canonical::Reservation for Provision {
        fn reserve(&mut self, bytes: usize) -> Result<(), filament_canonical::ReservationDenied> {
            match self.charged.checked_add(bytes) {
                Some(total) if total <= self.limit => {
                    self.charged = total;
                    Ok(())
                }
                _ => Err(filament_canonical::ReservationDenied),
            }
        }
    }

    #[ix_trace_rs::trace("TC-472", "FR-358-AC-13")]
    #[test]
    fn checked_node_id_encoding_is_charged_through_the_writer_reservation() {
        let inner = CheckedNodeId {
            package: "q".into(),
            path: vec![
                CheckedNodePathSegment::Name("type".into()),
                CheckedNodePathSegment::Index(1),
            ],
            ordinal: 2,
        };
        let id = CheckedNodeId {
            package: "p".into(),
            path: vec![
                CheckedNodePathSegment::Name("owner".into()),
                CheckedNodePathSegment::Index(0),
                CheckedNodePathSegment::Operand(3),
                CheckedNodePathSegment::Node(std::sync::Arc::new(inner)),
            ],
            ordinal: 1,
        };
        let limits = filament_canonical::Limits::new(1 << 20);
        let unmetered = filament_canonical::to_vec(&id, limits).expect("unmetered encode");

        let encode = |limit: usize| {
            let mut bytes = Vec::new();
            let mut provision = Provision { limit, charged: 0 };
            let outcome = filament_canonical::encode_with_reservation(
                &mut bytes,
                &id,
                limits,
                &mut provision,
            );
            (outcome, bytes, provision.charged)
        };
        let (outcome, bytes, needed) = encode(usize::MAX);
        outcome.expect("ample provision");
        assert_eq!(bytes, unmetered);
        assert!(needed > 0, "the pending stack must be charged");

        let (outcome, bytes, _) = encode(needed);
        outcome.expect("exact provision admits");
        assert_eq!(bytes, unmetered);
        for limit in 0..needed {
            let (outcome, bytes, _) = encode(limit);
            assert!(
                matches!(
                    outcome,
                    Err(filament_canonical::Error::ReservationDenied { .. })
                ),
                "limit {limit}: {outcome:?}"
            );
            assert!(bytes.is_empty(), "limit {limit} left partial output");
        }
    }

    /// Trace: FR-038-AC-364, FR-038-AC-365.
    #[test]
    fn nested_paths_compare_by_segment_kind_then_ordinal() {
        let named = CheckedNodeId {
            package: "example".into(),
            path: vec![CheckedNodePathSegment::Name("A".into())],
            ordinal: 0,
        };
        let longer = CheckedNodeId {
            package: named.package.clone(),
            path: vec![
                CheckedNodePathSegment::Name("A".into()),
                CheckedNodePathSegment::Name("B".into()),
            ],
            ordinal: named.ordinal,
        };
        let nested = CheckedNodeId {
            package: named.package.clone(),
            path: vec![CheckedNodePathSegment::Node(std::sync::Arc::new(
                named.clone(),
            ))],
            ordinal: named.ordinal,
        };
        assert!(named < longer);
        assert!(longer < nested);
        assert!(
            named
                < CheckedNodeId {
                    package: named.package.clone(),
                    path: named.path.clone(),
                    ordinal: 1
                }
        );
        assert_eq!(
            serde_json::to_value(&nested).expect("serialize structural id"),
            serde_json::json!({"package":"example","path":[
                {"package":"example","path":["A"],"ordinal":0}
            ],"ordinal":0})
        );
        let canonical = filament_canonical::to_vec(&nested, filament_canonical::Limits::new(4096))
            .expect("encode nested structural id");
        let encoded: serde_json::Value =
            serde_json::from_slice(&canonical).expect("decode encoded structural id");
        assert_eq!(
            encoded,
            serde_json::to_value(&nested).expect("serialize id")
        );
    }

    /// Trace: FR-038-AC-364, FR-038-AC-380.
    #[test]
    fn structural_ranks_agree_with_nested_id_order() {
        use std::sync::Arc;

        let mut keys = vec![Arc::new(CheckedNodeId {
            package: "p".into(),
            path: vec![CheckedNodePathSegment::Name("leaf".into())],
            ordinal: 0,
        })];
        for depth in 0..80 {
            let child = Arc::clone(keys.last().expect("first key exists"));
            keys.push(Arc::new(CheckedNodeId {
                package: if depth % 7 == 0 { "q" } else { "p" }.into(),
                path: vec![
                    CheckedNodePathSegment::Name(if depth % 3 == 0 { "a" } else { "z" }.into()),
                    CheckedNodePathSegment::Node(child),
                ],
                ordinal: (depth % 2) as u64,
            }));
        }
        keys.push(Arc::new(keys[17].as_ref().clone()));
        keys.push(Arc::new(CheckedNodeId {
            package: "p".into(),
            path: vec![CheckedNodePathSegment::Index(17)],
            ordinal: 0,
        }));
        keys.reverse();
        let ranks = rank_checked_node_ids(&keys);
        for (left, a) in keys.iter().enumerate() {
            for (right, b) in keys.iter().enumerate() {
                assert_eq!(ranks[left].cmp(&ranks[right]), a.cmp(b));
            }
        }
    }

    /// Trace: FR-038-AC-117, FR-038-AC-380.
    #[test]
    #[ignore = "IR-1191 bounded performance lane"]
    fn sixteen_thousand_nested_ids_rank_within_ten_seconds() {
        use std::sync::Arc;
        use std::time::{Duration, Instant};

        let mut keys = vec![Arc::new(CheckedNodeId {
            package: "p".into(),
            path: vec![CheckedNodePathSegment::Name("leaf".into())],
            ordinal: 0,
        })];
        for _ in 0..16_000 {
            let child = Arc::clone(keys.last().expect("first key exists"));
            keys.push(Arc::new(CheckedNodeId {
                package: "p".into(),
                path: vec![
                    CheckedNodePathSegment::Name("option".into()),
                    CheckedNodePathSegment::Node(child),
                ],
                ordinal: 0,
            }));
        }
        let start = Instant::now();
        let ranks = rank_checked_node_ids(&keys);
        assert!(
            ranks.into_iter().eq(0..keys.len()),
            "every child ranks before its parent"
        );
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "ranking a 16,000-level shared chain exceeded ten seconds"
        );
    }

    /// Trace: FR-038-AC-364.
    #[test]
    fn structural_identity_rejects_empty_or_out_of_range_components() {
        let mut id = CheckedNodeId {
            package: "example".into(),
            path: vec![CheckedNodePathSegment::Name("A".into())],
            ordinal: 0,
        };
        assert!(id.is_well_formed());
        id.ordinal = 9_007_199_254_740_992;
        assert!(!id.is_well_formed());
        id.ordinal = 0;
        id.path.clear();
        assert!(!id.is_well_formed());
        id.path.push(CheckedNodePathSegment::Name("A".into()));
        id.package = "".into();
        assert!(!id.is_well_formed());
    }

    /// Trace: FR-038-AC-117, FR-038-AC-380.
    #[test]
    fn ten_thousand_rebuilt_node_paths_encode_compare_and_drop_iteratively() {
        const NESTING: usize = 10_000;
        let mut id = std::sync::Arc::new(CheckedNodeId {
            package: "p".into(),
            path: vec![CheckedNodePathSegment::Name("leaf".into())],
            ordinal: 0,
        });
        for _ in 1..NESTING {
            id = std::sync::Arc::new(CheckedNodeId {
                package: "p".into(),
                path: vec![CheckedNodePathSegment::Node(id)],
                ordinal: 0,
            });
        }
        let id = std::sync::Arc::try_unwrap(id).expect("unique root");
        assert!(id.is_well_formed());
        let copy = id.clone();
        assert_eq!(id.cmp(&copy), std::cmp::Ordering::Equal);
        let canonical = filament_canonical::to_vec(&id, filament_canonical::Limits::new(1 << 20))
            .expect("encode rebuilt structural id");
        assert!(canonical.len() > 100_000);
        // The ordinary drop path also has to consume no native recursion.
        drop(id);
        drop(copy);
    }
}

/// A source occurrence role.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, FixedShape)]
#[serde(rename_all = "snake_case")]
pub enum CheckedOccurrenceRole {
    /// Declaration occurrence.
    Declaration,
    /// Type occurrence.
    Type,
    /// Expression occurrence.
    Expression,
    /// Anchor occurrence.
    Anchor,
    /// Claim occurrence.
    Claim,
    /// Generated occurrence.
    Generated,
}

impl CheckedOccurrenceRole {
    /// The exact wire spelling of this occurrence role.
    #[ix_trace_rs::string_edge]
    #[implements("FR-038-AC-2")]
    pub const fn as_wire(&self) -> &'static str {
        match self {
            Self::Declaration => "declaration",
            Self::Type => "type",
            Self::Expression => "expression",
            Self::Anchor => "anchor",
            Self::Claim => "claim",
            Self::Generated => "generated",
        }
    }

    /// Parses one exact occurrence-role wire spelling.
    #[ix_trace_rs::string_edge]
    #[implements("FR-038-AC-2")]
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "declaration" => Some(Self::Declaration),
            "type" => Some(Self::Type),
            "expression" => Some(Self::Expression),
            "anchor" => Some(Self::Anchor),
            "claim" => Some(Self::Claim),
            "generated" => Some(Self::Generated),
            _ => None,
        }
    }
}

/// One semantic occurrence named by a graph node.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct CheckedOccurrence {
    /// Semantic role.
    pub role: CheckedOccurrenceRole,
    /// Stable ordinal for repeated roles.
    pub ordinal: u64,
}

/// A definition named by its identity alone: FSpec's `DefinitionRef`, the closed
/// shape `{authority, identity}`. Two references are equal when both members
/// are equal; the reader compares nothing else about a definition.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct CheckedArtifactRef {
    /// Definition authority.
    pub authority: Box<str>,
    /// Definition identity.
    pub identity: Box<str>,
}

/// A source document named by the producer, with no byte authentication.
/// The closed shape is `{authority, identity}`.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct CheckedSourceRef {
    /// Source authority.
    pub authority: Box<str>,
    /// Source identity.
    pub identity: Box<str>,
}

/// A selected definition-role identity.
#[implements("FR-038-AC-653")]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct CheckedSelection {
    /// The closed selection role.
    pub role: super::v2::CheckedSelectionRole,
    /// Selected definition artifact.
    pub definition: CheckedArtifactRef,
}

/// A source interval under an exact raw-source identity.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct CheckedSourceRegion {
    /// Raw source document identity.
    pub source: CheckedSourceRef,
    /// Inclusive byte start.
    pub start: u64,
    /// Exclusive byte end.
    pub end: u64,
}

/// An explicitly captured authored interval associated with one whole operator.
/// This provenance is outside semantic structural identity.
#[implements("FSpec-FR-322-AC-662")]
#[implements("FR-038-AC-677")]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct CheckedTemporalIntervalSource {
    /// Exact selected whole-operator region in this occurrence's ordinary regions.
    pub operator_region: CheckedSourceRegion,
    /// Entire authored interval, in original-source coordinates.
    pub region: CheckedSourceRegion,
    /// Original source formula arena ordinal, before lowering or sharing.
    pub source_ordinal: u64,
}

/// Exact source correspondence for one node occurrence.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedSourceMapEntry {
    /// Graph node identity.
    pub node_id: CheckedNodeId,
    /// Occurrence role.
    pub role: CheckedOccurrenceRole,
    /// Occurrence ordinal.
    pub ordinal: u64,
    /// One or more half-open source regions.
    #[serde(deserialize_with = "crate::checked_package::v2::exact_vec")]
    pub regions: Vec<CheckedSourceRegion>,
    /// Explicit authored interval captures; absent when none were captured.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::checked_package::v2::document_de::exact_nonnull_optional_vec"
    )]
    pub temporal_intervals: Option<Vec<CheckedTemporalIntervalSource>>,
}

impl Encode for CheckedSourceMapEntry {
    #[implements("FR-038-AC-677", "FSpec-FR-322-AC-662")]
    fn encode_into<S: Sink + ?Sized>(
        &self,
        writer: &mut Writer<'_, S>,
    ) -> Result<(), CanonicalError> {
        writer.begin_object()?;
        writer.name("node_id")?;
        self.node_id.encode_into(writer)?;
        writer.name("role")?;
        writer.serialize(&self.role)?;
        writer.name("ordinal")?;
        writer.integer(i128::from(self.ordinal))?;
        writer.name("regions")?;
        writer.serialize(&self.regions)?;
        if let Some(intervals) = &self.temporal_intervals {
            writer.name("temporal_intervals")?;
            writer.serialize(intervals)?;
        }
        writer.end_object()
    }
}

/// Reported availability of one required capability.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct CheckedCapability {
    /// Capability identifier.
    pub feature: Box<str>,
    /// Producer/model disposition.
    pub disposition: super::v2::CheckedCapabilityDisposition,
}

#[cfg(test)]
pub(crate) mod node_order_tests {
    use super::{CheckedNodeId, CheckedNodePathSegment as Segment};
    use ix_trace_rs::trace;
    use std::cmp::Ordering;
    use std::sync::Arc;

    fn rank(segment: &Segment) -> u8 {
        match segment {
            Segment::Name(_) => 0,
            Segment::Index(_) => 1,
            Segment::Operand(_) => 2,
            Segment::Dependency { .. } => 3,
            Segment::Node(_) => 4,
        }
    }

    /// The canonical key of an id: the bytes whose lexicographic order is
    /// the id order. A string is written with `0x00` escaped as `0x00 0xFF`
    /// and ended by `0x00 0x01`; a path segment is a kind tag (name 1,
    /// index 2, operand 3, node 4) and its value, a nested node being its
    /// own whole key; a path ends with tag 0; the ordinal comes last.
    fn canonical_key(id: &CheckedNodeId, out: &mut Vec<u8>) {
        fn text(value: &str, out: &mut Vec<u8>) {
            for byte in value.bytes() {
                out.push(byte);
                if byte == 0 {
                    out.push(0xFF);
                }
            }
            out.extend([0, 1]);
        }
        text(&id.package, out);
        for segment in &id.path {
            match segment {
                Segment::Name(name) => {
                    out.push(1);
                    text(name, out);
                }
                Segment::Index(index) => {
                    out.push(2);
                    out.extend(index.to_be_bytes());
                }
                Segment::Operand(slot) => {
                    out.push(3);
                    out.extend(slot.to_be_bytes());
                }
                Segment::Dependency { package, node } => {
                    out.push(4);
                    text(package, out);
                    out.extend(node.to_be_bytes());
                }
                Segment::Node(node) => {
                    out.push(5);
                    canonical_key(node, out);
                }
            }
        }
        out.push(0);
        out.extend(id.ordinal.to_be_bytes());
    }

    /// Every pair of a corpus of adversarial ids orders the same by the id
    /// order and by the canonical key's bytes.
    fn assert_key_order_equals_id_order(ids: &[CheckedNodeId]) -> usize {
        let keys: Vec<Vec<u8>> = ids
            .iter()
            .map(|id| {
                let mut key = Vec::new();
                canonical_key(id, &mut key);
                key
            })
            .collect();
        let mut pairs = 0;
        for (left, left_key) in ids.iter().zip(&keys) {
            for (right, right_key) in ids.iter().zip(&keys) {
                assert_eq!(
                    left.cmp(right),
                    left_key.cmp(right_key),
                    "first divergence: {left:?} against {right:?}"
                );
                pairs += 1;
            }
        }
        pairs
    }

    pub(crate) fn corpus() -> Vec<CheckedNodeId> {
        let packages = [
            "", "a", "ab", "b", "a\u{0}", "a\u{0}b", "\u{0}", "\u{1}", "\u{ff}",
        ];
        let atoms = [
            Segment::Name("".into()),
            Segment::Name("a".into()),
            Segment::Name("a\u{0}".into()),
            Segment::Name("ab".into()),
            Segment::Name("b".into()),
            Segment::Index(0),
            Segment::Index(1),
            Segment::Index(255),
            Segment::Index(256),
            Segment::Index(u64::MAX),
            Segment::Operand(0),
            Segment::Operand(1),
            Segment::Operand(256),
        ];
        let ordinals = [0_u64, 1, 255, 256, u64::MAX];
        let mut level: Vec<CheckedNodeId> = Vec::new();
        // Paths of up to two atoms (including the empty path and every
        // proper prefix of another path).
        let mut paths: Vec<Vec<Segment>> = vec![Vec::new()];
        for first in &atoms {
            paths.push(vec![first.clone()]);
            for second in &atoms {
                paths.push(vec![first.clone(), second.clone()]);
            }
        }
        for package in ["a", "ab", "a\u{0}"] {
            for path in &paths {
                for ordinal in [0, 1, 256] {
                    level.push(CheckedNodeId {
                        package: package.into(),
                        path: path.clone(),
                        ordinal,
                    });
                }
            }
        }
        for package in packages {
            for ordinal in ordinals {
                level.push(CheckedNodeId {
                    package: package.into(),
                    path: vec![Segment::Name("x".into())],
                    ordinal,
                });
            }
        }
        // Nodes holding nested nodes, among atoms, at every position.
        let shared: Vec<Arc<CheckedNodeId>> = level
            .iter()
            .step_by(37)
            .take(24)
            .cloned()
            .map(Arc::new)
            .collect();
        let mut nested = Vec::new();
        for (at, child) in shared.iter().enumerate() {
            for package in ["a", "b"] {
                for ordinal in [0, 1] {
                    nested.push(CheckedNodeId {
                        package: package.into(),
                        path: vec![Segment::Node(Arc::clone(child))],
                        ordinal,
                    });
                    nested.push(CheckedNodeId {
                        package: package.into(),
                        path: vec![Segment::Name("w".into()), Segment::Node(Arc::clone(child))],
                        ordinal,
                    });
                    nested.push(CheckedNodeId {
                        package: package.into(),
                        path: vec![Segment::Node(Arc::clone(child)), Segment::Name("a".into())],
                        ordinal,
                    });
                    nested.push(CheckedNodeId {
                        package: package.into(),
                        path: vec![
                            Segment::Node(Arc::clone(child)),
                            Segment::Node(Arc::clone(&shared[(at + 1) % shared.len()])),
                        ],
                        ordinal,
                    });
                    nested.push(CheckedNodeId {
                        package: package.into(),
                        path: vec![Segment::Index(2), Segment::Node(Arc::clone(child))],
                        ordinal,
                    });
                    nested.push(CheckedNodeId {
                        package: package.into(),
                        path: vec![Segment::Operand(2), Segment::Node(Arc::clone(child))],
                        ordinal,
                    });
                }
            }
        }
        level.extend(nested);
        // Deep chains, and chains differing only at their innermost node,
        // at their ordinal, or by one extra trailing segment.
        for depth in [1, 2, 5, 17, 40] {
            for (leaf, ordinal) in [
                (Segment::Name("a".into()), 0),
                (Segment::Name("a".into()), 1),
                (Segment::Name("b".into()), 0),
                (Segment::Index(1), 0),
                (Segment::Operand(1), 0),
            ] {
                level.push(nested_chain(depth, leaf, ordinal));
            }
        }
        level
    }

    fn nested_chain(depth: usize, leaf: Segment, ordinal: u64) -> CheckedNodeId {
        nested(depth, leaf, ordinal)
    }

    /// The id order and the canonical key's byte order agree on every pair
    /// of the corpus (FR-038-AC-504).
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn node_id_order_equals_canonical_key_byte_order() {
        let ids = corpus();
        assert!(ids.len() > 600, "corpus size {}", ids.len());
        let pairs = assert_key_order_equals_id_order(&ids);
        assert_eq!(pairs, ids.len() * ids.len());
    }

    /// The order stated by recursion: package, then the path segment by
    /// segment (kind, then value, a nested node by this same order), then
    /// the ordinal.
    fn reference(left: &CheckedNodeId, right: &CheckedNodeId) -> Ordering {
        left.package
            .cmp(&right.package)
            .then_with(|| {
                for (a, b) in left.path.iter().zip(&right.path) {
                    let order = rank(a).cmp(&rank(b)).then_with(|| match (a, b) {
                        (Segment::Name(a), Segment::Name(b)) => a.cmp(b),
                        (Segment::Index(a), Segment::Index(b))
                        | (Segment::Operand(a), Segment::Operand(b)) => a.cmp(b),
                        (Segment::Node(a), Segment::Node(b)) => reference(a, b),
                        _ => Ordering::Equal,
                    });
                    if order != Ordering::Equal {
                        return order;
                    }
                }
                left.path.len().cmp(&right.path.len())
            })
            .then_with(|| left.ordinal.cmp(&right.ordinal))
    }

    fn nested(depth: usize, leaf: Segment, ordinal: u64) -> CheckedNodeId {
        let mut id = CheckedNodeId {
            package: "p".into(),
            path: vec![leaf],
            ordinal,
        };
        for level in 0..depth {
            id = CheckedNodeId {
                package: "p".into(),
                path: vec![Segment::Name("w".into()), Segment::Node(Arc::new(id))],
                ordinal: u64::try_from(level % 2).unwrap_or(0),
            };
        }
        id
    }

    /// The comparison keeps its order whether its pending work fits the call
    /// stack or spills past it (FR-038-AC-504).
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn node_id_order_matches_recursion_shallow_and_beyond_the_inline_stack() {
        let leaves = [
            Segment::Name("a".into()),
            Segment::Name("b".into()),
            Segment::Index(1),
            Segment::Index(2),
            Segment::Operand(1),
        ];
        let mut ids = Vec::new();
        for depth in [0, 1, 2, 7, 15, 16, 17, 31, 32, 33, 40, 100] {
            for (at, leaf) in leaves.iter().enumerate() {
                ids.push(nested(
                    depth,
                    leaf.clone(),
                    u64::try_from(at % 2).unwrap_or(0),
                ));
            }
        }
        for left in &ids {
            for right in &ids {
                assert_eq!(left.cmp(right), reference(left, right));
            }
        }
    }

    /// The frame list the walk allocates on meeting two distinct operand IDs
    /// is requested through the caller before it is allocated, and the
    /// caller's refusal ends the comparison; a flat ID never asks
    /// (FR-038-AC-504).
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn node_id_spill_is_asked_for_before_it_is_allocated() {
        let leaf = Segment::Name("a".into());
        let flat = |ordinal| CheckedNodeId {
            package: "p".into(),
            path: vec![leaf.clone(), Segment::Index(3), Segment::Operand(1)],
            ordinal,
        };
        let shallow = (flat(0), flat(1));
        let mut asked = Vec::new();
        let order = shallow.0.cmp_growing(&shallow.1, &mut |bytes| {
            asked.push(bytes);
            Ok::<(), ()>(())
        });
        assert_eq!(order, Ok(shallow.0.cmp(&shallow.1)));
        assert!(asked.is_empty(), "a flat ID asked to grow: {asked:?}");

        let deep = (nested(100, leaf.clone(), 0), nested(100, leaf, 1));
        let mut asked = Vec::new();
        let refused = deep.0.cmp_growing(&deep.1, &mut |bytes| {
            asked.push(bytes);
            Err(bytes)
        });
        assert_eq!(refused, Err(asked[0]));
        assert_eq!(asked.len(), 1);
        assert!(asked[0] > 0);

        let mut granted = 0_usize;
        let order = deep.0.cmp_growing(&deep.1, &mut |bytes| {
            granted = bytes;
            Ok::<(), ()>(())
        });
        assert_eq!(order, Ok(deep.0.cmp(&deep.1)));
        assert!(granted > 0);
    }
}

#[cfg(test)]
mod node_id_serde_token_tests {
    use super::{CheckedNodeId, CheckedNodePathSegment};
    use ix_trace_rs::trace;
    use serde_json::json;

    /// Non-document deserializers use the unchanged flat wire visitor.
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn node_id_token_preserves_ordinary_serde_wire() {
        let value =
            json!({"package":"example", "path":["decl", {"node":9}, {"operand":0}], "ordinal":0});
        let node: CheckedNodeId = serde_json::from_value(value.clone()).expect("flat node ID");
        assert!(matches!(
            node.path.as_slice(),
            [
                CheckedNodePathSegment::Name(_),
                CheckedNodePathSegment::Index(9),
                CheckedNodePathSegment::Operand(0)
            ]
        ));
        assert_eq!(serde_json::to_value(&node).expect("encode"), value);
        let text = serde_json::to_string(&value).expect("JSON");
        assert_eq!(
            serde_json::from_str::<CheckedNodeId>(&text).expect("text decode"),
            node
        );
        for path in [
            json!([{"node":-1}]),
            json!([{"unknown":0}]),
            json!([{"node":1,"operand":0}]),
            json!([{"node":{"package":"example","path":["nested"],"ordinal":0}}]),
        ] {
            assert!(serde_json::from_value::<CheckedNodeId>(
                json!({"package":"example", "path":path, "ordinal":0})
            )
            .is_err());
        }
        let unchecked: CheckedNodeId =
            serde_json::from_value(json!({"package":"", "path":[], "ordinal":0}))
                .expect("ordinary serde does not perform the later well-formedness check");
        assert!(!unchecked.is_well_formed());
    }
}

#[cfg(test)]
mod node_id_drop_storage_tests {
    use super::{CheckedNodeId, CheckedNodePathSegment as Segment};
    use ix_trace_rs::trace;
    use std::sync::Arc;

    fn named(name: &str) -> CheckedNodeId {
        CheckedNodeId {
            package: "drop".into(),
            path: vec![Segment::Name(name.into())],
            ordinal: 0,
        }
    }
    fn receiver() -> CheckedNodeId {
        let declaration = CheckedNodeId {
            package: "drop".into(),
            path: vec![
                Segment::Name("model".into()),
                Segment::Name("object_type".into()),
                Segment::Name("Widget".into()),
            ],
            ordinal: 0,
        };
        CheckedNodeId {
            package: "drop".into(),
            path: vec![
                Segment::Name("composite_type".into()),
                Segment::Name("reference".into()),
                Segment::Node(Arc::new(declaration)),
            ],
            ordinal: 0,
        }
    }
    fn chain(
        depth: usize,
        retain_weak: bool,
    ) -> (CheckedNodeId, Vec<std::sync::Weak<CheckedNodeId>>) {
        let mut root = named("leaf");
        let mut weak = Vec::new();
        for _ in 0..depth {
            let child = Arc::new(root);
            if retain_weak {
                weak.push(Arc::downgrade(&child));
            }
            root = CheckedNodeId {
                package: "drop".into(),
                path: vec![
                    Segment::Name("outer".into()),
                    Segment::Node(child),
                    Segment::Name("tail".into()),
                ],
                ordinal: 0,
            };
        }
        (root, weak)
    }
    fn assert_free_drop(root: CheckedNodeId) {
        let measured = allocation_counter::measure(|| drop(root));
        assert_eq!(measured.bytes_total, 0, "destruction requests no storage");
        assert_eq!(measured.count_total, 0);
    }

    /// Reader-created structural operands use Arc::new and never create Weak.
    /// The produced IDs are destroyed inside the measured interval.
    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn reader_node_ids_drop_without_allocating_for_nested_sibling_and_shared_paths() {
        assert_free_drop(receiver());
        let shared = Arc::new(receiver());
        let root = CheckedNodeId {
            package: "drop".into(),
            path: vec![
                Segment::Node(Arc::new(receiver())),
                Segment::Name("between".into()),
                Segment::Node(Arc::clone(&shared)),
                Segment::Node(Arc::clone(&shared)),
                Segment::Node(Arc::new(receiver())),
            ],
            ordinal: 0,
        };
        assert_free_drop(root);
        assert_eq!(Arc::strong_count(&shared), 1);
        assert_free_drop(Arc::try_unwrap(shared).expect("last strong owner"));
    }

    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn deep_reader_paths_drop_without_heap_or_call_stack_growth() {
        let (root, _) = chain(100_000, false);
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(move || assert_free_drop(root))
            .expect("small-stack thread")
            .join()
            .expect("iterative drop");
    }

    /// Weak is a public Arc ownership case, outside the strict reader. Its
    /// pre-existing iterative fallback keeps weak observers safe and expires
    /// every observer when the last strong root is destroyed.
    #[test]
    fn weak_observers_preserve_last_owner_destruction_and_deep_stack_safety() {
        let (root, weak) = chain(10_000, true);
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(move || {
                drop(root);
                assert!(weak.iter().all(|observer| observer.upgrade().is_none()));
            })
            .expect("small-stack thread")
            .join()
            .expect("iterative weak drop");
    }
}

#[cfg(test)]
mod dependency_segment_tests {
    use super::{segment_order, CheckedNodeId, CheckedNodePathSegment as Segment};
    use serde_json::{json, Value};
    use std::cmp::Ordering;

    const BOUND: u64 = 9_007_199_254_740_991;

    fn dependency(package: &str, node: u64) -> Segment {
        Segment::Dependency {
            package: package.into(),
            node,
        }
    }

    fn id_with(segment: Segment) -> CheckedNodeId {
        CheckedNodeId {
            package: "importer".into(),
            path: vec![Segment::Name("clause".into()), segment],
            ordinal: 3,
        }
    }

    fn wire(segment: &Value) -> Value {
        json!({"package": "importer", "path": ["clause", segment], "ordinal": 3})
    }

    #[test]
    fn dependency_segment_round_trips_with_node_before_package() {
        let id = id_with(dependency("dep/pkg", 42));
        let value = serde_json::to_value(&id).expect("serialize");
        assert_eq!(value, wire(&json!({"node": 42, "package": "dep/pkg"})));
        let text = serde_json::to_string(&id).expect("serialize text");
        assert!(
            text.contains(r#"{"node":42,"package":"dep/pkg"}"#),
            "members are written in encode order: {text}"
        );
        let read: CheckedNodeId = serde_json::from_str(&text).expect("deserialize");
        assert_eq!(read, id);
        assert_eq!(read.path[1], dependency("dep/pkg", 42));
    }

    #[test]
    fn dependency_segment_reads_both_member_orders() {
        for text in [
            r#"{"package":"importer","path":["clause",{"package":"dep","node":7}],"ordinal":3}"#,
            r#"{"package":"importer","path":["clause",{"node":7,"package":"dep"}],"ordinal":3}"#,
        ] {
            let read: CheckedNodeId = serde_json::from_str(text).expect(text);
            assert_eq!(read.path[1], dependency("dep", 7), "{text}");
        }
    }

    #[test]
    fn dependency_segment_refuses_an_extra_member_in_either_order() {
        for segment in [
            r#"{"package":"dep","node":7,"extra":1}"#,
            r#"{"node":7,"package":"dep","extra":1}"#,
            r#"{"package":"dep","extra":1,"node":7}"#,
        ] {
            let text =
                format!(r#"{{"package":"importer","path":["clause",{segment}],"ordinal":3}}"#);
            let error = serde_json::from_str::<CheckedNodeId>(&text)
                .expect_err(segment)
                .to_string();
            assert!(error.contains("unknown field"), "{segment}: {error}");
            assert!(error.contains("extra"), "{segment}: {error}");
        }
    }

    #[test]
    fn dependency_segment_node_is_bounded_by_the_i_json_maximum() {
        for member in [
            format!(r#"{{"package":"dep","node":{}}}"#, BOUND + 1),
            format!(r#"{{"node":{},"package":"dep"}}"#, BOUND + 1),
        ] {
            let text =
                format!(r#"{{"package":"importer","path":["clause",{member}],"ordinal":3}}"#);
            let error = serde_json::from_str::<CheckedNodeId>(&text)
                .expect_err(&member)
                .to_string();
            assert!(error.contains("I-JSON bound"), "{member}: {error}");
        }
        for member in [
            format!(r#"{{"package":"dep","node":{BOUND}}}"#),
            format!(r#"{{"node":{BOUND},"package":"dep"}}"#),
        ] {
            let text =
                format!(r#"{{"package":"importer","path":["clause",{member}],"ordinal":3}}"#);
            let read: CheckedNodeId = serde_json::from_str(&text).expect(&member);
            assert_eq!(read.path[1], dependency("dep", BOUND));
            assert!(read.is_well_formed());
        }
    }

    #[test]
    fn dependency_segment_with_an_empty_package_is_not_well_formed() {
        let value = wire(&json!({"node": 1, "package": ""}));
        let read = serde_json::from_value::<CheckedNodeId>(value.clone())
            .expect("empty package still reads");
        assert_eq!(read.path[1], dependency("", 1));
        assert!(!read.is_well_formed());
        assert!(CheckedNodeId::from_value(&value).is_none());
        let named = wire(&json!({"node": 1, "package": "dep"}));
        assert!(CheckedNodeId::from_value(&named).is_some());
    }

    #[test]
    fn dependency_segment_ranks_after_name_index_and_operand_before_node() {
        let nested = Segment::Node(std::sync::Arc::new(id_with(Segment::Index(0))));
        let ascending = [
            Segment::Name("zzz".into()),
            Segment::Index(BOUND),
            Segment::Operand(BOUND),
            dependency("", 0),
            nested,
        ];
        for pair in ascending.windows(2) {
            assert_eq!(
                segment_order(&pair[0], &pair[1]),
                Ordering::Less,
                "{pair:?}"
            );
            assert_eq!(
                segment_order(&pair[1], &pair[0]),
                Ordering::Greater,
                "{pair:?}"
            );
        }
        // Two positions order by package, then node.
        assert_eq!(
            segment_order(&dependency("a", 9), &dependency("b", 1)),
            Ordering::Less
        );
        assert_eq!(
            segment_order(&dependency("a", 1), &dependency("a", 2)),
            Ordering::Less
        );
        assert_eq!(
            segment_order(&dependency("a", 2), &dependency("a", 2)),
            Ordering::Equal
        );
        // The ID order follows the segment order.
        assert!(id_with(Segment::Operand(0)) < id_with(dependency("a", 0)));
        assert!(
            id_with(dependency("a", 0))
                < id_with(Segment::Node(std::sync::Arc::new(id_with(Segment::Index(
                    0
                )))))
        );
    }

    #[test]
    fn foreign_key_lookup_reads_dependency_positions_as_held_indexes() {
        use super::{ForeignNodeKey, NodeKeyProbe};
        use std::collections::BTreeMap;
        let held = |index: u64| id_with(Segment::Index(index));
        let map: BTreeMap<CheckedNodeId, usize> = (0..5)
            .map(|index| (held(index), index as usize + 10))
            .collect();
        let by_ref: BTreeMap<&CheckedNodeId, usize> =
            map.iter().map(|(key, at)| (key, *at)).collect();
        for index in 0..5_u64 {
            let named = id_with(dependency("dep", index));
            let key = ForeignNodeKey::new(&named, "dep");
            assert_eq!(
                map.get(&key as &dyn NodeKeyProbe),
                Some(&(index as usize + 10))
            );
            assert_eq!(
                by_ref.get(&key as &dyn NodeKeyProbe),
                Some(&(index as usize + 10))
            );
        }
        let past = id_with(dependency("dep", 5));
        assert_eq!(
            map.get(&ForeignNodeKey::new(&past, "dep") as &dyn NodeKeyProbe),
            None
        );
        let other = id_with(dependency("dep", 1));
        assert_eq!(
            map.get(&ForeignNodeKey::new(&other, "else") as &dyn NodeKeyProbe),
            None
        );
        // A key read without a dependency is the plain lookup.
        let plain = held(2);
        assert_eq!(map.get(&plain as &dyn NodeKeyProbe), Some(&12));
    }
}

#[cfg(test)]
mod structural_rank_order_tests {
    use super::{segment_order, CheckedNodeId, CheckedNodePathSegment, NodeKeyProbe};
    use filament_exact::NodeRankTable;
    use ix_trace_rs::trace;
    use std::cmp::Ordering;
    use std::sync::Arc;

    /// One segment of each kind, two members apart where a kind has members.
    fn one_of_each_kind(operand: &Arc<CheckedNodeId>) -> Vec<CheckedNodePathSegment> {
        vec![
            CheckedNodePathSegment::Name("a".into()),
            CheckedNodePathSegment::Name("b".into()),
            CheckedNodePathSegment::Index(0),
            CheckedNodePathSegment::Index(2),
            CheckedNodePathSegment::Operand(0),
            CheckedNodePathSegment::Operand(2),
            CheckedNodePathSegment::Dependency {
                package: "d".into(),
                node: 0,
            },
            CheckedNodePathSegment::Dependency {
                package: "d".into(),
                node: 2,
            },
            CheckedNodePathSegment::Dependency {
                package: "e".into(),
                node: 0,
            },
            CheckedNodePathSegment::Node(Arc::clone(operand)),
        ]
    }

    fn flat(name: &str) -> Arc<CheckedNodeId> {
        Arc::new(CheckedNodeId {
            package: "p".into(),
            path: vec![CheckedNodePathSegment::Name(name.into())],
            ordinal: 0,
        })
    }

    /// A segment's `Ord` is the FR-322 segment order over every pair of
    /// kinds and members: names, index segments, operand slots, dependency
    /// positions, then nested keys by `CheckedNodeId` order.
    #[test]
    #[trace("TC-472", "FR-038-AC-673")]
    fn segment_ord_follows_segment_order_over_all_kind_pairs() {
        let operand = flat("x");
        let segments = one_of_each_kind(&operand);
        for left in &segments {
            for right in &segments {
                let expected = match (left, right) {
                    (CheckedNodePathSegment::Node(a), CheckedNodePathSegment::Node(b)) => a.cmp(b),
                    _ => segment_order(left, right),
                };
                assert_eq!(left.cmp(right), expected, "{left:?} against {right:?}");
                assert_eq!(left.partial_cmp(right), Some(expected));
                assert_eq!(left == right, expected == Ordering::Equal);
            }
        }
        // Listed in kind order, the segments are ascending.
        assert!(segments.windows(2).all(|pair| pair[0] < pair[1]));
        let (low, high) = (flat("x"), flat("y"));
        assert!(
            CheckedNodePathSegment::Node(Arc::clone(&low))
                < CheckedNodePathSegment::Node(Arc::clone(&high))
        );
    }

    /// A small deterministic generator (a linear congruential sequence).
    struct Sequence(u64);

    impl Sequence {
        fn below(&mut self, bound: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % bound
        }
    }

    /// An independently built copy of `id`: equal, sharing no storage.
    fn rebuilt(id: &CheckedNodeId) -> Arc<CheckedNodeId> {
        let path = id
            .path
            .iter()
            .map(|segment| match segment {
                CheckedNodePathSegment::Node(operand) => {
                    CheckedNodePathSegment::Node(rebuilt(operand))
                }
                other => other.clone(),
            })
            .collect();
        Arc::new(CheckedNodeId {
            package: id.package.clone(),
            path,
            ordinal: id.ordinal,
        })
    }

    /// Keys over all five segment kinds, with operands shared between keys,
    /// independently rebuilt operands and chains a few levels deep.
    fn corpus(seed: u64) -> Vec<Arc<CheckedNodeId>> {
        let mut sequence = Sequence(seed);
        let mut keys: Vec<Arc<CheckedNodeId>> = Vec::new();
        for _ in 0..160 {
            let length = 1 + sequence.below(3);
            let mut path = Vec::new();
            for _ in 0..length {
                let segment = match sequence.below(6) {
                    0 => CheckedNodePathSegment::Name(
                        ["a", "b", "ab"][sequence.below(3) as usize].into(),
                    ),
                    1 => CheckedNodePathSegment::Index(sequence.below(3)),
                    2 => CheckedNodePathSegment::Operand(sequence.below(3)),
                    3 => CheckedNodePathSegment::Dependency {
                        package: ["d", "e"][sequence.below(2) as usize].into(),
                        node: sequence.below(3),
                    },
                    _ if keys.is_empty() => CheckedNodePathSegment::Name("a".into()),
                    choice => {
                        // Lean towards recent keys, so chains grow deeper.
                        let back = sequence.below(keys.len().min(8) as u64) as usize;
                        let operand = &keys[keys.len() - 1 - back];
                        if choice == 4 {
                            CheckedNodePathSegment::Node(Arc::clone(operand))
                        } else {
                            CheckedNodePathSegment::Node(rebuilt(operand))
                        }
                    }
                };
                path.push(segment);
            }
            keys.push(Arc::new(CheckedNodeId {
                package: ["p", "q"][sequence.below(2) as usize].into(),
                path,
                ordinal: sequence.below(2),
            }));
            if sequence.below(4) == 0 {
                let copy = rebuilt(keys.last().expect("a key was pushed"));
                keys.push(copy);
            }
        }
        keys
    }

    /// The shared rank table orders checked node IDs as every structural
    /// comparator that stays: `CheckedNodeId`'s `Ord`, the lookup order of a
    /// probe with no foreign package, and on single-segment IDs the segment
    /// `Ord`; equal ranks exactly for equal IDs.
    #[test]
    #[trace("TC-472", "FR-038-AC-673")]
    fn shared_ranks_agree_with_every_structural_comparator() {
        for seed in [1, 7, 42] {
            let keys = corpus(seed);
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let storage = filament_exact::StorageBudget::new(
                filament_exact::StorageClass::Workspace,
                u64::MAX,
            );
            let table = NodeRankTable::build_bounded(
                keys.iter().map(|key| &**key),
                keys.len(),
                &bounds,
                &storage,
            )
            .expect("the table builds");
            let ranks: Vec<usize> = keys
                .iter()
                .map(|key| table.rank_index(key).expect("a listed key is ranked"))
                .collect();
            for (a, left) in keys.iter().enumerate() {
                for (b, right) in keys.iter().enumerate() {
                    let by_rank = ranks[a].cmp(&ranks[b]);
                    assert_eq!(
                        by_rank,
                        left.cmp(right),
                        "seed {seed}: {left:?} against {right:?}"
                    );
                    let probe: (&dyn NodeKeyProbe, &dyn NodeKeyProbe) = (&**left, &**right);
                    assert_eq!(by_rank, probe.0.cmp(probe.1));
                    assert_eq!(by_rank == Ordering::Equal, left == right);
                }
            }
        }
        let operand = flat("x");
        let singles: Vec<Arc<CheckedNodeId>> = one_of_each_kind(&operand)
            .into_iter()
            .map(|segment| {
                Arc::new(CheckedNodeId {
                    package: "p".into(),
                    path: vec![segment],
                    ordinal: 0,
                })
            })
            .collect();
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
        let table = NodeRankTable::build_bounded(
            singles.iter().map(|key| &**key),
            singles.len() + 1,
            &bounds,
            &storage,
        )
        .expect("the table builds");
        for left in &singles {
            for right in &singles {
                assert_eq!(
                    table.rank_index(left).cmp(&table.rank_index(right)),
                    left.path[0].cmp(&right.path[0])
                );
            }
        }
    }
}
