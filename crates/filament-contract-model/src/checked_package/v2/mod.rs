//! Strict reader for FSpec I04 `filament.checked-package/v2`, the sole admitted
//! `CheckedPackage` contract.
//!
//! Implements the I04 contract described by AD-006. The wire shape this
//! module admits is stated here, in the types and checks below, rather than
//! by pointing at a revision of another repository. Model, source, and
//! definition selections retain the owning names and exact structure.

mod abstraction;
mod budgeted_read;
pub use budgeted_read::CheckedPackageV2BudgetedReadResult;
mod callable;
mod induction;
pub use induction::CheckedInduction;
mod checked_json;
pub(super) mod document_de;
pub(in crate::checked_package) use budgeted_read::denial as decode_denial;
pub use checked_json::{CheckedJson, CheckedJsonError};
pub(in crate::checked_package) use document_de::{DecodeContext, exact_vec};
mod model_operations;
pub use model_operations::{
    CheckedModelOperation, CheckedModelOperations, CheckedModelOperationsBounded,
    CheckedOperationParameter, CheckedOperationReadBoundedError, CheckedOperationReadError,
    CheckedOperationReadErrorCode,
};
mod checked_term_data;
mod clause_populations;
pub use clause_populations::CheckedClausePopulation;
mod claim_terminal;
pub use claim_terminal::{TerminalDeclaration, TerminalRow};
mod closure_index;
mod comparison_operands;
mod composite_operands;
mod contract_package;
mod dependency_references;
mod dispatch_projection;
mod edge_existence;
pub(in crate::checked_package) mod encode;
mod equality_projection;
mod execution_point;
mod execution_point_accessor;
mod extension;
mod extension_body;
mod flat_wire;
mod frame;
mod graph_storage;
mod guarantee_composition;
mod guarantee_terms;
mod hybrid;
mod identity;
mod intake;
mod lock_tables;
mod lossless;
mod lower;
mod model_correspondence;
mod model_enum_witness;
mod model_fields;
mod model_members;
mod model_occurrence;
mod model_population_catalog;
mod model_root;
mod monitor_plan;
mod name_table;
mod native_join_budget;
mod native_join_storage;
mod natural;
mod node_index;
mod node_lookup;
mod node_order;
pub use node_order::{CheckedNodeOrderIndex, CheckedNodeOrderRank, with_checked_node_order};
mod probabilistic;
mod probabilistic_claim_read;
mod probabilistic_join;
mod probabilistic_read;
pub use probabilistic_claim_read::{
    BoundDirection, CheckedProbabilisticClaimNode, FairnessMember, ProbabilisticActivation,
    ProbabilisticBound, ProbabilisticClaimForm, ProbabilisticConfidence, ProbabilisticEvent,
    ProbabilisticExact, ProbabilisticMeasure, ProbabilisticReachTarget, ProbabilisticScheduler,
    ProbabilisticWeighting,
};
pub use probabilistic_read::{
    CheckedDelayDistribution, CheckedDelayFamily, CheckedDelayQuantity, CheckedRandomParameter,
    CheckedReward, CheckedSupportValue, CheckedWorkload, CheckedWorkloadWeight,
};
mod requirement_records;
pub use requirement_records::{
    CapabilityKind, DomainKey, DomainKind, OperationContractRecord, OperationPopulation,
    PathConditionFrame, PathConditionFrameId, PathConditionIter, PathConditionView,
    RequirementExtent, RequirementGuard, RequirementItemRow, RequirementRecord,
    ValueValidityRecord,
};
mod retained_index;
#[cfg(test)]
mod structural_order_oracle;
pub use node_index::{HeldIdRefusal, HeldIn, resolve_held_id};
mod operation_catalog;
mod operation_catalog_index;
pub(in crate::checked_package) mod read_charge;
pub use operation_catalog::{CatalogReadError, initialize_operation_catalog};
mod body_location_read;
mod node_id_read;
mod traversal_budget;
pub use node_id_read::{CheckedOwnedNodeId, read_checked_node_id_with_budget};
pub use traversal_budget::{
    CheckedNativeTraversalBudget, CheckedNodeComparisonError, CheckedNodeComparisonErrorCode,
    CheckedTraversalBudget, compare_ids as compare_checked_node_ids,
};
mod body_locations;
mod use_location_read;
mod use_location_walk;
mod use_locations;
pub use use_location_read::{
    CheckedUseLocationRead, CheckedUseLocationReadError, CheckedUseLocations,
};
pub use use_location_walk::CheckedUseLocationLocus;
mod claim_names;
mod composition_coordinates;
mod declaration_region;
mod type_invariants;
pub use type_invariants::{BorrowedTypeInvariantForm, TypeInvariantFormRow};
mod operation_bodies;
mod operation_effects;
mod operation_witness;
mod operations;
mod owner;
mod parameter_declaration;
mod protocol_body;
mod protocol_correlation;
mod protocol_locations;
mod protocol_requirement_occurrences;
mod reaches_population;
mod refinement;
mod relationship_end;
mod runtime_type_projection;
mod rust_spelling;
mod scalar_claim;
mod scalar_operands;
mod schedulability;
mod selected_document;
mod selected_facts;
mod selection_equality;
mod source_clock_join;
mod source_join;
mod source_map;
mod source_object;
mod source_operation;
mod source_rendering;
mod stage_storage;
mod state;
mod step_read;
mod step_relation;
mod structural;
mod temporal;
mod temporal_binding;
mod temporal_clause_names;
mod temporal_intervals;
mod term_json;
// The node views are consumed as each validator moves off `serde_json::Value`.
#[allow(dead_code)]
mod term_view;
#[allow(unused_imports)]
pub(in crate::checked_package) use term_view::{
    NodeIdRead, TermItems, TermMembers, TermNode, TermSubterm, TermSubterms, TermView,
};
mod timed_model;
mod typed_terms;
mod vocabulary;

pub use body_location_read::{
    CheckedBodyLocationCursorError, CheckedBodyLocationCursorErrorCode, CheckedBodyLocationRead,
    CheckedBodyLocationReadError, CheckedBodyLocationsWithBudget,
};
pub use callable::{
    CheckedCallable, CheckedCallableIdentity, CheckedCallableRead, CheckedCallableReadError,
    CheckedCallableReadErrorCode, CheckedCallableTable,
};
pub use checked_term_data::*;
pub use comparison_operands::{
    CheckedClauseComparison, CheckedComparisonClauseKind, CheckedComparisonError,
    CheckedComparisonObservation, CheckedComparisonOperand, CheckedComparisonOperandIdentity,
    CheckedComparisonOperandKind, CheckedComparisonOperator, CheckedComparisonPath,
    CheckedComparisonRead, CheckedComparisonRefusal,
};
pub use composite_operands::{
    CheckedAuthoredCompositeDomain, CheckedCanonicalIntegerBound, CheckedCompositeChildEdge,
    CheckedCompositeDomainKey, CheckedCompositeDomainPosition, CheckedCompositeOperand,
    CheckedCompositeOperandDomain, CheckedCompositeOperandError, CheckedCompositeOperands,
    CheckedCompositeOperator, CheckedCompositeShapeEntry, CheckedUnsupportedCompositeOperand,
};
pub use contract_package::{
    ContractBodyIncompleteV1, ContractBodyRefusalV1, ContractDependencies, ContractDependencyInput,
    ContractDispositionV1, ContractFeatureRecordV1, ContractGuardContextErrorV1,
    ContractGuardContextFailureCauseV1, ContractGuardContextFailureV1, ContractGuardContextViewV1,
    ContractGuardReferenceV1, ContractLoweredGuardContextV1, ContractLoweredResultV1,
    ContractLoweredScalarOperandsV1, ContractNodeSourcesV1, ContractOccurrenceKeyV1,
    ContractPackageReadResult, ContractPackageV1, ContractPackageWireV1, ContractPathGuardV1,
    ContractProvenanceV1, ContractReachedClosureV1, ContractReachedNodeV1,
    ContractRefusalSourcesV1, ContractRequestSourcesV1, ContractResultBoundV1,
    ContractResultContextV1, ContractResultViewV1, ContractRootViewError, ContractRootViewV1,
    ContractScalarOperandChildV1, ContractScalarOperandErrorV1, ContractScalarOperandV1,
    ContractScalarOperandViewV1, ContractScalarOwnRangeV1, ContractSelectedReferenceV1,
    ContractSemanticGraphV1, ContractSourceHandoffError, ContractSourceKeyV1, ContractSourceMapV1,
    ContractSourceV1, ContractUnsupportedSourceKindError,
};
pub use dispatch_projection::{
    CheckedDispatchBoundedReadError, CheckedDispatchReadError, CheckedDispatchView,
};
pub use equality_projection::{
    AdmittedEqualityBoundedReadError, AdmittedEqualityReadError, AdmittedEqualityReadErrorCode,
    EqualityDimensionRole, EqualityFactWitness, EqualityOperandTypeRole, EqualityUnitRole,
    EqualityWitnessKind, LeasedEqualityDecision, SelectedEqualityApplicationRow,
    SelectedEqualityFactRow,
};
pub use execution_point_accessor::{CheckedExecutionPointError, CheckedExecutionPointRefusal};
pub use guarantee_terms::{
    CheckedComponentClause, CheckedCompositionComponent, CheckedCompositionPremise,
    CheckedEnvironmentEntry, CheckedEnvironmentSupplies, CheckedFairnessSupply,
    CheckedGuaranteeMeasure, CheckedGuaranteeProgress,
};
pub use identity::*;
pub use lower::*;
pub use model_enum_witness::{
    SelectedModelEnumBoundedError, SelectedModelEnumDeclarationRow, SelectedModelEnumError,
    SelectedModelEnumErrorCode, SelectedModelEnumMemberRow, SelectedModelEnumRows,
    SelectedModelEnumShapeCaseRow, SelectedModelEnumShapeRow, SelectedModelEnums,
};
pub use model_fields::{
    CheckedBorrowedModelField, CheckedBorrowedModelObjectFields, CheckedBorrowedModelRecordField,
    CheckedBorrowedModelRecordFields, CheckedCollectionKind, CheckedMemberType,
    CheckedMemberTypeReader, CheckedMemberTypeView, CheckedModelField, CheckedModelFieldReadError,
    CheckedModelFieldReadErrorCode, CheckedModelFieldsError, CheckedModelObjectFields,
    CheckedModelRecordField, CheckedModelRecordFields, CheckedModelRecordFieldsError,
    CheckedModelTuplePosition, CheckedModelTuplePositions, CheckedModelTupleReadError,
    CheckedModelTupleReadErrorCode, CheckedModelVariantBody, CheckedModelVariantCase,
    CheckedVariantPayloadType,
};
pub use model_population_catalog::{
    CheckedModelPopulation, CheckedModelPopulationCatalog, CheckedModelPopulationCatalogBounded,
    CheckedModelPopulationCatalogBoundedError, CheckedModelPopulationCatalogError,
    CheckedModelPopulationCatalogLimitKind, CheckedModelPopulationCatalogLimits,
    CheckedModelPopulationCatalogLocus, CheckedModelPopulationMember,
    CheckedModelPopulationMemberUnresolved, CheckedSelectedModelPopulations,
};
pub use monitor_plan::{
    CheckedMonitorBufferRef, CheckedMonitorClock, CheckedMonitorClockBoundedReadError,
    CheckedMonitorClockRead, CheckedMonitorClockReadError, CheckedMonitorClockReadErrorCode,
    CheckedMonitorEntryRef, CheckedMonitorPlanRef, SelectedMonitorAuthorityComponent,
    SelectedMonitorAuthorityErrorCode, SelectedMonitorAuthorityReceipt,
    SelectedMonitorAuthorityRow, SelectedMonitorAuthorityRowError, SelectedMonitorClosureRows,
    SelectedMonitorLayoutContext, SelectedMonitorTimeSource, SelectedMonitorTypeClosure,
    SelectedMonitorTypeClosureBoundedError, SelectedMonitorTypeClosureError,
    SelectedMonitorTypeClosureErrorCode,
};
pub use native_join_budget::{
    NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource, NativeJoinVisitDenial,
    PackageReadStage,
};
pub use native_join_storage::{DiagnosticNode, DiagnosticText, LeasedVec};
pub use nominal_reads::NominalReadBoundedError;
pub use protocol_locations::CheckedProtocolLocationReadError;
pub use protocol_requirement_occurrences::{
    CheckedProtocolRequirementOccurrence, ProtocolRequirementOccurrenceRow,
    UnavailableProtocolRequirementProvenance,
};
pub use selected_facts::{
    SelectedFactEquality, SelectedFactEqualityId, SelectedFactField, SelectedFactFieldId,
    SelectedFactIds, SelectedFactRows, SelectedFacts, SelectedFactsError, SelectedFactsErrorCode,
};
pub use timed_model::{
    CheckedModelTimeRead, CheckedModelTimeReadError, CheckedModelTimeReadErrorCode,
    clock_predicate_part_order,
};
mod exact_projection;
pub use claim_names::ClaimNameRow;
pub use exact_projection::{
    ExactTypeProjection, ExactTypeProjectionBoundedError, ExactTypeProjectionError,
    ExactTypeProjectionErrorCode, ModelUnionScope, SelectedEnumDeclarationRow,
    SelectedEnumMemberRow, SelectedExactDeclarationForm, SelectedExactDeclarationRow,
    SelectedExactFieldRow, SelectedExactIdentities, SelectedExactIdentity,
    SelectedModelUnionCaseRow, SelectedModelUnionPayload, SelectedModelUnionRow,
    SelectedRecordFieldView, SelectedRecordView, SelectedSourceCollectionRow,
    SelectedSourceEnumRow, SelectedSourceRecordMemberRow, SelectedSourceRecordRow,
    SelectedSourceTupleRow, SelectedSourceUnionRow, SelectedSourceUnitRow,
    SelectedTupleDeclarationRow, SelectedTuplePositionRow, SelectedUnionClockPayloadRow,
    SelectedUnionMemberRow,
};
pub use operation_bodies::{OperationBody, OperationBodyRow};
pub use operation_effects::{
    CheckedOperationEffect, CheckedOperationEffectOrigin, CheckedOperationEffectProvenance,
    CheckedOperationEffectRef, CheckedOperationEffectRow,
};
pub use operation_witness::{
    SelectedOperationIdentity, SelectedOperationMemberError, SelectedOperationMemberErrorCode,
    SelectedOperationMemberRow, SelectedOperationMembers,
};
pub use parameter_declaration::{CheckedParameterDeclaration, CheckedParameterDeclarationError};
pub use protocol_body::{
    CheckedProtocolActivation, CheckedProtocolActivationRow, CheckedProtocolBoundary,
};
pub use protocol_correlation::{
    ProtocolCorrelationGroup, ProtocolCorrelationProvenance, ProtocolCorrelationReadError,
    ProtocolCorrelationRow, ProtocolCorrelationTable, UnavailableCorrelationProvenance,
};
pub use reaches_population::CheckedReachesPopulationError;
pub use refinement::*;
pub use relationship_end::{
    CheckedRelationshipEnd, CheckedRelationshipEndError, CheckedRelationshipEndFlags,
};
pub use runtime_type_projection::{
    SelectedTypeDeclarations, SelectedTypeDeclarationsBoundedError, SelectedTypeDeclarationsError,
    SelectedTypeDimension, SelectedTypeModelUnit, SelectedTypeObject, SelectedTypeObjectClockField,
    SelectedTypeObjectField, SelectedTypeObjectOperation, SelectedTypeOperationParameter,
    SelectedTypeRecord, SelectedTypeTuple, SelectedTypeUnit,
};
pub use scalar_claim::{
    CheckedScalarClaimError, CheckedScalarClaimErrorCode, CheckedScalarClaimSelection,
    CheckedScalarClaimView,
};
pub use scalar_operands::{
    CheckedScalarOperand, CheckedScalarOperandChild, CheckedScalarOperandError,
    CheckedScalarOperandRange,
};
pub use schedulability::{
    CheckedSchedulabilityClaimRef, CheckedSchedulabilityClaimRow, CheckedSchedulabilityKind,
    CheckedSchedulabilityModeSwitchBinding, CheckedSchedulabilityModeSwitchBindingRef,
    CheckedSchedulabilityReleaseBinding, CheckedSchedulabilityReleaseBindingRef,
    CheckedSchedulabilityTaskRef, CheckedSchedulingPolicy, CheckedTaskArrival,
    CheckedTaskCriticality,
};
pub use source_clock_join::SelectedSourceClockRows;
pub use source_object::{
    SelectedClockCollectionLayer, SelectedSourceObjectError, SelectedSourceObjectErrorCode,
    SelectedSourceObjectMember, SelectedSourceObjectOperation, SelectedSourceObjectRow,
    SelectedSourceObjects, SelectedSourcePopulation,
};
pub use source_operation::{
    CheckedSourceOperation, CheckedSourceOperationReadError, CheckedSourceOperationReadErrorCode,
    CheckedSourceOperations, SelectedSourceOperationRow, SelectedSourceOperations,
};
pub use step_read::StepReadSet;
pub use step_relation::{
    CheckedStepExecution, CheckedStepRelationBody, CheckedStepRelationCapability,
    CheckedStepRelationObligationIdentity,
};
pub use temporal::is_slot_parameter_name;
pub use temporal_binding::{ClockConfiguration, ClockExactNumber, TemporalBinding};
pub use temporal_clause_names::TemporalClauseName;
pub use typed_terms::*;
pub use vocabulary::*;

use crate::identity::ExecutionPoint;
use closure_index::ClosureIndex;
use dependency_references::{SuppliedDependencies, admit_dependencies, check_derived_closure};
use graph_storage::GraphIndex;
use ix_trace_rs::implements;
use ix_trace_rs::string_edge;
use operations::{OperationNodeOrder, validate_operations};
use owner::{validate_owner_joins, validate_owner_schema};
pub use retained_index::NodeHandle;
pub use retained_index::NodeIdMap;
pub(in crate::checked_package) use retained_index::{
    PositionIndex, source_index as retained_source_positions,
    source_index_bounded as retained_source_positions_bounded,
};
use source_map::validate_source_map_entries;
use stage_storage::ScratchVec;
use structural::{validate_derived_type_shapes, validate_selected_type_bounds};
use temporal::{
    TemporalContext, validate_hyperproperties, validate_temporal, validate_timed_bounds_reduced,
};

use super::common::{
    Ids, ReferenceMember, ReferenceSite, ReferenceVisitor, Step, TermGrammar, Trail,
    ValidationFailure, count, exceeds, is_nonempty, node_pointer, validate_definition_ref,
    validate_locked_source, validate_term,
};
use super::evidence::CheckedPackageEvidence;
use super::shared::{
    CheckedArtifactRef, CheckedCapability, CheckedNodeId, CheckedNodePathSegment,
    CheckedNodeTableDebug, CheckedOccurrence, CheckedOccurrenceRole, CheckedOperandEntry,
    CheckedPackageIncomplete, CheckedPackageLimit, CheckedPackageReadLimits, CheckedPackageRefusal,
    CheckedPackageRefusalCause, CheckedPackageRefusalCode, CheckedSelection, CheckedSourceMapEntry,
    CheckedSourceRef, CheckedSourceRegion, ForeignNodeKey, JsonPointer,
};
use super::terms::TermSource;
use filament_canonical::FixedShape;
use lock_tables::{
    checked_unit_refs, no_unit_refs, resolve_model_durations, selected_model_roots,
    validate_dependency_clock_selections, validate_dependency_selections,
    validate_refinement_internals, validate_required_features,
};
use model_fields::{DeclarationIndex, RetainedModels, build_field_tables};
use model_members::{
    Budget, DomainModel, ModelOwners, SelectionFailure, UnitRefs, admit_selection,
};
use serde::{Deserialize, Deserializer, Serialize};
#[cfg(test)]
use serde_json::Value;
use std::borrow::Cow;
use std::sync::Arc;

// Explicit null is a value; an absent member must remain a schema refusal.
fn required_nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

/// The I04 transport version admitted by the V2 reader.
pub const CHECKED_PACKAGE_V2: &str = "filament.checked-package/v2";
const GRAPH_V2: &str = "filament.checked-semantic-graph/v2";

#[derive(Clone, Copy, Eq, PartialEq)]
enum PackageWireTag {
    ContractVersion,
    GraphVersion,
}

impl PackageWireTag {
    #[ix_trace_rs::string_edge]
    fn from_wire(text: &str) -> Option<Self> {
        match text {
            CHECKED_PACKAGE_V2 => Some(Self::ContractVersion),
            GRAPH_V2 => Some(Self::GraphVersion),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KnownOperation {
    StateClause,
    StateTransition,
    ProtocolControl,
    NumericNarrow,
    ModelNavigate,
    ModelReaches,
    FunctionCall,
}

impl KnownOperation {
    #[ix_trace_rs::string_edge]
    fn from_wire(text: &str) -> Option<Self> {
        match text {
            "filament.op.state.clause" => Some(Self::StateClause),
            "filament.op.state.transition" => Some(Self::StateTransition),
            "filament.op.protocol.control" => Some(Self::ProtocolControl),
            "filament.op.numeric.narrow" => Some(Self::NumericNarrow),
            "filament.op.model.navigate" => Some(Self::ModelNavigate),
            "filament.op.model.reaches" => Some(Self::ModelReaches),
            "filament.op.function.call" => Some(Self::FunctionCall),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TermBindingName {
    Parameters,
    Body,
    Optional,
    Clause,
    Name,
    Level,
    PointAnchor,
    Other,
}

impl TermBindingName {
    #[ix_trace_rs::string_edge]
    pub(super) fn from_wire(text: &str) -> Self {
        match text {
            "parameters" => Self::Parameters,
            "body" => Self::Body,
            "optional" => Self::Optional,
            "clause" => Self::Clause,
            "name" => Self::Name,
            "level" => Self::Level,
            "point_anchor" => Self::PointAnchor,
            _ => Self::Other,
        }
    }
}
/// A node's declared qualified name (FR-208). Present exactly where the
/// schema's `DeclarationOccurrenceRule` requires it and forbidden where
/// `DeclarationTagRules` forbids it; see `validate_declaration`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct CheckedDeclaration {
    /// ASCII identifier segments.
    #[serde(deserialize_with = "document_de::exact_vec")]
    pub qualified_name: Vec<Box<str>>,
}

/// The closed owner of a structural checked node.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, FixedShape)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CheckedNodeOwner {
    /// The selected domain package as a whole, named by its identity.
    ModelRoot {
        /// Selected domain package identity.
        identity: Box<str>,
    },
    /// A declared node owned by one selected raw source unit.
    Source {
        /// Source authority.
        authority: Box<str>,
        /// Source identity.
        identity: Box<str>,
    },
    /// An undeclared node owned by one selected domain model declaration.
    Model {
        /// Selected domain package identity.
        identity: Box<str>,
        /// Declaring model node identity.
        node: Box<str>,
    },
}

/// How a function body's definedness obligations were treated at check.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckMode {
    /// Every definedness obligation was proved at check.
    Linked,
    /// The obligations were left to evaluation.
    Kernel,
}

impl CheckMode {
    /// The wire spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Linked => "linked",
            Self::Kernel => "kernel",
        }
    }
}

/// A checked V2 semantic graph node.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedSemanticNodeV2<Body = CheckedTerm> {
    /// Stable checked node identity.
    pub node_id: CheckedNodeId,
    /// Must be `filament.checked-semantic-graph/v2`.
    pub schema_version: Arc<str>,
    /// Closed semantic family (see [`CheckedNodeTag`]).
    pub node_tag: Arc<str>,
    /// Closed semantic form for the family.
    pub semantic_form: Arc<str>,
    /// Checked semantic type identity.
    pub semantic_type: CheckedNodeId,
    /// Identity-based dependencies.
    #[serde(deserialize_with = "document_de::exact_vec")]
    pub dependencies: Vec<CheckedNodeId>,
    /// Exact source occurrence keys.
    #[serde(deserialize_with = "document_de::exact_vec")]
    pub occurrences: Vec<CheckedOccurrence>,
    /// Explicit recursion group when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recursion_group: Option<Arc<str>>,
    /// Declared qualified name; present exactly per `DeclarationOccurrenceRule`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declaration: Option<CheckedDeclaration>,
    /// Structural owner, present exactly for declared or model-owned nodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<CheckedNodeOwner>,
    /// Exact local model declaration owning a protocol clause.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_model: Option<CheckedNodeId>,
    /// How the producer's checker treated a function body's definedness
    /// obligations; present exactly on `function` nodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_mode: Option<CheckMode>,
    /// Typed public semantic term.
    pub body: Body,
}

type RawSemanticNodeV2 = CheckedSemanticNodeV2<CheckedJson>;

impl RawSemanticNodeV2 {
    fn into_typed(self, body: CheckedTerm) -> CheckedSemanticNodeV2 {
        CheckedSemanticNodeV2 {
            node_id: self.node_id,
            schema_version: self.schema_version,
            node_tag: self.node_tag,
            semantic_form: self.semantic_form,
            semantic_type: self.semantic_type,
            dependencies: self.dependencies,
            occurrences: self.occurrences,
            recursion_group: self.recursion_group,
            declaration: self.declaration,
            owner: self.owner,
            owner_model: self.owner_model,
            check_mode: self.check_mode,
            body,
        }
    }
}

impl CheckedSemanticNodeV2 {
    /// Rewrite each typed node identity slot once in deterministic node order.
    ///
    /// `None` keeps the original identity. A replacement is not visited again;
    /// the package reader remains responsible for validating a rewritten graph.
    pub fn map_node_ids(&mut self, mut map: impl FnMut(&CheckedNodeId) -> Option<CheckedNodeId>) {
        fn visit(
            id: &mut CheckedNodeId,
            map: &mut impl FnMut(&CheckedNodeId) -> Option<CheckedNodeId>,
        ) {
            if let Some(replacement) = map(id) {
                *id = replacement;
            }
        }

        visit(&mut self.node_id, &mut map);
        visit(&mut self.semantic_type, &mut map);
        for dependency in &mut self.dependencies {
            visit(dependency, &mut map);
        }
        if let Some(owner_model) = &mut self.owner_model {
            visit(owner_model, &mut map);
        }
        self.body.map_node_ids(map);
    }

    /// Replace an exact node identity throughout this admitted, cloned node.
    /// This does not derive a replacement key or validate the resulting graph.
    pub fn replace_node_id(&mut self, old: &CheckedNodeId, new: &CheckedNodeId) {
        fn replace(id: &mut CheckedNodeId, old: &CheckedNodeId, new: &CheckedNodeId) {
            if id == old {
                *id = new.clone();
            }
        }
        replace(&mut self.node_id, old, new);
        replace(&mut self.semantic_type, old, new);
        for id in &mut self.dependencies {
            replace(id, old, new);
        }
        if let Some(owner_model) = &mut self.owner_model {
            replace(owner_model, old, new);
        }
        self.body.replace_node_id(old, new);
    }

    fn to_raw(&self) -> RawSemanticNodeV2 {
        self.try_to_raw().expect("typed term serializes to JSON")
    }
}

impl<Body: Serialize> CheckedSemanticNodeV2<Body> {
    fn try_to_raw(&self) -> Result<RawSemanticNodeV2, serde_json::Error> {
        Ok(RawSemanticNodeV2 {
            node_id: self.node_id.clone(),
            schema_version: self.schema_version.clone(),
            node_tag: self.node_tag.clone(),
            semantic_form: self.semantic_form.clone(),
            semantic_type: self.semantic_type.clone(),
            dependencies: self.dependencies.clone(),
            occurrences: self.occurrences.clone(),
            recursion_group: self.recursion_group.clone(),
            declaration: self.declaration.clone(),
            owner: self.owner.clone(),
            owner_model: self.owner_model.clone(),
            check_mode: self.check_mode,
            body: CheckedJson::from_serializable(&self.body)
                .map_err(|error| serde::ser::Error::custom(error.to_string()))?,
        })
    }
}

/// Identity projection of a V2 node, excluding source occurrences.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedNodeProjectionV2<Body = CheckedTerm> {
    /// Stable node identity.
    pub node_id: CheckedNodeId,
    /// Graph schema version.
    pub schema_version: Arc<str>,
    /// Closed node family tag.
    pub node_tag: Arc<str>,
    /// Closed form within its node family.
    pub semantic_form: Arc<str>,
    /// Checked semantic type identity.
    pub semantic_type: CheckedNodeId,
    /// Identity-based dependencies.
    #[serde(deserialize_with = "document_de::exact_vec")]
    pub dependencies: Vec<CheckedNodeId>,
    /// Explicit recursion group when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recursion_group: Option<Arc<str>>,
    /// Declared qualified name when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declaration: Option<CheckedDeclaration>,
    /// The corresponding node's structural owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<CheckedNodeOwner>,
    /// Exact local model declaration owning a protocol clause.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_model: Option<CheckedNodeId>,
    /// How the producer's checker treated a function body's definedness
    /// obligations; present exactly on `function` nodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_mode: Option<CheckMode>,
    /// Typed semantic term.
    pub body: Body,
}

impl<Body: Clone> From<&CheckedSemanticNodeV2<Body>> for CheckedNodeProjectionV2<Body> {
    fn from(node: &CheckedSemanticNodeV2<Body>) -> Self {
        Self {
            node_id: node.node_id.clone(),
            schema_version: node.schema_version.clone(),
            node_tag: node.node_tag.clone(),
            semantic_form: node.semantic_form.clone(),
            semantic_type: node.semantic_type.clone(),
            dependencies: node.dependencies.clone(),
            recursion_group: node.recursion_group.clone(),
            declaration: node.declaration.clone(),
            owner: node.owner.clone(),
            owner_model: node.owner_model.clone(),
            check_mode: node.check_mode,
            body: node.body.clone(),
        }
    }
}

/// One selected library dependency, identified by the imported library name.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct CheckedDependencySelection {
    /// Library identity; the sort and uniqueness key of the array.
    pub identity: Box<str>,
}

/// One caller-selected clock configuration used by a dependency closure.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct CheckedDependencyClockSelection {
    /// Clock name supplied by the caller.
    pub clock_name: Box<str>,
    /// Closed clock configuration selected for that name.
    pub clock: ClockConfiguration,
}

/// One refinement and its nonempty canonical list of internal step classes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct CheckedRefinementInternal {
    /// Qualified refinement declaration name.
    pub refinement: Box<str>,
    /// Step class spellings excluded from external obligations.
    #[serde(deserialize_with = "document_de::exact_vec")]
    pub internal: Vec<Box<str>>,
}

/// The exact immutable V2 package lock.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(deny_unknown_fields)]
pub struct CheckedPackageLockV2 {
    /// Locked raw source documents.
    #[serde(deserialize_with = "document_de::exact_vec")]
    pub sources: Vec<CheckedSourceRef>,
    /// Selected edition.
    pub edition: CheckedSelection,
    /// Selected profiles.
    #[serde(deserialize_with = "document_de::exact_vec")]
    pub profile_selections: Vec<CheckedSelection>,
    /// Selected definitions.
    #[serde(deserialize_with = "document_de::exact_vec")]
    pub definition_selections: Vec<CheckedArtifactRef>,
    /// Required features.
    #[serde(deserialize_with = "document_de::exact_vec")]
    pub required_features: Vec<Box<str>>,
    /// Dependency selections: one per library identity, ascending.
    #[serde(deserialize_with = "document_de::exact_vec")]
    pub dependency_selections: Vec<CheckedDependencySelection>,
    /// Nonempty refinement internal lists, omitted when no list is present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "document_de::exact_optional_vec")]
    pub refinement_internals: Option<Vec<CheckedRefinementInternal>>,
    /// Nonempty dependency clock selections, omitted when none are required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "document_de::exact_nonnull_optional_vec")]
    pub dependency_clock_selections: Option<Vec<CheckedDependencyClockSelection>>,
}

/// A checked V2 graph.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "Body: Deserialize<'de>"))]
pub struct CheckedSemanticGraphV2<Body = CheckedTerm> {
    /// Must be `filament.checked-semantic-graph/v2`.
    pub graph_version: Box<str>,
    /// Complete closed graph.
    #[serde(deserialize_with = "document_de::exact_vec")]
    pub nodes: Vec<CheckedSemanticNodeV2<Body>>,
    /// One operand row per node, in graph order: slot `k` of node `i` names
    /// A local graph index or a position in a directly supplied dependency. Required on read.
    #[serde(deserialize_with = "document_de::exact_rows")]
    pub operand_rows: Vec<Vec<CheckedOperandEntry>>,
}

/// A borrowed view of the package graph in its operand-slot wire form.
///
/// It does not retain a second graph. Identities are projected on demand,
/// and serialization projects one node at a time.
pub struct CheckedSemanticGraphView<'a> {
    graph: &'a CheckedSemanticGraphV2,
}

/// A borrowed dependency list projected through one node's operand row.
#[derive(Clone, Copy)]
pub struct CheckedNodeDependenciesView<'a> {
    identities: &'a [CheckedNodeId],
    row: &'a [CheckedOperandEntry],
}

impl<'a> CheckedNodeDependenciesView<'a> {
    /// The number of dependencies.
    pub fn len(&self) -> usize {
        self.identities.len()
    }

    /// Whether the node has no dependencies.
    pub fn is_empty(&self) -> bool {
        self.identities.is_empty()
    }

    /// Iterate over dependencies in operand-slot wire form.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = Cow<'_, CheckedNodeId>> + '_ {
        self.identities
            .iter()
            .map(|identity| wire_identity(identity, self.row))
    }

    /// The first dependency in operand-slot wire form, if present.
    pub fn first(&self) -> Option<Cow<'_, CheckedNodeId>> {
        self.identities
            .first()
            .map(|identity| wire_identity(identity, self.row))
    }

    /// Whether the wire-form dependency list contains `identity`.
    pub fn contains(&self, identity: &CheckedNodeId) -> bool {
        self.iter()
            .any(|dependency| dependency.as_ref() == identity)
    }

    /// Materialize this dependency list in operand-slot wire form.
    pub fn to_owned_wire(&self) -> Vec<CheckedNodeId> {
        self.iter().map(Cow::into_owned).collect()
    }
}

impl std::fmt::Debug for CheckedNodeDependenciesView<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_list().entries(self.iter()).finish()
    }
}

impl PartialEq<Vec<CheckedNodeId>> for CheckedNodeDependenciesView<'_> {
    fn eq(&self, other: &Vec<CheckedNodeId>) -> bool {
        self.iter().eq(other.iter().map(Cow::Borrowed))
    }
}

impl Serialize for CheckedNodeDependenciesView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}

/// One borrowed graph node paired with its operand row.
#[derive(Clone)]
pub struct CheckedSemanticNodeView<'a> {
    /// The node identity in operand-slot wire form.
    pub node_id: Cow<'a, CheckedNodeId>,
    /// The semantic type identity in operand-slot wire form.
    pub semantic_type: Cow<'a, CheckedNodeId>,
    /// The dependencies in operand-slot wire form.
    pub dependencies: CheckedNodeDependenciesView<'a>,
    node: &'a CheckedSemanticNodeV2,
    row: &'a [CheckedOperandEntry],
}

impl<'a> CheckedSemanticNodeView<'a> {
    fn new(node: &'a CheckedSemanticNodeV2, row: &'a [CheckedOperandEntry]) -> Self {
        Self {
            node_id: wire_identity(&node.node_id, row),
            semantic_type: wire_identity(&node.semantic_type, row),
            dependencies: CheckedNodeDependenciesView {
                identities: &node.dependencies,
                row,
            },
            node,
            row,
        }
    }

    /// The node identity in operand-slot wire form.
    pub fn node_id(&self) -> Cow<'_, CheckedNodeId> {
        Cow::Borrowed(self.node_id.as_ref())
    }

    /// The semantic type identity in operand-slot wire form.
    pub fn semantic_type(&self) -> Cow<'_, CheckedNodeId> {
        Cow::Borrowed(self.semantic_type.as_ref())
    }

    /// The dependencies in operand-slot wire form.
    pub fn dependencies(&self) -> impl ExactSizeIterator<Item = Cow<'_, CheckedNodeId>> + '_ {
        self.dependencies.iter()
    }

    /// The graph schema version.
    pub fn schema_version(&self) -> &'a Arc<str> {
        &self.node.schema_version
    }

    /// The node tag.
    pub fn node_tag(&self) -> &'a Arc<str> {
        &self.node.node_tag
    }

    /// The semantic form.
    pub fn semantic_form(&self) -> &'a Arc<str> {
        &self.node.semantic_form
    }

    /// The source occurrences. They hold no node IDs, so wire and resolved
    /// form agree.
    pub fn occurrences(&self) -> &'a [CheckedOccurrence] {
        &self.node.occurrences
    }

    /// The recursion group, if any.
    pub fn recursion_group(&self) -> Option<&'a Arc<str>> {
        self.node.recursion_group.as_ref()
    }

    /// The declaration, if any. It holds names only.
    pub fn declaration(&self) -> Option<&'a CheckedDeclaration> {
        self.node.declaration.as_ref()
    }

    /// The owner, if any. It holds package identities only.
    pub fn owner(&self) -> Option<&'a CheckedNodeOwner> {
        self.node.owner.as_ref()
    }

    /// The check mode of a function node.
    pub fn check_mode(&self) -> Option<CheckMode> {
        self.node.check_mode
    }

    /// The body with each node-held ID resolved to the index segment of the
    /// node it names: the form the reader checks. Borrowed, no copy.
    pub fn resolved_body(&self) -> &'a CheckedTerm {
        &self.node.body
    }

    /// The body with each node-held ID written with the operand slot this
    /// node's row names it by: the form on the wire. Built for the call.
    pub fn wire_body(&self) -> CheckedTerm {
        node_index::slot_node(self.node, self.row).body
    }

    /// The owner model in resolved form, if any.
    pub fn resolved_owner_model(&self) -> Option<&'a CheckedNodeId> {
        self.node.owner_model.as_ref()
    }

    /// The owner model in operand-slot wire form, if any.
    pub fn wire_owner_model(&self) -> Option<CheckedNodeId> {
        node_index::slot_node(self.node, self.row).owner_model
    }

    /// The resolved typed node, for semantic inspection without a wire copy.
    pub fn resolved_node(&self) -> &'a CheckedSemanticNodeV2 {
        self.node
    }

    /// Materialize only this node in operand-slot wire form.
    pub fn to_owned_wire(&self) -> CheckedSemanticNodeV2 {
        node_index::slot_node(self.node, self.row)
    }
}

impl std::fmt::Debug for CheckedSemanticNodeView<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.to_owned_wire(), formatter)
    }
}

impl PartialEq for CheckedSemanticNodeView<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.to_owned_wire() == other.to_owned_wire()
    }
}

impl Eq for CheckedSemanticNodeView<'_> {}

impl<'a> CheckedSemanticGraphView<'a> {
    /// The graph schema version.
    pub fn graph_version(&self) -> &str {
        &self.graph.graph_version
    }

    /// The graph nodes in graph order.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = CheckedSemanticNodeView<'a>> + '_ {
        self.graph
            .nodes
            .iter()
            .zip(&self.graph.operand_rows)
            .map(|(node, row)| CheckedSemanticNodeView::new(node, row))
    }

    /// A graph node by its graph position.
    pub fn node(&self, position: usize) -> Option<CheckedSemanticNodeView<'a>> {
        self.graph
            .nodes
            .get(position)
            .zip(self.graph.operand_rows.get(position))
            .map(|(node, row)| CheckedSemanticNodeView::new(node, row))
    }

    /// The number of graph nodes.
    pub fn node_count(&self) -> usize {
        self.graph.nodes.len()
    }

    /// The operand rows in graph order.
    pub fn operand_rows(&self) -> &[Vec<CheckedOperandEntry>] {
        &self.graph.operand_rows
    }

    /// Materialize the full operand-slot graph for a caller that requires an
    /// owned `CheckedSemanticGraphV2`.
    pub fn to_owned_wire(&self) -> CheckedSemanticGraphV2 {
        CheckedSemanticGraphV2 {
            graph_version: self.graph.graph_version.clone(),
            nodes: self.nodes().map(|node| node.to_owned_wire()).collect(),
            operand_rows: self.graph.operand_rows.clone(),
        }
    }
}

