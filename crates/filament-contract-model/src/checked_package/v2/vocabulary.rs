//! The closed `filament.checked-package/v2` vocabularies, each decoded once at
//! intake into its enum.
//!
//! Every closed wire vocabulary the V2 reader admits is named here, and its
//! wire strings are written exactly once, in the `closed_vocabulary!` row
//! that declares the variant. Past intake nothing matches a wire string:
//! code matches these enums, exhaustively and without a catch-all arm, so a
//! member added here is a compile error at every site that must decide what
//! it means.
//!
//! | Vocabulary | Wire member | Enum |
//! | --- | --- | --- |
//! | node family | `semantic_graph.nodes.node_tag` | [`CheckedNodeTag`] |
//! | semantic form, per family | `semantic_graph.nodes.semantic_form` | [`CheckedNodeKind`] over the 14 `*Form` enums |
//! | selection role | `lock.*_selections.role`, `lock.edition.role` | [`CheckedSelectionRole`] |
//! | occurrence role | `semantic_graph.nodes.occurrences.role`, `source_map.role` | [`super::CheckedOccurrenceRole`] |
//! | capability disposition | `capability_report.disposition` | [`CheckedCapabilityDisposition`] |
//!
//! A clause's temporal profile (FSpec FR-250's five members), a `fairness`
//! member's `fairness_kind` and `granularity` are decoded the same way, into
//! closed V2 wire vocabularies. `StateClauseKind` and `OperationModeKind` are
//! public for typed operation views; the other catalog decisions remain
//! crate-private.
//!
//! The semantic term grammar inside a node `body` stays JSON, so its closed
//! members are decoded by the `common` edge readers (`body_term`,
//! `literal_kind`, `application_operator`) into [`BodyTerm`], [`LiteralKind`]
//! and [`ApplicationOperator`]; the operation catalog's roles, modes, member
//! kinds and constraint kinds ([`LawRole`], [`OperationModeKind`],
//! [`OperationMemberKind`], [`OperationConstraintKind`]) are decoded when the
//! catalog is parsed, and an operation's wire mode, member and role are
//! decoded once where the reader compares them with the catalog.
//!
//! Vocabularies decoded by serde at the wire edge
//! ([`super::CheckedDiagnosticStage`], [`super::CheckedDiagnosticCode`] and
//! [`super::CheckedDiagnosticCause`]) are already enums on the wire type and
//! are not repeated here. The occurrence-role spelling accessors live on
//! [`super::CheckedOccurrenceRole`].

use ix_trace_rs::implements;

/// Declares one closed wire vocabulary: the enum, its exhaustive wire
/// mapping, and every member in schema order.
macro_rules! closed_vocabulary {
    (
        $(#[$meta:meta])*
        $vis:vis $name:ident { $($variant:ident => $wire:literal,)+ }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, ::filament_canonical::FixedShape)]
        $vis enum $name {
            $(
                #[doc = concat!("`", $wire, "`.")]
                $variant,
            )+
        }

        impl $name {
            /// Every member, in schema order.
            #[allow(dead_code)]
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];

            /// The exact wire string.
            pub const fn as_wire(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire,)+
                }
            }

            /// Decodes a wire string; `None` outside the vocabulary.
            // The one place a vocabulary's wire string is read.
            pub fn from_wire(wire: &str) -> Option<Self> {
                // A `match` over the wire literals, not a scan of `ALL`: the
                // same total mapping, but it never materializes a slice of
                // a single-variant (zero-sized) vocabulary, which Kani 0.68.0
                // cannot compile (division by zero in const `&[T]` codegen).
                match wire {
                    $($wire => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_wire())
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            // Serde decode of the wire string into the enum.
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let wire = String::deserialize(deserializer)?;
                // The error names the vocabulary, never the offending value:
                // the reader classifies a decode failure by its message, so
                // echoing wire text into it would let the input choose the
                // refusal code.
                Self::from_wire(&wire).ok_or_else(|| {
                    serde::de::Error::invalid_value(
                        serde::de::Unexpected::Other("a value outside the closed vocabulary"),
                        &concat!("a ", stringify!($name), " member"),
                    )
                })
            }
        }
    };
}

