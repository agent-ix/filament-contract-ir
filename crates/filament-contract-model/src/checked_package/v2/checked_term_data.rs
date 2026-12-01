//! Producer-captured checked-term decisions retained by the V2 reader.
//!
//! FSpec FR-322 defines this optional closed sidecar. A present empty dispatch
//! candidate list is an admitted producer decision; an absent table is not.

use super::CheckedRational;
use crate::checked_package::shared::{CheckedNodeId, CheckedOccurrence, CheckedSourceRegion};
use ix_trace_rs::implements;
use quire_canonical::{Encode, FixedShape, Sink, Writer};
use serde::{Deserialize, Serialize};

/// The required decision arrays and optional exact consuming-use facts.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedTermDataV2 {
    /// Selected equality schedules and their operands.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub equality_decisions: Vec<CheckedEqualityDecision>,
    /// Selected semantic locations for protocol terms.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub protocol_locations: Vec<CheckedProtocolSemanticLocation>,
    /// Selected model-operation candidate tables.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub dispatch_tables: Vec<CheckedDispatchCandidateTable>,
    /// Exact declarations and occurrences of probabilistic claims.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub probabilistic_claims: Vec<CheckedProbabilisticClaim>,
    /// Selected semantic locations for the terms of function bodies.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub body_locations: Vec<CheckedBodySemanticLocation>,
    /// Exact consuming-use associations; absence still requires complete coverage.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "super::document_de::exact_nonnull_optional_vec"
    )]
    pub use_locations: Option<Vec<CheckedUseSemanticLocation>>,
}

/// One exact consuming claim occurrence and its closed body slot.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedUseLocationRoot {
    /// Local claim-bearing declaration; never a hyper body wrapper.
    pub declaration: CheckedNodeId,
    /// Ordinal of the owning declaration's claim occurrence.
    pub occurrence: u64,
    /// The selected formula or expression body slot.
    pub slot: CheckedUseLocationSlot,
}

/// The closed consuming-slot vocabulary, in canonical slot-kind order.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, FixedShape)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CheckedUseLocationSlot {
    /// Formula consuming slot.
    Formula,
    /// Holds consuming slot.
    Holds {
        /// Zero-based stored slot or formula visit coordinate.
        formula_ordinal: u64,
    },
    /// ActivationGuard consuming slot.
    ActivationGuard,
    /// Capture consuming slot.
    Capture {
        /// Zero-based stored slot or formula visit coordinate.
        index: u64,
    },
    /// AggregatePredicate consuming slot.
    AggregatePredicate {
        /// Zero-based stored slot or formula visit coordinate.
        formula_ordinal: u64,
    },
    /// AggregateValue consuming slot.
    AggregateValue {
        /// Zero-based stored slot or formula visit coordinate.
        formula_ordinal: u64,
    },
    /// AggregateFilter consuming slot.
    AggregateFilter {
        /// Zero-based stored slot or formula visit coordinate.
        formula_ordinal: u64,
    },
    /// AggregateThreshold consuming slot.
    AggregateThreshold {
        /// Zero-based stored slot or formula visit coordinate.
        formula_ordinal: u64,
    },
    /// StateCondition consuming slot.
    StateCondition,
    /// HyperMatch consuming slot.
    HyperMatch {
        /// Zero-based stored slot or formula visit coordinate.
        index: u64,
    },
    /// HyperBody consuming slot.
    HyperBody,
}