fn wire_identity<'a>(
    identity: &'a CheckedNodeId,
    row: &[CheckedOperandEntry],
) -> Cow<'a, CheckedNodeId> {
    if identity.path.iter().any(|segment| {
        matches!(
            segment,
            CheckedNodePathSegment::Index(_) | CheckedNodePathSegment::Dependency { .. }
        )
    }) {
        let mut wire = identity.clone();
        node_index::restore_slots(&mut wire, row);
        Cow::Owned(wire)
    } else {
        Cow::Borrowed(identity)
    }
}

impl Serialize for CheckedSemanticNodeView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_owned_wire().serialize(serializer)
    }
}

impl Serialize for CheckedSemanticGraphView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut graph = serializer.serialize_struct("CheckedSemanticGraphV2", 3)?;
        graph.serialize_field("graph_version", &self.graph.graph_version)?;
        graph.serialize_field("nodes", &GraphNodesSerialize(self))?;
        graph.serialize_field("operand_rows", &self.graph.operand_rows)?;
        graph.end()
    }
}

struct GraphNodesSerialize<'a, 'g>(&'a CheckedSemanticGraphView<'g>);

impl Serialize for GraphNodesSerialize<'_, '_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut nodes = serializer.serialize_seq(Some(self.0.node_count()))?;
        for node in self.0.nodes() {
            nodes.serialize_element(&node)?;
        }
        nodes.end()
    }
}

impl std::fmt::Debug for CheckedSemanticGraphView<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CheckedSemanticGraphView")
            .field("graph_version", &self.graph.graph_version)
            .field("node_count", &self.graph.nodes.len())
            .field("operand_rows", &self.graph.operand_rows)
            .finish()
    }
}

impl PartialEq for CheckedSemanticGraphView<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.graph.graph_version == other.graph.graph_version
            && self.graph.operand_rows == other.graph.operand_rows
            && self.node_count() == other.node_count()
            && self
                .nodes()
                .zip(other.nodes())
                .all(|(left, right)| left.to_owned_wire() == right.to_owned_wire())
    }
}

impl Eq for CheckedSemanticGraphView<'_> {}

type RawSemanticGraphV2 = CheckedSemanticGraphV2<CheckedJson>;

/// Pipeline stage of a typed V2 diagnostic.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(rename_all = "snake_case")]
pub enum CheckedDiagnosticStage {
    /// `source_recognition`.
    SourceRecognition,
    /// `resolution`.
    Resolution,
    /// `type_checking`.
    TypeChecking,
    /// `package_read`.
    PackageRead,
    /// `lowering`.
    Lowering,
}

/// Closed V2 diagnostic code.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(rename_all = "snake_case")]
pub enum CheckedDiagnosticCode {
    /// `invalid_syntax`.
    InvalidSyntax,
    /// `unsupported_construct`.
    UnsupportedConstruct,
    /// `unknown_language`.
    UnknownLanguage,
    /// `unknown_edition`.
    UnknownEdition,
    /// `unknown_profile`.
    UnknownProfile,
    /// `unknown_wire`.
    UnknownWire,
    /// `unknown_required_feature`.
    UnknownRequiredFeature,
    /// `missing_import`.
    MissingImport,
    /// `missing_declaration`.
    MissingDeclaration,
    /// `ambiguous_declaration`.
    AmbiguousDeclaration,
    /// `invalid_package`.
    InvalidPackage,
    /// `invalid_model_binding`.
    InvalidModelBinding,
    /// `ill_typed`.
    IllTyped,
    /// `undefined_expression`.
    UndefinedExpression,
    /// `wrong_snapshot`.
    WrongSnapshot,
    /// `resource_exhausted`.
    ResourceExhausted,
    /// `unimplemented_capability`.
    UnimplementedCapability,
}

/// Closed V2 diagnostic cause tag.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, FixedShape)]
#[serde(rename_all = "kebab-case")]
pub enum CheckedDiagnosticCause {
    /// `malformed-json`.
    MalformedJson,
    /// `missing-member`.
    MissingMember,
    /// `duplicate-member`.
    DuplicateMember,
    /// `unknown-member`.
    UnknownMember,
    /// `wrong-value-kind`.
    WrongValueKind,
    /// `invalid-value`.
    InvalidValue,
    /// `unsupported-wire`.
    UnsupportedWire,
    /// `unsupported-feature`.
    UnsupportedFeature,
    /// `revision-mismatch`.
    RevisionMismatch,
    /// `definition-cycle`.
    DefinitionCycle,
    /// `conflicting-definition`.
    ConflictingDefinition,
    /// `incompatible-definition`.
    IncompatibleDefinition,
    /// `feature-set-mismatch`.
    FeatureSetMismatch,
    /// `insufficient-next-charge`.
    InsufficientNextCharge,
}

/// One typed V2 diagnostic; never classified from message text.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedDiagnosticV2 {
    /// Pipeline stage.
    pub stage: CheckedDiagnosticStage,
    /// Closed diagnostic code.
    pub code: CheckedDiagnosticCode,
    /// Closed cause tag.
    pub cause_tag: CheckedDiagnosticCause,
    /// Typed semantic-term details.
    #[serde(deserialize_with = "document_de::exact_vec")]
    pub details: Vec<CheckedJson>,
    /// Source loci under locked sources.
    #[serde(deserialize_with = "document_de::exact_vec")]
    pub loci: Vec<CheckedSourceRegion>,
}

/// Typed V2 package diagnostics.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckedDiagnosticsV2 {
    /// Diagnostic catalog definition.
    pub catalog: CheckedArtifactRef,
    /// Typed diagnostic records.
    #[serde(deserialize_with = "document_de::exact_vec")]
    pub entries: Vec<CheckedDiagnosticV2>,
}

macro_rules! encode_envelope_field {
    ($writer:expr, $name:expr, $value:expr, fixed) => {
        encode::member($writer, $name, $value)?
    };
    ($writer:expr, $name:expr, $value:expr, nested) => {
        encode::encoded($writer, $name, $value)?
    };
    ($writer:expr, $name:expr, $value:expr, elements) => {
        encode::elements($writer, $name, $value)?
    };
    ($writer:expr, $name:expr, $value:expr, optional) => {
        if let Some(value) = $value {
            encode::member($writer, $name, value)?;
        }
    };
    ($writer:expr, $name:expr, $value:expr, optional_elements) => {
        if let Some(value) = $value {
            encode::elements($writer, $name, value)?;
        }
    };
}

// One field list generates the top-level shape and its borrowed canonical
// event stream. The nested Value-bearing members use their iterative encoders.
macro_rules! checked_package_envelope {
    ($($name:ident: $parameter:ident => $encoding:ident),+ $(,)?) => {
        #[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        struct CheckedPackageEnvelope<C, N, L, G, S, R, T, B, M, K, H, Q, F, E, O, I, A, D, P, U> {
            $($name: $parameter,)+
            #[serde(default, skip_serializing_if = "Option::is_none")]
            refinement_step_rows: Option<R>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            checked_term_data: Option<T>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            temporal_bindings: Option<B>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            temporal_clause_names: Option<M>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            claim_names: Option<K>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            protocol_correlation_occurrences: Option<P>,
            #[serde(default, deserialize_with = "operation_effects::present_rows", bound(deserialize = "U: Deserialize<'de>"), skip_serializing_if = "Option::is_none")]
            protocol_requirement_occurrences: Option<U>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            schedulability_claims: Option<H>,
            #[serde(default, deserialize_with = "operation_effects::present_rows", bound(deserialize = "Q: Deserialize<'de>"), skip_serializing_if = "Option::is_none")]
            requirement_items: Option<Q>,
            #[serde(default, deserialize_with = "operation_effects::present_rows", bound(deserialize = "F: Deserialize<'de>"), skip_serializing_if = "Option::is_none")]
            path_condition_frames: Option<F>,
            #[serde(default, deserialize_with = "operation_effects::present_rows", bound(deserialize = "E: Deserialize<'de>"), skip_serializing_if = "Option::is_none")]
            operation_effects: Option<E>,
            #[serde(default, deserialize_with = "operation_effects::present_rows", bound(deserialize = "O: Deserialize<'de>"), skip_serializing_if = "Option::is_none")]
            operation_bodies: Option<O>,
            #[serde(default, deserialize_with = "operation_effects::present_rows", bound(deserialize = "I: Deserialize<'de>"), skip_serializing_if = "Option::is_none")]
            type_invariant_forms: Option<I>,
        }

        impl<Body: filament_canonical::Encode> filament_canonical::Encode for CheckedPackageEnvelope<
            &str,
            &str,
            &CheckedPackageLockV2,
            &CheckedSemanticGraphV2<Body>,
            &[CheckedSourceMapEntry],
            &[refinement::CheckedRefinementStepRowRegion],
            &checked_term_data::CheckedTermDataV2,
            &[temporal_binding::TemporalBinding],
            &[TemporalClauseName],
            &[ClaimNameRow],
            &[CheckedSchedulabilityClaimRow],
            &[RequirementItemRow],
            &[PathConditionFrame],
            &[CheckedOperationEffectRow],
            &[OperationBodyRow],
            &[TypeInvariantFormRow],
            &[CheckedCapability],
            &CheckedDiagnosticsV2,
            &[ProtocolCorrelationRow],
            &[ProtocolRequirementOccurrenceRow],
        > {
            fn encode_into<T: filament_canonical::Sink + ?Sized>(
                &self,
                writer: &mut filament_canonical::Writer<'_, T>,
            ) -> Result<(), filament_canonical::Error> {
                writer.begin_object()?;
                $(encode_envelope_field!(writer, stringify!($name), self.$name, $encoding);)+
                encode_envelope_field!(writer, "refinement_step_rows", self.refinement_step_rows, optional_elements);
                if let Some(data) = self.checked_term_data {
                    encode::encoded(writer, "checked_term_data", data)?;
                }
                if let Some(rows) = &self.temporal_bindings {
                    encode::elements(writer, "temporal_bindings", rows)?;
                }
                if let Some(rows) = &self.temporal_clause_names {
                    encode::elements(writer, "temporal_clause_names", rows)?;
                }
                if let Some(rows) = self.claim_names {
                    encode::elements(writer, "claim_names", rows)?;
                }
                if let Some(rows) = self.protocol_correlation_occurrences {
                    encode::elements(writer, "protocol_correlation_occurrences", rows)?;
                }
                if let Some(rows) = self.protocol_requirement_occurrences {
                    encode::elements(writer, protocol_requirement_occurrences::MEMBER, rows)?;
                }
                if let Some(rows) = self.schedulability_claims {
                    encode::elements(writer, "schedulability_claims", rows)?;
                }
                if let Some(rows) = self.requirement_items {
                    encode::elements(writer, "requirement_items", rows)?;
                }
                if let Some(rows) = self.path_condition_frames {
                    encode::elements(writer, "path_condition_frames", rows)?;
                }
                if let Some(rows) = &self.operation_effects {
                    encode::elements(writer, "operation_effects", rows)?;
                }
                if let Some(rows) = &self.operation_bodies {
                    encode::elements(writer, "operation_bodies", rows)?;
                }
                if let Some(rows) = &self.type_invariant_forms {
                    encode::elements(writer, "type_invariant_forms", rows)?;
                }
                writer.end_object()
            }
        }
    };
}

checked_package_envelope! {
    contract_version: C => fixed,
    name: N => fixed,
    lock: L => fixed,
    semantic_graph: G => nested,
    source_map: S => elements,
    capability_report: A => fixed,
    diagnostics: D => nested,
}

type CheckedPackageWireV2<Body = CheckedTerm> = CheckedPackageEnvelope<
    Box<str>,
    Box<str>,
    CheckedPackageLockV2,
    CheckedSemanticGraphV2<Body>,
    Vec<CheckedSourceMapEntry>,
    Vec<refinement::CheckedRefinementStepRowRegion>,
    checked_term_data::CheckedTermDataV2,
    Vec<temporal_binding::TemporalBinding>,
    Vec<TemporalClauseName>,
    Vec<ClaimNameRow>,
    Vec<CheckedSchedulabilityClaimRow>,
    Vec<requirement_records::RequirementItemWireRow>,
    Vec<requirement_records::PathConditionFrameWire>,
    Vec<CheckedOperationEffectRow>,
    Vec<OperationBodyRow>,
    Vec<TypeInvariantFormRow>,
    Vec<CheckedCapability>,
    CheckedDiagnosticsV2,
    Vec<ProtocolCorrelationRow>,
    Vec<ProtocolRequirementOccurrenceRow>,
>;

type RawCheckedPackageWireV2 = CheckedPackageWireV2<CheckedJson>;

/// The wire as the charged Document-based decode produces it: node bodies and
/// diagnostic details are handles into the one retained package document, and
/// every container holds exactly its final length. The validators still read
/// [`RawCheckedPackageWireV2`] until each moves to the node API.
#[allow(dead_code)]
type DecodedWireV2 = CheckedPackageWireV2<CheckedJson>;

/// Source correspondence supplied to the canonical V2 writer.
#[derive(Clone, Copy, Debug)]
pub struct CheckedPackageSourceCorrespondenceRef<'a> {
    /// Node occurrence regions.
    pub source_map: &'a [CheckedSourceMapEntry],
    /// Canonical refinement step row regions, absent when no steps exist.
    pub refinement_step_rows: Option<&'a [CheckedRefinementStepRowRegion]>,
}

/// Optional typed sidecars supplied to the complete V2 writer.
#[derive(Clone, Copy, Debug)]
pub struct CheckedPackageSidecarsRef<'a> {
    /// Admitted application and dispatch decision rows, when present.
    pub checked_term_data: Option<&'a CheckedTermDataV2>,
    /// Exact temporal declaration clock rows, when present.
    pub temporal_bindings: Option<&'a [TemporalBinding]>,
    /// Exact temporal-clause occurrence names, when present.
    pub temporal_clause_names: Option<&'a [TemporalClauseName]>,
    /// Exact claim-bearing declaration names, when present.
    pub claim_names: Option<&'a [ClaimNameRow]>,
    /// Untrusted identity rows, preserved exactly as supplied.
    pub schedulability_claims: Option<&'a [CheckedSchedulabilityClaimRow]>,
    /// Selected model operation effect rows, absent when unavailable.
    pub operation_effects: Option<&'a [CheckedOperationEffectRow]>,
    /// Selected model operation body rows, absent when bodies are unavailable.
    pub operation_bodies: Option<&'a [OperationBodyRow]>,
}

/// Canonically encodes a complete checked-package V2 envelope under the
/// caller's byte limits. The supplied name is the package's identity. An
/// absent checked-term, temporal, schedulability, operation-effect or
/// operation-body sidecar is omitted.
pub fn encode_checked_package_v2<Body: filament_canonical::Encode>(
    name: &str,
    lock: &CheckedPackageLockV2,
    semantic_graph: &CheckedSemanticGraphV2<Body>,
    sources: CheckedPackageSourceCorrespondenceRef<'_>,
    sidecars: CheckedPackageSidecarsRef<'_>,
    capability_report: &[CheckedCapability],
    diagnostics: &CheckedDiagnosticsV2,
    limits: filament_canonical::Limits,
) -> Result<Vec<u8>, filament_canonical::Error> {
    encode_checked_package_v2_with_requirement_items(
        name,
        lock,
        semantic_graph,
        sources,
        sidecars,
        None,
        capability_report,
        diagnostics,
        limits,
    )
}

/// Canonically encodes a complete V2 envelope with shared value-validity path frames.
#[allow(clippy::too_many_arguments)]
pub fn encode_checked_package_v2_with_path_condition_frames<Body: filament_canonical::Encode>(
    name: &str,
    lock: &CheckedPackageLockV2,
    semantic_graph: &CheckedSemanticGraphV2<Body>,
    sources: CheckedPackageSourceCorrespondenceRef<'_>,
    sidecars: CheckedPackageSidecarsRef<'_>,
    requirement_items: Option<&[RequirementItemRow]>,
    protocol_correlation_occurrences: Option<&[ProtocolCorrelationRow]>,
    path_condition_frames: Option<&[PathConditionFrame]>,
    capability_report: &[CheckedCapability],
    diagnostics: &CheckedDiagnosticsV2,
    limits: filament_canonical::Limits,
) -> Result<Vec<u8>, filament_canonical::Error> {
    encode_checked_package_v2_with_type_invariant_forms(
        name,
        lock,
        semantic_graph,
        sources,
        sidecars,
        requirement_items,
        protocol_correlation_occurrences,
        path_condition_frames,
        None,
        capability_report,
        diagnostics,
        limits,
    )
}

/// Canonically encode the optional checked type-invariant table alongside all
/// existing carriers. Absence and complete emptiness remain distinct.
#[allow(clippy::too_many_arguments)]
#[implements("FR-379-AC-1")]
pub fn encode_checked_package_v2_with_type_invariant_forms<Body: filament_canonical::Encode>(
    name: &str,
    lock: &CheckedPackageLockV2,
    semantic_graph: &CheckedSemanticGraphV2<Body>,
    sources: CheckedPackageSourceCorrespondenceRef<'_>,
    sidecars: CheckedPackageSidecarsRef<'_>,
    requirement_items: Option<&[RequirementItemRow]>,
    protocol_correlation_occurrences: Option<&[ProtocolCorrelationRow]>,
    path_condition_frames: Option<&[PathConditionFrame]>,
    type_invariant_forms: Option<&[TypeInvariantFormRow]>,
    capability_report: &[CheckedCapability],
    diagnostics: &CheckedDiagnosticsV2,
    limits: filament_canonical::Limits,
) -> Result<Vec<u8>, filament_canonical::Error> {
    encode_checked_package_v2_with_protocol_requirement_occurrences(
        name,
        lock,
        semantic_graph,
        sources,
        sidecars,
        requirement_items,
        protocol_correlation_occurrences,
        path_condition_frames,
        type_invariant_forms,
        None,
        capability_report,
        diagnostics,
        limits,
    )
}

/// Encodes the complete checked-package envelope with authored protocol
/// requirement occurrences. An omitted carrier differs from a present empty
/// array. The writer preserves the producer's row order and occurrence keys.
#[allow(clippy::too_many_arguments)] // Optional carriers remain independent.
#[implements("FSpec-FR-464-AC-28")]
pub fn encode_checked_package_v2_with_protocol_requirement_occurrences<
    Body: filament_canonical::Encode,
>(
    name: &str,
    lock: &CheckedPackageLockV2,
    semantic_graph: &CheckedSemanticGraphV2<Body>,
    sources: CheckedPackageSourceCorrespondenceRef<'_>,
    sidecars: CheckedPackageSidecarsRef<'_>,
    requirement_items: Option<&[RequirementItemRow]>,
    protocol_correlation_occurrences: Option<&[ProtocolCorrelationRow]>,
    path_condition_frames: Option<&[PathConditionFrame]>,
    type_invariant_forms: Option<&[TypeInvariantFormRow]>,
    protocol_requirement_occurrences: Option<&[ProtocolRequirementOccurrenceRow]>,
    capability_report: &[CheckedCapability],
    diagnostics: &CheckedDiagnosticsV2,
    limits: filament_canonical::Limits,
) -> Result<Vec<u8>, filament_canonical::Error> {
    if semantic_graph.nodes.iter().any(|node| {
        [&node.node_id, &node.semantic_type]
            .into_iter()
            .chain(node.dependencies.iter())
            .any(|id| {
                id.path
                    .iter()
                    .any(|segment| matches!(segment, CheckedNodePathSegment::Node(_)))
            })
    }) {
        return Err(filament_canonical::Error::Internal {
            invariant: "checked-package V2 paths require graph-local operand indices",
        });
    }
    let envelope = CheckedPackageEnvelope {
        contract_version: CHECKED_PACKAGE_V2,
        name,
        lock,
        semantic_graph,
        source_map: sources.source_map,
        refinement_step_rows: sources.refinement_step_rows,
        checked_term_data: sidecars.checked_term_data,
        temporal_bindings: sidecars.temporal_bindings,
        temporal_clause_names: sidecars.temporal_clause_names,
        claim_names: sidecars.claim_names,
        protocol_correlation_occurrences,
        protocol_requirement_occurrences,
        schedulability_claims: sidecars.schedulability_claims,
        requirement_items,
        path_condition_frames,
        operation_effects: sidecars.operation_effects,
        operation_bodies: sidecars.operation_bodies,
        type_invariant_forms,
        capability_report,
        diagnostics,
    };
    let bytes = filament_canonical::to_vec(&envelope, limits)?;
    if node_index::contains_inline_node_path(&bytes) {
        return Err(filament_canonical::Error::Internal {
            invariant: "checked-package V2 paths cannot embed node IDs",
        });
    }
    Ok(bytes)
}

/// Canonically encodes a complete checked-package V2 envelope with requirement rows.
#[allow(clippy::too_many_arguments)] // Requirement rows are an independent optional envelope sidecar.
pub fn encode_checked_package_v2_with_requirement_items<Body: filament_canonical::Encode>(
    name: &str,
    lock: &CheckedPackageLockV2,
    semantic_graph: &CheckedSemanticGraphV2<Body>,
    sources: CheckedPackageSourceCorrespondenceRef<'_>,
    sidecars: CheckedPackageSidecarsRef<'_>,
    requirement_items: Option<&[RequirementItemRow]>,
    capability_report: &[CheckedCapability],
    diagnostics: &CheckedDiagnosticsV2,
    limits: filament_canonical::Limits,
) -> Result<Vec<u8>, filament_canonical::Error> {
    encode_checked_package_v2_with_protocol_correlation_occurrences(
        name,
        lock,
        semantic_graph,
        sources,
        sidecars,
        requirement_items,
        None,
        capability_report,
        diagnostics,
        limits,
    )
}

/// Canonically encodes a complete checked-package V2 envelope carrying the
/// optional `protocol_correlation_occurrences` member (FSpec FR-831).
///
/// The rows are written exactly as supplied, in the supplied order: the writer
/// neither sorts, deduplicates nor derives them, and `None` omits the member
/// where `Some(&[])` writes an empty one.
#[allow(clippy::too_many_arguments)] // Each sidecar is an independent optional envelope member.
pub fn encode_checked_package_v2_with_protocol_correlation_occurrences<
    Body: filament_canonical::Encode,
>(
    name: &str,
    lock: &CheckedPackageLockV2,
    semantic_graph: &CheckedSemanticGraphV2<Body>,
    sources: CheckedPackageSourceCorrespondenceRef<'_>,
    sidecars: CheckedPackageSidecarsRef<'_>,
    requirement_items: Option<&[RequirementItemRow]>,
    protocol_correlation_occurrences: Option<&[ProtocolCorrelationRow]>,
    capability_report: &[CheckedCapability],
    diagnostics: &CheckedDiagnosticsV2,
    limits: filament_canonical::Limits,
) -> Result<Vec<u8>, filament_canonical::Error> {
    encode_checked_package_v2_with_path_condition_frames(
        name,
        lock,
        semantic_graph,
        sources,
        sidecars,
        requirement_items,
        protocol_correlation_occurrences,
        None,
        capability_report,
        diagnostics,
        limits,
    )
}

/// The closed result of reading untrusted bytes as V2.
// The required inline typed refusal makes this public result larger than its
// incomplete case; changing the variant to a box would change its API.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckedPackageV2ReadResult {
    /// A complete V2 package is safe for lowering.
    Admitted(Box<CheckedPackageV2>),
    /// The input is invalid for V2.
    Refused(CheckedPackageRefusal),
    /// The input exceeded a caller limit.
    Incomplete(CheckedPackageIncomplete),
    /// The reader's operation catalog is unreadable, so no package can be
    /// checked: a skew between the reader and its catalog dependency, not a
    /// verdict on the input.
    CatalogUnavailable(CatalogReadError),
    /// Bounded execution stopped without deciding validity: cancellation, a
    /// value limit, a live storage bound or an allocation failure.
    Stopped(filament_exact::Stop),
}

/// The graph in its wire form and the positions of the nodes whose own ID
/// holds an operand slot, by those bytes.
struct SlotView {
    /// The positions of the slot-holding nodes, sorted by node ID bytes and
    /// then position.
    positions: Vec<usize>,
    requirement_items: Vec<RequirementItemRow>,
    path_condition_frames: Vec<PathConditionFrame>,
    value_validity_record_index: Vec<(CheckedNodeId, Vec<usize>)>,
}

/// Immutable, admitted `filament.checked-package/v2` data.
///
/// The closed body grammar and flat ownership of complete selected documents
/// keep native stack use independent of package size during clone, comparison,
/// `Debug` rendering, lowering and drop.
#[derive(Clone)]
pub struct CheckedPackageV2 {
    /// Private admission capability; clones preserve it, independent reads do not.
    admission_binding: Option<AdmissionBinding>,
    wire: Arc<CheckedPackageWireV2>,
    kinds: Arc<Vec<CheckedNodeKind>>,
    schedulability_claim_index: RetainedVector<(usize, usize, usize)>,
    monitor_plan_index: RetainedVector<monitor_plan::Plan>,
    timed_model_roots: RetainedVector<usize>,
    /// Admission-derived lookup; excluded from content equality.
    node_index: Arc<PositionIndex>,
    /// Graph-local wire IDs rebuilt as shared, document-independent keys.
    structural_keys: RetainedVector<std::sync::Arc<CheckedNodeId>>,
    /// Exact consuming roots and row ranges proved by complete admission.
    use_location_roots: Option<Arc<use_locations::Retained>>,
    /// Model terminal declarations retained in structural node-key order.
    terminal_rows: Arc<Vec<TerminalRow>>,
    /// The admitted probabilistic claim nodes in structural node-key order.
    probabilistic_claims: Arc<Vec<CheckedProbabilisticClaimNode>>,
    /// Admission-derived ordered row indexes and node positions.
    slot_view: Arc<std::sync::OnceLock<SlotView>>,
    /// Admission-derived position of each exact source occurrence.
    pub(in crate::checked_package) source_index: Arc<PositionIndex>,
    /// Body terms and resolved lowering edges, retained from graph admission.
    lowering_facts: RetainedVector<lower::LoweringNodeFacts>,
    /// The byte limit this package was read under: the ceiling of every
    /// encode its lowering makes.
    bytes: u64,
    /// What the reader derived from the selected domain package documents and
    /// keeps: the declaration index, the field tables, the operation parameter
    /// types and the relationship records.
    models: Arc<RetainedModels>,
    /// Complete admitted selected JSON values are content, not derived caches.
    selected_documents: Arc<Vec<Arc<filament_canonical::Document>>>,
    /// Direct admitted edges; their recursively derived closure is not copied.
    direct_dependencies: Vec<std::sync::Arc<CheckedPackageV2>>,
    /// Exact identities reachable through the direct edges, shared with children.
    closure_index: ClosureIndex,
    correlation: protocol_correlation::Retained,
    protocol_requirement_joins: RetainedVector<protocol_requirement_occurrences::RowJoins>,
    /// The operation catalog this package was admitted against.
    catalog: operation_catalog::CatalogRef,
}

type RetainedVector<T> = filament_exact::StorageBox<native_join_storage::Leased<Vec<T>>>;

/// The original immutable buffers read by native identity validation. No
/// dependency packages are retained, preserving iterative dependency drop.
struct AdmissionBuffers {
    /// The live storage held by the admitted reader backing allocations.
    read_storage: std::sync::OnceLock<filament_exact::StorageLease>,
    wire: Arc<CheckedPackageWireV2>,
    kinds: Arc<Vec<CheckedNodeKind>>,
    models: Arc<RetainedModels>,
    node_index: Arc<PositionIndex>,
    source_index: Arc<PositionIndex>,
    selected_documents: Arc<Vec<Arc<filament_canonical::Document>>>,
    // These vectors can own nested storage admitted by the same reader. A
    // retained binding keeps their backing allocations alive with that lease.
    _schedulability_claim_index: RetainedVector<(usize, usize, usize)>,
    _monitor_plan_index: RetainedVector<monitor_plan::Plan>,
    _timed_model_roots: RetainedVector<usize>,
    _structural_keys: RetainedVector<std::sync::Arc<CheckedNodeId>>,
    _lowering_facts: RetainedVector<lower::LoweringNodeFacts>,
    _protocol_requirement_joins: RetainedVector<protocol_requirement_occurrences::RowJoins>,
}

/// Opaque capability issued by one admitted V2 read.
///
/// Cloning preserves its admission identity. Equal package bytes read again
/// issue a distinct capability. Only [`CheckedPackageV2::admission_binding`]
/// can issue one, and [`CheckedPackageV2::retains`] checks membership.
#[derive(Clone)]
pub struct AdmissionBinding(filament_exact::StorageBox<AdmissionBuffers>);

impl std::fmt::Debug for AdmissionBinding {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AdmissionBinding")
            .finish_non_exhaustive()
    }
}

impl PartialEq for AdmissionBinding {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0.as_ref(), other.0.as_ref())
    }
}
impl Eq for AdmissionBinding {}

impl AdmissionBinding {
    fn retains(&self, package: &CheckedPackageV2) -> bool {
        let original = &self.0;
        Arc::ptr_eq(&original.wire, &package.wire)
            && Arc::ptr_eq(&original.kinds, &package.kinds)
            && Arc::ptr_eq(&original.models, &package.models)
            && Arc::ptr_eq(&original.node_index, &package.node_index)
            && Arc::ptr_eq(&original.source_index, &package.source_index)
            && Arc::ptr_eq(&original.selected_documents, &package.selected_documents)
    }
}

impl CheckedPackageV2 {
    /// Issues this admitted package's cloneable admission capability.
    ///
    /// Every package returned by [`Self::read`] has a binding. The private
    /// construction path for unit fixtures is outside that reader contract.
    pub fn admission_binding(&self) -> AdmissionBinding {
        self.admission_binding
            .as_ref()
            .expect("admitted package has an admission binding")
            .clone()
    }

    /// Returns whether this package retains the original admission represented
    /// by `binding`. Package clones retain membership; independent reads do not.
    pub fn retains(&self, binding: &AdmissionBinding) -> bool {
        self.admission_binding
            .as_ref()
            .is_some_and(|own| own == binding && binding.retains(self))
    }

    /// Finish internal construction by retaining the original immutable fact
    /// buffers. The public reader calls this only after strict admission;
    /// private unit fixture builders use the same construction invariant.
    /// Retains the original immutable fact buffers, their shared block charged to the
    /// read's budget first.
    fn retain_admission(
        mut self,
        budget: &mut ReadContext<'_>,
    ) -> Result<Self, ValidationFailure> {
        let site = read_charge::Site::new(PackageReadStage::Retained, 0, "admission_binding");
        let buffers = AdmissionBuffers {
            read_storage: std::sync::OnceLock::new(),
            wire: Arc::clone(&self.wire),
            kinds: Arc::clone(&self.kinds),
            models: Arc::clone(&self.models),
            node_index: Arc::clone(&self.node_index),
            source_index: Arc::clone(&self.source_index),
            selected_documents: Arc::clone(&self.selected_documents),
            _schedulability_claim_index: self.schedulability_claim_index.clone(),
            _monitor_plan_index: self.monitor_plan_index.clone(),
            _timed_model_roots: self.timed_model_roots.clone(),
            _structural_keys: self.structural_keys.clone(),
            _lowering_facts: self.lowering_facts.clone(),
            _protocol_requirement_joins: self.protocol_requirement_joins.clone(),
        };
        budget.set_active_locus(Some(site.locus()));
        self.admission_binding = Some(AdmissionBinding(
            filament_exact::StorageBox::admitted(buffers, budget.bounds(), budget.storage())
                .map_err(ValidationFailure::Stopped)?,
        ));
        Ok(self)
    }

    fn retain_read_storage(&self, storage: Option<filament_exact::StorageLease>) {
        if let (Some(binding), Some(storage)) = (&self.admission_binding, storage) {
            binding
                .0
                .read_storage
                .set(storage)
                .expect("a package's read storage is transferred once");
        }
    }
}

impl std::fmt::Debug for CheckedPackageV2 {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let nodes = CheckedNodeTableDebug::new(self.structural_keys.iter().map(AsRef::as_ref));
        formatter
            .debug_struct("CheckedPackageV2")
            .field("name", &self.wire.name)
            .field("nodes", &nodes)
            .field("kinds", &self.kinds)
            .field("source_count", &self.wire.source_map.len())
            .field("diagnostic_count", &self.wire.diagnostics.entries.len())
            .field("bytes", &self.bytes)
            .field("direct_dependency_count", &self.direct_dependencies.len())
            .finish()
    }
}

impl Drop for CheckedPackageV2 {
    fn drop(&mut self) {
        let mut pending = std::mem::take(&mut self.direct_dependencies);
        while let Some(dependency) = pending.pop() {
            if let Ok(mut unique) = std::sync::Arc::try_unwrap(dependency) {
                pending.extend(std::mem::take(&mut unique.direct_dependencies));
            }
        }
    }
}

/// Equality includes each selected document's complete admitted JSON value,
/// using the numeric values consumed by model intake rather than authored
/// number spelling, object member order or wire whitespace.
/// The read limit retained for lowering is not content, so two admissions of
/// the same bytes under different limits are equal; nor are the retained field tables,
/// declaration index, operation parameter types and relationship records, which
/// are derived from the same admitted documents.
impl PartialEq for CheckedPackageV2 {
    fn eq(&self, other: &Self) -> bool {
        self.wire == other.wire
            && self.kinds == other.kinds
            && selection_equality::equal_selections(
                &self.selected_documents,
                &other.selected_documents,
            )
    }
}

impl Eq for CheckedPackageV2 {}

/// The validation visits and live read storage of one read: a caller's
/// context (the strict read), or a bounded context of its own (lowering and
/// unit tests).
pub(super) struct ReadContext<'b> {
    source: ContextSource<'b>,
    execution: native_join_budget::JoinExecution,
    active_locus: Option<NativeJoinLocus>,
    /// Where the graph stage's heap requests are reserved.
    site: Option<graph_storage::ReadSite>,
    /// The node bodies as handles into the retained document, with the
    /// operand row of each node, once the graph stage has them.
    bodies: Option<graph_storage::BodyTable<'b>>,
}

enum ContextSource<'b> {
    #[cfg(test)]
    Budget(&'b mut NativeJoinBudget),
    Bounded {
        work_limit: u64,
        consumed: u64,
        attempted: u64,
        allocations: Option<filament_exact::StorageLease>,
        names: Option<name_table::NameTable>,
        stop: Option<filament_exact::Stop>,
    },
}

impl ContextSource<'_> {
    #[cfg(test)]
    fn budget(&self) -> &NativeJoinBudget {
        match self {
            Self::Budget(budget) => budget,
            Self::Bounded { .. } => panic!("bounded read contexts have no NativeJoinBudget"),
        }
    }

    #[cfg(test)]
    fn budget_mut(&mut self) -> &mut NativeJoinBudget {
        match self {
            Self::Budget(budget) => budget,
            Self::Bounded { .. } => panic!("bounded read contexts have no NativeJoinBudget"),
        }
    }
}

impl read_charge::ReadStorage for ReadContext<'_> {
    fn known_name(&self, text: &str) -> Option<std::sync::Arc<str>> {
        match &self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => budget.known_name(text),
            ContextSource::Bounded { names, .. } => {
                names.as_ref().and_then(|names| names.find(text))
            }
        }
    }

    fn reserve(&mut self, bytes: u128, site: read_charge::Site) -> Result<(), read_charge::Denied> {
        let bytes = u64::try_from(bytes).map_err(|_| read_charge::Denied)?;
        match &mut self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => budget.reserve(bytes as u128, site),
            ContextSource::Bounded { allocations, stop, .. } => {
                self.active_locus = Some(site.locus());
                if let Err(reason) = self.execution.bounds.poll() {
                    *stop = Some(reason);
                    return Err(read_charge::Denied);
                }
                match self.execution.storage.reserve(bytes) {
                    Ok(lease) => {
                        match allocations {
                            Some(allocations) => allocations
                                .merge(lease)
                                .expect("direct bounded read allocations share one owner"),
                            none => *none = Some(lease),
                        }
                        Ok(())
                    }
                    Err(reason) => {
                        *stop = Some(reason);
                        Err(read_charge::Denied)
                    }
                }
            }
        }
    }

    fn release(&mut self, bytes: u64) {
        match &mut self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => budget.release_read_allocation(bytes),
            ContextSource::Bounded { allocations, .. } => {
                if let Some(lease) = allocations.as_mut() {
                    let new_size = lease.bytes().saturating_sub(bytes);
                    let _ = lease.resize(new_size);
                    if new_size == 0 {
                        *allocations = None;
                    }
                }
            }
        }
    }

    fn held(&self) -> u64 {
        match &self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => budget.read_allocation_mark(),
            ContextSource::Bounded { allocations, .. } =>
                allocations.as_ref().map_or(0, filament_exact::StorageLease::bytes),
        }
    }

    fn take(&mut self, bytes: u64) -> Option<filament_exact::StorageLease> {
        match &mut self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => Some(budget.take_read_allocation(bytes)),
            ContextSource::Bounded { allocations, .. } => {
                if bytes == 0 {
                    return self.execution.storage.reserve(0).ok();
                }
                allocations.as_mut().and_then(|lease| lease.split(bytes))
            }
        }
    }

    fn retain(&mut self, lease: filament_exact::StorageLease) {
        self.keep_read_allocation(lease);
    }

    #[implements("FR-038-AC-508", "FR-358-AC-11")]
    fn charge_work(
        &mut self,
        work: u64,
        site: read_charge::Site,
        at: &mut dyn FnMut() -> JsonPointer,
    ) -> Result<(), ValidationFailure> {
        if matches!(&self.source, ContextSource::Bounded { .. }) {
            self.site = Some(graph_storage::ReadSite {
                index: site.index,
                form: site.form,
                value: graph_storage::SiteValue::Package,
            });
            return self.charge(work, at);
        }
        #[cfg(test)]
        {
            let budget = self.source.budget_mut();
            let previous = budget.active_locus();
            budget.set_active_locus(Some(site.locus()));
            let charged = self.charge(work, at);
            self.source.budget_mut().set_active_locus(previous);
            charged
        }
        #[cfg(not(test))]
        unreachable!("direct read contexts are always bounded")
    }

    fn denial(&self) -> ValidationFailure {
        match &self.source {
            ContextSource::Bounded {
                work_limit,
                consumed,
                attempted,
                stop,
                ..
            } => stop.clone().map_or_else(
                || {
                    ValidationFailure::incomplete(
                        CheckedPackageLimit::Work,
                        *work_limit,
                        consumed.saturating_add(*attempted),
                        None,
                    )
                },
                ValidationFailure::Stopped,
            ),
            #[cfg(test)]
            ContextSource::Budget(budget) => budgeted_read::denial(budget),
        }
    }
}

impl<'b> ReadContext<'b> {
    /// A bounded context of its own: `limit` visits, the bounded reader's
    /// value limits and live storage bound.
    pub(super) fn new(limit: u64) -> Self {
        let bounds = filament_exact::Bounds::unbounded();
        let storage = filament_exact::StorageBudget::new(
            filament_exact::StorageClass::Workspace,
            u64::MAX,
        );
        Self::bounded_with_work(&bounds, &storage, limit)
    }

    /// A direct bounded read context over the caller's kernel and storage owner.
    pub(super) fn bounded(bounds: &filament_exact::Bounds, storage: &filament_exact::StorageBudget) -> Self {
        Self::bounded_with_work(bounds, storage, u64::MAX)
    }