closed_vocabulary! {
    /// The closed V2 semantic node family.
    pub CheckedNodeTag {
        ScalarType => "scalar_type",
        CompositeType => "composite_type",
        BoundedDomain => "bounded_domain",
        Value => "value",
        Expression => "expression",
        Function => "function",
        Model => "model",
        Relation => "relation",
        State => "state",
        Temporal => "temporal",
        Protocol => "protocol",
        Claim => "claim",
        Correspondence => "correspondence",
        Extension => "extension",
        Hybrid => "hybrid",
        TimedModel => "timed_model",
        Probabilistic => "probabilistic",
    }
}

closed_vocabulary! {
    /// The closed `scalar_type` semantic forms.
    pub ScalarTypeForm {
        Boolean => "boolean",
        Integer => "integer",
        Rational => "rational",
        Decimal => "decimal",
        Float32 => "float32",
        Float64 => "float64",
        Text => "text",
        String => "string",
        Bytes => "bytes",
        JsonObject => "json_object",
        Uuid => "uuid",
        Timestamp => "timestamp",
        Dimension => "dimension",
        DimensionEquivalence => "dimension_equivalence",
        Unit => "unit",
        Enum => "enum",
        CompoundUnit => "compound_unit",
        CarriedQuantity => "carried_quantity",
        BoundedQuantity => "bounded_quantity",
        ClockReference => "clock_reference",
    }
}

closed_vocabulary! {
    /// The closed `composite_type` semantic forms.
    pub CompositeTypeForm {
        Option => "option",
        Sequence => "sequence",
        Set => "set",
        Bag => "bag",
        OrderedSet => "ordered_set",
        Map => "map",
        Record => "record",
        Tuple => "tuple",
        Union => "union",
        Alias => "alias",
        Reference => "reference",
    }
}

closed_vocabulary! {
    /// The closed `bounded_domain` semantic forms.
    pub BoundedDomainForm {
        IntegerRange => "integer_range",
        RationalRange => "rational_range",
        DecimalRange => "decimal_range",
        FloatRounding => "float_rounding",
        TextBounds => "text_bounds",
        CollectionBounds => "collection_bounds",
        ModelPopulation => "model_population",
        FiniteTracePopulation => "finite_trace_population",
    }
}

closed_vocabulary! {
    /// The closed `value` semantic forms.
    pub ValueForm {
        Literal => "literal",
        EnumValue => "enum_value",
        CollectionValue => "collection_value",
        MapValue => "map_value",
        RecordValue => "record_value",
        TupleValue => "tuple_value",
        UnionValue => "union_value",
        OptionValue => "option_value",
        Parameter => "parameter",
    }
}

closed_vocabulary! {
    /// The closed `expression` semantic forms.
    pub ExpressionForm {
        Reference => "reference",
        Call => "call",
        Unary => "unary",
        Binary => "binary",
        Conditional => "conditional",
        Case => "case",
        Let => "let",
        Quantify => "quantify",
        Collection => "collection",
        Conversion => "conversion",
        Query => "query",
        PreRead => "pre_read",
        PresenceRead => "presence_read",
        ValueRead => "value_read",
        Deref => "deref",
        Reachability => "reachability",
        PlaceReference => "place_reference",
        ClockPredicate => "clock_predicate",
    }
}

closed_vocabulary! {
    /// The closed `function` semantic forms.
    pub FunctionForm {
        PureFunction => "pure_function",
        Predicate => "predicate",
        RecursiveFunction => "recursive_function",
    }
}

closed_vocabulary! {
    /// The closed `model` semantic forms.
    pub ModelForm {
        ModelRoot => "model_root",
        ModelImport => "model_import",
        ObjectType => "object_type",
        ValueType => "value_type",
        TupleValueType => "tuple_value_type",
        VariantType => "variant_type",
        RecordValueType => "record_value_type",
        EventType => "event_type",
        StateMachine => "state_machine",
        Process => "process",
        PersistenceInterface => "persistence_interface",
        Namespace => "namespace",
        SystemsInterface => "systems_interface",
        SystemsPart => "systems_part",
        SystemsPort => "systems_port",
        SystemsConnection => "systems_connection",
        SystemsAllocation => "systems_allocation",
    }
}