impl<'de> Deserialize<'de> for CheckedUseLocationSlot {
    #[implements("FR-038-AC-656")]
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
        enum Wire {
            Formula,
            Holds { formula_ordinal: u64 },
            ActivationGuard,
            Capture { index: u64 },
            AggregatePredicate { formula_ordinal: u64 },
            AggregateValue { formula_ordinal: u64 },
            AggregateFilter { formula_ordinal: u64 },
            AggregateThreshold { formula_ordinal: u64 },
            StateCondition,
            HyperMatch { index: u64 },
            HyperBody,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Tag {
            Formula,
            Holds,
            ActivationGuard,
            Capture,
            AggregatePredicate,
            AggregateValue,
            AggregateFilter,
            AggregateThreshold,
            StateCondition,
            HyperMatch,
            HyperBody,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Empty {}
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Formula {
            formula_ordinal: u64,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Index {
            index: u64,
        }
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = CheckedUseLocationSlot;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a closed consuming-use slot")
            }
            fn visit_newtype_struct<D2: serde::Deserializer<'de>>(
                self,
                inner: D2,
            ) -> Result<Self::Value, D2::Error> {
                Ok(match Wire::deserialize(inner)? {
                    Wire::Formula => CheckedUseLocationSlot::Formula,
                    Wire::Holds { formula_ordinal } => {
                        CheckedUseLocationSlot::Holds { formula_ordinal }
                    }
                    Wire::ActivationGuard => CheckedUseLocationSlot::ActivationGuard,
                    Wire::Capture { index } => CheckedUseLocationSlot::Capture { index },
                    Wire::AggregatePredicate { formula_ordinal } => {
                        CheckedUseLocationSlot::AggregatePredicate { formula_ordinal }
                    }
                    Wire::AggregateValue { formula_ordinal } => {
                        CheckedUseLocationSlot::AggregateValue { formula_ordinal }
                    }
                    Wire::AggregateFilter { formula_ordinal } => {
                        CheckedUseLocationSlot::AggregateFilter { formula_ordinal }
                    }
                    Wire::AggregateThreshold { formula_ordinal } => {
                        CheckedUseLocationSlot::AggregateThreshold { formula_ordinal }
                    }
                    Wire::StateCondition => CheckedUseLocationSlot::StateCondition,
                    Wire::HyperMatch { index } => CheckedUseLocationSlot::HyperMatch { index },
                    Wire::HyperBody => CheckedUseLocationSlot::HyperBody,
                })
            }
            fn visit_enum<A: serde::de::EnumAccess<'de>>(
                self,
                record: A,
            ) -> Result<Self::Value, A::Error> {
                use serde::de::VariantAccess;
                let (tag, fields) = record.variant::<Tag>()?;
                Ok(match tag {
                    Tag::Formula => {
                        let _: Empty = fields.newtype_variant()?;
                        CheckedUseLocationSlot::Formula
                    }
                    Tag::Holds => {
                        let Formula { formula_ordinal } = fields.newtype_variant()?;
                        CheckedUseLocationSlot::Holds { formula_ordinal }
                    }
                    Tag::ActivationGuard => {
                        let _: Empty = fields.newtype_variant()?;
                        CheckedUseLocationSlot::ActivationGuard
                    }
                    Tag::Capture => {
                        let Index { index } = fields.newtype_variant()?;
                        CheckedUseLocationSlot::Capture { index }
                    }
                    Tag::AggregatePredicate => {
                        let Formula { formula_ordinal } = fields.newtype_variant()?;
                        CheckedUseLocationSlot::AggregatePredicate { formula_ordinal }
                    }
                    Tag::AggregateValue => {
                        let Formula { formula_ordinal } = fields.newtype_variant()?;
                        CheckedUseLocationSlot::AggregateValue { formula_ordinal }
                    }
                    Tag::AggregateFilter => {
                        let Formula { formula_ordinal } = fields.newtype_variant()?;
                        CheckedUseLocationSlot::AggregateFilter { formula_ordinal }
                    }
                    Tag::AggregateThreshold => {
                        let Formula { formula_ordinal } = fields.newtype_variant()?;
                        CheckedUseLocationSlot::AggregateThreshold { formula_ordinal }
                    }
                    Tag::StateCondition => {
                        let _: Empty = fields.newtype_variant()?;
                        CheckedUseLocationSlot::StateCondition
                    }
                    Tag::HyperMatch => {
                        let Index { index } = fields.newtype_variant()?;
                        CheckedUseLocationSlot::HyperMatch { index }
                    }
                    Tag::HyperBody => {
                        let _: Empty = fields.newtype_variant()?;
                        CheckedUseLocationSlot::HyperBody
                    }
                })
            }
        }
        deserializer.deserialize_newtype_struct(super::document_de::CLOSED_ENUM_TOKEN, Visitor)
    }
}

