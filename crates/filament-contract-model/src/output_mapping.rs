//! Target-neutral output-mapping admission, accounting, and atomic assembly
//! governed by FR-032 through FR-034 and TC-043.

use std::{
    collections::BTreeSet,
    error::Error,
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use filament_canonical::{Encode, Error as CanonicalError, FixedShape, Limits, Sink, Writer};
use serde::{Serialize, Serializer};

use crate::{
    BoundClause, BoundPackage, ClauseKind, ClauseRef, DeclarationEnvironment, ExecutionPoint,
    PackageId, SchemaVersion, SourceSpan, TypedExpression,
};

/// Initial FS06 mapping revision shared by all three target profiles.
pub const OUTPUT_MAPPING_REVISION: &str = "1-draft.1";

/// Serialize a `u64` as its decimal string, so a value past 2^53 reaches
/// `filament-canonical` as a string rather than an integer it would refuse.
fn serialize_decimal<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(value)
}

macro_rules! mapping_error_codes {
    ($( $variant:ident => $wire:literal ),+ $(,)?) => {
        /// Stable machine-readable refusal codes for output-mapping admission.
        #[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
        pub enum MappingRequestErrorCode {
            $( #[serde(rename = $wire)] $variant, )+
        }

        impl MappingRequestErrorCode {
            /// Complete closed code catalog.
            pub const ALL: &'static [Self] = &[$( Self::$variant, )+];

            /// Stable wire spelling.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $( Self::$variant => $wire, )+
                }
            }

            /// Resolve one exact stable spelling.
            pub fn from_code(value: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|code| code.as_str() == value)
            }
        }
    };
}

// Declaration order here is not incidental: STD-003 requires
// `MappingRequestErrorCode::ALL` and the registry's rows to be the same set
// in the same order (`spec/output_mapping/functional/STD-003-output-mapping-refusal-registry.md`),
// and the "Unresolved-obligation precedence" section states the
// foreign/stale/unknown order explicitly. This declaration mirrors the
// registry's three groups — Request Admission (FR-032), Accounting and
// Mapper-Seam (FR-033), Package Assembly (FR-034) — in the registry's exact
// row order; TC-051 fails closed if the two drift apart again.
mapping_error_codes! {
    InvalidSourceSelection => "invalid_source_selection",
    UnknownTargetFamily => "unknown_target_family",
    MissingTargetStandard => "missing_target_standard",
    TargetProfileMismatch => "target_profile_mismatch",
    StaleMappingRevision => "stale_mapping_revision",
    UnsupportedCapability => "unsupported_capability",
    DuplicateCapability => "duplicate_capability",
    ZeroLimit => "zero_limit",
    EmptyObligationSelection => "empty_obligation_selection",
    DuplicateObligation => "duplicate_obligation",
    InformationalObligation => "informational_obligation",
    ForeignObligation => "foreign_obligation",
    StaleObligation => "stale_obligation",
    UnknownObligation => "unknown_obligation",
    ObligationOrderMismatch => "obligation_order_mismatch",
    InvalidQualifiedReference => "invalid_qualified_reference",
    RequestLimitExceeded => "request_limit_exceeded",
    ObligationLimitExceeded => "obligation_limit_exceeded",
    ExpressionNodeLimitExceeded => "expression_node_limit_exceeded",
    NestingDepthLimitExceeded => "nesting_depth_limit_exceeded",
    MappingWorkLimitExceeded => "mapping_work_limit_exceeded",
    RecordLimitExceeded => "record_limit_exceeded",
    EmittedBytesLimitExceeded => "emitted_bytes_limit_exceeded",
    ArithmeticOverflow => "arithmetic_overflow",
    AllocationFailed => "allocation_failed",
    Cancelled => "cancelled",
    ZeroMappingWork => "zero_mapping_work",
    DuplicateDependency => "duplicate_dependency",
    InvalidDisposition => "invalid_disposition",
    CandidateObligationMismatch => "candidate_obligation_mismatch",
    CandidateSourceStateMismatch => "candidate_source_state_mismatch",
    MapperFailed => "mapper_failed",
    InvalidOutputRegion => "invalid_output_region",
    InvalidGenerator => "invalid_generator",
    InvalidObserver => "invalid_observer",
    PackagePopulationMismatch => "package_population_mismatch",
}

/// Stable fail-closed error for request admission, mapping, and package assembly.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct MappingRequestError {
    code: MappingRequestErrorCode,
    path: Box<str>,
    message: Box<str>,
}

impl MappingRequestError {
    fn new(
        code: MappingRequestErrorCode,
        path: impl Into<Box<str>>,
        message: impl Into<Box<str>>,
    ) -> Self {
        Self {
            code,
            path: path.into(),
            message: message.into(),
        }
    }

    /// Construct an operational mapper failure. Semantic non-representation
    /// must instead use an explicit refused or unrepresented candidate.
    pub fn mapper_failed(message: impl Into<String>) -> Self {
        Self::new(
            MappingRequestErrorCode::MapperFailed,
            "mapper",
            message.into(),
        )
    }

    /// Stable refusal code.
    pub const fn code(&self) -> MappingRequestErrorCode {
        self.code
    }

    /// Exact affected field path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Human-readable detail; never a source of machine semantics.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for MappingRequestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} at {}: {}",
            self.code.as_str(),
            self.path,
            self.message
        )
    }
}

impl Error for MappingRequestError {}

/// Closed FS06 output target family.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, FixedShape)]
pub enum OutputTargetFamily {
    /// OMG OCL 2.4 output.
    #[serde(rename = "ocl")]
    Ocl,
    /// Inseparable OMG SysML 2.0 and KerML 1.0 output.
    #[serde(rename = "sysml-kerml")]
    SysmlKerml,
    /// NASA FRET Classic FRETish 3.1 output.
    #[serde(rename = "fretish")]
    Fretish,
}

impl OutputTargetFamily {
    /// Parse an exact target-family spelling.
    #[ix_trace_rs::string_edge]
    pub fn parse(value: &str) -> Result<Self, MappingRequestError> {
        match value {
            "ocl" => Ok(Self::Ocl),
            "sysml-kerml" => Ok(Self::SysmlKerml),
            "fretish" => Ok(Self::Fretish),
            _ => Err(MappingRequestError::new(
                MappingRequestErrorCode::UnknownTargetFamily,
                "profile.target_family",
                "target family is not an accepted FS06 family",
            )),
        }
    }

    /// Exact target-family spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ocl => "ocl",
            Self::SysmlKerml => "sysml-kerml",
            Self::Fretish => "fretish",
        }
    }
}

/// Closed requested mapping capability catalog shared by the initial profiles.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, FixedShape)]
#[serde(rename_all = "kebab-case")]
pub enum OutputCapability {
    /// Total Boolean literals and connectives.
    Boolean,
    /// Bounded checked integer expressions.
    BoundedInteger,
    /// The bounded ConfigVersion scalar.
    ConfigVersion,
    /// Exact field reads.
    FieldRead,
    /// Exact operation pre/post contracts.
    OperationContract,
    /// Ordered duplicate-preserving Sequence queries.
    SequenceQuery,
    /// Exact SysML/KerML attribute correspondence.
    AttributeReference,
    /// SysML requirement/constraint structure.
    RequirementConstraint,
    /// FRETish state-predicate form.
    StatePredicate,
    /// FRETish same-sample response.
    ImmediateResponse,
    /// FRETish fixed-sample bounded eventual response.
    BoundedEventualResponse,
    /// FRETish exact next-timepoint response.
    NextTimepointResponse,
}

impl OutputCapability {
    /// Stable capability spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Boolean => "boolean",
            Self::BoundedInteger => "bounded-integer",
            Self::ConfigVersion => "config-version",
            Self::FieldRead => "field-read",
            Self::OperationContract => "operation-contract",
            Self::SequenceQuery => "sequence-query",
            Self::AttributeReference => "attribute-reference",
            Self::RequirementConstraint => "requirement-constraint",
            Self::StatePredicate => "state-predicate",
            Self::ImmediateResponse => "immediate-response",
            Self::BoundedEventualResponse => "bounded-eventual-response",
            Self::NextTimepointResponse => "next-timepoint-response",
        }
    }

    /// Parse one exact closed capability spelling.
    pub fn parse(value: &str) -> Result<Self, MappingRequestError> {
        [
            Self::Boolean,
            Self::BoundedInteger,
            Self::ConfigVersion,
            Self::FieldRead,
            Self::OperationContract,
            Self::SequenceQuery,
            Self::AttributeReference,
            Self::RequirementConstraint,
            Self::StatePredicate,
            Self::ImmediateResponse,
            Self::BoundedEventualResponse,
            Self::NextTimepointResponse,
        ]
        .into_iter()
        .find(|capability| capability.as_str() == value)
        .ok_or_else(|| {
            MappingRequestError::new(
                MappingRequestErrorCode::UnsupportedCapability,
                "profile.required_capabilities",
                "capability is not in the closed FS06 catalog",
            )
        })
    }

    const fn accepted_by(self, family: OutputTargetFamily) -> bool {
        match family {
            OutputTargetFamily::Ocl => matches!(
                self,
                Self::Boolean
                    | Self::BoundedInteger
                    | Self::ConfigVersion
                    | Self::FieldRead
                    | Self::OperationContract
                    | Self::SequenceQuery
            ),
            OutputTargetFamily::SysmlKerml => matches!(
                self,
                Self::Boolean
                    | Self::BoundedInteger
                    | Self::ConfigVersion
                    | Self::AttributeReference
                    | Self::RequirementConstraint
            ),
            OutputTargetFamily::Fretish => matches!(
                self,
                Self::Boolean
                    | Self::BoundedInteger
                    | Self::ConfigVersion
                    | Self::StatePredicate
                    | Self::ImmediateResponse
                    | Self::BoundedEventualResponse
                    | Self::NextTimepointResponse
            ),
        }
    }
}

/// Exact, observer-independent FS06 target profile selection.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, FixedShape)]
pub struct OutputMappingProfile {
    target_family: OutputTargetFamily,
    target_standard_refs: Vec<&'static str>,
    mapping_profile_id: &'static str,
    mapping_revision: &'static str,
    required_capabilities: Vec<OutputCapability>,
}

impl OutputMappingProfile {
    /// Validate and construct one exact FS06 family/profile selection.
    #[ix_trace_rs::string_edge]
    pub fn new(
        target_family: &str,
        target_standard_refs: Vec<&str>,
        mapping_profile_id: &str,
        mapping_revision: &str,
        required_capabilities: Vec<OutputCapability>,
    ) -> Result<Self, MappingRequestError> {
        let family = OutputTargetFamily::parse(target_family)?;
        let (accepted_refs, accepted_id): (&[&str], &str) = match family {
            OutputTargetFamily::Ocl => (&["formal/14-02-03"], "filament.output.ocl24/v1"),
            OutputTargetFamily::SysmlKerml => (
                &["formal/26-03-02", "formal/26-03-01"],
                "filament.output.sysml2-kerml1/v1",
            ),
            OutputTargetFamily::Fretish => (&["v3.1.0"], "filament.output.fretish31/v1"),
        };
        if target_standard_refs.is_empty() {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::MissingTargetStandard,
                "profile.target_standard_refs",
                "target standard reference list must not be empty",
            ));
        }
        if target_standard_refs != accepted_refs || mapping_profile_id != accepted_id {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::TargetProfileMismatch,
                "profile",
                "target family, ordered standards, and profile identity do not match",
            ));
        }
        if mapping_revision != OUTPUT_MAPPING_REVISION {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::StaleMappingRevision,
                "profile.mapping_revision",
                "mapping revision is not the accepted FS06 revision",
            ));
        }
        let mut seen = BTreeSet::new();
        for capability in &required_capabilities {
            if !seen.insert(*capability) {
                return Err(MappingRequestError::new(
                    MappingRequestErrorCode::DuplicateCapability,
                    "profile.required_capabilities",
                    "requested capability occurs more than once",
                ));
            }
            if !capability.accepted_by(family) {
                return Err(MappingRequestError::new(
                    MappingRequestErrorCode::UnsupportedCapability,
                    "profile.required_capabilities",
                    "requested capability belongs to a different target profile",
                ));
            }
        }
        let required_capabilities = seen.into_iter().collect();
        let target_standard_refs = accepted_refs.to_vec();
        let mapping_profile_id = match family {
            OutputTargetFamily::Ocl => "filament.output.ocl24/v1",
            OutputTargetFamily::SysmlKerml => "filament.output.sysml2-kerml1/v1",
            OutputTargetFamily::Fretish => "filament.output.fretish31/v1",
        };
        Ok(Self {
            target_family: family,
            target_standard_refs,
            mapping_profile_id,
            mapping_revision: OUTPUT_MAPPING_REVISION,
            required_capabilities,
        })
    }

    /// Selected target family.
    pub const fn target_family(&self) -> OutputTargetFamily {
        self.target_family
    }

    /// Ordered normative target revisions.
    pub fn target_standard_refs(&self) -> &[&'static str] {
        &self.target_standard_refs
    }

    /// Exact Filament mapping profile identity.
    pub const fn mapping_profile_id(&self) -> &'static str {
        self.mapping_profile_id
    }

    /// Exact mapping revision.
    pub const fn mapping_revision(&self) -> &'static str {
        self.mapping_revision
    }

    /// Canonically ordered closed capability set.
    pub fn required_capabilities(&self) -> &[OutputCapability] {
        &self.required_capabilities
    }
}