    /// A direct bounded context with the strict reader's separate work limit.
    pub(super) fn bounded_with_work(
        bounds: &filament_exact::Bounds,
        storage: &filament_exact::StorageBudget,
        work_limit: u64,
    ) -> Self {
        Self {
            source: ContextSource::Bounded {
                work_limit,
                consumed: 0,
                attempted: 0,
                allocations: None,
                names: None,
                stop: None,
            },
            execution: native_join_budget::JoinExecution {
                bounds: bounds.clone(),
                storage: storage.clone(),
            },
            active_locus: None,
            site: None,
            bodies: None,
        }
    }

    pub(super) fn for_reader(limits: CheckedPackageReadLimits) -> Self {
        let execution = native_join_budget::JoinExecution::for_reader(limits);
        Self::bounded_with_work(&execution.bounds, &execution.storage, limits.work)
    }

    /// The context whose bounds, visits and live storage this read context uses.
    #[cfg(test)]
    pub(super) fn budget_mut(&mut self) -> &mut NativeJoinBudget {
        self.source.budget_mut()
    }

    pub(super) fn bounds(&self) -> &filament_exact::Bounds {
        &self.execution.bounds
    }

    pub(super) fn storage(&self) -> &filament_exact::StorageBudget {
        &self.execution.storage
    }

    pub(super) fn set_names(&mut self, names: name_table::NameTable) {
        match &mut self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => budget.set_names(names),
            ContextSource::Bounded { names: current, .. } => *current = Some(names),
        }
    }

    pub(super) fn set_active_locus(&mut self, locus: Option<NativeJoinLocus>) {
        self.active_locus = locus;
        match &mut self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => budget.set_active_locus(locus),
            ContextSource::Bounded { .. } => {}
        }
    }

    pub(super) fn active_locus(&self) -> Option<NativeJoinLocus> {
        match &self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => budget.active_locus(),
            ContextSource::Bounded { .. } => self.active_locus,
        }
    }

    pub(super) fn begin_read_storage(&mut self) {
        if let ContextSource::Bounded {
            allocations, stop, ..
        } = &mut self.source
        {
            *allocations = None;
            *stop = None;
        }
    }

    pub(super) fn begin(&mut self) {
        if let ContextSource::Bounded { attempted, .. } = &mut self.source {
            *attempted = 0;
        }
    }

    pub(super) fn poll_read(&mut self) -> bool {
        match self.execution.bounds.poll() {
            Ok(()) => true,
            Err(stop) => {
                self.record_stop(&stop);
                false
            }
        }
    }

    pub(super) fn reserve_read(&mut self, bytes: u128) -> bool {
        let Ok(bytes) = u64::try_from(bytes) else {
            return false;
        };
        match &mut self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => budget.reserve_read(u128::from(bytes)),
            ContextSource::Bounded { allocations, stop, .. } => {
                if let Err(reason) = self.execution.bounds.poll() {
                    *stop = Some(reason);
                    return false;
                }
                match self.execution.storage.reserve(bytes) {
                    Ok(lease) => {
                        match allocations {
                            Some(allocations) => allocations
                                .merge(lease)
                                .expect("direct bounded read allocations share one owner"),
                            none => *none = Some(lease),
                        }
                        true
                    }
                    Err(reason) => {
                        *stop = Some(reason);
                        false
                    }
                }
            }
        }
    }

    pub(super) fn read_stop(&self) -> Option<filament_exact::Stop> {
        match &self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => budget.read_stop().cloned(),
            ContextSource::Bounded { stop, .. } => stop.clone(),
        }
    }

    pub(super) fn record_stop(&mut self, stop: &filament_exact::Stop) {
        match &mut self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => budget.record_stop(stop),
            ContextSource::Bounded { stop: recorded, .. } => *recorded = Some(stop.clone()),
        }
    }

    pub(super) fn take_read_allocation(&mut self, bytes: u64) -> filament_exact::StorageLease {
        match &mut self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => budget.take_read_allocation(bytes),
            ContextSource::Bounded { allocations, .. } => allocations
                .iter()
                .position(|lease| lease.bytes() == bytes)
                .map(|index| allocations.remove(index))
                .expect("direct bounded read reserved this allocation first"),
        }
    }

    pub(super) fn keep_read_allocation(&mut self, lease: filament_exact::StorageLease) {
        match &mut self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => budget.keep_read_allocation(lease),
            ContextSource::Bounded { allocations, .. } => match allocations {
                Some(allocations) => allocations
                    .merge(lease)
                    .expect("direct bounded read allocations share one storage owner"),
                none => *none = Some(lease),
            },
        }
    }

    pub(super) fn read_allocation_mark(&self) -> u64 {
        match &self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => budget.read_allocation_mark(),
            ContextSource::Bounded { allocations, .. } =>
                allocations.as_ref().map_or(0, filament_exact::StorageLease::bytes),
        }
    }

    pub(super) fn take_read_storage(&mut self) -> Option<filament_exact::StorageLease> {
        match &mut self.source {
            #[cfg(test)]
            ContextSource::Budget(budget) => budget.take_read_storage(),
            ContextSource::Bounded {
                allocations, names, ..
            } => {
                let mut retained = allocations.take();
                if let Some(name_lease) = names.take().and_then(name_table::NameTable::into_lease) {
                    match &mut retained {
                        Some(retained) => retained
                            .merge(name_lease)
                            .expect("reader name and body storage share one owner"),
                        None => retained = Some(name_lease),
                    }
                }
                retained
            }
        }
    }

    fn retain_vector<T>(
        &mut self,
        site: read_charge::Site,
        items: impl Into<stage_storage::ScratchVec<T>>,
    ) -> Result<filament_exact::StorageBox<native_join_storage::Leased<Vec<T>>>, ValidationFailure> {
        let items = read_charge::keep_on(self, items.into());
        let bytes = read_charge::allocation_size::<T>(items.capacity())?;
        let lease = self.take_read_allocation(bytes as u64);
        let payload = native_join_storage::Leased::new((items, lease));
        self.set_active_locus(Some(site.locus()));
        filament_exact::StorageBox::admitted(payload, self.bounds(), self.storage())
            .map_err(ValidationFailure::Stopped)
    }

    pub(super) fn release_read_scratch(&mut self, mark: u64) {
        let current = self.read_allocation_mark();
        self.release(current.saturating_sub(mark));
    }

    /// A pure validation phase may allocate temporary indexes and worklists.
    /// When the phase succeeds, none of those buffers is retained.
    fn with_validation_scratch(
        &mut self,
        validate: impl FnOnce(&mut Self) -> Result<(), ValidationFailure>,
    ) -> Result<(), ValidationFailure> {
        let mark = self.read_allocation_mark();
        validate(self)?;
        self.release_read_scratch(mark);
        Ok(())
    }

    /// A read context over the caller's context.
    #[cfg(test)]
    pub(super) fn over(budget: &'b mut NativeJoinBudget) -> Self {
        let execution = budget.execution().clone();
        Self {
            source: ContextSource::Budget(budget),
            execution,
            active_locus: None,
            site: None,
            bodies: None,
        }
    }

    /// Visits admitted so far.
    pub(super) fn consumed(&self) -> u64 {
        match &self.source {
            ContextSource::Bounded { consumed, .. } => *consumed,
            #[cfg(test)]
            _ => self.source.budget().visits(),
        }
    }

    /// Visits admitted so far plus those of the denied step, if any.
    pub(super) fn attempted(&self) -> u64 {
        match &self.source {
            ContextSource::Bounded {
                consumed, attempted, ..
            } => consumed.saturating_add(*attempted),
            #[cfg(test)]
            _ => {
                let budget = self.source.budget();
                let denied = budget.visit_denial().map_or(0, |denial| denial.visits);
                u64::try_from(u128::from(budget.visits()).saturating_add(denied))
                    .unwrap_or(u64::MAX)
            }
        }
    }

    /// Visits still admissible.
    pub(super) fn limit(&self) -> u64 {
        match &self.source {
            ContextSource::Bounded {
                work_limit, consumed, ..
            } => work_limit.saturating_sub(*consumed),
            #[cfg(test)]
            _ => {
                let budget = self.source.budget();
                budget.visit_limit().saturating_sub(budget.visits())
            }
        }
    }

    /// Admits `work` visits for the value at `at`, which the visit limit's
    /// `incomplete` names when it refuses.
    #[implements("FR-355-AC-4")]
    pub(super) fn charge(
        &mut self,
        work: u64,
        at: impl FnOnce() -> JsonPointer,
    ) -> Result<(), ValidationFailure> {
        if let Err(stop) = self.execution.bounds.poll() {
            if let ContextSource::Bounded { stop: recorded, .. } = &mut self.source {
                *recorded = Some(stop.clone());
            }
            return Err(ValidationFailure::Stopped(stop));
        }
        if let ContextSource::Bounded {
            work_limit,
            consumed,
            attempted,
            ..
        } = &mut self.source
        {
            let next = consumed.saturating_add(work);
            if next > *work_limit {
                *attempted = work;
                #[cfg(test)]
                work_probe::charge_denied();
                return Err(ValidationFailure::incomplete(
                    CheckedPackageLimit::Work,
                    *work_limit,
                    next,
                    Some(at()),
                ));
            }
            *consumed = next;
            return Ok(());
        }
        #[cfg(test)]
        {
            let budget = self.source.budget_mut();
            if budget.visit(u128::from(work)) {
                Ok(())
            } else {
                work_probe::charge_denied();
                Err(read_charge::visit_denial(budget, at()))
            }
        }
        #[cfg(not(test))]
        unreachable!("direct read contexts are always bounded")
    }
}

#[cfg(test)]
mod work_probe {
    use std::cell::Cell;

    thread_local! {
        static DENIED: Cell<bool> = const { Cell::new(false) };
        static VISITS_AFTER_DENIAL: Cell<u64> = const { Cell::new(0) };
        static CONTINUE_AFTER_DENIAL: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn reset() {
        DENIED.with(|denied| denied.set(false));
        VISITS_AFTER_DENIAL.with(|visits| visits.set(0));
        CONTINUE_AFTER_DENIAL.with(|mutant| mutant.set(false));
    }

    pub(super) fn charge_denied() {
        DENIED.with(|denied| denied.set(true));
    }

    pub(super) fn recursion_edge_visited() {
        if DENIED.with(Cell::get) {
            VISITS_AFTER_DENIAL.with(|visits| visits.set(visits.get().saturating_add(1)));
        }
    }

    pub(super) fn visits_after_denial() -> u64 {
        VISITS_AFTER_DENIAL.with(Cell::get)
    }

    pub(super) fn continue_after_denial(enabled: bool) {
        CONTINUE_AFTER_DENIAL.with(|mutant| mutant.set(enabled));
    }

    pub(super) fn mutant_enabled() -> bool {
        CONTINUE_AFTER_DENIAL.with(Cell::get)
    }
}

/// The smallest live-storage allowance under which `succeeds` holds, assuming
/// it holds for every larger allowance.
#[cfg(test)]
fn smallest_allowance(succeeds: impl Fn(u64) -> bool) -> u64 {
    if succeeds(0) {
        return 0;
    }
    let mut high = 1_u64;
    while !succeeds(high) {
        high = high.checked_mul(2).expect("the run fits some allowance");
    }
    let mut low = high / 2;
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if succeeds(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    high
}

/// Whether `failure` is the typed stop at the live storage bound.
#[cfg(test)]
fn workspace_limited(failure: &ValidationFailure) -> bool {
    matches!(
        failure,
        ValidationFailure::Stopped(filament_exact::Stop::Physical(
            filament_exact::PhysicalStop::WorkspaceLimit { .. }
        ))
    )
}

fn refuse(code: CheckedPackageRefusalCode, path: JsonPointer) -> ValidationFailure {
    ValidationFailure::refused(code, path)
}

/// The pointer of a fixed member path from the document root.
fn member_pointer(keys: &[&str]) -> JsonPointer {
    keys.iter()
        .fold(JsonPointer::root(), |pointer, key| pointer.key(key))
}

/// Members every `dependency_selections` entry requires.
const DEPENDENCY_SELECTION_MEMBERS: [&str; 1] = ["identity"];

/// An entry of `dependency_selections` that both lacks a required member and
/// carries a member outside the closed shape (a `Selection` or a
/// `DefinitionRef` where a `DependencySelection` belongs) is the wrong shape
/// as a whole: `malformed_wire` at the entry, not `unknown_member` at
/// whichever extra member the decoder met first. An entry carrying every
/// required member keeps the decoder's `unknown_member` at the extra member.
fn classify_dependency_entry_shape(
    failure: ValidationFailure,
    document: &filament_canonical::Document,
) -> ValidationFailure {
    classify_dependency_entry_shape_with(failure, |path| term_at_pointer(document, path))
}

fn classify_dependency_entry_shape_with<'d>(
    failure: ValidationFailure,
    source: impl Fn(&JsonPointer) -> Option<TermNode<'d>>,
) -> ValidationFailure {
    let ValidationFailure::Refused(mut refusal) = failure else {
        return failure;
    };
    if refusal.code != CheckedPackageRefusalCode::UnknownMember {
        return ValidationFailure::Refused(refusal);
    }
    let entry = refusal.primary_path().and_then(|path| {
        let text = path.as_str();
        ["/lock/dependency_selections/"]
            .iter()
            .find_map(|prefix| text.strip_prefix(prefix))
            .and_then(|rest| rest.split_once('/'))
            .filter(|(index, member)| {
                !index.is_empty()
                    && index.bytes().all(|byte| byte.is_ascii_digit())
                    && !member.is_empty()
                    && !member.contains('/')
            })
            .and_then(|_| text.rsplit_once('/'))
            .map(|(entry, _)| entry.to_owned())
    });
    if let Some(entry) = entry {
        let lacks_member = JsonPointer::parse(&entry)
            .and_then(|pointer| source(&pointer))
            .is_some_and(|object| {
                DEPENDENCY_SELECTION_MEMBERS
                    .iter()
                    .any(|member| object.get(member).is_none())
            });
        if lacks_member {
            refusal.building_mut().code = CheckedPackageRefusalCode::MalformedWire;
            refusal.set_primary_path(JsonPointer::parse(&entry));
        }
    }
    ValidationFailure::Refused(refusal)
}

fn term_at_pointer<'d>(
    document: &'d filament_canonical::Document,
    pointer: &JsonPointer,
) -> Option<TermNode<'d>> {
    let mut current = TermNode::from_ref(document.root());
    let path = pointer.as_str();
    if path.is_empty() {
        return Some(current);
    }
    for token in path.strip_prefix('/')?.split('/') {
        current = match current {
            current if current.is_object() => {
                current
                    .members()?
                    .find(|(name, _)| pointer_token_matches(name, token))?
                    .1
            }
            current => current.items()?.nth(token.parse::<usize>().ok()?)?,
        };
    }
    Some(current)
}

fn pointer_token_matches(name: &str, token: &str) -> bool {
    let mut name = name.chars();
    let mut token = token.chars();
    while let Some(character) = token.next() {
        let character = if character == '~' {
            match token.next() {
                Some('0') => '~',
                Some('1') => '/',
                _ => return false,
            }
        } else {
            character
        };
        if name.next() != Some(character) {
            return false;
        }
    }
    name.next().is_none()
}

impl CheckedPackageV2 {
    /// The graph node with `id`, from the retained index.
    pub(in crate::checked_package) fn node(
        &self,
        id: &CheckedNodeId,
    ) -> Option<&CheckedSemanticNodeV2> {
        self.node_with_position(id).map(|(_, node)| node)
    }

    /// Return the retained graph position with the node from the same lookup.
    pub(in crate::checked_package) fn node_with_position(
        &self,
        id: &CheckedNodeId,
    ) -> Option<(usize, &CheckedSemanticNodeV2)> {
        let position = self.position_of(id)?;
        self.wire
            .semantic_graph
            .nodes
            .get(position)
            .inspect(|_| {
                #[cfg(test)]
                model_fields::probe::node_visited();
            })
            .filter(|candidate| node_index::holds_slot(id) || &candidate.node_id == id)
            .map(|node| (position, node))
    }

    /// Admits the package from the document `budgeted_read::read_envelope`
    /// built, the grammar and canonical proof of the package bytes, holding
    /// the document's name table for exactly the span of the admission.
    #[implements("FR-038-AC-651")]
    fn admit_document(
        catalog: operation_catalog::CatalogRef,
        document: filament_canonical::Document,
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
        budget: &mut ReadContext<'_>,
        opaque_law_definitions: bool,
        allow_unselected_law_definitions: bool,
    ) -> Result<Box<Self>, ValidationFailure> {
        let admitted = Self::admit_named_document(
            catalog,
            document,
            limits,
            evidence,
            budget,
            opaque_law_definitions,
            allow_unselected_law_definitions,
        );
        budget.set_names(Default::default());
        admitted
    }

    #[implements("FR-378-AC-4")]
    fn admit_named_document(
        catalog: operation_catalog::CatalogRef,
        document: filament_canonical::Document,
        limits: CheckedPackageReadLimits,
        evidence: &CheckedPackageEvidence,
        budget: &mut ReadContext<'_>,
        opaque_law_definitions: bool,
        allow_unselected_law_definitions: bool,
    ) -> Result<Box<Self>, ValidationFailure> {
        let document = budgeted_read::share_document(document, budget)?;
        let package = TermNode::from_ref(document.root());
        let version_path = stage_storage::Path::root().key("contract_version");
        match package.get("contract_version").and_then(TermNode::as_str) {
            Some(version)
                if PackageWireTag::from_wire(version) == Some(PackageWireTag::ContractVersion) => {}
            Some(version) => {
                let mut failure = stage_storage::refuse(
                    budget,
                    &stage_storage::Site::new(
                        PackageReadStage::WireDecode,
                        0,
                        "wire",
                        version_path,
                    ),
                    stage_storage::Refusal::new(
                        CheckedPackageRefusalCode::UnknownContractVersion,
                        version_path,
                    )
                    .with_extra(version.len()),
                );
                if let ValidationFailure::Refused(ref mut refusal) = failure {
                    refusal.building_mut().contract_version = Some(version.into());
                }
                return Err(failure);
            }
            None => {
                // A present member of the wrong kind is refused at the member;
                // an absent member, or a document that is no object, at the
                // document.
                let path = if package.get("contract_version").is_some() {
                    version_path
                } else {
                    stage_storage::Path::root()
                };
                return Err(stage_storage::refuse(
                    budget,
                    &stage_storage::Site::new(PackageReadStage::WireDecode, 0, "wire", path),
                    stage_storage::Refusal::new(CheckedPackageRefusalCode::MalformedWire, path),
                ));
            }
        }
        if package.get("name").is_none() {
            let path = stage_storage::Path::root();
            return Err(stage_storage::refuse(
                budget,
                &stage_storage::Site::new(PackageReadStage::WireDecode, 0, "wire", path),
                stage_storage::Refusal::new(CheckedPackageRefusalCode::MalformedWire, path),
            ));
        }
        // The canonical document already bounds raw bytes. The typed graph
        // decoder knows the exact array length before reserving or decoding
        // its node vector, so reject a node past the cap here.
        if let Some(nodes) = package
            .get("semantic_graph")
            .and_then(|graph| graph.get("nodes"))
            .and_then(TermNode::items)
        {
            let node_count = count(nodes.len());
            if exceeds(node_count, limits.nodes) {
                let index = usize::try_from(limits.nodes).unwrap_or(usize::MAX);
                let path = stage_storage::Path::root()
                    .key("semantic_graph")
                    .key("nodes")
                    .index(index);
                return Err(stage_storage::incomplete(
                    budget,
                    &stage_storage::Site::new(
                        PackageReadStage::WireDecode,
                        index,
                        "semantic_graph.nodes",
                        path,
                    ),
                    CheckedPackageLimit::Nodes,
                    limits.nodes,
                    node_count,
                    path,
                ));
            }
        }
        let names = name_table::NameTable::build_bounded(
            &document,
            budget,
            read_charge::Site::new(PackageReadStage::WireDecode, 0, "name_table"),
        )?;
        budget.set_names(names);
        let (mut wire, bodies) = intake::decode_borrowed_wire(&document, budget)
            .map_err(|failure| classify_dependency_entry_shape(failure, &document))?;
        intake::check_lossless_source(&document, &wire, budget)?;
        // Every later stage compares operands by graph index, so each node-held
        // slot is read through its row once here.
        node_index::resolve_slots(&mut wire, &bodies, budget)?;
        validate_owner_schema(&wire, &bodies, budget)?;
        let mut validated = validate(ValidationArgs {
            catalog: &catalog,
            wire: &wire,
            bodies: &bodies,
            document: &document,
            limits,
            evidence,
            budget,
            opaque_law_definitions,
            allow_unselected_law_definitions,
        })?;
        let detach_site = read_charge::Site::new(PackageReadStage::Retained, 0, "json_payload");
        let terms = &mut validated.terms;
        let entries = &mut wire.diagnostics.entries;
        checked_json::detach_payloads(&document, budget, detach_site, &mut |budget, visit| {
            CheckedTerm::visit_json_payloads(terms, budget, detach_site, visit)?;
            for detail in entries.iter_mut().flat_map(|entry| &mut entry.details) {
                visit(budget, detail)?;
            }
            Ok(())
        })?;
        let ValidatedPackage {
            kinds,
            schedulability_claim_index,
            monitor_plan_index,
            terms,
            models,
            selected_documents,
            lowering_facts,
            structural_keys,
            use_locations,
            protocol_requirement_joins,
        } = validated;
        let site = |form| read_charge::Site::new(PackageReadStage::Retained, 0, form);
        let selections = &wire.lock.dependency_selections;
        let mut direct_dependencies: stage_storage::ScratchVec<Arc<CheckedPackageV2>> =
            read_charge::with_capacity_on(budget, site("direct_dependencies"), selections.len())?;
        for (index, selection) in selections.iter().enumerate() {
            direct_dependencies.push(
                evidence
                    .retained_dependency(&selection.identity)
                    .ok_or_else(|| {
                        ValidationFailure::refused_because(
                            CheckedPackageRefusalCode::MissingImport,
                            member_pointer(&["lock", "dependency_selections"]).index(index),
                            CheckedPackageRefusalCause::MissingSelection,
                        )
                    })?,
            );
        }
        let direct_dependencies = read_charge::keep_on(budget, direct_dependencies);
        let closure_index = ClosureIndex::from_direct(&direct_dependencies, budget)?;
        let CheckedPackageEnvelope {
            contract_version,
            name,
            lock,
            semantic_graph,
            source_map,
            refinement_step_rows,
            checked_term_data,
            temporal_bindings,
            temporal_clause_names,
            claim_names,
            protocol_correlation_occurrences,
            protocol_requirement_occurrences,
            schedulability_claims,
            requirement_items,
            path_condition_frames,
            operation_effects,
            operation_bodies,
            type_invariant_forms,
            capability_report,
            diagnostics,
        } = wire;
        if semantic_graph.nodes.len() != terms.len() {
            return Err(refuse(
                CheckedPackageRefusalCode::MalformedWire,
                member_pointer(&["semantic_graph", "nodes"]),
            ));
        }
        let mut nodes: stage_storage::ScratchVec<CheckedSemanticNodeV2> =
            read_charge::with_capacity_on(budget, site("semantic_graph"), terms.len())?;
        // The raw node table is consumed here: its block is freed once its
        // nodes move into the typed table, and its storage is released.
        let raw_table_bytes = filament_exact::length_amount(
            semantic_graph
                .nodes
                .capacity()
                .saturating_mul(std::mem::size_of::<RawSemanticNodeV2>()),
        );
        // The term table is consumed the same way: each term moves into its
        // typed node.
        let term_table_bytes = filament_exact::length_amount(
            terms
                .capacity()
                .saturating_mul(std::mem::size_of::<CheckedTerm>()),
        );
        nodes.extend(
            semantic_graph
                .nodes
                .into_iter()
                .zip(terms)
                .map(|(node, term)| node.into_typed(term)),
        );
        budget.release_read_allocation(raw_table_bytes);
        budget.release_read_allocation(term_table_bytes);
        let semantic_graph = CheckedSemanticGraphV2 {
            graph_version: semantic_graph.graph_version,
            nodes: read_charge::keep_on(budget, nodes),
            operand_rows: semantic_graph.operand_rows,
        };
        let wire = CheckedPackageEnvelope {
            contract_version,
            name,
            lock,
            semantic_graph,
            source_map,
            refinement_step_rows,
            checked_term_data,
            temporal_bindings,
            temporal_clause_names,
            claim_names,
            protocol_correlation_occurrences,
            protocol_requirement_occurrences,
            schedulability_claims,
            requirement_items,
            path_condition_frames,
            operation_effects,
            operation_bodies,
            type_invariant_forms,
            capability_report,
            diagnostics,
        };
        // The admitted graph now contains compact subtree handles for every
        // retained JSON payload. Root bodies served validators only and the
        // package source document can be released before retained indexes and
        // the final Arc-backed package are built.
        let body_table_bytes = filament_exact::length_amount(
            bodies
                .capacity()
                .saturating_mul(std::mem::size_of::<CheckedJson>()),
        );
        drop(bodies);
        budget.release_read_allocation(body_table_bytes);
        let document_bytes = (Arc::strong_count(&document) == 1).then(|| {
            filament_exact::length_amount(
                document
                    .retained_bytes()
                    .saturating_add(read_charge::arc_block_bytes::<filament_canonical::Document>()),
            )
        });
        drop(document);
        if let Some(bytes) = document_bytes {
            budget.release_read_allocation(bytes);
        }
        let (node_index, node_index_lease) =
            retained_index::node_index_bounded(&wire, budget.bounds(), budget.storage())?;
        budget.keep_read_allocation(node_index_lease);
        let (source_index, source_index_lease) =
            super::selected_population::source_index_bounded(
                &wire.source_map,
                budget.bounds(),
                budget.storage(),
            )
            .map_err(ValidationFailure::Stopped)?;
        budget.keep_read_allocation(source_index_lease);
        let terminal_rows = claim_terminal::retain_rows(
            &wire.semantic_graph.nodes,
            &kinds,
            &structural_keys,
            budget,
        )?;
        let probabilistic_claims = probabilistic_claim_read::retain_claims(
            &wire.semantic_graph.nodes,
            &kinds,
            &structural_keys,
            budget,
        )?;
        let is_timed_root =
            |kind: &CheckedNodeKind| *kind == CheckedNodeKind::TimedModel(TimedModelForm::Model);
        let mut timed_model_roots: stage_storage::ScratchVec<usize> = read_charge::with_capacity(
            budget,
            site("timed_model_roots"),
            kinds.iter().filter(|kind| is_timed_root(kind)).count(),
        )?;
        timed_model_roots.extend(
            kinds
                .iter()
                .enumerate()
                .filter_map(|(position, kind)| is_timed_root(kind).then_some(position)),
        );
        let package = site("package");
        let wire = read_charge::new_arc_on(budget, package, wire)?;
        let kinds = read_charge::new_arc_on(budget, package, kinds)?;
        let models = read_charge::new_arc_on(budget, package, models)?;
        let node_index = read_charge::new_arc_on(budget, package, node_index)?;
        let source_index = read_charge::new_arc_on(budget, package, source_index)?;
        let selected_documents = read_charge::new_arc_on(budget, package, selected_documents)?;
        let slot_view = read_charge::new_arc_on(budget, package, std::sync::OnceLock::new())?;
        let schedulability_claim_index = budget.retain_vector(package, schedulability_claim_index)?;
        let monitor_plan_index = budget.retain_vector(package, monitor_plan_index)?;
        let timed_model_roots = budget.retain_vector(package, timed_model_roots)?;
        let structural_keys = budget.retain_vector(package, structural_keys)?;
        let lowering_facts = budget.retain_vector(package, lowering_facts)?;
        let protocol_requirement_joins = budget.retain_vector(package, protocol_requirement_joins)?;
        let use_location_roots = if use_locations.roots.is_empty() {
            None
        } else {
            Some(read_charge::new_arc_on(budget, package, use_locations)?)
        };
        let package = Self {
            admission_binding: None,
            wire,
            kinds,
            schedulability_claim_index,
            monitor_plan_index,
            timed_model_roots,
            node_index,
            structural_keys,
            terminal_rows,
            probabilistic_claims,
            slot_view,
            use_location_roots,
            source_index,
            lowering_facts,
            bytes: limits.bytes,
            models,
            selected_documents,
            direct_dependencies,
            closure_index,
            catalog,
            correlation: protocol_correlation::Retained::default(),
            protocol_requirement_joins,
        };
        // FR-378 includes the actual result box in the correlation baseline.
        // A stopped scan drops that private box. With no correlation rows to
        // admit, this remains the last storage request.
        let mut package = package.retain_admission(budget)?.box_result(budget)?;
        package.correlation.groups = protocol_correlation::admit(&package, budget)?;
        Ok(package)
    }

    /// The package's exact name identity.
    pub fn name(&self) -> &str {
        &self.wire.name
    }

    /// The exact immutable lock.
    pub fn lock(&self) -> &CheckedPackageLockV2 {
        &self.wire.lock
    }

    /// Selected domain package identities in ascending identity order.
    ///
    /// These are the admitted model-root selections. The checked package does
    /// not carry source model aliases; an empty iterator means no model was
    /// selected. A refused or incomplete read yields no package to query.
    pub fn selected_model_packages(&self) -> impl ExactSizeIterator<Item = &str> {
        self.models
            .selected_models()
            .iter()
            .map(|model| model.identity.as_ref())
    }

    /// The admitted direct dependency packages in lock selection order.
    /// Dependencies selected by a child are available from that child's accessor.
    pub fn direct_dependencies(&self) -> impl ExactSizeIterator<Item = &CheckedPackageV2> {
        self.direct_dependencies.iter().map(std::sync::Arc::as_ref)
    }

    /// The complete checked graph in operand-slot wire form, borrowed from
    /// the admitted graph. The returned view does not clone node bodies;
    /// callers that need an owned graph can call
    /// [`CheckedSemanticGraphView::to_owned_wire`], and callers that need
    /// resolved identities can use [`Self::resolved_graph`]. Use
    /// [`CheckedSemanticGraphView::nodes`] and [`CheckedSemanticGraphView::node`]
    /// to inspect its borrowed node views.
    pub fn graph(&self) -> CheckedSemanticGraphView<'_> {
        CheckedSemanticGraphView {
            graph: &self.wire.semantic_graph,
        }
    }

    fn slot_view(&self) -> &SlotView {
        self.slot_view.get_or_init(|| {
            let graph = &self.wire.semantic_graph;
            let nodes = &graph.nodes;
            let mut positions: Vec<usize> = (0..nodes.len())
                .filter(|&position| {
                    node_index::holds_slot(&wire_identity(
                        &nodes[position].node_id,
                        &graph.operand_rows[position],
                    ))
                })
                .collect();
            positions.sort_unstable_by(|left, right| {
                wire_identity(&nodes[*left].node_id, &graph.operand_rows[*left])
                    .cmp(&wire_identity(
                        &nodes[*right].node_id,
                        &graph.operand_rows[*right],
                    ))
                    .then(left.cmp(right))
            });
            let requirement_items = requirement_records::retain_rows(
                self.wire.requirement_items.as_deref(),
                &self.wire.semantic_graph.nodes,
                &self.kinds,
                &self.wire.semantic_graph.operand_rows,
                &self.node_index,
            );
            let path_condition_frames = requirement_records::retain_frames(
                self.wire.path_condition_frames.as_deref(),
                &self.wire.semantic_graph.nodes,
                &self.wire.semantic_graph.operand_rows,
                &self.node_index,
            );
            let value_validity_record_index = requirement_records::owner_index(&requirement_items);
            SlotView {
                positions,
                requirement_items,
                path_condition_frames,
                value_validity_record_index,
            }
        })
    }

    /// The graph position of `id` by the retained node index.
    fn node_position(&self, id: &CheckedNodeId) -> Option<usize> {
        self.node_index.node(&self.wire.semantic_graph.nodes, id)
    }

    /// Finds the canonical local handle for an identity using the caller's
    /// bounded comparison. The callback receives the borrowed candidate row and
    /// must charge before inspecting it; its typed error is returned unchanged.
    /// Handles are scoped to this retained index, shared by package clones,
    /// and distinct across independent admissions.
    #[implements("FR-038-AC-684")]
    pub fn find_handle_using<E>(
        &self,
        compare_at: impl FnMut(&CheckedNodeId) -> Result<std::cmp::Ordering, E>,
    ) -> Result<Option<NodeHandle>, E> {
        self.node_index.handle_using(
            |position| &self.wire.semantic_graph.nodes[position].node_id,
            compare_at,
        )
    }

    /// The graph positions of the nodes in ascending node-id order.
    pub(in crate::checked_package) fn node_positions_ascending(
        &self,
    ) -> impl Iterator<Item = usize> + '_ {
        self.node_index.node_positions()
    }

    /// The graph's node identities in ascending order.
    pub(in crate::checked_package) fn node_ids_ascending(
        &self,
    ) -> impl Iterator<Item = &CheckedNodeId> {
        self.node_index.node_ids(&self.wire.semantic_graph.nodes)
    }

    /// The source-map position of one occurrence by the retained source index.
    pub(in crate::checked_package) fn source_position(
        &self,
        id: &CheckedNodeId,
        role: &CheckedOccurrenceRole,
        ordinal: u64,
    ) -> Option<usize> {
        self.source_index
            .source(&self.wire.source_map, id, role, ordinal)
    }

    /// The typed body of the node at `position`.
    pub(in crate::checked_package) fn term_at(&self, position: usize) -> Option<&CheckedTerm> {
        self.wire
            .semantic_graph
            .nodes
            .get(position)
            .map(|node| &node.body)
    }

    /// The graph position of `id`: a resolved index-form ID by the retained
    /// index, or a node ID as `graph()` shows it, operand slots included, when
    /// exactly one node has those bytes. Equal bytes name different nodes
    /// when their rows differ, so such an ID names none.
    fn position_of(&self, id: &CheckedNodeId) -> Option<usize> {
        if node_index::holds_slot(id) {
            let view = self.slot_view();
            let graph = &self.wire.semantic_graph;
            let first = view.positions.partition_point(|&position| {
                wire_identity(
                    &graph.nodes[position].node_id,
                    &graph.operand_rows[position],
                )
                .as_ref()
                    < id
            });
            let found = view.positions.get(first).filter(|&&position| {
                wire_identity(
                    &graph.nodes[position].node_id,
                    &graph.operand_rows[position],
                )
                .as_ref()
                    == id
            })?;
            // Equal bytes in two nodes name none: the rows tell them apart.
            let unique = view.positions.get(first + 1).is_none_or(|&next| {
                wire_identity(&graph.nodes[next].node_id, &graph.operand_rows[next]).as_ref() != id
            });
            return unique.then_some(*found);
        }
        if id
            .path
            .iter()
            .any(|segment| matches!(segment, CheckedNodePathSegment::Dependency { .. }))
        {
            // An importing document names this package's graph positions as
            // dependency positions of this package; a position of another
            // package names no node here.
            if id.path.iter().any(|segment| {
                matches!(
                    segment,
                    CheckedNodePathSegment::Dependency { package, .. }
                        if package.as_ref() != self.name()
                )
            }) {
                return None;
            }
            let key = ForeignNodeKey::new(id, self.name());
            return self
                .node_index
                .node_probe(&self.wire.semantic_graph.nodes, &key);
        }
        self.node_position(id)
    }

    /// The graph with every node-held operand resolved to the index segment of
    /// the node it names, the form the reader checks and the typed views
    /// borrow from. Its `operand_rows` are the wire's.
    pub fn resolved_graph(&self) -> &CheckedSemanticGraphV2 {
        &self.wire.semantic_graph
    }

    /// The graph node's document-independent structural key. Operand keys
    /// share storage, regardless of the wire indices chosen by this document.
    pub fn structural_key_at(&self, index: usize) -> Option<&CheckedNodeId> {
        self.structural_keys.get(index).map(std::sync::Arc::as_ref)
    }

    /// The retained structural keys in graph order, borrowed without copying
    /// keys or shared handles. A node-held resolver can use this slice with
    /// [`HeldIn::NodeKey`] and the holding node's operand row.
    #[implements("FR-038-AC-674")]
    pub fn structural_keys(&self) -> &[Arc<CheckedNodeId>] {
        &self.structural_keys
    }

    /// The ID of the graph node at `position` as a document-held ID, the form
    /// a request, report or sidecar row names a node by: each operand is the
    /// index segment of the node it names rather than a slot of the node's row.
    pub fn document_held_id(&self, position: usize) -> Option<&CheckedNodeId> {
        self.wire
            .semantic_graph
            .nodes
            .get(position)
            .map(|node| &node.node_id)
    }

    /// The structural key of a node-held ID written in the node at graph
    /// `holder`, as `graph()` shows it: each operand slot is read through the
    /// holder's operand row, each index segment against the graph. `None` when
    /// a slot or index names no node, or `holder` is past the graph.
    ///
    /// This is [`resolve_held_id`] with [`HeldIn::NodeKey`] over the holder's
    /// operand row and the structural keys; a dependency position is kept.
    #[implements("FR-038-AC-661")]
    pub fn resolve_node_held(&self, holder: usize, id: &CheckedNodeId) -> Option<CheckedNodeId> {
        let row = self.wire.semantic_graph.operand_rows.get(holder)?;
        resolve_held_id(
            id,
            HeldIn::NodeKey {
                row,
                keys: &self.structural_keys,
            },
        )
        .ok()
    }

    /// Resolve an ID written by this package against this package's graph.
    /// The ID's `package` names its owner and does not select the graph.
    pub fn structural_key(&self, id: &CheckedNodeId) -> Option<&CheckedNodeId> {
        self.structural_key_at(self.position_of(id)?)
    }

    /// Each graph node's decoded family and form, in graph order.
    pub fn node_kinds(&self) -> &[CheckedNodeKind] {
        &self.kinds
    }

    /// The retained admitted family and form of one graph node by its ID.
    /// Returns `None` for an ID absent from this package.
    pub fn node_kind(&self, id: &CheckedNodeId) -> Option<CheckedNodeKind> {
        self.kinds.get(self.position_of(id)?).copied()
    }

    /// The typed body of an admitted node.
    pub fn term(&self, id: &CheckedNodeId) -> Option<&CheckedTerm> {
        self.term_at(self.position_of(id)?)
    }

    /// The exact source map.
    pub fn source_map(&self) -> &[CheckedSourceMapEntry] {
        &self.wire.source_map
    }

    /// Source regions of canonical refinement step rows, when steps exist.
    pub fn refinement_step_rows(&self) -> Option<&[CheckedRefinementStepRowRegion]> {
        self.wire.refinement_step_rows.as_deref()
    }

    /// Admitted checked-term sidecar, absent when the producer supplied none.
    pub fn checked_term_data(&self) -> Option<&CheckedTermDataV2> {
        self.wire.checked_term_data.as_ref()
    }

    /// Requirement records in the checked package's request order.
    pub fn requirement_items(&self) -> &[RequirementItemRow] {
        &self.slot_view().requirement_items
    }

    /// The admitted shared parent-linked path-condition frame table.
    pub fn path_condition_frames(&self) -> &[PathConditionFrame] {
        &self.slot_view().path_condition_frames
    }

    /// A borrowed outermost-first path-condition view for one admitted record.
    pub fn path_condition(&self, record: &ValueValidityRecord) -> PathConditionView<'_> {
        PathConditionView::new(
            &self.slot_view().path_condition_frames,
            record.path_condition_frame,
        )
    }

    /// Indices of this function's value-validity records in package order.
    pub fn value_validity_records_of(&self, owner: &CheckedNodeId) -> &[usize] {
        let slot_view = self.slot_view();
        slot_view
            .value_validity_record_index
            .binary_search_by(|(candidate, _)| candidate.cmp(owner))
            .ok()
            .map_or(&[], |position| {
                slot_view.value_validity_record_index[position].1.as_slice()
            })
    }

    /// Admitted temporal clock rows, keyed by exact clause or compensation ID.
    pub fn temporal_bindings(&self) -> Option<&[TemporalBinding]> {
        self.wire.temporal_bindings.as_deref()
    }

    /// Borrow exact admitted temporal-clause occurrence names.
    pub fn temporal_clause_names(&self) -> Option<&[TemporalClauseName]> {
        self.wire.temporal_clause_names.as_deref()
    }

    /// Borrow the exact admitted names of claim-bearing declarations.
    pub fn claim_names(&self) -> Option<&[ClaimNameRow]> {
        self.wire.claim_names.as_deref()
    }

    /// The admitted row naming the declaration whose qualified path is
    /// `path`, matched segment by segment and byte for byte.
    ///
    /// The row is that of the one declaration carrying the path: its row on the
    /// declaration's own node, the node whose declaration set (the
    /// `declaration_region`s of its rows) is the smallest of those the path's
    /// rows name, of least occurrence key whose role is `claim`, or else its
    /// least row there.
    pub fn claim_name_for_path<S: AsRef<str>>(&self, path: &[S]) -> Option<&ClaimNameRow> {
        let rows = self.claim_names()?;
        let carries = |row: &ClaimNameRow| {
            row.qualified_name.len() == path.len()
                && row
                    .qualified_name
                    .iter()
                    .zip(path)
                    .all(|(segment, wanted)| segment.as_ref() == wanted.as_ref())
        };
        let declarations = |node: &CheckedNodeId| {
            let mut regions: Vec<_> = rows
                .iter()
                .filter(|row| &row.declaration == node)
                .map(|row| {
                    (
                        &row.declaration_region.source,
                        row.declaration_region.start,
                        row.declaration_region.end,
                    )
                })
                .collect();
            regions.sort_unstable();
            regions.dedup();
            regions.len()
        };
        let own = rows
            .iter()
            .filter(|row| carries(row))
            .map(|row| &row.declaration)
            .min_by_key(|node| declarations(node))?;
        // The row is the declaration's own: structurally equal declarations
        // share one node, so only a row that carries the path counts.
        let on_own = || {
            rows.iter()
                .filter(|row| &row.declaration == own && carries(row))
        };
        on_own()
            .find(|row| row.occurrence.role == CheckedOccurrenceRole::Claim)
            .or_else(|| on_own().next())
    }

    /// Admitted selected operation effects, absent when the producer supplied no carrier.
    pub fn operation_effects(
        &self,
    ) -> Option<impl ExactSizeIterator<Item = CheckedOperationEffectRef<'_>>> {
        self.wire
            .operation_effects
            .as_ref()
            .map(|rows| rows.iter().map(CheckedOperationEffectRef::admitted))
    }

    /// Admitted producer operation-effect rows for borrowed typed re-encoding.
    ///
    /// Absence means the optional carrier was omitted; a present slice preserves
    /// the selected row order and all admitted effect data.
    pub fn operation_effect_rows(&self) -> Option<&[CheckedOperationEffectRow]> {
        self.wire.operation_effects.as_deref()
    }

    /// The reported capabilities.
    pub fn capability_report(&self) -> &[CheckedCapability] {
        &self.wire.capability_report
    }

    /// The typed diagnostics.
    pub fn diagnostics(&self) -> &CheckedDiagnosticsV2 {
        &self.wire.diagnostics
    }
}