/// Captured source-relative path delta, independent of lowered wire coordinates.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedUseLocation {
    /// Entries removed from this root's previous path.
    pub up: u64,
    /// Child coordinates appended after removal.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub down: Vec<CheckedKeyOrdinal>,
}

/// The explicit source association for one row-bearing consuming visit.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedUseSemanticLocation {
    /// Exact owning claim occurrence and selected body slot.
    pub root: CheckedUseLocationRoot,
    /// Zero-based row-bearing walk visit within that slot.
    pub visit: u64,
    /// Reached local expression or temporal formula node.
    pub application: CheckedNodeId,
    /// Producer-selected existing expression occurrence of that node.
    pub occurrence: CheckedOccurrence,
    /// Consecutive repeated-use ordinal within root/application/occurrence.
    pub term_ordinal: u64,
    /// Exact selected member of the occurrence's admitted source-map regions.
    pub region: CheckedSourceRegion,
    /// Independently captured semantic path delta within the selected slot.
    pub location: CheckedUseLocation,
}

/// One probabilistic claim declaration at its exact source occurrence.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedProbabilisticClaim {
    /// Local structural declaration identity.
    pub declaration: CheckedNodeId,
    /// One declared claim occurrence of that declaration.
    pub occurrence: CheckedOccurrence,
}

/// One captured equality decision at an exact application occurrence.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedEqualityDecision {
    /// Local application node.
    pub application: CheckedNodeId,
    /// Exact source occurrence of the application.
    pub occurrence: CheckedOccurrence,
    /// Empty for an equality application; nonempty paths are refused at admission.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub term_path: Vec<CheckedEqualityTermPathStep>,
    /// Equality operation selected by the producer.
    pub operator: CheckedEqualityOperator,
    /// Left operand decision.
    pub left: CheckedEqualityOperandDecision,
    /// Right operand decision.
    pub right: CheckedEqualityOperandDecision,
    /// Selected equality schedule.
    pub schedule: CheckedEqualitySchedule,
    /// Only the units consulted by the producer for this comparison.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub units: Vec<CheckedResolvedEqualityUnit>,
    /// Only the compared enum's retained members.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub enum_members: Vec<CheckedEqualityEnumMember>,
}

/// Closed wire shape for a term path. Current checked graph rows require it empty.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CheckedEqualityTermPathStep {
    /// An application argument by position.
    Argument {
        /// Zero-based argument index.
        index: CheckedKeyOrdinal,
    },
    /// An aggregate member by position.
    Member {
        /// Zero-based member index.
        index: CheckedKeyOrdinal,
    },
    /// The value of a named aggregate binding.
    BindingValue,
}

/// The closed equality operation vocabulary.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(rename_all = "snake_case")]
pub enum CheckedEqualityOperator {
    /// Equality.
    Equal,
    /// Inequality.
    NotEqual,
}

/// One operand's original position, type and selected conversion target.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedEqualityOperandDecision {
    /// Zero-based application argument position; only zero and one are valid.
    pub operand: u8,
    /// Admitted source type node.
    pub source_type: CheckedNodeId,
    /// Producer-selected target type, or no conversion.
    #[serde(deserialize_with = "super::required_nullable")]
    pub conversion_target: Option<CheckedNodeId>,
}

/// The producer-selected equality procedure.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(rename_all = "snake_case")]
pub enum CheckedEqualitySchedule {
    /// IEEE floating-point comparison selected by the producer.
    Float,
    /// Text comparison.
    Text,
    /// Enum comparison.
    Enum,
    /// Quantity comparison.
    Quantity,
    /// Plan comparison.
    Plan,
}

