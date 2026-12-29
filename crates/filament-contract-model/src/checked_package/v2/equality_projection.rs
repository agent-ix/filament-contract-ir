// SPDX-License-Identifier: AGPL-3.0-or-later
//! Structural admission and bounded reads of producer-selected equality decisions.

// Refusals carry the kernel `Stop` and their diagnostics inline, so a
// caller receives the original stop without a further allocation.
#![allow(clippy::result_large_err)]

use super::checked_term_data::{CheckedEqualityOperator, CheckedTermDataV2};
use super::dispatch_projection::{self, data_site};
use super::exact_projection::SelectedSourceUnitRow;
use super::extension::integer_range_bounds;
use super::native_join_storage::{self, LeasedVec};
use super::operations::is_type_shaped;
use super::stage_storage::{self, Path};
use super::{
    ApplicationOperator, BoundedDomainForm, CheckedNodeKind, CheckedNodeOwner, CheckedPackageV2,
    CheckedPackageWireV2, CheckedResolvedEqualityUnitForm, CheckedTerm, ExpressionForm, ModelForm,
    ReadContext, ScalarTypeForm, ValueForm,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::{CheckedNodeId, CheckedOccurrence, CheckedSourceMapEntry};
use filament_exact::{
    Bounds, FloatType, IeeeWidth, Integer, IntegerInterval, Location, NodeKey, PathSegmentView,
    Rational, RoundingMode, Stop, StorageBox, StorageBudget, StorageLease, TextProfile, TextType,
    UnitId, ValueType,
};
use filament_semantic_value::declaration::{
    AdmittedEqualityDecision, EqualityDecisionDescriptor, EqualityEnumDeclarationDescriptor,
    EqualityEnumMemberDescriptor, EqualityOperand, EqualityOperator, EqualitySchedule,
    EqualityUnitDescriptor, EqualityUnitEdgeDescriptor, EqualityUnitForm,
};
use filament_semantic_value::reader_admission::{
    EqualityMaterializationCode, EqualityMaterializationError, EqualityMaterializationLocus,
    ReaderSeal, mint_admitted_equality_decision,
};
use ix_trace_rs::implements;

fn argument_type<'a, Body>(
    argument: &'a CheckedTerm,
    wire: &'a CheckedPackageWireV2<Body>,
    kinds: &[CheckedNodeKind],
    index: &[(&CheckedNodeId, usize)],
) -> Option<&'a CheckedNodeId> {
    match argument {
        CheckedTerm::Literal { type_id, .. } => Some(type_id),
        CheckedTerm::Application { result_type, .. } => Some(result_type),
        CheckedTerm::Reference { target } => {
            let position = dispatch_projection::position_of(index, target)?;
            if is_type_shaped(*kinds.get(position)?) {
                Some(target)
            } else {
                Some(&wire.semantic_graph.nodes.get(position)?.semantic_type)
            }
        }
        _ => None,
    }
}

#[implements("FR-353-AC-2", "FR-353-AC-4")]
#[ix_trace_rs::string_edge]
fn float_operand_type<Body>(
    type_id: &CheckedNodeId,
    nodes: &[super::CheckedSemanticNodeV2<Body>],
    kinds: &[CheckedNodeKind],
    index: &[(&CheckedNodeId, usize)],
    terms: &[CheckedTerm],
    cx: &mut ReadContext,
    row: usize,
    at: Path<'static>,
) -> Result<Option<(ScalarTypeForm, RoundingMode)>, ValidationFailure> {
    let mut current = type_id;
    let mut rounding = RoundingMode::Exact;
    loop {
        stage_storage::work(cx, &data_site(row, at), 1)?;
        let Some(position) = dispatch_projection::position_of(index, current) else {
            return Ok(None);
        };
        match kinds.get(position) {
            Some(CheckedNodeKind::ScalarType(
                form @ (ScalarTypeForm::Float32 | ScalarTypeForm::Float64),
            )) => {
                return Ok(Some((*form, rounding)));
            }
            Some(CheckedNodeKind::BoundedDomain(BoundedDomainForm::FloatRounding)) => {
                let Some(node) = nodes.get(position) else {
                    return Ok(None);
                };
                let Some(CheckedTerm::Aggregate { members, .. }) = terms.get(position) else {
                    return Ok(None);
                };
                let [member] = members.as_slice() else {
                    return Ok(None);
                };
                let Some(CheckedTerm::Literal { value, .. }) =
                    super::structural::typed_binding(member, "rounding")
                else {
                    return Ok(None);
                };
                let Some(rounding_code) = value.as_str() else {
                    return Ok(None);
                };
                let Some(parsed_rounding) = RoundingMode::from_code(rounding_code) else {
                    return Ok(None);
                };
                current = &node.semantic_type;
                rounding = parsed_rounding;
            }
            _ => return Ok(None),
        }
    }
}

/// The compared type of an operand, and the type a conversion operand is
/// converted from, borrowed from the term and the graph.
type ArgumentTypes<'a> = (&'a CheckedNodeId, Option<&'a CheckedNodeId>);

fn argument_types<'a, Body>(
    argument: &'a CheckedTerm,
    wire: &'a CheckedPackageWireV2<Body>,
    kinds: &[CheckedNodeKind],
    terms: &'a [CheckedTerm],
    index: &[(&CheckedNodeId, usize)],
) -> Option<ArgumentTypes<'a>> {
    let compared = argument_type(argument, wire, kinds, index)?;
    let CheckedTerm::Reference { target } = argument else {
        return Some((compared, None));
    };
    let position = dispatch_projection::position_of(index, target)?;
    let Some(CheckedTerm::Application {
        operation,
        arguments,
        ..
    }) = terms.get(position)
    else {
        return Some((compared, None));
    };
    if !matches!(
        operation.identity(),
        Some("filament.op.numeric.convert" | "filament.op.quantity.convert")
    ) {
        return Some((compared, None));
    }
    let [source] = arguments.as_slice() else {
        return None;
    };
    Some((argument_type(source, wire, kinds, index)?, Some(compared)))
}

pub(super) fn text_bounds(term: &CheckedTerm) -> Option<(&str, &str, &str)> {
    fn bound<'a>(term: &'a CheckedTerm, expected: &str) -> Option<&'a str> {
        let CheckedTerm::Binding { name, value, .. } = term else {
            return None;
        };
        if name.as_ref() != expected {
            return None;
        }
        let CheckedTerm::Literal { value, .. } = value.as_ref() else {
            return None;
        };
        value.as_str()
    }
    let CheckedTerm::Aggregate { members, .. } = term else {
        return None;
    };
    let [min, max, profile] = members.as_slice() else {
        return None;
    };
    Some((
        bound(min, "min")?,
        bound(max, "max")?,
        bound(profile, "text_profile")?,
    ))
}

#[ix_trace_rs::string_edge]
pub(super) fn equality_operator(identity: &str) -> Option<CheckedEqualityOperator> {
    // The operation record has already been checked against the closed catalog.
    // All catalogued equality identities end in one of these two segments.
    if identity == "filament.op.ieee.numeric_equal" {
        return Some(CheckedEqualityOperator::Equal);
    }
    match identity.rsplit_once('.') {
        Some((_, "eq")) => Some(CheckedEqualityOperator::Equal),
        Some((_, "ne")) => Some(CheckedEqualityOperator::NotEqual),
        _ => None,
    }
}