fn valid_selection_member(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256 && value.bytes().all(|byte| byte.is_ascii_graphic())
}

macro_rules! source_selection_type {
    ($name:ident, $doc:literal, $path:literal) => {
        #[doc = $doc]
        #[derive(Clone, Debug, Eq, PartialEq, Serialize, FixedShape)]
        pub struct $name {
            identity: Box<str>,
            revision: Box<str>,
        }

        impl $name {
            /// Construct an exact independently typed source selection.
            pub fn new(
                identity: impl Into<String>,
                revision: impl Into<String>,
            ) -> Result<Self, MappingRequestError> {
                let identity = identity.into();
                let revision = revision.into();
                if !valid_selection_member(&identity) || !valid_selection_member(&revision) {
                    return Err(MappingRequestError::new(
                        MappingRequestErrorCode::InvalidSourceSelection,
                        $path,
                        "selection identity and revision must be nonempty bounded visible ASCII",
                    ));
                }
                Ok(Self {
                    identity: identity.into_boxed_str(),
                    revision: revision.into_boxed_str(),
                })
            }

            /// Exact selected contract identity.
            pub fn identity(&self) -> &str {
                &self.identity
            }

            /// Exact immutable selected revision.
            pub fn revision(&self) -> &str {
                &self.revision
            }
        }
    };
}

source_selection_type!(
    NativeSourceSelection,
    "Exact native-source contract selection.",
    "selections.native"
);
source_selection_type!(
    ModelSourceSelection,
    "Exact authoritative model contract selection.",
    "selections.model"
);
source_selection_type!(
    SemanticSourceSelection,
    "Exact semantic-profile contract selection.",
    "selections.semantic"
);

/// Explicit aggregate resource ceilings for one mapping request.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, FixedShape)]
pub struct MappingLimits {
    #[serde(serialize_with = "serialize_decimal")]
    maximum_request_bytes: u64,
    #[serde(serialize_with = "serialize_decimal")]
    maximum_obligations: u64,
    #[serde(serialize_with = "serialize_decimal")]
    maximum_expression_nodes: u64,
    #[serde(serialize_with = "serialize_decimal")]
    maximum_nesting_depth: u64,
    #[serde(serialize_with = "serialize_decimal")]
    maximum_mapping_work: u64,
    #[serde(serialize_with = "serialize_decimal")]
    maximum_records: u64,
    #[serde(serialize_with = "serialize_decimal")]
    maximum_emitted_bytes: u64,
}

impl MappingLimits {
    /// Construct a complete limit set; no zero/default capacity is admitted.
    pub fn new(
        maximum_request_bytes: u64,
        maximum_obligations: u64,
        maximum_expression_nodes: u64,
        maximum_nesting_depth: u64,
        maximum_mapping_work: u64,
        maximum_records: u64,
        maximum_emitted_bytes: u64,
    ) -> Result<Self, MappingRequestError> {
        if [
            maximum_request_bytes,
            maximum_obligations,
            maximum_expression_nodes,
            maximum_nesting_depth,
            maximum_mapping_work,
            maximum_records,
            maximum_emitted_bytes,
        ]
        .contains(&0)
        {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::ZeroLimit,
                "limits",
                "every output-mapping limit must be positive",
            ));
        }
        Ok(Self {
            maximum_request_bytes,
            maximum_obligations,
            maximum_expression_nodes,
            maximum_nesting_depth,
            maximum_mapping_work,
            maximum_records,
            maximum_emitted_bytes,
        })
    }

    /// Maximum canonical semantic request bytes.
    pub const fn maximum_request_bytes(&self) -> u64 {
        self.maximum_request_bytes
    }
    /// Maximum selected obligations.
    pub const fn maximum_obligations(&self) -> u64 {
        self.maximum_obligations
    }
    /// Maximum aggregate checked expression nodes.
    pub const fn maximum_expression_nodes(&self) -> u64 {
        self.maximum_expression_nodes
    }
    /// Maximum nesting depth of any selected expression.
    pub const fn maximum_nesting_depth(&self) -> u64 {
        self.maximum_nesting_depth
    }
    /// Maximum target mapper work units.
    pub const fn maximum_mapping_work(&self) -> u64 {
        self.maximum_mapping_work
    }
    /// Maximum mapping records.
    pub const fn maximum_records(&self) -> u64 {
        self.maximum_records
    }
    /// Maximum emitted target bytes.
    pub const fn maximum_emitted_bytes(&self) -> u64 {
        self.maximum_emitted_bytes
    }
}

/// Closed dependency domains retained by a mapping record.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, FixedShape)]
#[serde(rename_all = "snake_case")]
pub enum MappingDependencyKind {
    /// Native or target semantic selection.
    Semantic,
    /// Authoritative model selection.
    Model,
    /// Type correspondence.
    Type,
    /// Unit correspondence.
    Unit,
    /// Execution-anchor correspondence.
    Anchor,
    /// Capture identity or instant.
    Capture,
    /// Clock correspondence.
    Clock,
    /// History correspondence.
    History,
    /// Observation result or authority fact.
    Observation,
    /// Protocol or other selected result.
    Result,
}

/// Exact owner-qualified dependency actually used for one mapping decision.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, FixedShape)]
pub struct MappingDependencyRef {
    kind: MappingDependencyKind,
    owner: Box<str>,
    identity: Box<str>,
    revision: Box<str>,
}

impl MappingDependencyRef {
    /// Construct an exact typed dependency reference.
    pub fn new(
        kind: MappingDependencyKind,
        owner: impl Into<String>,
        identity: impl Into<String>,
        revision: impl Into<String>,
    ) -> Result<Self, MappingRequestError> {
        let owner = owner.into();
        let identity = identity.into();
        let revision = revision.into();
        validate_qualified_members(&owner, &identity, &revision, "dependencies")?;
        Ok(Self {
            kind,
            owner: owner.into_boxed_str(),
            identity: identity.into_boxed_str(),
            revision: revision.into_boxed_str(),
        })
    }

    /// Dependency domain.
    pub const fn kind(&self) -> MappingDependencyKind {
        self.kind
    }

    /// Exact owner identity.
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// Exact owner-local contract or fact identity.
    pub fn identity(&self) -> &str {
        &self.identity
    }

    /// Exact immutable owner revision.
    pub fn revision(&self) -> &str {
        &self.revision
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, FixedShape)]
struct QualifiedMappingCode {
    owner: Box<str>,
    contract: Box<str>,
    revision: Box<str>,
    code: Box<str>,
}

impl QualifiedMappingCode {
    fn new(
        owner: impl Into<String>,
        contract: impl Into<String>,
        revision: impl Into<String>,
        code: impl Into<String>,
        path: &'static str,
    ) -> Result<Self, MappingRequestError> {
        let owner = owner.into();
        let contract = contract.into();
        let revision = revision.into();
        let code = code.into();
        validate_qualified_members(&owner, &contract, &revision, path)?;
        if !valid_selection_member(&code) {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::InvalidQualifiedReference,
                path,
                "qualified condition or cause code is invalid",
            ));
        }
        Ok(Self {
            owner: owner.into_boxed_str(),
            contract: contract.into_boxed_str(),
            revision: revision.into_boxed_str(),
            code: code.into_boxed_str(),
        })
    }
}

macro_rules! qualified_code_type {
    ($name:ident, $doc:literal, $path:literal) => {
        #[doc = $doc]
        #[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, FixedShape)]
        #[serde(transparent)]
        pub struct $name(QualifiedMappingCode);

        impl $name {
            /// Construct an exact owner-qualified machine code.
            pub fn new(
                owner: impl Into<String>,
                contract: impl Into<String>,
                revision: impl Into<String>,
                code: impl Into<String>,
            ) -> Result<Self, MappingRequestError> {
                QualifiedMappingCode::new(owner, contract, revision, code, $path).map(Self)
            }

            /// Exact owner identity.
            pub fn owner(&self) -> &str {
                &self.0.owner
            }

            /// Exact selected contract identity.
            pub fn contract(&self) -> &str {
                &self.0.contract
            }

            /// Exact immutable contract revision.
            pub fn revision(&self) -> &str {
                &self.0.revision
            }

            /// Exact machine-readable code.
            pub fn code(&self) -> &str {
                &self.0.code
            }
        }
    };
}

qualified_code_type!(
    MappingCondition,
    "Exact retained condition under which a conditional mapping holds.",
    "candidate.conditions"
);
qualified_code_type!(
    MappingCause,
    "Exact retained cause for unrepresented or refused mapping behavior.",
    "candidate.causes"
);

/// Closed observation-adequacy vocabulary from FR-245.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, FixedShape)]
pub enum ObservationAdequacyState {
    /// Required observations are present.
    #[serde(rename = "adequate")]
    Adequate,
    /// Required observations are missing.
    #[serde(rename = "inadequate")]
    Inadequate,
    /// Adequacy is unknown.
    #[serde(rename = "unknown")]
    Unknown,
    /// Adequacy was not assessed.
    #[serde(rename = "not-assessed")]
    NotAssessed,
}

/// Exact owner-qualified observation-adequacy fact.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, FixedShape)]
pub struct ObservationAdequacyRef {
    owner: Box<str>,
    contract: Box<str>,
    revision: Box<str>,
    state: ObservationAdequacyState,
}

impl ObservationAdequacyRef {
    /// Construct a qualified observation-adequacy fact.
    pub fn new(
        owner: impl Into<String>,
        contract: impl Into<String>,
        revision: impl Into<String>,
        state: ObservationAdequacyState,
    ) -> Result<Self, MappingRequestError> {
        let owner = owner.into();
        let contract = contract.into();
        let revision = revision.into();
        validate_qualified_members(&owner, &contract, &revision, "observation_adequacy")?;
        Ok(Self {
            owner: owner.into_boxed_str(),
            contract: contract.into_boxed_str(),
            revision: revision.into_boxed_str(),
            state,
        })
    }

    /// Exact adequacy state.
    pub const fn state(&self) -> ObservationAdequacyState {
        self.state
    }

    /// Exact owner identity.
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// Exact selected contract identity.
    pub fn contract(&self) -> &str {
        &self.contract
    }

    /// Exact immutable contract revision.
    pub fn revision(&self) -> &str {
        &self.revision
    }
}

/// Closed protocol-adequacy vocabulary from FR-246.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, FixedShape)]
pub enum ProtocolAdequacyState {
    /// Exact declared obligation/case set was demonstrated.
    #[serde(rename = "demonstrated")]
    Demonstrated,
    /// Exact declared obligation/case set was not demonstrated.
    #[serde(rename = "not-demonstrated")]
    NotDemonstrated,
    /// Declared obligation/case set does not apply.
    #[serde(rename = "inapplicable")]
    Inapplicable,
    /// Adequacy is unknown.
    #[serde(rename = "unknown")]
    Unknown,
}

/// Exact owner-qualified protocol-adequacy fact, disjoint by type from observation adequacy.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, FixedShape)]
pub struct ProtocolAdequacyRef {
    owner: Box<str>,
    contract: Box<str>,
    revision: Box<str>,
    state: ProtocolAdequacyState,
}

impl ProtocolAdequacyRef {
    /// Construct a qualified protocol-adequacy fact.
    pub fn new(
        owner: impl Into<String>,
        contract: impl Into<String>,
        revision: impl Into<String>,
        state: ProtocolAdequacyState,
    ) -> Result<Self, MappingRequestError> {
        let owner = owner.into();
        let contract = contract.into();
        let revision = revision.into();
        validate_qualified_members(&owner, &contract, &revision, "protocol_adequacy")?;
        Ok(Self {
            owner: owner.into_boxed_str(),
            contract: contract.into_boxed_str(),
            revision: revision.into_boxed_str(),
            state,
        })
    }

    /// Exact adequacy state.
    pub const fn state(&self) -> ProtocolAdequacyState {
        self.state
    }

    /// Exact owner identity.
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// Exact selected contract identity.
    pub fn contract(&self) -> &str {
        &self.contract
    }

    /// Exact immutable contract revision.
    pub fn revision(&self) -> &str {
        &self.revision
    }
}