/// One resolved unit fact used by a quantity comparison.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedResolvedEqualityUnit {
    /// Quantity type whose unit was resolved.
    pub quantity_type: CheckedNodeId,
    /// Admitted unit node.
    pub unit: CheckedNodeId,
    /// Declared or compound resolution.
    pub form: CheckedResolvedEqualityUnitForm,
}

/// A producer-resolved declared or compound unit.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CheckedResolvedEqualityUnitForm {
    /// A declared unit and its ordered conversion path.
    Declared {
        /// Dimension declaration.
        dimension_node: CheckedNodeId,
        /// Normalized base-dimension powers.
        #[serde(deserialize_with = "super::document_de::exact_vec")]
        dimension_terms: Vec<CheckedUnitDimensionTerm>,
        /// Root declared unit.
        root_unit: CheckedNodeId,
        /// Ordered exact conversion edges.
        #[serde(deserialize_with = "super::document_de::exact_vec")]
        path: Vec<CheckedUnitConversionEdge>,
    },
    /// A compound unit with canonical root-unit powers.
    Compound {
        /// Normalized base-dimension powers.
        #[serde(deserialize_with = "super::document_de::exact_vec")]
        dimension_terms: Vec<CheckedUnitDimensionTerm>,
        /// Canonical root-unit powers.
        #[serde(deserialize_with = "super::document_de::exact_vec")]
        terms: Vec<CheckedCompoundEqualityUnitTerm>,
    },
}

/// One dimension and exact exponent of a resolved unit.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedUnitDimensionTerm {
    /// Selected dimension node.
    pub dimension: CheckedNodeId,
    /// Canonical integer exponent text.
    pub exponent: Box<str>,
}

/// One exact edge on a declared unit's path to its root.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedUnitConversionEdge {
    /// Target unit of the edge.
    pub target: CheckedNodeId,
    /// Exact multiplicative scale.
    pub scale: CheckedRational,
    /// Exact additive offset.
    pub offset: CheckedRational,
}

/// One root unit and exponent in a compound unit.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedCompoundEqualityUnitTerm {
    /// Root declared unit.
    pub root_unit: CheckedNodeId,
    /// Canonical integer exponent text.
    pub exponent: Box<str>,
}

/// A selected enum member retained for one equality comparison.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedEqualityEnumMember {
    /// Compared enum declaration.
    pub enum_type: CheckedNodeId,
    /// Selected member identity.
    pub member: CheckedNodeId,
    /// Authored case name.
    pub case: Box<str>,
    /// Producer-selected case position.
    pub ordinal: u64,
    /// Whether the enum is ordered.
    pub ordered: bool,
}

/// One producer-selected semantic location for a protocol term.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedProtocolSemanticLocation {
    /// Local application node.
    pub application: CheckedNodeId,
    /// Exact occurrence of that application.
    pub occurrence: CheckedOccurrence,
    /// Zero-based term coordinate within the occurrence.
    pub term_ordinal: u64,
    /// Retained origin and child-index path.
    pub location: CheckedProtocolLocation,
}

/// The semantic origin and child path of one protocol term.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedProtocolLocation {
    /// Authored declaration or protocol attempt origin.
    pub origin: CheckedProtocolLocationOrigin,
    /// Child positions from the origin to this term.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub path: Vec<CheckedKeyOrdinal>,
}

/// The two closed kinds of protocol semantic origin.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CheckedProtocolLocationOrigin {
    /// A named type declaration.
    TypeDeclaration {
        /// Selected declaration name.
        name: Box<str>,
    },
    /// One attempt within a selected protocol.
    ProtocolAttempt {
        /// Protocol position.
        protocol: u64,
        /// Attempt position.
        attempt: u64,
    },
}