/// Join each raw decision to the admitted application's own node and occurrence.
#[implements("FR-353-AC-2", "FR-353-AC-4")]
pub(super) fn validate<Body>(
    data: &CheckedTermDataV2,
    wire: &CheckedPackageWireV2<Body>,
    kinds: &[CheckedNodeKind],
    terms: &[CheckedTerm],
    cx: &mut ReadContext,
) -> Result<(), ValidationFailure> {
    if data.equality_decisions.is_empty() {
        return Ok(());
    }
    let nodes = &wire.semantic_graph.nodes;
    let data_at = Path::root().key("checked_term_data");
    // The graph's node ids and the source map's occurrences, ascending, each
    // admitted as one visit per member as it is entered.
    let mut index: stage_storage::ScratchVec<(&CheckedNodeId, usize)> =
        stage_storage::scratch_vec(cx, &data_site(0, data_at), nodes.len())?;
    for (position, node) in nodes.iter().enumerate() {
        let at = Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(position);
        stage_storage::work(cx, &data_site(position, at), 1)?;
        index.push((&node.node_id, position));
    }
    index.sort_unstable();
    let mut source_occurrences: stage_storage::ScratchVec<dispatch_projection::Occurrence<'_>> =
        stage_storage::scratch_vec(cx, &data_site(0, data_at), wire.source_map.len())?;
    for (position, entry) in wire.source_map.iter().enumerate() {
        let at = Path::root().key("source_map").index(position);
        stage_storage::work(cx, &data_site(position, at), 1)?;
        source_occurrences.push((&entry.node_id, &entry.role, entry.ordinal));
    }
    source_occurrences.sort_unstable();
    let decisions = data_at.key("equality_decisions");
    let repeated = stage_storage::first_repeat(
        cx,
        &data_site(0, decisions),
        data.equality_decisions
            .iter()
            .map(|decision| (&decision.application, &decision.occurrence)),
    )?;
    for (row_index, decision) in data.equality_decisions.iter().enumerate() {
        let row = decisions.index(row_index);
        stage_storage::work(cx, &data_site(row_index, row), 1)?;
        if repeated == Some(row_index) {
            return Err(dispatch_projection::conflicting(cx, row_index, row));
        }
        let invalid = |cx: &mut ReadContext, at: Path<'static>| {
            dispatch_projection::invalid(cx, row_index, at)
        };
        let Some(position) = dispatch_projection::position_of(&index, &decision.application) else {
            return Err(invalid(cx, row.key("application")));
        };
        let (expected_form, expected_operator) = match decision.schedule {
            super::CheckedEqualitySchedule::Float => {
                (ExpressionForm::Call, ApplicationOperator::Call)
            }
            super::CheckedEqualitySchedule::Text
            | super::CheckedEqualitySchedule::Enum
            | super::CheckedEqualitySchedule::Quantity
            | super::CheckedEqualitySchedule::Plan => {
                (ExpressionForm::Binary, ApplicationOperator::Binary)
            }
        };
        let Some(CheckedTerm::Application {
            operator,
            operation,
            arguments,
            ..
        }) = terms.get(position)
        else {
            return Err(invalid(cx, row.key("application")));
        };
        let operation_identity = operation.identity();
        if operation_identity == Some("filament.op.ieee.numeric_equal")
            && decision.schedule != super::CheckedEqualitySchedule::Float
        {
            return Err(invalid(cx, row.key("schedule")));
        }
        if decision.schedule == super::CheckedEqualitySchedule::Float {
            if !decision.units.is_empty() {
                return Err(invalid(cx, row.key("units").index(0)));
            }
            if !decision.enum_members.is_empty() {
                return Err(invalid(cx, row.key("enum_members").index(0)));
            }
        }
        if decision.application.package.as_ref() != wire.name.as_ref()
            || kinds.get(position) != Some(&CheckedNodeKind::Expression(expected_form))
        {
            return Err(invalid(cx, row.key("application")));
        }
        let Some(node) = nodes.get(position) else {
            return Err(invalid(cx, row.key("application")));
        };
        if !node.occurrences.contains(&decision.occurrence)
            || source_occurrences
                .binary_search(&(
                    &decision.application,
                    &decision.occurrence.role,
                    decision.occurrence.ordinal,
                ))
                .is_err()
        {
            return Err(invalid(cx, row.key("occurrence")));
        }
        if !decision.term_path.is_empty() {
            return Err(invalid(cx, row.key("term_path").index(0)));
        }
        if *operator != expected_operator {
            return Err(invalid(cx, row.key("application")));
        }
        let Some(actual_operator) = operation_identity.and_then(equality_operator) else {
            return Err(invalid(cx, row.key("application")));
        };
        if decision.schedule == super::CheckedEqualitySchedule::Float
            && operation_identity != Some("filament.op.ieee.numeric_equal")
        {
            return Err(invalid(cx, row.key("schedule")));
        }
        if actual_operator != decision.operator {
            return Err(invalid(cx, row.key("operator")));
        }
        if arguments.len() != 2 {
            return Err(invalid(cx, row.key("application")));
        }
        let mut left_float_type = None;
        let mut right_float_type = None;
        for (ordinal, operand) in [&decision.left, &decision.right].into_iter().enumerate() {
            let at = row.key(if ordinal == 0 { "left" } else { "right" });
            stage_storage::work(cx, &data_site(row_index, at), 1)?;
            if usize::from(operand.operand) != ordinal {
                return Err(invalid(cx, at.key("operand")));
            }
            if decision.schedule == super::CheckedEqualitySchedule::Float
                && operand.conversion_target.is_some()
            {
                return Err(invalid(cx, at.key("conversion_target")));
            }
            let Some((source_type, conversion_target)) = arguments
                .get(ordinal)
                .and_then(|argument| argument_types(argument, wire, kinds, terms, &index))
            else {
                return Err(invalid(cx, at.key("source_type")));
            };
            if *source_type != operand.source_type {
                return Err(invalid(cx, at.key("source_type")));
            }
            if decision.schedule == super::CheckedEqualitySchedule::Float {
                let Some(float_type) = float_operand_type(
                    source_type,
                    nodes,
                    kinds,
                    &index,
                    terms,
                    cx,
                    row_index,
                    at,
                )?
                else {
                    return Err(invalid(cx, at.key("source_type")));
                };
                if ordinal == 0 {
                    left_float_type = Some(float_type);
                } else {
                    right_float_type = Some(float_type);
                }
            }
            if conversion_target != operand.conversion_target.as_ref() {
                return Err(invalid(cx, at.key("conversion_target")));
            }
        }
        if decision.schedule == super::CheckedEqualitySchedule::Float
            && left_float_type != right_float_type
        {
            return Err(invalid(cx, row.key("right").key("source_type")));
        }
    }
    Ok(())
}

/// One checking-stage correspondence from an emitted equality occurrence to its original key.
///
/// The source-map entry identifies the selected source and its exact admitted
/// occurrence. A caller-created row is still only a claim until joined here.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedEqualityApplicationRow {
    /// Full emitted equality application node.
    pub application: CheckedNodeId,
    /// Exact emitted application occurrence.
    pub occurrence: CheckedOccurrence,
    /// Admitted selected-source correspondence supplied by the producer.
    pub source_map_entry: CheckedSourceMapEntry,
    /// Original producer-issued application key.
    pub node_key: NodeKey,
    /// Original authored Exact location.
    pub location: Location,
}

/// One FSL-selected equality fact joined to its emitted structural node.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedEqualityFactRow {
    /// Exact application identity retained by the producer.
    pub application: NodeKey,
    /// Emitted application node.
    pub checked_application: CheckedNodeId,
    /// Emitted application occurrence.
    pub occurrence: CheckedOccurrence,
    /// Source-map correspondence for that occurrence.
    pub source_map_entry: CheckedSourceMapEntry,
    /// Original key of this fact's structural node.
    pub structural_key: NodeKey,
    /// Emitted structural node of this fact.
    pub structural_node: CheckedNodeId,
    /// Owner of the emitted structural node, if present.
    pub owner: Option<CheckedNodeOwner>,
    /// Checker-held Exact type for a typed operand or comparison fact.
    pub value_type: Option<std::sync::Arc<ValueType>>,
    /// The producer's selected fact and role.
    pub fact: EqualityFactWitness,
}

/// A FSL-selected fact used by an admitted equality decision.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EqualityFactWitness {
    /// Source or conversion-target operand type.
    OperandType {
        position: usize,
        role: EqualityOperandTypeRole,
    },
    /// Resolved unit and its quantity type.
    Unit {
        unit_id: UnitId,
        quantity_type: CheckedNodeId,
        operand_position: usize,
        role: EqualityUnitRole,
    },
    /// A dimension declaration in a resolved unit's identity closure.
    DimensionDeclaration {
        unit_id: UnitId,
        operand_position: usize,
        role: EqualityDimensionRole,
        ordinal: usize,
    },
    /// An ordered direct term of a declared dimension.
    DimensionTerm {
        unit_id: UnitId,
        operand_position: usize,
        ordinal: usize,
        base: NodeKey,
        base_node: CheckedNodeId,
        exponent: Box<str>,
    },
    /// An ordered conversion edge to another declared unit.
    ConversionEdge {
        unit_id: UnitId,
        operand_position: usize,
        ordinal: usize,
        target: NodeKey,
        target_node: CheckedNodeId,
        scale: super::CheckedRational,
        offset: super::CheckedRational,
    },
    /// Compared Text or Plan type.
    TextPlanType {
        position: usize,
        role: EqualityOperandTypeRole,
    },
    /// One selected enum member and its exact source and lowered identities.
    EnumMember {
        source_declaration: NodeKey,
        source_declaration_node: CheckedNodeId,
        declaration: NodeKey,
        declaration_node: CheckedNodeId,
        member: NodeKey,
        member_node: CheckedNodeId,
        case: Box<str>,
        ordinal: usize,
        ordered: bool,
    },
}

/// Source or selected conversion-target role for an equality type fact.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EqualityOperandTypeRole {
    Source,
    ConversionTarget,
}

/// Source or conversion-target role for a selected resolved unit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EqualityUnitRole {
    Source,
    ConversionTarget,
}

fn unit_role(role: EqualityOperandTypeRole) -> EqualityUnitRole {
    match role {
        EqualityOperandTypeRole::Source => EqualityUnitRole::Source,
        EqualityOperandTypeRole::ConversionTarget => EqualityUnitRole::ConversionTarget,
    }
}

struct OperandFactSelection {
    position: usize,
    role: EqualityOperandTypeRole,
}

/// Role of a dimension declaration retained for a resolved unit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EqualityDimensionRole {
    UnitDimension,
    ConversionDimension,
    CompoundBase,
    BaseDimension,
}

impl SelectedEqualityApplicationRow {
    /// Carry the producer's full application correspondence.
    pub fn new(
        application: CheckedNodeId,
        occurrence: CheckedOccurrence,
        source_map_entry: CheckedSourceMapEntry,
        node_key: NodeKey,
        location: Location,
    ) -> Self {
        Self {
            application,
            occurrence,
            source_map_entry,
            node_key,
            location,
        }
    }
}

/// A selected identity needed to map an admitted equality into FSV.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EqualityWitnessKind {
    /// Original application key and authored location.
    Application,
    /// Original descriptor of a Text type.
    TextType,
    /// Semantic float width and rounding resolved from its retained source node.
    FloatType,
    /// Original identity or descriptor of a Plan operand type.
    PlanType,
    /// Original identity of a quantity type.
    QuantityType,
    /// Original declared dimension identity.
    DimensionDeclaration,
    /// Original base dimension term identity.
    BaseDimensionTerm,
    /// Original ordered conversion edge target identity.
    ConversionEdgeTarget,
    /// Source-declared unit identity.
    SourceUnit,
    /// Original compound unit identity.
    CompoundUnit,
    /// Original enum declaration identity.
    EnumDeclaration,
    /// Original enum member identity.
    EnumMember,
}

/// Stable reason a read did not return one complete admitted equality.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum AdmittedEqualityReadErrorCode {
    /// The requested node belongs to another package.
    #[error("foreign equality application")]
    ForeignApplication,
    /// The requested node is absent.
    #[error("unknown equality application")]
    UnknownApplication,
    /// The node or term is not a binary application.
    #[error("node is not a binary application")]
    WrongApplicationForm,
    /// The binary application is not equality or inequality.
    #[error("application is not equality")]
    NonEqualityApplication,
    /// The occurrence is not owned by the requested application.
    #[error("occurrence does not belong to application")]
    WrongOccurrence,
    /// The producer retained no decision for this application and occurrence.
    #[error("equality decision is unavailable")]
    UnavailableEqualityDecision,
    /// The selected checking-stage identity is absent.
    #[error("equality witness is unavailable")]
    UnavailableEqualityWitness,
    /// A selected checking-stage row disagrees with admission.
    #[error("equality witness does not match admission")]
    MismatchedEqualityWitness,
    /// A checking-stage row belongs to another package.
    #[error("equality witness belongs to another package")]
    ForeignEqualityWitness,
    /// More than one row claims the same application and occurrence.
    #[error("competing equality witnesses")]
    DuplicateEqualityWitness,
    /// Bounded execution stopped without a decision.
    #[error("equality read stopped")]
    Stopped,
    /// The already joined descriptor could not be materialized by FSV.
    #[error("equality materialization failed")]
    Materialization,
}