closed_vocabulary! {
    /// The closed `relation` semantic forms.
    pub RelationForm {
        Relationship => "relationship",
        Population => "population",
        Membership => "membership",
        CausalRelation => "causal_relation",
        Induction => "induction",
        Refinement => "refinement",
    }
}

closed_vocabulary! {
    /// The closed `state` semantic forms.
    pub StateForm {
        StateClause => "state_clause",
        Frame => "frame",
        Transition => "transition",
        OperationAnchor => "operation_anchor",
        Snapshot => "snapshot",
    }
}

closed_vocabulary! {
    /// The closed `probabilistic` semantic forms of FSpec FR-640.
    pub ProbabilisticForm {
        RandomParameter => "random_parameter",
        Workload => "workload",
        Reward => "reward",
        DelayDistribution => "delay_distribution",
    }
}

closed_vocabulary! {
    /// The closed `temporal` semantic forms.
    pub TemporalForm {
        TemporalClause => "temporal_clause",
        Formula => "formula",
        Fairness => "fairness",
        Clock => "clock",
        Window => "window",
        Activation => "activation",
        Deadline => "deadline",
        Terminal => "terminal",
        MonitorPlan => "monitor_plan",
    }
}

closed_vocabulary! {
    /// The closed `protocol` semantic forms.
    pub ProtocolForm {
        ProtocolClause => "protocol_clause",
        ProtocolReference => "protocol_reference",
        Role => "role",
        Channel => "channel",
        Queue => "queue",
        Control => "control",
        Obligation => "obligation",
        Compensation => "compensation",
        StepRead => "step_read",
        StepIdentityType => "step_identity_type",
    }
}

closed_vocabulary! {
    /// The step identity a `step-read` body reads (FR-828).
    pub StepIdentityField {
        Message => "message",
        Delivery => "delivery",
        Effect => "effect",
    }
}

closed_vocabulary! {
    /// The intrinsic step identity types of a `step-identity-type` body (FR-828).
    pub StepIdentityKind {
        Message => "message",
        Delivery => "delivery",
        EffectOccurrence => "effect-occurrence",
    }
}

closed_vocabulary! {
    /// The closed `claim` semantic forms.
    pub ClaimForm {
        VerificationClaim => "verification_claim",
        AnalysisClaim => "analysis_claim",
        Hyperproperty => "hyperproperty",
        SynthesisRequest => "synthesis_request",
        ProbabilisticClaim => "probabilistic_claim",
        StateGraph => "state_graph",
        StepRelation => "step_relation",
        Schedulability => "schedulability",
        ValueValidity => "value_validity",
        OperationContract => "operation_contract",
    }
}

closed_vocabulary! {
    /// The closed `correspondence` semantic forms.
    pub CorrespondenceForm {
        SourceLocus => "source_locus",
        ModelCorrespondence => "model_correspondence",
        BindingRole => "binding_role",
        ProfileCorrespondence => "profile_correspondence",
        AbstractionRelation => "abstraction_relation",
        ImplementationGuarantee => "implementation_guarantee",
        ComponentComposition => "component_composition",
    }
}

closed_vocabulary! {
    /// The closed V2 lock selection role.
    pub CheckedSelectionRole {
        Language => "language",
        Edition => "edition",
        Profile => "profile",
        BindingContract => "binding_contract",
        TemporalProfile => "temporal_profile",
        ProtocolProfile => "protocol_profile",
        AssuranceProfile => "assurance_profile",
        CompositionProfile => "composition_profile",
    }
}

closed_vocabulary! {
    /// The closed V2 capability-report disposition.
    pub CheckedCapabilityDisposition {
        Available => "available",
        Unimplemented => "unimplemented",
        Unsupported => "unsupported",
    }
}

// The vocabularies below are decoded at the reader's wire edge like the ones
// above, but nothing outside the reader names them, so they are not public.