/// Closed per-obligation mapping disposition from FR-269.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, FixedShape)]
#[serde(rename_all = "snake_case")]
pub enum MappingDisposition {
    /// Every required fact is represented without retained semantic loss.
    Preserved,
    /// Representation is valid only under retained conditions.
    Conditional,
    /// Source fact is retained but has no target representation.
    Unrepresented,
    /// Mapping was explicitly refused with no substitute output.
    Refused,
}

/// One nonempty half-open target byte region.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, FixedShape)]
pub struct OutputByteRegion {
    #[serde(serialize_with = "serialize_decimal")]
    start: u64,
    #[serde(serialize_with = "serialize_decimal")]
    end: u64,
}

impl OutputByteRegion {
    /// Construct a nonempty half-open byte interval.
    pub fn new(start: u64, end: u64) -> Result<Self, MappingRequestError> {
        if start >= end {
            Err(MappingRequestError::new(
                MappingRequestErrorCode::InvalidOutputRegion,
                "candidate.output_regions",
                "output region must be a nonempty increasing half-open interval",
            ))
        } else {
            Ok(Self { start, end })
        }
    }

    /// Inclusive start byte offset.
    pub const fn start(self) -> u64 {
        self.start
    }

    /// Exclusive end byte offset.
    pub const fn end(self) -> u64 {
        self.end
    }

    fn shifted(self, offset: u64) -> Result<Self, MappingRequestError> {
        let start = self.start.checked_add(offset).ok_or_else(|| {
            MappingRequestError::new(
                MappingRequestErrorCode::ArithmeticOverflow,
                "record.output_regions.start",
                "absolute output-region start overflowed",
            )
        })?;
        let end = self.end.checked_add(offset).ok_or_else(|| {
            MappingRequestError::new(
                MappingRequestErrorCode::ArithmeticOverflow,
                "record.output_regions.end",
                "absolute output-region end overflowed",
            )
        })?;
        Self::new(start, end)
    }
}

/// Source assessment state retained independently from mapping disposition.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, FixedShape)]
#[serde(rename_all = "snake_case")]
pub enum SourceFactState {
    /// The exact source fact is available for mapping.
    Ready,
    /// The source assessment remains pending.
    Pending,
    /// The source assessment is incomplete.
    Incomplete,
    /// The source assessment was refused.
    Refused,
}

/// One exact requested source obligation and its retained source state.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, FixedShape)]
pub struct RequestedMappingObligation {
    identity: ClauseRef,
    source_state: SourceFactState,
}

impl RequestedMappingObligation {
    /// Construct a typed request member; package resolution occurs on admission.
    pub fn new(identity: ClauseRef, source_state: SourceFactState) -> Self {
        Self {
            identity,
            source_state,
        }
    }

    /// Exact requested clause identity.
    pub fn identity(&self) -> &ClauseRef {
        &self.identity
    }

    /// Exact retained source assessment state.
    pub const fn source_state(&self) -> SourceFactState {
        self.source_state
    }
}

/// Request-time cancellation state, checked before any mapper dispatch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MappingCancellation {
    /// Continue admission.
    Active,
    /// Refuse admission without exposing target output.
    Cancelled,
}

/// Shared cancellation token checked between every coordinator stage.
#[derive(Clone, Debug, Default)]
pub struct MappingCancellationToken(Arc<AtomicBool>);

impl MappingCancellationToken {
    /// Construct an active token.
    pub fn new() -> Self {
        Self::default()
    }

    /// Request cancellation. Cancellation is monotonic.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Named allocation boundaries for deterministic fault qualification. The
/// type exists in every build, because the mapping pipeline marks each
/// boundary, but it is public only under the test-only `fault-injection`
/// feature: it names internal allocation sites and is not part of the stable
/// surface (FR-019).
mod allocation {
    /// Deterministic allocation boundary used only to qualify all-or-nothing behavior.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum MappingAllocationPoint {
        /// Request obligation population.
        RequestObligations,
        /// Request canonical material.
        RequestMaterial,
        /// Complete mapping record population.
        MappingRecords,
        /// Complete mapping fragment population.
        MappingFragments,
        /// Absolute region population.
        MappingRegions,
        /// Final target byte buffer.
        TargetBytes,
        /// Final immutable record population.
        PackageRecords,
        /// Package material.
        PackageMaterial,
    }

    impl MappingAllocationPoint {
        pub(super) const fn path(self) -> &'static str {
            match self {
                Self::RequestObligations => "request.obligations",
                Self::RequestMaterial => "request.material",
                Self::MappingRecords => "mapping.records",
                Self::MappingFragments => "mapping.fragments",
                Self::MappingRegions => "record.output_regions",
                Self::TargetBytes => "package.target_bytes",
                Self::PackageRecords => "package.records",
                Self::PackageMaterial => "package",
            }
        }
    }
}

#[cfg(feature = "fault-injection")]
pub use allocation::MappingAllocationPoint;
#[cfg(not(feature = "fault-injection"))]
use allocation::MappingAllocationPoint;

/// Non-semantic execution control: a caller-owned monotonic cancellation token,
/// checked between pipeline stages. Under the test-only `fault-injection`
/// feature it can also inject one deterministic allocation failure.
#[derive(Clone, Debug, Default)]
pub struct MappingExecutionControl {
    cancellation: MappingCancellationToken,
    allocation_failure: Option<MappingAllocationPoint>,
}

impl MappingExecutionControl {
    /// Active control with no injected allocation failure.
    pub fn active() -> Self {
        Self::default()
    }

    /// Already-cancelled control.
    pub fn cancelled() -> Self {
        let control = Self::active();
        control.cancellation.cancel();
        control
    }

    /// Use a caller-owned monotonic cancellation token.
    pub fn with_token(cancellation: MappingCancellationToken) -> Self {
        Self {
            cancellation,
            allocation_failure: None,
        }
    }

    /// Deterministically inject one allocation failure for local qualification.
    /// Test-only: present only under the `fault-injection` feature, which is
    /// outside the stable surface (FR-019).
    #[cfg(feature = "fault-injection")]
    pub fn fail_allocation_at(point: MappingAllocationPoint) -> Self {
        Self {
            cancellation: MappingCancellationToken::new(),
            allocation_failure: Some(point),
        }
    }

    fn from_snapshot(cancellation: MappingCancellation) -> Self {
        match cancellation {
            MappingCancellation::Active => Self::active(),
            MappingCancellation::Cancelled => Self::cancelled(),
        }
    }

    fn check_cancelled(&self, path: &'static str) -> Result<(), MappingRequestError> {
        if self.cancellation.is_cancelled() {
            Err(MappingRequestError::new(
                MappingRequestErrorCode::Cancelled,
                path,
                "output mapping was cancelled",
            ))
        } else {
            Ok(())
        }
    }

    fn allocate(&self, point: MappingAllocationPoint) -> Result<(), MappingRequestError> {
        if self.allocation_failure == Some(point) {
            Err(MappingRequestError::new(
                MappingRequestErrorCode::AllocationFailed,
                point.path(),
                "deterministic allocation failure",
            ))
        } else {
            Ok(())
        }
    }
}

/// Exact source-package reference retained by an admitted request.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, FixedShape)]
pub struct MappingSourcePackageRef {
    package: PackageId,
    schema_version: SchemaVersion,
}

impl MappingSourcePackageRef {
    /// Source package namespace.
    pub fn package(&self) -> &PackageId {
        &self.package
    }

    /// Strict package schema version.
    pub const fn schema_version(&self) -> SchemaVersion {
        self.schema_version
    }
}

/// Immutable obligation view passed to a target mapper after admission.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdmittedMappingObligation {
    clause: BoundClause,
    source_state: SourceFactState,
}

impl AdmittedMappingObligation {
    /// Exact source clause identity.
    pub fn identity(&self) -> &ClauseRef {
        self.clause.identity()
    }

    /// Strict checked bound clause.
    pub fn clause(&self) -> &BoundClause {
        &self.clause
    }

    /// Exact retained source state.
    pub const fn source_state(&self) -> SourceFactState {
        self.source_state
    }
}

/// Remaining aggregate mapping-work budget presented to one mapper invocation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MappingWorkBudget {
    remaining: u64,
}

impl MappingWorkBudget {
    /// Work units still available before this invocation.
    pub const fn remaining(self) -> u64 {
        self.remaining
    }
}

/// Target-neutral candidate returned by exactly one selected mapper.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MappingCandidate {
    obligation: ClauseRef,
    source_state: SourceFactState,
    fragment: Vec<u8>,
    local_regions: Vec<OutputByteRegion>,
    dependencies: Vec<MappingDependencyRef>,
    disposition: MappingDisposition,
    conditions: Vec<MappingCondition>,
    causes: Vec<MappingCause>,
    observation_adequacy: Option<ObservationAdequacyRef>,
    protocol_adequacy: Option<ProtocolAdequacyRef>,
    work: u64,
}

impl MappingCandidate {
    /// Validate one local mapper result before common accounting.
    // Every argument is a distinct FR-298 identity axis and must be supplied atomically.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        obligation: ClauseRef,
        source_state: SourceFactState,
        fragment: Vec<u8>,
        local_regions: Vec<OutputByteRegion>,
        dependencies: Vec<MappingDependencyRef>,
        disposition: MappingDisposition,
        conditions: Vec<MappingCondition>,
        causes: Vec<MappingCause>,
        observation_adequacy: Option<ObservationAdequacyRef>,
        protocol_adequacy: Option<ProtocolAdequacyRef>,
        work: u64,
    ) -> Result<Self, MappingRequestError> {
        if work == 0 {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::ZeroMappingWork,
                "candidate.work",
                "every mapper invocation must account for positive work",
            ));
        }
        let fragment_text = std::str::from_utf8(&fragment).map_err(|_| {
            MappingRequestError::new(
                MappingRequestErrorCode::InvalidOutputRegion,
                "candidate.fragment",
                "initial FS06 target fragments must be UTF-8",
            )
        })?;
        let fragment_len = u64::try_from(fragment.len()).map_err(|_| {
            MappingRequestError::new(
                MappingRequestErrorCode::ArithmeticOverflow,
                "candidate.fragment",
                "fragment byte count exceeds the supported integer range",
            )
        })?;
        let mut previous_end = 0_u64;
        for region in &local_regions {
            if region.end > fragment_len || region.start < previous_end {
                return Err(MappingRequestError::new(
                    MappingRequestErrorCode::InvalidOutputRegion,
                    "candidate.output_regions",
                    "local regions must be ordered, nonoverlapping, and within the fragment",
                ));
            }
            let start = usize::try_from(region.start).map_err(|_| {
                MappingRequestError::new(
                    MappingRequestErrorCode::ArithmeticOverflow,
                    "candidate.output_regions.start",
                    "region start exceeds the platform index range",
                )
            })?;
            let end = usize::try_from(region.end).map_err(|_| {
                MappingRequestError::new(
                    MappingRequestErrorCode::ArithmeticOverflow,
                    "candidate.output_regions.end",
                    "region end exceeds the platform index range",
                )
            })?;
            if !fragment_text.is_char_boundary(start) || !fragment_text.is_char_boundary(end) {
                return Err(MappingRequestError::new(
                    MappingRequestErrorCode::InvalidOutputRegion,
                    "candidate.output_regions",
                    "output regions must align to UTF-8 code point boundaries",
                ));
            }
            previous_end = region.end;
        }
        let mut unique_dependencies = BTreeSet::new();
        if dependencies
            .iter()
            .any(|dependency| !unique_dependencies.insert(dependency.clone()))
        {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::DuplicateDependency,
                "candidate.dependencies",
                "candidate dependencies must be exact and unique",
            ));
        }
        let represented = !fragment.is_empty() && !local_regions.is_empty();
        let source_ready = source_state == SourceFactState::Ready;
        let valid_disposition = match disposition {
            MappingDisposition::Preserved => {
                source_ready && represented && conditions.is_empty() && causes.is_empty()
            }
            MappingDisposition::Conditional => {
                source_ready && represented && !conditions.is_empty()
            }
            MappingDisposition::Unrepresented | MappingDisposition::Refused => {
                fragment.is_empty()
                    && local_regions.is_empty()
                    && conditions.is_empty()
                    && !causes.is_empty()
            }
        };
        if !valid_disposition {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::InvalidDisposition,
                "candidate.disposition",
                "candidate disposition, source state, output, conditions, and causes disagree",
            ));
        }
        Ok(Self {
            obligation,
            source_state,
            fragment,
            local_regions,
            dependencies,
            disposition,
            conditions,
            causes,
            observation_adequacy,
            protocol_adequacy,
            work,
        })
    }

    /// Exact source obligation claimed by this candidate.
    pub fn obligation(&self) -> &ClauseRef {
        &self.obligation
    }

    /// Retained source fact state.
    pub const fn source_state(&self) -> SourceFactState {
        self.source_state
    }

    /// Deterministic UTF-8 target fragment bytes.
    pub fn fragment(&self) -> &[u8] {
        &self.fragment
    }

    /// Ordered local half-open byte regions.
    pub fn local_regions(&self) -> &[OutputByteRegion] {
        &self.local_regions
    }

    /// Exact dependencies actually used.
    pub fn dependencies(&self) -> &[MappingDependencyRef] {
        &self.dependencies
    }

    /// Explicit mapping disposition.
    pub const fn disposition(&self) -> MappingDisposition {
        self.disposition
    }

    /// Ordered retained conditions.
    pub fn conditions(&self) -> &[MappingCondition] {
        &self.conditions
    }

    /// Ordered retained causes.
    pub fn causes(&self) -> &[MappingCause] {
        &self.causes
    }

    /// Separately typed observation-adequacy fact, when supplied.
    pub fn observation_adequacy(&self) -> Option<&ObservationAdequacyRef> {
        self.observation_adequacy.as_ref()
    }

    /// Separately typed protocol-adequacy fact, when supplied.
    pub fn protocol_adequacy(&self) -> Option<&ProtocolAdequacyRef> {
        self.protocol_adequacy.as_ref()
    }

    /// Charged mapper work units.
    pub const fn work(&self) -> u64 {
        self.work
    }
}