/// Checks the contract version and nonempty package name.
fn check_package_header(
    wire: &RawCheckedPackageWireV2,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    if PackageWireTag::from_wire(&wire.contract_version) != Some(PackageWireTag::ContractVersion) {
        return Err(ValidationFailure::unknown_contract_version(
            &wire.contract_version,
        ));
    }
    if !is_nonempty(&wire.name) {
        let path = stage_storage::Path::root().key("name");
        return Err(stage_storage::refuse(
            cx,
            &stage_storage::Site::new(PackageReadStage::WireChecks, 0, "wire", path),
            stage_storage::Refusal::new(CheckedPackageRefusalCode::MalformedWire, path),
        ));
    }
    Ok(())
}

struct ValidatedPackage {
    kinds: Vec<CheckedNodeKind>,
    schedulability_claim_index: Vec<(usize, usize, usize)>,
    monitor_plan_index: Vec<monitor_plan::Plan>,
    terms: Vec<CheckedTerm>,
    models: RetainedModels,
    selected_documents: Vec<Arc<filament_canonical::Document>>,
    lowering_facts: Vec<lower::LoweringNodeFacts>,
    structural_keys: Vec<std::sync::Arc<CheckedNodeId>>,
    use_locations: use_locations::Retained,
    protocol_requirement_joins: Vec<protocol_requirement_occurrences::RowJoins>,
}

struct ValidatedGraph<'w> {
    imported_sources: Vec<state::ImportedSource>,
    /// The graph's node-ID table, built once by the graph stage and joined by
    /// every later per-row stage.
    index: GraphIndex<'w>,
    kinds: Vec<CheckedNodeKind>,
    schedulability_claim_index: Vec<(usize, usize, usize)>,
    monitor_plan_index: Vec<monitor_plan::Plan>,
    terms: Vec<CheckedTerm>,
    declarations: DeclarationIndex,
    lowering_facts: Vec<lower::LoweringNodeFacts>,
    /// The source-map check's reserved table, when a graph phase already needs it.
    source_map_index: Option<source_map::ValidatedSources<'w>>,
    /// Result of the one admitted declaration-set/own-node resolver, by row.
    own_claim_rows: stage_storage::ScratchVec<bool>,
}

struct ValidationArgs<'a> {
    catalog: &'a operation_catalog::OperationCatalog,
    wire: &'a RawCheckedPackageWireV2,
    bodies: &'a [CheckedJson],
    document: &'a filament_canonical::Document,
    limits: CheckedPackageReadLimits,
    evidence: &'a CheckedPackageEvidence,
    budget: &'a mut ReadContext<'_>,
    opaque_law_definitions: bool,
    allow_unselected_law_definitions: bool,
}

#[implements("FR-038-AC-657", "FR-038-AC-612", "FR-038-AC-663")]
#[implements("FR-038-AC-677", "FSpec-FR-322-AC-665")]
#[implements("FSpec-FR-341-AC-26")]
#[implements("FR-038-AC-656")]
fn validate(args: ValidationArgs<'_>) -> Result<ValidatedPackage, ValidationFailure> {
    let ValidationArgs {
        catalog,
        wire,
        bodies,
        document,
        limits,
        evidence,
        budget,
        opaque_law_definitions,
        allow_unselected_law_definitions,
    } = args;
    check_package_header(wire, budget)?;
    temporal_intervals::check_shape(wire, budget)?;
    type_invariants::check_shape(wire, budget)?;
    // The body grammar is strict wire validation: a body outside it refuses
    // here, before any identity is recomputed (FR-038-AC-116).
    let flat_kinds = flat_wire::check(wire, bodies, budget)?;
    if let Some(data) = wire.checked_term_data.as_ref() {
        clause_populations::shape(data, budget)?;
        let bounds = budget.bounds().clone();
        let storage = budget.storage().clone();
        use_locations::shape(
            data.use_locations.as_deref().unwrap_or_default(),
            &bounds,
            &storage,
        )?;
    }
    let structural_keys = node_index::check(document, wire, evidence, budget)?;
    flat_wire::check_interval_bounds(wire, &flat_kinds, budget)?;
    let flat_bytes = filament_exact::length_amount(
        flat_kinds
            .capacity()
            .saturating_mul(std::mem::size_of::<CheckedNodeKind>()),
    );
    drop(flat_kinds);
    read_charge::ReadStorage::release(budget, flat_bytes);
    let bounds = budget.bounds().clone();
    let storage = budget.storage().clone();
    budget.attach_bodies(bodies, &wire.semantic_graph.operand_rows);
    let LockAdmission {
        models,
        documents,
        dependencies,
    } = validate_lock(wire, evidence, budget, limits.bytes)?;
    let ValidatedGraph {
        imported_sources,
        index: graph_index,
        kinds,
        schedulability_claim_index,
        monitor_plan_index,
        terms,
        declarations,
        lowering_facts,
        source_map_index,
        own_claim_rows,
    } = validate_graph(
        catalog,
        wire,
        bodies,
        limits,
        budget,
        &models,
        &dependencies,
        evidence,
        &structural_keys,
        opaque_law_definitions,
        allow_unselected_law_definitions,
    )?;
    let source_map_index = match source_map_index {
        Some(index) => index,
        None => validate_source_map_entries(
            wire.semantic_graph
                .nodes
                .iter()
                .map(|node| (&node.node_id, node.occurrences.as_slice())),
            &wire.source_map,
            &wire.lock.sources,
            limits,
            budget,
        )?,
    };
    budget.with_validation_scratch(|cx| identity::validate_equivalence_occurrences(wire, &kinds, cx))?;
    budget.with_validation_scratch(|cx| {
        state::validate_imported_sources(
            &wire.semantic_graph.nodes,
            &wire.source_map,
            &source_map_index,
            &imported_sources,
            wire.checked_term_data.as_ref().map_or(&[], |data| {
                data.use_locations.as_deref().unwrap_or_default()
            }),
            &graph_index,
            cx,
        )
    })?;
    budget.with_validation_scratch(|cx| extension::validate_source_regions(wire, &kinds, cx))?;
    budget.with_validation_scratch(|cx| {
        temporal_intervals::validate_maps(wire, &kinds, &terms, &graph_index, cx)
    })?;
    budget.with_validation_scratch(|cx| validate_capabilities(wire, evidence, cx))?;

    budget.with_validation_scratch(|cx| validate_diagnostics(wire, limits, cx))?;
    let models = RetainedModels::build(declarations, models, &mut Budget::node(budget, 0))?;
    budget.with_validation_scratch(|cx| {
        operation_effects::validate(
            wire.operation_effects.as_deref(),
            wire,
            &kinds,
            &terms,
            &models,
            cx,
        )
    })?;
    // Runs before `checked_term_data` validation (FR-322 check order).
    // Candidates whose receiver is outside the table's family are skipped here
    // and refused by dispatch validation.
    budget.with_validation_scratch(|cx| {
        operation_bodies::validate(
            wire.operation_bodies.as_deref(),
            wire,
            &kinds,
            &terms,
            &models,
            cx,
        )
    })?;
    budget.with_validation_scratch(|cx| {
        probabilistic_join::validate(wire, &kinds, &terms, &models, &structural_keys, cx)
    })?;
    budget.with_validation_scratch(|cx| {
        requirement_records::validate(
            wire.requirement_items.as_deref(),
            wire.path_condition_frames.as_deref(),
            &wire.semantic_graph.nodes,
            &kinds,
            &terms,
            &graph_index,
            &structural_keys,
            &wire.semantic_graph.operand_rows,
            &wire.source_map,
            evidence,
            cx,
        )
    })?;
    budget.with_validation_scratch(|cx| {
        clause_populations::validate(
            wire,
            &kinds,
            &terms,
            &graph_index,
            &structural_keys,
            &models,
            &own_claim_rows,
            cx,
        )
    })?;
    let use_indexes = use_locations::AdmissionIndexes {
        graph: &graph_index,
        sources: &source_map_index,
    };
    let use_locations = if let Some(data) = wire.checked_term_data.as_ref() {
        dispatch_projection::validate_checked_term_data(
            data,
            wire,
            &kinds,
            &terms,
            &models,
            &structural_keys,
            use_indexes,
            &own_claim_rows,
            &imported_sources,
            budget,
            &bounds,
            &storage,
        )?
    } else {
        budget.with_validation_scratch(|cx| require_probabilistic_sidecar(&kinds, cx))?;
        budget.with_validation_scratch(|cx| body_locations::validate(wire, &kinds, &terms, &[], cx))?;
        use_locations::validate(
            use_locations::ValidationInput {
                wire,
                kinds: &kinds,
                terms: &terms,
                rows: &[],
                keys: &structural_keys,
                indexes: use_indexes,
                own_claim_rows: &own_claim_rows,
                imported: &imported_sources,
            },
            &bounds,
            &storage,
        )?
    };
    budget.with_validation_scratch(|cx| {
        type_invariants::validate(
            wire,
            &graph_index,
            catalog,
            &kinds,
            &terms,
            &models,
            &documents,
            cx,
        )
    })?;
    let protocol_requirement_joins = protocol_requirement_occurrences::admit(
        wire,
        &kinds,
        &terms,
        &graph_index,
        &structural_keys,
        &source_map_index,
        budget,
    )?;
    drop(source_map_index);
    drop(graph_index);
    drop(own_claim_rows);
    state::release_imported_sources(imported_sources, budget);
    budget.with_validation_scratch(|cx| models.charge_selected_owner_visits(cx))?;
    Ok(ValidatedPackage {
        kinds,
        schedulability_claim_index,
        monitor_plan_index,
        terms,
        models,
        selected_documents: documents,
        lowering_facts,
        structural_keys,
        use_locations,
        protocol_requirement_joins,
    })
}

/// A probabilistic claim cannot silently lose its required sidecar rows.
fn require_probabilistic_sidecar(
    kinds: &[CheckedNodeKind],
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    if !kinds.contains(&CheckedNodeKind::Claim(ClaimForm::ProbabilisticClaim)) {
        return Ok(());
    }
    let path = stage_storage::Path::root().key("checked_term_data");
    Err(stage_storage::refuse(
        cx,
        &stage_storage::Site::new(
            PackageReadStage::CheckedTermData,
            0,
            "checked_term_data",
            path,
        ),
        stage_storage::Refusal::new(CheckedPackageRefusalCode::InvalidPackage, path)
            .because(CheckedPackageRefusalCause::InvalidValue),
    ))
}

/// What the lock stage admits: each selected domain package's declarations,
/// in lock order, and each selected dependency's supplied package.
struct LockAdmission<'a> {
    models: Vec<DomainModel>,
    documents: Vec<Arc<filament_canonical::Document>>,
    dependencies: SuppliedDependencies<'a>,
}

/// Checks the lock and returns what it admits.
fn validate_lock<'a>(
    wire: &'a RawCheckedPackageWireV2,
    evidence: &'a CheckedPackageEvidence,
    cx: &mut ReadContext,
    bytes: u64,
) -> Result<LockAdmission<'a>, ValidationFailure> {
    let lock = &wire.lock;
    if lock.sources.is_empty() {
        return Err(refuse(
            CheckedPackageRefusalCode::MalformedWire,
            member_pointer(&["lock", "sources"]),
        ));
    }
    for (index, source) in lock.sources.iter().enumerate() {
        validate_locked_source(source, &|| {
            member_pointer(&["lock", "sources"]).index(index)
        })?;
    }
    validate_definition_ref(&lock.edition.definition, &|| {
        member_pointer(&["lock", "edition", "definition"])
    })?;
    for (index, selection) in lock.profile_selections.iter().enumerate() {
        validate_definition_ref(&selection.definition, &|| {
            member_pointer(&["lock", "profile_selections"])
                .index(index)
                .key("definition")
        })?;
    }
    validate_dependency_selections(&lock.dependency_selections, cx)?;
    validate_refinement_internals(lock.refinement_internals.as_deref(), cx)?;
    validate_dependency_clock_selections(
        lock.dependency_clock_selections.as_deref(),
        wire.temporal_bindings.as_deref(),
        cx,
    )?;
    for (index, definition) in lock.definition_selections.iter().enumerate() {
        validate_definition_ref(definition, &|| {
            member_pointer(&["lock", "definition_selections"]).index(index)
        })?;
    }
    let roots = selected_model_roots(&wire.semantic_graph.nodes, cx)?;
    let unit_refs = if roots.is_empty() {
        no_unit_refs(cx)?
    } else {
        let terms = identity::duration_terms(&wire.semantic_graph.nodes, cx)?;
        checked_unit_refs(&wire.semantic_graph.nodes, &terms, cx)?
    };
    let (mut models, documents) =
        validate_domain_packages(&roots, &wire.name, evidence, cx, bytes, &unit_refs)?;
    resolve_model_durations(&unit_refs, &mut models, &wire.semantic_graph.nodes, cx)?;
    // Implements: FR-322. Every selected dependency's admitted package is supplied and
    // binds to its entry, before any `dependency_reference` is read.
    let dependencies = admit_dependencies(&lock.dependency_selections, evidence, cx)?;
    check_derived_closure(
        &wire.name,
        &lock.dependency_selections,
        &dependencies.packages(cx)?,
        stage_storage::Path::root(),
        cx,
    )?;
    validate_required_features(&lock.required_features, cx)?;
    validate_definition_ref(&wire.diagnostics.catalog, &|| {
        member_pointer(&["diagnostics", "catalog"])
    })?;
    // IR-628: the last act of the lock stage. Every row's step 1 has admitted,
    // so a step 1 refusal at any row outranks a table charge at an earlier one;
    // the tables precede the graph stage, so an exhausted limit outranks a
    // graph refusal.
    build_field_tables(&mut models, cx)?;
    Ok(LockAdmission {
        models,
        documents,
        dependencies,
    })
}

/// Admits the document supplied under each selected domain package identity
/// (FR-322 "Model-owned members" step 1) and returns its declarations, in
/// ascending identity order. Each document is charged to `cx` at its
/// root's owner (`/semantic_graph/nodes/<i>/owner`), and an exhausted `work`
/// limit is `incomplete` there.
fn validate_domain_packages(
    roots: &[(&str, usize)],
    checked_package: &str,
    evidence: &CheckedPackageEvidence,
    cx: &mut ReadContext,
    bytes: u64,
    unit_refs: &UnitRefs,
) -> Result<(Vec<DomainModel>, Vec<Arc<filament_canonical::Document>>), ValidationFailure> {
    let row = |root: usize| node_pointer(root).key("owner");
    let at = |root: usize, member: &str| row(root).key(member);
    let site = stage_storage::Site::new(
        PackageReadStage::ModelDocument,
        0,
        "model_documents",
        stage_storage::Path::root()
            .key("semantic_graph")
            .key("nodes"),
    );
    let mut models = stage_storage::vec(cx, &site, roots.len())?;
    let mut documents = stage_storage::vec(cx, &site, roots.len())?;
    for (position, (identity, root)) in roots.iter().enumerate() {
        let root = *root;
        let selected = {
            let mut budget =
                Budget::new(cx, root, bytes).at(PackageReadStage::ModelDocument, position);
            admit_selection(identity, checked_package, evidence, &mut budget, unit_refs)
        };
        let selected = selected.map_err(|failure| {
            match failure {
                SelectionFailure::Limit(failure) => failure,
                SelectionFailure::InexactNumber {
                    document_pointer,
                    cause,
                } => ValidationFailure::refused_number_in_document(
                    at(root, "identity"),
                    document_pointer,
                    cause,
                ),
                SelectionFailure::Refused(refused) => {
                    let model_members::SelectionRefusal {
                        refusal,
                        member,
                        declaration_identity,
                        declaration_origin,
                        declaration_path,
                        document_pointer,
                    } = *refused;
                    // Intake metadata is private. Its owning lifetime ends at
                    // this projection; none is attached to the public refusal.
                    drop((declaration_identity, declaration_origin, declaration_path));
                    if let Some(document_pointer) = document_pointer {
                        let path = stage_storage::Path::root()
                            .key("semantic_graph")
                            .key("nodes")
                            .index(root)
                            .key("owner");
                        let path = member.map_or(path, |member| path.key(member));
                        let site = stage_storage::Site::new(
                            PackageReadStage::ModelDocument,
                            position,
                            "model_documents",
                            path,
                        );
                        stage_storage::refuse(
                            cx,
                            &site,
                            stage_storage::Refusal::new(refusal.code, path)
                                .because(refusal.cause)
                                .in_document(stage_storage::Position::Recorded(&document_pointer)),
                        )
                    } else {
                        let path = stage_storage::Path::root()
                            .key("semantic_graph")
                            .key("nodes")
                            .index(root)
                            .key("owner");
                        let path = member.map_or(path, |member| path.key(member));
                        stage_storage::refuse(
                            cx,
                            &stage_storage::Site::new(
                                PackageReadStage::ModelDocument,
                                position,
                                "model_documents",
                                path,
                            ),
                            stage_storage::Refusal::new(refusal.code, path).because(refusal.cause),
                        )
                    }
                }
            }
        })?;
        let (model, document) = selected;
        models.push(model);
        documents.push(document);
    }
    Ok((cx.retained(models), cx.retained(documents)))
}

/// [`validate_node_id_charged`] under the read's own context, at the graph
/// node `position`.
fn validate_node_id(
    id: &CheckedNodeId,
    at: impl FnOnce() -> JsonPointer,
    position: usize,
    cx: &mut ReadContext<'_>,
) -> Result<(), ValidationFailure> {
    validate_node_id_charged(
        id,
        at,
        cx,
        read_charge::Site::new(PackageReadStage::Graph, position, "node_id"),
    )
}

/// Whether a structural node identity and all nested operand identities are
/// within the wire bounds. The worklist of nested operands is the only
/// allocation, charged at `site`; a plain identity allocates nothing.
fn node_id_is_valid<S: read_charge::ReadStorage + ?Sized>(
    id: &CheckedNodeId,
    budget: &mut S,
    site: read_charge::Site,
) -> Result<bool, ValidationFailure> {
    const MAX_ORDINAL: u64 = 9_007_199_254_740_991;
    let mut pending: stage_storage::ScratchVec<&CheckedNodeId> =
        stage_storage::ScratchVec::default();
    let mut candidate = id;
    loop {
        if !is_nonempty(&candidate.package)
            || candidate.path.is_empty()
            || candidate.ordinal > MAX_ORDINAL
        {
            return Ok(false);
        }
        for segment in &candidate.path {
            if let CheckedNodePathSegment::Node(child) = segment {
                read_charge::push_on(budget, site, &mut pending, child.as_ref())?;
            }
        }
        match pending.pop() {
            Some(next) => candidate = next,
            None => return Ok(true),
        }
    }
}

/// Checks a structural node identity and all nested operand identities. The
/// pointer of a refusal is built only for a defective identity.
fn validate_node_id_charged<S: read_charge::ReadStorage + ?Sized>(
    id: &CheckedNodeId,
    at: impl FnOnce() -> JsonPointer,
    budget: &mut S,
    site: read_charge::Site,
) -> Result<(), ValidationFailure> {
    if node_id_is_valid(id, budget, site)? {
        return Ok(());
    }
    const MAX_ORDINAL: u64 = 9_007_199_254_740_991;
    let mut pending = read_charge::with_capacity_on(budget, site, 1)?;
    pending.push((id, at()));
    while let Some((candidate, pointer)) = pending.pop() {
        if !is_nonempty(&candidate.package) {
            return Err(refuse(
                CheckedPackageRefusalCode::MalformedWire,
                pointer.key("package"),
            ));
        }
        if candidate.path.is_empty() {
            return Err(refuse(
                CheckedPackageRefusalCode::MalformedWire,
                pointer.key("path"),
            ));
        }
        if candidate.ordinal > MAX_ORDINAL {
            return Err(refuse(
                CheckedPackageRefusalCode::MalformedWire,
                pointer.key("ordinal"),
            ));
        }
        for (index, segment) in candidate.path.iter().enumerate().rev() {
            if let CheckedNodePathSegment::Node(child) = segment {
                read_charge::push_on(
                    budget,
                    site,
                    &mut pending,
                    (child.as_ref(), pointer.clone().key("path").index(index)),
                )?;
            }
        }
    }
    Ok(())
}

/// A declared group member keeps its own independently checked path. An
/// anonymous derived member uses that path only when the label has exactly one
/// declared member. With zero or several declarations its path is authored;
/// the ordinary ID shape, uniqueness and reference rules still apply.
fn validate_recursion_group_paths(
    nodes: &[RawSemanticNodeV2],
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    cx.at_node(0, "recursion_groups");
    let count = nodes
        .iter()
        .filter(|node| node.recursion_group.is_some() && node.declaration.is_some())
        .count();
    let mut declarations = cx.vec::<(&str, Option<&CheckedNodeId>)>(count)?;
    declarations.extend(
        nodes
            .iter()
            .filter_map(|node| {
                Some((
                    node.recursion_group.as_deref()?,
                    node.declaration.as_ref().map(|_| &node.node_id)?,
                ))
            })
            .map(|(label, id)| (label, Some(id))),
    );
    declarations.sort_unstable_by_key(|row| row.0);
    declarations.dedup_by(|later, prior| {
        if later.0 == prior.0 {
            prior.1 = None;
            true
        } else {
            false
        }
    });
    for (position, node) in nodes.iter().enumerate() {
        let Some(label) = node.recursion_group.as_deref() else {
            continue;
        };
        if node.declaration.is_some() {
            continue;
        }
        let Some(anchor) = declarations
            .binary_search_by_key(&label, |row| row.0)
            .ok()
            .and_then(|at| declarations[at].1)
        else {
            continue;
        };
        if node.node_id.path != anchor.path {
            let path = stage_storage::Path::root()
                .key("semantic_graph")
                .key("nodes")
                .index(position)
                .key("node_id")
                .key("path");
            return Err(stage_storage::refuse(
                cx,
                &stage_storage::Site::new(
                    PackageReadStage::Graph,
                    position,
                    "recursion_groups",
                    path,
                ),
                stage_storage::Refusal::new(CheckedPackageRefusalCode::InvalidSemanticGraph, path),
            ));
        }
    }
    Ok(())
}

/// Enforces the schema's `DeclarationTagRules` and `DeclarationOccurrenceRule`
/// (FR-208): `declaration` is forbidden on `expression`, `relation`, `state`,
/// `temporal` and `correspondence` nodes (a `component_composition` node is the
/// one `correspondence` exception, FSpec FR-322 "Composition declaration
/// names") and on `value`/`enum_value` nodes;
/// for every other family it is present exactly when the node carries a
/// `declaration`-role occurrence. A `relation`/`population` node that carries a
/// `SourceOwner` is a source-declared population reference and may carry one.
fn validate_declaration(
    kind: CheckedNodeKind,
    owner: Option<&CheckedNodeOwner>,
    occurrences: &[CheckedOccurrence],
    declaration: Option<&CheckedDeclaration>,
    position: usize,
) -> Result<(), ValidationFailure> {
    // A source-declared population reference carries its declaration (FR-364).
    let source_population = kind == CheckedNodeKind::Relation(RelationForm::Population)
        && matches!(owner, Some(CheckedNodeOwner::Source { .. }));
    let forced_absent = declaration_forbidden(kind) && !source_population;
    let required = !forced_absent
        && occurrences
            .iter()
            .any(|occurrence| occurrence.role == CheckedOccurrenceRole::Declaration);
    match (required, declaration) {
        (true, None) => Err(refuse(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            node_pointer(position),
        )),
        (false, Some(_)) => Err(refuse(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            node_pointer(position).key("declaration"),
        )),
        (true, Some(declaration)) => {
            identity::validate_qualified_name(&declaration.qualified_name, &|| {
                node_pointer(position)
                    .key("declaration")
                    .key("qualified_name")
            })
        }
        (false, None) => Ok(()),
    }
}

/// `DeclarationTagRules`: whether a node of this kind may never carry a
/// `declaration`. The rule is stated per family, except `value`/`enum_value`,
/// but every form is listed so a new form is a compile error here until its
/// rule is decided.
#[implements("FR-038-AC-683")]
fn declaration_forbidden(kind: CheckedNodeKind) -> bool {
    use CheckedNodeKind as K;
    match kind {
        K::Extension(_) => false,
        K::TimedModel(form) => form != TimedModelForm::Model,
        K::Probabilistic(_) => true,
        K::Hybrid(HybridForm::Model | HybridForm::Mode) => false,
        K::Hybrid(HybridForm::Transition) => true,
        K::ScalarType(
            ScalarTypeForm::Boolean
            | ScalarTypeForm::Integer
            | ScalarTypeForm::Rational
            | ScalarTypeForm::Decimal
            | ScalarTypeForm::Float32
            | ScalarTypeForm::Float64
            | ScalarTypeForm::Text
            | ScalarTypeForm::String
            | ScalarTypeForm::Bytes
            | ScalarTypeForm::JsonObject
            | ScalarTypeForm::Uuid
            | ScalarTypeForm::Timestamp
            | ScalarTypeForm::Dimension
            | ScalarTypeForm::DimensionEquivalence
            | ScalarTypeForm::Unit
            | ScalarTypeForm::Enum,
        ) => false,
        // FSL FR-094: a compound unit is anonymous and never declares.
        K::ScalarType(
            ScalarTypeForm::CompoundUnit
            | ScalarTypeForm::CarriedQuantity
            | ScalarTypeForm::BoundedQuantity
            | ScalarTypeForm::ClockReference,
        ) => true,
        K::CompositeType(
            CompositeTypeForm::Option
            | CompositeTypeForm::Sequence
            | CompositeTypeForm::Set
            | CompositeTypeForm::Bag
            | CompositeTypeForm::OrderedSet
            | CompositeTypeForm::Map
            | CompositeTypeForm::Record
            | CompositeTypeForm::Tuple
            | CompositeTypeForm::Union
            | CompositeTypeForm::Alias
            | CompositeTypeForm::Reference,
        ) => false,
        K::BoundedDomain(
            BoundedDomainForm::IntegerRange
            | BoundedDomainForm::RationalRange
            | BoundedDomainForm::DecimalRange
            | BoundedDomainForm::FloatRounding
            | BoundedDomainForm::TextBounds
            | BoundedDomainForm::CollectionBounds
            | BoundedDomainForm::ModelPopulation
            | BoundedDomainForm::FiniteTracePopulation,
        ) => false,
        // FSL FR-092: a parameter names its binder's value; it declares no
        // name of its own. FSpec FR-440: a union value carries no
        // `declaration` (its union type node is the source-declared one).
        K::Value(ValueForm::EnumValue | ValueForm::Parameter | ValueForm::UnionValue) => true,
        K::Value(
            ValueForm::Literal
            | ValueForm::CollectionValue
            | ValueForm::MapValue
            | ValueForm::RecordValue
            | ValueForm::TupleValue
            | ValueForm::OptionValue,
        ) => false,
        K::Expression(
            ExpressionForm::Reference
            | ExpressionForm::Call
            | ExpressionForm::Unary
            | ExpressionForm::Binary
            | ExpressionForm::Conditional
            | ExpressionForm::Case
            | ExpressionForm::Let
            | ExpressionForm::Quantify
            | ExpressionForm::Collection
            | ExpressionForm::Conversion
            | ExpressionForm::Query
            | ExpressionForm::PreRead
            | ExpressionForm::PresenceRead
            | ExpressionForm::ValueRead
            | ExpressionForm::Deref
            | ExpressionForm::Reachability
            | ExpressionForm::PlaceReference
            | ExpressionForm::ClockPredicate,
        ) => true,
        K::Function(
            FunctionForm::PureFunction | FunctionForm::Predicate | FunctionForm::RecursiveFunction,
        ) => false,
        K::Model(ModelForm::ModelRoot) => true,
        K::Model(
            ModelForm::ModelImport
            | ModelForm::ObjectType
            | ModelForm::ValueType
            | ModelForm::VariantType
            | ModelForm::TupleValueType
            | ModelForm::RecordValueType
            | ModelForm::EventType
            | ModelForm::StateMachine
            | ModelForm::Process
            | ModelForm::PersistenceInterface
            | ModelForm::Namespace
            | ModelForm::SystemsInterface
            | ModelForm::SystemsPart
            | ModelForm::SystemsPort
            | ModelForm::SystemsConnection
            | ModelForm::SystemsAllocation,
        ) => false,
        K::Relation(RelationForm::Induction) => false,
        K::Relation(
            RelationForm::Relationship
            | RelationForm::Population
            | RelationForm::Membership
            | RelationForm::CausalRelation
            | RelationForm::Refinement,
        ) => true,
        K::State(
            StateForm::StateClause
            | StateForm::Frame
            | StateForm::Transition
            | StateForm::OperationAnchor
            | StateForm::Snapshot,
        ) => true,
        K::Temporal(
            TemporalForm::TemporalClause
            | TemporalForm::Formula
            | TemporalForm::Fairness
            | TemporalForm::Clock
            | TemporalForm::Window
            | TemporalForm::Activation
            | TemporalForm::Deadline
            | TemporalForm::Terminal
            | TemporalForm::MonitorPlan,
        ) => true,
        K::Protocol(
            ProtocolForm::ProtocolReference
            | ProtocolForm::StepRead
            | ProtocolForm::StepIdentityType,
        ) => true,
        K::Protocol(
            ProtocolForm::ProtocolClause
            | ProtocolForm::Role
            | ProtocolForm::Channel
            | ProtocolForm::Queue
            | ProtocolForm::Control
            | ProtocolForm::Obligation
            | ProtocolForm::Compensation,
        ) => false,
        K::Claim(ClaimForm::StateGraph) => true,
        K::Claim(ClaimForm::StepRelation) => false,
        K::Claim(ClaimForm::Schedulability) => true,
        K::Claim(
            ClaimForm::VerificationClaim
            | ClaimForm::AnalysisClaim
            | ClaimForm::Hyperproperty
            | ClaimForm::SynthesisRequest
            | ClaimForm::ProbabilisticClaim
            | ClaimForm::ValueValidity
            | ClaimForm::OperationContract,
        ) => false,
        // FSpec FR-491 "Checked-package node": a composition declares its
        // package-local name; no other correspondence form becomes eligible.
        K::Correspondence(CorrespondenceForm::ComponentComposition) => false,
        K::Correspondence(
            CorrespondenceForm::SourceLocus
            | CorrespondenceForm::ModelCorrespondence
            | CorrespondenceForm::BindingRole
            | CorrespondenceForm::ProfileCorrespondence
            | CorrespondenceForm::AbstractionRelation
            | CorrespondenceForm::ImplementationGuarantee,
        ) => true,
    }
}

/// Decode a validated body directly from the retained package document.
fn decode_admitted_body(
    kind: CheckedNodeKind,
    body: &CheckedJson,
    row: &[CheckedOperandEntry],
    position: usize,
    cx: &mut ReadContext,
) -> Result<CheckedTerm, ValidationFailure> {
    let at = || node_pointer(position).key("body");
    let node_at = || node_pointer(position);
    let node = TermNode::of(body);
    if source_nominal_body(kind, node.get("term").and_then(TermNode::as_str)) {
        let nominal = identity::NominalBody::from_document(node, row, &at, &node_at, cx)?;
        cx.reserve(std::mem::size_of::<identity::NominalBody>())?;
        return Ok(CheckedTerm::NominalBody(Box::new(nominal)));
    }
    let site = read_charge::Site::new(PackageReadStage::Graph, position, kind.tag().as_wire());
    let result = if kind == CheckedNodeKind::State(StateForm::OperationAnchor) {
        node.decode_anchor_in(body.document(), cx, site, row)?
    } else {
        node.decode_in(body.document(), cx, site, row)?
    };
    result.map_err(|_| refuse(CheckedPackageRefusalCode::MalformedWire, at()))
}

/// The nominal body a V1 package's graph node `position` carries, validated
/// as the checked-package reader validates it. The V1 readers hold no read
/// storage account (their other body walks are unmetered), so the read context here
/// has a limit of its own and charges nothing.
fn wire_nominal_body(
    kind: CheckedNodeKind,
    body: &CheckedJson,
    position: usize,
) -> Result<Option<identity::NominalBody>, ValidationFailure> {
    let node = TermNode::of(body);
    if !source_nominal_body(kind, node.get("term").and_then(TermNode::as_str)) {
        return Ok(None);
    }
    // Unmetered on purpose: the V1 readers hold no read-storage account, and
    // the body is bounded by the already-parsed document, as in the other V1
    // body walks.
    identity::NominalBody::from_document(
        node,
        &[],
        &|| node_pointer(position).key("body"),
        &|| node_pointer(position),
        &mut ReadContext::new(u64::MAX),
    )
    .map(Some)
}

#[ix_trace_rs::string_edge]
fn source_nominal_body(kind: CheckedNodeKind, term: Option<&str>) -> bool {
    matches!(
        (kind, term),
        (
            CheckedNodeKind::ScalarType(ScalarTypeForm::Enum),
            Some("enum")
        ) | (
            CheckedNodeKind::ScalarType(ScalarTypeForm::Dimension),
            Some("dimension")
        ) | (
            CheckedNodeKind::ScalarType(ScalarTypeForm::Unit),
            Some("unit")
        ) | (
            CheckedNodeKind::ScalarType(ScalarTypeForm::DimensionEquivalence),
            Some("dimension_equivalence")
        )
    )
}

