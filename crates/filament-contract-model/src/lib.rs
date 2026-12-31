//! Versioned, implementation-language-independent semantic contract model.
//!
//! This package is the cycle-free substrate shared by Filament owner crates and
//! the `filament-contract-ir` bounded-Kani crate. It intentionally has no
//! dependency on language, observation, protocol, temporal-logic, or bridge
//! packages.
//!
//! The fault-injection surface is test-only: a default build does not export
//! it (FR-019-AC-4).
//!
//! Untrusted JSON cannot deserialize directly into a validated package or
//! expression (FR-019-AC-8). Callers use the checked request decoders.
//!
//! ```compile_fail
//! let _: filament_contract_model::ContractPackage<filament_contract_model::ReferenceBody> =
//!     serde_json::from_str("{}").unwrap();
//! ```
//!
//! ```compile_fail
//! let _: filament_contract_model::Expression = serde_json::from_str("{}").unwrap();
//! ```
//!
//! Canonicalization requires an explicit profile (FR-019-AC-11).
//!
//! ```compile_fail
//! fn omit_profile<B: filament_contract_model::CanonicalBody>(
//!     package: &filament_contract_model::ContractPackage<B>,
//! ) {
//!     let _ = package.canonical_package();
//! }
//! ```
//!
#![cfg_attr(
    not(feature = "fault-injection"),
    doc = "```compile_fail,E0432\nuse filament_contract_model::MappingAllocationPoint;\n```"
)]
#![cfg_attr(
    not(feature = "fault-injection"),
    doc = "```compile_fail,E0599\nlet _ = filament_contract_model::MappingExecutionControl::fail_allocation_at;\n```"
)]
#![cfg_attr(
    not(feature = "test-support"),
    doc = "```compile_fail,E0432\nuse filament_contract_model::CheckedApplicationOperationFixture;\n```"
)]
#![cfg_attr(
    not(feature = "test-support"),
    doc = "```compile_fail,E0432\nuse filament_contract_model::CheckedApplicationOperationFixtureError;\n```"
)]
#![cfg_attr(
    not(feature = "test-support"),
    doc = "```compile_fail,E0599\nlet _ = filament_contract_model::CheckedApplicationOperation::from_test_fixture;\n```"
)]
#![cfg_attr(
    not(feature = "test-support"),
    doc = "```compile_fail,E0599\nlet _ = filament_contract_model::CheckedApplicationOperation::is_test_fixture;\n```"
)]
#![cfg_attr(
    feature = "test-support",
    doc = "```compile_fail,E0277\nuse filament_contract_model::{CheckedApplicationOperation, CheckedApplicationOperationFixture, CheckedPackageV2};\nlet operation = CheckedApplicationOperation::from_test_fixture(CheckedApplicationOperationFixture::default()).unwrap();\nlet _: CheckedPackageV2 = operation.into();\n```"
)]
#![cfg_attr(
    feature = "test-support",
    doc = "```compile_fail,E0277\nuse filament_contract_model::{CheckedApplicationOperation, CheckedApplicationOperationFixture, ContractPackageV1};\nlet operation = CheckedApplicationOperation::from_test_fixture(CheckedApplicationOperationFixture::default()).unwrap();\nlet _: ContractPackageV1 = operation.into();\n```"
)]
//! The artifact references have closed member sets (FR-019-AC-6, FR-038
//! "Artifact references"): a definition reference is `{authority, identity}`, a
//! source reference `{authority, identity}` and a locator
//! `{authority, identity}`. Each builds with exactly its members,
//!
//! ```
//! use filament_contract_model::{CheckedArtifactLocator, CheckedArtifactRef, CheckedSourceRef};
//! let _ = CheckedArtifactRef { authority: "a".into(), identity: "i".into() };
//! let _ = CheckedSourceRef {
//!     authority: "a".into(),
//!     identity: "i".into(),
//! };
//! let _ = CheckedArtifactLocator {
//!     authority: "a".into(),
//!     identity: "i".into(),
//! };
//! ```
//!
//! and fails to build with a further member, such as `revision`. Stable rustc
//! does not check the error code a `compile_fail` doctest names, and a type
//! change to an added `revision` field would fail these probes for another
//! reason, so the real oracles for a member added to a type are the positive
//! doctest above, whose literal must name every member, and
//! `tc_018_the_artifact_reference_member_sets_are_exact` in the root crate's
//! tests; these probes pin that an absent member is refused:
//!
//! ```compile_fail,E0560
//! let _ = filament_contract_model::CheckedArtifactRef {
//!     authority: "a".into(),
//!     identity: "i".into(),
//!     revision: "r".into(),
//! };
//! ```
//!
//! ```compile_fail,E0560
//! let _ = filament_contract_model::CheckedSourceRef {
//!     authority: "a".into(),
//!     identity: "i".into(),
//!     revision: "r".into(),
//! };
//! ```
//!
//! ```compile_fail,E0560
//! let _ = filament_contract_model::CheckedArtifactLocator {
//!     authority: "a".into(),
//!     identity: "i".into(),
//!     revision: "r".into(),
//! };
//! ```
//!
//! and no revision type exists:
//!
//! ```compile_fail,E0432
//! use filament_contract_model::CheckedRevision;
//! ```