closed_vocabulary! {
    /// The closed `term` tag of a semantic term, a frame body or an
    /// abstraction relation body (FR-208, FR-346).
    pub(in crate::checked_package) BodyTerm {
        Literal => "literal",
        Reference => "reference",
        Application => "application",
        Aggregate => "aggregate",
        Binding => "binding",
        DependencyReference => "dependency_reference",
        Frame => "frame",
        AbstractionRelation => "abstraction_relation",
        ImplementationGuarantee => "implementation_guarantee",
        ComponentComposition => "component_composition",
        ModelCorrespondence => "model_correspondence",
        StepRead => "step-read",
        StepIdentityType => "step-identity-type",
    }
}

closed_vocabulary! {
    /// The closed `literal.value_kind` vocabulary.
    pub LiteralKind {
        Boolean => "boolean",
        Integer => "integer",
        Rational => "rational",
        Quantity => "quantity",
        Decimal => "decimal",
        Float32Bits => "float32_bits",
        Float64Bits => "float64_bits",
        Text => "text",
        String => "string",
        Bytes => "bytes",
        JsonObject => "json_object",
        Uuid => "uuid",
        Timestamp => "timestamp",
        Enum => "enum",
        None => "none",
        Reference => "reference",
    }
}

closed_vocabulary! {
    /// The closed `application.operator` class vocabulary.
    pub ApplicationOperator {
        Call => "call",
        Unary => "unary",
        Binary => "binary",
        Conditional => "conditional",
        Let => "let",
        Quantify => "quantify",
        Collection => "collection",
        Query => "query",
        Convert => "convert",
        Pre => "pre",
        Present => "present",
        Value => "value",
        Deref => "deref",
        Reaches => "reaches",
        Temporal => "temporal",
        ProtocolControl => "protocol_control",
        StateTransition => "state_transition",
        Claim => "claim",
        StateClause => "state_clause",
        Case => "case",
        TemporalFormula => "temporal_formula",
        TemporalFairness => "temporal_fairness",
        Slots => "slots",
        PlaceRef => "place_ref",
    }
}

closed_vocabulary! {
    /// The closed `kind` of a frame body's `modifies` entry (FSpec FR-340
    /// `FrameModifiesEntry`).
    pub(in crate::checked_package) FrameEntryKind {
        Field => "field",
        Relationship => "relationship",
    }
}

closed_vocabulary! {
    /// The closed `clause` of a `filament.op.state.clause` application's
    /// `state_clause` member (FSpec FR-341).
    pub StateClauseKind {
        Invariant => "invariant",
        Constraint => "constraint",
        Precondition => "precondition",
        Postcondition => "postcondition",
    }
}

closed_vocabulary! {
    /// The closed law role vocabulary of the operation catalog.
    pub LawRole {
        IntegerDivision => "integer_division",
        IeeeProfile => "ieee_profile",
        TextProfile => "text_profile",
        TemporalProfile => "temporal_profile",
        ProtocolProfile => "protocol_profile",
    }
}

closed_vocabulary! {
    /// The closed operation `mode.kind` vocabulary of the operation catalog.
    pub OperationModeKind {
        Rounding => "rounding",
        TextProfile => "text_profile",
        Absence => "absence",
    }
}

closed_vocabulary! {
    /// The closed operation `member.kind` vocabulary of the operation catalog.
    pub OperationMemberKind {
        Field => "field",
        Position => "position",
        Element => "element",
        RelationshipEnd => "relationship_end",
        Operation => "operation",
        TypeArgument => "type_argument",
        ProfileOperator => "profile_operator",
        StateClause => "state_clause",
        TemporalInterval => "temporal_interval",
        Fairness => "fairness",
        History => "history",
        StepIdentityComponent => "step_identity_component",
    }
}

closed_vocabulary! {
    /// The closed cross-operand constraint vocabulary of the operation catalog.
    pub OperationConstraintKind {
        SameFamily => "same_family",
        SameType => "same_type",
        ConformingReference => "conforming_reference",
        ReferenceEdge => "reference_edge",
        SameDimension => "same_dimension",
        InnerType => "inner_type",
        MemberOf => "member_of",
        MemberFamily => "member_family",
        BoundFamily => "bound_family",
        BoundIsMember => "bound_is_member",
        CarriedMember => "carried_member",
        ExactConversion => "exact_conversion",
        RangeNarrowing => "range_narrowing",
        RationalNarrowing => "rational_narrowing",
        ScaleReduction => "scale_reduction",
        PromotesExact => "promotes_exact",
        UniformRest => "uniform_rest",
        UnionArms => "union_arms",
        PlaceSlotTerms => "place_slot_terms",
        PlaceIdentityTerms => "place_identity_terms",
        PlaceHasId => "place_has_id",
        QuantifierDomainOnly => "quantifier_domain_only",
    }
}