impl<'de> Deserialize<'de> for CheckedProtocolLocationOrigin {
    /// The checked document decodes the closed tag in place, so the declaration
    /// name is the single charged string; any other deserializer buffers the
    /// internally tagged map as serde does.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
        enum Wire {
            TypeDeclaration { name: Box<str> },
            ProtocolAttempt { protocol: u64, attempt: u64 },
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Tag {
            TypeDeclaration,
            ProtocolAttempt,
        }
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = CheckedProtocolLocationOrigin;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a closed protocol location origin")
            }
            fn visit_newtype_struct<D2: serde::Deserializer<'de>>(
                self,
                inner: D2,
            ) -> Result<Self::Value, D2::Error> {
                Ok(match Wire::deserialize(inner)? {
                    Wire::TypeDeclaration { name } => {
                        CheckedProtocolLocationOrigin::TypeDeclaration { name }
                    }
                    Wire::ProtocolAttempt { protocol, attempt } => {
                        CheckedProtocolLocationOrigin::ProtocolAttempt { protocol, attempt }
                    }
                })
            }
            fn visit_enum<A: serde::de::EnumAccess<'de>>(
                self,
                record: A,
            ) -> Result<Self::Value, A::Error> {
                use serde::de::VariantAccess;
                let (tag, fields) = record.variant::<Tag>()?;
                match tag {
                    Tag::TypeDeclaration => {
                        #[derive(Deserialize)]
                        #[serde(deny_unknown_fields)]
                        struct Fields {
                            name: Box<str>,
                        }
                        let Fields { name } = fields.newtype_variant::<Fields>()?;
                        Ok(CheckedProtocolLocationOrigin::TypeDeclaration { name })
                    }
                    Tag::ProtocolAttempt => {
                        #[derive(Deserialize)]
                        #[serde(deny_unknown_fields)]
                        struct Fields {
                            protocol: u64,
                            attempt: u64,
                        }
                        let Fields { protocol, attempt } = fields.newtype_variant::<Fields>()?;
                        Ok(CheckedProtocolLocationOrigin::ProtocolAttempt { protocol, attempt })
                    }
                }
            }
        }
        deserializer.deserialize_newtype_struct(super::document_de::CLOSED_ENUM_TOKEN, Visitor)
    }
}

/// One producer-selected semantic location for a term of a function body.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedBodySemanticLocation {
    /// Local application node.
    pub application: CheckedNodeId,
    /// Exact occurrence of that application.
    pub occurrence: CheckedOccurrence,
    /// Zero-based term coordinate within the occurrence.
    pub term_ordinal: u64,
    /// Retained origin and child-index path.
    pub location: CheckedBodyLocation,
}

/// The function-body origin and the checker child path of one body term,
/// written relative to the previous term of the same body walk (FSpec FR-322).
///
/// The term's path is the previous term's path with its last `up` entries
/// removed and `down` appended; the first term of a walk has the empty path
/// before it. The strict reader refuses an `up` that exceeds the previous path
/// or is not the least one that leaves a prefix of the path.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedBodyLocation {
    /// The function body that holds the term.
    pub origin: CheckedBodyLocationOrigin,
    /// Entries removed from the end of the previous term's path.
    pub up: u64,
    /// Child positions appended after the removal.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub down: Vec<CheckedKeyOrdinal>,
}

/// The one closed kind of body-location origin.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CheckedBodyLocationOrigin {
    /// A function whose body holds the term.
    FunctionBody {
        /// The local `function` node holding the body.
        function: CheckedNodeId,
        /// The function name the producer's checker gave the body.
        name: Box<str>,
        /// The zero-based function index the producer's checker gave the body.
        index: u64,
    },
}