/// Minimal structural admission for one node body. Most nodes use the closed
/// `SemanticTerm` grammar. Extension nodes use [`extension::read_body`],
/// `state`/`frame` nodes use [`frame::read_frame_body`], and
/// `correspondence`/`abstraction_relation` nodes are scanned for applications
/// by [`abstraction::scan_body`] and read at the abstraction step. The graph
/// loop collects extension clause targets directly. Frame and abstraction bodies report no
/// reference targets to the caller: its entries are joined to the node's
/// `dependencies` by the frame and abstraction steps
/// ([`frame::validate_frame_semantics`],
/// [`abstraction::validate_abstraction`]), never through the generic
/// reference edges `validate_graph` resolves for every other body.
/// `at` is the body's own position, `/semantic_graph/nodes/{n}/body`.
#[implements("FR-377-AC-5")]
#[implements("FSpec-FR-322-AC-668")]
fn validate_body<'a, V: TermSource<'a>>(
    kind: CheckedNodeKind,
    body: V,
    node: V,
    at: &Trail<'a>,
    visit: &mut ReferenceVisitor<'_>,
    ids: Ids<'_, '_>,
    nominal: Option<&identity::NominalBody>,
) -> Result<u64, ValidationFailure> {
    #[cfg(test)]
    lower::BODY_WALKS.with(|walks| walks.set(walks.get() + 1));
    if kind == CheckedNodeKind::CompositeType(CompositeTypeForm::Map) {
        let valid = body.kind() == Some(BodyTerm::Aggregate)
            && body
                .member("members")
                .and_then(TermSource::items)
                .is_some_and(|mut items| {
                    let Some(key) = items.next() else {
                        return false;
                    };
                    let Some(value) = items.next() else {
                        return false;
                    };
                    items.next().is_none()
                        && key.kind() == Some(BodyTerm::Binding)
                        && key.member("name").and_then(TermSource::text) == Some("key")
                        && key
                            .member("value")
                            .is_some_and(|v| v.kind() == Some(BodyTerm::Reference))
                        && value.kind() == Some(BodyTerm::Binding)
                        && value.member("name").and_then(TermSource::text) == Some("value")
                        && value
                            .member("value")
                            .is_some_and(|v| v.kind() == Some(BodyTerm::Reference))
                });
        if !valid {
            return Err(refuse(
                CheckedPackageRefusalCode::MalformedWire,
                at.pointer(),
            ));
        }
    }
    if let Some(nominal) = nominal {
        let mut visit = |id: &CheckedNodeId, site, at: &Trail<'_>| {
            read_charge::charge_node_id_clone(ids.sink, ids.site, id)?;
            visit(id.clone(), site, at, ids.sink, ids.site)
        };
        let site = ReferenceSite {
            member: ReferenceMember::Target,
            is_body_root: false,
        };
        match nominal.kind() {
            identity::NominalBodyKind::Enum { .. } => {}
            identity::NominalBodyKind::Dimension { terms, .. } => {
                for (index, term) in terms.iter().enumerate() {
                    visit(
                        &term.dimension_node_id,
                        site,
                        &at.key("terms").index(index).key("dimension_node_id"),
                    )?;
                }
            }
            identity::NominalBodyKind::Unit {
                dimension_node_id,
                target_unit_node_id,
                ..
            } => {
                visit(dimension_node_id, site, &at.key("dimension_node_id"))?;
                if let Some(target) = target_unit_node_id {
                    visit(target, site, &at.key("target_unit_node_id"))?;
                }
            }
            identity::NominalBodyKind::DimensionEquivalence {
                dimension_node_ids, ..
            } => {
                for (index, operand) in dimension_node_ids.iter().enumerate() {
                    if let identity::CheckedDimensionOperand::Local(id) = operand {
                        visit(id, site, &at.key("dimension_node_ids").index(index))?;
                    }
                }
            }
        }
        return Ok(1 + match nominal.kind() {
            identity::NominalBodyKind::Dimension { terms, .. } => terms.len() as u64,
            identity::NominalBodyKind::DimensionEquivalence { .. } => 2,
            identity::NominalBodyKind::Unit { .. } => 2,
            identity::NominalBodyKind::Enum { members, .. } => members.len() as u64,
        });
    }
    // Governing profiles are canonical material of the eligible root body.
    let temporal_control = body.kind() == Some(BodyTerm::Application)
        && body.operator() == Some(ApplicationOperator::ProtocolControl)
        && matches!(
            (
                kind,
                body.member("operation")
                    .and_then(|operation| operation.member("member"))
                    .and_then(|member| member.member("operator"))
                    .and_then(TermSource::text)
            ),
            (
                CheckedNodeKind::Protocol(ProtocolForm::Compensation),
                Some("compensate")
            ) | (
                CheckedNodeKind::Protocol(ProtocolForm::Control),
                Some("await")
            )
        );
    let profiled_claim_aggregate = body.kind() == Some(BodyTerm::Aggregate)
        && matches!(
            kind,
            CheckedNodeKind::Claim(ClaimForm::Hyperproperty | ClaimForm::ProbabilisticClaim)
        );
    if !profiled_claim_aggregate && !temporal_control && body.member("temporal_profile").is_some() {
        return Err(refuse(
            CheckedPackageRefusalCode::MalformedWire,
            at.pointer(),
        ));
    }
    if kind == CheckedNodeKind::Protocol(ProtocolForm::ProtocolReference)
        && !(body.exact_members(&["term", "target"]) && body.kind() == Some(BodyTerm::Reference))
    {
        return Err(refuse(
            CheckedPackageRefusalCode::MalformedWire,
            at.pointer(),
        ));
    }
    match body_grammar(kind) {
        BodyGrammar::Literal if body.kind() != Some(BodyTerm::Literal) => Err(refuse(
            CheckedPackageRefusalCode::MalformedWire,
            at.pointer(),
        )),
        BodyGrammar::Term if kind == CheckedNodeKind::State(StateForm::OperationAnchor) => {
            execution_point::validate_anchor_body(node, at, visit, ids)
        }
        BodyGrammar::Extension => {
            extension::read_body(node, stage_storage::Position::Trail(*at), ids)
                .map(|body| extension::body_work(&body))
        }
        BodyGrammar::Frame => {
            let count = ["modifies", "creates", "deletes", "deletes_scoped"]
                .into_iter()
                .map(|key| {
                    body.member(key)
                        .and_then(TermSource::items)
                        .map_or(0, |rows| rows.count() as u64)
                })
                .fold(1_u64, u64::saturating_add);
            Ok(count)
        }
        BodyGrammar::AbstractionRelation | BodyGrammar::FlatCorrespondence => {
            abstraction::scan_body(node, at, visit, ids)
        }
        BodyGrammar::ModelCorrespondence => model_correspondence::scan_body(node, at, visit, ids),
        BodyGrammar::Refinement => refinement::validate_body(node, at, visit, ids),
        // `body` is the node's own top-level term, never a nested one, so
        // this is the one call in the module that reports `is_body_root: true`.
        BodyGrammar::Literal
        | BodyGrammar::Term
        | BodyGrammar::TimedModel
        | BodyGrammar::Probabilistic
        | BodyGrammar::Hybrid => validate_term(
            node,
            if temporal_control {
                TermGrammar::V2ControlBody
            } else {
                TermGrammar::V2
            },
            true,
            at,
            visit,
            ids,
        ),
    }
}

/// [`validate_body`] for a body held as a `Value` and no budget: the V1
/// reader's, and the re-walk that finds a reference's pointer.
#[cfg(test)]
fn validate_value_body(
    kind: CheckedNodeKind,
    body: &Value,
    at: &Trail<'_>,
    visit: &mut ReferenceVisitor<'_>,
) -> Result<u64, ValidationFailure> {
    let nominal = if source_nominal_body(kind, body.get("term").and_then(Value::as_str)) {
        Some(identity::NominalBody::from_value(body, at.pointer())?)
    } else {
        None
    };
    super::common::with_unmetered_ids(|ids| {
        validate_body(kind, body, body, at, visit, ids, nominal.as_ref())
    })
}

/// The grammar a node's `body` is validated against (FSpec FR-322
/// `BodyBindingRules`): extension nodes use FR-469's declaration body,
/// `state`/`frame` nodes use the frame reference triple,
/// `correspondence`/`abstraction_relation` nodes use FR-346's flat shape,
/// `value`/`literal` nodes use a single literal, and every other node's body
/// is a `SemanticTerm`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BodyGrammar {
    /// A `value`/`literal` body contains exactly one literal.
    Literal,
    /// The closed extension declaration body.
    Extension,
    /// The closed `SemanticTerm` grammar.
    Term,
    /// The frame body of FR-040.
    Frame,
    /// The abstraction relation body of FR-346.
    AbstractionRelation,
    /// The implementation guarantee and component composition bodies of
    /// FR-038: flat and closed like the abstraction relation body, read by
    /// their own step.
    FlatCorrespondence,
    /// The compact, type-table model correspondence body from FSpec FR-322.
    ModelCorrespondence,
    /// The closed refinement body of FR-375.
    Refinement,
    /// The closed nested hybrid model, mode or transition shape.
    Hybrid,
    /// Closed timed-model bodies.
    TimedModel,
    /// The closed FR-640 probabilistic bodies.
    Probabilistic,
}

/// Every form is listed explicitly,
/// so a new form is a compile error until its grammar is decided.
#[implements("FR-038-AC-683")]
fn body_grammar(kind: CheckedNodeKind) -> BodyGrammar {
    use CheckedNodeKind as K;
    match kind {
        K::Extension(_) => BodyGrammar::Extension,
        K::Hybrid(_) => BodyGrammar::Hybrid,
        K::TimedModel(_) => BodyGrammar::TimedModel,
        K::Probabilistic(_) => BodyGrammar::Probabilistic,
        K::ScalarType(
            ScalarTypeForm::Boolean
            | ScalarTypeForm::Integer
            | ScalarTypeForm::Rational
            | ScalarTypeForm::Decimal
            | ScalarTypeForm::Float32
            | ScalarTypeForm::Float64
            | ScalarTypeForm::Text
            | ScalarTypeForm::String
            | ScalarTypeForm::Bytes
            | ScalarTypeForm::JsonObject
            | ScalarTypeForm::Uuid
            | ScalarTypeForm::Timestamp
            | ScalarTypeForm::Dimension
            | ScalarTypeForm::DimensionEquivalence
            | ScalarTypeForm::Unit
            | ScalarTypeForm::Enum
            | ScalarTypeForm::CompoundUnit
            | ScalarTypeForm::CarriedQuantity
            | ScalarTypeForm::BoundedQuantity
            | ScalarTypeForm::ClockReference,
        ) => BodyGrammar::Term,
        K::CompositeType(
            CompositeTypeForm::Option
            | CompositeTypeForm::Sequence
            | CompositeTypeForm::Set
            | CompositeTypeForm::Bag
            | CompositeTypeForm::OrderedSet
            | CompositeTypeForm::Map
            | CompositeTypeForm::Record
            | CompositeTypeForm::Tuple
            | CompositeTypeForm::Union
            | CompositeTypeForm::Alias
            | CompositeTypeForm::Reference,
        ) => BodyGrammar::Term,
        K::BoundedDomain(
            BoundedDomainForm::IntegerRange
            | BoundedDomainForm::RationalRange
            | BoundedDomainForm::DecimalRange
            | BoundedDomainForm::FloatRounding
            | BoundedDomainForm::TextBounds
            | BoundedDomainForm::CollectionBounds
            | BoundedDomainForm::ModelPopulation
            | BoundedDomainForm::FiniteTracePopulation,
        ) => BodyGrammar::Term,
        K::Value(ValueForm::Literal) => BodyGrammar::Literal,
        K::Value(
            ValueForm::EnumValue
            | ValueForm::CollectionValue
            | ValueForm::MapValue
            | ValueForm::RecordValue
            | ValueForm::TupleValue
            | ValueForm::UnionValue
            | ValueForm::OptionValue
            | ValueForm::Parameter,
        ) => BodyGrammar::Term,
        K::Expression(
            ExpressionForm::Reference
            | ExpressionForm::Call
            | ExpressionForm::Unary
            | ExpressionForm::Binary
            | ExpressionForm::Conditional
            | ExpressionForm::Case
            | ExpressionForm::Let
            | ExpressionForm::Quantify
            | ExpressionForm::Collection
            | ExpressionForm::Conversion
            | ExpressionForm::Query
            | ExpressionForm::PreRead
            | ExpressionForm::PresenceRead
            | ExpressionForm::ValueRead
            | ExpressionForm::Deref
            | ExpressionForm::Reachability
            | ExpressionForm::PlaceReference
            | ExpressionForm::ClockPredicate,
        ) => BodyGrammar::Term,
        K::Function(
            FunctionForm::PureFunction | FunctionForm::Predicate | FunctionForm::RecursiveFunction,
        ) => BodyGrammar::Term,
        K::Model(
            ModelForm::ModelRoot
            | ModelForm::ModelImport
            | ModelForm::ObjectType
            | ModelForm::ValueType
            | ModelForm::VariantType
            | ModelForm::TupleValueType
            | ModelForm::RecordValueType
            | ModelForm::EventType
            | ModelForm::StateMachine
            | ModelForm::Process
            | ModelForm::PersistenceInterface
            | ModelForm::Namespace
            | ModelForm::SystemsInterface
            | ModelForm::SystemsPart
            | ModelForm::SystemsPort
            | ModelForm::SystemsConnection
            | ModelForm::SystemsAllocation,
        ) => BodyGrammar::Term,
        K::Relation(
            RelationForm::Relationship
            | RelationForm::Population
            | RelationForm::Membership
            | RelationForm::CausalRelation
            | RelationForm::Induction,
        ) => BodyGrammar::Term,
        K::Relation(RelationForm::Refinement) => BodyGrammar::Refinement,
        K::State(StateForm::Frame) => BodyGrammar::Frame,
        K::State(
            StateForm::StateClause
            | StateForm::Transition
            | StateForm::OperationAnchor
            | StateForm::Snapshot,
        ) => BodyGrammar::Term,
        K::Temporal(
            TemporalForm::TemporalClause
            | TemporalForm::Formula
            | TemporalForm::Fairness
            | TemporalForm::Clock
            | TemporalForm::Window
            | TemporalForm::Activation
            | TemporalForm::Deadline
            | TemporalForm::Terminal
            | TemporalForm::MonitorPlan,
        ) => BodyGrammar::Term,
        K::Protocol(
            ProtocolForm::ProtocolClause
            | ProtocolForm::ProtocolReference
            | ProtocolForm::StepRead
            | ProtocolForm::StepIdentityType
            | ProtocolForm::Role
            | ProtocolForm::Channel
            | ProtocolForm::Queue
            | ProtocolForm::Control
            | ProtocolForm::Obligation
            | ProtocolForm::Compensation,
        ) => BodyGrammar::Term,
        K::Claim(
            ClaimForm::VerificationClaim
            | ClaimForm::AnalysisClaim
            | ClaimForm::Hyperproperty
            | ClaimForm::SynthesisRequest
            | ClaimForm::StateGraph
            | ClaimForm::StepRelation
            | ClaimForm::Schedulability
            | ClaimForm::ProbabilisticClaim
            | ClaimForm::ValueValidity
            | ClaimForm::OperationContract,
        ) => BodyGrammar::Term,
        K::Correspondence(CorrespondenceForm::AbstractionRelation) => {
            BodyGrammar::AbstractionRelation
        }
        K::Correspondence(
            CorrespondenceForm::ImplementationGuarantee | CorrespondenceForm::ComponentComposition,
        ) => BodyGrammar::FlatCorrespondence,
        K::Correspondence(CorrespondenceForm::ModelCorrespondence) => {
            BodyGrammar::ModelCorrespondence
        }
        K::Correspondence(
            CorrespondenceForm::SourceLocus
            | CorrespondenceForm::BindingRole
            | CorrespondenceForm::ProfileCorrespondence,
        ) => BodyGrammar::Term,
    }
}

/// FR-322's declaration-name refusals, after the nominal checks and before
/// frame and operation checks. Declared paths equal their assigned node paths.
/// Non-protocol declarations share separate unit, dimension and other-type
/// namespaces. A model-owned unit also occupies its package-qualified unit
/// name, so a source unit with the same type reference is ambiguous. The
/// later structural node id is refused. Protocol duplicates run in their own
/// later stage. Names were charged by the preceding graph walk.
#[derive(Clone, Copy)]
enum DeclarationName<'a> {
    Source(&'a [Box<str>]),
    Unit(&'a str, &'a str),
}
impl<'a> DeclarationName<'a> {
    fn part(self, index: usize) -> Option<&'a str> {
        match self {
            Self::Source(parts) => parts.get(index).map(AsRef::as_ref),
            Self::Unit(identity, name) => match index {
                0 => Some(identity),
                1 => Some(name),
                _ => None,
            },
        }
    }
    fn bytes(self) -> impl Iterator<Item = u8> + 'a {
        let mut part = 0;
        let mut offset = 0;
        std::iter::from_fn(move || {
            loop {
                let text = self.part(part)?;
                if let Some(&byte) = text.as_bytes().get(offset) {
                    offset += 1;
                    return Some(byte);
                }
                part += 1;
                offset = 0;
                if self.part(part).is_some() {
                    return Some(b'/');
                }
            }
        })
    }
}
#[ix_trace_rs::string_edge]
#[implements("FR-038-AC-683")]
fn declaration_name<'a>(
    node: &'a RawSemanticNodeV2,
    kind: Option<&CheckedNodeKind>,
) -> Option<(u8, DeclarationName<'a>)> {
    if matches!(kind, Some(CheckedNodeKind::Protocol(_))) {
        return None;
    }
    let namespace = match (node.node_tag.as_ref(), node.semantic_form.as_ref()) {
        ("relation", "induction") => 3,
        ("scalar_type", "dimension") => 0,
        ("scalar_type", "unit") => 1,
        _ => 2,
    };
    let name = match (&node.declaration, &node.owner, namespace) {
        (Some(declaration), _, _) => DeclarationName::Source(&declaration.qualified_name),
        (None, Some(CheckedNodeOwner::Model { identity, node }), 1) => {
            let name = node
                .strip_prefix("ix://")?
                .strip_prefix(identity.as_ref())?
                .strip_prefix("/unit/")?;
            DeclarationName::Unit(identity, name)
        }
        _ => return None,
    };
    Some((namespace, name))
}
fn declaration_name_failure(
    cx: &mut ReadContext,
    position: usize,
    path: stage_storage::Path<'_>,
    code: CheckedPackageRefusalCode,
    cause: CheckedPackageRefusalCause,
    id: &CheckedNodeId,
) -> ValidationFailure {
    let site =
        stage_storage::Site::new(PackageReadStage::Graph, position, "declaration_names", path);
    stage_storage::refuse(
        cx,
        &site,
        stage_storage::Refusal::new(code, path)
            .because(cause)
            .at_node(id),
    )
}
#[implements("FR-038-AC-683")]
fn validate_declaration_names(
    nodes: &[RawSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    let at = |position| {
        stage_storage::Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(position)
    };
    for (&node_id, &position) in index {
        let node = &nodes[position];
        let Some(declaration) = &node.declaration else {
            continue;
        };
        // Induction keys include four role operands; induction::validate
        // checks the declaration name and the complete structural path together.
        if kinds.get(position) == Some(&CheckedNodeKind::Relation(RelationForm::Induction)) {
            continue;
        }
        let declared_prefix_matches = node
            .node_id
            .path
            .iter()
            .zip(&declaration.qualified_name)
            .all(
                |(part, name)| matches!(part, CheckedNodePathSegment::Name(value) if value.as_ref() == name.as_ref()),
            );
        let has_protocol_owner_operand = matches!(
            kinds.get(position),
            Some(CheckedNodeKind::Protocol(ProtocolForm::ProtocolClause))
        ) && node.node_id.path.len()
            == declaration.qualified_name.len() + 1
            && matches!(
                node.node_id.path.last(),
                Some(CheckedNodePathSegment::Index(_) | CheckedNodePathSegment::Node(_))
            );
        let path_matches = declared_prefix_matches
            && (node.node_id.path.len() == declaration.qualified_name.len()
                || has_protocol_owner_operand);
        if !path_matches {
            return Err(declaration_name_failure(
                cx,
                position,
                at(position).key("node_id").key("path"),
                CheckedPackageRefusalCode::InvalidPackage,
                CheckedPackageRefusalCause::DeclarationNominalMismatch,
                node_id,
            ));
        }
    }
    cx.at_node(0, "declaration_names");
    let count = index
        .values()
        .filter(|&&position| declaration_name(&nodes[position], kinds.get(position)).is_some())
        .count();
    let mut holders = cx.vec::<(u8, DeclarationName<'_>)>(count)?;
    for (&node_id, &position) in index {
        let node = &nodes[position];
        let Some((namespace, name)) = declaration_name(node, kinds.get(position)) else {
            continue;
        };
        let insertion = holders.binary_search_by(|(prior_namespace, prior_name)| {
            prior_namespace
                .cmp(&namespace)
                .then_with(|| prior_name.bytes().cmp(name.bytes()))
        });
        match insertion {
            Ok(_) => {
                let path = if node.declaration.is_some() {
                    at(position).key("declaration").key("qualified_name")
                } else {
                    at(position)
                };
                return Err(declaration_name_failure(
                    cx,
                    position,
                    path,
                    CheckedPackageRefusalCode::AmbiguousDeclaration,
                    CheckedPackageRefusalCause::AmbiguousName,
                    node_id,
                ));
            }
            Err(position) => holders.insert(position, (namespace, name)),
        }
    }
    Ok(())
}
/// Which member of a node supplied one graph edge, so a charge on that edge
/// can name the value that carried it.
#[derive(Clone, Copy, Debug)]
enum EdgeSite {
    SemanticType,
    Dependency(usize),
    /// The body reference at this index of the node's recorded references.
    Reference(usize),
}

/// One body reference target and the site that carried it. Its charged pointer
/// is recorded separately during the original body walk.
type BodyReference = (CheckedNodeId, ReferenceSite);

/// Locates the two cause-bearing refusals of strict wire validation at the node
/// whose body it read: a bound outside the interval pattern
/// (`invalid_package`/`invalid-value`, `flat_wire::check_interval_bounds`'s) and a nested `case`
/// application (`ill_typed`/`operator-ineligible`, the flat-wire check's), each
/// with its path already on the bound or the nested `operator`. Every other
/// refusal of a walk is left as it is.
fn with_node_locus(failure: ValidationFailure, node_id: &CheckedNodeId) -> ValidationFailure {
    match failure {
        ValidationFailure::Refused(mut refusal)
            if matches!(
                (refusal.code, refusal.cause),
                (
                    CheckedPackageRefusalCode::InvalidPackage,
                    Some(CheckedPackageRefusalCause::InvalidValue)
                ) | (
                    CheckedPackageRefusalCode::IllTyped,
                    Some(CheckedPackageRefusalCause::OperatorIneligible)
                )
            ) && refusal.locus.is_none() =>
        {
            refusal.building_mut().locus = Some(node_id.clone());
            ValidationFailure::Refused(refusal)
        }
        other => other,
    }
}

/// The pointer of the `reference`-th target a node's body walk reports,
/// found by re-running that same walk and materializing the trail only at
/// that target. The body was admitted by the first walk, so the walk is
/// deterministic and reaches it; the body pointer is the fallback.
/// Checks the graph's fixed version tag.
// Intake: checks the fixed graph version tag.
fn check_graph_version(graph: &RawSemanticGraphV2) -> Result<(), ValidationFailure> {
    if PackageWireTag::from_wire(&graph.graph_version) != Some(PackageWireTag::GraphVersion) {
        return Err(refuse(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            member_pointer(&["semantic_graph", "graph_version"]),
        ));
    }
    Ok(())
}

/// Checks a node's fixed schema version and decodes its tag and form once.
/// A failure names the refusal code and the node member it is about, so a
/// caller that charges its diagnostics builds nothing before paying.
// Intake: checks the fixed schema version and decodes the node tag and form.
#[string_edge]
fn node_kind_or_fault<Body>(
    node: &CheckedSemanticNodeV2<Body>,
) -> Result<CheckedNodeKind, (CheckedPackageRefusalCode, &'static str)> {
    if node.schema_version.as_ref() != GRAPH_V2 {
        return Err((
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            "schema_version",
        ));
    }
    let Some(tag) = CheckedNodeTag::from_wire(&node.node_tag) else {
        return Err((CheckedPackageRefusalCode::UnsupportedNodeTag, "node_tag"));
    };
    CheckedNodeKind::decode(tag, &node.semantic_form).ok_or((
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        "semantic_form",
    ))
}

/// [`node_kind_or_fault`] with the failure built at `at(member)`.
fn decode_node_kind<Body>(
    node: &CheckedSemanticNodeV2<Body>,
    at: impl Fn(&str) -> JsonPointer,
) -> Result<CheckedNodeKind, ValidationFailure> {
    node_kind_or_fault(node).map_err(|(code, member)| refuse(code, at(member)))
}

/// The document form of a retained typed body, for the structural comparison
/// of an imported node against the importer's wire body: the body's canonical
/// encoding, so segments are the forms `TermNode::node_id_in` reads
/// (`{"node":i}`, `{"operand":k}`, `{"package":p,"node":n}`) and
/// `equivalent_values` sees the selected body as it saw the wire body. The
/// encoder and the reader keep heap work stacks, so a deep body does not
/// recurse.
///
/// Every request of the encoder, the byte buffer and the reader is charged to
/// read storage before it is made; no work is charged. A body that cannot be
/// written or read back is a refusal, never a mismatch.
#[ix_trace_rs::implements("FR-038-AC-650")]
fn selected_body_document(
    body: &CheckedTerm,
    position: usize,
    cx: &mut ReadContext,
) -> Result<filament_canonical::Document, ValidationFailure> {
    struct Reserving<'p, 'm> {
        cx: &'p mut ReadContext<'m>,
        site: read_charge::Site,
        denied: bool,
    }
    impl filament_canonical::Reservation for Reserving<'_, '_> {
        fn reserve(&mut self, bytes: usize) -> Result<(), filament_canonical::ReservationDenied> {
            read_charge::ReadStorage::reserve(self.cx, bytes as u128, self.site).map_err(|_| {
                self.denied = true;
                filament_canonical::ReservationDenied
            })
        }
    }
    struct Count(usize);
    impl filament_canonical::Sink for Count {
        fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), filament_canonical::Error> {
            self.0 = self.0.saturating_add(bytes.len());
            Ok(())
        }
    }
    let mut reserving = Reserving {
        cx,
        site: read_charge::Site::new(PackageReadStage::Graph, position, "import_body"),
        denied: false,
    };
    let limits = filament_canonical::Limits::new(u64::MAX);
    let stop = |reserving: &Reserving<'_, '_>| {
        if reserving.denied {
            read_charge::ReadStorage::denial(reserving.cx)
        } else {
            refuse(
                CheckedPackageRefusalCode::MalformedWire,
                node_pointer(position).key("body"),
            )
        }
    };
    let mut count = Count(0);
    if filament_canonical::encode_with_reservation(&mut count, body, limits, &mut reserving)
        .is_err()
    {
        return Err(stop(&reserving));
    }
    if filament_canonical::Reservation::reserve(&mut reserving, count.0).is_err() {
        return Err(stop(&reserving));
    }
    let mut held = Vec::with_capacity(count.0);
    if filament_canonical::encode_with_reservation(&mut held, body, limits, &mut reserving).is_err()
    {
        return Err(stop(&reserving));
    }
    filament_canonical::read_exact_with_reservation(&held, u64::MAX, &mut reserving)
        .map_err(|_| stop(&reserving))
}

/// Compare a selected import's complete content after resolving each graph-
/// local operand in its own document. Both packages may choose different node
/// order and thus different wire index spellings for the same structural key.
fn imported_node_matches<B>(
    importer: &RawSemanticNodeV2,
    selected: &CheckedSemanticNodeV2<B>,
    selected_body: TermNode<'_>,
    importer_keys: &[Arc<CheckedNodeId>],
    selected_keys: &[Arc<CheckedNodeId>],
    importer_row: &[CheckedOperandEntry],
    selected_row: &[CheckedOperandEntry],
    cx: &mut ReadContext,
) -> Result<bool, ValidationFailure> {
    let mut same_id =
        |left: &CheckedNodeId, right: &CheckedNodeId| -> Result<bool, ValidationFailure> {
            Ok(
                match (
                    node_index::resolve_id_charged(left, importer_keys, cx)?,
                    node_index::resolve_id_charged(right, selected_keys, cx)?,
                ) {
                    (Some(left), Some(right)) => cx.compare_ids(&left, &right)?.is_eq(),
                    _ => false,
                },
            )
        };
    if !same_id(&importer.node_id, &selected.node_id)?
        || importer.schema_version != selected.schema_version
        || importer.node_tag != selected.node_tag
        || importer.semantic_form != selected.semantic_form
        || !same_id(&importer.semantic_type, &selected.semantic_type)?
        || importer.dependencies.len() != selected.dependencies.len()
    {
        return Ok(false);
    }
    for (left, right) in importer.dependencies.iter().zip(&selected.dependencies) {
        if !same_id(left, right)? {
            return Ok(false);
        }
    }
    if importer.occurrences != selected.occurrences
        || importer.recursion_group != selected.recursion_group
        || importer.declaration != selected.declaration
        || importer.owner != selected.owner
    {
        return Ok(false);
    }
    match (&importer.owner_model, &selected.owner_model) {
        (Some(left), Some(right)) if !same_id(left, right)? => return Ok(false),
        (None, None) | (Some(_), Some(_)) => {}
        _ => return Ok(false),
    }
    if importer.check_mode != selected.check_mode {
        return Ok(false);
    }
    node_index::equivalent_values(
        TermNode::of(&importer.body),
        selected_body,
        importer_keys,
        selected_keys,
        importer_row,
        selected_row,
        cx,
    )
}

fn structural_key<'a>(
    id: &'a CheckedNodeId,
    index: &GraphIndex<'_>,
    structural_keys: &'a [std::sync::Arc<CheckedNodeId>],
) -> &'a CheckedNodeId {
    index
        .get(id)
        .and_then(|&position| structural_keys.get(position))
        .map_or(id, std::sync::Arc::as_ref)
}

/// Moves the bytes `sink` came to hold since `before` for a node's reference
/// lists into `storage`, the lists' own lease: they are not retained by the
/// package.
fn hold_reference_bytes(
    sink: &mut dyn read_charge::ReadStorage,
    before: u64,
    storage: &mut Option<filament_exact::StorageLease>,
) {
    let added = sink.held().saturating_sub(before);
    if added == 0 {
        return;
    }
    let Some(lease) = sink.take(added) else {
        return;
    };
    match storage {
        Some(held) => held
            .merge(lease)
            .expect("the reference lists share the read's storage owner"),
        None => *storage = Some(lease),
    }
}

