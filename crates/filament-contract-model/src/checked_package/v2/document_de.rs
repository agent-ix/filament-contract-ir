// SPDX-License-Identifier: AGPL-3.0-or-later
//! A `serde` deserializer over a shared `filament_canonical::Document`, charging
//! the budget for the heap each decoded string and sequence requests.
//!
//! This is the closed wire's typed decode: the reader's document is decoded in
//! place, with no `serde_json` parser, `Value` or `RawValue`. A JSON value the
//! wire carries opaquely (a node body, a diagnostic detail) is handed out as
//! a [`CheckedJson`] handle into the same document.
//!
//! Implements: FR-038 "Budget-charged strict read", stage `WireDecode`.

use super::checked_json::{CheckedJson, CHECKED_JSON_TOKEN, ROOT_BODY_TOKEN};
use super::native_join_budget::{NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource};
use super::PackageReadStage;
use crate::checked_package::shared::CheckedNodeId;
use crate::checked_package::shared::CheckedOperandEntry;
use crate::checked_package::shared::{push_index, push_key, JsonPointer};
use filament_canonical::{Document, Items, Members, Node, NodeRef};
use ix_trace_rs::implements;
use serde::de::{
    self, DeserializeSeed, EnumAccess, IntoDeserializer, MapAccess, SeqAccess, VariantAccess,
    Visitor,
};
use serde::Deserialize;
use std::cell::{Cell, RefCell};
use std::sync::Arc;

/// Closed schema failures and reservation denials own no message allocation.
#[derive(Clone, Copy, Debug)]
pub(in crate::checked_package) enum Error {
    Denied,
    Invalid,
    UnknownMember,
    MissingMember(&'static str),
}
impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Denied => "the read-storage budget refused a request",
            Self::Invalid => "the document value does not match its closed schema",
            Self::UnknownMember => "the closed schema has an unknown member",
            Self::MissingMember(_) => "the closed schema is missing a required member",
        })
    }
}
impl std::error::Error for Error {}
impl de::Error for Error {
    fn custom<T: std::fmt::Display>(_message: T) -> Self {
        Self::Invalid
    }
    fn unknown_field(_field: &str, _expected: &'static [&'static str]) -> Self {
        Self::UnknownMember
    }
    fn missing_field(field: &'static str) -> Self {
        Self::MissingMember(field)
    }
}

/// The name under which the wire's node-id member is decoded whole.
pub(in crate::checked_package) const NODE_ID_TOKEN: &str = "$filament::NodeId";

thread_local! {
    static NODE_ID: RefCell<Option<CheckedNodeId>> = const { RefCell::new(None) };
}

/// The id the deserializer just decoded for the `Deserialize` call it is
/// answering on this thread.
pub(in crate::checked_package) fn take_node_id() -> Option<CheckedNodeId> {
    NODE_ID.with(|slot| slot.borrow_mut().take())
}

/// The name under which a shared string announces its one allocation.
pub(in crate::checked_package) const ARC_STR_TOKEN: &str = "$filament::ArcStr";

thread_local! {
    static ARC_STR: RefCell<Option<Arc<str>>> = const { RefCell::new(None) };
}

/// The shared block the deserializer just handed to the `Deserialize` call it
/// is answering on this thread.
pub(in crate::checked_package) fn take_arc_str() -> Option<Arc<str>> {
    ARC_STR.with(|slot| slot.borrow_mut().take())
}

/// The name under which a boxed value announces its allocation.
const BOX_TOKEN: &str = "$filament::Box";

/// The name under which an exact vector announces its allocation.
const SEQUENCE_TOKEN: &str = "$filament::Sequence";

/// A closed internally tagged record decoded without serde content buffering.
pub(in crate::checked_package) const CLOSED_ENUM_TOKEN: &str = "$filament::ClosedEnum";

pub(super) const DOMAIN_KEY_TOKEN: &str = "$filament::DomainKey";
pub(super) const REQUIREMENT_EXTENT_TOKEN: &str = "$filament::RequirementExtent";

thread_local! {
    static BOX_BYTES: Cell<usize> = const { Cell::new(0) };
    static ELEMENT_BYTES: Cell<usize> = const { Cell::new(0) };
}

/// A `Vec` reserved once, at the exact element count the document holds.
///
/// The document deserializer reports the array's length, so the vector is
/// allocated at that capacity before any element is decoded and never grows.
/// Any other deserializer gets the same decode through the iterated elements.
pub(in crate::checked_package) fn exact_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: de::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    struct Exact<T>(std::marker::PhantomData<T>);
    impl<'de, T: serde::Deserialize<'de>> Visitor<'de> for Exact<T> {
        type Value = Vec<T>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a sequence")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            let mut elements = Vec::with_capacity(seq.size_hint().unwrap_or(0));
            while let Some(element) = seq.next_element()? {
                elements.push(element);
            }
            Ok(elements)
        }

        // The document deserializer charges the whole vector, then hands the
        // sequence on; any other deserializer passes straight through.
        fn visit_newtype_struct<D2: de::Deserializer<'de>>(
            self,
            inner: D2,
        ) -> Result<Vec<T>, D2::Error> {
            inner.deserialize_seq(self)
        }
    }
    ELEMENT_BYTES.with(|bytes| bytes.set(std::mem::size_of::<T>()));
    deserializer.deserialize_newtype_struct(SEQUENCE_TOKEN, Exact(std::marker::PhantomData))
}

/// The graph's operand rows: an exact vector of exact rows, so neither level
/// grows by doubling.
pub(in crate::checked_package) fn exact_rows<'de, D>(
    deserializer: D,
) -> Result<Vec<Vec<CheckedOperandEntry>>, D::Error>
where
    D: de::Deserializer<'de>,
{
    struct RowSeed;
    impl<'de> de::DeserializeSeed<'de> for RowSeed {
        type Value = Vec<CheckedOperandEntry>;
        fn deserialize<D: de::Deserializer<'de>>(
            self,
            deserializer: D,
        ) -> Result<Self::Value, D::Error> {
            exact_vec(deserializer)
        }
    }
    struct Rows;
    impl<'de> Visitor<'de> for Rows {
        type Value = Vec<Vec<CheckedOperandEntry>>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("operand rows")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Self::Value, A::Error> {
            let mut rows = Vec::with_capacity(sequence.size_hint().unwrap_or(0));
            while let Some(row) = sequence.next_element_seed(RowSeed)? {
                rows.push(row);
            }
            Ok(rows)
        }
        fn visit_newtype_struct<D: de::Deserializer<'de>>(
            self,
            inner: D,
        ) -> Result<Self::Value, D::Error> {
            inner.deserialize_seq(self)
        }
    }
    ELEMENT_BYTES.with(|bytes| bytes.set(std::mem::size_of::<Vec<CheckedOperandEntry>>()));
    deserializer.deserialize_newtype_struct(SEQUENCE_TOKEN, Rows)
}

/// [`exact_vec`] for an optional member: absent stays `None`.
pub(in crate::checked_package) fn exact_optional_vec<'de, D, T>(
    deserializer: D,
) -> Result<Option<Vec<T>>, D::Error>
where
    D: de::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    struct Wrapped<T>(Vec<T>);
    impl<'de, T: serde::Deserialize<'de>> serde::Deserialize<'de> for Wrapped<T> {
        fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            exact_vec(deserializer).map(Self)
        }
    }
    Option::<Wrapped<T>>::deserialize(deserializer).map(|rows| rows.map(|rows| rows.0))
}

/// Decodes an optional-on-the-wire array whose member may be absent but may
/// not be explicitly null. The containing field supplies `default` for the
/// absent case; invoking this function means an array is required.
pub(in crate::checked_package) fn exact_nonnull_optional_vec<'de, D, T>(
    deserializer: D,
) -> Result<Option<Vec<T>>, D::Error>
where
    D: de::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    exact_vec(deserializer).map(Some)
}