/// Target-specific correspondence seam consumed by the common coordinator.
pub trait OutputMapper {
    /// Exact profile implemented by this mapper instance.
    fn profile(&self) -> &OutputMappingProfile;

    /// Map one admitted obligation exactly once within the presented budget.
    fn map_obligation(
        &mut self,
        obligation: &AdmittedMappingObligation,
        budget: MappingWorkBudget,
    ) -> Result<MappingCandidate, MappingRequestError>;
}

/// Exact source identity and semantic content bound into a mapping record.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct MappingRecordSource {
    identity: ClauseRef,
    source_order: u32,
    kind: ClauseKind,
    anchor: ExecutionPoint,
    source: SourceSpan,
    environment: DeclarationEnvironment,
    expression: TypedExpression,
}

impl MappingRecordSource {
    fn from_clause(clause: &BoundClause) -> Self {
        Self {
            identity: clause.identity().clone(),
            source_order: clause.source_order(),
            kind: clause.kind(),
            anchor: clause.anchor().clone(),
            source: clause.source().clone(),
            environment: clause.environment().clone(),
            expression: clause.expression().clone(),
        }
    }

    /// Exact source clause identity.
    pub fn identity(&self) -> &ClauseRef {
        &self.identity
    }

    /// Zero-based authored order of the source obligation.
    pub const fn source_order(&self) -> u32 {
        self.source_order
    }

    /// Exact executable clause kind.
    pub const fn kind(&self) -> ClauseKind {
        self.kind
    }

    /// Exact execution anchor.
    pub fn anchor(&self) -> &ExecutionPoint {
        &self.anchor
    }

    /// Exact source region.
    pub fn source(&self) -> &SourceSpan {
        &self.source
    }

    /// Checked declaration environment of the source obligation.
    pub fn environment(&self) -> &DeclarationEnvironment {
        &self.environment
    }

    /// Checked expression of the source obligation.
    pub fn expression(&self) -> &TypedExpression {
        &self.expression
    }
}

impl Encode for MappingRecordSource {
    fn encode_into<S: Sink + ?Sized>(
        &self,
        writer: &mut Writer<'_, S>,
    ) -> Result<(), CanonicalError> {
        writer.begin_object()?;
        writer.name("anchor")?;
        writer.serialize(&self.anchor)?;
        writer.name("environment")?;
        self.environment.encode_into(writer)?;
        writer.name("expression")?;
        self.expression.encode_into(writer)?;
        writer.name("identity")?;
        writer.serialize(&self.identity)?;
        writer.name("kind")?;
        writer.serialize(&self.kind)?;
        writer.name("source")?;
        writer.serialize(&self.source)?;
        writer.name("source_order")?;
        writer.serialize(&self.source_order)?;
        writer.end_object()
    }
}

/// Immutable FR-298 mapping record.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct OutputMappingRecord {
    source: MappingRecordSource,
    source_state: SourceFactState,
    dependencies: Vec<MappingDependencyRef>,
    target_profile: OutputMappingProfile,
    disposition: MappingDisposition,
    conditions: Vec<MappingCondition>,
    causes: Vec<MappingCause>,
    output_regions: Vec<OutputByteRegion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    observation_adequacy: Option<ObservationAdequacyRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    protocol_adequacy: Option<ProtocolAdequacyRef>,
}

impl OutputMappingRecord {
    /// Exact source obligation and semantic content.
    pub fn source(&self) -> &MappingRecordSource {
        &self.source
    }

    /// Retained source assessment state.
    pub const fn source_state(&self) -> SourceFactState {
        self.source_state
    }

    /// Exact ordered dependencies actually used.
    pub fn dependencies(&self) -> &[MappingDependencyRef] {
        &self.dependencies
    }

    /// Exact target profile.
    pub fn target_profile(&self) -> &OutputMappingProfile {
        &self.target_profile
    }

    /// Explicit loss disposition.
    pub const fn disposition(&self) -> MappingDisposition {
        self.disposition
    }

    /// Ordered retained conditions.
    pub fn conditions(&self) -> &[MappingCondition] {
        &self.conditions
    }

    /// Ordered retained causes.
    pub fn causes(&self) -> &[MappingCause] {
        &self.causes
    }

    /// Ordered absolute half-open output regions.
    pub fn output_regions(&self) -> &[OutputByteRegion] {
        &self.output_regions
    }

    /// Separately typed observation adequacy, when present.
    pub fn observation_adequacy(&self) -> Option<&ObservationAdequacyRef> {
        self.observation_adequacy.as_ref()
    }

    /// Separately typed protocol adequacy, when present.
    pub fn protocol_adequacy(&self) -> Option<&ProtocolAdequacyRef> {
        self.protocol_adequacy.as_ref()
    }
}

/// Complete all-or-nothing candidate and record population ready for assembly.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompletedMappings {
    request: AdmittedMappingRequest,
    records: Vec<OutputMappingRecord>,
    fragments: Vec<Vec<u8>>,
    mapping_work: u64,
    emitted_bytes: u64,
}

impl CompletedMappings {
    /// Exact admitted request that produced this complete population.
    pub fn request(&self) -> &AdmittedMappingRequest {
        &self.request
    }

    /// One record for every admitted obligation in source order.
    pub fn records(&self) -> &[OutputMappingRecord] {
        &self.records
    }

    /// Exact aggregate work charged by all mapper invocations.
    pub const fn mapping_work(&self) -> u64 {
        self.mapping_work
    }

    /// Exact aggregate fragment bytes awaiting atomic assembly.
    pub const fn emitted_bytes(&self) -> u64 {
        self.emitted_bytes
    }
}

/// Rust generator identity retained by a generated-output package: the owner
/// that produced it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, FixedShape)]
pub struct OutputGeneratorIdentity {
    owner: Box<str>,
}

impl OutputGeneratorIdentity {
    /// Construct a bounded generator identity.
    pub fn new(owner: impl Into<String>) -> Result<Self, MappingRequestError> {
        let owner = owner.into();
        if !valid_selection_member(&owner) {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::InvalidGenerator,
                "generator",
                "generator owner must be bounded visible ASCII",
            ));
        }
        Ok(Self {
            owner: owner.into_boxed_str(),
        })
    }

    /// Generator owner identity.
    pub fn owner(&self) -> &str {
        &self.owner
    }
}

/// Complete immutable target bytes and correspondence records from one request.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct GeneratedOutputPackage {
    source_package: MappingSourcePackageRef,
    target_profile: OutputMappingProfile,
    generator: OutputGeneratorIdentity,
    target_bytes: Box<[u8]>,
    records: Vec<OutputMappingRecord>,
    limits: MappingLimits,
}

impl GeneratedOutputPackage {
    /// Exact source-package name.
    pub fn source_package(&self) -> &MappingSourcePackageRef {
        &self.source_package
    }

    /// Exact target profile.
    pub fn target_profile(&self) -> &OutputMappingProfile {
        &self.target_profile
    }

    /// Exact generator identity.
    pub fn generator(&self) -> &OutputGeneratorIdentity {
        &self.generator
    }

    /// Immutable generated target bytes.
    pub fn target_bytes(&self) -> &[u8] {
        &self.target_bytes
    }

    /// Complete ordered mapping records.
    pub fn records(&self) -> &[OutputMappingRecord] {
        &self.records
    }

    /// Exact limits admitted for this generation.
    pub fn limits(&self) -> &MappingLimits {
        &self.limits
    }
}

#[derive(Serialize)]
struct GeneratedOutputPackageMaterial<'a> {
    source_package: &'a MappingSourcePackageRef,
    target_profile: &'a OutputMappingProfile,
    generator: &'a OutputGeneratorIdentity,
    target_bytes: &'a str,
    records: &'a [OutputMappingRecord],
    limits: &'a MappingLimits,
}

impl Encode for GeneratedOutputPackageMaterial<'_> {
    fn encode_into<S: Sink + ?Sized>(
        &self,
        writer: &mut Writer<'_, S>,
    ) -> Result<(), CanonicalError> {
        writer.begin_object()?;
        writer.name("generator")?;
        writer.serialize(self.generator)?;
        writer.name("limits")?;
        writer.serialize(self.limits)?;
        writer.name("records")?;
        writer.begin_array()?;
        for record in self.records {
            MappingRecordMaterial::from_record(record).encode_into(writer)?;
        }
        writer.end_array()?;
        writer.name("source_package")?;
        writer.serialize(self.source_package)?;
        writer.name("target_bytes")?;
        writer.string(self.target_bytes)?;
        writer.name("target_profile")?;
        writer.serialize(self.target_profile)?;
        writer.end_object()
    }
}

/// Atomically assemble one deterministic generated-output package.
pub fn assemble_output_package(
    completed: &CompletedMappings,
    generator: OutputGeneratorIdentity,
    control: &MappingExecutionControl,
) -> Result<GeneratedOutputPackage, MappingRequestError> {
    control.check_cancelled("package")?;
    let request = completed.request();
    let count = request.obligations().len();
    if completed.records.len() != count || completed.fragments.len() != count {
        return Err(MappingRequestError::new(
            MappingRequestErrorCode::PackagePopulationMismatch,
            "package.records",
            "completed mapping population does not match the admitted obligations",
        ));
    }
    for ((record, fragment), obligation) in completed
        .records
        .iter()
        .zip(&completed.fragments)
        .zip(request.obligations())
    {
        if record.source().identity() != obligation.identity()
            || record.source_state() != obligation.source_state()
            || record.target_profile() != request.profile()
            || (fragment.is_empty() && !record.output_regions().is_empty())
        {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::PackagePopulationMismatch,
                "package.records",
                "mapping record, fragment, and admitted obligation disagree",
            ));
        }
    }

    control.allocate(MappingAllocationPoint::TargetBytes)?;
    let target_capacity = usize::try_from(completed.emitted_bytes).map_err(|_| {
        MappingRequestError::new(
            MappingRequestErrorCode::ArithmeticOverflow,
            "package.target_bytes",
            "emitted byte count exceeds the platform index range",
        )
    })?;
    let mut target_bytes = Vec::new();
    target_bytes
        .try_reserve_exact(target_capacity)
        .map_err(|_| {
            MappingRequestError::new(
                MappingRequestErrorCode::AllocationFailed,
                "package.target_bytes",
                "target byte allocation failed",
            )
        })?;
    for fragment in &completed.fragments {
        control.check_cancelled("package.target_bytes")?;
        target_bytes.extend_from_slice(fragment);
    }
    if target_bytes.len() != target_capacity {
        return Err(MappingRequestError::new(
            MappingRequestErrorCode::PackagePopulationMismatch,
            "package.target_bytes",
            "assembled target bytes do not match the accounted byte count",
        ));
    }
    let target_text = std::str::from_utf8(&target_bytes).map_err(|_| {
        MappingRequestError::new(
            MappingRequestErrorCode::InvalidOutputRegion,
            "package.target_bytes",
            "initial FS06 generated target bytes must be UTF-8",
        )
    })?;
    let mut fragment_start = 0_u64;
    for (record, fragment) in completed.records.iter().zip(&completed.fragments) {
        let fragment_len = u64::try_from(fragment.len()).map_err(|_| {
            MappingRequestError::new(
                MappingRequestErrorCode::ArithmeticOverflow,
                "package.target_bytes",
                "fragment byte count exceeds the supported integer range",
            )
        })?;
        let fragment_end = fragment_start.checked_add(fragment_len).ok_or_else(|| {
            MappingRequestError::new(
                MappingRequestErrorCode::ArithmeticOverflow,
                "package.target_bytes",
                "fragment boundary arithmetic overflowed",
            )
        })?;
        let mut previous_end = fragment_start;
        for region in record.output_regions() {
            let start = usize::try_from(region.start()).map_err(|_| {
                MappingRequestError::new(
                    MappingRequestErrorCode::ArithmeticOverflow,
                    "package.records.output_regions.start",
                    "absolute region start exceeds the platform index range",
                )
            })?;
            let end = usize::try_from(region.end()).map_err(|_| {
                MappingRequestError::new(
                    MappingRequestErrorCode::ArithmeticOverflow,
                    "package.records.output_regions.end",
                    "absolute region end exceeds the platform index range",
                )
            })?;
            if region.start() < fragment_start
                || region.start() < previous_end
                || region.end() > fragment_end
                || !target_text.is_char_boundary(start)
                || !target_text.is_char_boundary(end)
            {
                return Err(MappingRequestError::new(
                    MappingRequestErrorCode::InvalidOutputRegion,
                    "package.records.output_regions",
                    "absolute regions must be ordered, fragment-local, and UTF-8 aligned",
                ));
            }
            previous_end = region.end();
        }
        fragment_start = fragment_end;
    }

    control.allocate(MappingAllocationPoint::PackageRecords)?;
    let mut records = Vec::new();
    records.try_reserve_exact(count).map_err(|_| {
        MappingRequestError::new(
            MappingRequestErrorCode::AllocationFailed,
            "package.records",
            "package record allocation failed",
        )
    })?;
    records.extend_from_slice(&completed.records);

    control.check_cancelled("package.material")?;
    control.allocate(MappingAllocationPoint::PackageMaterial)?;
    let material = GeneratedOutputPackageMaterial {
        source_package: request.source_package(),
        target_profile: request.profile(),
        generator: &generator,
        target_bytes: target_text,
        records: &records,
        limits: request.limits(),
    };
    package_material_bytes(&material, request.limits(), filament_canonical::to_vec)?;
    control.check_cancelled("package.complete")?;

    Ok(GeneratedOutputPackage {
        source_package: request.source_package().clone(),
        target_profile: request.profile().clone(),
        generator,
        target_bytes: target_bytes.into_boxed_slice(),
        records,
        limits: request.limits().clone(),
    })
}