/// Refusal at the first structural node or work charge that failed.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{code} at {at:?}")]
pub struct AdmittedEqualityReadError {
    /// Stable refusal kind.
    pub code: AdmittedEqualityReadErrorCode,
    /// Requested equality application when diagnostic storage was affordable.
    pub application: Option<super::DiagnosticNode>,
    /// First structural node whose join failed, when diagnostic storage was affordable.
    pub at: Option<super::DiagnosticNode>,
    /// Missing witness kind, when a witness is unavailable.
    pub witness: Option<EqualityWitnessKind>,
    /// FSV's stable typed materialization cause, including compact refusals.
    pub materialization_code: Option<EqualityMaterializationCode>,
    /// FSV's first materialization locus, including compact refusals.
    pub materialization_locus: Option<EqualityMaterializationLocus>,
    /// FSV's full typed failure, moved into the outcome without a new allocation.
    pub materialization: Option<EqualityMaterializationError>,
    /// Direct stop from the structural join (FSV materialization stops retain their locus).
    pub stop: Option<Stop>,
}

/// Failure from the caller-bounded equality decision read.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum AdmittedEqualityBoundedReadError {
    /// The admitted package or supplied witness rows do not establish a decision.
    #[error(transparent)]
    Refused(AdmittedEqualityReadError),
    /// Bounded execution stopped before deciding equality admission.
    #[error("equality read stopped: {0:?}")]
    Stopped(Stop),
}

impl AdmittedEqualityReadError {
    fn stopped(_budget: &EqualityBudget, stop: Stop) -> Self {
        Self {
            code: AdmittedEqualityReadErrorCode::Stopped,
            application: None,
            at: None,
            witness: None,
            materialization_code: None,
            materialization_locus: None,
            materialization: None,
            stop: Some(stop),
        }
    }
}

struct EqualityBudget {
    bounds: Bounds,
    storage: StorageBudget,
}

impl EqualityBudget {
    fn bounded(bounds: &Bounds, storage: &StorageBudget) -> Self {
        Self {
            bounds: bounds.clone(),
            storage: storage.clone(),
        }
    }

    fn bounds(&self) -> &Bounds {
        &self.bounds
    }

    fn storage(&self) -> &StorageBudget {
        &self.storage
    }
}

fn charge_work(
    budget: &mut EqualityBudget,
    application: &CheckedNodeId,
    at: &CheckedNodeId,
) -> Result<(), AdmittedEqualityReadError> {
    charge_work_amount(budget, application, at, 1)
}

fn charge_work_amount(
    budget: &mut EqualityBudget,
    _application: &CheckedNodeId,
    _at: &CheckedNodeId,
    amount: u64,
) -> Result<(), AdmittedEqualityReadError> {
    let _ = amount;
    budget
        .bounds()
        .poll()
        .map_err(|stop| AdmittedEqualityReadError::stopped(budget, stop))
}

fn check_text(work: &EqualityBudget, value: &str) -> Result<(), AdmittedEqualityReadError> {
    native_join_storage::check_text_bytes(work.bounds(), value.len())
        .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))
}

fn check_node_key_text(
    work: &EqualityBudget,
    key: &NodeKey,
) -> Result<(), AdmittedEqualityReadError> {
    let mut pending = LeasedVec::with_capacity(work.storage(), 0)
        .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
    pending
        .push(key.view())
        .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
    while let Some(view) = pending.pop() {
        check_text(work, view.package())?;
        for segment in view.path() {
            work.bounds()
                .poll()
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
            match segment {
                PathSegmentView::Text(text) => check_text(work, text)?,
                PathSegmentView::Node(child) => pending
                    .push(child)
                    .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?,
            }
        }
    }
    Ok(())
}

fn read_error(
    budget: &mut EqualityBudget,
    code: AdmittedEqualityReadErrorCode,
    application: &CheckedNodeId,
    at: &CheckedNodeId,
    _attempted_work: u64,
) -> AdmittedEqualityReadError {
    let owned = (|| {
        let application =
            super::DiagnosticNode::copy(application, budget.bounds(), budget.storage())?;
        let at = if at == &*application {
            application.clone()
        } else {
            super::DiagnosticNode::copy(at, budget.bounds(), budget.storage())?
        };
        Ok::<_, Stop>((application, at))
    })();
    // A diagnostic that cannot be built returns the stop that prevented it.
    let (application, at) = match owned {
        Ok(owned) => owned,
        Err(stop) => return AdmittedEqualityReadError::stopped(budget, stop),
    };
    AdmittedEqualityReadError {
        code,
        application: Some(application),
        at: Some(at),
        witness: None,
        materialization_code: None,
        materialization_locus: None,
        materialization: None,
        stop: None,
    }
}

fn missing_witness(
    application: &CheckedNodeId,
    at: &CheckedNodeId,
    kind: EqualityWitnessKind,
    budget: &mut EqualityBudget,
) -> AdmittedEqualityReadError {
    let mut error = read_error(
        budget,
        AdmittedEqualityReadErrorCode::UnavailableEqualityWitness,
        application,
        at,
        0,
    );
    if error.stop.is_none() {
        error.witness = Some(kind);
    }
    error
}

/// Borrow all producer rows or a selection of them without copying row payloads.
pub(super) enum EqualityRows<'a, T> {
    All(&'a [T]),
    Selected(&'a [&'a T]),
}

impl<T> Clone for EqualityRows<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for EqualityRows<'_, T> {}

impl<'a, T> IntoIterator for EqualityRows<'a, T> {
    type Item = &'a T;
    type IntoIter =
        std::iter::Chain<std::slice::Iter<'a, T>, std::iter::Copied<std::slice::Iter<'a, &'a T>>>;

    fn into_iter(self) -> Self::IntoIter {
        let (all, selected) = match self {
            Self::All(rows) => (rows, &[][..]),
            Self::Selected(rows) => (&[][..], rows),
        };
        all.iter().chain(selected.iter().copied())
    }
}

fn selected_fact<'a>(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    application_row: &SelectedEqualityApplicationRow,
    rows: EqualityRows<'a, SelectedEqualityFactRow>,
    at: &CheckedNodeId,
    kind: EqualityWitnessKind,
    predicate: impl Fn(&EqualityFactWitness) -> bool,
    work: &mut EqualityBudget,
) -> Result<&'a SelectedEqualityFactRow, AdmittedEqualityReadError> {
    let mut found = None;
    for row in rows {
        charge_work(work, application, &row.structural_node)?;
        if row.checked_application != *application || row.occurrence != application_row.occurrence {
            continue;
        }
        // Locality is membership in this package's held graph, not the node id's package
        // name: a held selected-model node keeps its original owning package name.
        let Some(structural) = package.node(&row.structural_node) else {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::ForeignEqualityWitness,
                application,
                &row.structural_node,
                0,
            ));
        };
        if row.application != application_row.node_key
            || row.source_map_entry != application_row.source_map_entry
            || structural.owner != row.owner
        {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                application,
                &row.structural_node,
                0,
            ));
        }
        if predicate(&row.fact) && row.structural_node == *at {
            if found.is_some() {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::DuplicateEqualityWitness,
                    application,
                    at,
                    0,
                ));
            }
            found = Some(row);
        }
    }
    found.ok_or_else(|| missing_witness(application, at, kind, work))
}

fn exact_type(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    type_id: &CheckedNodeId,
    work: &mut EqualityBudget,
) -> Result<ValueType, AdmittedEqualityReadError> {
    charge_work(work, application, type_id)?;
    let kind = package.node_kind(type_id).ok_or_else(|| {
        missing_witness(application, type_id, EqualityWitnessKind::PlanType, work)
    })?;
    match kind {
        CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean) => Ok(ValueType::Boolean),
        CheckedNodeKind::ScalarType(ScalarTypeForm::Integer) => Ok(ValueType::Integer),
        CheckedNodeKind::ScalarType(ScalarTypeForm::String) => Ok(ValueType::String),
        CheckedNodeKind::ScalarType(ScalarTypeForm::Uuid) => Ok(ValueType::Uuid),
        CheckedNodeKind::ScalarType(ScalarTypeForm::Timestamp) => Ok(ValueType::Timestamp),
        CheckedNodeKind::BoundedDomain(BoundedDomainForm::IntegerRange) => {
            let (lower, upper) = package
                .term(type_id)
                .and_then(integer_range_bounds)
                .ok_or_else(|| {
                    missing_witness(application, type_id, EqualityWitnessKind::PlanType, work)
                })?;
            check_text(work, lower)?;
            check_text(work, upper)?;
            let lower = Integer::parse_canonical(lower, work.bounds(), work.storage())
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
            let upper = Integer::parse_canonical(upper, work.bounds(), work.storage())
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
            let interval = IntegerInterval::construct(lower, upper, work.bounds(), work.storage())
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
            Ok(ValueType::Int(interval))
        }
        CheckedNodeKind::BoundedDomain(BoundedDomainForm::TextBounds) => {
            let (min, max, profile) =
                package.term(type_id).and_then(text_bounds).ok_or_else(|| {
                    missing_witness(application, type_id, EqualityWitnessKind::TextType, work)
                })?;
            for text in [min, max, profile] {
                check_text(work, text)?;
            }
            let min = min.parse().map_err(|_| {
                missing_witness(application, type_id, EqualityWitnessKind::TextType, work)
            })?;
            if !super::structural::is_non_negative_integer(max) {
                return Err(missing_witness(
                    application,
                    type_id,
                    EqualityWitnessKind::TextType,
                    work,
                ));
            }
            // Runtime Text lengths are u64: a larger maximum has the same
            // inhabitants as u64::MAX in the exact equality witness.
            let max = max.parse().unwrap_or(u64::MAX);
            let profile = TextProfile::from_code(profile).ok_or_else(|| {
                missing_witness(application, type_id, EqualityWitnessKind::TextType, work)
            })?;
            let text = TextType::new(min, max, profile).map_err(|_| {
                missing_witness(application, type_id, EqualityWitnessKind::TextType, work)
            })?;
            Ok(ValueType::Text(text))
        }
        other => {
            let witness = match other {
                CheckedNodeKind::ScalarType(ScalarTypeForm::Text) => EqualityWitnessKind::TextType,
                CheckedNodeKind::ScalarType(ScalarTypeForm::Unit) => {
                    EqualityWitnessKind::QuantityType
                }
                CheckedNodeKind::ScalarType(ScalarTypeForm::CompoundUnit) => {
                    EqualityWitnessKind::CompoundUnit
                }
                CheckedNodeKind::ScalarType(ScalarTypeForm::Enum) => {
                    EqualityWitnessKind::EnumDeclaration
                }
                _ => EqualityWitnessKind::PlanType,
            };
            Err(missing_witness(application, type_id, witness, work))
        }
    }
}