/// An explicit `null` is a value and an absent member stays a schema refusal;
/// a present value is boxed after the box's allocation is charged.
pub(in crate::checked_package) fn charged_nullable_box<'de, D, T>(
    deserializer: D,
) -> Result<Option<Box<T>>, D::Error>
where
    D: de::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    struct Charged<T>(Box<T>);
    impl<'de, T: serde::Deserialize<'de>> serde::Deserialize<'de> for Charged<T> {
        fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct Held<T>(std::marker::PhantomData<T>);
            impl<'de, T: serde::Deserialize<'de>> Visitor<'de> for Held<T> {
                type Value = Charged<T>;

                fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    formatter.write_str("a boxed value")
                }

                fn visit_newtype_struct<D2: de::Deserializer<'de>>(
                    self,
                    inner: D2,
                ) -> Result<Charged<T>, D2::Error> {
                    T::deserialize(inner).map(|value| Charged(Box::new(value)))
                }
            }
            BOX_BYTES.with(|bytes| bytes.set(std::mem::size_of::<T>()));
            deserializer.deserialize_newtype_struct(BOX_TOKEN, Held(std::marker::PhantomData))
        }
    }
    Option::<Charged<T>>::deserialize(deserializer).map(|boxed| boxed.map(|boxed| boxed.0))
}

/// How many path segments the decode tracks for its locus. The closed wire is
/// shallower than this; a deeper position keeps its enclosing locus.
pub(super) const TRACKED_DEPTH: usize = 12;

#[derive(Clone, Copy)]
enum Segment<'d> {
    Key(&'d str),
    Index(usize),
}

/// The wire paths (arrays and members, without indices) whose decoded
/// containers name their static `form` in the stage table.
const FORMS: &[(&[&str], &str)] = &[
    (&["name"], "name"),
    (&["contract_version"], "contract_version"),
    (&["lock", "sources"], "lock.sources"),
    (
        &["lock", "dependency_selections"],
        "lock.dependency_selections",
    ),
    (
        &["lock", "definition_selections"],
        "lock.definition_selections",
    ),
    (&["lock", "profile_selections"], "lock.profile_selections"),
    (&["lock", "required_features"], "lock.required_features"),
    (
        &["lock", "refinement_internals"],
        "lock.refinement_internals",
    ),
    (
        &["lock", "dependency_clock_selections"],
        "lock.dependency_clock_selections",
    ),
    (&["semantic_graph", "nodes"], "semantic_graph.nodes"),
    (
        &["semantic_graph", "operand_rows"],
        "semantic_graph.operand_rows",
    ),
    (&["source_map"], "source_map"),
    (&["capability_report"], "capability_report"),
    (&["diagnostics", "entries"], "diagnostics.entries"),
    (&["refinement_step_rows"], "refinement_step_rows"),
    (&["checked_term_data"], "checked_term_data"),
    (&["temporal_bindings"], "temporal_bindings"),
    (&["temporal_clause_names"], "temporal_clause_names"),
    (&["claim_names"], "claim_names"),
    (
        &["protocol_correlation_occurrences"],
        "protocol_correlation_occurrences",
    ),
    (
        &["protocol_requirement_occurrences"],
        "protocol_requirement_occurrences",
    ),
    (&["schedulability_claims"], "schedulability_claims"),
    (&["operation_effects"], "operation_effects"),
    (&["operation_bodies"], "operation_bodies"),
    (&["type_invariant_forms"], "type_invariant_forms"),
];