/// Structural-observer identity retained only in downstream evidence: the owner.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct StructuralObserverIdentity {
    owner: Box<str>,
}

impl StructuralObserverIdentity {
    /// Construct a bounded observer identity.
    pub fn new(owner: impl Into<String>) -> Result<Self, MappingRequestError> {
        let owner = owner.into();
        if !valid_selection_member(&owner) {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::InvalidObserver,
                "observer",
                "observer owner must be nonempty bounded visible ASCII",
            ));
        }
        Ok(Self {
            owner: owner.into_boxed_str(),
        })
    }

    /// Observer owner identity.
    pub fn owner(&self) -> &str {
        &self.owner
    }
}

/// Closed downstream structural-observation outcome.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StructuralObservationOutcome {
    /// Observer accepted the immutable target bytes.
    Accepted,
    /// Observer could not provide an accepted result.
    Refused,
}

/// Downstream evidence borrowing an immutable generated package.
/// The borrow is the package reference; this type has no derived wire identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StructuralObservationRef<'a> {
    package: &'a GeneratedOutputPackage,
    observer: StructuralObserverIdentity,
    outcome: StructuralObservationOutcome,
    refusal_cause: Option<MappingCause>,
}

impl<'a> StructuralObservationRef<'a> {
    /// Record accepted observer evidence without changing package name.
    pub fn accepted(
        package: &'a GeneratedOutputPackage,
        observer: StructuralObserverIdentity,
    ) -> Self {
        Self {
            package,
            observer,
            outcome: StructuralObservationOutcome::Accepted,
            refusal_cause: None,
        }
    }

    /// Record an explicit observer refusal without changing package name.
    pub fn refused(
        package: &'a GeneratedOutputPackage,
        observer: StructuralObserverIdentity,
        refusal_cause: MappingCause,
    ) -> Self {
        Self {
            package,
            observer,
            outcome: StructuralObservationOutcome::Refused,
            refusal_cause: Some(refusal_cause),
        }
    }

    /// Observed immutable generated package.
    pub const fn package(&self) -> &GeneratedOutputPackage {
        self.package
    }

    /// Exact observer identity.
    pub fn observer(&self) -> &StructuralObserverIdentity {
        &self.observer
    }

    /// Structural observation outcome.
    pub const fn outcome(&self) -> StructuralObservationOutcome {
        self.outcome
    }

    /// Exact refusal cause for refused evidence.
    pub fn refusal_cause(&self) -> Option<&MappingCause> {
        self.refusal_cause.as_ref()
    }
}

/// Fully validated target-neutral request; construction is atomic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdmittedMappingRequest {
    package: BoundPackage,
    source_package: MappingSourcePackageRef,
    obligations: Vec<AdmittedMappingObligation>,
    native: NativeSourceSelection,
    model: ModelSourceSelection,
    semantic: SemanticSourceSelection,
    profile: OutputMappingProfile,
    limits: MappingLimits,
    request_bytes: u64,
    expression_nodes: u64,
    nesting_depth: u64,
}

impl AdmittedMappingRequest {
    /// Validate every source, profile, ordering, allocation, cancellation, and
    /// aggregate resource invariant before returning a request.
    // FR-032 requires every independent selection and control axis before admission.
    #[allow(clippy::too_many_arguments)]
    pub fn admit(
        package: &BoundPackage,
        requested: Vec<RequestedMappingObligation>,
        native: NativeSourceSelection,
        model: ModelSourceSelection,
        semantic: SemanticSourceSelection,
        profile: OutputMappingProfile,
        limits: MappingLimits,
        cancellation: MappingCancellation,
    ) -> Result<Self, MappingRequestError> {
        let control = MappingExecutionControl::from_snapshot(cancellation);
        Self::admit_controlled(
            package, requested, native, model, semantic, profile, limits, &control,
        )
    }

    /// Validate and admit a request under a caller-owned cancellation token,
    /// checked between stages. No partially populated request is exposed.
    pub fn admit_controlled(
        package: &BoundPackage,
        requested: Vec<RequestedMappingObligation>,
        native: NativeSourceSelection,
        model: ModelSourceSelection,
        semantic: SemanticSourceSelection,
        profile: OutputMappingProfile,
        limits: MappingLimits,
        control: &MappingExecutionControl,
    ) -> Result<Self, MappingRequestError> {
        control.check_cancelled("request")?;
        if requested.is_empty() {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::EmptyObligationSelection,
                "request.obligations",
                "at least one executable obligation must be selected",
            ));
        }
        let obligation_count = u64::try_from(requested.len()).map_err(|_| {
            MappingRequestError::new(
                MappingRequestErrorCode::ArithmeticOverflow,
                "request.obligations",
                "obligation count exceeds the supported integer range",
            )
        })?;
        check_limit(
            obligation_count,
            limits.maximum_obligations,
            MappingRequestErrorCode::ObligationLimitExceeded,
            "request.obligations",
        )?;
        check_limit(
            obligation_count,
            limits.maximum_mapping_work,
            MappingRequestErrorCode::MappingWorkLimitExceeded,
            "request.obligations",
        )?;
        check_limit(
            obligation_count,
            limits.maximum_records,
            MappingRequestErrorCode::RecordLimitExceeded,
            "request.obligations",
        )?;

        let mut obligations = Vec::new();
        control.allocate(MappingAllocationPoint::RequestObligations)?;
        obligations
            .try_reserve_exact(requested.len())
            .map_err(|_| {
                MappingRequestError::new(
                    MappingRequestErrorCode::AllocationFailed,
                    "request.obligations",
                    "obligation allocation failed",
                )
            })?;
        let mut seen = BTreeSet::new();
        let mut previous_order = None;
        let mut expression_nodes = 0_u64;
        let mut nesting_depth = 0_u64;
        for requested_obligation in &requested {
            control.check_cancelled("request.obligations")?;
            if !seen.insert(requested_obligation.identity.clone()) {
                return Err(MappingRequestError::new(
                    MappingRequestErrorCode::DuplicateObligation,
                    "request.obligations",
                    "an obligation identity occurs more than once",
                ));
            }
            if package
                .informational()
                .binary_search(&requested_obligation.identity)
                .is_ok()
            {
                return Err(MappingRequestError::new(
                    MappingRequestErrorCode::InformationalObligation,
                    "request.obligations",
                    "informational clauses cannot be mapped as executable obligations",
                ));
            }
            let clause = package
                .clauses()
                .iter()
                .find(|clause| clause.identity() == &requested_obligation.identity)
                .ok_or_else(|| classify_unknown(package, &requested_obligation.identity))?;
            if previous_order.is_some_and(|order| clause.source_order() <= order) {
                return Err(MappingRequestError::new(
                    MappingRequestErrorCode::ObligationOrderMismatch,
                    "request.obligations",
                    "obligations must retain authored source order",
                ));
            }
            previous_order = Some(clause.source_order());
            let nodes = u64::try_from(clause.expression().nodes().len()).map_err(|_| {
                MappingRequestError::new(
                    MappingRequestErrorCode::ArithmeticOverflow,
                    "request.expression_nodes",
                    "expression node count exceeds the supported integer range",
                )
            })?;
            expression_nodes = expression_nodes.checked_add(nodes).ok_or_else(|| {
                MappingRequestError::new(
                    MappingRequestErrorCode::ArithmeticOverflow,
                    "request.expression_nodes",
                    "aggregate expression node count overflowed",
                )
            })?;
            nesting_depth = nesting_depth.max(u64::from(clause.expression().nesting_depth()));
            obligations.push(AdmittedMappingObligation {
                clause: clause.clone(),
                source_state: requested_obligation.source_state,
            });
        }
        check_limit(
            expression_nodes,
            limits.maximum_expression_nodes,
            MappingRequestErrorCode::ExpressionNodeLimitExceeded,
            "request.expression_nodes",
        )?;
        check_limit(
            nesting_depth,
            limits.maximum_nesting_depth,
            MappingRequestErrorCode::NestingDepthLimitExceeded,
            "request.nesting_depth",
        )?;

        let source_package = MappingSourcePackageRef {
            package: package.package().id().clone(),
            schema_version: package.package().schema_version(),
        };
        control.check_cancelled("request.material")?;
        control.allocate(MappingAllocationPoint::RequestMaterial)?;
        let request_material = RequestMaterial {
            source_package: &source_package,
            obligations: &requested,
            native_selection: &native,
            model_selection: &model,
            semantic_selection: &semantic,
            target_profile: &profile,
            resource_shape: RequestResourceShape {
                maximum_obligations: limits.maximum_obligations,
                maximum_expression_nodes: limits.maximum_expression_nodes,
                maximum_nesting_depth: limits.maximum_nesting_depth,
                maximum_mapping_work: limits.maximum_mapping_work,
                maximum_records: limits.maximum_records,
                maximum_emitted_bytes: limits.maximum_emitted_bytes,
            },
        };
        let canonical =
            request_material_bytes(&request_material, &limits, filament_canonical::to_vec)?;
        let request_bytes = u64::try_from(canonical.len()).map_err(|_| {
            MappingRequestError::new(
                MappingRequestErrorCode::ArithmeticOverflow,
                "request",
                "canonical request byte count exceeds the supported integer range",
            )
        })?;

        Ok(Self {
            package: package.clone(),
            source_package,
            obligations,
            native,
            model,
            semantic,
            profile,
            limits,
            request_bytes,
            expression_nodes,
            nesting_depth,
        })
    }

    /// Strict bound package retained by this request.
    pub fn package(&self) -> &BoundPackage {
        &self.package
    }

    /// Exact source-package name and schema version.
    pub fn source_package(&self) -> &MappingSourcePackageRef {
        &self.source_package
    }

    /// Admitted obligations in authored source order.
    pub fn obligations(&self) -> &[AdmittedMappingObligation] {
        &self.obligations
    }

    /// Exact native-source selection.
    pub fn native_selection(&self) -> &NativeSourceSelection {
        &self.native
    }

    /// Exact authoritative-model selection.
    pub fn model_selection(&self) -> &ModelSourceSelection {
        &self.model
    }

    /// Exact semantic-profile selection.
    pub fn semantic_selection(&self) -> &SemanticSourceSelection {
        &self.semantic
    }

    /// Exact target profile.
    pub fn profile(&self) -> &OutputMappingProfile {
        &self.profile
    }

    /// Complete admitted aggregate limits.
    pub fn limits(&self) -> &MappingLimits {
        &self.limits
    }

    /// Canonical semantic request-material bytes charged at admission.
    pub const fn request_bytes(&self) -> u64 {
        self.request_bytes
    }

    /// Aggregate checked-expression node count.
    pub const fn expression_nodes(&self) -> u64 {
        self.expression_nodes
    }

    /// Maximum checked-expression nesting depth.
    pub const fn nesting_depth(&self) -> u64 {
        self.nesting_depth
    }
}