closed_vocabulary! {
    /// The closed temporal profile identities of FSpec FR-250's Values table.
    /// The wire word is the `identity` of a `temporal_profile` law's
    /// `definition`; the reader holds no other list of profiles.
    pub(in crate::checked_package) TemporalProfile {
        EventPositionFalseExtension => "filament.temporal.event-position.false-extension/v1",
        FixedSampleFalseExtension => "filament.temporal.fixed-sample.false-extension/v1",
        TimestampedEventFiniteWindow => "filament.temporal.timestamped-event.finite-window/v1",
        InfiniteTrace => "filament.temporal.infinite-trace/v1",
        Timed => "filament.temporal.timed/v1",
    }
}

closed_vocabulary! {
    /// The closed `fairness_kind` of a `fairness` operation member (FSpec FR-370).
    pub(in crate::checked_package) FairnessKind {
        Weak => "weak",
        Strong => "strong",
    }
}

closed_vocabulary! {
    /// The closed `granularity` of a `fairness` operation member (FSpec FR-370).
    pub(in crate::checked_package) FairnessGranularity {
        Whole => "whole",
        Each => "each",
    }
}

closed_vocabulary! {
    /// The closed `lower_end` and `upper_end` words of the timed interval form
    /// (FSpec FR-370).
    pub(in crate::checked_package) IntervalEnd {
        Closed => "closed",
        Open => "open",
    }
}

/// Which `temporal_interval` shapes a profile admits on an interval operator.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::checked_package) enum IntervalFit {
    /// Only a closed integer `{lower, upper}` interval.
    ClosedOnly,
    /// Only an unbounded (`null`) interval or the timed form (merged FSpec
    /// FR-370-AC-3 and FR-370-AC-8): an integer-form interval is neither.
    NullOrTimed,
    /// A `null`, a lower-bounded or a closed integer interval, never the timed
    /// form (merged FSpec FR-370-AC-8).
    IntegerForms,
}

impl TemporalProfile {
    /// The interval shapes this profile admits (FSpec FR-250, FR-255, FR-370).
    /// Exhaustive, so a profile added to the vocabulary must decide here.
    pub(in crate::checked_package) const fn interval_fit(self) -> IntervalFit {
        match self {
            Self::EventPositionFalseExtension
            | Self::FixedSampleFalseExtension
            | Self::TimestampedEventFiniteWindow => IntervalFit::ClosedOnly,
            Self::Timed => IntervalFit::NullOrTimed,
            Self::InfiniteTrace => IntervalFit::IntegerForms,
        }
    }

    /// Whether a clause under this profile may carry fairness references:
    /// the three bounded profiles admit none.
    pub(in crate::checked_package) const fn admits_fairness(self) -> bool {
        match self {
            Self::EventPositionFalseExtension
            | Self::FixedSampleFalseExtension
            | Self::TimestampedEventFiniteWindow => false,
            Self::InfiniteTrace | Self::Timed => true,
        }
    }
}

/// Whether a closed temporal profile admits timed protocol monitors.
///
/// The profile identity is resolved through the checked-package temporal
/// profile vocabulary. Unknown identities are not eligible. Finite and timed
/// profiles admit timed monitors; the infinite-trace profile does not.
#[implements("FR-038-AC-689")]
pub fn admits_timed_profile(identity: &str) -> bool {
    TemporalProfile::from_wire(identity)
        .is_some_and(|profile| profile != TemporalProfile::InfiniteTrace)
}

impl LawRole {
    /// The lock selection role that selects a clause/profile law, or `None`
    /// for a value role, which is closed over the catalog's `law_roles`.
    pub(in crate::checked_package) const fn selection_role(self) -> Option<CheckedSelectionRole> {
        match self {
            Self::TemporalProfile => Some(CheckedSelectionRole::TemporalProfile),
            Self::ProtocolProfile => Some(CheckedSelectionRole::ProtocolProfile),
            Self::IntegerDivision | Self::IeeeProfile | Self::TextProfile => None,
        }
    }
}