/// What a decode shares: the retained document, the budget and the position.
pub(in crate::checked_package) struct DecodeContext<'d> {
    document: &'d Arc<Document>,
    budget: RefCell<NativeJoinBudget>,
    denied: Cell<bool>,
    denied_at: RefCell<Option<([Option<Segment<'d>>; TRACKED_DEPTH], usize)>>,
    schema_at: RefCell<Option<([Option<Segment<'d>>; TRACKED_DEPTH], usize)>>,
    schema_error: Cell<Option<Error>>,
    path: RefCell<([Option<Segment<'d>>; TRACKED_DEPTH], usize)>,
    /// A locus every charge is made at, for a decode of one term below the
    /// wire's root rather than of the wire itself.
    fixed_locus: Option<NativeJoinLocus>,
    /// The operand row of the node whose body is decoded: an operand slot
    /// `{"operand": k}` in a node ID's path reads as `{"node": row[k]}`, the
    /// form the reader's resolved wire gives it.
    operand_row: Option<&'d [CheckedOperandEntry]>,
}

impl<'d> DecodeContext<'d> {
    /// A decode over `document`, charging the budget it takes from `budget`
    /// (left as an empty placeholder until [`Self::finish`] hands it back).
    pub(in crate::checked_package) fn new(
        document: &'d Arc<Document>,
        budget: &mut NativeJoinBudget,
    ) -> Self {
        Self {
            document,
            budget: RefCell::new(std::mem::replace(budget, NativeJoinBudget::new(0, 0))),
            denied: Cell::new(false),
            denied_at: RefCell::new(None),
            schema_at: RefCell::new(None),
            schema_error: Cell::new(None),
            path: RefCell::new(([None; TRACKED_DEPTH], 0)),
            fixed_locus: None,
            operand_row: None,
        }
    }

    /// Reads operand slots through `row` (see the field).
    pub(in crate::checked_package) fn with_operand_row(
        mut self,
        row: &'d [CheckedOperandEntry],
    ) -> Self {
        self.operand_row = Some(row);
        self
    }

    /// [`Self::new`] for a decode whose every charge is made at `locus`.
    pub(in crate::checked_package) fn at_locus(
        document: &'d Arc<Document>,
        budget: &mut NativeJoinBudget,
        locus: NativeJoinLocus,
    ) -> Self {
        Self {
            fixed_locus: Some(locus),
            ..Self::new(document, budget)
        }
    }

    /// The deserializer for the document value `node`.
    pub(in crate::checked_package) fn value_at(&self, node: NodeRef<'d>) -> ValueDe<'_, 'd> {
        ValueDe {
            node,
            context: self,
            slots: false,
            prepaid: false,
        }
    }

    /// A value of this context's document, addressed by an already retained handle.
    pub(in crate::checked_package) fn value_by_id(
        &self,
        id: filament_canonical::NodeId,
    ) -> Option<ValueDe<'_, 'd>> {
        self.document.node(id).map(|node| self.value_at(node))
    }

    /// Charges `bytes` of heap the caller is about to request, at the
    /// decode's locus.
    pub(in crate::checked_package) fn charge_bytes(&self, bytes: usize) -> bool {
        self.charge(bytes).is_ok()
    }

    /// Returns the budget, with every admitted charge, to its owner.
    pub(in crate::checked_package) fn finish(self) -> NativeJoinBudget {
        self.budget.into_inner()
    }

    fn record_error(&self, error: &Error) {
        if matches!(error, Error::Denied) || self.schema_error.get().is_some() {
            return;
        }
        self.schema_error.set(Some(*error));
        *self.schema_at.borrow_mut() = Some(*self.path.borrow());
    }

    /// The default policy preserves the decoder's first code and path.
    #[cfg(test)]
    pub(in crate::checked_package) fn materialize_schema_failure(
        code: crate::checked_package::shared::CheckedPackageRefusalCode,
        steps: &[crate::checked_package::common::Step<'_>],
        meter: &mut super::WorkMeter,
    ) -> crate::checked_package::common::ValidationFailure {
        use super::stage_storage::{self, Path, Refusal, Site};
        use crate::checked_package::common::{Step, Trail};
        let index = steps
            .iter()
            .filter_map(|step| match step {
                Step::Index(index) => Some(*index),
                _ => None,
            })
            .next_back()
            .unwrap_or(0);
        stage_storage::refuse(
            meter,
            &Site::new(
                super::PackageReadStage::WireDecode,
                index,
                "wire",
                Path::root(),
            ),
            Refusal::new(code, Trail::Base(steps)),
        )
    }

    /// Materialize the first closed-schema fault after its diagnostic is paid.
    #[implements("FR-038-AC-677", "FSpec-FR-322-AC-665")]
    #[implements("FSpec-FR-322-AC-668")]
    pub(in crate::checked_package) fn schema_failure_with_classifier(
        &self,
        classify: impl FnOnce(
            crate::checked_package::shared::CheckedPackageRefusalCode,
            &[crate::checked_package::common::Step<'d>],
            &mut super::WorkMeter,
        ) -> crate::checked_package::common::ValidationFailure,
    ) -> crate::checked_package::common::ValidationFailure {
        use crate::checked_package::common::Step;
        use crate::checked_package::shared::CheckedPackageRefusalCode;
        let (snapshot, count) = self
            .schema_at
            .borrow()
            .as_ref()
            .copied()
            .unwrap_or(([None; TRACKED_DEPTH], 0));
        let mut steps = [Step::Index(0); TRACKED_DEPTH];
        let mut length = 0;
        for segment in snapshot.iter().take(count).flatten() {
            steps[length] = match segment {
                Segment::Key(key) => Step::Key(key),
                Segment::Index(i) => Step::Index(*i),
            };
            length += 1;
        }
        // The shared Deserialize type supplies the missing member. Preserve
        // this exact interval-member locus without a second schema walker.
        if matches!(
            &steps[..length],
            [
                Step::Key("source_map"),
                Step::Index(_),
                Step::Key("temporal_intervals"),
                ..
            ]
        ) && length < steps.len()
        {
            if let Some(Error::MissingMember(field)) = self.schema_error.get() {
                steps[length] = Step::Key(field);
                length += 1;
            }
        }
        let row_profile = matches!(
            &steps[..length],
            [
                Step::Key("temporal_bindings"),
                Step::Index(_),
                Step::Key("temporal_profile")
            ]
        );
        let code = if row_profile {
            // The governing reference belongs only to the control body. Its
            // copy changes the closed row shape, whose locus is the row.
            length -= 1;
            CheckedPackageRefusalCode::MalformedWire
        } else if matches!(self.schema_error.get(), Some(Error::UnknownMember)) {
            CheckedPackageRefusalCode::UnknownMember
        } else {
            CheckedPackageRefusalCode::MalformedWire
        };
        let mut budget = self.budget.borrow_mut();
        let mut meter = super::WorkMeter::over(&mut budget);
        classify(code, &steps[..length], &mut meter)
    }

    /// The pointer of the value being decoded when the budget refused.
    pub(in crate::checked_package) fn denied_at(&self) -> Option<JsonPointer> {
        let (steps, count) = self.denied_at.borrow().as_ref().copied()?;
        let mut length = 0_usize;
        for step in steps.iter().take(count).flatten() {
            let bytes = match step {
                Segment::Key(key) => key.chars().fold(1_usize, |length, character| {
                    length.saturating_add(match character {
                        '~' | '/' => 2,
                        other => other.len_utf8(),
                    })
                }),
                Segment::Index(index) => {
                    let mut value = *index;
                    let mut digits = 1;
                    while value >= 10 {
                        value /= 10;
                        digits += 1;
                    }
                    1 + digits
                }
            };
            length = length.saturating_add(bytes);
        }
        if !self.budget.borrow_mut().prepay_diagnostic(length as u128) {
            return None;
        }
        let mut text = String::with_capacity(length);
        for step in steps.iter().take(count).flatten() {
            match step {
                Segment::Key(key) => push_key(&mut text, key),
                Segment::Index(index) => push_index(&mut text, *index),
            }
        }
        Some(JsonPointer::from_escaped(text))
    }

    /// Whether the budget refused a charge during the decode.
    pub(in crate::checked_package) fn denied(&self) -> bool {
        self.denied.get()
    }

    /// The deserializer for the document's root.
    pub(in crate::checked_package) fn root(&self) -> ValueDe<'_, 'd> {
        ValueDe {
            node: self.document.root(),
            context: self,
            slots: false,
            prepaid: false,
        }
    }

    fn push(&self, segment: Segment<'d>) {
        let mut path = self.path.borrow_mut();
        let depth = path.1;
        if let Some(slot) = path.0.get_mut(depth) {
            *slot = Some(segment);
        }
        path.1 = depth.saturating_add(1);
    }

    fn pop(&self) {
        let mut path = self.path.borrow_mut();
        path.1 = path.1.saturating_sub(1);
    }

    /// The `WireDecode` locus of the value being decoded: the position in the
    /// innermost array holding it, and the dotted wire path of that array.
    fn locus(&self) -> NativeJoinLocus {
        if let Some(fixed) = self.fixed_locus {
            return fixed;
        }
        let path = self.path.borrow();
        let tracked = path.0.iter().take(path.1).flatten();
        let mut index = 0;
        let mut keys: [&str; TRACKED_DEPTH] = [""; TRACKED_DEPTH];
        let mut count = 0;
        for segment in tracked {
            match segment {
                Segment::Key(key) => {
                    if let Some(slot) = keys.get_mut(count) {
                        *slot = key;
                        count += 1;
                    }
                }
                Segment::Index(position) => index = *position,
            }
        }
        let wanted = keys.get(..count).unwrap_or_default();
        let form = FORMS
            .iter()
            .find(|(path, _)| *path == wanted)
            .map_or("wire", |(_, form)| *form);
        NativeJoinLocus {
            source: NativeJoinLocusSource::PackageRead(PackageReadStage::WireDecode, index),
            form,
        }
    }

    /// Charges `bytes` of heap the decode is about to request.
    fn charge(&self, bytes: usize) -> Result<(), Error> {
        self.charge_amount(bytes as u128)
    }

    fn charge_amount(&self, bytes: u128) -> Result<(), Error> {
        if bytes == 0 {
            return Ok(());
        }
        let locus = self.locus();
        let mut budget = self.budget.borrow_mut();
        budget.set_active_locus(Some(locus));
        let admitted = budget.charge_read_storage(bytes);
        budget.set_active_locus(None);
        if admitted {
            Ok(())
        } else {
            self.denied.set(true);
            self.denied_at
                .borrow_mut()
                .get_or_insert(*self.path.borrow());
            Err(Error::Denied)
        }
    }
}

/// Node-ID storage requests use the decode's actual stage, index and form.
struct NodeIdStorage<'c, 'd> {
    context: &'c DecodeContext<'d>,
}
impl super::read_charge::ReadStorage for NodeIdStorage<'_, '_> {
    #[implements("FSpec-FR-330-AC-17")]
    fn read_storage_consumed(&self) -> u64 {
        self.context.budget.borrow().read_storage_consumed()
    }

    fn known_name(&self, text: &str) -> Option<Arc<str>> {
        self.context.budget.borrow().known_name(text)
    }

    fn reserve(
        &mut self,
        bytes: u128,
        _site: super::read_charge::Site,
    ) -> Result<(), super::read_charge::Denied> {
        self.context
            .charge_amount(bytes)
            .map_err(|_| super::read_charge::Denied)
    }

    fn charge_work(
        &mut self,
        work: u64,
        site: super::read_charge::Site,
        at: &mut dyn FnMut() -> JsonPointer,
    ) -> Result<(), crate::checked_package::common::ValidationFailure> {
        let mut budget = self.context.budget.borrow_mut();
        let previous = budget.active_locus();
        budget.set_active_locus(Some(site.locus()));
        let admitted = budget.charge(
            super::native_join_budget::NativeJoinChargeKind::Work,
            u128::from(work),
        );
        budget.set_active_locus(previous);
        if admitted {
            Ok(())
        } else {
            Err(crate::checked_package::common::ValidationFailure::Budget(
                super::BudgetStop {
                    resource: super::PackageReadResource::Work,
                    amount: u128::from(work),
                    path: Some(at()),
                },
            ))
        }
    }

    fn denial(&self) -> crate::checked_package::common::ValidationFailure {
        super::budgeted_read::denial(&self.context.budget.borrow())
    }
}

/// One document value as a `serde` deserializer.
pub(in crate::checked_package) struct ValueDe<'c, 'd> {
    node: NodeRef<'d>,
    context: &'c DecodeContext<'d>,
    /// Whether this value is the `path` of a node ID, or a segment of one, in
    /// a decode that resolves operand slots through a row.
    slots: bool,
    /// The enclosing call already charged this sequence's elements.
    prepaid: bool,
}

impl<'c, 'd> ValueDe<'c, 'd> {
    fn child(&self, node: NodeRef<'d>) -> ValueDe<'c, 'd> {
        self.child_with(node, true)
    }

    fn child_with(&self, node: NodeRef<'d>, inherit_slots: bool) -> ValueDe<'c, 'd> {
        ValueDe {
            node,
            context: self.context,
            slots: self.slots && inherit_slots,
            prepaid: false,
        }
    }
}

impl<'de, 'c> de::Deserializer<'de> for ValueDe<'c, 'de> {
    type Error = Error;

    #[implements("FR-358-AC-12", "FR-358-AC-13")]
    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let context = self.context;
        let outcome = match self.node.node() {
            Node::Null => visitor.visit_unit(),
            Node::Bool(flag) => visitor.visit_bool(flag),
            Node::Number(number) => {
                let text = number.text();
                if let Ok(value) = text.parse::<u64>() {
                    visitor.visit_u64(value)
                } else if let Ok(value) = text.parse::<i64>() {
                    visitor.visit_i64(value)
                } else {
                    visitor.visit_f64(number.value())
                }
            }
            Node::String(text) => visitor.visit_borrowed_str(text),
            Node::Array(items) => {
                let count = items.len();
                visitor.visit_seq(Sequence {
                    items,
                    count,
                    position: 0,
                    charged: self.prepaid,
                    parent: self,
                })
            }
            Node::Object(members) => {
                if let (true, Some(row)) = (self.slots, self.context.operand_row) {
                    let mut only = members.clone();
                    if let (Some(("operand", slot)), None) = (only.next(), only.next()) {
                        let entry = match slot.node() {
                            Node::Number(number) => number
                                .text()
                                .parse::<u64>()
                                .ok()
                                .and_then(|slot| usize::try_from(slot).ok())
                                .and_then(|slot| row.get(slot)),
                            _ => None,
                        };
                        if let Some(entry) = entry {
                            return visitor.visit_map(ResolvedSlot {
                                entry,
                                context: self.context,
                                position: 0,
                                keyed: false,
                            });
                        }
                    }
                }
                let path_slots = self.context.operand_row.is_some()
                    && members.len() == 3
                    && ["package", "ordinal"]
                        .iter()
                        .all(|name| members.clone().any(|(member, _)| member == *name));
                visitor.visit_map(Mapping {
                    members,
                    value: None,
                    parent: self,
                    path_slots,
                    name: "",
                    skip_tag: None,
                })
            }
        };
        if let Err(error) = &outcome {
            context.record_error(error);
        }
        outcome
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.node.node() {
            Node::String(text) => {
                self.context.charge(text.len())?;
                visitor.visit_borrowed_str(text)
            }
            _ => self.deserialize_any(visitor),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.node.node() {
            Node::Null => visitor.visit_none(),
            _ => visitor.visit_some(self),
        }
    }

    #[ix_trace_rs::string_edge]
    #[implements("FR-358-AC-12", "FR-358-AC-13")]
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Error> {
        let tag_name = match name {
            CLOSED_ENUM_TOKEN => Some("kind"),
            DOMAIN_KEY_TOKEN => Some("type"),
            REQUIREMENT_EXTENT_TOKEN => Some("classification"),
            _ => None,
        };
        if let Some(tag_name) = tag_name {
            let node = super::TermNode::from_ref(self.node);
            let context = self.context;
            let tag_node = node.get(tag_name).ok_or(Error::Invalid)?;
            let Some(tag) = tag_node.as_str() else {
                if name != CLOSED_ENUM_TOKEN {
                    context.push(Segment::Key(tag_name));
                    context.record_error(&Error::Invalid);
                    context.pop();
                }
                return Err(Error::Invalid);
            };
            let original_path = *context.path.borrow();
            let previous_error = context.schema_error.get();
            let decoded = visitor.visit_enum(ClosedEnum {
                parent: self,
                tag,
                tag_name,
            });
            if name != CLOSED_ENUM_TOKEN {
                if let Err(error) = &decoded {
                    context.record_error(error);
                    // The original tagged decoder reported schema failures at
                    // the buffered enum, while resource denials keep their
                    // actual first unpaid request's locus.
                    let tag_failure = context.schema_at.borrow().as_ref().is_some_and(
                        |(path, count)| {
                            *count == original_path.1 + 1
                                && matches!(path.get(original_path.1), Some(Some(Segment::Key(key))) if *key == tag_name)
                        },
                    );
                    if !matches!(error, Error::Denied) && previous_error.is_none() && !tag_failure {
                        *context.schema_at.borrow_mut() = Some(original_path);
                    }
                }
            }
            return decoded;
        }
        if name == super::typed_terms::OPERATION_TOKEN {
            let context = self.context;
            let mut record = if super::typed_terms::CheckedApplicationOperationRecord::wire_shape(
                super::TermNode::from_ref(self.node),
            ) {
                super::typed_terms::CheckedApplicationOperationRecord::deserialize(self)?
            } else {
                super::typed_terms::CheckedApplicationOperationRecord::malformed(CheckedJson::new(
                    Arc::clone(context.document),
                    self.node.id(),
                ))
            };
            record.decode_member_ids(context)?;
            let point = if record.identity.as_deref() == Some("filament.op.state.clause") {
                record.member.as_ref().and_then(|member| {
                    let point = super::TermNode::of(member).get("execution_point")?;
                    super::typed_terms::point_from_node(point, context)
                })
            } else {
                None
            };
            if !context.charge_bytes(std::mem::size_of::<
                super::typed_terms::CheckedApplicationOperationRecord,
            >()) {
                return Err(Error::Denied);
            }
            super::typed_terms::CheckedApplicationOperation::offer(
                super::typed_terms::CheckedApplicationOperation::from_typed_record(record, point),
            );
            return visitor.visit_unit();
        }
        if name == ROOT_BODY_TOKEN {
            CheckedJson::offer_root_body(CheckedJson::root_body(
                Arc::clone(self.context.document),
                self.node.id(),
            ));
            return visitor.visit_unit();
        }
        if name == CHECKED_JSON_TOKEN {
            // The post-validation detachment pass replaces this temporary
            // source-document handle with compact subtree storage.
            CheckedJson::offer(CheckedJson::new(
                Arc::clone(self.context.document),
                self.node.id(),
            ));
            return visitor.visit_unit();
        }
        if name == SEQUENCE_TOKEN {
            if let Node::Array(items) = self.node.node() {
                let bytes = ELEMENT_BYTES.with(Cell::get).saturating_mul(items.len());
                self.context.charge(bytes)?;
            }
            return visitor.visit_newtype_struct(ValueDe {
                prepaid: true,
                ..self
            });
        }
        if name == ARC_STR_TOKEN {
            if let Node::String(text) = self.node.node() {
                let shared = self.context.budget.borrow().known_name(text);
                if let Some(shared) = shared {
                    ARC_STR.with(|slot| *slot.borrow_mut() = Some(shared));
                    return visitor.visit_unit();
                }
                self.context
                    .charge(crate::checked_package::shared::arc_str_bytes(text.len()))?;
            }
            return visitor.visit_newtype_struct(self);
        }
        if name == BOX_TOKEN {
            let bytes = BOX_BYTES.with(Cell::get);
            return visitor.visit_newtype_struct(AfterBoxValue { value: self, bytes });
        }
        if name == NODE_ID_TOKEN {
            let locus = self.context.locus();
            let NativeJoinLocusSource::PackageRead(stage, index) = locus.source else {
                return Err(de::Error::custom(
                    "node-ID decode requires a package-read locus",
                ));
            };
            let site = super::read_charge::Site::new(stage, index, locus.form);
            let mut storage = NodeIdStorage {
                context: self.context,
            };
            let row = self.context.operand_row.unwrap_or_default();
            let decoded = super::TermNode::from_ref(self.node)
                .node_id_in(&mut storage, site, row)
                .map_err(|_| Error::Denied)?
                .spelled()
                .ok_or_else(|| de::Error::custom("invalid flat node ID shape"))?;
            NODE_ID.with(|slot| *slot.borrow_mut() = Some(decoded));
            return visitor.visit_unit();
        }
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        match self.node.node() {
            Node::String(text) => visitor.visit_enum(text.into_deserializer()),
            Node::Object(mut members) => {
                let Some((variant, value)) = members.next() else {
                    return Err(de::Error::invalid_value(
                        de::Unexpected::Map,
                        &"an object with exactly one member",
                    ));
                };
                if members.next().is_some() {
                    return Err(de::Error::invalid_value(
                        de::Unexpected::Map,
                        &"an object with exactly one member",
                    ));
                }
                visitor.visit_enum(Variant {
                    name: variant,
                    value: self.child(value),
                })
            }
            _ => Err(de::Error::invalid_type(
                de::Unexpected::Other("a non-enum value"),
                &"a string or a one-member object",
            )),
        }
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str bytes byte_buf unit
        unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

/// Decode the value before asking for its enclosing Box. A child failure
/// never requested that box; a successful value is charged immediately before
/// the enclosing visitor constructs it. Capture bytes before nested metadata changes.
struct AfterBoxValue<'c, 'd> {
    value: ValueDe<'c, 'd>,
    bytes: usize,
}
impl<'de, 'c> de::Deserializer<'de> for AfterBoxValue<'c, 'de> {
    type Error = Error;
    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let context = self.value.context;
        let value = self.value.deserialize_any(visitor)?;
        context.charge(self.bytes)?;
        Ok(value)
    }
    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let context = self.value.context;
        let value = self.value.deserialize_string(visitor)?;
        context.charge(self.bytes)?;
        Ok(value)
    }
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let context = self.value.context;
        let value = self.value.deserialize_option(visitor)?;
        context.charge(self.bytes)?;
        Ok(value)
    }
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Error> {
        let context = self.value.context;
        let value = self.value.deserialize_newtype_struct(name, visitor)?;
        context.charge(self.bytes)?;
        Ok(value)
    }
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        let context = self.value.context;
        let value = self.value.deserialize_enum(name, variants, visitor)?;
        context.charge(self.bytes)?;
        Ok(value)
    }
    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str bytes byte_buf unit
        unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

struct Sequence<'c, 'd> {
    items: Items<'d>,
    count: usize,
    position: usize,
    charged: bool,
    parent: ValueDe<'c, 'd>,
}

impl<'de, 'c> SeqAccess<'de> for Sequence<'c, 'de> {
    type Error = Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Error> {
        if !self.charged {
            self.charged = true;
            // For a visitor that reserves nothing before its first element.
            // serde's own `Vec` visitor reserves from the size hint before it
            // asks for one, so a vector must decode through `exact_vec`,
            // which is charged before the visitor runs.
            let bytes = self.count.saturating_mul(std::mem::size_of::<T::Value>());
            self.parent.context.charge(bytes)?;
        }
        let Some(item) = self.items.next() else {
            return Ok(None);
        };
        let context = self.parent.context;
        context.push(Segment::Index(self.position));
        self.position += 1;
        let decoded = seed.deserialize(self.parent.child(item));
        if let Err(error) = &decoded {
            context.record_error(error);
        }
        context.pop();
        decoded.map(Some)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.count.saturating_sub(self.position))
    }
}

struct ClosedEnum<'c, 'd> {
    parent: ValueDe<'c, 'd>,
    tag: &'d str,
    tag_name: &'static str,
}
impl<'c, 'de> de::EnumAccess<'de> for ClosedEnum<'c, 'de> {
    type Error = Error;
    type Variant = ClosedFields<'c, 'de>;
    #[implements("FR-358-AC-12", "FR-358-AC-13")]
    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Error> {
        self.parent.context.push(Segment::Key(self.tag_name));
        let tag = seed.deserialize(serde::de::value::BorrowedStrDeserializer::<Error>::new(
            self.tag,
        ));
        if let Err(error) = &tag {
            self.parent.context.record_error(error);
        }
        self.parent.context.pop();
        let tag = tag?;
        Ok((
            tag,
            ClosedFields {
                parent: self.parent,
                tag_name: self.tag_name,
            },
        ))
    }
}
struct ClosedFields<'c, 'd> {
    parent: ValueDe<'c, 'd>,
    tag_name: &'static str,
}
impl<'c, 'de> de::VariantAccess<'de> for ClosedFields<'c, 'de> {
    type Error = Error;
    fn unit_variant(self) -> Result<(), Error> {
        Err(Error::Invalid)
    }
    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, Error> {
        seed.deserialize(self)
    }
    fn tuple_variant<V: Visitor<'de>>(
        self,
        _length: usize,
        _visitor: V,
    ) -> Result<V::Value, Error> {
        Err(Error::Invalid)
    }
    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        de::Deserializer::deserialize_any(self, visitor)
    }
}
impl<'c, 'de> de::Deserializer<'de> for ClosedFields<'c, 'de> {
    type Error = Error;
    #[implements("FR-358-AC-12", "FR-358-AC-13")]
    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let Node::Object(members) = self.parent.node.node() else {
            return Err(Error::Invalid);
        };
        visitor.visit_map(Mapping {
            members,
            value: None,
            parent: self.parent,
            path_slots: false,
            name: "",
            skip_tag: Some(self.tag_name),
        })
    }
    serde::forward_to_deserialize_any! {bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier ignored_any}
}