/// Invoke one exact-profile mapper once per obligation and expose records only
/// after the complete population and all aggregate limits validate.
pub fn map_admitted_request<M: OutputMapper>(
    request: &AdmittedMappingRequest,
    mapper: &mut M,
    cancellation: MappingCancellation,
) -> Result<CompletedMappings, MappingRequestError> {
    let control = MappingExecutionControl::from_snapshot(cancellation);
    map_admitted_request_controlled(request, mapper, &control)
}

/// Invoke one exact-profile mapper under a caller-owned cancellation token,
/// checked between stages. No partial record population is exposed.
pub fn map_admitted_request_controlled<M: OutputMapper + ?Sized>(
    request: &AdmittedMappingRequest,
    mapper: &mut M,
    control: &MappingExecutionControl,
) -> Result<CompletedMappings, MappingRequestError> {
    control.check_cancelled("mapping")?;
    if mapper.profile() != request.profile() {
        return Err(MappingRequestError::new(
            MappingRequestErrorCode::TargetProfileMismatch,
            "mapper.profile",
            "mapper profile does not equal the admitted request profile",
        ));
    }

    let count = request.obligations().len();
    let mut records = Vec::new();
    control.allocate(MappingAllocationPoint::MappingRecords)?;
    records.try_reserve_exact(count).map_err(|_| {
        MappingRequestError::new(
            MappingRequestErrorCode::AllocationFailed,
            "mapping.records",
            "mapping record allocation failed",
        )
    })?;
    let mut fragments = Vec::new();
    control.allocate(MappingAllocationPoint::MappingFragments)?;
    fragments.try_reserve_exact(count).map_err(|_| {
        MappingRequestError::new(
            MappingRequestErrorCode::AllocationFailed,
            "mapping.fragments",
            "mapping fragment allocation failed",
        )
    })?;
    let mut mapping_work = 0_u64;
    let mut emitted_bytes = 0_u64;

    for obligation in request.obligations() {
        control.check_cancelled("mapping.dispatch")?;
        if mapper.profile() != request.profile() {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::TargetProfileMismatch,
                "mapper.profile",
                "mapper profile changed after request admission",
            ));
        }
        let remaining = request
            .limits()
            .maximum_mapping_work()
            .checked_sub(mapping_work)
            .ok_or_else(|| {
                MappingRequestError::new(
                    MappingRequestErrorCode::ArithmeticOverflow,
                    "mapping.work",
                    "mapping work accounting exceeded the admitted maximum",
                )
            })?;
        if remaining == 0 {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::MappingWorkLimitExceeded,
                "mapping.work",
                "no mapping work remains for the next admitted obligation",
            ));
        }
        let candidate = mapper.map_obligation(obligation, MappingWorkBudget { remaining })?;
        control.check_cancelled("mapping.result")?;
        if mapper.profile() != request.profile() {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::TargetProfileMismatch,
                "mapper.profile",
                "mapper profile changed during target dispatch",
            ));
        }
        if candidate.obligation() != obligation.identity() {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::CandidateObligationMismatch,
                "candidate.obligation",
                "mapper candidate names a different source obligation",
            ));
        }
        if candidate.source_state() != obligation.source_state() {
            return Err(MappingRequestError::new(
                MappingRequestErrorCode::CandidateSourceStateMismatch,
                "candidate.source_state",
                "mapper candidate changed the retained source assessment state",
            ));
        }
        mapping_work = mapping_work.checked_add(candidate.work()).ok_or_else(|| {
            MappingRequestError::new(
                MappingRequestErrorCode::ArithmeticOverflow,
                "mapping.work",
                "aggregate mapping work overflowed",
            )
        })?;
        check_limit(
            mapping_work,
            request.limits().maximum_mapping_work(),
            MappingRequestErrorCode::MappingWorkLimitExceeded,
            "mapping.work",
        )?;
        let fragment_bytes = u64::try_from(candidate.fragment().len()).map_err(|_| {
            MappingRequestError::new(
                MappingRequestErrorCode::ArithmeticOverflow,
                "mapping.emitted_bytes",
                "fragment byte count exceeds the supported integer range",
            )
        })?;
        let next_emitted = emitted_bytes.checked_add(fragment_bytes).ok_or_else(|| {
            MappingRequestError::new(
                MappingRequestErrorCode::ArithmeticOverflow,
                "mapping.emitted_bytes",
                "aggregate emitted byte count overflowed",
            )
        })?;
        check_limit(
            next_emitted,
            request.limits().maximum_emitted_bytes(),
            MappingRequestErrorCode::EmittedBytesLimitExceeded,
            "mapping.emitted_bytes",
        )?;
        let mut absolute_regions = Vec::new();
        control.allocate(MappingAllocationPoint::MappingRegions)?;
        absolute_regions
            .try_reserve_exact(candidate.local_regions().len())
            .map_err(|_| {
                MappingRequestError::new(
                    MappingRequestErrorCode::AllocationFailed,
                    "record.output_regions",
                    "absolute region allocation failed",
                )
            })?;
        for region in candidate.local_regions() {
            let absolute = region.shifted(emitted_bytes)?;
            if absolute.end() > next_emitted {
                return Err(MappingRequestError::new(
                    MappingRequestErrorCode::InvalidOutputRegion,
                    "record.output_regions",
                    "absolute output region exceeds the accumulated target bytes",
                ));
            }
            absolute_regions.push(absolute);
        }
        let record = build_mapping_record(request, obligation, &candidate, absolute_regions)?;
        fragments.push(candidate.fragment);
        records.push(record);
        emitted_bytes = next_emitted;
    }

    control.check_cancelled("mapping.complete")?;

    Ok(CompletedMappings {
        request: request.clone(),
        records,
        fragments,
        mapping_work,
        emitted_bytes,
    })
}

#[derive(Serialize)]
struct MappingRecordMaterial<'a> {
    source: &'a MappingRecordSource,
    source_state: SourceFactState,
    dependencies: &'a [MappingDependencyRef],
    target_profile: &'a OutputMappingProfile,
    disposition: MappingDisposition,
    conditions: &'a [MappingCondition],
    causes: &'a [MappingCause],
    output_regions: &'a [OutputByteRegion],
    #[serde(skip_serializing_if = "Option::is_none")]
    observation_adequacy: Option<&'a ObservationAdequacyRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    protocol_adequacy: Option<&'a ProtocolAdequacyRef>,
}

impl<'a> MappingRecordMaterial<'a> {
    fn from_record(record: &'a OutputMappingRecord) -> Self {
        Self {
            source: &record.source,
            source_state: record.source_state,
            dependencies: &record.dependencies,
            target_profile: &record.target_profile,
            disposition: record.disposition,
            conditions: &record.conditions,
            causes: &record.causes,
            output_regions: &record.output_regions,
            observation_adequacy: record.observation_adequacy.as_ref(),
            protocol_adequacy: record.protocol_adequacy.as_ref(),
        }
    }
}

impl Encode for MappingRecordMaterial<'_> {
    fn encode_into<S: Sink + ?Sized>(
        &self,
        writer: &mut Writer<'_, S>,
    ) -> Result<(), CanonicalError> {
        writer.begin_object()?;
        writer.name("causes")?;
        writer.serialize(&self.causes)?;
        writer.name("conditions")?;
        writer.serialize(&self.conditions)?;
        writer.name("dependencies")?;
        writer.serialize(&self.dependencies)?;
        writer.name("disposition")?;
        writer.serialize(&self.disposition)?;
        if let Some(adequacy) = self.observation_adequacy {
            writer.name("observation_adequacy")?;
            writer.serialize(adequacy)?;
        }
        writer.name("output_regions")?;
        writer.serialize(&self.output_regions)?;
        if let Some(adequacy) = self.protocol_adequacy {
            writer.name("protocol_adequacy")?;
            writer.serialize(adequacy)?;
        }
        writer.name("source")?;
        self.source.encode_into(writer)?;
        writer.name("source_state")?;
        writer.serialize(&self.source_state)?;
        writer.name("target_profile")?;
        writer.serialize(self.target_profile)?;
        writer.end_object()
    }
}

fn build_mapping_record(
    request: &AdmittedMappingRequest,
    obligation: &AdmittedMappingObligation,
    candidate: &MappingCandidate,
    output_regions: Vec<OutputByteRegion>,
) -> Result<OutputMappingRecord, MappingRequestError> {
    let source = MappingRecordSource::from_clause(obligation.clause());
    let material = MappingRecordMaterial {
        source: &source,
        source_state: candidate.source_state,
        dependencies: &candidate.dependencies,
        target_profile: request.profile(),
        disposition: candidate.disposition,
        conditions: &candidate.conditions,
        causes: &candidate.causes,
        output_regions: &output_regions,
        observation_adequacy: candidate.observation_adequacy.as_ref(),
        protocol_adequacy: candidate.protocol_adequacy.as_ref(),
    };
    record_material_bytes(&material, request.limits(), filament_canonical::to_vec)?;
    Ok(OutputMappingRecord {
        source,
        source_state: candidate.source_state,
        dependencies: candidate.dependencies.clone(),
        target_profile: request.profile().clone(),
        disposition: candidate.disposition,
        conditions: candidate.conditions.clone(),
        causes: candidate.causes.clone(),
        output_regions,
        observation_adequacy: candidate.observation_adequacy.clone(),
        protocol_adequacy: candidate.protocol_adequacy.clone(),
    })
}

/// The request material (FR-032-AC-6, FR-034-AC-7). Its members are
/// typed, so the type is the schema and the encoder's depth is fixed.
#[derive(Serialize, FixedShape)]
struct RequestMaterial<'a> {
    source_package: &'a MappingSourcePackageRef,
    obligations: &'a [RequestedMappingObligation],
    native_selection: &'a NativeSourceSelection,
    model_selection: &'a ModelSourceSelection,
    semantic_selection: &'a SemanticSourceSelection,
    target_profile: &'a OutputMappingProfile,
    resource_shape: RequestResourceShape,
}

/// The request limits other than `maximum_request_bytes`, which bounds the
/// material itself and so is not part of it.
#[derive(Serialize, FixedShape)]
struct RequestResourceShape {
    #[serde(serialize_with = "serialize_decimal")]
    maximum_obligations: u64,
    #[serde(serialize_with = "serialize_decimal")]
    maximum_expression_nodes: u64,
    #[serde(serialize_with = "serialize_decimal")]
    maximum_nesting_depth: u64,
    #[serde(serialize_with = "serialize_decimal")]
    maximum_mapping_work: u64,
    #[serde(serialize_with = "serialize_decimal")]
    maximum_records: u64,
    #[serde(serialize_with = "serialize_decimal")]
    maximum_emitted_bytes: u64,
}

/// The request material step: the canonical bytes of the request material
/// under `limits.maximum_request_bytes`. The steps take `filament_canonical::to_vec`
/// as `encode` so a test can observe the ceiling it is handed; production
/// passes that function itself.
fn request_material_bytes<'m>(
    material: &RequestMaterial<'m>,
    limits: &MappingLimits,
    encode: impl FnOnce(&RequestMaterial<'m>, Limits) -> Result<Vec<u8>, filament_canonical::Error>,
) -> Result<Vec<u8>, MappingRequestError> {
    material_bytes(material, limits, "request", encode)
}

/// The package material step, under the same ceiling as the request step.
fn package_material_bytes<'m>(
    material: &GeneratedOutputPackageMaterial<'m>,
    limits: &MappingLimits,
    encode: impl FnOnce(
        &GeneratedOutputPackageMaterial<'m>,
        Limits,
    ) -> Result<Vec<u8>, filament_canonical::Error>,
) -> Result<Vec<u8>, MappingRequestError> {
    material_bytes(material, limits, "package", encode)
}

/// The record material step, under the same ceiling as the request step.
fn record_material_bytes<'m>(
    material: &MappingRecordMaterial<'m>,
    limits: &MappingLimits,
    encode: impl FnOnce(
        &MappingRecordMaterial<'m>,
        Limits,
    ) -> Result<Vec<u8>, filament_canonical::Error>,
) -> Result<Vec<u8>, MappingRequestError> {
    material_bytes(material, limits, "record", encode)
}

/// The one place a ceiling is chosen for bounded material: the request byte
/// limit, handed to `encode`.
fn material_bytes<T>(
    material: &T,
    limits: &MappingLimits,
    path: &'static str,
    encode: impl FnOnce(&T, Limits) -> Result<Vec<u8>, filament_canonical::Error>,
) -> Result<Vec<u8>, MappingRequestError> {
    encode(material, Limits::new(limits.maximum_request_bytes))
        .map_err(|error| material_refusal(&error, path))
}