closed_vocabulary! {
    /// The sole form of the extension node family.
    pub ExtensionForm {
        ExtensionForm => "extension_form",
    }
}

closed_vocabulary! {
    /// The closed checked hybrid-model forms.
    pub HybridForm {
        Model => "hybrid_model",
        Mode => "hybrid_mode",
        Transition => "hybrid_transition",
    }
}

closed_vocabulary! {
    /// The closed checked timed-model forms.
    pub TimedModelForm {
        Model => "timed_model",
        Source => "time_source",
        Place => "clock_place",
        Reset => "clock_reset",
        Guard => "clock_guard",
        Invariant => "time_invariant",
        Urgency => "urgency",
        Constraint => "clock_constraint",
    }
}

/// A node's family together with its form, decoded once at intake. The
/// family fixes which form vocabulary applies, so a form of the wrong family
/// is unrepresentable.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum CheckedNodeKind {
    /// An extension declaration form.
    Extension(ExtensionForm),
    /// A checked hybrid model, mode or transition.
    Hybrid(HybridForm),
    /// A checked timed model, source, place or clause.
    TimedModel(TimedModelForm),
    /// A `probabilistic` node.
    Probabilistic(ProbabilisticForm),
    /// A `scalar_type` node.
    ScalarType(ScalarTypeForm),
    /// A `composite_type` node.
    CompositeType(CompositeTypeForm),
    /// A `bounded_domain` node.
    BoundedDomain(BoundedDomainForm),
    /// A `value` node.
    Value(ValueForm),
    /// An `expression` node.
    Expression(ExpressionForm),
    /// A `function` node.
    Function(FunctionForm),
    /// A `model` node.
    Model(ModelForm),
    /// A `relation` node.
    Relation(RelationForm),
    /// A `state` node.
    State(StateForm),
    /// A `temporal` node.
    Temporal(TemporalForm),
    /// A `protocol` node.
    Protocol(ProtocolForm),
    /// A `claim` node.
    Claim(ClaimForm),
    /// A `correspondence` node.
    Correspondence(CorrespondenceForm),
}

impl CheckedNodeKind {
    /// Decodes a wire form under an already decoded family; `None` when the
    /// form is not one of that family's forms.
    // Decodes the wire form under its already decoded family.
    pub fn decode(tag: CheckedNodeTag, form: &str) -> Option<Self> {
        match tag {
            CheckedNodeTag::Extension => ExtensionForm::from_wire(form).map(Self::Extension),
            CheckedNodeTag::Hybrid => HybridForm::from_wire(form).map(Self::Hybrid),
            CheckedNodeTag::TimedModel => TimedModelForm::from_wire(form).map(Self::TimedModel),
            CheckedNodeTag::Probabilistic => {
                ProbabilisticForm::from_wire(form).map(Self::Probabilistic)
            }
            CheckedNodeTag::ScalarType => ScalarTypeForm::from_wire(form).map(Self::ScalarType),
            CheckedNodeTag::CompositeType => {
                CompositeTypeForm::from_wire(form).map(Self::CompositeType)
            }
            CheckedNodeTag::BoundedDomain => {
                BoundedDomainForm::from_wire(form).map(Self::BoundedDomain)
            }
            CheckedNodeTag::Value => ValueForm::from_wire(form).map(Self::Value),
            CheckedNodeTag::Expression => ExpressionForm::from_wire(form).map(Self::Expression),
            CheckedNodeTag::Function => FunctionForm::from_wire(form).map(Self::Function),
            CheckedNodeTag::Model => ModelForm::from_wire(form).map(Self::Model),
            CheckedNodeTag::Relation => RelationForm::from_wire(form).map(Self::Relation),
            CheckedNodeTag::State => StateForm::from_wire(form).map(Self::State),
            CheckedNodeTag::Temporal => TemporalForm::from_wire(form).map(Self::Temporal),
            CheckedNodeTag::Protocol => ProtocolForm::from_wire(form).map(Self::Protocol),
            CheckedNodeTag::Claim => ClaimForm::from_wire(form).map(Self::Claim),
            CheckedNodeTag::Correspondence => {
                CorrespondenceForm::from_wire(form).map(Self::Correspondence)
            }
        }
    }