#[implements("FR-353-AC-2", "FR-353-AC-4")]
fn float_value_type(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    type_id: &CheckedNodeId,
    work: &mut EqualityBudget,
) -> Result<ValueType, AdmittedEqualityReadError> {
    let mut current = type_id.clone();
    let mut rounding = RoundingMode::Exact;
    loop {
        charge_work(work, application, &current)?;
        let Some(position) = package.node_position(&current) else {
            return Err(missing_witness(
                application,
                &current,
                EqualityWitnessKind::FloatType,
                work,
            ));
        };
        match package.kinds.get(position) {
            Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Float32)) => {
                return Ok(ValueType::Float(FloatType::new(
                    IeeeWidth::Binary32,
                    rounding,
                )));
            }
            Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Float64)) => {
                return Ok(ValueType::Float(FloatType::new(
                    IeeeWidth::Binary64,
                    rounding,
                )));
            }
            Some(CheckedNodeKind::BoundedDomain(BoundedDomainForm::FloatRounding)) => {
                let rounding_mode = package
                    .term_at(position)
                    .and_then(|term| match term {
                        super::CheckedTerm::Aggregate { members, .. } => {
                            members.iter().find_map(|member| {
                                super::structural::typed_binding(member, "rounding")
                            })
                        }
                        _ => None,
                    })
                    .and_then(|term| match term {
                        super::CheckedTerm::Literal { value, .. } => value.as_str(),
                        _ => None,
                    })
                    .and_then(RoundingMode::from_code);
                let Some(rounding_mode) = rounding_mode else {
                    return Err(read_error(
                        work,
                        AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                        application,
                        &current,
                        0,
                    ));
                };
                let Some(node) = package.wire.semantic_graph.nodes.get(position) else {
                    return Err(read_error(
                        work,
                        AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                        application,
                        &current,
                        0,
                    ));
                };
                rounding = rounding_mode;
                current = node.semantic_type.clone();
            }
            _ => {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &current,
                    0,
                ));
            }
        }
    }
}

#[implements("FR-353-AC-2", "FR-353-AC-4", "FR-322-AC-481")]
fn operand_type(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    application_row: &SelectedEqualityApplicationRow,
    decision: &super::CheckedEqualityDecision,
    rows: EqualityRows<'_, SelectedEqualityFactRow>,
    type_id: &CheckedNodeId,
    selection: OperandFactSelection,
    work: &mut EqualityBudget,
) -> Result<ValueType, AdmittedEqualityReadError> {
    let witness = match decision.schedule {
        super::CheckedEqualitySchedule::Float => EqualityWitnessKind::FloatType,
        super::CheckedEqualitySchedule::Text => EqualityWitnessKind::TextType,
        super::CheckedEqualitySchedule::Enum => EqualityWitnessKind::EnumDeclaration,
        super::CheckedEqualitySchedule::Quantity => EqualityWitnessKind::QuantityType,
        super::CheckedEqualitySchedule::Plan => EqualityWitnessKind::PlanType,
    };
    let primitive_type = if decision.schedule == super::CheckedEqualitySchedule::Float {
        Some(float_value_type(package, application, type_id, work)?)
    } else if decision.schedule == super::CheckedEqualitySchedule::Plan {
        match exact_type(package, application, type_id, work) {
            Ok(value) => Some(value),
            Err(error)
                if error.code == AdmittedEqualityReadErrorCode::UnavailableEqualityWitness =>
            {
                None
            }
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    let OperandFactSelection { position, role } = selection;
    let mut has_fact = false;
    for row in rows {
        charge_work(work, application, &row.structural_node)?;
        if row.checked_application == *application
            && row.structural_node == *type_id
            && matches!(row.fact, EqualityFactWitness::OperandType { position: p, role: r }
            if p == position && r == role)
        {
            has_fact = true;
        }
    }
    if !has_fact {
        if let Some(projected) = primitive_type {
            return Ok(projected);
        }
    }
    let operand_row = selected_fact(
        package,
        application,
        application_row,
        rows,
        type_id,
        witness,
        |fact| {
            matches!(fact, EqualityFactWitness::OperandType { position: p, role: r }
            if *p == position && *r == role)
        },
        work,
    )?;
    let value = operand_row
        .value_type
        .as_deref()
        .ok_or_else(|| missing_witness(application, type_id, witness, work))?;
    if decision.schedule == super::CheckedEqualitySchedule::Text
        && (!matches!(value, ValueType::Text(_))
            || !matches!(
                package.node_kind(type_id),
                Some(
                    CheckedNodeKind::ScalarType(ScalarTypeForm::Text)
                        | CheckedNodeKind::BoundedDomain(BoundedDomainForm::TextBounds)
                )
            ))
    {
        return Err(read_error(
            work,
            AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
            application,
            type_id,
            0,
        ));
    }
    if decision.schedule == super::CheckedEqualitySchedule::Text
        && package.node_kind(type_id)
            == Some(CheckedNodeKind::BoundedDomain(
                BoundedDomainForm::TextBounds,
            ))
        && exact_type(package, application, type_id, work)? != *value
    {
        return Err(read_error(
            work,
            AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
            application,
            type_id,
            0,
        ));
    }
    if let Some(projected) = primitive_type {
        if projected != *value {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                application,
                type_id,
                0,
            ));
        }
    }
    if matches!(
        decision.schedule,
        super::CheckedEqualitySchedule::Text | super::CheckedEqualitySchedule::Plan
    ) && (role == EqualityOperandTypeRole::ConversionTarget
        || [&decision.left, &decision.right][position]
            .conversion_target
            .is_none())
    {
        let type_row = selected_fact(
            package,
            application,
            application_row,
            rows,
            type_id,
            witness,
            |fact| {
                matches!(fact, EqualityFactWitness::TextPlanType { position: p, role: r }
                if *p == position && *r == role)
            },
            work,
        )?;
        if type_row.structural_key != operand_row.structural_key
            || type_row.value_type.as_deref() != Some(value)
        {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                application,
                type_id,
                0,
            ));
        }
    }
    if decision.schedule == super::CheckedEqualitySchedule::Quantity {
        let unit_row = selected_fact(
            package,
            application,
            application_row,
            rows,
            type_id,
            EqualityWitnessKind::QuantityType,
            |fact| {
                matches!(fact, EqualityFactWitness::Unit { quantity_type, operand_position, role: r, .. }
                if quantity_type == type_id && *operand_position == position && *r == unit_role(role))
            },
            work,
        )?;
        let EqualityFactWitness::Unit { unit_id, .. } = &unit_row.fact else {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                application,
                type_id,
                0,
            ));
        };
        let mut selected_unit = false;
        for unit in &decision.units {
            charge_work(work, application, &unit.unit)?;
            if unit.quantity_type == *type_id && unit.unit == unit_row.structural_node {
                selected_unit = true;
            }
        }
        if !matches!(value, ValueType::Quantity(id) if id == unit_id) || !selected_unit {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                application,
                type_id,
                0,
            ));
        }
    }
    if let ValueType::Composite(key) = value {
        if &operand_row.structural_key != key
            || !matches!(
                package.node_kind(type_id),
                Some(
                    CheckedNodeKind::CompositeType(_)
                        // FSpec FR-322 "Equality": a bare step identity is
                        // compared at its identity type node.
                        | CheckedNodeKind::Protocol(super::ProtocolForm::StepIdentityType)
                        | CheckedNodeKind::Model(
                            ModelForm::RecordValueType
                                | ModelForm::TupleValueType
                                | ModelForm::VariantType
                        )
                )
            )
        {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                application,
                type_id,
                0,
            ));
        }
    }

    value
        .checked_copy(work.bounds(), work.storage())
        .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))
}

fn operand(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    application_row: &SelectedEqualityApplicationRow,
    decision: &super::CheckedEqualityDecision,
    rows: EqualityRows<'_, SelectedEqualityFactRow>,
    selected: &super::CheckedEqualityOperandDecision,
    position: usize,
    work: &mut EqualityBudget,
) -> Result<EqualityOperand, AdmittedEqualityReadError> {
    let source = operand_type(
        package,
        application,
        application_row,
        decision,
        rows,
        &selected.source_type,
        OperandFactSelection {
            position,
            role: EqualityOperandTypeRole::Source,
        },
        work,
    )?;
    match &selected.conversion_target {
        Some(target) => Ok(EqualityOperand::converted(
            source,
            operand_type(
                package,
                application,
                application_row,
                decision,
                rows,
                target,
                OperandFactSelection {
                    position,
                    role: EqualityOperandTypeRole::ConversionTarget,
                },
                work,
            )?,
        )),
        None => Ok(EqualityOperand::typed(source)),
    }
}

fn materialization_refusal(
    budget: &mut EqualityBudget,
    application: &CheckedNodeId,
    cause: EqualityMaterializationError,
) -> AdmittedEqualityReadError {
    let materialization_code = cause.code();
    let materialization_locus = match &cause {
        EqualityMaterializationError::IdentityForm { locus }
        | EqualityMaterializationError::Stopped { locus, .. } => *locus,
    };
    if let EqualityMaterializationError::Stopped { stop, .. } = cause {
        let mut error = AdmittedEqualityReadError::stopped(budget, stop);
        error.materialization_code = Some(materialization_code);
        error.materialization_locus = Some(materialization_locus);
        return error;
    }
    let mut error = read_error(
        budget,
        AdmittedEqualityReadErrorCode::Materialization,
        application,
        application,
        0,
    );
    error.materialization_code = Some(materialization_code);
    error.materialization_locus = Some(materialization_locus);
    if error.stop.is_none() {
        error.materialization = Some(cause);
    }
    error
}

fn join_source_unit(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    unit_node: &CheckedNodeId,
    expected_id: &UnitId,
    rows: EqualityRows<'_, SelectedSourceUnitRow>,
    work: &mut EqualityBudget,
) -> Result<(), AdmittedEqualityReadError> {
    charge_work(work, application, unit_node)?;
    let Some(node) = package.node(unit_node) else {
        return Err(missing_witness(
            application,
            unit_node,
            EqualityWitnessKind::SourceUnit,
            work,
        ));
    };
    let CheckedNodeOwner::Source {
        authority,
        identity,
    } = node.owner.as_ref().ok_or_else(|| {
        missing_witness(
            application,
            unit_node,
            EqualityWitnessKind::QuantityType,
            work,
        )
    })?
    else {
        return Err(missing_witness(
            application,
            unit_node,
            EqualityWitnessKind::QuantityType,
            work,
        ));
    };
    let mut found = None;
    for row in rows {
        charge_work(work, application, &row.structural_node)?;
        if row.structural_node.package.as_ref() != package.wire.name.as_ref() {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::ForeignEqualityWitness,
                application,
                &row.structural_node,
                0,
            ));
        }
        if row.structural_node == *unit_node {
            if found.is_some() {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::DuplicateEqualityWitness,
                    application,
                    unit_node,
                    0,
                ));
            }
            found = Some(row);
        }
    }
    let row = found.ok_or_else(|| {
        missing_witness(
            application,
            unit_node,
            EqualityWitnessKind::SourceUnit,
            work,
        )
    })?;
    let mut selected_source = false;
    for source in &package.lock().sources {
        charge_work(work, application, unit_node)?;
        if source.authority == *authority && source.identity == *identity {
            selected_source = true;
        }
    }
    for segment in &row.qualified_declaration {
        check_text(work, segment)?;
        charge_work(work, application, unit_node)?;
    }
    if package.node_kind(unit_node) != Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit))
        || &row.source_authority != authority
        || &row.source_identity != identity
        || !selected_source
        || node
            .declaration
            .as_ref()
            .is_none_or(|declaration| declaration.qualified_name != row.qualified_declaration)
        || row.unit_id != *expected_id
        || !matches!(expected_id, UnitId::Declared(_))
    {
        return Err(read_error(
            work,
            AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
            application,
            unit_node,
            0,
        ));
    }
    Ok(())
}