impl<'de> Deserialize<'de> for CheckedBodyLocationOrigin {
    /// Decodes the closed tag in place, like [`CheckedProtocolLocationOrigin`].
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
        enum Wire {
            FunctionBody {
                function: CheckedNodeId,
                name: Box<str>,
                index: u64,
            },
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Tag {
            FunctionBody,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            function: CheckedNodeId,
            name: Box<str>,
            index: u64,
        }
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = CheckedBodyLocationOrigin;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a closed body location origin")
            }
            fn visit_newtype_struct<D2: serde::Deserializer<'de>>(
                self,
                inner: D2,
            ) -> Result<Self::Value, D2::Error> {
                let Wire::FunctionBody {
                    function,
                    name,
                    index,
                } = Wire::deserialize(inner)?;
                Ok(CheckedBodyLocationOrigin::FunctionBody {
                    function,
                    name,
                    index,
                })
            }
            fn visit_enum<A: serde::de::EnumAccess<'de>>(
                self,
                record: A,
            ) -> Result<Self::Value, A::Error> {
                use serde::de::VariantAccess;
                let (Tag::FunctionBody, fields) = record.variant::<Tag>()?;
                let Fields {
                    function,
                    name,
                    index,
                } = fields.newtype_variant::<Fields>()?;
                Ok(CheckedBodyLocationOrigin::FunctionBody {
                    function,
                    name,
                    index,
                })
            }
        }
        deserializer.deserialize_newtype_struct(super::document_de::CLOSED_ENUM_TOKEN, Visitor)
    }
}

/// A graph position represented by a safe JSON integer or a larger canonical string.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(untagged)]
pub enum CheckedKeyOrdinal {
    /// JSON integer within the exact safe range.
    Safe(u64),
    /// Canonical decimal text strictly above the exact safe range.
    BeyondSafe(Box<str>),
}

/// An ordered candidate table captured for one selected operation call.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedDispatchCandidateTable {
    /// Local call application node.
    pub application: CheckedNodeId,
    /// Exact occurrence of that call.
    pub occurrence: CheckedOccurrence,
    /// Producer-selected declaring model node and original operation member name.
    pub operation: CheckedSelectedOperationWitness,
    /// Receiver's selected model context node.
    pub context: CheckedNodeId,
    /// Candidates in producer order, including an authoritative empty set.
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    pub candidates: Vec<CheckedDispatchCandidate>,
}

/// FSpec's selected operation witness for a model-owned dispatch call.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedSelectedOperationWitness {
    /// Selected model declaration that owns the operation member.
    pub declaring: CheckedNodeId,
    /// Original operation member name under that declaration.
    pub operation: Box<str>,
}

/// One candidate's structural selection key and executable term handles.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedDispatchCandidate {
    /// Selected operation witness repeated from the parent dispatch table.
    pub selected_operation: CheckedSelectedOperationWitness,
    /// FR-150 structural identity of the receiver's effective declaration.
    pub selection_key: CheckedEffectiveId,
    /// Admitted function body handle.
    pub operation_body: CheckedNodeId,
    /// Effective precondition body handle, or deliberately no body.
    #[serde(deserialize_with = "super::required_nullable")]
    pub effective_precondition: Option<CheckedNodeId>,
}

/// FR-150 structural effective declaration identity.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedEffectiveId {
    /// Owning effective type, absent for an effective type declaration.
    #[serde(deserialize_with = "super::document_de::charged_nullable_box")]
    pub owner_effective_type: Option<Box<CheckedEffectiveId>>,
    /// Exact original declaration key.
    pub original: CheckedOriginalDeclarationId,
}

/// The package and IR node identity of an original model declaration.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct CheckedOriginalDeclarationId {
    /// Selected domain package identity.
    pub package: Box<str>,
    /// Original IR declaration identity.
    pub node: Box<str>,
}

macro_rules! encode_field {
    ($writer:ident, $name:expr, $value:expr, fixed) => {
        super::encode::member($writer, $name, $value)?
    };
    ($writer:ident, $name:expr, $value:expr, encoded) => {
        super::encode::encoded($writer, $name, $value)?
    };
    ($writer:ident, $name:expr, $value:expr, elements) => {
        super::encode::elements($writer, $name, $value)?
    };
    ($writer:ident, $name:expr, $value:expr, nullable_node) => {{
        $writer.name($name)?;
        match $value {
            Some(node) => node.encode_into($writer)?,
            None => $writer.null()?,
        }
    }};
}