/// The registered refusal for an encoder error at `path`. Only reaching the
/// canonical byte limit is `request_limit_exceeded`; every other encoder
/// error, including the fixed object-buffer bound and an integer past 2^53,
/// is a failed canonicalization step, `allocation_failed` (STD-003).
fn material_refusal(error: &filament_canonical::Error, path: &'static str) -> MappingRequestError {
    match error {
        filament_canonical::Error::Limit(exceeded)
            if exceeded.kind == filament_canonical::LimitKind::CanonicalBytes =>
        {
            MappingRequestError::new(
                MappingRequestErrorCode::RequestLimitExceeded,
                path,
                "canonical material exceeds maximum_request_bytes",
            )
        }
        _ => MappingRequestError::new(
            MappingRequestErrorCode::AllocationFailed,
            path,
            "material canonicalization failed",
        ),
    }
}

fn check_limit(
    actual: u64,
    maximum: u64,
    code: MappingRequestErrorCode,
    path: &'static str,
) -> Result<(), MappingRequestError> {
    if actual > maximum {
        Err(MappingRequestError::new(
            code,
            path,
            "output-mapping aggregate exceeds its admitted limit",
        ))
    } else {
        Ok(())
    }
}

fn validate_qualified_members(
    owner: &str,
    identity: &str,
    revision: &str,
    path: &'static str,
) -> Result<(), MappingRequestError> {
    if [owner, identity, revision]
        .into_iter()
        .all(valid_selection_member)
    {
        Ok(())
    } else {
        Err(MappingRequestError::new(
            MappingRequestErrorCode::InvalidQualifiedReference,
            path,
            "qualified owner, identity, and revision must be nonempty bounded visible ASCII",
        ))
    }
}

fn classify_unknown(package: &BoundPackage, identity: &ClauseRef) -> MappingRequestError {
    let code = if identity.requirement().package() != package.package().id() {
        MappingRequestErrorCode::ForeignObligation
    } else if package.package().requirements().iter().any(|requirement| {
        requirement.id() == identity.requirement().requirement()
            && requirement.revision() != identity.requirement().revision()
    }) {
        MappingRequestErrorCode::StaleObligation
    } else {
        MappingRequestErrorCode::UnknownObligation
    };
    MappingRequestError::new(
        code,
        "request.obligations",
        "obligation does not resolve to an executable clause in the bound package",
    )
}

#[cfg(test)]
mod tests {
    use super::{
        GeneratedOutputPackageMaterial, MappingCondition, MappingDependencyKind,
        MappingDependencyRef, MappingDisposition, MappingLimits, MappingRecordMaterial,
        MappingRecordSource, MappingRequestErrorCode, MappingSourcePackageRef,
        ModelSourceSelection, NativeSourceSelection, ObservationAdequacyRef,
        ObservationAdequacyState, OutputByteRegion, OutputCapability, OutputGeneratorIdentity,
        OutputMappingProfile, OutputMappingRecord, ProtocolAdequacyRef, ProtocolAdequacyState,
        RequestMaterial, RequestResourceShape, RequestedMappingObligation, SemanticSourceSelection,
        SourceFactState, material_refusal, package_material_bytes, record_material_bytes,
        request_material_bytes,
    };
    use crate::{
        AnchorName, ClauseId, ClauseKind, ClauseRef, ExecutionPoint, PackageId, RequirementId,
        RequirementRef, RequirementRevision, SchemaVersion, SourceDocumentId, SourceIdentity,
        SourceLocation, SourceRevision, SourceSpan,
    };
    use ix_trace_rs::trace;
    use serde_json::{Value, json};
    use std::cell::Cell;

    /// A FRETish profile; the integration tests use the OCL one.
    fn profile() -> OutputMappingProfile {
        OutputMappingProfile::new(
            "fretish",
            vec!["v3.1.0"],
            "filament.output.fretish31/v1",
            "1-draft.1",
            vec![
                OutputCapability::StatePredicate,
                OutputCapability::ImmediateResponse,
            ],
        )
        .expect("accepted FRETish profile")
    }

    /// The profile of [`profile`] as RFC 8785 text, members in UTF-16 order.
    fn profile_text() -> String {
        "{\"mapping_profile_id\":\"filament.output.fretish31/v1\",\"mapping_revision\":\"1-draft.1\",\"required_capabilities\":[\"state-predicate\",\"immediate-response\"],\"target_family\":\"fretish\",\"target_standard_refs\":[\"v3.1.0\"]}".to_owned()
    }

    /// Limits whose `maximum_request_bytes` is `ceiling`.
    fn limits_with(ceiling: u64, maximum_emitted_bytes: u64) -> MappingLimits {
        MappingLimits::new(ceiling, 40, 1_100, 130, 4_200, 36, maximum_emitted_bytes)
            .expect("positive limits")
    }

    fn source_package() -> MappingSourcePackageRef {
        MappingSourcePackageRef {
            package: PackageId::new("agent-ix/conformance").expect("package id"),
            schema_version: SchemaVersion::new(1, 1).expect("schema version"),
        }
    }

    fn source_package_text() -> String {
        "{\"package\":\"agent-ix/conformance\",\"schema_version\":{\"major\":1,\"minor\":1}}"
            .to_owned()
    }

    fn clause() -> ClauseRef {
        ClauseRef::new(
            RequirementRef::new(
                PackageId::new("agent-ix/conformance").expect("package id"),
                RequirementId::new("FR-1").expect("requirement id"),
                RequirementRevision::new(1).expect("revision"),
            ),
            ClauseId::new("AC-1").expect("clause id"),
        )
    }

    const CLAUSE_TEXT: &str = "{\"clause\":\"AC-1\",\"requirement\":{\"package\":\
        \"agent-ix/conformance\",\"requirement\":\"FR-1\",\"revision\":1}}";

    fn selection_text(identity: &str, revision: &str) -> String {
        format!("{{\"identity\":\"{identity}\",\"revision\":\"{revision}\"}}")
    }

    fn shape(maximum_emitted_bytes: u64) -> RequestResourceShape {
        RequestResourceShape {
            maximum_obligations: 40,
            maximum_expression_nodes: 1_100,
            maximum_mapping_work: 4_200,
            maximum_nesting_depth: 130,
            maximum_records: 36,
            maximum_emitted_bytes,
        }
    }

    /// The request material built with the given emitted-bytes limit, run
    /// through the bounded request material step under `ceiling`.
    fn request_bytes(
        maximum_emitted_bytes: u64,
        ceiling: u64,
    ) -> Result<Vec<u8>, super::MappingRequestError> {
        request_bytes_with(maximum_emitted_bytes, ceiling, |material, limits| {
            filament_canonical::to_vec(material, limits)
        })
    }

    fn request_bytes_with(
        maximum_emitted_bytes: u64,
        ceiling: u64,
        encode: impl FnOnce(
            &RequestMaterial<'_>,
            filament_canonical::Limits,
        ) -> Result<Vec<u8>, filament_canonical::Error>,
    ) -> Result<Vec<u8>, super::MappingRequestError> {
        let native = NativeSourceSelection::new("filament.native/v1", "rev-native")
            .expect("native selection");
        let model =
            ModelSourceSelection::new("filament.model/v1", "rev-model").expect("model selection");
        let semantic = SemanticSourceSelection::new("filament.semantic/v1", "rev-semantic")
            .expect("semantic selection");
        let obligations = [RequestedMappingObligation::new(
            clause(),
            SourceFactState::Ready,
        )];
        request_material_bytes(
            &RequestMaterial {
                source_package: &source_package(),
                obligations: &obligations,
                native_selection: &native,
                model_selection: &model,
                semantic_selection: &semantic,
                target_profile: &profile(),
                resource_shape: shape(maximum_emitted_bytes),
            },
            &limits_with(ceiling, maximum_emitted_bytes),
            encode,
        )
    }

    fn request_text(emitted: &str) -> String {
        format!(
            "{{\"model_selection\":{model},\"native_selection\":{native},\
             \"obligations\":[{{\"identity\":{CLAUSE_TEXT},\"source_state\":\"ready\"}}],\
             \"resource_shape\":{{\"maximum_emitted_bytes\":\"{emitted}\",\
             \"maximum_expression_nodes\":\"1100\",\"maximum_mapping_work\":\"4200\",\
             \"maximum_nesting_depth\":\"130\",\"maximum_obligations\":\"40\",\
             \"maximum_records\":\"36\"}},\
             \"semantic_selection\":{semantic},\"source_package\":{package},\
             \"target_profile\":{profile}}}",
            model = selection_text("filament.model/v1", "rev-model"),
            native = selection_text("filament.native/v1", "rev-native"),
            semantic = selection_text("filament.semantic/v1", "rev-semantic"),
            package = source_package_text(),
            profile = profile_text(),
        )
    }

    fn length(text: &str) -> u64 {
        u64::try_from(text.len()).expect("test text length fits u64")
    }

    #[trace("TC-043", "FR-032-AC-6", "FR-034-AC-6", "FR-034-AC-7", "FR-034-AC-8")]
    #[test]
    fn tc_043_request_material_is_the_hand_written_text_under_its_ceiling() {
        let expected = request_text("18446744073709551615");
        let bytes = request_bytes(u64::MAX, length(&expected)).expect("exact ceiling encodes");
        assert_eq!(bytes, expected.as_bytes());
        let refusal = request_bytes(u64::MAX, length(&expected) - 1)
            .expect_err("one byte under the length refuses");
        assert_eq!(
            refusal.code(),
            MappingRequestErrorCode::RequestLimitExceeded
        );
        assert_eq!(refusal.path(), "request");
    }

    #[trace("TC-043", "FR-034-AC-8", "FR-034-AC-9")]
    #[test]
    fn tc_043_request_limits_at_two_to_the_64_enter_the_material_as_distinct_decimal_strings() {
        let high = request_text("18446744073709551615");
        let below = request_text("18446744073709551614");
        let high_bytes = request_bytes(u64::MAX, length(&high)).expect("u64::MAX admits");
        let below_bytes = request_bytes(u64::MAX - 1, length(&below)).expect("u64::MAX - 1 admits");
        assert_eq!(high_bytes, high.as_bytes());
        assert_eq!(below_bytes, below.as_bytes());
        assert_ne!(high_bytes, below_bytes);
    }

    fn record_source(byte_offset: u64) -> MappingRecordSource {
        let identity = clause();
        let anchor = ExecutionPoint::Handler {
            name: AnchorName::new("on_start").expect("anchor name").into(),
        };
        let mut input: Value = serde_json::from_str(include_str!(
            "../../../corpus/contract-v0.1/inputs/expression-boolean-literal.json"
        ))
        .expect("expression fixture");
        input["owner"] =
            json!({"package":"agent-ix/conformance","requirement":"FR-1","revision":1});
        input["types"] = json!([]);
        input["values"] = json!([]);
        input["functions"] = json!([]);
        input["execution_point"] = json!({"kind":"handler","name":"on_start"});
        input["clause_root"] = json!(true);
        let checked =
            crate::wire::check_expression_input(input, Some((identity.requirement(), &anchor)))
                .expect("checked Boolean expression");
        let source = SourceIdentity::new(
            SourceDocumentId::new("spec.md").expect("document id"),
            SourceRevision::new(3).expect("source revision"),
        );
        let start = SourceLocation::new(source.clone(), 1, 1, 0).expect("start location");
        let end = SourceLocation::new(source, 2, 5, byte_offset).expect("end location");
        MappingRecordSource {
            identity,
            source_order: 0,
            kind: ClauseKind::Precondition,
            anchor,
            source: SourceSpan::new(start, end).expect("span"),
            environment: checked.environment,
            expression: checked.expression,
        }
    }

    fn record_bytes(byte_offset: u64, ceiling: u64) -> Result<Vec<u8>, super::MappingRequestError> {
        record_bytes_with(byte_offset, ceiling, |material, limits| {
            filament_canonical::to_vec(material, limits)
        })
    }