#[cfg(test)]
extern crate self as filament_contract_model;

mod binding;
mod canonical;
mod certificate_identity;
mod certificate_member;
mod checked_package;
mod code;
mod conformance;
mod coverage;
mod decimal;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod exact_fixture;
mod expression;
mod identity;
mod limits;
mod output_mapping;
pub mod selected_population;
mod shared_reference;
pub mod source_obligation;
#[cfg(any(test, feature = "test-support"))]
#[path = "../tests/support/use_locations.rs"]
pub mod test_support;
pub use shared_reference::{ArtifactRef, LanguageRef, SemanticProfileRef, SemanticRef, WireRef};
mod wire;

/// Exact's typed stop and requested amount for bounded package-reader outcomes.
pub use filament_exact::{Needed, PhysicalStop, Stop};

pub use binding::{
    BoundClause, BoundPackage, EXECUTABLE_PROJECTION_FORMAT, EXECUTABLE_PROJECTION_SCHEMA,
};
pub use canonical::{
    CanonicalBody, CanonicalBytes, CanonicalKind, CanonicalOutput, CanonicalProfile,
    CANONICAL_PROFILE,
};
pub use certificate_identity::{
    CertificateNodeId, CertificateNodeIdError, CertificatePathSegment, MAX_CERTIFICATE_NODE_ORDINAL,
};
pub use certificate_member::CertificateMember;
pub use checked_package::clock_predicate_part_order;
pub use checked_package::admits_timed_profile;
pub use checked_package::CheckedInduction;
pub use checked_package::NominalReadBoundedError;
pub use checked_package::{
    compare_checked_node_ids, encode_checked_package_v2, initialize_operation_catalog,
    is_slot_parameter_name, read_checked_node_id_with_budget, read_checked_package,
    read_checked_package_bounded, with_checked_node_order, AdmissionBinding,
    BorrowedTypeInvariantForm, BoundDirection, BoundedDomainForm, CatalogReadError, CheckMode,
    CheckedArtifactLocator, CheckedArtifactRef, CheckedAuthoredCompositeDomain,
    CheckedBodyLocation, CheckedBodyLocationCursorError, CheckedBodyLocationCursorErrorCode,
    CheckedBodyLocationOrigin, CheckedBodyLocationRead, CheckedBodyLocationReadError,
    CheckedBodyLocationsWithBudget, CheckedBodySemanticLocation, CheckedBorrowedModelField,
    CheckedBorrowedModelObjectFields, CheckedBorrowedModelRecordField,
    CheckedBorrowedModelRecordFields, CheckedCallable, CheckedCallableBoundedError,
    CheckedCallableBoundedRead, CheckedCallableIdentity, CheckedCallableReadError,
    CheckedCallableReadErrorCode, CheckedCallableTableBounded, CheckedCallableTableBoundedError,
    CheckedCanonicalIntegerBound, CheckedCapability, CheckedCapabilityDisposition,
    CheckedClauseComparison, CheckedClausePopulation, CheckedClausePopulationBound,
    CheckedClausePopulationBounds, CheckedClausePopulationDomain, CheckedClausePopulationDomains,
    CheckedCollectionKind, CheckedComparisonClauseKind, CheckedComparisonError,
    CheckedComparisonObservation, CheckedComparisonOperand, CheckedComparisonOperandIdentity,
    CheckedComparisonOperandKind, CheckedComparisonOperator, CheckedComparisonPath,
    CheckedComparisonRead, CheckedComparisonRefusal, CheckedCompositeChildEdge,
    CheckedCompositeDomainKey, CheckedCompositeDomainPosition, CheckedCompositeOperand,
    CheckedCompositeOperandDomain, CheckedCompositeOperandError, CheckedCompositeOperands,
    CheckedCompositeOperator, CheckedCompositeShapeEntry, CheckedCompoundEqualityUnitTerm,
    CheckedDeclaration, CheckedDeclaredNodeId, CheckedDelayDistribution, CheckedDelayFamily,
    CheckedDelayQuantity, CheckedDependencyClockSelection, CheckedDependencySelection,
    CheckedDiagnosticCause, CheckedDiagnosticCode, CheckedDiagnosticStage, CheckedDiagnosticV2,
    CheckedDiagnosticsV2, CheckedDimensionOperand, CheckedDispatchBoundedReadError,
    CheckedDispatchCandidate, CheckedDispatchCandidateTable, CheckedDispatchReadError,
    CheckedDispatchView, CheckedEffectiveId, CheckedEqualityDecision, CheckedEqualityEnumMember,
    CheckedEqualityOperandDecision, CheckedEqualityOperator, CheckedEqualitySchedule,
    CheckedEqualityTermPathStep, CheckedExtensionClauseSchema, CheckedExtensionDefinition,
    CheckedExtensionGrammarSchema, CheckedExtensionNodeSchema, CheckedExtensionProduction,
    CheckedExtensionRefusalDetail, CheckedExtensionTypedNodeSchema, CheckedJson, CheckedJsonError,
    CheckedKeyOrdinal, CheckedMemberType, CheckedMemberTypeReader, CheckedMemberTypeView,
    CheckedModelField, CheckedModelFieldReadError, CheckedModelFieldReadErrorCode,
    CheckedModelFieldsError, CheckedModelObjectFields, CheckedModelOperation,
    CheckedModelOperationsBounded, CheckedModelPopulation, CheckedModelPopulationCatalogBounded,
    CheckedModelPopulationCatalogBoundedError, CheckedModelPopulationCatalogLocus,
    CheckedModelPopulationMember, CheckedModelPopulationMemberUnresolved, CheckedModelRecordField,
    CheckedModelRecordFields, CheckedModelRecordFieldsError, CheckedModelTimeBoundedError,
    CheckedModelTimeBoundedRead, CheckedModelTimeReadError, CheckedModelTimeReadErrorCode,
    CheckedModelTuplePosition, CheckedModelTuplePositions, CheckedModelTupleReadError,
    CheckedModelTupleReadErrorCode, CheckedMonitorBufferRef, CheckedMonitorClock,
    CheckedMonitorClockBoundedReadError, CheckedMonitorClockRead, CheckedMonitorClockReadError,
    CheckedMonitorClockReadErrorCode, CheckedMonitorEntryRef, CheckedMonitorPlanRef,
    CheckedNativeTraversalBudget, CheckedNodeComparisonError, CheckedNodeComparisonErrorCode,
    CheckedNodeDependenciesView, CheckedNodeId, CheckedNodeKind, CheckedNodeOrderIndex,
    CheckedNodeOrderRank, CheckedNodeOwner, CheckedNodePathSegment, CheckedNodeProjectionV2,
    CheckedNodeTag, CheckedOccurrence, CheckedOccurrenceRole, CheckedOperationEffect,
    CheckedOperationEffectOrigin, CheckedOperationEffectProvenance, CheckedOperationEffectRef,
    CheckedOperationEffectRow, CheckedOperationModeView, CheckedOperationParameter,
    CheckedOperationReadBoundedError, CheckedOperationReadError, CheckedOperationReadErrorCode,
    CheckedOperationViewError, CheckedOriginalDeclarationId, CheckedOwnedNodeId,
    CheckedPackageDispatchResult, CheckedPackageEvidence, CheckedPackageEvidenceInsertionError,
    CheckedPackageIncomplete, CheckedPackageLimit, CheckedPackageLockV2, CheckedPackageNodeRef,
    CheckedPackageReadLimits, CheckedPackageRefusal, CheckedPackageRefusalCause,
    CheckedPackageRefusalCode, CheckedPackageRefusalData, CheckedPackageRefusalLocation,
    CheckedPackageSidecarsRef, CheckedPackageSourceCorrespondenceRef, CheckedPackageV2,
    CheckedPackageV2BudgetedReadResult, CheckedPackageV2ReadResult, CheckedParameterDeclaration,
    CheckedParameterDeclarationError, CheckedProbabilisticClaim, CheckedProbabilisticClaimNode,
    CheckedProtocolActivation, CheckedProtocolActivationRow, CheckedProtocolBoundary,
    CheckedProtocolDecisionRead, CheckedProtocolLocation, CheckedProtocolLocationBoundedError,
    CheckedProtocolLocationOrigin, CheckedProtocolLocationReadError, CheckedProtocolRefusalDetail,
    CheckedProtocolSemanticLocation, CheckedRandomParameter, CheckedRational,
    CheckedReachesPopulationError, CheckedReferenceTraversalError,
    CheckedReferenceTraversalErrorCode, CheckedRefinementInternal, CheckedRefinementStepRowRegion,
    CheckedRelationshipEnd, CheckedRelationshipEndError, CheckedRelationshipEndFlags,
    CheckedResolvedEqualityUnit, CheckedResolvedEqualityUnitForm, CheckedReward,
    CheckedScalarClaimError, CheckedScalarClaimErrorCode, CheckedScalarClaimSelection,
    CheckedScalarClaimView, CheckedScalarOperand, CheckedScalarOperandChild,
    CheckedScalarOperandError, CheckedScalarOperandRange, CheckedSchedulabilityClaimRef,
    CheckedSchedulabilityClaimRow, CheckedSchedulabilityKind,
    CheckedSchedulabilityModeSwitchBinding, CheckedSchedulabilityModeSwitchBindingRef,
    CheckedSchedulabilityReleaseBinding, CheckedSchedulabilityReleaseBindingRef,
    CheckedSchedulabilityTaskRef, CheckedSchedulingPolicy, CheckedSelectedFunctionName,
    CheckedSelectedModelPopulations, CheckedSelectedOperationWitness, CheckedSelection,
    CheckedSelectionRole, CheckedSemanticGraphV2, CheckedSemanticGraphView, CheckedSemanticNodeV2,
    CheckedSemanticNodeView, CheckedSourceMapEntry, CheckedSourceOperation,
    CheckedSourceOperationBoundedReadError, CheckedSourceOperationCallableBounded,
    CheckedSourceOperationCallableBoundedError, CheckedSourceOperationReadError,
    CheckedSourceOperationReadErrorCode, CheckedSourceOperationsBounded, CheckedSourceRef,
    CheckedSourceRegion, CheckedStepExecution, CheckedStepRelationBody,
    CheckedStepRelationCapability, CheckedStepRelationObligationIdentity, CheckedSupportValue,
    CheckedTaskArrival, CheckedTaskCriticality, CheckedTemporalIntervalSource, CheckedTermDataV2,
    CheckedTraversalBudget, CheckedTypeArgumentRefusalDetail, CheckedUnitConversionEdge,
    CheckedUnitDimensionTerm, CheckedUnsupportedCompositeOperand, CheckedUseLocation,
    CheckedUseLocationLocus, CheckedUseLocationRead, CheckedUseLocationReadError,
    CheckedUseLocationRoot, CheckedUseLocationSlot, CheckedUseLocations,
    CheckedUseSemanticLocation, CheckedWorkload, CheckedWorkloadWeight, ClaimForm, ClaimNameRow,
    ClockConfiguration, ClockExactNumber, CompleteContractNodeV2, CompleteContractPackageV2,
    CompleteLoweringProfileV2, CompleteLoweringRecordV2, CompleteLoweringResultV2,
    CompositeTypeForm, ContractBodyIncompleteV1, ContractBodyRefusalV1, ContractDependencies,
    ContractDependencyInput, ContractDispositionV1, ContractFeatureRecordV1,
    ContractGuardContextErrorV1, ContractGuardContextFailureCauseV1, ContractGuardContextFailureV1,
    ContractGuardContextViewV1, ContractGuardReferenceV1, ContractLoweredGuardContextV1,
    ContractLoweredResultV1, ContractLoweredScalarOperandsV1, ContractNodeSourcesV1,
    ContractOccurrenceKeyV1, ContractPackageDependencyV2, ContractPackageReadResult,
    ContractPackageV1, ContractPackageWireV1, ContractPathGuardV1, ContractProvenanceV1,
    ContractReachedClosureV1, ContractReachedNodeV1, ContractRefusalSourcesV1,
    ContractRequestSourcesV1, ContractResultBoundV1, ContractResultContextV1, ContractResultViewV1,
    ContractRootViewError, ContractRootViewV1, ContractScalarOperandChildV1,
    ContractScalarOperandErrorV1, ContractScalarOperandV1, ContractScalarOperandViewV1,
    ContractScalarOwnRangeV1, ContractSelectedReferenceV1, ContractSemanticGraphV1,
    ContractSourceHandoffError, ContractSourceKeyV1, ContractSourceMapV1, ContractSourceV1,
    ContractUnsupportedSourceKindError, CorrespondenceForm, DiagnosticNode, DiagnosticText,
    DimensionTerm, ExactTypeProjection, ExactTypeProjectionBoundedError, ExactTypeProjectionError,
    ExactTypeProjectionErrorCode, ExpressionForm, FairnessMember, FunctionForm, HybridForm,
    JsonPointer, LeasedVec, LoweringProfileRef, ModelForm, ModelUnionScope, NativeJoinLocus,
    NativeJoinLocusSource, NominalBody, OperationBody, OperationBodyRow, PackageReadStage,
    ProbabilisticActivation, ProbabilisticBound, ProbabilisticClaimForm, ProbabilisticConfidence,
    ProbabilisticEvent, ProbabilisticExact, ProbabilisticForm, ProbabilisticMeasure,
    ProbabilisticReachTarget, ProbabilisticScheduler, ProbabilisticWeighting, ProtocolForm,
    RelationForm, ScalarTypeForm, SelectedClockCollectionLayer, SelectedEnumDeclarationRow,
    SelectedEnumMemberRow, SelectedExactDeclarationForm, SelectedExactDeclarationRow,
    SelectedExactFieldRow, SelectedExactIdentities, SelectedExactIdentity, SelectedFactEquality,
    SelectedFactEqualityId, SelectedFactField, SelectedFactFieldId, SelectedFactIds,
    SelectedFactRows, SelectedFacts, SelectedFactsError, SelectedFactsErrorCode,
    SelectedModelEnumBoundedError, SelectedModelEnumDeclarationRow, SelectedModelEnumError,
    SelectedModelEnumErrorCode, SelectedModelEnumMemberRow, SelectedModelEnumRows,
    SelectedModelEnumShapeCaseRow, SelectedModelEnumShapeRow, SelectedModelEnums,
    SelectedModelUnionCaseRow, SelectedModelUnionPayload, SelectedModelUnionRow,
    SelectedMonitorAuthorityComponent, SelectedMonitorAuthorityErrorCode,
    SelectedMonitorAuthorityReceipt, SelectedMonitorAuthorityRow, SelectedMonitorAuthorityRowError,
    SelectedMonitorClosureRows, SelectedMonitorLayoutContext, SelectedMonitorTimeSource,
    SelectedMonitorTypeClosure, SelectedMonitorTypeClosureBoundedError,
    SelectedMonitorTypeClosureError, SelectedMonitorTypeClosureErrorCode,
    SelectedOperationIdentity, SelectedOperationMemberBoundedError, SelectedOperationMemberError,
    SelectedOperationMemberErrorCode, SelectedOperationMemberRow, SelectedOperationMembers,
    SelectedOperationMembersBounded, SelectedRecordFieldView, SelectedRecordView,
    SelectedSourceClockRows, SelectedSourceCollectionRow, SelectedSourceEnumRow,
    SelectedSourceObjectError, SelectedSourceObjectErrorCode, SelectedSourceObjectMember,
    SelectedSourceObjectOperation, SelectedSourceObjectRow, SelectedSourceObjects,
    SelectedSourceOperationBoundedError, SelectedSourceOperationRow, SelectedSourceOperations,
    SelectedSourceOperationsBounded, SelectedSourcePopulation, SelectedSourceRecordMemberRow,
    SelectedSourceRecordRow, SelectedSourceTupleRow, SelectedSourceUnionRow, SelectedSourceUnitRow,
    SelectedTupleDeclarationRow, SelectedTuplePositionRow, SelectedTypeDeclarations,
    SelectedTypeDeclarationsBoundedError, SelectedTypeDeclarationsError, SelectedTypeDimension,
    SelectedTypeModelUnit, SelectedTypeObject, SelectedTypeObjectClockField,
    SelectedTypeObjectField, SelectedTypeObjectOperation, SelectedTypeOperationParameter,
    SelectedTypeRecord, SelectedTypeTuple, SelectedTypeUnit, SelectedUnionClockPayloadRow,
    SelectedUnionMemberRow, StateForm, StepIdentityField, StepIdentityKind, StepReadSet,
    TemporalBinding, TemporalClauseName, TemporalForm, TerminalDeclaration, TerminalRow,
    TimedModelForm, TypeInvariantFormRow, ValueForm, CHECKED_PACKAGE_V2, CONTRACT_PACKAGE_VERSION,
};
pub use checked_package::{encode_checked_package_rows_v2, CheckedPackageRowsV2, CheckedRows};
pub use checked_package::{
    read_checked_package_structural, read_checked_package_with_catalog_bounded, DefinitionCatalog,
};
pub use checked_package::{NodeHandle, NodeIdMap};