struct Mapping<'c, 'd> {
    members: Members<'d>,
    value: Option<NodeRef<'d>>,
    parent: ValueDe<'c, 'd>,
    /// This object is a node ID read through an operand row: its `path`
    /// resolves operand slots.
    path_slots: bool,
    skip_tag: Option<&'static str>,
    /// The name of the member whose value is next.
    name: &'d str,
}

/// An operand slot `{"operand": k}` read as `{"node": row[k]}`.
struct ResolvedSlot<'c, 'de> {
    entry: &'de CheckedOperandEntry,
    context: &'c DecodeContext<'de>,
    position: u8,
    keyed: bool,
}

/// A row entry's package name. A shared-string member takes the row's own
/// block, which requests nothing; any other reader, serde's buffer among
/// them, is given the text and copies it, which is charged first.
struct RowPackage<'c, 'de> {
    package: &'de Arc<str>,
    context: &'c DecodeContext<'de>,
}

impl<'de> de::Deserializer<'de> for RowPackage<'_, 'de> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.context
            .charge(crate::checked_package::shared::arc_str_bytes(
                self.package.len(),
            ))?;
        visitor.visit_borrowed_str(self.package)
    }

    #[ix_trace_rs::string_edge]
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Error> {
        if name == ARC_STR_TOKEN {
            ARC_STR.with(|slot| *slot.borrow_mut() = Some(Arc::clone(self.package)));
            return visitor.visit_unit();
        }
        visitor.visit_newtype_struct(self)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes
        byte_buf option unit unit_struct seq tuple tuple_struct map struct enum
        identifier ignored_any
    }
}