macro_rules! encode_record {
    ($type:ty { $($field:ident : $mode:ident),+ $(,)? }) => {
        impl Encode for $type {
            fn encode_into<S: Sink + ?Sized>(
                &self,
                writer: &mut Writer<'_, S>,
            ) -> Result<(), quire_canonical::Error> {
                writer.begin_object()?;
                $(encode_field!(writer, stringify!($field), &self.$field, $mode);)+
                writer.end_object()
            }
        }
    };
}

impl Encode for CheckedTermDataV2 {
    #[implements("FR-038-AC-656")]
    fn encode_into<S: Sink + ?Sized>(
        &self,
        writer: &mut Writer<'_, S>,
    ) -> Result<(), quire_canonical::Error> {
        writer.begin_object()?;
        encode_field!(
            writer,
            "equality_decisions",
            &self.equality_decisions,
            elements
        );
        encode_field!(
            writer,
            "protocol_locations",
            &self.protocol_locations,
            elements
        );
        encode_field!(writer, "dispatch_tables", &self.dispatch_tables, elements);
        encode_field!(
            writer,
            "probabilistic_claims",
            &self.probabilistic_claims,
            elements
        );
        encode_field!(writer, "body_locations", &self.body_locations, elements);
        if let Some(rows) = &self.use_locations {
            encode_field!(writer, "use_locations", rows, elements);
        }
        writer.end_object()
    }
}
encode_record!(CheckedProbabilisticClaim {
    declaration: encoded,
    occurrence: fixed,
});
encode_record!(CheckedEqualityDecision {
    application: encoded,
    occurrence: fixed,
    term_path: elements,
    operator: fixed,
    left: encoded,
    right: encoded,
    schedule: fixed,
    units: elements,
    enum_members: elements,
});
encode_record!(CheckedEqualityOperandDecision {
    operand: fixed,
    source_type: encoded,
    conversion_target: nullable_node,
});
encode_record!(CheckedResolvedEqualityUnit {
    quantity_type: encoded,
    unit: encoded,
    form: encoded,
});
encode_record!(CheckedUnitDimensionTerm {
    dimension: encoded,
    exponent: fixed,
});
encode_record!(CheckedUnitConversionEdge {
    target: encoded,
    scale: fixed,
    offset: fixed,
});
encode_record!(CheckedCompoundEqualityUnitTerm {
    root_unit: encoded,
    exponent: fixed,
});
encode_record!(CheckedEqualityEnumMember {
    enum_type: encoded,
    member: encoded,
    case: fixed,
    ordinal: fixed,
    ordered: fixed,
});
encode_record!(CheckedProtocolSemanticLocation {
    application: encoded,
    occurrence: fixed,
    term_ordinal: fixed,
    location: encoded,
});
encode_record!(CheckedProtocolLocation {
    origin: encoded,
    path: fixed,
});
encode_record!(CheckedBodySemanticLocation {
    application: encoded,
    occurrence: fixed,
    term_ordinal: fixed,
    location: encoded,
});
encode_record!(CheckedBodyLocation {
    down: fixed,
    origin: encoded,
    up: fixed,
});
encode_record!(CheckedDispatchCandidateTable {
    application: encoded,
    occurrence: fixed,
    operation: encoded,
    context: encoded,
    candidates: elements,
});
encode_record!(CheckedSelectedOperationWitness {
    declaring: encoded,
    operation: fixed,
});
encode_record!(CheckedDispatchCandidate {
    selected_operation: encoded,
    selection_key: encoded,
    operation_body: encoded,
    effective_precondition: nullable_node,
});