    /// The node's family.
    pub const fn tag(self) -> CheckedNodeTag {
        match self {
            Self::Extension(_) => CheckedNodeTag::Extension,
            Self::Hybrid(_) => CheckedNodeTag::Hybrid,
            Self::TimedModel(_) => CheckedNodeTag::TimedModel,
            Self::Probabilistic(_) => CheckedNodeTag::Probabilistic,
            Self::ScalarType(_) => CheckedNodeTag::ScalarType,
            Self::CompositeType(_) => CheckedNodeTag::CompositeType,
            Self::BoundedDomain(_) => CheckedNodeTag::BoundedDomain,
            Self::Value(_) => CheckedNodeTag::Value,
            Self::Expression(_) => CheckedNodeTag::Expression,
            Self::Function(_) => CheckedNodeTag::Function,
            Self::Model(_) => CheckedNodeTag::Model,
            Self::Relation(_) => CheckedNodeTag::Relation,
            Self::State(_) => CheckedNodeTag::State,
            Self::Temporal(_) => CheckedNodeTag::Temporal,
            Self::Protocol(_) => CheckedNodeTag::Protocol,
            Self::Claim(_) => CheckedNodeTag::Claim,
            Self::Correspondence(_) => CheckedNodeTag::Correspondence,
        }
    }