impl<'de> MapAccess<'de> for ResolvedSlot<'_, 'de> {
    type Error = Error;
    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Error> {
        let length = match self.entry {
            CheckedOperandEntry::Node(_) => 1,
            CheckedOperandEntry::Dependency(_) => 2,
        };
        if self.keyed || self.position >= length {
            return Ok(None);
        }
        self.keyed = true;
        seed.deserialize(KeyDe {
            name: if self.position == 0 {
                "node"
            } else {
                "package"
            },
        })
        .map(Some)
    }
    #[implements("FR-038-AC-651")]
    fn next_value_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<T::Value, Error> {
        if !self.keyed {
            return Err(de::Error::custom("a value without a member name"));
        }
        self.keyed = false;
        let position = self.position;
        self.position += 1;
        match (position, self.entry) {
            (0, CheckedOperandEntry::Node(node)) => seed.deserialize((*node).into_deserializer()),
            (0, CheckedOperandEntry::Dependency(operand)) => {
                seed.deserialize(operand.node.into_deserializer())
            }
            (1, CheckedOperandEntry::Dependency(operand)) => seed.deserialize(RowPackage {
                package: &operand.package,
                context: self.context,
            }),
            _ => Err(de::Error::custom("a value beyond the resolved operand")),
        }
    }
    fn size_hint(&self) -> Option<usize> {
        Some(match self.entry {
            CheckedOperandEntry::Node(_) => 1,
            CheckedOperandEntry::Dependency(_) => 2,
        })
    }
}