// `bodies` is the node-view table: `TermNode::of(&bodies[position])` is the
// body of graph node `position`, read from the retained document with the
// node's operand slots resolved through `wire.semantic_graph.operand_rows`
// (`TermNode::node_id_in`, `TermNode::decode_in`). Imported bodies borrow the
// selected package's original views and its own operand row.
#[allow(unused_variables)]
#[allow(clippy::too_many_arguments)] // the catalog and the node bodies are two inputs of one graph check
#[implements("FR-038-AC-612", "FR-038-AC-663")]
#[implements("FR-038-AC-683")]
#[implements("FR-038-AC-321")]
fn validate_graph<'w>(
    catalog: &operation_catalog::OperationCatalog,
    wire: &'w RawCheckedPackageWireV2,
    bodies: &[CheckedJson],
    limits: CheckedPackageReadLimits,
    cx: &mut ReadContext,
    models: &[DomainModel],
    dependencies: &SuppliedDependencies<'_>,
    evidence: &CheckedPackageEvidence,
    structural_keys: &[std::sync::Arc<CheckedNodeId>],
    opaque_law_definitions: bool,
    allow_unselected_law_definitions: bool,
) -> Result<ValidatedGraph<'w>, ValidationFailure> {
    let graph = &wire.semantic_graph;
    check_graph_version(graph)?;
    if graph.nodes.is_empty() {
        return Err(refuse(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            member_pointer(&["semantic_graph", "nodes"]),
        ));
    }
    let node_count = count(graph.nodes.len());
    if exceeds(node_count, limits.nodes) {
        return Err(ValidationFailure::incomplete(
            CheckedPackageLimit::Nodes,
            limits.nodes,
            node_count,
            Some(node_pointer(
                usize::try_from(limits.nodes).unwrap_or(usize::MAX),
            )),
        ));
    }
    cx.at_node(0, graph_storage::node_form(&graph.nodes[0].node_tag));
    let index = GraphIndex::build(graph.nodes.iter().map(|node| &node.node_id), cx)?
        .with_ranks(structural_keys, cx)?;
    let repeated_id = index.first_repeat();
    let mut kinds = cx.vec(graph.nodes.len())?;
    let mut references: ScratchVec<Vec<BodyReference>> = cx.vec(graph.nodes.len())?;
    let mut reference_paths: ScratchVec<Vec<JsonPointer>> = cx.vec(graph.nodes.len())?;
    // The storage of every node's reference lists and their items, released
    // when the lists drop at the end of graph validation.
    let mut reference_storage: Option<filament_exact::StorageLease> = None;
    let mut body_terms = cx.vec(graph.nodes.len())?;
    let mut terms = cx.vec(graph.nodes.len())?;
    // Each frame node's typed body, read once here and joined by the frame step.
    let frame_nodes = graph
        .nodes
        .iter()
        .filter(|node| {
            CheckedNodeTag::from_wire(&node.node_tag)
                .and_then(|tag| CheckedNodeKind::decode(tag, &node.semantic_form))
                == Some(CheckedNodeKind::State(StateForm::Frame))
        })
        .count();
    let mut frames = cx.vec(frame_nodes)?;
    let mut edges = 0_u64;
    let mut import_index = None;
    for (position, node) in graph.nodes.iter().enumerate() {
        let at = |member: &str| node_pointer(position).key(member);
        cx.at_node(position, graph_storage::node_form(&node.node_tag));
        validate_node_id(&node.node_id, || at("node_id"), position, cx)?;
        let expected_package = match node.owner.as_ref() {
            Some(
                CheckedNodeOwner::ModelRoot { identity } | CheckedNodeOwner::Model { identity, .. },
            ) => identity.as_ref(),
            _ => wire.name.as_ref(),
        };
        if node.node_id.package.as_ref() != expected_package {
            let imported = if node.owner.is_none()
                && node.declaration.is_none()
                && dependencies
                    .selected_package(&node.node_id.package)
                    .is_some()
            {
                if import_index.is_none() {
                    import_index = Some(dependencies.structural_import_index(structural_keys, cx)?);
                }
                match import_index.as_ref().and_then(
                    |lookup: &dependency_references::StructuralImportIndex<'_>| {
                        lookup.lookup(&node.node_id.package, position)
                    },
                ) {
                    Some((selected_position, selected_package)) => {
                        let selected_graph = selected_package.resolved_graph();
                        match selected_graph
                            .nodes
                            .get(selected_position)
                            .zip(selected_graph.operand_rows.get(selected_position))
                        {
                            Some((selected_node, selected_row)) => {
                                // The selected body is retained as a typed term; the
                                // comparison reads its document form, reserved first.
                                let selected_body =
                                    selected_body_document(&selected_node.body, position, cx)?;
                                imported_node_matches(
                                    node,
                                    selected_node,
                                    TermNode::from_ref(selected_body.root()),
                                    structural_keys,
                                    &selected_package.structural_keys,
                                    &wire.semantic_graph.operand_rows[position],
                                    selected_row,
                                    cx,
                                )?
                            }
                            None => false,
                        }
                    }
                    None => false,
                }
            } else {
                false
            };
            if !imported {
                let path = stage_storage::Path::root()
                    .key("semantic_graph")
                    .key("nodes")
                    .index(position)
                    .key("node_id")
                    .key("package");
                return Err(stage_storage::refuse(
                    cx,
                    &stage_storage::Site::new(
                        PackageReadStage::Graph,
                        position,
                        graph_storage::node_form(&node.node_tag),
                        path,
                    ),
                    stage_storage::Refusal::new(
                        CheckedPackageRefusalCode::InvalidSemanticGraph,
                        path,
                    ),
                ));
            }
        }
        // Charge the graph-node visit before checking identity uniqueness so
        // a denied visit cannot proceed to the duplicate-id refusal.
        stage_storage::work(
            cx,
            &stage_storage::Site::new(
                PackageReadStage::Graph,
                position,
                graph_storage::node_form(&node.node_tag),
                stage_storage::Path::root()
                    .key("semantic_graph")
                    .key("nodes")
                    .index(position)
                    .key("node_id"),
            ),
            1,
        )?;
        if repeated_id == Some(position) {
            let path = stage_storage::Path::root()
                .key("semantic_graph")
                .key("nodes")
                .index(position)
                .key("node_id");
            return Err(stage_storage::refuse(
                cx,
                &stage_storage::Site::new(
                    PackageReadStage::Graph,
                    position,
                    graph_storage::node_form(&node.node_tag),
                    path,
                ),
                stage_storage::Refusal::new(CheckedPackageRefusalCode::InvalidSemanticGraph, path),
            ));
        }
        let kind = decode_node_kind(node, at)?;
        if kind == CheckedNodeKind::Relation(RelationForm::Refinement) {
            for (present, member) in [
                (node.recursion_group.is_some(), "recursion_group"),
                (node.declaration.is_some(), "declaration"),
                (node.owner.is_some(), "owner"),
            ] {
                if present {
                    return Err(refuse(CheckedPackageRefusalCode::MalformedWire, at(member)));
                }
            }
        }
        if kind == CheckedNodeKind::Temporal(TemporalForm::MonitorPlan) {
            if node.owner.is_some() {
                return Err(refuse(
                    CheckedPackageRefusalCode::InvalidSemanticGraph,
                    at("owner"),
                ));
            }
            if let Some(i) = node
                .occurrences
                .iter()
                .position(|o| o.role != CheckedOccurrenceRole::Generated)
            {
                return Err(refuse(
                    CheckedPackageRefusalCode::InvalidSourceMap,
                    at("occurrences").index(i),
                ));
            }
        }
        kinds.push(kind);
        validate_declaration(
            kind,
            node.owner.as_ref(),
            &node.occurrences,
            node.declaration.as_ref(),
            position,
        )?;
        validate_node_id(&node.semantic_type, || at("semantic_type"), position, cx)?;
        if kind == CheckedNodeKind::Value(ValueForm::Literal) && !node.dependencies.is_empty() {
            return Err(refuse(
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                at("dependencies"),
            ));
        }
        for (dependency_index, dependency) in node.dependencies.iter().enumerate() {
            validate_node_id(
                dependency,
                || at("dependencies").index(dependency_index),
                position,
                cx,
            )?;
        }
        if node.recursion_group.as_deref().is_some_and(str::is_empty) {
            return Err(refuse(
                CheckedPackageRefusalCode::MalformedWire,
                at("recursion_group"),
            ));
        }
        let edges_before = edges;
        edges = edges.saturating_add(count(node.dependencies.len()));
        if exceeds(edges, limits.edges) {
            // `edges_before` was admitted, so the dependency that took the
            // counter one past the ceiling is the one whose charge failed.
            let first_over = limits.edges.saturating_sub(edges_before);
            return Err(ValidationFailure::incomplete(
                CheckedPackageLimit::Edges,
                limits.edges,
                edges,
                Some(at("dependencies").index(usize::try_from(first_over).unwrap_or(usize::MAX))),
            ));
        }
        let mut targets = Vec::new();
        let mut target_paths = Vec::new();
        let body_steps = [
            Step::Key("semantic_graph"),
            Step::Key("nodes"),
            Step::Index(position),
            Step::Key("body"),
        ];
        let mut frame_term = None;
        let view = TermNode::of(&bodies[position]);
        let nominal = if source_nominal_body(kind, view.get("term").and_then(TermNode::as_str)) {
            Some(
                identity::NominalBody::from_document(
                    view,
                    &wire.semantic_graph.operand_rows[position],
                    &|| at("body"),
                    &|| node_pointer(position),
                    cx,
                )
                .map_err(|failure| with_node_locus(failure, &node.node_id))?,
            )
        } else {
            None
        };
        let work = match body_grammar(kind) {
            BodyGrammar::Extension => {
                let body = extension::read_body(
                    TermNode::of(&bodies[position]),
                    stage_storage::Position::Trail(Trail::Base(&body_steps)),
                    read_charge::ids(
                        &mut *cx,
                        PackageReadStage::Graph,
                        position,
                        CheckedNodeTag::from_wire(&node.node_tag)
                            .map_or("node", CheckedNodeTag::as_wire),
                        &wire.semantic_graph.operand_rows[position],
                    ),
                )?;
                let site = read_charge::Site::new(PackageReadStage::Graph, position, "references");
                let before = read_charge::ReadStorage::held(cx);
                for target in extension::targets(&body) {
                    read_charge::charge_node_id_clone(cx, site, target)?;
                    read_charge::push_charged(
                        cx,
                        site,
                        &mut targets,
                        (
                            target.clone(),
                            ReferenceSite {
                                member: ReferenceMember::Target,
                                is_body_root: false,
                            },
                        ),
                    )?;
                }
                hold_reference_bytes(cx, before, &mut reference_storage);
                extension::body_work(&body)
            }
            BodyGrammar::Frame => {
                let (body, row) = cx.body(position).expect("graph bodies are attached");
                let (body, work) =
                    frame::read_frame_body(body, row, cx, &Trail::Base(&body_steps))?;
                frame_term = Some(body.checked_term(cx)?);
                frames.push((&node.node_id, position, body));
                work
            }
            BodyGrammar::Refinement => refinement::validate_body(
                TermNode::of(&bodies[position]),
                &Trail::Base(&body_steps),
                &mut |target, reference_site, target_at, sink, charge_site| {
                    // The target's path block, charged when the walk read
                    // the ID, moves into the reference lists with it.
                    let before = sink
                        .held()
                        .saturating_sub(stage_storage::node_id_clone_bytes(&target) as u64);
                    let position = stage_storage::Position::Trail(*target_at);
                    sink.reserve(position.pointer_len() as u128, charge_site)
                        .map_err(|_| sink.denial())?;
                    let pointer = position.build();
                    read_charge::push_charged(sink, charge_site, &mut target_paths, pointer)?;
                    read_charge::push_charged(
                        sink,
                        charge_site,
                        &mut targets,
                        (target, reference_site),
                    )?;
                    hold_reference_bytes(sink, before, &mut reference_storage);
                    Ok(())
                },
                read_charge::ids(
                    &mut *cx,
                    PackageReadStage::Graph,
                    position,
                    CheckedNodeTag::from_wire(&node.node_tag)
                        .map_or("node", CheckedNodeTag::as_wire),
                    &wire.semantic_graph.operand_rows[position],
                ),
            )
            .map_err(|failure| with_node_locus(failure, &node.node_id))?,
            BodyGrammar::Literal
            | BodyGrammar::Term
            | BodyGrammar::TimedModel
            | BodyGrammar::Probabilistic
            | BodyGrammar::Hybrid
            | BodyGrammar::AbstractionRelation
            | BodyGrammar::FlatCorrespondence
            | BodyGrammar::ModelCorrespondence => validate_body(
                kind,
                TermNode::of(&bodies[position]),
                TermNode::of(&bodies[position]),
                &Trail::Base(&body_steps),
                &mut |target, reference_site, target_at, sink, charge_site| {
                    // The target's path block, charged when the walk read
                    // the ID, moves into the reference lists with it.
                    let before = sink
                        .held()
                        .saturating_sub(stage_storage::node_id_clone_bytes(&target) as u64);
                    let position = stage_storage::Position::Trail(*target_at);
                    sink.reserve(position.pointer_len() as u128, charge_site)
                        .map_err(|_| sink.denial())?;
                    let pointer = position.build();
                    read_charge::push_charged(sink, charge_site, &mut target_paths, pointer)?;
                    read_charge::push_charged(
                        sink,
                        charge_site,
                        &mut targets,
                        (target, reference_site),
                    )?;
                    hold_reference_bytes(sink, before, &mut reference_storage);
                    Ok(())
                },
                read_charge::ids(
                    &mut *cx,
                    PackageReadStage::Graph,
                    position,
                    CheckedNodeTag::from_wire(&node.node_tag)
                        .map_or("node", CheckedNodeTag::as_wire),
                    &wire.semantic_graph.operand_rows[position],
                ),
                nominal.as_ref(),
            )
            .map_err(|failure| with_node_locus(failure, &node.node_id))?,
        };
        stage_storage::work(
            cx,
            &stage_storage::Site::new(
                PackageReadStage::Graph,
                position,
                graph_storage::node_form(&node.node_tag),
                stage_storage::Path::root()
                    .key("semantic_graph")
                    .key("nodes")
                    .index(position)
                    .key("body"),
            ),
            work,
        )?;
        body_terms.push(work);
        references.push(targets);
        reference_paths.push(target_paths);
        if node.occurrences.is_empty() {
            return Err(refuse(
                CheckedPackageRefusalCode::InvalidSourceMap,
                at("occurrences"),
            ));
        }
        if let Some(repeat) = graph_storage::first_repeat(node.occurrences.iter(), cx)? {
            return Err(refuse(
                CheckedPackageRefusalCode::InvalidSourceMap,
                at("occurrences").index(repeat),
            ));
        }
        // FR-346 owns the abstraction body's first shape refusal later in
        // this graph stage. Its flat scan accepts shapes that the relation
        // step deliberately reports as InvalidSemanticGraph, so a failed
        // typed decode cannot preempt that step.
        let typed_term = match frame_term {
            Some(term) => Ok(term),
            None => {
                if let Some(nominal) = nominal {
                    cx.reserve(std::mem::size_of::<identity::NominalBody>())?;
                    Ok(CheckedTerm::NominalBody(Box::new(nominal)))
                } else {
                    decode_admitted_body(
                        kind,
                        &bodies[position],
                        &wire.semantic_graph.operand_rows[position],
                        position,
                        cx,
                    )
                }
            }
        };
        terms.push(match typed_term {
            Ok(term) => Some(term),
            Err(ValidationFailure::Refused(_))
                if matches!(
                    body_grammar(kind),
                    BodyGrammar::AbstractionRelation
                        | BodyGrammar::FlatCorrespondence
                        | BodyGrammar::ModelCorrespondence
                ) =>
            {
                None
            }
            Err(failure) => return Err(failure),
        });
    }
    model_root::validate_shape(&graph.nodes, &kinds, &terms, cx)?;
    let missing_protocol_temporal_selection =
        protocol_body::has_missing_temporal_selection(&kinds, &terms, &index, &wire.lock);
    let binding_result = temporal_binding::validate(
        wire.temporal_bindings.as_deref(),
        &graph.nodes,
        &kinds,
        &terms,
        &index,
        structural_keys,
        &wire.lock,
        cx,
    );
    if let Err(failure) = binding_result {
        // An absent temporal selection makes this clock-kind reference
        // undecidable. Keep other binding refusals in their original order;
        // the protocol selection refusal is reported after placement.
        let deferred_clock_kind = missing_protocol_temporal_selection
            && matches!(&failure, ValidationFailure::Refused(refusal)
                if refusal.code == CheckedPackageRefusalCode::InvalidPackage
                    && refusal.cause == Some(CheckedPackageRefusalCause::TimedNodeReference)
                    && refusal.locus.as_ref()
                        .and_then(|id| index.get(id))
                        .and_then(|&position| kinds.get(position))
                        == Some(&CheckedNodeKind::Protocol(ProtocolForm::Compensation))
                    && refusal.primary_path().is_some_and(|path|
                        path.as_str().starts_with("/temporal_bindings/")
                            && path.as_str().ends_with("/clock/kind")));
        if !deferred_clock_kind {
            return Err(failure);
        }
    }
    let name_sources = declaration_region::SourceEntries::build(
        &wire.source_map,
        wire.temporal_clause_names.is_some()
            || wire.claim_names.is_some()
            || kinds.contains(&CheckedNodeKind::Correspondence(
                CorrespondenceForm::ComponentComposition,
            )),
        &stage_storage::Site::new(
            PackageReadStage::Graph,
            0,
            "name_sources",
            stage_storage::Path::root(),
        ),
        cx,
    )?;
    let wrappers = claim_names::body_wrappers(&kinds, &terms, &index, cx)?;
    temporal_clause_names::validate(
        wire.temporal_clause_names.as_deref(),
        &graph.nodes,
        &kinds,
        &wrappers,
        &name_sources,
        &index,
        structural_keys,
        cx,
    )?;
    claim_names::validate_refinement_names(&kinds, &terms, &graph.nodes, cx)?;
    let own_claim_rows = claim_names::validate(
        wire.claim_names.as_deref(),
        wire.temporal_clause_names.as_deref(),
        &graph.nodes,
        &kinds,
        &terms,
        &name_sources,
        &wire.lock,
        &index,
        structural_keys,
        cx,
    )?;
    // Graph-shape body and dependency rules precede declaration, frame, state
    // and operation checks. All of them
    // run before the dependency and body-reference edges below are resolved,
    // so an entry, anchor or clause reference naming no node is the step's
    // own `missing_declaration` refusal rather than the generic
    // unresolved-reference `invalid_semantic_graph`.
    structural::validate_structural_nodes_with_keys(
        &graph.nodes,
        &kinds,
        &terms,
        &index,
        structural_keys,
        Some(models),
        cx,
    )?;
    validate_owner_joins(wire, &kinds, &terms, models, cx)?;
    schedulability::validate_graph(&graph.nodes, &kinds, &terms, &index, cx)?;
    validate_derived_type_shapes(
        catalog,
        &graph.nodes,
        &kinds,
        &terms,
        &index,
        structural_keys,
        models,
        cx,
    )?;
    validate_selected_type_bounds(models, &terms, structural_keys, cx)?;
    // Join stage 4 (FR-322 "One total order of the join stages").
    edge_existence::validate(&graph.nodes, &kinds, &index, cx)?;
    // Join stage 5 (FR-322 "Model declaration occurrences").
    model_occurrence::validate(&graph.nodes, &kinds, &wire.source_map, &index, cx)?;
    for &position in index.values() {
        if !matches!(
            kinds.get(position),
            Some(CheckedNodeKind::Claim(
                ClaimForm::StateGraph | ClaimForm::StepRelation
            )) | Some(CheckedNodeKind::Temporal(TemporalForm::Terminal))
                | Some(CheckedNodeKind::Expression(ExpressionForm::ClockPredicate))
        ) {
            continue;
        }
        let node = &graph.nodes[position];
        cx.at_node(position, graph_storage::node_form(&node.node_tag));
        let targets = references[position]
            .iter()
            .filter(|(_, site)| site.member == ReferenceMember::Target);
        let mut expected = cx.vec(targets.clone().count())?;
        expected.extend(targets.map(|(target, _)| index.resolved(target, structural_keys)));
        expected.sort_unstable();
        expected.dedup();
        if !node
            .dependencies
            .iter()
            .map(|id| index.resolved(id, structural_keys))
            .eq(expected)
        {
            return Err(ValidationFailure::refused_at(
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                node_pointer(position).key("dependencies"),
                None,
                node.node_id.clone(),
            ));
        }
    }
    monitor_plan::validate_dependencies(
        &graph.nodes,
        &kinds,
        &references,
        &index,
        structural_keys,
        cx,
    )?;
    refinement::validate_dependencies(&graph.nodes, &kinds, &terms, &index, structural_keys, cx)?;
    let imported_nominals = validate_nominal_nodes(
        &graph.nodes,
        &kinds,
        &index,
        &wire.lock,
        models,
        dependencies,
        &terms,
        cx,
    )?;
    validate_declaration_names(&graph.nodes, &kinds, &index, cx)?;
    validate_recursion_group_paths(&graph.nodes, cx)?;
    // FR-038 "The timed interval form" stage 2: the last graph check of the
    // nodes before the frame step.
    validate_timed_bounds_reduced(&graph.nodes, &index, cx)?;
    validate_protocol_references(&graph.nodes, &kinds, &index, &graph.operand_rows, cx)?;
    step_read::validate(&graph.nodes, &kinds, &terms, &index, structural_keys)?;
    // FR-322 step 2: retain each selected declaration's model declaration node key.
    let owners = ModelOwners::build(
        models,
        &graph.nodes,
        &mut Budget::node(cx, 0),
        |_, _| Ok(()),
    )?;
    extension::validate(wire, &kinds, &terms, &index, evidence, &owners, cx)?;
    let declarations = owners.index_charged(&mut Budget::node(cx, 0))?;
    frame::validate_frame_semantics(
        cx.retained(frames),
        &graph.nodes,
        &kinds,
        &index,
        &owners,
        cx,
    )?;
    let imported_sources = state::validate_state(
        &graph.nodes,
        &kinds,
        &terms,
        &index,
        structural_keys,
        &owners,
        cx,
    )?;
    claim_terminal::validate_state_graph(&graph.nodes, &kinds, &terms, &index, &owners)?;
    validate_temporal(
        &terms,
        &graph.nodes,
        &kinds,
        &index,
        &owners,
        TemporalContext {
            catalog,
            lock: &wire.lock,
            diagnostics: &wire.diagnostics.entries,
            bindings: wire.temporal_bindings.as_deref(),
            claim_names: wire.claim_names.as_deref(),
        },
        cx,
    )?;
    // The package-wide source-map check is a pure function of the graph and
    // the map: the first phase that needs it reserves it and the later phases
    // (and the final package stage) read this recorded success.
    let source_map_index = std::cell::RefCell::new(None);
    let generic_source_map = |cx: &mut ReadContext| {
        if source_map_index.borrow().is_some() {
            return Ok(());
        }
        let index = validate_source_map_entries(
            graph
                .nodes
                .iter()
                .map(|node| (&node.node_id, node.occurrences.as_slice())),
            &wire.source_map,
            &wire.lock.sources,
            limits,
            cx,
        )?;
        source_map_index.replace(Some(index));
        Ok(())
    };
    if kinds.contains(&CheckedNodeKind::Temporal(TemporalForm::MonitorPlan)) {
        generic_source_map(cx)?;
    }
    let early_operation_views =
        if kinds.contains(&CheckedNodeKind::Temporal(TemporalForm::MonitorPlan)) {
            Some(validate_operations(
                &graph.nodes,
                &kinds,
                OperationNodeOrder {
                    catalog,
                    wire_index: &index,
                    structural_keys,
                    opaque_law_definitions,
                    allow_unselected_law_definitions,
                },
                &terms,
                &wire.lock,
                &owners,
                dependencies,
                cx,
            )?)
        } else {
            None
        };
    let monitor_plan_index = monitor_plan::validate(
        &graph.nodes,
        &kinds,
        &terms,
        &index,
        structural_keys,
        models,
        cx,
    )?;
    abstraction::validate_abstraction(&graph.nodes, &kinds, structural_keys, &index, &owners, cx)?;
    guarantee_composition::validate(
        &graph.nodes,
        &kinds,
        &terms,
        &index,
        &owners,
        dependencies,
        &guarantee_composition::CompositionSources {
            entries: &name_sources,
            profile_selections: &wire.lock.profile_selections,
            generic: &generic_source_map,
        },
        cx,
    )?;
    claim_terminal::validate_terminal(&graph.nodes, &kinds, &terms, &index, &owners, cx)?;
    step_relation::validate_step_relations(
        &graph.nodes,
        &kinds,
        &terms,
        &index,
        structural_keys,
        &owners,
        cx,
    )?;
    validate_hyperproperties(&graph.nodes, &kinds, &index, &owners, &terms, cx)?;
    refinement::validate_step_rows(
        &graph.nodes,
        &kinds,
        &terms,
        wire.refinement_step_rows.as_deref(),
        &wire.lock.sources,
        cx,
    )?;
    if kinds.contains(&CheckedNodeKind::Relation(RelationForm::Refinement)) {
        // FR-375 orders all source-map defects before the refinement meaning
        // step; the ordinary package-wide check below remains the sole check
        // for graphs without a refinement.
        let source_check = generic_source_map(cx);
        if let Err(failure) = source_check {
            if let ValidationFailure::Refused(refusal) = &failure {
                if refusal.code == CheckedPackageRefusalCode::InvalidSourceMap {
                    if let Some(path) = refusal.primary_path() {
                        let source_root = JsonPointer::root().key("source_map");
                        if path == &source_root {
                            refinement::validate_occurrences(
                                refinement::RefinementGraph::new(
                                    &graph.nodes,
                                    &kinds,
                                    &terms,
                                    &index,
                                    structural_keys,
                                    dependencies,
                                    &wire.name,
                                ),
                                &wire.source_map,
                                wire.refinement_step_rows.as_deref(),
                                &owners,
                                cx,
                            )?;
                        } else if let Some(entry) = path
                            .as_str()
                            .strip_prefix(source_root.as_str())
                            .and_then(|suffix| suffix.strip_prefix('/'))
                            .and_then(|suffix| suffix.split('/').next())
                            .and_then(|index| index.parse::<usize>().ok())
                            .and_then(|index| wire.source_map.get(index))
                        {
                            if index.get(&entry.node_id).is_some_and(|&position| {
                                kinds[position]
                                    == CheckedNodeKind::Relation(RelationForm::Refinement)
                            }) {
                                return Err(ValidationFailure::refused_at(
                                    CheckedPackageRefusalCode::InvalidPackage,
                                    path.clone(),
                                    Some(CheckedPackageRefusalCause::InvalidValue),
                                    entry.node_id.clone(),
                                ));
                            }
                        }
                    }
                }
            }
            return Err(failure);
        }
        refinement::validate_occurrences(
            refinement::RefinementGraph::new(
                &graph.nodes,
                &kinds,
                &terms,
                &index,
                structural_keys,
                dependencies,
                &wire.name,
            ),
            &wire.source_map,
            wire.refinement_step_rows.as_deref(),
            &owners,
            cx,
        )?;
    }
    refinement::validate_refinements(
        refinement::RefinementGraph::new(
            &graph.nodes,
            &kinds,
            &terms,
            &index,
            structural_keys,
            dependencies,
            &wire.name,
        ),
        &wire.lock,
        &owners,
        cx,
    )?;
    induction::validate(&graph.nodes, &kinds, &terms, &index, structural_keys, cx)?;
    hybrid::validate_models(&graph.nodes, &kinds, &terms, &index, cx)?;
    hybrid::validate_claims(&graph.nodes, &kinds, &terms, &index, cx)?;
    timed_model::validate_models(
        &graph.nodes,
        &kinds,
        &terms,
        &index,
        structural_keys,
        &wire.source_map,
        &owners,
        models,
        cx,
    )?;
    let schedulability_claim_index = schedulability::validate_carrier(
        &wire.name,
        wire.schedulability_claims.as_deref(),
        &graph.nodes,
        &kinds,
        &index,
        structural_keys,
        cx,
    )?;
    protocol_body::validate_protocol_nodes(
        &graph.nodes,
        &kinds,
        &terms,
        &index,
        protocol_body::ProtocolPass {
            catalog,
            lock: &wire.lock,
            bytes: limits.bytes,
            structural_keys,
        },
        &owners,
        cx,
    )?;
    schedulability::validate_bodies(
        &graph.nodes,
        &kinds,
        &terms,
        &index,
        structural_keys,
        models,
        wire.schedulability_claims.as_deref(),
        &schedulability_claim_index,
        &owners,
        wire.operation_bodies.as_deref(),
        cx,
    )?;
    refinement::validate_catalog_graph(
        refinement::RefinementGraph::new(
            &graph.nodes,
            &kinds,
            &terms,
            &index,
            structural_keys,
            dependencies,
            &wire.name,
        ),
        &owners,
        cx,
    )?;
    let admitted_views = match early_operation_views {
        Some(views) => views,
        None => validate_operations(
            &graph.nodes,
            &kinds,
            OperationNodeOrder {
                catalog,
                wire_index: &index,
                structural_keys,
                opaque_law_definitions,
                allow_unselected_law_definitions,
            },
            &terms,
            &wire.lock,
            &owners,
            dependencies,
            cx,
        )?,
    };
    for (position, views) in admitted_views {
        let Some(Some(CheckedTerm::Application { operation, .. })) = terms.get_mut(position) else {
            return Err(refuse(
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                node_pointer(position).key("body"),
            ));
        };
        operation.install_admitted_views(views);
    }
    let mut adjacency = cx.vec(graph.nodes.len())?;
    let mut lowering_facts = cx.vec(graph.nodes.len())?;
    let reference_position = |position: usize, reference: usize| match reference_paths
        .get(position)
        .and_then(|paths| paths.get(reference))
    {
        Some(path) => stage_storage::Position::Recorded(path),
        None => stage_storage::Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(position)
            .key("body")
            .into(),
    };
    for (position, (node, targets)) in graph.nodes.iter().zip(&references).enumerate() {
        let resolve = |id: &CheckedNodeId, path: &dyn Fn() -> JsonPointer| {
            index
                .get(id)
                .copied()
                .ok_or_else(|| refuse(CheckedPackageRefusalCode::InvalidSemanticGraph, path()))
        };
        let at = |member: &str| node_pointer(position).key(member);
        let semantic_type = resolve(&node.semantic_type, &|| at("semantic_type"))?;
        let mut lowering_successors = cx.vec(1)?;
        lowering_successors.push((semantic_type, lower::EdgeRole::Typing));
        let mut successors = cx.vec(0)?;
        if semantic_type != position {
            cx.push(&mut successors, (semantic_type, EdgeSite::SemanticType))?;
        }
        for (dependency_index, dependency) in node.dependencies.iter().enumerate() {
            if let Some(&target) = index.get(dependency) {
                let endpoint_type = kinds[position]
                    == CheckedNodeKind::ScalarType(ScalarTypeForm::BoundedQuantity)
                    && kinds.get(target)
                        == Some(&CheckedNodeKind::ScalarType(ScalarTypeForm::Rational));
                cx.push(
                    &mut lowering_successors,
                    (
                        target,
                        if endpoint_type {
                            lower::EdgeRole::Annotation
                        } else {
                            lower::EdgeRole::Typing
                        },
                    ),
                )?;
                cx.push(
                    &mut successors,
                    (target, EdgeSite::Dependency(dependency_index)),
                )?;
            } else if !(kinds[position]
                == CheckedNodeKind::Correspondence(CorrespondenceForm::ComponentComposition)
                && dependencies.holds_node(dependency))
                && (!matches!(
                    kinds[position],
                    CheckedNodeKind::ScalarType(
                        ScalarTypeForm::Dimension
                            | ScalarTypeForm::Unit
                            | ScalarTypeForm::DimensionEquivalence
                    )
                ) || !imported_nominals.contains(dependency))
            {
                return Err(refuse(
                    CheckedPackageRefusalCode::InvalidSemanticGraph,
                    at("dependencies").index(dependency_index),
                ));
            }
        }
        for (reference_index, (target, site)) in targets.iter().enumerate() {
            if !index.contains_key(target)
                && matches!(
                    kinds[position],
                    CheckedNodeKind::ScalarType(
                        ScalarTypeForm::Dimension
                            | ScalarTypeForm::Unit
                            | ScalarTypeForm::DimensionEquivalence
                    )
                )
                && imported_nominals.contains(target)
            {
                // A selected nominal in an admitted dependency is validated
                // by the nominal join above. It is outside this local graph's
                // recursion and lowering vertex set.
                continue;
            }
            let target = match index.get(target).copied() {
                Some(target) => target,
                None => {
                    let at = reference_position(position, reference_index);
                    return Err(stage_storage::refuse(
                        cx,
                        &stage_storage::Site::new(
                            PackageReadStage::Graph,
                            position,
                            "references",
                            at,
                        ),
                        stage_storage::Refusal::new(
                            CheckedPackageRefusalCode::InvalidSemanticGraph,
                            at,
                        ),
                    ));
                }
            };
            let role = match site.member {
                ReferenceMember::Type => lower::EdgeRole::Annotation,
                ReferenceMember::Target | ReferenceMember::ResultType => lower::EdgeRole::Typing,
            };
            // The extension reader uses its targets for graph admission, but
            // the lowering body grammar charges no extension-body reference
            // edges. Preserve that existing per-request closure and budget.
            if kinds.get(position).copied().map(body_grammar) != Some(BodyGrammar::Extension) {
                cx.push(&mut lowering_successors, (target, role))?;
            }
            // Only a self-typed node's own top-level `literal.type` — the
            // literal that *is* the node body — may name itself from its body
            // without counting as a reference cycle requiring
            // `recursion_group`. This is conditional on an input reaching the
            // graph stage after earlier key authentication. The
            // carve-out is keyed on that member *and* on `is_body_root`, not
            // on node identity alone: a `literal.type` nested inside an
            // `aggregate` member, a `binding` value or an `application`
            // argument reports the same `ReferenceMember::Type` but with
            // `is_body_root: false`, and does not qualify — nor does a
            // `reference` body or an `application.result_type`
            // self-referencing a self-typed node. Both still resolve through
            // `recursion_group` or refuse, exactly like every other 1-node
            // cycle reached by this loop.
            if reference_requires_cycle_edge(position, target, semantic_type, *site) {
                cx.push(
                    &mut successors,
                    (target, EdgeSite::Reference(reference_index)),
                )?;
            }
        }
        cx.push(&mut adjacency, successors)?;
        let terms = body_terms
            .get(position)
            .copied()
            .ok_or_else(|| refuse(CheckedPackageRefusalCode::InvalidSemanticGraph, at("body")))?;
        let successors = cx.retained(lowering_successors);
        cx.push(
            &mut lowering_facts,
            lower::LoweringNodeFacts {
                terms: Ok(terms),
                successors,
            },
        )?;
    }
    let edge_position = |vertex: usize, site: EdgeSite| {
        let at = stage_storage::Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(vertex);
        match site {
            EdgeSite::SemanticType => at.key("semantic_type").into(),
            EdgeSite::Dependency(index) => at.key("dependencies").index(index).into(),
            EdgeSite::Reference(reference) => reference_position(vertex, reference),
        }
    };
    validate_recursion(&graph.nodes, &adjacency, cx, &edge_position)?;
    let mut admitted_terms = cx.vec(terms.len())?;
    for (position, term) in terms.into_iter().enumerate() {
        let term = match term {
            Some(term) => term,
            None => decode_admitted_body(
                kinds[position],
                &bodies[position],
                &wire.semantic_graph.operand_rows[position],
                position,
                cx,
            )?,
        };
        cx.push(&mut admitted_terms, term)?;
    }
    Ok(ValidatedGraph {
        imported_sources,
        index,
        kinds: cx.retained(kinds),
        schedulability_claim_index,
        monitor_plan_index,
        terms: cx.retained(admitted_terms),
        declarations,
        lowering_facts: cx.retained(lowering_facts),
        source_map_index: source_map_index.into_inner(),
        own_claim_rows,
    })
}

/// Joins already keyed protocol-reference carriers at the declaration step.
fn validate_protocol_references(
    nodes: &[RawSemanticNodeV2],
    kinds: &[CheckedNodeKind],
    index: &GraphIndex<'_>,
    rows: &[Vec<CheckedOperandEntry>],
    cx: &mut ReadContext<'_>,
) -> Result<(), ValidationFailure> {
    for (&carrier_id, &position) in index {
        if kinds.get(position) != Some(&CheckedNodeKind::Protocol(ProtocolForm::ProtocolReference))
        {
            continue;
        }
        let Some(carrier) = nodes.get(position) else {
            continue;
        };
        let at = || node_pointer(position).key("body").key("target");
        let body = TermNode::of(&carrier.body);
        let row = rows.get(position).map_or(&[][..], Vec::as_slice);
        let Some(target_id) = body
            .get("target")
            .and_then(|target| cx.read_id(target, row).ok())
            .and_then(|read| read.valid())
        else {
            return Err(refuse(CheckedPackageRefusalCode::MalformedWire, at()));
        };
        let Some(&target_position) = index.get(&target_id) else {
            return Err(ValidationFailure::refused_at(
                CheckedPackageRefusalCode::MissingDeclaration,
                at(),
                Some(CheckedPackageRefusalCause::MissingName),
                carrier_id.clone(),
            ));
        };
        if kinds
            .get(target_position)
            .is_none_or(|kind| kind.tag() != CheckedNodeTag::Protocol)
            || nodes
                .get(target_position)
                .is_none_or(|target| target.semantic_type != carrier.semantic_type)
        {
            return Err(ValidationFailure::refused_at(
                CheckedPackageRefusalCode::IllTyped,
                at(),
                Some(CheckedPackageRefusalCause::OperatorIneligible),
                carrier_id.clone(),
            ));
        }
    }
    Ok(())
}

/// Graph-stage reference decision after the target and semantic type resolve.
/// Public key authentication runs earlier; the exemption remains conditional
/// for callers that reach this stage with an already keyed graph.
fn reference_requires_cycle_edge(
    position: usize,
    target: usize,
    semantic_type: usize,
    site: ReferenceSite,
) -> bool {
    target != position
        || !site.is_body_root
        || site.member != ReferenceMember::Type
        || semantic_type != position
}

/// Every strongly connected component that forms a cycle must share one
/// explicit `recursion_group`. Iterative Tarjan; each edge costs one work,
/// charged at the member that carried the edge (`edge_pointer`).
#[implements("FR-038-AC-638")]
#[implements("FR-322-AC-659")]
fn validate_recursion<'p, Edges: AsRef<[(usize, EdgeSite)]>>(
    nodes: &[RawSemanticNodeV2],
    adjacency: &[Edges],
    cx: &mut ReadContext,
    edge_position: &dyn Fn(usize, EdgeSite) -> stage_storage::Position<'p>,
) -> Result<(), ValidationFailure> {
    const UNVISITED: usize = usize::MAX;
    let size = adjacency.len();
    let mut order = cx.filled(size, UNVISITED)?;
    let mut low = cx.filled(size, 0_usize)?;
    let mut on_stack = cx.filled(size, false)?;
    let mut stack = cx.vec(size)?;
    let mut calls: ScratchVec<(usize, usize)> = cx.vec(size)?;
    let mut component: ScratchVec<usize> = cx.vec(size)?;
    let mut next = 0_usize;
    for root in 0..size {
        if order.get(root) != Some(&UNVISITED) {
            continue;
        }
        enter(
            root,
            &mut next,
            &mut order,
            &mut low,
            &mut on_stack,
            &mut stack,
        );
        calls.push((root, 0));
        while let Some((vertex, edge)) = calls.last().copied() {
            let successor = adjacency
                .get(vertex)
                .and_then(|edges| edges.as_ref().get(edge))
                .copied();
            if let Some((successor, site)) = successor {
                let charged = stage_storage::work(
                    cx,
                    &stage_storage::Site::new(
                        PackageReadStage::Graph,
                        vertex,
                        graph_storage::node_form(&nodes[vertex].node_tag),
                        edge_position(vertex, site),
                    ),
                    1,
                );
                #[cfg(test)]
                if work_probe::mutant_enabled() {
                    // Test-only mutation: continue the actual Tarjan walk
                    // after a denied edge charge.
                    let _ = charged;
                } else {
                    charged?;
                }
                #[cfg(not(test))]
                charged?;
                #[cfg(test)]
                work_probe::recursion_edge_visited();
                if let Some(frame) = calls.last_mut() {
                    frame.1 = edge.saturating_add(1);
                }
                if order.get(successor) == Some(&UNVISITED) {
                    enter(
                        successor,
                        &mut next,
                        &mut order,
                        &mut low,
                        &mut on_stack,
                        &mut stack,
                    );
                    calls.push((successor, 0));
                } else if on_stack.get(successor) == Some(&true) {
                    let reached = order.get(successor).copied().unwrap_or(UNVISITED);
                    if let Some(current) = low.get_mut(vertex) {
                        *current = (*current).min(reached);
                    }
                }
                continue;
            }
            calls.pop();
            let vertex_low = low.get(vertex).copied().unwrap_or(0);
            if let Some((parent, _)) = calls.last() {
                if let Some(parent_low) = low.get_mut(*parent) {
                    *parent_low = (*parent_low).min(vertex_low);
                }
            }
            if order.get(vertex) != Some(&vertex_low) {
                continue;
            }
            component.clear();
            while let Some(member) = stack.pop() {
                if let Some(flag) = on_stack.get_mut(member) {
                    *flag = false;
                }
                component.push(member);
                if member == vertex {
                    break;
                }
            }
            let cyclic = component.len() > 1
                || adjacency.get(vertex).is_some_and(|edges| {
                    edges.as_ref().iter().any(|(target, _)| *target == vertex)
                });
            if cyclic {
                let body_walk_cycle = component.iter().all(|member| {
                    nodes.get(*member).is_some_and(|node| {
                        matches!(
                            CheckedNodeTag::from_wire(&node.node_tag)
                                .and_then(|tag| CheckedNodeKind::decode(tag, &node.semantic_form)),
                            Some(
                                CheckedNodeKind::Expression(_)
                                    | CheckedNodeKind::Value(
                                        ValueForm::RecordValue
                                            | ValueForm::TupleValue
                                            | ValueForm::OptionValue
                                            | ValueForm::MapValue
                                    )
                            )
                        )
                    })
                });
                if body_walk_cycle {
                    // Graph nodes are admitted in structural NodeId order, so
                    // the lowest member position is the required first cycle
                    // locus.
                    let first_member = component.iter().copied().min().unwrap_or(vertex);
                    return Err(refuse(
                        CheckedPackageRefusalCode::InvalidSemanticGraph,
                        node_pointer(first_member),
                    ));
                }
                let group_of = |member: usize| {
                    nodes
                        .get(member)
                        .and_then(|node| node.recursion_group.as_ref())
                };
                // Members in graph order: the lowest-positioned member sets
                // the group the others must share. The refusal names that
                // member when it has no group, else the first member whose
                // group differs — its `recursion_group` when it carries one,
                // else the node object that lacks the member.
                let first_member = component.iter().copied().min();
                let first = first_member.and_then(group_of);
                let offender = if first.is_none() {
                    first_member
                } else {
                    component
                        .iter()
                        .copied()
                        .filter(|member| group_of(*member) != first)
                        .min()
                };
                if let Some(member) = offender {
                    let path = if group_of(member).is_some() {
                        node_pointer(member).key("recursion_group")
                    } else {
                        node_pointer(member)
                    };
                    return Err(refuse(
                        CheckedPackageRefusalCode::InvalidSemanticGraph,
                        path,
                    ));
                }
            } else if nodes.get(vertex).is_some_and(|node| {
                node.recursion_group.is_some()
                    && CheckedNodeTag::from_wire(&node.node_tag)
                        .and_then(|tag| CheckedNodeKind::decode(tag, &node.semantic_form))
                        == Some(CheckedNodeKind::Protocol(ProtocolForm::ProtocolReference))
            }) {
                return Err(refuse(
                    CheckedPackageRefusalCode::MalformedWire,
                    node_pointer(vertex).key("recursion_group"),
                ));
            }
        }
    }
    Ok(())
}

fn enter(
    vertex: usize,
    next: &mut usize,
    order: &mut [usize],
    low: &mut [usize],
    on_stack: &mut [bool],
    stack: &mut Vec<usize>,
) {
    if let (Some(slot), Some(low_slot), Some(flag)) = (
        order.get_mut(vertex),
        low.get_mut(vertex),
        on_stack.get_mut(vertex),
    ) {
        *slot = *next;
        *low_slot = *next;
        *flag = true;
    }
    *next = next.saturating_add(1);
    stack.push(vertex);
}

fn validate_capabilities(
    wire: &RawCheckedPackageWireV2,
    evidence: &CheckedPackageEvidence,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    use stage_storage::{Path, Refusal, Site};
    let code = CheckedPackageRefusalCode::UnknownRequiredCapability;
    let report = Path::root().key("capability_report");
    let site = |index: usize| {
        Site::new(
            PackageReadStage::Capabilities,
            index,
            "capability_report",
            report,
        )
    };
    let entries = &wire.capability_report;
    // The reported capabilities, ascending by feature then position.
    let mut reported: ScratchVec<(&str, usize, CheckedCapabilityDisposition)> =
        stage_storage::vec(cx, &site(0), entries.len())?;
    reported.extend(
        entries.iter().enumerate().map(|(index, capability)| {
            (capability.feature.as_ref(), index, capability.disposition)
        }),
    );
    reported.sort_unstable_by(|left, right| (left.0, left.1).cmp(&(right.0, right.1)));
    // The first entry whose feature is empty or repeats an earlier one.
    let first_empty = entries
        .iter()
        .position(|capability| !is_nonempty(&capability.feature));
    let first_repeat = reported
        .windows(2)
        .filter(|pair| pair[0].0 == pair[1].0)
        .map(|pair| pair[1].1)
        .min();
    if let Some(index) = first_empty.into_iter().chain(first_repeat).min() {
        return Err(stage_storage::refuse(
            cx,
            &site(index),
            Refusal::new(code, report.index(index).key("feature")),
        ));
    }
    for (index, feature) in wire.lock.required_features.iter().enumerate() {
        let found = reported
            .binary_search_by(|entry| entry.0.cmp(feature.as_ref()))
            .ok()
            .map(|at| reported[at]);
        let path = match found {
            // Unreported: the report lacks the capability.
            None => report,
            Some((_, reported_at, disposition))
                if disposition != CheckedCapabilityDisposition::Available =>
            {
                report.index(reported_at).key("disposition")
            }
            // Reported available, but this reader does not support it.
            Some(_) if !evidence.supports(feature) => Path::root()
                .key("lock")
                .key("required_features")
                .index(index),
            Some(_) => continue,
        };
        return Err(stage_storage::refuse(
            cx,
            &site(index),
            Refusal::new(code, path),
        ));
    }
    Ok(())
}

fn validate_diagnostics(
    wire: &RawCheckedPackageWireV2,
    limits: CheckedPackageReadLimits,
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    use stage_storage::{Path, Refusal, Site};
    let entries = Path::root().key("diagnostics").key("entries");
    let site = |index: usize, at: Path<'static>| {
        Site::new(
            PackageReadStage::Diagnostics,
            index,
            "diagnostics.entries",
            at,
        )
    };
    let diagnostics = count(wire.diagnostics.entries.len());
    if exceeds(diagnostics, limits.diagnostics) {
        // The first entry past the ceiling is the one whose charge failed.
        let first = usize::try_from(limits.diagnostics).unwrap_or(usize::MAX);
        return Err(stage_storage::incomplete(
            cx,
            &site(first, entries),
            CheckedPackageLimit::Diagnostics,
            limits.diagnostics,
            diagnostics,
            entries.index(first),
        ));
    }
    // The graph's node ids, ascending, when any detail names one.
    let mut nodes: ScratchVec<&CheckedNodeId> = ScratchVec::default();
    if wire
        .diagnostics
        .entries
        .iter()
        .any(|entry| !entry.details.is_empty())
    {
        nodes = stage_storage::vec(cx, &site(0, entries), wire.semantic_graph.nodes.len())?;
        nodes.extend(wire.semantic_graph.nodes.iter().map(|node| &node.node_id));
        nodes.sort_unstable();
    }
    for (entry_index, entry) in wire.diagnostics.entries.iter().enumerate() {
        let entry_at = entries.index(entry_index);
        for (detail_index, detail) in entry.details.iter().enumerate() {
            let detail_steps = [
                Step::Key("diagnostics"),
                Step::Key("entries"),
                Step::Index(entry_index),
                Step::Key("details"),
                Step::Index(detail_index),
            ];
            let detail_at = Trail::Base(&detail_steps);
            let detail_site = site(entry_index, entry_at.key("details").index(detail_index));
            let checked = term_json::validate_term_json(
                detail.node(),
                false,
                &detail_at,
                cx,
                &detail_site,
                &mut |target, _site| nodes.binary_search(&target).is_err(),
            )?;
            stage_storage::work(cx, &detail_site, checked.work)?;
            if let Some(steps) = checked.remembered {
                let position = Trail::Base(&steps);
                return Err(stage_storage::refuse(
                    cx,
                    &Site::new(
                        PackageReadStage::Diagnostics,
                        entry_index,
                        "diagnostics.entries",
                        position,
                    ),
                    Refusal::new(CheckedPackageRefusalCode::InvalidSemanticGraph, position),
                ));
            }
        }
        for (locus_index, region) in entry.loci.iter().enumerate() {
            let locus = entry_at.key("loci").index(locus_index);
            if !wire.lock.sources.contains(&region.source) {
                return Err(stage_storage::refuse(
                    cx,
                    &site(entry_index, locus),
                    Refusal::new(
                        CheckedPackageRefusalCode::InvalidSourceMap,
                        locus.key("source"),
                    ),
                ));
            }
            if region.start >= region.end {
                return Err(stage_storage::refuse(
                    cx,
                    &site(entry_index, locus),
                    Refusal::new(CheckedPackageRefusalCode::InvalidSourceMap, locus),
                ));
            }
        }
    }
    Ok(())
}

/// Helpers shared by the in-crate unit tests of the typed accessors.
#[cfg(test)]
mod test_support {
    use super::{CheckedNodeId, CheckedPackageWireV2, CheckedTerm};
    use serde_json::{Value, json};

    /// Whether `FILAMENT_SPECIFICATION_DIR` names a specification checkout.
    /// A test that reads published FSpec vectors returns early, with this
    /// reason on stderr, when it does not; the FSpec conformance lane sets it.
    pub(super) fn specification_dir_present() -> bool {
        let present = std::env::var_os("FILAMENT_SPECIFICATION_DIR").is_some();
        if !present {
            eprintln!(
                "skipped: FILAMENT_SPECIFICATION_DIR does not name a filament-specification \
                 checkout, and this test reads the vectors published there"
            );
        }
        present
    }