fn join_compound_root(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    root: &CheckedNodeId,
    key: &NodeKey,
    source_rows: EqualityRows<'_, SelectedSourceUnitRow>,
    work: &mut EqualityBudget,
) -> Result<(), AdmittedEqualityReadError> {
    charge_work(work, application, root)?;
    let owner = package.node(root).and_then(|node| node.owner.as_ref());
    match owner {
        Some(CheckedNodeOwner::Source { .. }) => join_source_unit(
            package,
            application,
            root,
            &UnitId::Declared(key.clone()),
            source_rows,
            work,
        ),
        Some(CheckedNodeOwner::Model { identity, node }) => {
            let mut selected = false;
            for model in package.models.selected_models() {
                charge_work(work, application, root)?;
                if model.identity == *identity && model.units.contains_key(node) {
                    selected = true;
                }
            }
            if package.node_kind(root) == Some(CheckedNodeKind::ScalarType(ScalarTypeForm::Unit))
                && selected
            {
                Ok(())
            } else {
                Err(missing_witness(
                    application,
                    root,
                    EqualityWitnessKind::QuantityType,
                    work,
                ))
            }
        }
        _ => Err(missing_witness(
            application,
            root,
            EqualityWitnessKind::QuantityType,
            work,
        )),
    }
}

fn checked_rational(
    value: &super::CheckedRational,
    application: &CheckedNodeId,
    at: &CheckedNodeId,
    work: &mut EqualityBudget,
) -> Result<Rational, AdmittedEqualityReadError> {
    charge_work(work, application, at)?;
    check_text(work, &value.numerator)?;
    check_text(work, &value.denominator)?;
    let numerator = Integer::parse_canonical(&value.numerator, work.bounds(), work.storage())
        .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
    let denominator = Integer::parse_canonical(&value.denominator, work.bounds(), work.storage())
        .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
    Rational::from_parts(&numerator, &denominator, work.bounds(), work.storage())
        .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))
}

fn validate_dimension_terms(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    application_row: &SelectedEqualityApplicationRow,
    unit_id: &UnitId,
    operand_position: usize,
    rows: EqualityRows<'_, SelectedEqualityFactRow>,
    work: &mut EqualityBudget,
) -> Result<(), AdmittedEqualityReadError> {
    let mut seen = LeasedVec::<&CheckedNodeId>::with_capacity(work.storage(), 0)
        .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
    for declaration in rows {
        charge_work(work, application, &declaration.structural_node)?;
        if declaration.checked_application != *application
            || !matches!(&declaration.fact,
                EqualityFactWitness::DimensionDeclaration { unit_id: id, operand_position: position, .. }
                if id == unit_id && *position == operand_position)
            || seen.binary_search(&&declaration.structural_node).is_ok()
        {
            continue;
        }
        seen.insert_unique(&declaration.structural_node)
            .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
        let body = match package.term(&declaration.structural_node) {
            Some(CheckedTerm::NominalBody(body)) => body,
            Some(_)
                if matches!(
                    package
                        .node(&declaration.structural_node)
                        .and_then(|node| node.owner.as_ref()),
                    Some(CheckedNodeOwner::Model { .. })
                ) =>
            {
                continue;
            }
            _ => {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &declaration.structural_node,
                    0,
                ));
            }
        };
        let Some(terms) = body.dimension_details() else {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                application,
                &declaration.structural_node,
                0,
            ));
        };
        for (ordinal, term) in terms.iter().enumerate() {
            charge_work(work, application, &term.dimension_node_id)?;
            check_text(work, &term.exponent)?;
            let fact = selected_fact(
                package,
                application,
                application_row,
                rows,
                &declaration.structural_node,
                EqualityWitnessKind::BaseDimensionTerm,
                |fact| {
                    matches!(fact, EqualityFactWitness::DimensionTerm {
                    unit_id: id, operand_position: position, ordinal: n, .. }
                    if id == unit_id && *position == operand_position && *n == ordinal)
                },
                work,
            )?;
            let EqualityFactWitness::DimensionTerm {
                base,
                base_node,
                exponent,
                ..
            } = &fact.fact
            else {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &declaration.structural_node,
                    0,
                ));
            };
            if fact.structural_key != declaration.structural_key
                || *base_node != term.dimension_node_id
                || exponent != &term.exponent
            {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &declaration.structural_node,
                    0,
                ));
            }
            let base_row = selected_fact(
                package,
                application,
                application_row,
                rows,
                base_node,
                EqualityWitnessKind::BaseDimensionTerm,
                |fact| {
                    matches!(fact, EqualityFactWitness::DimensionDeclaration {
                    unit_id: id, operand_position: position, role: EqualityDimensionRole::BaseDimension, .. }
                    if id == unit_id && *position == operand_position)
                },
                work,
            )?;
            if &base_row.structural_key != base {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    base_node,
                    0,
                ));
            }
        }
    }
    Ok(())
}

fn quantity_unit(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    application_row: &SelectedEqualityApplicationRow,
    decision: &super::CheckedEqualityDecision,
    unit: &super::CheckedResolvedEqualityUnit,
    rows: EqualityRows<'_, SelectedEqualityFactRow>,
    source_rows: EqualityRows<'_, SelectedSourceUnitRow>,
    work: &mut EqualityBudget,
) -> Result<(EqualityUnitDescriptor, StorageLease), AdmittedEqualityReadError> {
    let roles = [
        (0, EqualityUnitRole::Source, &decision.left.source_type),
        (1, EqualityUnitRole::Source, &decision.right.source_type),
    ];
    let targets = [
        decision.left.conversion_target.as_ref(),
        decision.right.conversion_target.as_ref(),
    ];
    let binding = roles
        .iter()
        .find(|(_, _, id)| **id == unit.quantity_type)
        .map(|(position, role, _)| (*position, *role))
        .or_else(|| {
            targets
                .iter()
                .enumerate()
                .find(|(_, id)| id.is_some_and(|id| *id == unit.quantity_type))
                .map(|(position, _)| (position, EqualityUnitRole::ConversionTarget))
        })
        .ok_or_else(|| {
            missing_witness(
                application,
                &unit.quantity_type,
                EqualityWitnessKind::QuantityType,
                work,
            )
        })?;
    let row = selected_fact(
        package,
        application,
        application_row,
        rows,
        &unit.unit,
        EqualityWitnessKind::QuantityType,
        |fact| {
            matches!(fact, EqualityFactWitness::Unit { quantity_type, operand_position, role, .. }
            if *quantity_type == unit.quantity_type && *operand_position == binding.0 && *role == binding.1)
        },
        work,
    )?;
    let EqualityFactWitness::Unit { unit_id, .. } = &row.fact else {
        return Err(read_error(
            work,
            AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
            application,
            &unit.unit,
            0,
        ));
    };
    let expected_kind = match &unit.form {
        CheckedResolvedEqualityUnitForm::Declared { .. } => {
            CheckedNodeKind::ScalarType(ScalarTypeForm::Unit)
        }
        CheckedResolvedEqualityUnitForm::Compound { .. } => {
            CheckedNodeKind::ScalarType(ScalarTypeForm::CompoundUnit)
        }
    };
    if package.node_kind(&unit.unit) != Some(expected_kind) {
        return Err(read_error(
            work,
            AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
            application,
            &unit.unit,
            0,
        ));
    }
    if matches!(
        package
            .node(&unit.unit)
            .and_then(|node| node.owner.as_ref()),
        Some(CheckedNodeOwner::Source { .. })
    ) {
        join_source_unit(package, application, &unit.unit, unit_id, source_rows, work)?;
    }
    let dimensions = |terms: &[super::CheckedUnitDimensionTerm],
                      role,
                      work: &mut EqualityBudget|
     -> Result<LeasedVec<(NodeKey, Integer)>, AdmittedEqualityReadError> {
        let mut result = LeasedVec::with_capacity(work.storage(), terms.len())
            .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
        for term in terms {
            let fact = selected_fact(
                package,
                application,
                application_row,
                rows,
                &term.dimension,
                EqualityWitnessKind::BaseDimensionTerm,
                |fact| {
                    matches!(fact, EqualityFactWitness::DimensionDeclaration { unit_id: id, operand_position, role: r, .. }
                    if id == unit_id && *operand_position == binding.0 && *r == role)
                },
                work,
            )?;
            let exponent = Integer::parse_canonical(&term.exponent, work.bounds(), work.storage())
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
            result
                .push((fact.structural_key.clone(), exponent))
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
        }
        Ok(result)
    };
    let (form, storage) = match &unit.form {
        CheckedResolvedEqualityUnitForm::Declared {
            dimension_node,
            dimension_terms,
            root_unit,
            path,
        } => {
            if unit_id.declared_key() != Some(&row.structural_key) {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &unit.unit,
                    0,
                ));
            }
            let dimension = selected_fact(
                package,
                application,
                application_row,
                rows,
                dimension_node,
                EqualityWitnessKind::DimensionDeclaration,
                |fact| {
                    matches!(fact, EqualityFactWitness::DimensionDeclaration { unit_id: id, operand_position, role: EqualityDimensionRole::UnitDimension, .. }
                    if id == unit_id && *operand_position == binding.0)
                },
                work,
            )?;

            let dimension_key = dimension.structural_key.clone();
            let dimension_terms =
                dimensions(dimension_terms, EqualityDimensionRole::BaseDimension, work)?;

            let mut edges = LeasedVec::with_capacity(work.storage(), path.len())
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;

            let mut source = &unit.unit;
            for (ordinal, edge) in path.iter().enumerate() {
                let fact = selected_fact(
                    package,
                    application,
                    application_row,
                    rows,
                    source,
                    EqualityWitnessKind::ConversionEdgeTarget,
                    |fact| {
                        matches!(fact, EqualityFactWitness::ConversionEdge { unit_id: id, operand_position, ordinal: n, .. }
                        if id == unit_id && *operand_position == binding.0 && *n == ordinal)
                    },
                    work,
                )?;
                let EqualityFactWitness::ConversionEdge {
                    target,
                    target_node,
                    scale,
                    offset,
                    ..
                } = &fact.fact
                else {
                    return Err(read_error(
                        work,
                        AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                        application,
                        &fact.structural_node,
                        0,
                    ));
                };
                for rational in [&edge.scale, &edge.offset] {
                    check_text(work, &rational.numerator)?;
                    check_text(work, &rational.denominator)?;
                }
                if target_node != &edge.target || scale != &edge.scale || offset != &edge.offset {
                    return Err(read_error(
                        work,
                        AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                        application,
                        &fact.structural_node,
                        0,
                    ));
                }
                if matches!(
                    package.node(source).and_then(|node| node.owner.as_ref()),
                    Some(CheckedNodeOwner::Source { .. })
                ) {
                    let Some(CheckedTerm::NominalBody(body)) = package.term(source) else {
                        return Err(read_error(
                            work,
                            AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                            application,
                            source,
                            0,
                        ));
                    };
                    let Some((_, selected_target, selected_scale, selected_offset)) =
                        body.unit_details()
                    else {
                        return Err(read_error(
                            work,
                            AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                            application,
                            source,
                            0,
                        ));
                    };
                    if selected_target != Some(&edge.target)
                        || selected_scale != &edge.scale
                        || selected_offset != &edge.offset
                    {
                        return Err(read_error(
                            work,
                            AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                            application,
                            source,
                            0,
                        ));
                    }
                }
                if matches!(
                    package
                        .node(&edge.target)
                        .and_then(|node| node.owner.as_ref()),
                    Some(CheckedNodeOwner::Source { .. })
                ) {
                    let Some(CheckedTerm::NominalBody(body)) = package.term(&edge.target) else {
                        return Err(read_error(
                            work,
                            AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                            application,
                            &edge.target,
                            0,
                        ));
                    };
                    let Some((target_dimension, _, _, _)) = body.unit_details() else {
                        return Err(read_error(
                            work,
                            AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                            application,
                            &edge.target,
                            0,
                        ));
                    };
                    selected_fact(
                        package,
                        application,
                        application_row,
                        rows,
                        target_dimension,
                        EqualityWitnessKind::DimensionDeclaration,
                        |fact| {
                            matches!(fact, EqualityFactWitness::DimensionDeclaration {
                            unit_id: id, operand_position, role: EqualityDimensionRole::ConversionDimension, .. }
                            if id == unit_id && *operand_position == binding.0)
                        },
                        work,
                    )?;
                }

                edges
                    .push(EqualityUnitEdgeDescriptor {
                        target: target.clone(),
                        scale: checked_rational(scale, application, &fact.structural_node, work)?,
                        offset: checked_rational(offset, application, &fact.structural_node, work)?,
                    })
                    .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;

                source = &edge.target;
            }
            if source != root_unit {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    root_unit,
                    0,
                ));
            }
            let (dimension_terms, mut storage) = dimension_terms.into_parts();
            let (edges, edge_storage) = edges.into_parts();
            storage
                .merge(edge_storage)
                .expect("unit descriptor uses one owner");
            (
                EqualityUnitForm::Declared {
                    dimension_node: dimension_key,
                    dimension_terms,
                    path: edges,
                },
                storage,
            )
        }
        CheckedResolvedEqualityUnitForm::Compound {
            dimension_terms,
            terms,
        } => {
            let Some(root_terms) = unit_id.compound_terms() else {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &unit.unit,
                    0,
                ));
            };
            if root_terms.len() != terms.len() {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &unit.unit,
                    0,
                ));
            }
            for ((root_key, exponent), term) in root_terms.iter().zip(terms) {
                join_compound_root(
                    package,
                    application,
                    &term.root_unit,
                    root_key,
                    source_rows,
                    work,
                )?;
                check_text(work, &term.exponent)?;

                if &Integer::parse_canonical(&term.exponent, work.bounds(), work.storage())
                    .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?
                    != exponent
                {
                    return Err(read_error(
                        work,
                        AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                        application,
                        &term.root_unit,
                        0,
                    ));
                }
            }
            let (dimension_terms, storage) =
                dimensions(dimension_terms, EqualityDimensionRole::CompoundBase, work)?
                    .into_parts();
            (EqualityUnitForm::Compound { dimension_terms }, storage)
        }
    };
    validate_dimension_terms(
        package,
        application,
        application_row,
        unit_id,
        binding.0,
        rows,
        work,
    )?;

    Ok((
        EqualityUnitDescriptor {
            id: unit_id.clone(),
            form,
        },
        storage,
    ))
}