    /// The exact wire form.
    pub const fn form_wire(self) -> &'static str {
        match self {
            Self::Extension(form) => form.as_wire(),
            Self::Hybrid(form) => form.as_wire(),
            Self::TimedModel(form) => form.as_wire(),
            Self::Probabilistic(form) => form.as_wire(),
            Self::ScalarType(form) => form.as_wire(),
            Self::CompositeType(form) => form.as_wire(),
            Self::BoundedDomain(form) => form.as_wire(),
            Self::Value(form) => form.as_wire(),
            Self::Expression(form) => form.as_wire(),
            Self::Function(form) => form.as_wire(),
            Self::Model(form) => form.as_wire(),
            Self::Relation(form) => form.as_wire(),
            Self::State(form) => form.as_wire(),
            Self::Temporal(form) => form.as_wire(),
            Self::Protocol(form) => form.as_wire(),
            Self::Claim(form) => form.as_wire(),
            Self::Correspondence(form) => form.as_wire(),
        }
    }

    /// Whether a reference to this node kind is followed by a function body
    /// walk.
    #[implements("FR-322-AC-539")]
    #[implements("FR-038-AC-658")]
    #[implements("FR-322-AC-659")]
    pub const fn is_body_walk_node(self) -> bool {
        matches!(
            self,
            Self::Expression(_)
                | Self::Value(
                    ValueForm::RecordValue
                        | ValueForm::TupleValue
                        | ValueForm::OptionValue
                        | ValueForm::MapValue,
                )
        )
    }

    /// Every kind, family by family in schema order, forms in schema order.
    /// Walks `CheckedNodeTag::ALL` through an exhaustive match, so a new
    /// family is a compile error here too.
    pub fn all() -> Vec<Self> {
        CheckedNodeTag::ALL
            .iter()
            .flat_map(|tag| -> Vec<Self> {
                match tag {
                    CheckedNodeTag::Extension => ExtensionForm::ALL
                        .iter()
                        .copied()
                        .map(Self::Extension)
                        .collect(),
                    CheckedNodeTag::TimedModel => TimedModelForm::ALL
                        .iter()
                        .copied()
                        .map(Self::TimedModel)
                        .collect(),
                    CheckedNodeTag::Probabilistic => ProbabilisticForm::ALL
                        .iter()
                        .copied()
                        .map(Self::Probabilistic)
                        .collect(),
                    CheckedNodeTag::Hybrid => {
                        HybridForm::ALL.iter().copied().map(Self::Hybrid).collect()
                    }
                    CheckedNodeTag::ScalarType => ScalarTypeForm::ALL
                        .iter()
                        .copied()
                        .map(Self::ScalarType)
                        .collect(),
                    CheckedNodeTag::CompositeType => CompositeTypeForm::ALL
                        .iter()
                        .copied()
                        .map(Self::CompositeType)
                        .collect(),
                    CheckedNodeTag::BoundedDomain => BoundedDomainForm::ALL
                        .iter()
                        .copied()
                        .map(Self::BoundedDomain)
                        .collect(),
                    CheckedNodeTag::Value => {
                        ValueForm::ALL.iter().copied().map(Self::Value).collect()
                    }
                    CheckedNodeTag::Expression => ExpressionForm::ALL
                        .iter()
                        .copied()
                        .map(Self::Expression)
                        .collect(),
                    CheckedNodeTag::Function => FunctionForm::ALL
                        .iter()
                        .copied()
                        .map(Self::Function)
                        .collect(),
                    CheckedNodeTag::Model => {
                        ModelForm::ALL.iter().copied().map(Self::Model).collect()
                    }
                    CheckedNodeTag::Relation => RelationForm::ALL
                        .iter()
                        .copied()
                        .map(Self::Relation)
                        .collect(),
                    CheckedNodeTag::State => {
                        StateForm::ALL.iter().copied().map(Self::State).collect()
                    }
                    CheckedNodeTag::Temporal => TemporalForm::ALL
                        .iter()
                        .copied()
                        .map(Self::Temporal)
                        .collect(),
                    CheckedNodeTag::Protocol => ProtocolForm::ALL
                        .iter()
                        .copied()
                        .map(Self::Protocol)
                        .collect(),
                    CheckedNodeTag::Claim => {
                        ClaimForm::ALL.iter().copied().map(Self::Claim).collect()
                    }
                    CheckedNodeTag::Correspondence => CorrespondenceForm::ALL
                        .iter()
                        .copied()
                        .map(Self::Correspondence)
                        .collect(),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod timed_model_vocabulary_tests {
    use super::*;
    use ix_trace_rs::trace;

    #[trace("TC-048")]
    #[test]
    fn timed_model_vocabulary_matches_fspec_eight_forms() {
        let tag = CheckedNodeTag::from_wire("timed_model").expect("timed-model family");
        assert_eq!(tag, CheckedNodeTag::TimedModel);
        for form in [
            "timed_model",
            "time_source",
            "clock_place",
            "clock_reset",
            "clock_guard",
            "time_invariant",
            "urgency",
            "clock_constraint",
        ] {
            let kind = CheckedNodeKind::decode(tag, form).expect("FSpec timed-model form");
            assert_eq!(kind.tag(), tag);
            assert_eq!(kind.form_wire(), form);
        }
        assert_eq!(CheckedNodeKind::decode(tag, "hybrid_mode"), None);
        assert_eq!(CheckedNodeKind::decode(tag, "clock_rate"), None);
    }
}

#[cfg(test)]
mod from_wire_tests {
    use super::*;
    use ix_trace_rs::trace;

    /// `from_wire` inverts `as_wire` over every member of a vocabulary
    /// (including the single-variant `ExtensionForm`), and refuses any other
    /// string, including a near miss and the empty string.
    #[trace("TC-048")]
    #[test]
    fn from_wire_round_trips_every_member_and_refuses_the_rest() {
        fn check<T: Copy + Eq + core::fmt::Debug>(
            all: &[T],
            as_wire: fn(T) -> &'static str,
            from_wire: fn(&str) -> Option<T>,
        ) {
            for member in all {
                assert_eq!(from_wire(as_wire(*member)), Some(*member));
                assert_eq!(from_wire(&format!("{}x", as_wire(*member))), None);
            }
            assert_eq!(from_wire(""), None);
        }
        check(
            ExtensionForm::ALL,
            ExtensionForm::as_wire,
            ExtensionForm::from_wire,
        );
        check(HybridForm::ALL, HybridForm::as_wire, HybridForm::from_wire);
        check(
            TimedModelForm::ALL,
            TimedModelForm::as_wire,
            TimedModelForm::from_wire,
        );
        assert_eq!(ExtensionForm::ALL, &[ExtensionForm::ExtensionForm]);
        assert_eq!(
            ExtensionForm::from_wire("extension_form"),
            Some(ExtensionForm::ExtensionForm)
        );
    }
}