    /// Bytes of a package a test authored in resolved index form, written as
    /// the V2 wire: each node-held index segment becomes an operand slot,
    /// numbered by first occurrence in the node's canonical order, beside
    /// the node's operand row. A package that already has rows is left alone.
    pub(super) fn canonical(package: &Value) -> Vec<u8> {
        fn walk(value: &mut Value, row: &mut Vec<u64>) {
            match value {
                Value::Array(items) => items.iter_mut().for_each(|item| walk(item, row)),
                Value::Object(object) => {
                    if object.len() == 2 && object.contains_key("package") {
                        return;
                    }
                    if object.len() == 3 && object.contains_key("path") {
                        if let Some(Value::Array(path)) = object.get_mut("path") {
                            for segment in path {
                                let index = segment
                                    .as_object()
                                    .filter(|member| member.len() == 1)
                                    .and_then(|member| member.get("node"))
                                    .and_then(Value::as_u64);
                                if let Some(index) = index {
                                    let slot = row
                                        .iter()
                                        .position(|entry| *entry == index)
                                        .unwrap_or_else(|| {
                                            row.push(index);
                                            row.len() - 1
                                        });
                                    *segment = json!({ "operand": slot });
                                }
                            }
                        }
                    }
                    object.values_mut().for_each(|member| walk(member, row));
                }
                _ => {}
            }
        }
        let mut wire = package.clone();
        if wire["semantic_graph"]["nodes"].is_array()
            && wire["semantic_graph"].get("operand_rows").is_none()
        {
            let rows = wire["semantic_graph"]["nodes"]
                .as_array_mut()
                .expect("graph nodes")
                .iter_mut()
                .map(|node| {
                    let mut row = Vec::new();
                    walk(node, &mut row);
                    json!(row)
                })
                .collect::<Vec<_>>();
            wire["semantic_graph"]["operand_rows"] = Value::Array(rows);
        }
        serde_json::to_vec(&wire).expect("canonical test JSON")
    }

    /// The JSON of a distinct structural node identity.
    pub(super) fn id(digit: char) -> Value {
        json!({"package": "test", "path": [digit.to_string()], "ordinal": 0})
    }

    /// A typed structural node identity.
    pub(super) fn node_id(digit: char) -> CheckedNodeId {
        serde_json::from_value(id(digit)).expect("node id")
    }

    /// Construct a private post-admission test wire through the same typed
    /// body decoder used after reader validation. Serde's untagged term
    /// deserializer cannot decode nested structural node IDs from a buffered
    /// JSON value.
    pub(super) fn private_wire(mut value: Value) -> CheckedPackageWireV2 {
        // Test graphs name operands by graph index, so their rows are empty.
        let count = value["semantic_graph"]["nodes"]
            .as_array()
            .expect("test nodes")
            .len();
        value["semantic_graph"]["operand_rows"] =
            json!(vec![
            Vec::<crate::checked_package::shared::CheckedOperandEntry>::new();
            count
        ]);
        let nodes = value["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("test nodes");
        let bodies = nodes
            .iter_mut()
            .map(|node| {
                let body = std::mem::take(&mut node["body"]);
                node["body"] = json!({"term": "aggregate", "members": []});
                body
            })
            .collect::<Vec<_>>();
        let mut wire: CheckedPackageWireV2 = serde_json::from_value(value).expect("test wire");
        for (node, body) in wire.semantic_graph.nodes.iter_mut().zip(bodies) {
            node.body = CheckedTerm::decode_admitted(&body).expect("test body");
        }
        wire
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BodyGrammar, CheckedDependencySelection, CheckedNodeKind, CheckedPackageRefusalCode,
        CheckedSemanticNodeV2, CorrespondenceForm, DEPENDENCY_SELECTION_MEMBERS, EdgeSite,
        ExpressionForm, ReadContext, ReferenceMember, ReferenceSite, StateForm, Step, Trail,
        ValidationFailure, body_grammar, node_pointer, reference_requires_cycle_edge,
        smallest_allowance, validate_recursion, validate_recursion_group_paths,
        validate_value_body, workspace_limited,
    };
    use ix_trace_rs::trace;
    use serde_json::json;

    #[test]
    #[trace("FSpec-FR-322-AC-668")]
    fn governing_control_body_profiles_require_the_exact_node_and_term_pair() {
        use super::{ClaimForm, ProtocolForm};
        let target = super::test_support::node_id('1');
        let profile =
            json!({"authority":"filament", "identity":"filament.temporal.infinite-trace/v1"});
        let path = [
            Step::Key("semantic_graph"),
            Step::Key("nodes"),
            Step::Index(7),
            Step::Key("body"),
        ];
        let run = |kind, body: &serde_json::Value| {
            validate_value_body(kind, body, &Trail::Base(&path), &mut |id, _, _, _, _| {
                assert_eq!(id, target);
                Ok(())
            })
        };
        for operator in ["compensate", "await"] {
            let body = json!({
                "term":"application", "operator":"protocol_control",
                "operation":{"identity":"filament.op.protocol.control", "laws":[], "mode":null,
                    "member":{"kind":"profile_operator","operator":operator}, "leaves":[]},
                "result_type":target, "arguments":[], "temporal_profile":profile
            });
            for kind in [
                CheckedNodeKind::Claim(ClaimForm::Hyperproperty),
                CheckedNodeKind::Claim(ClaimForm::ProbabilisticClaim),
                CheckedNodeKind::Protocol(if operator == "await" {
                    ProtocolForm::Compensation
                } else {
                    ProtocolForm::Control
                }),
            ] {
                let Err(ValidationFailure::Refused(refusal)) = run(kind, &body) else {
                    panic!("misplaced {operator} body must refuse for {kind:?}");
                };
                assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
                assert_eq!(
                    refusal.loci[0].path.as_ref().unwrap().as_str(),
                    "/semantic_graph/nodes/7/body"
                );
            }
            run(
                CheckedNodeKind::Protocol(if operator == "await" {
                    ProtocolForm::Control
                } else {
                    ProtocolForm::Compensation
                }),
                &body,
            )
            .expect("eligible control body retains its required reference");
        }
        let aggregate = json!({"term":"aggregate", "members":[], "temporal_profile":profile});
        for kind in [ClaimForm::Hyperproperty, ClaimForm::ProbabilisticClaim] {
            run(CheckedNodeKind::Claim(kind), &aggregate)
                .expect("existing profiled claim aggregate");
        }
    }

    #[trace("FR-038-AC-674")]
    #[test]
    fn structural_keys_borrow_retained_arcs_in_graph_order_without_allocation() {
        use std::sync::Arc;

        let package = super::composite_operands::tests::package();
        let retained = &package.structural_keys;
        assert!(
            !retained.is_empty(),
            "the admitted fixture has structural keys"
        );
        let counts = retained.iter().map(Arc::strong_count).collect::<Vec<_>>();
        let allocated = allocation_counter::measure(|| {
            let keys = package.structural_keys();
            assert!(std::ptr::eq(keys, retained.as_slice()));
            assert!(std::ptr::eq(keys, package.structural_keys()));
            assert_eq!(keys.len(), package.resolved_graph().nodes.len());
            for (position, key) in keys.iter().enumerate() {
                assert!(Arc::ptr_eq(key, &retained[position]));
                assert!(std::ptr::eq(
                    key.as_ref(),
                    package
                        .structural_key_at(position)
                        .expect("a retained graph key")
                ));
            }
        });
        assert_eq!(allocated.bytes_total, 0);
        assert_eq!(allocated.count_total, 0);
        assert_eq!(
            retained.iter().map(Arc::strong_count).collect::<Vec<_>>(),
            counts
        );

        let graph = package.resolved_graph();
        let (holder, row) = graph
            .operand_rows
            .iter()
            .enumerate()
            .next()
            .expect("the admitted fixture has a holding node");
        let index = retained.len().checked_sub(1).expect("a retained graph key");
        let id = super::CheckedNodeId {
            package: package.name().into(),
            path: vec![
                super::CheckedNodePathSegment::Name("reference".into()),
                super::CheckedNodePathSegment::Index(u64::try_from(index).expect("fixture index")),
            ],
            ordinal: 3,
        };
        let resolved = super::resolve_held_id(
            &id,
            super::HeldIn::NodeKey {
                row,
                keys: package.structural_keys(),
            },
        )
        .expect("the shared holder resolves the retained operand");
        assert_eq!(
            package.resolve_node_held(holder, &id).as_ref(),
            Some(&resolved)
        );
        let super::CheckedNodePathSegment::Node(operand) = &resolved.path[1] else {
            panic!("the local operand resolves to its structural key")
        };
        assert!(Arc::ptr_eq(operand, &package.structural_keys()[index]));
    }

    fn refinement_internals(
        rows: Option<&[super::CheckedRefinementInternal]>,
    ) -> Result<(), ValidationFailure> {
        super::validate_refinement_internals(rows, &mut super::ReadContext::new(u64::MAX))
    }

    fn dependency_selections(
        rows: &[super::CheckedDependencySelection],
    ) -> Result<(), ValidationFailure> {
        super::validate_dependency_selections(rows, &mut super::ReadContext::new(u64::MAX))
    }

    /// Trace: FR-322-AC-77, TC-233.
    #[test]
    fn refinement_internal_lock_rows_are_nonempty_ordered_and_unique() {
        use super::CheckedRefinementInternal;
        let row = |refinement: &str, internal: &[&str]| CheckedRefinementInternal {
            refinement: refinement.into(),
            internal: internal.iter().map(|name| (*name).into()).collect(),
        };
        assert!(refinement_internals(None).is_ok());
        assert!(
            refinement_internals(Some(&[
                row("A", &["memory drain", "memory flush"]),
                row("B", &["protocol call"]),
            ]))
            .is_ok()
        );
        let invalid = [
            (vec![], CheckedPackageRefusalCode::MalformedWire),
            (
                vec![row("A", &[])],
                CheckedPackageRefusalCode::MalformedWire,
            ),
            (
                vec![row("B", &["step"]), row("A", &["step"])],
                CheckedPackageRefusalCode::InvalidPackage,
            ),
            (
                vec![row("A", &["step"]), row("A", &["step"])],
                CheckedPackageRefusalCode::InvalidPackage,
            ),
            (
                vec![row("A", &["z", "a"])],
                CheckedPackageRefusalCode::InvalidPackage,
            ),
            (
                vec![row("A", &["a", "a"])],
                CheckedPackageRefusalCode::InvalidPackage,
            ),
        ];
        for (rows, expected) in invalid {
            let Err(ValidationFailure::Refused(refusal)) = refinement_internals(Some(&rows)) else {
                panic!("expected lock refusal");
            };
            assert_eq!(refusal.code, expected);
        }
    }

    #[trace("FR-038-AC-368", "FR-038-AC-369", "TC-048")]
    #[test]
    fn repeated_lock_values_report_both_concrete_locations_in_declaration_order() {
        use super::{CheckedDependencySelection, CheckedRefinementInternal};

        let paths = |failure: ValidationFailure| {
            let ValidationFailure::Refused(refusal) = failure else {
                panic!("expected a typed refusal");
            };
            assert!(
                refusal
                    .loci
                    .iter()
                    .all(|location| location.source_region.is_none())
            );
            refusal
                .loci
                .iter()
                .map(|location| {
                    location
                        .path
                        .as_ref()
                        .expect("lock value pointer")
                        .to_string()
                })
                .collect::<Vec<_>>()
        };
        let row = |refinement: &str, internal: &[&str]| CheckedRefinementInternal {
            refinement: refinement.into(),
            internal: internal.iter().map(|name| (*name).into()).collect(),
        };
        let repeated_row = refinement_internals(Some(&[row("R", &["a"]), row("R", &["b"])]))
            .expect_err("repeated refinement");
        assert_eq!(
            paths(repeated_row),
            [
                "/lock/refinement_internals/0/refinement",
                "/lock/refinement_internals/1/refinement"
            ]
            .map(str::to_owned)
            .to_vec()
        );
        let repeated_spelling = refinement_internals(Some(&[row("R", &["a", "a"])]))
            .expect_err("repeated internal spelling");
        assert_eq!(
            paths(repeated_spelling),
            [
                "/lock/refinement_internals/0/internal/0",
                "/lock/refinement_internals/0/internal/1"
            ]
            .map(str::to_owned)
            .to_vec()
        );
        let repeated_dependency = dependency_selections(&[
            CheckedDependencySelection {
                identity: "lib".into(),
            },
            CheckedDependencySelection {
                identity: "lib".into(),
            },
        ])
        .expect_err("repeated dependency identity");
        assert_eq!(
            paths(repeated_dependency),
            [
                "/lock/dependency_selections/0",
                "/lock/dependency_selections/1"
            ]
            .map(str::to_owned)
            .to_vec()
        );
        let one_location =
            refinement_internals(Some(&[row("R", &[])])).expect_err("empty internal list");
        assert_eq!(
            paths(one_location),
            ["/lock/refinement_internals/0"].map(str::to_owned).to_vec()
        );
    }

    fn recursion_test_node(digit: char, group: Option<&str>) -> super::RawSemanticNodeV2 {
        serde_json::from_value(json!({
            "node_id": super::test_support::id(digit),
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "protocol",
            "semantic_form": "protocol_reference",
            "semantic_type": super::test_support::id('f'),
            "dependencies": [],
            "occurrences": [{"role": "expression", "ordinal": 0}],
            "recursion_group": group,
            "body": {"term": "reference", "target": super::test_support::id('e')},
        }))
        .expect("recursion-test node")
    }

    #[trace("FR-038-AC-364", "TC-048")]
    #[test]
    fn group_path_join_uses_only_a_sole_declaration() {
        let member = |digit: char, path: &str, declared: bool| {
            let mut node = recursion_test_node(digit, Some("group"));
            node.node_id.path = vec![super::CheckedNodePathSegment::Name(path.into())];
            if declared {
                node.declaration = Some(super::CheckedDeclaration {
                    qualified_name: vec![path.into()],
                });
            }
            node
        };

        let declared = member('a', "A", true);
        let anonymous = member('b', "A", false);
        assert!(
            validate_recursion_group_paths(
                &[declared.clone(), anonymous.clone()],
                &mut super::ReadContext::new(u64::MAX)
            )
            .is_ok()
        );
        assert_recursion_refusal(
            validate_recursion_group_paths(
                &[declared.clone(), member('b', "other", false)],
                &mut super::ReadContext::new(u64::MAX),
            ),
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            node_pointer(1).key("node_id").key("path").to_string(),
        );
        let mut owned_anonymous = member('b', "other", false);
        owned_anonymous.node_tag = "scalar_type".into();
        owned_anonymous.semantic_form = "dimension_equivalence".into();
        owned_anonymous.owner = Some(super::CheckedNodeOwner::Source {
            authority: "source".into(),
            identity: "equivalence".into(),
        });
        assert_recursion_refusal(
            validate_recursion_group_paths(
                &[declared.clone(), owned_anonymous],
                &mut super::ReadContext::new(u64::MAX),
            ),
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            node_pointer(1).key("node_id").key("path").to_string(),
        );

        // With no declared member the reader has no path anchor to invent.
        assert!(
            validate_recursion_group_paths(
                &[member('a', "first", false), member('b', "second", false),],
                &mut super::ReadContext::new(u64::MAX)
            )
            .is_ok()
        );
        // Several declared nodes each retain their own path, and an anonymous
        // member has no unique declared path to inherit.
        assert!(
            validate_recursion_group_paths(
                &[
                    declared,
                    member('c', "C", true),
                    member('b', "chosen", false),
                ],
                &mut super::ReadContext::new(u64::MAX)
            )
            .is_ok()
        );
    }

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn recursion_group_join_reserves_its_table_and_refusal() {
        let mut declared = recursion_test_node('a', Some("group"));
        declared.declaration = Some(super::CheckedDeclaration {
            qualified_name: vec!["group".into()],
        });
        let mut anonymous = recursion_test_node('b', Some("group"));
        anonymous.node_id.path = declared.node_id.path.clone();
        let mut nodes = vec![declared, anonymous];
        for malformed in [false, true] {
            if malformed {
                nodes[1].node_id.path = vec![super::CheckedNodePathSegment::Name("other".into())];
            }
            let run = |limit| {
                let mut budget = super::NativeJoinBudget::new(u64::MAX, limit);
                let result = {
                    let mut cx = super::ReadContext::over(&mut budget);
                    validate_recursion_group_paths(&nodes, &mut cx)
                };
                let storage = budget.storage().clone();
                drop(budget);
                assert_eq!(storage.live(), 0);
                result
            };
            let result = run(u64::MAX);
            assert_eq!(result.is_err(), malformed);
            let needed = smallest_allowance(|limit| run(limit) == result);
            assert!(needed > 0);
            assert_eq!(run(needed), result);
            assert!(workspace_limited(&run(needed - 1).unwrap_err()));
        }
    }

    /// The recursion-group join reserves its declared-member table from the
    /// caller's live storage before requesting it: the table's size admits and
    /// one byte under stops at the storage bound.
    #[trace("FR-038-AC-511", "TC-472")]
    #[test]
    fn recursion_group_join_reserves_its_table_before_requesting_it() {
        let mut declared = recursion_test_node('a', Some("group"));
        declared.declaration = Some(super::CheckedDeclaration {
            qualified_name: vec!["a".into()],
        });
        let mut anonymous = recursion_test_node('b', Some("group"));
        anonymous.node_id.path = declared.node_id.path.clone();
        let nodes = [declared, anonymous];
        let table = std::mem::size_of::<(&str, &super::CheckedNodeId)>() as u64;
        let run = |limit: u64| {
            let mut budget = super::NativeJoinBudget::new(u64::MAX, limit);
            super::validate_recursion_group_paths(&nodes, &mut ReadContext::over(&mut budget))
        };
        assert!(run(table).is_ok());
        assert_eq!(smallest_allowance(|limit| run(limit).is_ok()), table);
        assert!(workspace_limited(&run(table - 1).unwrap_err()));
    }

    /// The declaration-name check holds one entry per indexed node in a table it
    /// reserves first, and a duplicate declaration still refuses.
    #[trace("FR-038-AC-511", "TC-472")]
    #[test]
    fn declaration_names_reserve_their_holder_table_before_requesting_it() {
        let declare = |digit: char| {
            let mut node = recursion_test_node(digit, None);
            node.node_tag = "scalar_type".into();
            node.semantic_form = "dimension".into();
            node.node_id.path = vec![super::CheckedNodePathSegment::Name("same".into())];
            node.declaration = Some(super::CheckedDeclaration {
                qualified_name: vec!["same".into()],
            });
            node
        };
        let kinds = [CheckedNodeKind::ScalarType(super::ScalarTypeForm::Dimension); 2];
        let one = [declare('a')];
        fn index(nodes: &[super::RawSemanticNodeV2]) -> super::GraphIndex<'_> {
            nodes
                .iter()
                .enumerate()
                .map(|(position, node)| (&node.node_id, position))
                .collect()
        }
        let entry = std::mem::size_of::<(u8, super::DeclarationName<'_>)>() as u64;
        let run = |nodes: &[super::RawSemanticNodeV2], limit: u64| {
            let mut budget = super::NativeJoinBudget::new(u64::MAX, limit);
            super::validate_declaration_names(
                nodes,
                &kinds,
                &index(nodes),
                &mut ReadContext::over(&mut budget),
            )
        };
        assert!(run(&one, entry).is_ok());
        assert_eq!(smallest_allowance(|limit| run(&one, limit).is_ok()), entry);
        assert!(workspace_limited(&run(&one, entry - 1).unwrap_err()));
        // Two nodes of equal graph package and one name: the second holder
        // conflicts, whatever the table held.
        let mut second = declare('b');
        second.node_id.path = one[0].node_id.path.clone();
        let pair = [one[0].clone(), second];
        let conflict = run(&pair, u64::MAX);
        let Err(ValidationFailure::Refused(refusal)) = conflict else {
            panic!("a repeated declaration name refuses")
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::AmbiguousDeclaration
        );
    }

    fn assert_recursion_refusal(
        result: Result<(), ValidationFailure>,
        code: CheckedPackageRefusalCode,
        path: String,
    ) {
        let Err(ValidationFailure::Refused(refusal)) = result else {
            panic!("expected recursion refusal, got {result:?}");
        };
        assert_eq!(refusal.code, code);
        assert_eq!(
            refusal.loci[0].path.as_ref().map(ToString::to_string),
            Some(path)
        );
    }

    #[trace("FR-038-AC-241", "TC-048", "TC-946")]
    #[test]
    fn tc_946_recursion_groups_must_cover_exactly_a_cycle_component() {
        let mismatch = [
            recursion_test_node('a', Some("first")),
            recursion_test_node('b', Some("second")),
        ];
        let cycle = vec![
            vec![(1, EdgeSite::Reference(0))],
            vec![(0, EdgeSite::Reference(0))],
        ];
        let mut cx = ReadContext::new(u64::MAX);
        assert_recursion_refusal(
            validate_recursion(&mismatch, &cycle, &mut cx, &|_, _| {
                super::stage_storage::Path::root()
                    .key("semantic_graph")
                    .key("nodes")
                    .index(1)
                    .key("recursion_group")
                    .into()
            }),
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            node_pointer(1).key("recursion_group").to_string(),
        );

        let missing = [
            recursion_test_node('a', Some("shared")),
            recursion_test_node('b', None),
        ];
        let mut cx = ReadContext::new(u64::MAX);
        assert_recursion_refusal(
            validate_recursion(&missing, &cycle, &mut cx, &|_, _| {
                super::stage_storage::Path::root()
                    .key("semantic_graph")
                    .key("nodes")
                    .index(1)
                    .key("recursion_group")
                    .into()
            }),
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            node_pointer(1).to_string(),
        );

        let orphan = [recursion_test_node('c', Some("orphan"))];
        let mut cx = ReadContext::new(u64::MAX);
        assert_recursion_refusal(
            validate_recursion(&orphan, &[vec![]], &mut cx, &|_, _| {
                super::stage_storage::Path::root()
                    .key("semantic_graph")
                    .key("nodes")
                    .index(0)
                    .key("recursion_group")
                    .into()
            }),
            CheckedPackageRefusalCode::MalformedWire,
            node_pointer(0).key("recursion_group").to_string(),
        );
    }

    fn body_walk_cycle_node(
        digit: char,
        node_tag: &str,
        semantic_form: &str,
    ) -> super::RawSemanticNodeV2 {
        let mut node = recursion_test_node(digit, Some("shared"));
        node.node_tag = node_tag.into();
        node.semantic_form = semantic_form.into();
        node
    }

    fn assert_body_walk_cycle_refuses(
        nodes: &[super::RawSemanticNodeV2],
        adjacency: &[Vec<(usize, EdgeSite)>],
    ) {
        let mut cx = ReadContext::new(u64::MAX);
        let result = validate_recursion(nodes, adjacency, &mut cx, &|_, _| {
            super::stage_storage::Path::root()
                .key("semantic_graph")
                .key("nodes")
                .index(0)
                .key("body")
                .into()
        });
        let Err(ValidationFailure::Refused(refusal)) = result else {
            panic!("body-walk-only cycle must refuse, got {result:?}");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph
        );
        assert!(refusal.cause.is_none(), "cycle refusal has no cause");
        assert_eq!(
            refusal.loci[0].path.as_ref().map(ToString::to_string),
            Some(node_pointer(0).to_string())
        );
    }

    #[trace("FR-038-AC-638", "FR-322-AC-549")]
    #[test]
    fn record_value_self_cycle_refuses_even_with_recursion_group() {
        let nodes = [body_walk_cycle_node('a', "value", "record_value")];
        assert_body_walk_cycle_refuses(&nodes, &[vec![(0, EdgeSite::Reference(0))]]);
    }

    #[trace("FR-038-AC-638", "FR-322-AC-550")]
    #[test]
    fn tuple_option_cycle_refuses_at_first_structural_member() {
        let nodes = [
            body_walk_cycle_node('a', "value", "tuple_value"),
            body_walk_cycle_node('b', "value", "option_value"),
        ];
        let cycle = vec![
            vec![(1, EdgeSite::Reference(0))],
            vec![(0, EdgeSite::Reference(0))],
        ];
        assert_body_walk_cycle_refuses(&nodes, &cycle);
    }

    fn strict_reader_cycle_wire(form: &str) -> (Vec<u8>, usize) {
        use serde_json::Value;

        let package = super::composite_operands::tests::package();
        let mut wire = serde_json::to_value(package.wire.as_ref()).expect("fixture wire");
        let source = wire["lock"]["sources"][0].clone();
        let package_name = wire["name"].as_str().expect("package name").to_owned();
        let graph = wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("fixture nodes");
        let id_for = |tag: &str, form: &str| {
            graph
                .iter()
                .find(|node| node["node_tag"] == tag && node["semantic_form"] == form)
                .map(|node| node["node_id"].clone())
                .expect("fixture type node")
        };
        let record_type = id_for("composite_type", "record");
        let node_id = |name: &str| json!({"package":package_name.clone(),"path":["fixture",name],"ordinal":0});
        let mut added = Vec::<Value>::new();
        let mut source_rows = Vec::<Value>::new();
        let mut next_source_position = 100_u64;
        let mut add = |id: Value,
                       tag: &str,
                       semantic_form: &str,
                       semantic_type: Value,
                       occurrence: &str,
                       body: Value,
                       recursion_group: Option<&str>,
                       dependencies: Vec<Value>| {
            let position = graph.len() + added.len();
            let mut row = json!({
                "node_id":id,
                "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":tag,
                "semantic_form":semantic_form,
                "semantic_type":semantic_type,
                "dependencies":dependencies,
                "occurrences":[{"role":occurrence,"ordinal":0}],
                "body":body
            });
            if let Some(recursion_group) = recursion_group {
                row["recursion_group"] = json!(recursion_group);
            }
            source_rows.push(json!({
                "node_id":row["node_id"],
                "role":occurrence,
                "ordinal":0,
                "regions":[{"source":source.clone(),"start":next_source_position,"end":next_source_position+1}]
            }));
            next_source_position += 2;
            added.push(row);
            position
        };

        let expected_position = match form {
            "record_value" => {
                let id = node_id("record-self-cycle");
                add(
                    id.clone(),
                    "value",
                    form,
                    record_type,
                    "expression",
                    json!({"term":"aggregate","members":[{"term":"binding","name":"ready","value":{"term":"reference","target":id}}]}),
                    Some("shared"),
                    Vec::new(),
                )
            }
            "tuple_option" => {
                let tuple_type = node_id("tuple-type");
                let option_type = node_id("option-type");
                add(
                    tuple_type.clone(),
                    "composite_type",
                    "tuple",
                    tuple_type.clone(),
                    "generated",
                    json!({"term":"aggregate","members":[{"term":"reference","target":option_type}]}),
                    Some("shared-types"),
                    vec![option_type.clone()],
                );
                add(
                    option_type.clone(),
                    "composite_type",
                    "option",
                    option_type.clone(),
                    "generated",
                    json!({"term":"aggregate","members":[{"term":"reference","target":tuple_type}]}),
                    Some("shared-types"),
                    vec![tuple_type.clone()],
                );
                let tuple_value = node_id("a-tuple-cycle");
                let option_value = node_id("b-option-cycle");
                let tuple_position = add(
                    tuple_value.clone(),
                    "value",
                    "tuple_value",
                    tuple_type,
                    "expression",
                    json!({"term":"aggregate","members":[{"term":"reference","target":option_value}]}),
                    Some("shared"),
                    Vec::new(),
                );
                add(
                    option_value.clone(),
                    "value",
                    "option_value",
                    option_type,
                    "expression",
                    json!({"term":"aggregate","members":[{"term":"binding","name":"some","value":{"term":"reference","target":tuple_value}}]}),
                    Some("shared"),
                    Vec::new(),
                );
                tuple_position
            }
            _ => unreachable!("test selects a closed cycle fixture"),
        };

        let added_count = added.len();
        graph.extend(added);
        wire["semantic_graph"]["operand_rows"]
            .as_array_mut()
            .expect("fixture operand rows")
            .extend((0..added_count).map(|_| json!([])));
        wire["source_map"]
            .as_array_mut()
            .expect("fixture source map")
            .extend(source_rows);
        let bytes = super::test_support::canonical(&wire);
        // Capture the first cycle member's graph-array position before the
        // completed cycle nodes are appended.
        let expected = u64::try_from(expected_position).expect("fixture position fits u64");
        (
            bytes,
            usize::try_from(expected).expect("fixture position fits usize"),
        )
    }

    fn assert_strict_reader_cycle_refusal(form: &str) {
        let (bytes, expected_position) = strict_reader_cycle_wire(form);
        let result = super::CheckedPackageV2::read(
            &bytes,
            super::CheckedPackageReadLimits::bounded(),
            &crate::CheckedPackageEvidence::default(),
        );
        let super::CheckedPackageV2ReadResult::Refused(refusal) = result else {
            panic!("strict reader must refuse {form} cycle without admitting: {result:?}");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            "{form}: {refusal:?}"
        );
        assert!(refusal.cause.is_none(), "cycle refusal has no cause");
        assert_eq!(
            refusal.loci[0].path.as_ref().map(ToString::to_string),
            Some(node_pointer(expected_position).to_string())
        );
    }

    #[trace("FR-038-AC-638", "FR-322-AC-549", "FR-322-AC-550")]
    #[test]
    fn strict_reader_refuses_body_walk_cycle_packages_without_admitting() {
        assert_strict_reader_cycle_refusal("record_value");
        assert_strict_reader_cycle_refusal("tuple_option");
    }

    #[trace("FR-038-AC-149", "TC-226")]
    #[test]
    fn tc_226_large_group_stops_before_visiting_a_denied_edge() {
        const MEMBERS: usize = 100_000;
        let mut nodes = vec![recursion_test_node('a', Some("shared")); MEMBERS];
        for (position, node) in nodes.iter_mut().enumerate() {
            node.node_id.path = vec![super::CheckedNodePathSegment::Name(
                format!("member-{position}").into(),
            )];
        }
        let adjacency = (0..MEMBERS)
            .map(|position| vec![((position + 1) % MEMBERS, EdgeSite::Reference(0))])
            .collect::<Vec<_>>();
        let at = |vertex: usize, _: EdgeSite| {
            super::stage_storage::Position::from(
                super::stage_storage::Path::root()
                    .key("semantic_graph")
                    .key("nodes")
                    .index(vertex)
                    .key("body"),
            )
        };

        super::work_probe::reset();
        let mut exact = ReadContext::new(u64::MAX);
        validate_recursion(&nodes, &adjacency, &mut exact, &at).expect("large cycle admits");
        let minimum = exact.consumed();
        assert_eq!(minimum, MEMBERS as u64);
        assert_eq!(super::work_probe::visits_after_denial(), 0);

        super::work_probe::reset();
        let mut short = ReadContext::new(minimum - 1);
        let Err(ValidationFailure::Incomplete(incomplete)) =
            validate_recursion(&nodes, &adjacency, &mut short, &at)
        else {
            panic!("one unit less must stop at the first denied edge");
        };
        assert_eq!(incomplete.limit_kind, super::CheckedPackageLimit::Work);
        assert_eq!(incomplete.limit, minimum - 1);
        assert_eq!(incomplete.consumed, minimum);
        assert_eq!(
            incomplete.path,
            Some(at(MEMBERS - 1, EdgeSite::Reference(0)).build())
        );
        assert_eq!(super::work_probe::visits_after_denial(), 0);

        // Apply the continue-after-denial mutation to the actual Tarjan walk,
        // then restore normal propagation. The observer must detect the
        // unreserved edge visit that the production branch prevents.
        super::work_probe::reset();
        super::work_probe::continue_after_denial(true);
        let mut mutant = ReadContext::new(minimum - 1);
        validate_recursion(&nodes, &adjacency, &mut mutant, &at)
            .expect("test mutation deliberately ignores the denied charge");
        assert_eq!(super::work_probe::visits_after_denial(), 1);
        super::work_probe::reset();
    }

    fn tc_451_private_owned_wire() -> super::CheckedPackageWireV2 {
        let edition =
            json!({"role": "edition", "definition": {"authority": "test", "identity": "edition"}});
        serde_json::from_value(json!({
            "contract_version": super::CHECKED_PACKAGE_V2,
            "name": "test",
            "lock": {
                "sources": [], "edition": edition, "profile_selections": [],
                "definition_selections": [],
                "required_features": [], "dependency_selections": []
            },
            "semantic_graph": {"graph_version": "filament.checked-semantic-graph/v2", "nodes": [], "operand_rows": []},
            "source_map": [], "capability_report": [],
            "diagnostics": {"catalog": {"authority": "test", "identity": "diagnostics"}, "entries": []}
        }))
        .expect("private owned wire")
    }

    #[test]
    #[trace("FSpec-FR-464-AC-28")]
    fn protocol_requirement_occurrences_writer_preserves_presence_and_canonical_positions() {
        let wire = tc_451_private_owned_wire();
        let row = super::ProtocolRequirementOccurrenceRow {
            protocol: serde_json::from_value(super::test_support::id('p')).unwrap(),
            protocol_occurrence: super::CheckedOccurrence {
                role: super::CheckedOccurrenceRole::Declaration,
                ordinal: 0,
            },
            required_temporal: serde_json::from_value(super::test_support::id('t')).unwrap(),
            temporal_occurrence: super::CheckedOccurrence {
                role: super::CheckedOccurrenceRole::Claim,
                ordinal: 1,
            },
            requirement_position: 9_007_199_254_740_991,
            temporal_declaration_position: 9_007_199_254_740_990,
        };
        let write = |rows: Option<&[super::ProtocolRequirementOccurrenceRow]>| {
            super::encode_checked_package_v2_with_protocol_requirement_occurrences(
                &wire.name,
                &wire.lock,
                &wire.semantic_graph,
                super::CheckedPackageSourceCorrespondenceRef {
                    source_map: &wire.source_map,
                    refinement_step_rows: None,
                },
                super::CheckedPackageSidecarsRef {
                    temporal_clause_names: None,
                    claim_names: None,
                    operation_effects: None,
                    operation_bodies: None,
                    checked_term_data: None,
                    temporal_bindings: None,
                    schedulability_claims: None,
                },
                None,
                None,
                None,
                None,
                rows,
                &wire.capability_report,
                &wire.diagnostics,
                filament_canonical::Limits::new(u64::MAX),
            )
        };
        for rows in [None, Some(&[][..]), Some(std::slice::from_ref(&row))] {
            let bytes = write(rows).expect("canonical envelope");
            let decoded: super::CheckedPackageWireV2 =
                serde_json::from_slice(&bytes).expect("closed wire envelope");
            assert_eq!(decoded.protocol_requirement_occurrences.as_deref(), rows);
        }
        // The JSON member holds a u64. The canonical writer still enforces
        // the enclosing package's exact integer representation.
        let above_canonical_range: super::ProtocolRequirementOccurrenceRow = serde_json::from_value(
            json!({"protocol": row.protocol, "protocol_occurrence": row.protocol_occurrence,
                   "required_temporal": row.required_temporal, "temporal_occurrence": row.temporal_occurrence,
                   "requirement_position": u64::MAX, "temporal_declaration_position": 0}),
        )
        .expect("positions fit the wire row's JSON shape");
        assert!(matches!(
            write(Some(&[above_canonical_range])),
            Err(filament_canonical::Error::IntegerMagnitudeAboveMaximum(_))
        ));
    }

    /// Trace: FR-378-AC-5.
    #[test]
    fn writer_preserves_correlation_rows_and_their_order() {
        let control = super::test_support::id('b');
        let row = |canonical_index: u64, alias: &str, source_ordinal: u64| {
            json!({
                "control": control, "occurrence": {"role": "declaration", "ordinal": 0},
                "canonical_index": canonical_index, "alias": alias,
                "source_ordinal": source_ordinal
            })
        };
        // Reversed, repeated and unsorted on purpose: the writer neither sorts,
        // deduplicates nor derives rows.
        let authored: Vec<super::ProtocolCorrelationRow> = serde_json::from_value(json!([
            row(1, "holder", 2),
            row(0, "notice", 0),
            row(0, "notice", 0),
            row(1, "notice", 1)
        ]))
        .expect("closed rows");
        let wire = tc_451_private_owned_wire();
        for rows in [None, Some(Vec::new()), Some(authored.clone())] {
            let bytes = super::encode_checked_package_v2_with_protocol_correlation_occurrences(
                &wire.name,
                &wire.lock,
                &wire.semantic_graph,
                super::CheckedPackageSourceCorrespondenceRef {
                    source_map: &wire.source_map,
                    refinement_step_rows: None,
                },
                super::CheckedPackageSidecarsRef {
                    temporal_clause_names: None,
                    claim_names: None,
                    operation_effects: None,
                    operation_bodies: None,
                    checked_term_data: None,
                    temporal_bindings: None,
                    schedulability_claims: None,
                },
                None,
                rows.as_deref(),
                &wire.capability_report,
                &wire.diagnostics,
                filament_canonical::Limits::new(u64::MAX),
            )
            .expect("canonical envelope");
            let written: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
            match &rows {
                None => assert!(written.get("protocol_correlation_occurrences").is_none()),
                Some(rows) => {
                    let member = &written["protocol_correlation_occurrences"];
                    assert_eq!(member.as_array().map(Vec::len), Some(rows.len()));
                    let read: Vec<super::ProtocolCorrelationRow> =
                        serde_json::from_value(member.clone()).expect("rows read back");
                    assert_eq!(&read, rows, "rows and their order survive the writer");
                }
            }
        }
    }

    /// Trace: FR-038-AC-117.
    /// Provenance: IR-1196, FSL FR-264-AC-1.
    #[test]
    fn deep_node_and_package_debug_write_each_node_once_on_a_small_stack() {
        std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(|| {
                const CHAIN_LEN: usize = 100_000;
                let mut key = std::sync::Arc::new(super::test_support::node_id('a'));
                let mut keys = vec![std::sync::Arc::clone(&key)];
                for ordinal in 1..=CHAIN_LEN {
                    key = std::sync::Arc::new(super::CheckedNodeId {
                        package: "test".into(),
                        path: vec![super::CheckedNodePathSegment::Node(key)],
                        ordinal: u64::try_from(ordinal).expect("depth fits u64"),
                    });
                    keys.push(std::sync::Arc::clone(&key));
                }

                let node_debug = format!("{key:?}");
                assert_eq!(node_debug.matches("package: ").count(), CHAIN_LEN + 1);
                assert_eq!(node_debug.matches("Node(#").count(), CHAIN_LEN);
                assert!(node_debug.len() < CHAIN_LEN * 100);
                drop(node_debug);
                drop(key);

                let wire = tc_451_private_owned_wire();
                let package = super::CheckedPackageV2 {
                    correlation: Default::default(),
                    protocol_requirement_joins: crate::checked_package::v2::retained_vector(
                        Vec::new(),
                    ),
                    schedulability_claim_index: crate::checked_package::v2::retained_vector(
                        Vec::new(),
                    ),
                    monitor_plan_index: crate::checked_package::v2::retained_vector(Vec::new()),
                    terminal_rows: std::sync::Arc::new(Vec::new()),
                    probabilistic_claims: std::sync::Arc::new(Vec::new()),
                    timed_model_roots: crate::checked_package::v2::retained_vector(Vec::new()),
                    node_index: std::sync::Arc::new(Default::default()),
                    structural_keys: super::retained_vector(keys),
                    slot_view: Default::default(),
                    source_index: std::sync::Arc::new(Default::default()),
                    lowering_facts: crate::checked_package::v2::retained_vector(Vec::new()),
                    wire: std::sync::Arc::new(wire),
                    kinds: std::sync::Arc::new(Vec::new()),
                    bytes: 0,
                    models: std::sync::Arc::new(Default::default()),
                    selected_documents: std::sync::Arc::new(Vec::new()),
                    direct_dependencies: Vec::new(),
                    closure_index: Default::default(),
                    catalog: crate::checked_package::v2::operation_catalog::owned_operation_catalog(
                    ),
                    use_location_roots: None,
                    admission_binding: Default::default(),
                }
                .retain_original_admission();
                let package_debug = format!("{package:?}");
                assert_eq!(package_debug.matches("package: ").count(), CHAIN_LEN + 1);
                assert_eq!(package_debug.matches("Node(#").count(), CHAIN_LEN);
                assert!(package_debug.contains("roots: [#0, #1, #2"));
                assert!(package_debug.len() < CHAIN_LEN * 110);
            })
            .expect("small-stack thread spawns")
            .join()
            .expect("small-stack Debug completes");
    }

    #[trace("TC-451", "FR-051-AC-1", "FR-051-AC-4", "FR-051-AC-5")]
    #[test]
    fn tc_451_borrowed_encoder_equals_private_owned_wire_bytes() {
        let node = super::test_support::id('b');
        let occurrence = json!({"role": "expression", "ordinal": 0});
        let mut populated = json!({
            "equality_decisions": [{
                "application": node, "occurrence": occurrence, "term_path": [],
                "operator": "equal", "schedule": "text",
                "left": {"operand": 0, "source_type": node, "conversion_target": null},
                "right": {"operand": 1, "source_type": node, "conversion_target": null},
                "units": [], "enum_members": []
            }],
            "protocol_locations": [{
                "application": node, "occurrence": occurrence, "term_ordinal": 0,
                "location": {"origin": {"kind": "type_declaration", "name": "Record"}, "path": [1]}
            }],
            "dispatch_tables": [{
                "application": node, "occurrence": occurrence,
                "operation": {"declaring": node, "operation": "run"},
                "context": node,
                "candidates": [
                    {
                        "selected_operation": {"declaring": node, "operation": "run"},
                        "selection_key": {"owner_effective_type": null,
                            "original": {"package": "test", "node": "Zeta"}},
                        "operation_body": node, "effective_precondition": null
                    },
                    {
                        "selected_operation": {"declaring": node, "operation": "run"},
                        "selection_key": {"owner_effective_type": null,
                            "original": {"package": "test", "node": "Alpha"}},
                        "operation_body": node, "effective_precondition": node
                    }
                ]
            }],
            "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims": []
        });
        let mut next_equality = populated["equality_decisions"][0].clone();
        next_equality["occurrence"]["ordinal"] = json!(1);
        populated["equality_decisions"]
            .as_array_mut()
            .expect("equality array")
            .insert(0, next_equality);
        let mut next_location = populated["protocol_locations"][0].clone();
        next_location["term_ordinal"] = json!(1);
        populated["protocol_locations"]
            .as_array_mut()
            .expect("location array")
            .insert(0, next_location);

        let empty = json!({
            "equality_decisions": [], "protocol_locations": [], "dispatch_tables": [], "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims": []
        });
        let mut wire = tc_451_private_owned_wire();
        for sidecar in [None, Some(empty), Some(populated)] {
            wire.checked_term_data =
                sidecar.map(|value| serde_json::from_value(value).expect("closed sidecar"));
            let bytes = super::encode_checked_package_v2(
                &wire.name,
                &wire.lock,
                &wire.semantic_graph,
                super::CheckedPackageSourceCorrespondenceRef {
                    source_map: &wire.source_map,
                    refinement_step_rows: wire.refinement_step_rows.as_deref(),
                },
                super::CheckedPackageSidecarsRef {
                    temporal_clause_names: wire.temporal_clause_names.as_deref(),
                    claim_names: wire.claim_names.as_deref(),
                    operation_effects: wire.operation_effects.as_deref(),
                    operation_bodies: wire.operation_bodies.as_deref(),
                    checked_term_data: wire.checked_term_data.as_ref(),
                    temporal_bindings: wire.temporal_bindings.as_deref(),
                    schedulability_claims: wire.schedulability_claims.as_deref(),
                },
                &wire.capability_report,
                &wire.diagnostics,
                filament_canonical::Limits::new(u64::MAX),
            )
            .expect("canonical envelope");
            let owned_bytes = serde_json::to_vec(&serde_json::to_value(&wire).expect("wire value"))
                .expect("private wire bytes");
            assert_eq!(bytes, owned_bytes);
        }
    }

    #[trace("TC-451", "FR-051-AC-7", "FR-038-AC-400")]
    #[test]
    fn tc_451_schedulability_rows_match_private_wire_without_normalization() {
        let mut wire = tc_451_private_owned_wire();
        let declaration: super::CheckedNodeId =
            serde_json::from_value(super::test_support::id('b')).expect("producer identity");
        wire.operation_effects = Some(vec![super::CheckedOperationEffectRow {
            document: "test/effects".into(),
            declaring: declaration.clone(),
            operation: "run".into(),
            effect: super::CheckedOperationEffect {
                modifies: Vec::new(),
                creates: Vec::new(),
                deletes: Vec::new(),
                deletes_scoped: Vec::new(),
            },
            provenance: super::CheckedOperationEffectProvenance {
                origin: super::CheckedOperationEffectOrigin::ModelDocumentOperationFrame,
                member: "run".into(),
            },
        }]);
        let rows = vec![
            super::CheckedSchedulabilityClaimRow {
                declaration: declaration.clone(),
                occurrence: 9,
                task_set: "Tasks".into(),
                release_bindings: vec![super::CheckedSchedulabilityReleaseBinding {
                    task_name: "worker".into(),
                    selected_model_identity: "model:one".into(),
                    operation_declaring_identity: declaration.clone(),
                    operation_member: "step".into(),
                }],
                mode_switch_bindings: Vec::new(),
            },
            super::CheckedSchedulabilityClaimRow {
                declaration,
                occurrence: 2,
                task_set: "Tasks".into(),
                release_bindings: Vec::new(),
                mode_switch_bindings: Vec::new(),
            },
        ];
        for rows in [None, Some(Vec::new()), Some(rows)] {
            wire.schedulability_claims = rows;
            let bytes = super::encode_checked_package_v2(
                &wire.name,
                &wire.lock,
                &wire.semantic_graph,
                super::CheckedPackageSourceCorrespondenceRef {
                    source_map: &wire.source_map,
                    refinement_step_rows: wire.refinement_step_rows.as_deref(),
                },
                super::CheckedPackageSidecarsRef {
                    temporal_clause_names: wire.temporal_clause_names.as_deref(),
                    claim_names: wire.claim_names.as_deref(),
                    operation_effects: wire.operation_effects.as_deref(),
                    operation_bodies: wire.operation_bodies.as_deref(),
                    checked_term_data: wire.checked_term_data.as_ref(),
                    temporal_bindings: wire.temporal_bindings.as_deref(),
                    schedulability_claims: wire.schedulability_claims.as_deref(),
                },
                &wire.capability_report,
                &wire.diagnostics,
                filament_canonical::Limits::new(u64::MAX),
            )
            .expect("producer rows encode unchanged");
            let expected =
                serde_json::to_vec(&serde_json::to_value(&wire).expect("private envelope"))
                    .expect("canonical value");
            assert_eq!(bytes, expected);
            if wire
                .schedulability_claims
                .as_ref()
                .is_none_or(|rows| !rows.is_empty())
            {
                let document =
                    std::sync::Arc::new(filament_canonical::read(&bytes, u64::MAX).expect("reads"));
                let (decoded, _) = super::intake::decode_borrowed_wire(
                    &document,
                    &mut super::NativeJoinBudget::unlimited(),
                )
                .expect("closed intake");
                assert_eq!(decoded.schedulability_claims, wire.schedulability_claims);
                assert_eq!(decoded.operation_effects, wire.operation_effects);
            }
        }
    }

    #[trace("TC-451", "FR-051-AC-4")]
    #[test]
    fn tc_451_deep_borrowed_envelope_equals_private_owned_wire_on_a_small_stack() {
        fn nested(depth: usize) -> serde_json::Value {
            let mut value = serde_json::Value::Null;
            for _ in 0..depth {
                value = serde_json::Value::Array(vec![value]);
            }
            value
        }

        let mut wire = tc_451_private_owned_wire();
        let node_id = super::test_support::id('b');
        let node: CheckedSemanticNodeV2 = serde_json::from_value(json!({
            "node_id": node_id.clone(),
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "test", "semantic_form": "test",
            "semantic_type": node_id, "dependencies": [], "occurrences": [],
            "body": {"term":"aggregate","members":[]}
        }))
        .expect("shallow graph node");
        wire.semantic_graph.nodes.push(node);

        let (expected, actual) = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || -> Result<_, filament_canonical::Error> {
                const DEEP: usize = 100_000;
                // The typed private wire supplies every envelope field. Build
                // its JSON value while bodies are shallow, then place deep
                // bodies without recursive serde serialization.
                let mut private_wire_value =
                    serde_json::to_value(&wire).expect("private owned wire value");
                let mut expected_body = serde_json::Map::new();
                expected_body.insert("term".into(), json!("literal"));
                expected_body.insert("type".into(), node_id.clone());
                expected_body.insert("value_kind".into(), json!("integer"));
                expected_body.insert("value".into(), nested(DEEP));
                private_wire_value["semantic_graph"]["nodes"][0]["body"] =
                    serde_json::Value::Object(expected_body);
                wire.semantic_graph.nodes[0].body = super::CheckedTerm::Literal {
                    type_id: super::test_support::node_id('b'),
                    value_kind: super::LiteralKind::Integer,
                    value: {
                        let mut deep = nested(DEEP);
                        let bytes = filament_canonical::to_vec(
                            &deep,
                            filament_canonical::Limits::new(u64::MAX),
                        )
                        .expect("deep canonical bytes");
                        let held = super::CheckedJson::from_canonical_bytes(&bytes, u64::MAX)
                            .expect("a deep value");
                        filament_canonical::drop_value(std::mem::take(&mut deep));
                        held
                    },
                };

                let result = (|| {
                    let ceiling = 1_000_000;
                    let limits = filament_canonical::Limits::new(ceiling);
                    let expected = filament_canonical::to_vec(&private_wire_value, limits)?;
                    let actual = super::encode_checked_package_v2(
                        &wire.name,
                        &wire.lock,
                        &wire.semantic_graph,
                        super::CheckedPackageSourceCorrespondenceRef {
                            source_map: &wire.source_map,
                            refinement_step_rows: wire.refinement_step_rows.as_deref(),
                        },
                        super::CheckedPackageSidecarsRef {
                            temporal_clause_names: wire.temporal_clause_names.as_deref(),
                            claim_names: wire.claim_names.as_deref(),
                            operation_effects: wire.operation_effects.as_deref(),
                            operation_bodies: wire.operation_bodies.as_deref(),
                            checked_term_data: wire.checked_term_data.as_ref(),
                            temporal_bindings: wire.temporal_bindings.as_deref(),
                            schedulability_claims: wire.schedulability_claims.as_deref(),
                        },
                        &wire.capability_report,
                        &wire.diagnostics,
                        limits,
                    )?;
                    Ok((expected, actual))
                })();

                filament_canonical::drop_value(std::mem::take(&mut private_wire_value));
                result
            })
            .expect("small-stack thread spawns")
            .join()
            .expect("small-stack thread completes")
            .expect("deep private and borrowed envelopes encode");
        assert_eq!(actual, expected);
    }