impl Encode for CheckedResolvedEqualityUnitForm {
    fn encode_into<S: Sink + ?Sized>(
        &self,
        writer: &mut Writer<'_, S>,
    ) -> Result<(), quire_canonical::Error> {
        writer.begin_object()?;
        match self {
            Self::Declared {
                dimension_node,
                dimension_terms,
                root_unit,
                path,
            } => {
                super::encode::member(writer, "kind", &"declared")?;
                super::encode::encoded(writer, "dimension_node", dimension_node)?;
                super::encode::elements(writer, "dimension_terms", dimension_terms)?;
                super::encode::encoded(writer, "root_unit", root_unit)?;
                super::encode::elements(writer, "path", path)?;
            }
            Self::Compound {
                dimension_terms,
                terms,
            } => {
                super::encode::member(writer, "kind", &"compound")?;
                super::encode::elements(writer, "dimension_terms", dimension_terms)?;
                super::encode::elements(writer, "terms", terms)?;
            }
        }
        writer.end_object()
    }
}

impl Encode for CheckedEqualityTermPathStep {
    fn encode_into<S: Sink + ?Sized>(
        &self,
        writer: &mut Writer<'_, S>,
    ) -> Result<(), quire_canonical::Error> {
        writer.begin_object()?;
        match self {
            Self::Argument { index } => {
                super::encode::member(writer, "kind", &"argument")?;
                super::encode::member(writer, "index", index)?;
            }
            Self::Member { index } => {
                super::encode::member(writer, "kind", &"member")?;
                super::encode::member(writer, "index", index)?;
            }
            Self::BindingValue => {
                super::encode::member(writer, "kind", &"binding_value")?;
            }
        }
        writer.end_object()
    }
}

impl Encode for CheckedProtocolLocationOrigin {
    fn encode_into<S: Sink + ?Sized>(
        &self,
        writer: &mut Writer<'_, S>,
    ) -> Result<(), quire_canonical::Error> {
        writer.begin_object()?;
        match self {
            Self::TypeDeclaration { name } => {
                super::encode::member(writer, "kind", &"type_declaration")?;
                super::encode::member(writer, "name", name)?;
            }
            Self::ProtocolAttempt { protocol, attempt } => {
                super::encode::member(writer, "kind", &"protocol_attempt")?;
                super::encode::member(writer, "protocol", protocol)?;
                super::encode::member(writer, "attempt", attempt)?;
            }
        }
        writer.end_object()
    }
}

impl Encode for CheckedBodyLocationOrigin {
    fn encode_into<S: Sink + ?Sized>(
        &self,
        writer: &mut Writer<'_, S>,
    ) -> Result<(), quire_canonical::Error> {
        writer.begin_object()?;
        match self {
            Self::FunctionBody {
                function,
                name,
                index,
            } => {
                super::encode::member(writer, "kind", &"function_body")?;
                super::encode::encoded(writer, "function", function)?;
                super::encode::member(writer, "name", name)?;
                super::encode::member(writer, "index", index)?;
            }
        }
        writer.end_object()
    }
}

impl Encode for CheckedEffectiveId {
    fn encode_into<S: Sink + ?Sized>(
        &self,
        writer: &mut Writer<'_, S>,
    ) -> Result<(), quire_canonical::Error> {
        let mut chain = Vec::new();
        let mut current = self;
        loop {
            chain.push(current);
            match current.owner_effective_type.as_deref() {
                Some(owner) => current = owner,
                None => break,
            }
        }
        for item in &chain {
            writer.begin_object()?;
            writer.name("owner_effective_type")?;
            if item.owner_effective_type.is_none() {
                writer.null()?;
            }
        }
        for item in chain.into_iter().rev() {
            super::encode::member(writer, "original", &item.original)?;
            writer.end_object()?;
        }
        Ok(())
    }
}

encode_record!(CheckedUseLocationRoot {
    declaration: encoded,
    occurrence: fixed,
    slot: fixed
});
encode_record!(CheckedUseLocation {
    up: fixed,
    down: fixed
});
encode_record!(CheckedUseSemanticLocation {
    root: encoded,
    visit: fixed,
    application: encoded,
    occurrence: fixed,
    term_ordinal: fixed,
    region: fixed,
    location: encoded,
});