impl<'de, 'c> MapAccess<'de> for Mapping<'c, 'de> {
    type Error = Error;

    #[ix_trace_rs::string_edge]
    #[implements("FR-358-AC-12", "FR-358-AC-13")]
    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Error> {
        let Some((name, value)) = self
            .members
            .by_ref()
            .find(|(name, _)| self.skip_tag != Some(*name))
        else {
            return Ok(None);
        };
        self.value = Some(value);
        self.name = name;
        self.parent.context.push(Segment::Key(name));
        let decoded = seed.deserialize(KeyDe { name });
        if let Err(error) = &decoded {
            self.parent.context.record_error(error);
        }
        decoded.map(Some)
    }

    #[ix_trace_rs::string_edge]
    fn next_value_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<T::Value, Error> {
        let value = self
            .value
            .take()
            .ok_or_else(|| de::Error::custom("a value without a member name"))?;
        let slots = self.path_slots && self.name == "path";
        let decoded = seed.deserialize(ValueDe {
            slots,
            ..self.parent.child_with(value, false)
        });
        if let Err(error) = &decoded {
            self.parent.context.record_error(error);
        }
        self.parent.context.pop();
        decoded
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.members.len())
    }
}

/// A member name as a deserializer; a name is an identifier and allocates
/// nothing here.
struct KeyDe<'d> {
    name: &'d str,
}

impl<'de> de::Deserializer<'de> for KeyDe<'de> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_borrowed_str(self.name)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map struct enum
        identifier ignored_any
    }
}

struct Variant<'c, 'd> {
    name: &'d str,
    value: ValueDe<'c, 'd>,
}

impl<'de, 'c> EnumAccess<'de> for Variant<'c, 'de> {
    type Error = Error;
    type Variant = ValueDe<'c, 'de>;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Error> {
        let name = seed.deserialize(KeyDe { name: self.name })?;
        Ok((name, self.value))
    }
}

impl<'de> VariantAccess<'de> for ValueDe<'_, 'de> {
    type Error = Error;