    fn record_bytes_with(
        byte_offset: u64,
        ceiling: u64,
        encode: impl FnOnce(
            &MappingRecordMaterial<'_>,
            filament_canonical::Limits,
        ) -> Result<Vec<u8>, filament_canonical::Error>,
    ) -> Result<Vec<u8>, super::MappingRequestError> {
        let dependencies = [MappingDependencyRef::new(
            MappingDependencyKind::Semantic,
            "agent-ix/owner",
            "boolean",
            "rev-owner",
        )
        .expect("dependency")];
        let conditions = [MappingCondition::new(
            "agent-ix/filament-specification",
            "filament.output.ocl24/v1",
            "1-draft.1",
            "bounded",
        )
        .expect("condition")];
        let regions = [OutputByteRegion::new(9_007_199_254_740_993, u64::MAX).expect("region")];
        let observation = ObservationAdequacyRef::new(
            "agent-ix/filament-observation",
            "filament.observation.result/v1",
            "rev-observation",
            ObservationAdequacyState::Adequate,
        )
        .expect("observation adequacy");
        let protocol = ProtocolAdequacyRef::new(
            "agent-ix/filament-protocol",
            "filament.protocol.result/v1",
            "rev-protocol",
            ProtocolAdequacyState::Demonstrated,
        )
        .expect("protocol adequacy");
        record_material_bytes(
            &MappingRecordMaterial {
                source: &record_source(byte_offset),
                source_state: SourceFactState::Ready,
                dependencies: &dependencies,
                target_profile: &profile(),
                disposition: MappingDisposition::Conditional,
                conditions: &conditions,
                causes: &[],
                output_regions: &regions,
                observation_adequacy: Some(&observation),
                protocol_adequacy: Some(&protocol),
            },
            &limits_with(ceiling, 64 * 1024),
            encode,
        )
    }

    fn record_text() -> String {
        const ENVIRONMENT: &str = "{\"functions\":[],\"owner\":{\"package\":\"agent-ix/conformance\",\"requirement\":\"FR-1\",\"revision\":1},\"types\":[],\"values\":[]}";
        const EXPRESSION: &str = "{\"result_type\":{\"kind\":\"boolean\"},\"tree\":{\"kind\":{\"node\":\"boolean_literal\",\"value\":true}}}";
        format!(
            "{{\"causes\":[],\
             \"conditions\":[{{\"code\":\"bounded\",\"contract\":\"filament.output.ocl24/v1\",\
             \"owner\":\"agent-ix/filament-specification\",\
             \"revision\":\"1-draft.1\"}}],\
             \"dependencies\":[{{\"identity\":\"boolean\",\
             \"kind\":\"semantic\",\"owner\":\"agent-ix/owner\",\"revision\":\"rev-owner\"}}],\
             \"disposition\":\"conditional\",\
             \"observation_adequacy\":{{\"contract\":\"filament.observation.result/v1\",\
             \"owner\":\"agent-ix/filament-observation\",\
             \"revision\":\"rev-observation\",\"state\":\"adequate\"}},\
             \"output_regions\":[{{\"end\":\"18446744073709551615\",\
             \"start\":\"9007199254740993\"}}],\
             \"protocol_adequacy\":{{\"contract\":\"filament.protocol.result/v1\",\
             \"owner\":\"agent-ix/filament-protocol\",\
             \"revision\":\"rev-protocol\",\"state\":\"demonstrated\"}},\
             \"source\":{{\"anchor\":{{\"kind\":\"handler\",\"name\":\"on_start\"}},\
             \"environment\":{ENVIRONMENT},\"expression\":{EXPRESSION},\
             \"identity\":{CLAUSE_TEXT},\"kind\":\"precondition\",\
             \"source\":{{\"end\":{{\"byte_offset\":40,\"column\":5,\"line\":2,\
             \"source\":{{\"document\":\"spec.md\",\"revision\":3}}}},\
             \"start\":{{\"byte_offset\":0,\"column\":1,\"line\":1,\
             \"source\":{{\"document\":\"spec.md\",\"revision\":3}}}}}},\"source_order\":0}},\
             \"source_state\":\"ready\",\"target_profile\":{profile}}}",
            profile = profile_text(),
        )
    }

    #[trace("TC-043", "FR-033-AC-6", "FR-034-AC-6", "FR-034-AC-7", "FR-034-AC-8")]
    #[test]
    fn tc_043_record_material_is_the_hand_written_text_under_its_ceiling() {
        let expected = record_text();
        let bytes = record_bytes(40, length(&expected)).expect("exact ceiling encodes");
        assert_eq!(bytes, expected.as_bytes());
        let refusal =
            record_bytes(40, length(&expected) - 1).expect_err("one byte under the length refuses");
        assert_eq!(
            refusal.code(),
            MappingRequestErrorCode::RequestLimitExceeded
        );
        assert_eq!(refusal.path(), "record");
    }

    /// A source byte offset above 2^53 cannot reach the record material: the
    /// source location refuses it at construction (`invalid_source_span`,
    /// FR-012-AC-6), so the number the encoder would refuse, and the
    /// `allocation_failed` that refusal mapped to at `record`, are
    /// unreachable. An offset of exactly 2^53 is the largest the material
    /// holds, and it encodes as a number.
    #[trace("TC-043", "FR-034-AC-6")]
    #[test]
    fn tc_043_a_source_offset_past_two_to_the_53_cannot_reach_the_record_material() {
        let source = SourceIdentity::new(
            SourceDocumentId::new("spec.md").expect("document id"),
            SourceRevision::new(3).expect("source revision"),
        );
        let refusal = SourceLocation::new(source, 2, 5, 9_007_199_254_740_993)
            .expect_err("an offset past 2^53 cannot be built");
        assert_eq!(refusal.code, crate::DiagnosticCode::InvalidSourceSpan);
        let bytes =
            record_bytes(9_007_199_254_740_992, u64::MAX - 1).expect("2^53 encodes as a number");
        let text = String::from_utf8(bytes).expect("canonical bytes are UTF-8");
        assert!(text.contains("\"byte_offset\":9007199254740992"), "{text}");
    }

    /// Only the canonical byte limit is `request_limit_exceeded`; the
    /// encoder's fixed object-buffer bound and an integer past 2^53 are not
    /// the request byte limit.
    #[trace("TC-043", "FR-034-AC-6")]
    #[test]
    fn tc_043_only_the_canonical_byte_limit_is_the_request_limit_refusal() {
        use filament_canonical::{Error, LimitExceeded, LimitKind};
        let limit = |kind| {
            Error::Limit(LimitExceeded {
                kind,
                bound: 1,
                required: 2,
            })
        };
        let cases = [
            (
                limit(LimitKind::CanonicalBytes),
                MappingRequestErrorCode::RequestLimitExceeded,
            ),
            (
                limit(LimitKind::ObjectBytes),
                MappingRequestErrorCode::AllocationFailed,
            ),
            (
                Error::IntegerMagnitudeAboveMaximum(1 << 60),
                MappingRequestErrorCode::AllocationFailed,
            ),
            (
                Error::Allocation { requested: 1 },
                MappingRequestErrorCode::AllocationFailed,
            ),
        ];
        for (error, code) in cases {
            let refusal = material_refusal(&error, "request");
            assert_eq!(refusal.code(), code, "{error:?}");
            assert_eq!(refusal.path(), "request");
        }
    }

    /// Each identity step hands the encoder exactly the request byte limit of
    /// the limits it is given: not `u64::MAX`, not a fixed cap. A step that
    /// encoded without that ceiling and compared the length afterwards would
    /// record a different value here.
    #[trace("TC-043", "FR-032-AC-6", "FR-033-AC-6", "FR-034-AC-6")]
    #[test]
    fn tc_043_each_material_step_hands_the_encoder_the_request_byte_limit() {
        for ceiling in [4_096, 5_000] {
            let seen = Cell::new(None);
            request_bytes_with(1, ceiling, |material, limits| {
                seen.set(Some(limits.max_bytes()));
                filament_canonical::to_vec(material, limits)
            })
            .expect("request encodes under its limit");
            assert_eq!(seen.get(), Some(ceiling), "request step");

            let seen = Cell::new(None);
            record_bytes_with(40, ceiling, |material, limits| {
                seen.set(Some(limits.max_bytes()));
                filament_canonical::to_vec(material, limits)
            })
            .expect("record encodes under its limit");
            assert_eq!(seen.get(), Some(ceiling), "record step");

            let seen = Cell::new(None);
            package_bytes_with(ceiling, |material, limits| {
                seen.set(Some(limits.max_bytes()));
                filament_canonical::to_vec(material, limits)
            })
            .expect("package encodes under its limit");
            assert_eq!(seen.get(), Some(ceiling), "package step");
        }
    }

    fn package_bytes(ceiling: u64) -> Result<Vec<u8>, super::MappingRequestError> {
        package_bytes_with(ceiling, |material, limits| {
            filament_canonical::to_vec(material, limits)
        })
    }

    fn package_bytes_with(
        ceiling: u64,
        encode: impl FnOnce(
            &GeneratedOutputPackageMaterial<'_>,
            filament_canonical::Limits,
        ) -> Result<Vec<u8>, filament_canonical::Error>,
    ) -> Result<Vec<u8>, super::MappingRequestError> {
        let generator = OutputGeneratorIdentity::new("agent-ix/filament-contract-ir")
            .expect("generator identity");
        let records = [record_fixture()];
        let limits = limits_with(ceiling, 9_007_199_254_740_993);
        package_material_bytes(
            &GeneratedOutputPackageMaterial {
                source_package: &source_package(),
                target_profile: &profile(),
                generator: &generator,
                target_bytes: "x",
                records: &records,
                limits: &limits,
            },
            &limits,
            encode,
        )
    }

    fn record_fixture() -> OutputMappingRecord {
        OutputMappingRecord {
            source: record_source(40),
            source_state: SourceFactState::Ready,
            dependencies: vec![
                MappingDependencyRef::new(
                    MappingDependencyKind::Semantic,
                    "agent-ix/owner",
                    "boolean",
                    "rev-owner",
                )
                .expect("dependency"),
            ],
            target_profile: profile(),
            disposition: MappingDisposition::Conditional,
            conditions: vec![
                MappingCondition::new(
                    "agent-ix/filament-specification",
                    "filament.output.ocl24/v1",
                    "1-draft.1",
                    "bounded",
                )
                .expect("condition"),
            ],
            causes: vec![],
            output_regions: vec![
                OutputByteRegion::new(9_007_199_254_740_993, u64::MAX).expect("region"),
            ],
            observation_adequacy: Some(
                ObservationAdequacyRef::new(
                    "agent-ix/filament-observation",
                    "filament.observation.result/v1",
                    "rev-observation",
                    ObservationAdequacyState::Adequate,
                )
                .expect("observation adequacy"),
            ),
            protocol_adequacy: Some(
                ProtocolAdequacyRef::new(
                    "agent-ix/filament-protocol",
                    "filament.protocol.result/v1",
                    "rev-protocol",
                    ProtocolAdequacyState::Demonstrated,
                )
                .expect("protocol adequacy"),
            ),
        }
    }

    /// The package material's own `maximum_request_bytes` is the ceiling, so
    /// the text and its length depend on each other: iterate to the length
    /// that equals the number written in it.
    fn package_ceiling() -> u64 {
        let mut ceiling = 100;
        for _ in 0..8 {
            let length = length(&package_text(ceiling));
            if length == ceiling {
                return ceiling;
            }
            ceiling = length;
        }
        panic!("the package text length has no fixed point");
    }

    fn package_text(maximum_request_bytes: u64) -> String {
        format!(
            "{{\"generator\":{{\"owner\":\"agent-ix/filament-contract-ir\"}},\
             \"limits\":{{\"maximum_emitted_bytes\":\"9007199254740993\",\
             \"maximum_expression_nodes\":\"1100\",\"maximum_mapping_work\":\"4200\",\
             \"maximum_nesting_depth\":\"130\",\"maximum_obligations\":\"40\",\
             \"maximum_records\":\"36\",\
             \"maximum_request_bytes\":\"{maximum_request_bytes}\"}},\
             \"records\":[{record}],\"source_package\":{package},\
             \"target_bytes\":\"x\",\"target_profile\":{profile}}}",
            record = record_text(),
            package = source_package_text(),
            profile = profile_text(),
        )
    }

    #[trace("TC-043", "FR-034-AC-6", "FR-034-AC-7", "FR-034-AC-8")]
    #[test]
    fn tc_043_package_material_is_the_hand_written_text_under_its_ceiling() {
        let ceiling = package_ceiling();
        let expected = package_text(ceiling);
        let bytes = package_bytes(ceiling).expect("exact ceiling encodes");
        assert_eq!(bytes, expected.as_bytes());
        // One byte lower: the limit written in the material is one lower too,
        // and the text keeps its length because both numbers have three digits.
        let refusal = package_bytes(ceiling - 1).expect_err("one byte under the length refuses");
        assert_eq!(
            refusal.code(),
            MappingRequestErrorCode::RequestLimitExceeded
        );
        assert_eq!(refusal.path(), "package");
    }

    #[trace("TC-043")]
    #[test]
    fn tc_043_absolute_region_arithmetic_overflow_refuses() {
        let region = OutputByteRegion::new(u64::MAX - 1, u64::MAX).expect("valid high region");
        assert_eq!(
            region
                .shifted(1)
                .expect_err("overflowing absolute region accepted")
                .code(),
            MappingRequestErrorCode::ArithmeticOverflow
        );
    }
}