    /// The body-root literal exemption is a graph-stage rule after key
    /// authentication; nested literal, reference and result-type sites keep
    /// their cycle edges even on a self-typed node.
    #[trace("TC-048", "FR-038-AC-18")]
    #[test]
    fn tc_048_only_a_self_typed_body_root_literal_omits_its_cycle_edge() {
        let id = super::test_support::node_id('a');
        let typed = serde_json::to_value(&id).expect("node id");
        let bodies = [
            (
                json!({"term":"literal", "type":typed, "value_kind":"integer", "value":1}),
                false,
            ),
            (
                json!({"term":"aggregate", "members":[{"term":"literal", "type":typed, "value_kind":"integer", "value":1}]}),
                true,
            ),
            (
                json!({"term":"aggregate", "members":[{"term":"binding", "name":"x", "value":{"term":"literal", "type":typed, "value_kind":"integer", "value":1}}]}),
                true,
            ),
            (json!({"term":"reference", "target":typed}), true),
        ];
        for (body, requires_edge) in bodies {
            let mut sites = Vec::new();
            validate_value_body(
                CheckedNodeKind::Expression(ExpressionForm::Reference),
                &body,
                &Trail::Base(&[Step::Key("body")]),
                &mut |target, site, _, _, _| {
                    if target == id {
                        sites.push(site);
                    }
                    Ok(())
                },
            )
            .expect("closed body");
            assert_eq!(sites.len(), 1);
            let has_edge = reference_requires_cycle_edge(0, 0, 0, sites[0]);
            assert_eq!(has_edge, requires_edge);
            let node: super::RawSemanticNodeV2 = serde_json::from_value(json!({
                "node_id":typed,
                "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"expression",
                "semantic_form":"reference",
                "semantic_type":typed,
                "dependencies":[],
                "occurrences":[{"role":"generated", "ordinal":0}],
                "body":body,
            }))
            .expect("graph-stage node");
            let adjacency = if has_edge {
                vec![vec![(0, EdgeSite::Reference(0))]]
            } else {
                vec![vec![]]
            };
            let mut cx = ReadContext::new(u64::MAX);
            let result = validate_recursion(&[node], &adjacency, &mut cx, &|_, _| {
                super::stage_storage::Path::root()
                    .key("semantic_graph")
                    .key("nodes")
                    .index(0)
                    .key("body")
                    .into()
            });
            if requires_edge {
                let Err(ValidationFailure::Refused(refusal)) = result else {
                    panic!("a nonexempt self-reference must refuse");
                };
                assert_eq!(
                    refusal.code,
                    CheckedPackageRefusalCode::InvalidSemanticGraph
                );
                assert_eq!(refusal.loci[0].path.clone(), Some(node_pointer(0)));
            } else {
                assert!(result.is_ok(), "the body-root literal is exempt");
            }
        }
        let root_literal = ReferenceSite {
            member: ReferenceMember::Type,
            is_body_root: true,
        };
        assert!(!reference_requires_cycle_edge(0, 0, 0, root_literal));
        assert!(reference_requires_cycle_edge(0, 1, 0, root_literal));
        assert!(reference_requires_cycle_edge(0, 0, 1, root_literal));
        for site in [
            ReferenceSite {
                is_body_root: false,
                ..root_literal
            },
            ReferenceSite {
                member: ReferenceMember::Target,
                is_body_root: true,
            },
            ReferenceSite {
                member: ReferenceMember::ResultType,
                is_body_root: true,
            },
        ] {
            assert!(reference_requires_cycle_edge(0, 0, 0, site));
        }
    }

    /// The members `classify_dependency_entry_shape` treats as required are
    /// exactly the members of `CheckedDependencySelection`.
    #[test]
    fn dependency_selection_required_members_match_the_type() {
        let entry = CheckedDependencySelection {
            identity: "a".into(),
        };
        let value = serde_json::to_value(entry).expect("serializes");
        let mut members: Vec<&str> = value
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        let mut required = DEPENDENCY_SELECTION_MEMBERS.to_vec();
        members.sort_unstable();
        required.sort_unstable();
        assert_eq!(members, required);
    }

    /// `BodyBindingRules`: exactly one kind, `state`/`frame`, has the frame
    /// reference-triple body; every other kind's body is a `SemanticTerm`.
    #[test]
    fn exactly_one_kind_has_a_frame_body() {
        let frames = CheckedNodeKind::all()
            .into_iter()
            .filter(|kind| body_grammar(*kind) == BodyGrammar::Frame)
            .collect::<Vec<_>>();
        assert_eq!(frames, [CheckedNodeKind::State(StateForm::Frame)]);
    }

    /// FR-346: exactly one kind, `correspondence`/`abstraction_relation`, has
    /// the abstraction relation body.
    #[trace("TC-225", "FR-346-AC-2")]
    #[test]
    fn tc_225_exactly_one_kind_has_an_abstraction_relation_body() {
        let relations = CheckedNodeKind::all()
            .into_iter()
            .filter(|kind| body_grammar(*kind) == BodyGrammar::AbstractionRelation)
            .collect::<Vec<_>>();
        assert_eq!(
            relations,
            [CheckedNodeKind::Correspondence(
                CorrespondenceForm::AbstractionRelation
            )]
        );
    }
}

#[cfg(test)]
mod admitted_document_bridge_tests {
    use super::*;
    use ix_trace_rs::trace;
    use serde_json::json;

    #[trace("TC-472", "FR-038-AC-504")]
    #[test]
    fn admitted_document_bridge_reserves_retention_and_preserves_operand_rows() {
        let cases = [
            (
                CheckedNodeKind::Expression(ExpressionForm::Reference),
                json!({"term":"reference","target":{"package":"fixture","path":[{"operand":0}],"ordinal":0}}),
            ),
            (
                CheckedNodeKind::ScalarType(ScalarTypeForm::Dimension),
                json!({"term":"dimension","base":true,"terms":[]}),
            ),
            (
                CheckedNodeKind::ScalarType(ScalarTypeForm::Unit),
                json!({"term":"unit",
                "dimension_node_id":{"package":"fixture","path":[{"operand":0}],"ordinal":0},
                "target_unit_node_id":null,"scale":{"numerator":"1","denominator":"1"},
                "offset":{"numerator":"0","denominator":"1"}}),
            ),
            (
                CheckedNodeKind::Correspondence(CorrespondenceForm::ImplementationGuarantee),
                json!({"term":"implementation_guarantee",
                "clause":{"package":"fixture","path":[{"operand":0}],"ordinal":0},
                "relation":{"package":"fixture","path":[{"operand":0}],"ordinal":0},
                "initial":["begin"],"progress":[],"environment":[]}),
            ),
            (
                CheckedNodeKind::Correspondence(CorrespondenceForm::ComponentComposition),
                json!({"term":"component_composition",
                "rule":"interface","composition_profile":null,"components":[],"guarantees":[],"relies":[],"liveness_dependencies":[],"supplies":[],"environment":[]}),
            ),
        ];
        for (kind, wire) in cases {
            let body = CheckedJson::from_value(&wire).expect("fixture document");
            let run = |limit| {
                let mut budget = NativeJoinBudget::new(u64::MAX, limit);
                let mut cx = ReadContext::over(&mut budget);
                cx.at_node(7, "body");
                decode_admitted_body(kind, &body, &[CheckedOperandEntry::Node(19)], 7, &mut cx)
            };
            let term = run(u64::MAX).expect("closed body");
            match kind {
                CheckedNodeKind::Expression(ExpressionForm::Reference) => {
                    let CheckedTerm::Reference { target } = &term else {
                        panic!("retained reference");
                    };
                    assert_eq!(target.path, [CheckedNodePathSegment::Index(19)]);
                }
                CheckedNodeKind::ScalarType(ScalarTypeForm::Dimension) => {
                    let CheckedTerm::NominalBody(body) = &term else {
                        panic!("retained dimension");
                    };
                    let identity::NominalBodyKind::Dimension { base, terms } = body.kind() else {
                        panic!("dimension body");
                    };
                    assert!(*base);
                    assert!(terms.is_empty());
                }
                CheckedNodeKind::ScalarType(ScalarTypeForm::Unit) => {
                    let CheckedTerm::NominalBody(body) = &term else {
                        panic!("retained unit");
                    };
                    let identity::NominalBodyKind::Unit {
                        dimension_node_id,
                        target_unit_node_id,
                        ..
                    } = body.kind()
                    else {
                        panic!("unit body");
                    };
                    assert_eq!(dimension_node_id.path, [CheckedNodePathSegment::Index(19)]);
                    assert!(target_unit_node_id.is_none());
                }
                CheckedNodeKind::Correspondence(CorrespondenceForm::ImplementationGuarantee) => {
                    let CheckedTerm::ImplementationGuarantee {
                        clause,
                        relation,
                        initial,
                        progress,
                        environment,
                    } = &term
                    else {
                        panic!("typed guarantee");
                    };
                    assert_eq!(clause.path, [CheckedNodePathSegment::Index(19)]);
                    assert_eq!(relation.path, [CheckedNodePathSegment::Index(19)]);
                    assert_eq!(
                        initial.iter().map(AsRef::as_ref).collect::<Vec<&str>>(),
                        ["begin"]
                    );
                    assert!(progress.is_empty() && environment.is_empty());
                }
                CheckedNodeKind::Correspondence(CorrespondenceForm::ComponentComposition) => {
                    let CheckedTerm::ComponentComposition {
                        rule,
                        composition_profile,
                        components,
                        guarantees,
                        relies,
                        liveness_dependencies,
                        supplies,
                        environment,
                    } = &term
                    else {
                        panic!("typed composition");
                    };
                    assert_eq!(rule.as_ref(), "interface");
                    assert!(composition_profile.is_none());
                    assert!(
                        components.is_empty()
                            && guarantees.is_empty()
                            && relies.is_empty()
                            && liveness_dependencies.is_empty()
                            && supplies.is_empty()
                            && environment.is_empty()
                    );
                }
                _ => panic!("unexpected test kind"),
            }
            let needed = smallest_allowance(|limit| run(limit).is_ok());
            assert!(needed > 0, "{kind:?}");
            assert_eq!(run(needed).expect("smallest allowance"), term);
            assert!(
                workspace_limited(&run(needed - 1).unwrap_err()),
                "one short: {kind:?}"
            );
        }
    }

    #[trace("TC-472", "FR-038-AC-512")]
    #[test]
    fn malformed_nominal_bridge_preserves_the_body_member_refusal() {
        let body = CheckedJson::from_value(&json!({"term":"unit",
            "dimension_node_id":{"package":"fixture","path":["Time"],"ordinal":0},
            "target_unit_node_id":null,"scale":{"numerator":1,"denominator":"1"},
            "offset":{"numerator":"0","denominator":"1"}}))
        .expect("document");
        let failure = decode_admitted_body(
            CheckedNodeKind::ScalarType(ScalarTypeForm::Unit),
            &body,
            &[],
            3,
            &mut ReadContext::new(u64::MAX),
        )
        .expect_err("malformed scalar");
        assert!(matches!(failure,ValidationFailure::Refused(refusal)
            if refusal.code==CheckedPackageRefusalCode::MalformedWire && refusal.primary_path().is_some_and(|path|path.as_str()=="/semantic_graph/nodes/3/body/scale/numerator")));
    }
    #[trace("TC-472", "FR-038-AC-512")]
    #[test]
    fn lock_duration_partial_defers_shape_refusal_but_propagates_storage_stop() {
        let malformed = serde_json::json!({"term":"unit","dimension_node_id":{},"target_unit_node_id":null,
            "scale":{"numerator":"1","denominator":"1"},"offset":{"numerator":"0","denominator":"1"}});
        let id = test_support::node_id('1');
        let nodes = [CheckedSemanticNodeV2 {
            node_id: id.clone(),
            schema_version: "test".into(),
            node_tag: "scalar_type".into(),
            semantic_form: "unit".into(),
            semantic_type: id,
            dependencies: vec![],
            occurrences: vec![],
            recursion_group: None,
            declaration: None,
            owner: None,
            owner_model: None,
            check_mode: None,
            body: (),
        }];
        let bodies =
            graph_storage::OwnedBodies::of_values(std::slice::from_ref(&malformed), vec![vec![]]);
        let run = |limit| {
            let mut budget = NativeJoinBudget::new(u64::MAX, limit);
            let mut cx = ReadContext::over(&mut budget);
            bodies.attach(&mut cx);
            identity::duration_terms(&nodes, &mut cx)
        };
        assert!(run(u64::MAX).expect("shape is deferred")[0].is_none());
        assert!(matches!(run(0), Err(ref failure) if workspace_limited(failure)));
        let handle = CheckedJson::from_value(&malformed).expect("document");
        assert!(
            matches!(decode_admitted_body(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit),&handle,&[],0,&mut ReadContext::new(u64::MAX)),
            Err(ValidationFailure::Refused(refusal)) if refusal.code==CheckedPackageRefusalCode::MalformedWire)
        );
    }
}

#[cfg(test)]
mod imported_check_mode_tests {
    use super::*;
    use ix_trace_rs::trace;
    use std::sync::Arc;

    #[trace("TC-048", "FR-038-AC-558")]
    #[test]
    fn an_imported_function_node_matches_only_at_the_selected_check_mode() {
        let id = test_support::node_id('1');
        let body = CheckedJson::from_value(&serde_json::json!({"term":"aggregate","members":[]}))
            .expect("body document");
        let node = |mode| RawSemanticNodeV2 {
            node_id: id.clone(),
            schema_version: GRAPH_V2.into(),
            node_tag: "function".into(),
            semantic_form: "pure_function".into(),
            semantic_type: id.clone(),
            dependencies: vec![],
            occurrences: vec![],
            recursion_group: None,
            declaration: None,
            owner: None,
            owner_model: None,
            check_mode: Some(mode),
            body: body.clone(),
        };
        let keys = vec![Arc::new(id.clone())];
        let matches = |imported: CheckMode, selected: CheckMode| {
            imported_node_matches(
                &node(imported),
                &node(selected),
                TermNode::of(&body),
                &keys,
                &keys,
                &[],
                &[],
                &mut ReadContext::new(u64::MAX),
            )
            .expect("comparison")
        };
        assert!(matches(CheckMode::Linked, CheckMode::Linked));
        assert!(matches(CheckMode::Kernel, CheckMode::Kernel));
        assert!(!matches(CheckMode::Linked, CheckMode::Kernel));
        assert!(!matches(CheckMode::Kernel, CheckMode::Linked));
    }
}

#[cfg(test)]
mod missing_claim_sidecar_tests {
    use super::*;
    use ix_trace_rs::trace;

    #[trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn missing_claim_sidecar_reserves_its_refusal_and_stops_before_allocation() {
        let claim = [CheckedNodeKind::Claim(ClaimForm::ProbabilisticClaim)];
        let run = |kinds: &[CheckedNodeKind], limit| {
            let mut budget = NativeJoinBudget::new(u64::MAX, limit);
            let result = {
                let mut cx = ReadContext::over(&mut budget);
                require_probabilistic_sidecar(kinds, &mut cx)
            };
            (result, budget)
        };
        let (ordinary, budget) = run(&[], 0);
        assert_eq!(ordinary, Ok(()));
        assert_eq!(budget.read_allocation_mark(), 0);
        let (missing, _) = run(&claim, u64::MAX);
        assert!(matches!(&missing, Err(ValidationFailure::Refused(refusal))
            if refusal.code == CheckedPackageRefusalCode::InvalidPackage
                && refusal.cause == Some(CheckedPackageRefusalCause::InvalidValue)
                && refusal.primary_path().is_some_and(|path| path.as_str() == "/checked_term_data")));
        let needed = smallest_allowance(|limit| run(&claim, limit).0 == missing);
        assert!(needed > 0);
        let (exact, _) = run(&claim, needed);
        assert_eq!(exact, missing);
        let (short, budget) = run(&claim, needed - 1);
        assert!(workspace_limited(&short.unwrap_err()));
        assert_eq!(budget.read_allocation_mark(), 0);
        assert_eq!(
            budget.denial_locus(),
            Some(NativeJoinLocus {
                source: NativeJoinLocusSource::PackageRead(PackageReadStage::CheckedTermData, 0),
                form: "diagnostic",
            })
        );
        assert_eq!(budget.visits(), 0);
    }
}

#[cfg(test)]
mod retained_fixture;
#[cfg(test)]
use retained_fixture::{retained_node_index, retained_source_index, retained_vector};

#[cfg(test)]
mod namespace_fault_storage_tests {
    use super::*;
    use ix_trace_rs::trace;
    use serde_json::json;

    #[trace("TC-472", "FR-038-AC-504", "FR-038-AC-510", "FR-038-AC-511")]
    #[test]
    fn foreign_namespace_fault_is_reserved_before_materialization_and_keeps_work_order() {
        reserved_graph_fault(false);
    }

    #[trace("TC-472", "FR-038-AC-510", "FR-038-AC-511")]
    #[test]
    fn duplicate_id_fault_is_reserved_after_the_graph_visit() {
        reserved_graph_fault(true);
    }

    fn reserved_graph_fault(duplicate: bool) {
        let id = test_support::id('a');
        let definition = json!({"authority":"test", "identity":"edition"});
        // No selected dependency owns this otherwise well-formed foreign ID.
        // The namespace fault precedes this node's graph visit and body checks.
        let mut wire: RawCheckedPackageWireV2 = serde_json::from_value(json!({
            "contract_version": CHECKED_PACKAGE_V2, "name":"local",
            "lock":{"sources":[],"edition":{"role":"edition","definition":definition},
                "profile_selections":[],"definition_selections":[],
                "required_features":[],"dependency_selections":[]},
            "semantic_graph":{"graph_version":"filament.checked-semantic-graph/v2",
                "operand_rows":[[]],"nodes":[{"node_id":id,
                    "schema_version":"filament.checked-semantic-graph/v2",
                    "node_tag":"scalar_type","semantic_form":"boolean",
                    "semantic_type":id,"dependencies":[],"occurrences":[{"role":"type","ordinal":0}],
                    "body":{"term":"aggregate","members":[]}}]},
            "source_map":[],"capability_report":[],
            "diagnostics":{"catalog":definition,"entries":[]}
        })).expect("closed graph input");
        if duplicate {
            wire.name = "test".into();
            wire.semantic_graph
                .nodes
                .push(wire.semantic_graph.nodes[0].clone());
            wire.semantic_graph.operand_rows.push(Vec::new());
        }
        // Two graph visits plus the first node's aggregate-body visit.
        let expected_work = if duplicate { 3 } else { 0 };
        let catalog = operation_catalog::read_catalog(operation_catalog::CATALOG_BYTES).unwrap();
        let dependencies = SuppliedDependencies::default();
        let evidence = CheckedPackageEvidence::default();
        let bodies: Vec<_> = wire
            .semantic_graph
            .nodes
            .iter()
            .map(|node| node.body.clone())
            .collect();
        let run = |budget: &mut NativeJoinBudget| match validate_graph(
            &catalog,
            &wire,
            &bodies,
            CheckedPackageReadLimits::bounded(),
            &mut ReadContext::over(budget),
            &[],
            &dependencies,
            &evidence,
            &[],
            false,
            false,
        ) {
            Err(failure) => failure,
            Ok(_) => panic!("foreign unselected namespace must refuse"),
        };
        let mut ample = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let expected = run(&mut ample);
        let ValidationFailure::Refused(refusal) = &expected else {
            panic!("namespace fault")
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph
        );
        assert_eq!(refusal.cause, None);
        assert_eq!(refusal.locus, None);
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            if duplicate {
                "/semantic_graph/nodes/1/node_id"
            } else {
                "/semantic_graph/nodes/0/node_id/package"
            }
        );
        assert!(ample.read_allocation_mark() > 0);
        assert_eq!(
            ample.visits(),
            expected_work,
            "namespace rejection precedes visits; duplicate rejection follows its visit"
        );
        let needed = smallest_allowance(|limit| {
            run(&mut NativeJoinBudget::new(u64::MAX, limit)) == expected
        });
        assert!(needed > 0);
        let mut exact = NativeJoinBudget::new(u64::MAX, needed);
        assert_eq!(run(&mut exact), expected);
        let mut short = NativeJoinBudget::new(u64::MAX, needed - 1);
        assert!(workspace_limited(&run(&mut short)));
        assert!(matches!(
            short.denial_locus().map(|locus| locus.source),
            Some(NativeJoinLocusSource::PackageRead(
                PackageReadStage::Graph,
                _
            ))
        ));
        let mut zero = NativeJoinBudget::new(u64::MAX, 0);
        assert!(workspace_limited(&run(&mut zero)));
        for budget in [ample, exact, short, zero] {
            let storage = budget.storage().clone();
            drop(budget);
            assert_eq!(storage.live(), 0);
        }
    }
}

#[cfg(test)]
mod header_fault_storage_tests {
    use super::monitor_plan::model_document_test_fixture as fixture;
    use super::*;
    use ix_trace_rs::trace;

    #[trace("TC-451", "TC-472", "FR-038-AC-510", "FR-038-AC-511")]
    #[test]
    fn empty_name_diagnostic_is_reserved_before_allocation_and_keeps_header_order() {
        let mut value = fixture::v2_all_families();
        value["name"] = serde_json::json!("");
        let bytes = fixture::canonical(&value);
        let document = Arc::new(filament_canonical::read(&bytes, u64::MAX).unwrap());
        let mut setup = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let (mut wire, _) = intake::decode_borrowed_wire(&document, &mut setup).unwrap();

        let version = std::mem::replace(&mut wire.contract_version, "unknown".into());
        let mut priority = NativeJoinBudget::new(u64::MAX, u64::MAX);
        assert!(
            matches!(check_package_header(&wire, &mut ReadContext::over(&mut priority)),
            Err(ValidationFailure::Refused(refusal))
                if refusal.code == CheckedPackageRefusalCode::UnknownContractVersion)
        );
        wire.contract_version = version;

        let run = |budget: &mut NativeJoinBudget| {
            check_package_header(&wire, &mut ReadContext::over(budget))
        };
        let mut ample = NativeJoinBudget::new(0, u64::MAX);
        let expected = run(&mut ample);
        let Err(ValidationFailure::Refused(refusal)) = &expected else {
            panic!("empty package name must refuse");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
        assert_eq!(refusal.cause, None);
        assert_eq!(refusal.locus, None);
        assert_eq!(refusal.primary_path().unwrap().as_str(), "/name");
        assert!(ample.read_allocation_mark() > 0);
        assert_eq!(ample.visits(), 0);
        let needed =
            smallest_allowance(|limit| run(&mut NativeJoinBudget::new(0, limit)) == expected);
        assert!(needed > 0);
        let mut exact = NativeJoinBudget::new(0, needed);
        assert_eq!(run(&mut exact), expected);
        for limit in [0, needed - 1] {
            let mut short = NativeJoinBudget::new(0, limit);
            assert!(workspace_limited(&run(&mut short).unwrap_err()));
            assert_eq!(short.read_allocation_mark(), 0);
            assert_eq!(
                short.denial_locus(),
                Some(NativeJoinLocus {
                    source: NativeJoinLocusSource::PackageRead(PackageReadStage::WireChecks, 0),
                    form: "diagnostic",
                })
            );
            assert_eq!(short.visits(), 0);
            let storage = short.storage().clone();
            drop(short);
            assert_eq!(storage.live(), 0);
        }
    }
}

#[cfg(test)]
mod imported_body_document_tests {
    use super::*;
    use crate::checked_package::shared::CheckedDependencyOperand;
    use ix_trace_rs::trace;
    use serde_json::{Value, json};
    use std::sync::Arc;

    /// An imported body is compared as its retained typed term, written back
    /// out. That must decide as the wire body did, for operand slots resolved
    /// through the node's row, dependency segments, and the largest integers
    /// canonical encoding admits.
    #[trace("TC-048", "FR-038-AC-650")]
    #[test]
    fn an_imported_body_decides_the_same_as_its_wire_document() {
        let key = |n: u64| {
            Arc::new(CheckedNodeId {
                package: "pkg".into(),
                path: vec![
                    CheckedNodePathSegment::Name("k".into()),
                    CheckedNodePathSegment::Name(n.to_string().into()),
                ],
                ordinal: 0,
            })
        };
        let keys: Vec<_> = (0..8).map(key).collect();
        let id = |tail: Value| json!({"package":"pkg","path":["k", tail],"ordinal":0});
        let body = |slot: Value, big: i64, other: Value| {
            json!({"term":"aggregate","members":[
                {"term":"literal","type":id(slot),"value_kind":"integer","value":big},
                {"term":"reference","target":id(other)},
            ]})
        };
        let handle = |value: &Value| {
            let bytes = serde_json::to_vec(value).expect("body bytes");
            let document = filament_canonical::read(&bytes, u64::MAX).expect("body document");
            let root = document.root().id();
            CheckedJson::new(Arc::new(document), root)
        };
        let node = |body: &CheckedJson| RawSemanticNodeV2 {
            node_id: (*keys[0]).clone(),
            schema_version: GRAPH_V2.into(),
            node_tag: "value".into(),
            semantic_form: "literal".into(),
            semantic_type: (*keys[0]).clone(),
            dependencies: vec![],
            occurrences: vec![],
            recursion_group: None,
            declaration: None,
            owner: None,
            owner_model: None,
            check_mode: None,
            body: body.clone(),
        };
        let row = |own: u64, dependency: u64| {
            vec![
                CheckedOperandEntry::Node(own),
                CheckedOperandEntry::Dependency(CheckedDependencyOperand {
                    package: "dep".into(),
                    node: dependency,
                }),
            ]
        };
        // Returns (decision on the wire body, decision on the typed body's
        // document), the importer always read from its wire document.
        let decide = |imported: &Value,
                      imported_row: &[CheckedOperandEntry],
                      selected: &Value,
                      selected_row: &[CheckedOperandEntry]| {
            let imported = handle(imported);
            let selected = handle(selected);
            let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
            let mut cx = ReadContext::over(&mut budget);
            let typed = decode_admitted_body(
                CheckedNodeKind::Value(ValueForm::Literal),
                &selected,
                selected_row,
                0,
                &mut cx,
            )
            .expect("selected body decodes");
            let on_wire = imported_node_matches(
                &node(&imported),
                &node(&selected),
                TermNode::of(&selected),
                &keys,
                &keys,
                imported_row,
                selected_row,
                &mut cx,
            )
            .expect("wire comparison");
            let document = selected_body_document(&typed, 0, &mut cx).expect("document");
            let on_typed = imported_node_matches(
                &node(&imported),
                &node(&selected),
                TermNode::from_ref(document.root()),
                &keys,
                &keys,
                imported_row,
                selected_row,
                &mut cx,
            )
            .expect("typed comparison");
            (on_wire, on_typed)
        };
        let big = 9_007_199_254_740_990_i64;
        let slots = body(json!({"operand":0}), big, json!({"operand":1}));
        let indexed = body(json!({"node":3}), big, json!({"package":"dep","node":5}));
        // Same body and rows: match, whichever spelling each side uses.
        assert_eq!(decide(&slots, &row(3, 5), &slots, &row(3, 5)), (true, true));
        assert_eq!(decide(&indexed, &[], &slots, &row(3, 5)), (true, true));
        // The row names another node or another dependency position.
        assert_eq!(
            decide(&slots, &row(3, 5), &slots, &row(4, 5)),
            (false, false)
        );
        assert_eq!(
            decide(&slots, &row(3, 5), &slots, &row(3, 6)),
            (false, false)
        );
        // An integer next to 2^53 differs in its last digit.
        let off = body(json!({"operand":0}), big + 1, json!({"operand":1}));
        assert_eq!(decide(&slots, &row(3, 5), &off, &row(3, 5)), (false, false));
    }

    /// The encoding and the parse reserve live storage before they request
    /// it, count no visits, stop at the storage bound one byte short, and do
    /// not recurse on a deep body.
    #[trace("TC-472", "FR-038-AC-650", "FR-038-AC-511")]
    #[test]
    fn the_selected_body_document_is_reserved_before_it_is_built() {
        let mut body = CheckedTerm::Reference {
            target: test_support::node_id('1'),
        };
        for _ in 0..100_000 {
            body = CheckedTerm::Binding {
                name: "x".into(),
                binder: None,
                value: Box::new(body),
            };
        }
        let run = |limit| {
            let mut budget = NativeJoinBudget::new(u64::MAX, limit);
            let mut result = None;
            let allocated = allocation_counter::measure(|| {
                let mut cx = ReadContext::over(&mut budget);
                result = Some(selected_body_document(&body, 7, &mut cx));
            });
            (result.expect("ran"), budget, allocated.bytes_total)
        };
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(256 * 1024)
                .spawn_scoped(scope, || {
                    let (result, budget, _) = run(u64::MAX);
                    let document = result.expect("document");
                    assert!(budget.read_allocation_mark() > 0);
                    assert_eq!(budget.visits(), 0);
                    drop(document);
                    drop(budget);
                    let needed = smallest_allowance(|limit| run(limit).0.is_ok());
                    assert!(needed > 0);
                    let (result, budget, allocated) = run(needed - 1);
                    assert!(matches!(result, Err(ref failure) if workspace_limited(failure)));
                    assert!(budget.read_allocation_mark() < needed);
                    assert!(allocated <= needed - 1 + 4096);
                })
                .expect("small-stack thread")
                .join()
                .expect("a deep body encodes and reads without recursion");
        });
        // Dropping a chain this deep recurses; unwind it by hand.
        while let CheckedTerm::Binding { value, .. } = body {
            body = *value;
        }
    }
}