    fn unit_variant(self) -> Result<(), Error> {
        match self.node.node() {
            Node::Null => Ok(()),
            _ => Err(de::Error::invalid_type(
                de::Unexpected::Other("a value"),
                &"a unit variant",
            )),
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, Error> {
        seed.deserialize(self)
    }

    fn tuple_variant<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value, Error> {
        de::Deserializer::deserialize_any(self, visitor)
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        de::Deserializer::deserialize_any(self, visitor)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::intake::decode_borrowed_wire;
    use super::super::{NativeJoinBudget, ValidationFailure};
    use crate::checked_package::shared::{CheckedArtifactRef, CheckedSelection};
    use ix_trace_rs::trace;
    use serde_json::json;
    use std::sync::Arc;

    /// A closed package holding a vector over 1 MiB (70001 operand rows) and a
    /// row over 1 MiB (140000 entries); no validation applies to the decode.
    fn wide_package() -> Vec<u8> {
        let artifact = CheckedArtifactRef {
            authority: "a".into(),
            identity: "i".into(),
        };
        let selection = CheckedSelection {
            role: super::super::CheckedSelectionRole::ProtocolProfile,
            definition: artifact.clone(),
        };
        let mut rows = vec![json!([]); 70_000];
        rows.push(json!(vec![7_u64; 140_000]));
        let package = json!({
            "accounting_policy": "filament.value.accounting/v2",
            "contract_version": "filament.checked-package/v3",
            "name": "p",
            "lock": {
                "sources": [],
                "edition": selection,
                "profile_selections": [{"role":"execution_accounting","definition":{"authority":"agent-ix","identity":"filament.value.accounting/v2"}}],
                "definition_selections": [],
                "required_features": [],
                "dependency_selections": [],
            },
            "semantic_graph": {
                "graph_version": "filament.checked-semantic-graph/v2",
                "nodes": [],
                "operand_rows": rows,
            },
            "source_map": [],
            "capability_report": [],
            "diagnostics": {"catalog": artifact, "entries": []},
        });
        filament_canonical::to_vec(&package, filament_canonical::Limits::new(u64::MAX))
            .expect("the package encodes")
    }

    fn decode(
        document: &Arc<filament_canonical::Document>,
        budget: &mut NativeJoinBudget,
    ) -> Result<(), ValidationFailure> {
        decode_borrowed_wire(document, budget).map(drop)
    }

    /// The bytes the decode allocates equal the bytes it charged, including a
    /// vector and a row past serde's 1 MiB pre-size cap; the exact limit
    /// admits and one byte short refuses.
    #[trace("TC-472", "FR-038-AC-499", "FR-358-AC-12")]
    #[test]
    fn the_decode_allocates_exactly_what_it_charges() {
        let bytes = wide_package();
        let document = Arc::new(filament_canonical::read(&bytes, u64::MAX).expect("reads"));
        let mut measured = NativeJoinBudget::unlimited();
        let mut outcome = None;
        let info = allocation_counter::measure(|| {
            outcome = Some(decode(&document, &mut measured));
        });
        assert!(outcome.expect("decoded").is_ok());
        let charged = measured.read_storage_consumed();
        assert!(charged > 140_000 * 8 + 70_001 * 24, "{charged}");
        assert_eq!(info.bytes_total, charged);

        let mut exact = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(charged);
        assert!(decode(&document, &mut exact).is_ok());
        let mut short = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(charged - 1);
        assert!(matches!(
            decode(&document, &mut short),
            Err(ValidationFailure::Budget(_))
        ));
    }

    /// Decodes a minimal package carrying the sidecar `member` at every
    /// read-storage allowance up to its requirement. The bytes allocated are
    /// always the bytes admitted, so no request is made before its charge or
    /// without one.
    pub(in crate::checked_package::v2) fn assert_every_request_is_paid_first(
        member: &str,
        rows: serde_json::Value,
    ) {
        let artifact = json!({"authority": "a", "identity": "i"});
        let mut package = json!({
            "accounting_policy": "filament.value.accounting/v2",
            "contract_version": "filament.checked-package/v3",
            "name": "p",
            "lock": {
                "sources": [],
                "edition": {"role": "protocol_profile", "definition": artifact},
                "profile_selections": [{"role":"execution_accounting","definition":{"authority":"agent-ix","identity":"filament.value.accounting/v2"}}],
                "definition_selections": [],
                "required_features": [],
                "dependency_selections": [],
            },
            "semantic_graph": {
                "graph_version": "filament.checked-semantic-graph/v2",
                "nodes": [],
                "operand_rows": [],
            },
            "source_map": [],
            "capability_report": [],
            "diagnostics": {"catalog": artifact, "entries": []},
        });
        package[member] = rows;
        let bytes = filament_canonical::to_vec(&package, filament_canonical::Limits::new(u64::MAX))
            .expect("the package encodes");
        let document = Arc::new(filament_canonical::read(&bytes, u64::MAX).expect("reads"));
        let run = |limit| {
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let mut outcome = None;
            let allocated = allocation_counter::measure(|| {
                outcome = Some(decode(&document, &mut budget));
            })
            .bytes_total;
            (outcome.expect("decoded"), allocated, budget)
        };
        let (outcome, allocated, budget) = run(u64::MAX);
        assert!(outcome.is_ok(), "{member}: {outcome:?}");
        let required = budget.read_storage_consumed();
        assert_eq!(allocated, required, "{member}: every request is charged");
        for limit in 0..=required {
            let (outcome, allocated, budget) = run(limit);
            assert_eq!(
                allocated,
                budget.read_storage_consumed(),
                "{member}: unpaid allocation at allowance {limit}"
            );
            if limit < required {
                assert!(matches!(&outcome, Err(ValidationFailure::Budget(_))), "{member}: denial at allowance {limit} retains its typed budget outcome: {outcome:?}");
            }
            assert_eq!(outcome.is_ok(), limit == required, "{member}: {limit}");
        }
    }

    fn node_id() -> serde_json::Value {
        json!({"package": "p", "path": ["n"], "ordinal": 0})
    }

    #[trace("TC-472", "FR-038-AC-499", "FR-038-AC-511")]
    #[test]
    fn a_claim_name_row_pays_for_each_list_before_requesting_it() {
        assert_every_request_is_paid_first(
            "claim_names",
            json!([{
                "declaration": node_id(),
                "occurrence": {"role": "declaration", "ordinal": 0},
                "name": "claim",
                "qualified_name": ["module", "claim"],
                "declaration_region": {
                    "source": {"authority": "a", "identity": "i"}, "start": 0, "end": 1,
                },
            }]),
        );
    }

    #[trace("TC-472", "FR-038-AC-499", "FR-038-AC-511")]
    #[test]
    fn a_schedulability_claim_row_pays_for_each_list_before_requesting_it() {
        assert_every_request_is_paid_first(
            "schedulability_claims",
            json!([{
                "declaration": node_id(),
                "occurrence": 0,
                "task_set": "tasks",
                "release_bindings": [{
                    "task_name": "task",
                    "selected_model_identity": "model",
                    "operation_declaring_identity": node_id(),
                    "operation_member": "release",
                }],
                "mode_switch_bindings": [{
                    "selected_model_identity": "model",
                    "operation_declaring_identity": node_id(),
                    "operation_member": "switch",
                }],
            }]),
        );
    }

    #[trace("TC-472", "FR-038-AC-499", "FR-038-AC-511")]
    #[test]
    fn operation_effect_rows_are_paid_for_before_they_are_requested() {
        assert_every_request_is_paid_first(
            "operation_effects",
            json!([{
                "document": "model",
                "declaring": node_id(),
                "operation": "apply",
                "effect": {
                    "modifies": [], "creates": [], "deletes": [], "deletes_scoped": [],
                },
                "provenance": {"origin": "model_document_operation_frame", "member": "apply"},
            }]),
        );
    }

    #[trace("TC-472", "FR-038-AC-499", "FR-038-AC-511")]
    #[test]
    fn operation_body_rows_are_paid_for_before_they_are_requested() {
        assert_every_request_is_paid_first(
            "operation_bodies",
            json!([{
                "document": "model",
                "declaring": node_id(),
                "operation": "apply",
                "body": {"kind": "no_body"},
            }]),
        );
    }

    /// A denial retains the deepest supported borrowed path without allocation;
    /// only an affordable diagnostic builds its exact escaped pointer.
    #[trace("TC-472", "FR-038-AC-510", "FR-358-AC-14")]
    #[test]
    fn denied_decode_prepays_the_deep_escaped_diagnostic_before_building_it() {
        use serde::Deserialize;
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct Leaf {
            value: Box<str>,
        }
        macro_rules! layer {
            ($name:ident, $inner:ty) => {
                #[derive(Deserialize)]
                #[allow(dead_code)]
                struct $name {
                    child: $inner,
                }
            };
        }
        layer!(L1, Leaf);
        layer!(L2, L1);
        layer!(L3, L2);
        layer!(L4, L3);
        layer!(L5, L4);
        layer!(L6, L5);
        layer!(L7, L6);
        layer!(L8, L7);
        layer!(L9, L8);
        layer!(L10, L9);
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct Root {
            #[serde(rename = "a/~é")]
            top: L10,
        }
        let mut source = format!(r#"{{"value":"{}"}}"#, "x".repeat(128));
        for _ in 0..10 {
            source = format!(r#"{{"child":{source}}}"#);
        }
        source = format!(r#"{{"a/~é":{source}}}"#);
        let document = Arc::new(
            filament_canonical::read(source.as_bytes(), u64::MAX).expect("nested document"),
        );
        let expected = format!("/a~1~0é{}/value", "/child".repeat(10));
        for affordable in [false, true] {
            let allowance = expected.len() as u64 - u64::from(!affordable);
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(allowance);
            let mut pointer = None;
            let observed = allocation_counter::measure(|| {
                let context = super::DecodeContext::new(&document, &mut budget);
                assert!(matches!(
                    Root::deserialize(context.root()),
                    Err(super::Error::Denied)
                ));
                pointer = context.denied_at();
                budget = context.finish();
            });
            assert_eq!(
                observed.bytes_total,
                if affordable { expected.len() as u64 } else { 0 }
            );
            assert_eq!(observed.bytes_total, budget.read_storage_consumed());
            assert_eq!(
                pointer.as_ref().map(|pointer| pointer.as_str()),
                affordable.then_some(expected.as_str())
            );
            assert_eq!(budget.take_prepaid_diagnostic(), Some(affordable));
        }
    }
    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn schema_faults_keep_the_first_path_without_unpaid_replay_or_messages() {
        #[derive(Debug, serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Row {
            #[serde(rename = "value")]
            _value: u64,
        }
        #[derive(Debug, serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Root {
            #[serde(rename = "record")]
            _record: Row,
        }
        use crate::checked_package::common::decode_closed_document;
        use crate::checked_package::shared::CheckedPackageRefusalCode as Code;
        for (bytes, code, path) in [
            (
                br#"{"record":{"value":true}}"#.as_slice(),
                Code::MalformedWire,
                "/record/value",
            ),
            (
                br#"{"record":{"extra":0,"value":true}}"#.as_slice(),
                Code::UnknownMember,
                "/record/extra",
            ),
            (
                br#"{"record":{}}"#.as_slice(),
                Code::MalformedWire,
                "/record",
            ),
        ] {
            let document = Arc::new(filament_canonical::read(bytes, u64::MAX).unwrap());
            let run = |limit| {
                let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
                let mut result = None;
                let allocated = allocation_counter::measure(|| {
                    result = Some(decode_closed_document::<Root>(&document, &mut budget))
                })
                .bytes_total;
                (result.unwrap(), allocated, budget)
            };
            let (result, allocated, budget) = run(u64::MAX);
            let Err(ValidationFailure::Refused(refusal)) = result else {
                panic!("closed schema refuses");
            };
            assert_eq!(refusal.code, code);
            assert_eq!(refusal.primary_path().map(|p| p.as_str()), Some(path));
            let required = budget.read_storage_consumed();
            assert!(required > 0);
            assert_eq!(allocated, required);
            let (result, allocated, budget) = run(required);
            assert!(matches!(result, Err(ValidationFailure::Refused(_))));
            assert_eq!(allocated, budget.read_storage_consumed());
            let (result, allocated, budget) = run(required - 1);
            assert!(matches!(result, Err(ValidationFailure::Budget(_))));
            assert_eq!(allocated, 0);
            assert_eq!(budget.read_storage_consumed(), 0);
            assert_eq!(
                budget.first_unpaid_read_storage(),
                Some(u128::from(required))
            );
        }
    }
}

#[cfg(test)]
mod nested_box_storage_tests {
    use super::*;
    use ix_trace_rs::trace;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Leaf {
        label: Box<str>,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Payload {
        #[serde(deserialize_with = "charged_nullable_box")]
        child: Option<Box<Leaf>>,
        tag: u64,
        spare: u64,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Envelope {
        #[serde(deserialize_with = "charged_nullable_box")]
        owner: Option<Box<Payload>>,
    }
    #[test]
    #[trace("TC-472", "FR-038-AC-511")]
    fn nested_boxes_capture_outer_size_and_charge_only_after_successful_children() {
        let wire = serde_json::json!({"owner":{"child":{"label":"abc"},"tag":7,"spare":11}});
        let healthy = CheckedJson::from_value(&wire).expect("document");
        let malformed = CheckedJson::from_value(
            &serde_json::json!({"owner":{"child":{"label":false},"tag":7,"spare":11}}),
        )
        .expect("document");
        let run = |body: &CheckedJson, limit| {
            let mut budget = NativeJoinBudget::new(u64::MAX, 0).with_read_storage_limit(limit);
            let mut result = None;
            let allocated = allocation_counter::measure(|| {
                let context = DecodeContext::new(body.document(), &mut budget);
                result = Some(Envelope::deserialize(context.value_at(body.node())));
                budget = context.finish();
            });
            (result.expect("decode"), budget, allocated.bytes_total)
        };
        let exact = (std::mem::size_of::<Payload>() + std::mem::size_of::<Leaf>() + 3) as u64;
        assert_ne!(std::mem::size_of::<Payload>(), std::mem::size_of::<Leaf>());
        let (result, budget, allocated) = run(&healthy, exact);
        let owner = result.expect("typed").owner.expect("owner");
        assert_eq!(owner.child.as_ref().expect("child").label.as_ref(), "abc");
        assert_eq!((owner.tag, owner.spare), (7, 11));
        assert_eq!(allocated, exact);
        assert_eq!(budget.read_storage_consumed(), exact);
        let (result, budget, allocated) = run(&healthy, exact - 1);
        assert!(result.is_err());
        assert_eq!(
            budget.first_unpaid_read_storage(),
            Some(std::mem::size_of::<Payload>() as u128)
        );
        assert_eq!(allocated, 3 + std::mem::size_of::<Leaf>() as u64);
        assert_eq!(allocated, budget.read_storage_consumed());
        let (result, budget, allocated) = run(&healthy, 0);
        assert!(result.is_err());
        assert_eq!(allocated, 0);
        assert_eq!(budget.read_storage_consumed(), 0);
        assert_eq!(budget.first_unpaid_read_storage(), Some(3));
        let (result, budget, allocated) = run(&malformed, u64::MAX);
        assert!(result.is_err());
        assert_eq!(allocated, 0);
        assert_eq!(budget.read_storage_consumed(), 0);
        assert!(budget.first_unpaid_read_storage().is_none());
        let ordinary: Envelope = serde_json::from_value(wire).expect("ordinary serde");
        assert_eq!(
            ordinary
                .owner
                .expect("owner")
                .child
                .expect("child")
                .label
                .as_ref(),
            "abc"
        );
    }

    /// A frame grant's declaration holds the name table's blocks, and its
    /// dependency operand segment the row's block, for the package name.
    #[trace("TC-472", "FR-038-AC-651")]
    #[test]
    fn a_frame_grants_node_id_shares_the_table_and_row_blocks() {
        use super::DecodeContext;
        use crate::checked_package::shared::{
            CheckedDependencyOperand, CheckedNodePathSegment, CheckedOperandEntry,
        };
        use crate::checked_package::v2::CheckedFrameModification;
        use crate::checked_package::PackageReadStage;
        use serde::Deserialize;

        let bytes = br#"{"declaration":{"ordinal":0,"package":"own","path":["a",{"operand":0}]},"kind":"relationship"}"#;
        let document = Arc::new(filament_canonical::read(bytes, u64::MAX).expect("reads"));
        let shared: Arc<str> = Arc::from("selected/dependency");
        let row = [CheckedOperandEntry::Dependency(CheckedDependencyOperand {
            package: Arc::clone(&shared),
            node: 3,
        })];
        let mut budget = NativeJoinBudget::unlimited();
        let locus =
            super::super::read_charge::Site::new(PackageReadStage::Graph, 0, "term").locus();
        let site = super::super::read_charge::Site::new(PackageReadStage::Graph, 0, "name_table");
        let names = super::super::name_table::NameTable::build(&document, &mut budget, site)
            .expect("the table builds");
        let own = names.find("own").expect("the package name is held");
        let step = names.find("a").expect("the path name is held");
        budget.set_names(names);
        let context = DecodeContext::at_locus(&document, &mut budget, locus).with_operand_row(&row);
        let decoded = CheckedFrameModification::deserialize(context.value_at(document.root()));
        budget = context.finish();
        drop(budget);
        let Ok(CheckedFrameModification::Relationship { declaration }) = decoded else {
            panic!("decodes a relationship grant: {decoded:?}");
        };
        assert!(Arc::ptr_eq(&declaration.package, &own));
        let Some(CheckedNodePathSegment::Name(name)) = declaration.path.first() else {
            panic!("the first segment is a name: {declaration:?}");
        };
        assert!(Arc::ptr_eq(name, &step));
        let Some(CheckedNodePathSegment::Dependency { package, node }) = declaration.path.get(1)
        else {
            panic!("the slot is a dependency segment: {declaration:?}");
        };
        assert_eq!(*node, 3);
        assert!(Arc::ptr_eq(package, &shared), "the row's block, not a copy");
    }

    /// A node-ID-shaped object read member by member resolves its operand
    /// slot through the row, and the segment holds the row's block.
    #[trace("TC-472", "FR-038-AC-651")]
    #[test]
    fn a_resolved_slot_hands_over_the_rows_package_block() {
        use super::DecodeContext;
        use crate::checked_package::shared::{
            CheckedDependencyOperand, CheckedNodePathSegment, CheckedOperandEntry,
        };
        use crate::checked_package::PackageReadStage;
        use serde::Deserialize;

        #[derive(Debug, Deserialize)]
        struct Open {
            #[serde(rename = "package")]
            _package: String,
            path: Vec<CheckedNodePathSegment>,
            #[serde(rename = "ordinal")]
            _ordinal: u64,
        }

        let bytes = br#"{"ordinal":0,"package":"own","path":[{"operand":0}]}"#;
        let document = Arc::new(filament_canonical::read(bytes, u64::MAX).expect("reads"));
        let shared: Arc<str> = Arc::from("selected/dependency");
        let row = [CheckedOperandEntry::Dependency(CheckedDependencyOperand {
            package: Arc::clone(&shared),
            node: 3,
        })];
        let mut budget = NativeJoinBudget::unlimited();
        let locus =
            super::super::read_charge::Site::new(PackageReadStage::Graph, 0, "term").locus();
        let context = DecodeContext::at_locus(&document, &mut budget, locus).with_operand_row(&row);
        let decoded = Open::deserialize(context.value_at(document.root()));
        budget = context.finish();
        drop(budget);
        let decoded = decoded.expect("decodes");
        let [CheckedNodePathSegment::Dependency { package, node: 3 }] = decoded.path.as_slice()
        else {
            panic!("the slot is a dependency segment: {decoded:?}");
        };
        assert!(Arc::ptr_eq(package, &shared), "the row's block, not a copy");
    }

    /// The refinement body's local keys and declared classes read their node
    /// IDs whole, so their dependency operand segments hold the row's block.
    #[trace("TC-472", "FR-038-AC-651")]
    #[test]
    fn a_refinement_bodys_node_ids_share_the_rows_package_block() {
        use crate::checked_package::shared::{
            CheckedDependencyOperand, CheckedNodeId, CheckedNodePathSegment, CheckedOperandEntry,
        };
        use crate::checked_package::v2::checked_json::CheckedJson;
        use crate::checked_package::v2::refinement::{RefinementConcreteClass, RefinementKey};
        use crate::checked_package::v2::term_view::TermNode;
        use crate::checked_package::v2::CheckedTerm;
        use crate::checked_package::PackageReadStage;
        use serde_json::json;

        let id = json!({"ordinal": 0, "package": "own", "path": [{"operand": 0}]});
        let body = json!({
            "term": "refinement", "name": "r", "abstract": id,
            "profile": {"authority": "a", "identity": "i"}, "populations": [], "objects": [], "steps": [],
            "histories": [], "assume": [], "ensure": [],
            "class_catalog": {
                "concrete": [{"class": "c", "node": id, "binder_types": []}],
                "abstract": []
            }
        });
        let json = CheckedJson::scalar(&body);
        let shared: Arc<str> = Arc::from("selected/dependency");
        let row = [CheckedOperandEntry::Dependency(CheckedDependencyOperand {
            package: Arc::clone(&shared),
            node: 3,
        })];
        let mut budget = NativeJoinBudget::unlimited();
        let site = super::super::read_charge::Site::new(PackageReadStage::Graph, 0, "term");
        let document = json.document();
        let term = TermNode::from_ref(document.root())
            .decode_in(document, &mut budget, site, &row)
            .expect("within budget")
            .expect("decodes");
        let CheckedTerm::Refinement {
            abstract_key,
            class_catalog: Some(catalog),
            ..
        } = term
        else {
            panic!("a refinement body");
        };
        let shares = |node: &CheckedNodeId| {
            matches!(node.path.first(),
                Some(CheckedNodePathSegment::Dependency { package, .. })
                    if Arc::ptr_eq(package, &shared))
        };
        assert!(matches!(&*abstract_key, RefinementKey::Local(node) if shares(node)));
        assert!(matches!(
            catalog.concrete.first(),
            Some(RefinementConcreteClass::Declared { node, .. }) if shares(node)
        ));
    }
}