fn enum_descriptors(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    application_row: &SelectedEqualityApplicationRow,
    decision: &super::CheckedEqualityDecision,
    compared_type: &ValueType,
    rows: EqualityRows<'_, SelectedEqualityFactRow>,
    work: &mut EqualityBudget,
) -> Result<
    (
        LeasedVec<EqualityEnumDeclarationDescriptor>,
        LeasedVec<EqualityEnumMemberDescriptor>,
    ),
    AdmittedEqualityReadError,
> {
    struct EnumDraft {
        key: NodeKey,
        ordered: bool,
        members: LeasedVec<String>,
    }
    let mut declarations = LeasedVec::<EnumDraft>::with_capacity(work.storage(), 0)
        .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
    let mut members = LeasedVec::with_capacity(work.storage(), decision.enum_members.len())
        .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
    let ValueType::Enum(expected_shape) = compared_type else {
        return Err(missing_witness(
            application,
            &decision.left.source_type,
            EqualityWitnessKind::EnumDeclaration,
            work,
        ));
    };
    let mut expected_variants = LeasedVec::with_capacity(work.storage(), 0)
        .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
    for variant in expected_shape.variants() {
        charge_work(work, application, &decision.left.source_type)?;

        expected_variants
            .push(variant)
            .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
    }
    if decision.enum_members.len() != expected_variants.len() {
        return Err(missing_witness(
            application,
            &decision.left.source_type,
            EqualityWitnessKind::EnumMember,
            work,
        ));
    }
    let compared_node = decision
        .left
        .conversion_target
        .as_ref()
        .unwrap_or(&decision.left.source_type);
    for wire in &decision.enum_members {
        let row = selected_fact(
            package,
            application,
            application_row,
            rows,
            &wire.member,
            EqualityWitnessKind::EnumMember,
            |fact| {
                matches!(fact, EqualityFactWitness::EnumMember { member_node, .. }
                if *member_node == wire.member)
            },
            work,
        )?;
        let EqualityFactWitness::EnumMember {
            source_declaration,
            source_declaration_node,
            declaration,
            declaration_node,
            member,
            member_node,
            case,
            ordinal,
            ordered,
        } = &row.fact
        else {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                application,
                &wire.member,
                0,
            ));
        };
        check_text(work, case)?;
        if &wire.enum_type != compared_node
            || source_declaration_node != &wire.enum_type
            || member_node != &wire.member
            || member != &row.structural_key
            || case != &wire.case
            || u64::try_from(*ordinal).ok() != Some(wire.ordinal)
            || ordered != &wire.ordered
            || !matches!(
                package.node_kind(source_declaration_node),
                Some(
                    CheckedNodeKind::ScalarType(ScalarTypeForm::Enum)
                        | CheckedNodeKind::Model(ModelForm::VariantType)
                )
            )
            || !matches!(
                package.node_kind(declaration_node),
                Some(
                    CheckedNodeKind::ScalarType(ScalarTypeForm::Enum)
                        | CheckedNodeKind::Model(ModelForm::VariantType)
                )
            )
            || package.node_kind(member_node) != Some(CheckedNodeKind::Value(ValueForm::EnumValue))
            || package
                .node(member_node)
                .is_none_or(|node| node.semantic_type != *declaration_node)
        {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                application,
                &wire.member,
                0,
            ));
        }
        let Some(ValueType::Enum(shape)) = row.value_type.as_deref() else {
            return Err(missing_witness(
                application,
                &wire.member,
                EqualityWitnessKind::EnumDeclaration,
                work,
            ));
        };

        let Some(variant) = expected_variants.get(*ordinal).copied() else {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                application,
                &wire.member,
                0,
            ));
        };
        charge_work_amount(
            work,
            application,
            &wire.member,
            u64::try_from(expected_variants.len()).unwrap_or(u64::MAX),
        )?;
        if shape != expected_shape
            || shape.is_ordered() != *ordered
            || variant.owner() != source_declaration
            || variant.case() != &**case
        {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                application,
                &wire.member,
                0,
            ));
        }
        charge_work_amount(
            work,
            application,
            &wire.member,
            u64::try_from(declarations.len()).unwrap_or(u64::MAX),
        )?;
        let declaration_index = declarations.iter().position(|row| row.key == *declaration);
        if let Some(index) = declaration_index {
            let declaration_row = declarations.get_mut(index).expect("selected enum row");
            if declaration_row.ordered != *ordered || declaration_row.members.len() != *ordinal {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &wire.member,
                    0,
                ));
            }

            let (case, lease) = native_join_storage::copy_text(case, work.storage())
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
            declaration_row
                .members
                .push(case.into_string())
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
            declaration_row.members.retain_payload(lease);
        } else {
            if *ordinal != 0 {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &wire.member,
                    0,
                ));
            }

            let mut names = LeasedVec::with_capacity(work.storage(), 0)
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
            let (case, lease) = native_join_storage::copy_text(case, work.storage())
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
            names
                .push(case.into_string())
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
            names.retain_payload(lease);
            declarations
                .push(EnumDraft {
                    key: declaration.clone(),
                    ordered: *ordered,
                    members: names,
                })
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
        }

        let (case, lease) = native_join_storage::copy_text(case, work.storage())
            .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
        members
            .push(EqualityEnumMemberDescriptor {
                variant: variant.clone(),
                declaration: declaration.clone(),
                member: member.clone(),
                ordered: *ordered,
                position: *ordinal,
                case,
            })
            .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
        members.retain_payload(lease);
    }
    let mut output = LeasedVec::with_capacity(work.storage(), declarations.len())
        .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
    let (declarations, _draft_storage) = declarations.into_parts();
    for declaration in declarations {
        let (names, lease) = declaration.members.into_parts();
        output
            .push(EqualityEnumDeclarationDescriptor {
                key: declaration.key,
                ordered: declaration.ordered,
                members: names,
            })
            .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
        output.retain_payload(lease);
    }
    Ok((output, members))
}