pub use checked_package::{
    encode_checked_package_v2_with_path_condition_frames,
    encode_checked_package_v2_with_protocol_requirement_occurrences,
    encode_checked_package_v2_with_requirement_items,
    encode_checked_package_v2_with_type_invariant_forms, CapabilityKind, DomainKey, DomainKind,
    OperationContractRecord, OperationPopulation, PathConditionFrame, PathConditionFrameId,
    PathConditionIter, PathConditionView, RequirementExtent, RequirementGuard, RequirementItemRow,
    RequirementRecord, ValueValidityRecord,
};

pub use checked_package::CheckedFieldReadForm;
pub use checked_package::CheckedImportedOperationClause;
pub use checked_package::{
    encode_checked_package_v2_with_protocol_correlation_occurrences,
    CheckedProtocolRequirementOccurrence, ProtocolCorrelationGroup, ProtocolCorrelationProvenance,
    ProtocolCorrelationReadError, ProtocolCorrelationRow, ProtocolCorrelationTable,
    ProtocolRequirementOccurrenceRow, UnavailableCorrelationProvenance,
    UnavailableProtocolRequirementProvenance,
};
pub use checked_package::{resolve_held_id, HeldIdRefusal, HeldIn};
pub use checked_package::{
    term_ordinals, ApplicationOperator, CheckedAbstractionConstructor,
    CheckedAbstractionConversion, CheckedAbstractionField, CheckedAbstractionFieldSelector,
    CheckedAbstractionFrame,
    CheckedAbstractionIdentity, CheckedAbstractionObject, CheckedAbstractionOutcome,
    CheckedAbstractionParameter, CheckedAbstractionPopulation, CheckedAbstractionRelationship,
    CheckedApplicationOperation, CheckedApplicationOperationForm, CheckedBindingName,
    CheckedBindingNameKind, CheckedCompactModelCorrespondenceMember, CheckedFairnessGranularity,
    CheckedFairnessKind, CheckedFairnessTarget, CheckedFieldScope, CheckedFrameModification,
    CheckedIntervalEnd, CheckedLiteralBytes, CheckedLiteralRead, CheckedLiteralValue,
    CheckedModelCorrespondenceMember, CheckedOperationAnchorBody, CheckedOperationConstraint,
    CheckedOperationFormError, CheckedOperationInteger, CheckedOperationInterval,
    CheckedOperationLaw, CheckedOperationLeaf, CheckedOperationMember, CheckedOperationMode,
    CheckedOperationRational, CheckedOperationRead, CheckedScopedDeletion, CheckedTerm,
    CheckedTypeArgumentAlias, LawRole, LiteralKind, OperationConstraintKind, OperationMemberKind,
    OperationModeKind, RefinementAbstractClass, RefinementAssume, RefinementClassCatalog,
    RefinementConcreteClass, RefinementDrain, RefinementEnsure, RefinementFairnessKind,
    RefinementField, RefinementGranularity, RefinementHistory, RefinementHistoryUpdate,
    RefinementKey, RefinementMemoryClass, RefinementMemoryModel, RefinementObject, RefinementOpen,
    RefinementPackageNodeKey, RefinementPopulation, RefinementStep, RefinementStepArgument,
    RefinementStepTarget, RefinementTsoModel, StateClauseKind,
};
pub use checked_package::{
    AdmittedEqualityBoundedReadError, AdmittedEqualityReadError, AdmittedEqualityReadErrorCode,
    EqualityDimensionRole, EqualityFactWitness, EqualityOperandTypeRole, EqualityUnitRole,
    EqualityWitnessKind, LeasedEqualityDecision, SelectedEqualityApplicationRow,
    SelectedEqualityFactRow,
};
#[cfg(feature = "test-support")]
pub use checked_package::{
    CheckedApplicationOperationFixture, CheckedApplicationOperationFixtureError,
};
pub use checked_package::{
    CheckedComponentClause, CheckedCompositionComponent, CheckedCompositionPremise,
    CheckedDependencyOperand, CheckedEnvironmentEntry, CheckedEnvironmentSupplies,
    CheckedFairnessSupply, CheckedGuaranteeMeasure, CheckedGuaranteeProgress, CheckedOperandEntry,
};
pub use checked_package::{CheckedExecutionPointError, CheckedExecutionPointRefusal};
pub use checked_package::{
    CheckedModelVariantBody, CheckedModelVariantCase, CheckedVariantPayloadType,
};
pub use code::{Std001Code, Std001CodeError};
pub use conformance::{
    expected_inventory, run_corpus, ConformanceOperation, FixtureResult, FixtureStatus,
    RunnerError, RunnerErrorCode, ToolIdentity, ValidationOptions, CONFORMANCE_BOUNDARIES,
    CONFORMANCE_PROTOCOL, CONFORMANCE_SCHEMA_ID, MAX_CONFORMANCE_FILE_BYTES,
    MAX_CONFORMANCE_FIXTURES, MAX_CONFORMANCE_TOTAL_BYTES, PACKAGE_SCHEMA_ID,
    PUBLIC_CONSTRUCT_TAGS,
};
pub use coverage::{
    classify_coverage, ArtifactCoverageRow, ArtifactId, ArtifactTrace, CoverageClass,
    CoverageReport, CoverageResult, OrphanReason, RequirementCoverageRow, TraceDepth,
};
pub use expression::{
    BooleanOperator, CollectionType, ComparisonOperator, DeclarationEnvironment,
    DischargedObligation, EnumDeclaration, EnumVariantDeclaration, Expression, ExpressionKind,
    FunctionParameter, IntegerDomain, IntegerType, NumericOperator, OverflowPolicy,
    PureFunctionDeclaration, QuantifierDomain, QuantifierKind, RationalType, RecordDeclaration,
    RecordFieldDeclaration, RecordLiteralField, SymbolName, TypeDeclaration, TypedExpression,
    TypedNode, ValueDeclaration, ValueDeclarationKind, ValueType, MAX_EXPRESSION_DEPTH,
    MAX_EXPRESSION_NODES, MAX_TEXT_LENGTH,
};
pub use identity::{
    AnchorName, Clause, ClauseId, ClauseKind, ClauseRef, ContractPackage,
    DefinednessObligationKind, DependencyIdentity, DependencyKind, DependencyName,
    DependencySource, Diagnostic, DiagnosticCode, ExecutionPoint, ExecutionPointName, PackageId,
    ReferenceBody, Requirement, RequirementId, RequirementRef, RequirementRevision, SchemaVersion,
    SemanticIdentity, Severity, SourceDocumentId, SourceIdentity, SourceLocation, SourceRevision,
    SourceSpan, StateObservation,
};
pub use limits::{
    MAX_SEMANTIC_COLLECTION_ITEMS, MAX_SEMANTIC_DEPTH, MAX_SEMANTIC_NODES, MAX_WIRE_JSON_DEPTH,
};
pub use output_mapping::{
    assemble_output_package, map_admitted_request, map_admitted_request_controlled,
    AdmittedMappingObligation, AdmittedMappingRequest, CompletedMappings, GeneratedOutputPackage,
    MappingCancellation, MappingCancellationToken, MappingCandidate, MappingCause,
    MappingCondition, MappingDependencyKind, MappingDependencyRef, MappingDisposition,
    MappingExecutionControl, MappingLimits, MappingRecordSource, MappingRequestError,
    MappingRequestErrorCode, MappingSourcePackageRef, ModelSourceSelection,
    NativeSourceSelection, ObservationAdequacyRef, ObservationAdequacyState, OutputByteRegion,
    OutputCapability, OutputGeneratorIdentity, OutputMapper, OutputMappingProfile,
    OutputMappingRecord, OutputTargetFamily, ProtocolAdequacyRef, ProtocolAdequacyState,
    RequestedMappingObligation, SemanticSourceSelection, SourceFactState,
    StructuralObservationOutcome, StructuralObservationRef, StructuralObserverIdentity,
    OUTPUT_MAPPING_REVISION,
};

#[cfg(feature = "fault-injection")]
pub use output_mapping::MappingAllocationPoint;

/// Borrowed admitted unit and enum projections with producer identity rows.
pub use checked_package::nominal_reads;