/// An admitted equality decision held together with the storage leases of
/// the unit, enum-declaration and enum-member buffers it retains.
///
/// The decision is shared: clones refer to one allocation, and the leases are
/// released when the last handle drops.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LeasedEqualityDecision(StorageBox<RetainedDecision>);

#[derive(Debug)]
struct RetainedDecision {
    decision: AdmittedEqualityDecision,
    _storage: StorageLease,
}

impl PartialEq for RetainedDecision {
    fn eq(&self, other: &Self) -> bool {
        self.decision == other.decision
    }
}
impl Eq for RetainedDecision {}

impl std::ops::Deref for LeasedEqualityDecision {
    type Target = AdmittedEqualityDecision;
    fn deref(&self) -> &AdmittedEqualityDecision {
        &self.0.decision
    }
}

impl AsRef<AdmittedEqualityDecision> for LeasedEqualityDecision {
    fn as_ref(&self) -> &AdmittedEqualityDecision {
        &self.0.decision
    }
}

impl CheckedPackageV2 {
    /// Read one complete retained equality under caller-owned bounds and
    /// storage, keeping a validation refusal distinct from an execution stop.
    #[implements("FR-353-AC-4")]
    pub fn admitted_equality_bounded(
        &self,
        application: &CheckedNodeId,
        occurrence: &CheckedOccurrence,
        application_rows: &[SelectedEqualityApplicationRow],
        fact_rows: &[SelectedEqualityFactRow],
        source_unit_rows: &[SelectedSourceUnitRow],
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<LeasedEqualityDecision, AdmittedEqualityBoundedReadError> {
        let mut work = EqualityBudget::bounded(bounds, storage);
        self.admitted_equality_in(
            application,
            occurrence,
            EqualityRows::All(application_rows),
            EqualityRows::All(fact_rows),
            EqualityRows::All(source_unit_rows),
            false,
            &mut work,
        )
        .map_err(bounded_equality_error)
    }

    /// Read a complete retained equality from an already charged selection of
    /// producer rows. The row references remain borrowed; the caller's leases
    /// continue to own the selection storage.
    pub(super) fn admitted_equality_selected_bounded(
        &self,
        application: &CheckedNodeId,
        occurrence: &CheckedOccurrence,
        application_rows: &[&SelectedEqualityApplicationRow],
        fact_rows: &[&SelectedEqualityFactRow],
        source_unit_rows: &[&SelectedSourceUnitRow],
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<LeasedEqualityDecision, AdmittedEqualityBoundedReadError> {
        let mut work = EqualityBudget::bounded(bounds, storage);
        self.admitted_equality_in(
            application,
            occurrence,
            EqualityRows::Selected(application_rows),
            EqualityRows::Selected(fact_rows),
            EqualityRows::Selected(source_unit_rows),
            false,
            &mut work,
        )
        .map_err(bounded_equality_error)
    }

    /// Read from a selected application row and the borrowed complete fact
    /// and source-unit channels. Those channels are filtered by application
    /// and occurrence during the join, without copying their payloads.
    pub(super) fn admitted_equality_selected_with_whole_facts_bounded(
        &self,
        application: &CheckedNodeId,
        occurrence: &CheckedOccurrence,
        application_rows: &[SelectedEqualityApplicationRow],
        fact_rows: &[SelectedEqualityFactRow],
        source_unit_rows: &[SelectedSourceUnitRow],
        bounds: &Bounds,
        storage: &StorageBudget,
    ) -> Result<LeasedEqualityDecision, AdmittedEqualityBoundedReadError> {
        let mut work = EqualityBudget::bounded(bounds, storage);
        self.admitted_equality_in(
            application,
            occurrence,
            EqualityRows::All(application_rows),
            EqualityRows::All(fact_rows),
            EqualityRows::All(source_unit_rows),
            true,
            &mut work,
        )
        .map_err(bounded_equality_error)
    }

    #[implements("FR-353-AC-4")]
    pub(super) fn admitted_equality_in(
        &self,
        application: &CheckedNodeId,
        occurrence: &CheckedOccurrence,
        application_rows: EqualityRows<'_, SelectedEqualityApplicationRow>,
        fact_rows: EqualityRows<'_, SelectedEqualityFactRow>,
        source_unit_rows: EqualityRows<'_, SelectedSourceUnitRow>,
        filter_application_rows: bool,
        work: &mut EqualityBudget,
    ) -> Result<LeasedEqualityDecision, AdmittedEqualityReadError> {
        charge_work(work, application, application)?;
        if application.package.as_ref() != self.wire.name.as_ref() {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::ForeignApplication,
                application,
                application,
                0,
            ));
        }
        let Some(position) = self.node_position(application) else {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::UnknownApplication,
                application,
                application,
                0,
            ));
        };
        let Some(CheckedTerm::Application { operation, .. }) = self.term_at(position) else {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::WrongApplicationForm,
                application,
                application,
                0,
            ));
        };
        if operation.identity().and_then(equality_operator).is_none() {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::NonEqualityApplication,
                application,
                application,
                0,
            ));
        }

        let source_position =
            self.source_position(application, &occurrence.role, occurrence.ordinal);
        if !self.wire.semantic_graph.nodes[position]
            .occurrences
            .contains(occurrence)
            || source_position.is_none()
        {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::WrongOccurrence,
                application,
                application,
                0,
            ));
        }
        let Some(data) = self.wire.checked_term_data.as_ref() else {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::UnavailableEqualityDecision,
                application,
                application,
                0,
            ));
        };
        let mut selected = None;
        for decision in &data.equality_decisions {
            charge_work(work, application, &decision.application)?;
            if &decision.application == application && &decision.occurrence == occurrence {
                selected = Some(decision);
                break;
            }
        }
        let Some(decision) = selected else {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::UnavailableEqualityDecision,
                application,
                application,
                0,
            ));
        };
        let (expected_form, expected_operator) = match decision.schedule {
            super::CheckedEqualitySchedule::Float => {
                (ExpressionForm::Call, ApplicationOperator::Call)
            }
            super::CheckedEqualitySchedule::Text
            | super::CheckedEqualitySchedule::Enum
            | super::CheckedEqualitySchedule::Quantity
            | super::CheckedEqualitySchedule::Plan => {
                (ExpressionForm::Binary, ApplicationOperator::Binary)
            }
        };
        if self.kinds.get(position) != Some(&CheckedNodeKind::Expression(expected_form)) {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::WrongApplicationForm,
                application,
                application,
                0,
            ));
        }
        let Some(CheckedTerm::Application {
            operator,
            operation,
            ..
        }) = self.term_at(position)
        else {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::WrongApplicationForm,
                application,
                application,
                0,
            ));
        };
        if *operator != expected_operator {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::WrongApplicationForm,
                application,
                application,
                0,
            ));
        }
        if operation.identity().and_then(equality_operator).is_none() {
            return Err(read_error(
                work,
                AdmittedEqualityReadErrorCode::NonEqualityApplication,
                application,
                application,
                0,
            ));
        }

        let mut row = None;
        let mut seen_rows = LeasedVec::with_capacity(work.storage(), 0)
            .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
        for candidate in application_rows {
            charge_work(work, application, &candidate.application)?;
            if filter_application_rows
                && (&candidate.application != application || &candidate.occurrence != occurrence)
            {
                continue;
            }
            check_node_key_text(work, &candidate.node_key)?;
            if candidate.application.package.as_ref() != self.wire.name.as_ref() {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::ForeignEqualityWitness,
                    application,
                    &candidate.application,
                    0,
                ));
            }
            if seen_rows
                .binary_search(&(&candidate.application, &candidate.occurrence))
                .is_ok()
            {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::DuplicateEqualityWitness,
                    application,
                    &candidate.application,
                    0,
                ));
            }

            seen_rows
                .insert_unique((&candidate.application, &candidate.occurrence))
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;

            let candidate_source = self.source_position(
                &candidate.application,
                &candidate.occurrence.role,
                candidate.occurrence.ordinal,
            );
            for _ in &candidate.source_map_entry.regions {
                charge_work(work, application, &candidate.application)?;
            }
            let mut candidate_decision = None;
            for possible_decision in &data.equality_decisions {
                charge_work(work, application, &possible_decision.application)?;
                if possible_decision.application == candidate.application
                    && possible_decision.occurrence == candidate.occurrence
                {
                    candidate_decision = Some(possible_decision);
                    break;
                }
            }
            let candidate_expected =
                candidate_decision.map(|candidate_decision| match candidate_decision.schedule {
                    super::CheckedEqualitySchedule::Float => {
                        (ExpressionForm::Call, ApplicationOperator::Call)
                    }
                    super::CheckedEqualitySchedule::Text
                    | super::CheckedEqualitySchedule::Enum
                    | super::CheckedEqualitySchedule::Quantity
                    | super::CheckedEqualitySchedule::Plan => {
                        (ExpressionForm::Binary, ApplicationOperator::Binary)
                    }
                });
            let candidate_valid = self
                .node_position(&candidate.application)
                .zip(candidate_expected)
                .is_some_and(|(position, (form, expected_operator))| {
                    self.kinds.get(position) == Some(&CheckedNodeKind::Expression(form))
                        && matches!(self.term_at(position), Some(CheckedTerm::Application {
                        operator, operation, ..
                    }) if *operator == expected_operator
                        && operation.identity().and_then(equality_operator).is_some())
                })
                && candidate_source.and_then(|position| self.wire.source_map.get(position))
                    == Some(&candidate.source_map_entry)
                && *candidate.location.node() == candidate.node_key
                && candidate.location.occurrence().ordinal() == candidate.occurrence.ordinal
                && candidate.location.occurrence().role().as_str()
                    == candidate.occurrence.role.as_wire();
            if !candidate_valid {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &candidate.application,
                    0,
                ));
            }
            if &candidate.application == application && &candidate.occurrence == occurrence {
                row = Some(candidate);
            }
        }
        let Some(row) = row else {
            return Err(missing_witness(
                application,
                application,
                EqualityWitnessKind::Application,
                work,
            ));
        };

        let mut units = LeasedVec::with_capacity(work.storage(), decision.units.len())
            .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
        for unit in &decision.units {
            let (projected, storage) = quantity_unit(
                self,
                application,
                row,
                decision,
                unit,
                fact_rows,
                source_unit_rows,
                work,
            )?;

            units
                .push(projected)
                .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?;
            units.retain_payload(storage);
        }
        charge_work(work, application, &decision.left.source_type)?;
        let left = operand(
            self,
            application,
            row,
            decision,
            fact_rows,
            &decision.left,
            0,
            work,
        )?;
        charge_work(work, application, &decision.right.source_type)?;
        let right = operand(
            self,
            application,
            row,
            decision,
            fact_rows,
            &decision.right,
            1,
            work,
        )?;
        let schedule = match decision.schedule {
            super::CheckedEqualitySchedule::Float => EqualitySchedule::Float,
            super::CheckedEqualitySchedule::Text => EqualitySchedule::Text,
            super::CheckedEqualitySchedule::Enum => EqualitySchedule::Enum,
            super::CheckedEqualitySchedule::Quantity => EqualitySchedule::Quantity,
            super::CheckedEqualitySchedule::Plan => EqualitySchedule::Plan,
        };
        if schedule == EqualitySchedule::Float {
            if decision.left.conversion_target.is_some()
                || decision.right.conversion_target.is_some()
            {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &decision.right.source_type,
                    0,
                ));
            }
            let left_type = left.target().unwrap_or_else(|| left.source());
            let right_type = right.target().unwrap_or_else(|| right.source());
            if !matches!(left_type, ValueType::Float(_))
                || !matches!(right_type, ValueType::Float(_))
                || left_type != right_type
            {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &decision.right.source_type,
                    0,
                ));
            }
        }
        let (enum_declarations, enum_members) = if schedule == EqualitySchedule::Enum {
            let compared = left.target().unwrap_or_else(|| left.source());
            if right.target().unwrap_or_else(|| right.source()) != compared {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &decision.right.source_type,
                    0,
                ));
            }
            enum_descriptors(self, application, row, decision, compared, fact_rows, work)?
        } else {
            (
                LeasedVec::with_capacity(work.storage(), 0)
                    .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?,
                LeasedVec::with_capacity(work.storage(), 0)
                    .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))?,
            )
        };

        let (units, mut retained_storage) = units.into_parts();
        let (enum_members, member_storage) = enum_members.into_parts();
        retained_storage
            .merge(member_storage)
            .expect("equality descriptor uses one owner");
        let (enum_declarations, declaration_storage) = enum_declarations.into_parts();
        retained_storage
            .merge(declaration_storage)
            .expect("equality descriptor uses one owner");
        let descriptor = EqualityDecisionDescriptor {
            location: row.location.clone(),
            operator: match decision.operator {
                CheckedEqualityOperator::Equal => EqualityOperator::Equal,
                CheckedEqualityOperator::NotEqual => EqualityOperator::NotEqual,
            },
            left,
            right,
            schedule,
            units,
            enum_declarations,
            enum_members,
        };

        // The minted decision keeps the descriptor's buffers, so their leases
        // move into the result with it; a refused mint releases them here.
        let decision =
            mint_admitted_equality_decision(ReaderSeal, descriptor, work.bounds(), work.storage())
                .map_err(|cause| materialization_refusal(work, application, cause))?;
        let retained = RetainedDecision {
            decision,
            _storage: retained_storage,
        };
        StorageBox::admitted(retained, work.bounds(), work.storage())
            .map(LeasedEqualityDecision)
            .map_err(|stop| AdmittedEqualityReadError::stopped(work, stop))
    }
}

fn bounded_equality_error(error: AdmittedEqualityReadError) -> AdmittedEqualityBoundedReadError {
    match error.stop {
        Some(stop) => AdmittedEqualityBoundedReadError::Stopped(stop),
        None => AdmittedEqualityBoundedReadError::Refused(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use filament_exact::{CancelCause, LimitKind, Needed, PhysicalStop, StorageClass};
    use ix_trace_rs::trace;

    /// A witness refusal owns its loci while they fit the storage bound. A
    /// bound one byte short of them, or cancellation observed while copying
    /// them, returns that original stop with no partial refusal: no locus,
    /// witness kind or descriptor, and no live storage.
    #[test]
    #[trace("TC-467", "FR-353-AC-7", "FR-038-AC-517", "FR-358-AC-8")]
    fn a_witness_refusal_that_cannot_hold_its_loci_returns_the_original_stop() {
        let application = super::super::test_support::node_id('a');
        let at = super::super::test_support::node_id('b');
        let refuse = |bounds: &Bounds, storage: &StorageBudget| {
            let mut work = EqualityBudget::bounded(bounds, storage);
            missing_witness(&application, &at, EqualityWitnessKind::TextType, &mut work)
        };
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let ample = StorageBudget::new(StorageClass::Workspace, u64::MAX);
        let refused = refuse(&bounds, &ample);
        assert_eq!(
            refused.code,
            AdmittedEqualityReadErrorCode::UnavailableEqualityWitness
        );
        assert_eq!(refused.witness, Some(EqualityWitnessKind::TextType));
        assert!(refused.application.is_some() && refused.at.is_some());
        assert_eq!(refused.stop, None);
        let needed = ample.live();
        assert!(needed > 0, "the refusal owns its loci");
        drop(refused);
        assert_eq!(ample.live(), 0);

        let short = StorageBudget::new(StorageClass::Workspace, needed - 1);
        let stopped = refuse(&bounds, &short);
        assert_eq!(stopped.code, AdmittedEqualityReadErrorCode::Stopped);
        assert!(matches!(
            stopped.stop,
            Some(Stop::Physical(PhysicalStop::WorkspaceLimit { bound, .. })) if bound == needed - 1
        ));
        assert!(stopped.application.is_none() && stopped.at.is_none());
        assert_eq!(stopped.witness, None);
        assert!(stopped.materialization.is_none());
        assert_eq!(short.live(), 0);

        let bounds = super::super::native_join_budget::JoinExecution::for_reader(
            super::super::CheckedPackageReadLimits::bounded(),
        )
        .bounds;
        bounds.cancel().cancel(CancelCause::Deadline);
        let storage = filament_exact::StorageBudget::new(StorageClass::Workspace, u64::MAX);
        let stopped = refuse(&bounds, &storage);
        assert_eq!(stopped.code, AdmittedEqualityReadErrorCode::Stopped);
        assert!(matches!(stopped.stop, Some(Stop::Cancelled { .. })));
        assert_eq!(stopped.witness, None);
        assert_eq!(storage.live(), 0);
    }

    #[test]
    #[trace("FR-353-AC-4", "FR-358-AC-7")]
    fn materialization_stops_keep_the_exact_cause_and_locus_without_work_debit() {
        let application = super::super::test_support::node_id('a');
        let locus = EqualityMaterializationLocus::EnumMember { row: 1 };
        for stop in [
            Stop::Cancelled {
                cause: CancelCause::Deadline,
            },
            Stop::ValueLimit {
                limit: LimitKind::TextInputBytes,
                bound: 4,
                needed: Needed::Exact(7),
            },
            Stop::Physical(PhysicalStop::WorkspaceLimit {
                class: StorageClass::Workspace,
                bound: 8,
                requested: Needed::Exact(9),
            }),
            Stop::Physical(PhysicalStop::Allocation { requested_bytes: 9 }),
        ] {
            let bounds = crate::checked_package::v2::test_unbounded_bounds();
            let storage = StorageBudget::new(StorageClass::Workspace, 0);
            let mut work = EqualityBudget::bounded(&bounds, &storage);
            let refused = materialization_refusal(
                &mut work,
                &application,
                EqualityMaterializationError::Stopped {
                    locus,
                    stop: stop.clone(),
                },
            );
            assert_eq!(refused.code, AdmittedEqualityReadErrorCode::Stopped);
            assert_eq!(refused.stop, Some(stop));
            assert_eq!(
                refused.materialization_code,
                Some(EqualityMaterializationCode::Stopped)
            );
            assert_eq!(refused.materialization_locus, Some(locus));
            assert!(refused.application.is_none());
        }
    }

    #[test]
    #[trace("FR-353-AC-4", "FR-038-AC-517")]
    fn bounded_equality_keeps_refusal_distinct_from_stop() {
        let stopped = bounded_equality_error(AdmittedEqualityReadError::stopped(
            &EqualityBudget::bounded(
                &super::super::native_join_budget::JoinExecution::for_reader(
                    super::super::CheckedPackageReadLimits::bounded(),
                )
                .bounds,
                &filament_exact::StorageBudget::new(StorageClass::Workspace, u64::MAX),
            ),
            Stop::Cancelled {
                cause: CancelCause::Requested,
            },
        ));
        assert!(matches!(
            stopped,
            AdmittedEqualityBoundedReadError::Stopped(Stop::Cancelled {
                cause: CancelCause::Requested
            })
        ));

        let refused = bounded_equality_error(AdmittedEqualityReadError {
            code: AdmittedEqualityReadErrorCode::UnavailableEqualityWitness,
            application: None,
            at: None,
            witness: Some(EqualityWitnessKind::TextType),
            materialization_code: None,
            materialization_locus: None,
            materialization: None,
            stop: None,
        });
        assert!(matches!(
            refused,
            AdmittedEqualityBoundedReadError::Refused(AdmittedEqualityReadError {
                code: AdmittedEqualityReadErrorCode::UnavailableEqualityWitness,
                stop: None,
                ..
            })
        ));
    }

    #[test]
    #[trace("FR-353-AC-4", "FR-038-AC-517")]
    fn bounded_equality_reader_propagates_stop_and_refusal() {
        let package = super::super::relationship_end::tests::admitted().0;
        let application: CheckedNodeId = serde_json::from_value(serde_json::json!({
            "package": package.name(), "path": ["bounded-equality-unknown"], "ordinal": 0
        }))
        .expect("node id");
        let occurrence = CheckedOccurrence {
            role: super::super::CheckedOccurrenceRole::Expression,
            ordinal: 0,
        };
        let bounds = crate::checked_package::v2::test_unbounded_bounds();
        let storage = StorageBudget::new(StorageClass::Workspace, u64::MAX);
        let refusal = package
            .admitted_equality_bounded(&application, &occurrence, &[], &[], &[], &bounds, &storage)
            .expect_err("an unknown application is a validation refusal");
        assert!(matches!(
            refusal,
            AdmittedEqualityBoundedReadError::Refused(AdmittedEqualityReadError {
                code: AdmittedEqualityReadErrorCode::UnknownApplication,
                stop: None,
                ..
            })
        ));

        let stopped_bounds = crate::checked_package::v2::test_unbounded_bounds();
        stopped_bounds.cancel().cancel(CancelCause::Requested);
        assert!(matches!(
            package.admitted_equality_bounded(
                &application,
                &occurrence,
                &[],
                &[],
                &[],
                &stopped_bounds,
                &storage,
            ),
            Err(AdmittedEqualityBoundedReadError::Stopped(Stop::Cancelled {
                cause: CancelCause::Requested
            }))
        ));
    }
}
