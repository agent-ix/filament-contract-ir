// SPDX-License-Identifier: AGPL-3.0-or-later
//! Structural admission and bounded reads of producer-selected equality decisions.

use super::checked_term_data::{CheckedEqualityOperator, CheckedTermDataV2};
use super::dispatch_projection::{self, data_site};
use super::exact_projection::SelectedSourceUnitRow;
use super::extension::integer_range_bounds;
use super::operations::is_type_shaped;
use super::stage_storage::{self, Path};
use super::{
    ApplicationOperator, BoundedDomainForm, CheckedNodeKind, CheckedNodeOwner, CheckedPackageV2,
    CheckedPackageWireV2, CheckedResolvedEqualityUnitForm, CheckedTerm, ExpressionForm, ModelForm,
    NativeJoinBudget, NativeJoinChargeKind, ScalarTypeForm, ValueForm, WorkMeter,
};
use crate::checked_package::common::ValidationFailure;
use crate::checked_package::shared::{CheckedNodeId, CheckedOccurrence, CheckedSourceMapEntry};
use filament_exact::accounting_v2::{AdmissionResult, Counter, GrantRequest, PreflightStop};
use filament_exact::{
    accounting_v2::{Cursor, EventDescriptor, EventKind},
    FloatType, IeeeWidth, Integer, IntegerInterval, IntegerSeamV2Error, LimitKind, Location,
    NodeKey, Outcome, Rational, RationalArithmeticV2Error, RationalV2Error, RoundingMode,
    TextProfile, TextType, UnitId, V2Funded, ValueCopyV2Error, ValueFundingRequest, ValueType,
    VariantId,
};
use filament_semantic_value::accounting::{grant, GrantStop};
use filament_semantic_value::declaration::{
    AdmittedEqualityDecision, CheckedExactError, EqualityDecisionDescriptor,
    EqualityEnumDeclarationDescriptor, EqualityEnumMemberDescriptor, EqualityOperand,
    EqualityOperator, EqualitySchedule, EqualityUnitDescriptor, EqualityUnitEdgeDescriptor,
    EqualityUnitForm,
};
use filament_semantic_value::reader_admission::{
    mint_admitted_equality_decision_with_funding, EqualityMaterializationCode,
    EqualityMaterializationError, EqualityMaterializationFundingError,
    EqualityMaterializationLocus, ReaderSeal,
};
use ix_trace_rs::implements;
use std::collections::BTreeSet;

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
    meter: &mut WorkMeter,
    row: usize,
    at: Path<'static>,
) -> Result<Option<(ScalarTypeForm, RoundingMode)>, ValidationFailure> {
    let mut current = type_id;
    let mut rounding = RoundingMode::Exact;
    loop {
        stage_storage::work(meter, &data_site(row, at), 1)?;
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
    meter: &mut WorkMeter,
) -> Result<(), ValidationFailure> {
    if data.equality_decisions.is_empty() {
        return Ok(());
    }
    let nodes = &wire.semantic_graph.nodes;
    let data_at = Path::root().key("checked_term_data");
    // The graph's node ids and the source map's occurrences, ascending, each
    // charged one unit of work per member as it is entered.
    let mut index: Vec<(&CheckedNodeId, usize)> =
        stage_storage::vec(meter, &data_site(0, data_at), nodes.len())?;
    for (position, node) in nodes.iter().enumerate() {
        let at = Path::root()
            .key("semantic_graph")
            .key("nodes")
            .index(position);
        stage_storage::work(meter, &data_site(position, at), 1)?;
        index.push((&node.node_id, position));
    }
    index.sort_unstable();
    let mut source_occurrences: Vec<dispatch_projection::Occurrence<'_>> =
        stage_storage::vec(meter, &data_site(0, data_at), wire.source_map.len())?;
    for (position, entry) in wire.source_map.iter().enumerate() {
        let at = Path::root().key("source_map").index(position);
        stage_storage::work(meter, &data_site(position, at), 1)?;
        source_occurrences.push((&entry.node_id, &entry.role, entry.ordinal));
    }
    source_occurrences.sort_unstable();
    let decisions = data_at.key("equality_decisions");
    let repeated = stage_storage::first_repeat(
        meter,
        &data_site(0, decisions),
        data.equality_decisions
            .iter()
            .map(|decision| (&decision.application, &decision.occurrence)),
    )?;
    for (row_index, decision) in data.equality_decisions.iter().enumerate() {
        let row = decisions.index(row_index);
        stage_storage::work(meter, &data_site(row_index, row), 1)?;
        if repeated == Some(row_index) {
            return Err(dispatch_projection::conflicting(meter, row_index, row));
        }
        let invalid = |meter: &mut WorkMeter, at: Path<'static>| {
            dispatch_projection::invalid(meter, row_index, at)
        };
        let Some(position) = dispatch_projection::position_of(&index, &decision.application) else {
            return Err(invalid(meter, row.key("application")));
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
            return Err(invalid(meter, row.key("application")));
        };
        let operation_identity = operation.identity();
        if operation_identity == Some("filament.op.ieee.numeric_equal")
            && decision.schedule != super::CheckedEqualitySchedule::Float
        {
            return Err(invalid(meter, row.key("schedule")));
        }
        if decision.schedule == super::CheckedEqualitySchedule::Float {
            if !decision.units.is_empty() {
                return Err(invalid(meter, row.key("units").index(0)));
            }
            if !decision.enum_members.is_empty() {
                return Err(invalid(meter, row.key("enum_members").index(0)));
            }
        }
        if decision.application.package.as_ref() != wire.name.as_ref()
            || kinds.get(position) != Some(&CheckedNodeKind::Expression(expected_form))
        {
            return Err(invalid(meter, row.key("application")));
        }
        let Some(node) = nodes.get(position) else {
            return Err(invalid(meter, row.key("application")));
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
            return Err(invalid(meter, row.key("occurrence")));
        }
        if !decision.term_path.is_empty() {
            return Err(invalid(meter, row.key("term_path").index(0)));
        }
        if *operator != expected_operator {
            return Err(invalid(meter, row.key("application")));
        }
        let Some(actual_operator) = operation_identity.and_then(equality_operator) else {
            return Err(invalid(meter, row.key("application")));
        };
        if decision.schedule == super::CheckedEqualitySchedule::Float
            && operation_identity != Some("filament.op.ieee.numeric_equal")
        {
            return Err(invalid(meter, row.key("schedule")));
        }
        if actual_operator != decision.operator {
            return Err(invalid(meter, row.key("operator")));
        }
        if arguments.len() != 2 {
            return Err(invalid(meter, row.key("application")));
        }
        let mut left_float_type = None;
        let mut right_float_type = None;
        for (ordinal, operand) in [&decision.left, &decision.right].into_iter().enumerate() {
            let at = row.key(if ordinal == 0 { "left" } else { "right" });
            stage_storage::work(meter, &data_site(row_index, at), 1)?;
            if usize::from(operand.operand) != ordinal {
                return Err(invalid(meter, at.key("operand")));
            }
            if decision.schedule == super::CheckedEqualitySchedule::Float
                && operand.conversion_target.is_some()
            {
                return Err(invalid(meter, at.key("conversion_target")));
            }
            let Some((source_type, conversion_target)) = arguments
                .get(ordinal)
                .and_then(|argument| argument_types(argument, wire, kinds, terms, &index))
            else {
                return Err(invalid(meter, at.key("source_type")));
            };
            if *source_type != operand.source_type {
                return Err(invalid(meter, at.key("source_type")));
            }
            if decision.schedule == super::CheckedEqualitySchedule::Float {
                let Some(float_type) = float_operand_type(
                    source_type,
                    nodes,
                    kinds,
                    &index,
                    terms,
                    meter,
                    row_index,
                    at,
                )?
                else {
                    return Err(invalid(meter, at.key("source_type")));
                };
                if ordinal == 0 {
                    left_float_type = Some(float_type);
                } else {
                    right_float_type = Some(float_type);
                }
            }
            if conversion_target != operand.conversion_target.as_ref() {
                return Err(invalid(meter, at.key("conversion_target")));
            }
        }
        if decision.schedule == super::CheckedEqualitySchedule::Float
            && left_float_type != right_float_type
        {
            return Err(invalid(meter, row.key("right").key("source_type")));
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
    pub value_type: Option<ValueType>,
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
    /// A read charge exceeded the finite work limit.
    #[error("equality read work limit exhausted")]
    WorkLimit,
    /// A logical storage charge could not be admitted.
    #[error("equality read storage limit exhausted")]
    StorageLimit,
    /// FSV refused a non-work resource charge while materializing admitted facts.
    #[error("equality materialization resource limit exhausted")]
    Resource,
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
    pub application: Option<Box<CheckedNodeId>>,
    /// First structural node whose join failed, when diagnostic storage was affordable.
    pub at: Option<Box<CheckedNodeId>>,
    /// Missing witness kind, when a witness is unavailable.
    pub witness: Option<EqualityWitnessKind>,
    /// Cumulative work admitted by the caller's Cursor.
    pub consumed_work: u64,
    /// First refused work charge; storage denial details live in the budget.
    pub attempted_work: u64,
    /// First ordered Cursor refusal during the native witness join.
    pub accounting: Option<Box<GrantStop>>,
    /// Original Exact failure while normalizing a checked unit edge.
    pub normalization: Option<Box<RationalV2Error>>,
    /// FSV's stable typed materialization cause, including compact refusals.
    pub materialization_code: Option<EqualityMaterializationCode>,
    /// FSV's first materialization locus, including compact refusals.
    pub materialization_locus: Option<EqualityMaterializationLocus>,
    /// FSV's full typed failure when its owned payload was precharged.
    pub materialization: Option<Box<EqualityMaterializationError>>,
}

/// Borrow both caller-owned resources throughout the witness join.
struct EqualityRead<'a, 'account> {
    native: &'a mut NativeJoinBudget,
    cursor: &'a mut Cursor<'account>,
}

pub(super) fn cursor_work(cursor: &Cursor<'_>) -> u64 {
    cursor
        .snapshot()
        .consumed(LimitKind::WorkUnits)
        .expect("W is a ledger counter")
}

/// Preserve the caller's continuation locus throughout a native read.
pub(super) fn read_event(template: &EventDescriptor, ordinal: u64) -> EventDescriptor {
    EventDescriptor {
        stream_ordinal: ordinal,
        ..template.clone()
    }
}

pub(super) fn grant_read_work(cursor: &mut Cursor<'_>, amount: u64) -> Result<(), Box<GrantStop>> {
    filament_semantic_value::accounting::check_cancellation(cursor)?;
    let mut event = cursor.pending().clone();
    event.kind = EventKind::CollectionVisit;
    event.phase_block = None;
    let next = event
        .stream_ordinal
        .checked_add(1)
        .ok_or_else(|| GrantStop::AmountOverflow {
            event: event.clone(),
            pending: cursor.pending().clone(),
            paid: cursor.snapshot(),
        })?;
    let next_pending = read_event(cursor.pending(), next);
    grant(
        cursor,
        GrantRequest {
            event,
            next_pending,
            work: amount,
            results: 0,
            projection: 0,
            sizes: Vec::new(),
        },
    )
    .map_err(Box::new)
}

fn charge_work(
    budget: &mut EqualityRead<'_, '_>,
    application: &CheckedNodeId,
    at: &CheckedNodeId,
) -> Result<(), AdmittedEqualityReadError> {
    charge_work_amount(budget, application, at, 1)
}

fn charge_work_amount(
    budget: &mut EqualityRead<'_, '_>,
    application: &CheckedNodeId,
    at: &CheckedNodeId,
    amount: u64,
) -> Result<(), AdmittedEqualityReadError> {
    grant_read_work(budget.cursor, amount).map_err(|cause| {
        let code = if denied_counter(&cause).is_some_and(|denied| denied.counter == Counter::Work) {
            AdmittedEqualityReadErrorCode::WorkLimit
        } else {
            AdmittedEqualityReadErrorCode::Resource
        };
        let mut error = read_error(budget, code, application, at, amount);
        error.accounting = Some(cause);
        error
    })
}

#[derive(Debug, thiserror::Error)]
#[error("native equality allocation denied")]
struct StorageDenied;

/// Exact's physical work is covered by its ordered bulk grants. Admit
/// allocator requests separately through the reader's native storage budget.
fn fund_native(
    budget: &mut NativeJoinBudget,
    request: ValueFundingRequest,
) -> Result<(), StorageDenied> {
    if let ValueFundingRequest::Reserve { bytes } = request {
        if !budget.charge(NativeJoinChargeKind::Storage, bytes as u128) {
            return Err(StorageDenied);
        }
    }
    Ok(())
}

fn charge_storage(
    budget: &mut EqualityRead<'_, '_>,
    application: &CheckedNodeId,
    at: &CheckedNodeId,
    amount: u128,
) -> Result<(), AdmittedEqualityReadError> {
    if budget.native.charge(NativeJoinChargeKind::Storage, amount) {
        Ok(())
    } else {
        Err(read_error(
            budget,
            AdmittedEqualityReadErrorCode::StorageLimit,
            application,
            at,
            0,
        ))
    }
}

fn diagnostic_floor(application: &CheckedNodeId, at: &CheckedNodeId) -> u128 {
    super::native_join_storage::node(application)
        .saturating_add(super::native_join_storage::node(at))
        .saturating_add(1)
}

fn read_error(
    budget: &mut EqualityRead<'_, '_>,
    code: AdmittedEqualityReadErrorCode,
    application: &CheckedNodeId,
    at: &CheckedNodeId,
    attempted_work: u64,
) -> AdmittedEqualityReadError {
    let owned = budget.native.charge(
        NativeJoinChargeKind::Storage,
        diagnostic_floor(application, at),
    );
    AdmittedEqualityReadError {
        code,
        application: owned.then(|| Box::new(application.clone())),
        at: owned.then(|| Box::new(at.clone())),
        witness: None,
        consumed_work: cursor_work(budget.cursor),
        attempted_work,
        accounting: None,
        normalization: None,
        materialization_code: None,
        materialization_locus: None,
        materialization: None,
    }
}

fn missing_witness(
    application: &CheckedNodeId,
    at: &CheckedNodeId,
    kind: EqualityWitnessKind,
    budget: &mut EqualityRead<'_, '_>,
) -> AdmittedEqualityReadError {
    let mut error = read_error(
        budget,
        AdmittedEqualityReadErrorCode::UnavailableEqualityWitness,
        application,
        at,
        0,
    );
    error.witness = Some(kind);
    error
}

fn selected_fact<'a>(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    application_row: &SelectedEqualityApplicationRow,
    rows: &'a [SelectedEqualityFactRow],
    at: &CheckedNodeId,
    kind: EqualityWitnessKind,
    predicate: impl Fn(&EqualityFactWitness) -> bool,
    work: &mut EqualityRead<'_, '_>,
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
    work: &mut EqualityRead<'_, '_>,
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
            let bytes = lower.len().saturating_add(upper.len());
            charge_work_amount(
                work,
                application,
                type_id,
                u64::try_from(bytes).unwrap_or(u64::MAX),
            )?;
            charge_storage(
                work,
                application,
                type_id,
                (bytes as u128).saturating_add(2),
            )?;
            let lower: Integer = lower.parse().map_err(|_| {
                missing_witness(application, type_id, EqualityWitnessKind::PlanType, work)
            })?;
            let upper: Integer = upper.parse().map_err(|_| {
                missing_witness(application, type_id, EqualityWitnessKind::PlanType, work)
            })?;
            let interval = IntegerInterval::new(lower, upper).map_err(|_| {
                missing_witness(application, type_id, EqualityWitnessKind::PlanType, work)
            })?;
            Ok(ValueType::Int(interval))
        }
        CheckedNodeKind::BoundedDomain(BoundedDomainForm::TextBounds) => {
            let (min, max, profile) =
                package.term(type_id).and_then(text_bounds).ok_or_else(|| {
                    missing_witness(application, type_id, EqualityWitnessKind::TextType, work)
                })?;
            let bytes = min
                .len()
                .saturating_add(max.len())
                .saturating_add(profile.len());
            charge_work_amount(
                work,
                application,
                type_id,
                u64::try_from(bytes).unwrap_or(u64::MAX),
            )?;
            charge_storage(
                work,
                application,
                type_id,
                (bytes as u128).saturating_add(2),
            )?;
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
    work: &mut EqualityRead<'_, '_>,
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
    rows: &[SelectedEqualityFactRow],
    type_id: &CheckedNodeId,
    selection: OperandFactSelection,
    work: &mut EqualityRead<'_, '_>,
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
        .as_ref()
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
            || type_row.value_type.as_ref() != Some(value)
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
    charge_storage(
        work,
        application,
        type_id,
        super::native_join_storage::value_type(value),
    )?;
    Ok(value.clone())
}

fn operand(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    application_row: &SelectedEqualityApplicationRow,
    decision: &super::CheckedEqualityDecision,
    rows: &[SelectedEqualityFactRow],
    selected: &super::CheckedEqualityOperandDecision,
    position: usize,
    work: &mut EqualityRead<'_, '_>,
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

#[cfg(test)]
fn equality_event(ordinal: u64) -> EventDescriptor {
    EventDescriptor {
        kind: EventKind::Span,
        stream_ordinal: ordinal,
        phase_block: None,
        locus: filament_exact::accounting_v2::EventLocus::RoutePosition { route: 0, ordinal },
    }
}

pub(super) fn denied_counter(
    cause: &GrantStop,
) -> Option<filament_exact::accounting_v2::DeniedCounter> {
    match cause {
        GrantStop::Preflight {
            stop: PreflightStop::Denied(record),
            ..
        }
        | GrantStop::Commit {
            result: AdmissionResult::Denied(record),
            ..
        } => Some(record.denied),
        GrantStop::Preflight { .. }
        | GrantStop::Commit { .. }
        | GrantStop::AmountOverflow { .. } => None,
    }
}

fn materialization_accounting_stop(
    cause: &EqualityMaterializationError,
    cursor: &mut Cursor<'_>,
) -> Option<GrantStop> {
    let (cause, pending, paid) = match cause {
        EqualityMaterializationError::Accounting { cause, .. } => return Some(cause.clone()),
        EqualityMaterializationError::Exact {
            cause,
            pending,
            paid,
            ..
        } => (cause, pending, paid),
        _ => return None,
    };
    match cause {
        CheckedExactError::IntegerSeam(IntegerSeamV2Error::Admission(result))
        | CheckedExactError::ValueCopy(ValueCopyV2Error::Admission(result))
        | CheckedExactError::RationalArithmetic(RationalArithmeticV2Error::Normalization(
            RationalV2Error::Admission(result),
        ))
        | CheckedExactError::RationalOrder(RationalV2Error::Admission(result)) => {
            Some(GrantStop::Commit {
                result: result.clone(),
                pending: pending.clone(),
                paid: paid.clone(),
            })
        }
        CheckedExactError::IntegerSeam(IntegerSeamV2Error::Preflight(stop))
        | CheckedExactError::ValueCopy(ValueCopyV2Error::Preflight(stop))
        | CheckedExactError::RationalArithmetic(RationalArithmeticV2Error::Normalization(
            RationalV2Error::Preflight(stop),
        ))
        | CheckedExactError::RationalOrder(RationalV2Error::Preflight(stop)) => {
            Some(GrantStop::Preflight {
                stop: stop.clone(),
                pending: pending.clone(),
                paid: paid.clone(),
            })
        }
        CheckedExactError::IntegerSeam(IntegerSeamV2Error::CancellationObserved)
        | CheckedExactError::ValueCopy(ValueCopyV2Error::CancellationObserved)
        | CheckedExactError::RationalArithmetic(RationalArithmeticV2Error::Normalization(
            RationalV2Error::CancellationObserved,
        ))
        | CheckedExactError::RationalOrder(RationalV2Error::CancellationObserved) => {
            filament_semantic_value::accounting::check_cancellation(cursor).err()
        }
        _ => None,
    }
}

fn materialization_refusal(
    budget: &mut EqualityRead<'_, '_>,
    application: &CheckedNodeId,
    cause: EqualityMaterializationError,
) -> AdmittedEqualityReadError {
    let materialization_code = cause.code();
    let materialization_locus = match &cause {
        EqualityMaterializationError::IdentityForm { locus }
        | EqualityMaterializationError::Accounting { locus, .. }
        | EqualityMaterializationError::Exact { locus, .. }
        | EqualityMaterializationError::Arithmetic { locus, .. }
        | EqualityMaterializationError::Allocation { locus, .. }
        | EqualityMaterializationError::Capacity { locus, .. } => *locus,
    };
    let accounting = materialization_accounting_stop(&cause, budget.cursor);
    let denied = accounting.as_ref().and_then(denied_counter);
    let (code, attempted_work) = match denied {
        Some(denied) if denied.counter == Counter::Work => {
            (AdmittedEqualityReadErrorCode::WorkLimit, denied.next)
        }
        Some(_) => (AdmittedEqualityReadErrorCode::Resource, 0),
        None if materialization_code == EqualityMaterializationCode::Resource => {
            (AdmittedEqualityReadErrorCode::Resource, 0)
        }
        None => (AdmittedEqualityReadErrorCode::Materialization, 0),
    };
    let cause_storage = match &cause {
        EqualityMaterializationError::Accounting { .. } => Some(
            denied
                .map(|record| u128::from(record.next.div_ceil(8)).saturating_add(4))
                .unwrap_or(2),
        ),
        // Typed stops can own nested domain payloads; retain their fixed code and locus.
        EqualityMaterializationError::Exact { .. }
            if materialization_code == EqualityMaterializationCode::Resource =>
        {
            Some(2)
        }
        EqualityMaterializationError::Exact { .. }
        | EqualityMaterializationError::Arithmetic { .. } => None,
        EqualityMaterializationError::IdentityForm { .. }
        | EqualityMaterializationError::Allocation { .. }
        | EqualityMaterializationError::Capacity { .. } => Some(2),
    };
    if let Some(cause_storage) = cause_storage {
        let full_floor = diagnostic_floor(application, application).saturating_add(cause_storage);
        if budget
            .native
            .charge(NativeJoinChargeKind::Storage, full_floor)
        {
            return AdmittedEqualityReadError {
                code,
                application: Some(Box::new(application.clone())),
                at: Some(Box::new(application.clone())),
                witness: None,
                consumed_work: cursor_work(budget.cursor),
                attempted_work,
                accounting: accounting.map(Box::new),
                normalization: None,
                materialization_code: Some(materialization_code),
                materialization_locus: Some(materialization_locus),
                materialization: Some(Box::new(cause)),
            };
        }
    }
    let mut error = read_error(budget, code, application, application, attempted_work);
    error.accounting = accounting.map(Box::new);
    error.materialization_code = Some(materialization_code);
    error.materialization_locus = Some(materialization_locus);
    error
}

fn join_source_unit(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    unit_node: &CheckedNodeId,
    expected_id: &UnitId,
    rows: &[SelectedSourceUnitRow],
    work: &mut EqualityRead<'_, '_>,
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
        charge_work_amount(
            work,
            application,
            unit_node,
            u64::try_from(segment.len()).unwrap_or(u64::MAX),
        )?;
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
    source_rows: &[SelectedSourceUnitRow],
    work: &mut EqualityRead<'_, '_>,
) -> Result<(), AdmittedEqualityReadError> {
    charge_work(work, application, root)?;
    let owner = package.node(root).and_then(|node| node.owner.as_ref());
    match owner {
        Some(CheckedNodeOwner::Source { .. }) => {
            charge_storage(work, application, root, 1)?;
            join_source_unit(
                package,
                application,
                root,
                &UnitId::declared(key.clone()),
                source_rows,
                work,
            )
        }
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
    work: &mut EqualityRead<'_, '_>,
) -> Result<Rational, AdmittedEqualityReadError> {
    charge_work_amount(
        work,
        application,
        at,
        u64::try_from(
            value
                .numerator
                .len()
                .saturating_add(value.denominator.len()),
        )
        .unwrap_or(u64::MAX),
    )?;
    charge_storage(
        work,
        application,
        at,
        (value.numerator.len() as u128)
            .saturating_add(value.denominator.len() as u128)
            .saturating_add(3),
    )?;
    let numerator: Integer = value.numerator.parse().map_err(|_| {
        read_error(
            work,
            AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
            application,
            at,
            0,
        )
    })?;
    let denominator: Integer = value.denominator.parse().map_err(|_| {
        read_error(
            work,
            AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
            application,
            at,
            0,
        )
    })?;
    let grants = filament_exact::normalize_rational_unretained_v2_grants(&numerator, &denominator)
        .map_err(|cause| rational_refusal(work, application, at, cause))?;
    let ordinal = work.cursor.pending().stream_ordinal;
    let next = ordinal
        .checked_add(grants)
        .ok_or_else(|| rational_refusal(work, application, at, RationalV2Error::SizeOverflow))?;
    let pending = read_event(work.cursor.pending(), next);
    let outcome = filament_exact::normalize_rational_unretained_v2_with_funding(
        &numerator,
        &denominator,
        None,
        work.cursor,
        pending,
        &mut |request| fund_native(work.native, request),
    );
    match outcome {
        Ok(Outcome::Completed(value)) => Ok(value),
        Err(V2Funded::Accounting(cause)) => Err(rational_refusal(work, application, at, cause)),
        Err(V2Funded::Funding(StorageDenied)) => Err(read_error(
            work,
            AdmittedEqualityReadErrorCode::StorageLimit,
            application,
            at,
            0,
        )),
        Ok(_) => Err(read_error(
            work,
            AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
            application,
            at,
            0,
        )),
    }
}

fn rational_refusal(
    work: &mut EqualityRead<'_, '_>,
    application: &CheckedNodeId,
    at: &CheckedNodeId,
    cause: RationalV2Error,
) -> AdmittedEqualityReadError {
    let pending = work.cursor.pending().clone();
    let paid = work.cursor.snapshot();
    let accounting = match &cause {
        RationalV2Error::Admission(result) => Some(GrantStop::Commit {
            result: result.clone(),
            pending,
            paid,
        }),
        RationalV2Error::Preflight(stop) => Some(GrantStop::Preflight {
            stop: stop.clone(),
            pending,
            paid,
        }),
        RationalV2Error::CancellationObserved => {
            filament_semantic_value::accounting::check_cancellation(work.cursor).err()
        }
        _ => None,
    };
    let denied = accounting.as_ref().and_then(denied_counter);
    let (code, attempted_work) = match denied {
        Some(denied) if denied.counter == Counter::Work => {
            (AdmittedEqualityReadErrorCode::WorkLimit, denied.next)
        }
        _ if accounting.is_some() => (AdmittedEqualityReadErrorCode::Resource, 0),
        _ => (AdmittedEqualityReadErrorCode::Materialization, 0),
    };
    let mut error = read_error(work, code, application, at, attempted_work);
    error.accounting = accounting.map(Box::new);
    error.normalization = Some(Box::new(cause));
    error
}

fn validate_dimension_terms(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    application_row: &SelectedEqualityApplicationRow,
    unit_id: &UnitId,
    operand_position: usize,
    rows: &[SelectedEqualityFactRow],
    work: &mut EqualityRead<'_, '_>,
) -> Result<(), AdmittedEqualityReadError> {
    charge_storage(work, application, application, 1)?;
    let mut seen = BTreeSet::new();
    for declaration in rows {
        charge_work(work, application, &declaration.structural_node)?;
        if declaration.checked_application != *application
            || !matches!(&declaration.fact,
                EqualityFactWitness::DimensionDeclaration { unit_id: id, operand_position: position, .. }
                if id == unit_id && *position == operand_position)
            || seen.contains(&declaration.structural_node)
        {
            continue;
        }
        charge_storage(
            work,
            application,
            &declaration.structural_node,
            super::native_join_storage::node(&declaration.structural_node).saturating_add(1),
        )?;
        seen.insert(declaration.structural_node.clone());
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
            charge_work_amount(
                work,
                application,
                &declaration.structural_node,
                u64::try_from(term.exponent.len()).unwrap_or(u64::MAX),
            )?;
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
    rows: &[SelectedEqualityFactRow],
    source_rows: &[SelectedSourceUnitRow],
    work: &mut EqualityRead<'_, '_>,
) -> Result<EqualityUnitDescriptor, AdmittedEqualityReadError> {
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
                      work: &mut EqualityRead<'_, '_>| {
        charge_storage(work, application, &unit.unit, 1)?;
        terms.iter().map(|term| {
            let fact = selected_fact(package, application, application_row, rows,
                &term.dimension, EqualityWitnessKind::BaseDimensionTerm,
                |fact| matches!(fact, EqualityFactWitness::DimensionDeclaration { unit_id: id, operand_position, role: r, .. }
                    if id == unit_id && *operand_position == binding.0 && *r == role), work)?;
            charge_work_amount(work, application, &term.dimension,
                u64::try_from(term.exponent.len()).unwrap_or(u64::MAX))?;
            charge_storage(work, application, &term.dimension,
                (term.exponent.len() as u128).saturating_add(3))?;
            let exponent = term.exponent.parse::<Integer>().map_err(|_| read_error(
                work, AdmittedEqualityReadErrorCode::MismatchedEqualityWitness, application,
                &term.dimension, 0))?;
            charge_storage(work, application, &term.dimension, 1)?;
            Ok((fact.structural_key.clone(), exponent))
        }).collect::<Result<Vec<_>, AdmittedEqualityReadError>>()
    };
    let form = match &unit.form {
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
            charge_storage(work, application, dimension_node, 1)?;
            let dimension_key = dimension.structural_key.clone();
            let dimension_terms =
                dimensions(dimension_terms, EqualityDimensionRole::BaseDimension, work)?;
            charge_storage(work, application, &unit.unit, 1)?;
            let mut edges = Vec::new();
            charge_storage(
                work,
                application,
                &unit.unit,
                super::native_join_storage::node(&unit.unit),
            )?;
            let mut source = unit.unit.clone();
            for (ordinal, edge) in path.iter().enumerate() {
                let fact = selected_fact(
                    package,
                    application,
                    application_row,
                    rows,
                    &source,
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
                    charge_work_amount(
                        work,
                        application,
                        &fact.structural_node,
                        u64::try_from(
                            rational
                                .numerator
                                .len()
                                .saturating_add(rational.denominator.len()),
                        )
                        .unwrap_or(u64::MAX),
                    )?;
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
                    package.node(&source).and_then(|node| node.owner.as_ref()),
                    Some(CheckedNodeOwner::Source { .. })
                ) {
                    let Some(CheckedTerm::NominalBody(body)) = package.term(&source) else {
                        return Err(read_error(
                            work,
                            AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                            application,
                            &source,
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
                            &source,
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
                            &source,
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
                charge_storage(work, application, &fact.structural_node, 2)?;
                edges.push(EqualityUnitEdgeDescriptor {
                    target: target.clone(),
                    scale: checked_rational(scale, application, &fact.structural_node, work)?,
                    offset: checked_rational(offset, application, &fact.structural_node, work)?,
                });
                charge_storage(
                    work,
                    application,
                    &edge.target,
                    super::native_join_storage::node(&edge.target),
                )?;
                source = edge.target.clone();
            }
            if source != *root_unit {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    root_unit,
                    0,
                ));
            }
            EqualityUnitForm::Declared {
                dimension_node: dimension_key,
                dimension_terms,
                path: edges,
            }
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
                charge_work_amount(
                    work,
                    application,
                    &term.root_unit,
                    u64::try_from(term.exponent.len()).unwrap_or(u64::MAX),
                )?;
                charge_storage(
                    work,
                    application,
                    &term.root_unit,
                    (term.exponent.len() as u128).saturating_add(1),
                )?;
                if &term.exponent.parse::<Integer>().map_err(|_| {
                    read_error(
                        work,
                        AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                        application,
                        &term.root_unit,
                        0,
                    )
                })? != exponent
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
            EqualityUnitForm::Compound {
                dimension_terms: dimensions(
                    dimension_terms,
                    EqualityDimensionRole::CompoundBase,
                    work,
                )?,
            }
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
    charge_storage(
        work,
        application,
        &unit.unit,
        super::native_join_storage::unit(unit_id).saturating_add(1),
    )?;
    Ok(EqualityUnitDescriptor {
        id: unit_id.clone(),
        form,
    })
}

fn enum_descriptors(
    package: &CheckedPackageV2,
    application: &CheckedNodeId,
    application_row: &SelectedEqualityApplicationRow,
    decision: &super::CheckedEqualityDecision,
    compared_type: &ValueType,
    rows: &[SelectedEqualityFactRow],
    work: &mut EqualityRead<'_, '_>,
) -> Result<
    (
        Vec<EqualityEnumDeclarationDescriptor>,
        Vec<EqualityEnumMemberDescriptor>,
    ),
    AdmittedEqualityReadError,
> {
    charge_storage(work, application, application, 3)?;
    let mut declarations: Vec<EqualityEnumDeclarationDescriptor> = Vec::new();
    let mut members = Vec::new();
    let ValueType::Enum(expected_shape) = compared_type else {
        return Err(missing_witness(
            application,
            &decision.left.source_type,
            EqualityWitnessKind::EnumDeclaration,
            work,
        ));
    };
    let mut expected_variants = Vec::new();
    for variant in expected_shape.variants() {
        charge_work(work, application, &decision.left.source_type)?;
        charge_storage(work, application, &decision.left.source_type, 1)?;
        expected_variants.push(variant);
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
        charge_work_amount(
            work,
            application,
            &wire.member,
            u64::try_from(case.len()).unwrap_or(u64::MAX),
        )?;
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
        let Some(ValueType::Enum(shape)) = row.value_type.as_ref() else {
            return Err(missing_witness(
                application,
                &wire.member,
                EqualityWitnessKind::EnumDeclaration,
                work,
            ));
        };
        charge_storage(
            work,
            application,
            &wire.member,
            (case.len() as u128).saturating_add(2),
        )?;
        let variant =
            VariantId::new(source_declaration.clone(), case.to_string()).map_err(|_| {
                read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &wire.member,
                    0,
                )
            })?;
        charge_work_amount(
            work,
            application,
            &wire.member,
            u64::try_from(expected_variants.len()).unwrap_or(u64::MAX),
        )?;
        if shape != expected_shape
            || shape.is_ordered() != *ordered
            || expected_variants
                .get(*ordinal)
                .is_none_or(|expected| *expected != &variant)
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
            let declaration_row = &mut declarations[index];
            if declaration_row.ordered != *ordered || declaration_row.members.len() != *ordinal {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
                    application,
                    &wire.member,
                    0,
                ));
            }
            charge_storage(
                work,
                application,
                &wire.member,
                (case.len() as u128).saturating_add(2),
            )?;
            declaration_row.members.push(case.to_string());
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
            charge_storage(
                work,
                application,
                &wire.member,
                (case.len() as u128).saturating_add(4),
            )?;
            declarations.push(EqualityEnumDeclarationDescriptor {
                key: declaration.clone(),
                ordered: *ordered,
                members: vec![case.to_string()],
            });
        }
        charge_storage(
            work,
            application,
            &wire.member,
            (case.len() as u128).saturating_add(4),
        )?;
        members.push(EqualityEnumMemberDescriptor {
            variant,
            declaration: declaration.clone(),
            member: member.clone(),
            ordered: *ordered,
            position: *ordinal,
            case: case.clone(),
        });
    }
    Ok((declarations, members))
}

impl CheckedPackageV2 {
    /// Read a complete retained equality using the producer's original application row.
    ///
    /// Types requiring further FSL-stage identities refuse with their missing
    /// structural witness. The read never projects a type from an unrelated
    /// declaration row, reconstructs an Exact key, or selects a schedule.
    /// All semantic work uses the caller Cursor. Native storage requests
    /// use the caller's native budget.
    #[implements("FR-353-AC-4")]
    pub fn admitted_equality(
        &self,
        application: &CheckedNodeId,
        occurrence: &CheckedOccurrence,
        application_rows: &[SelectedEqualityApplicationRow],
        fact_rows: &[SelectedEqualityFactRow],
        source_unit_rows: &[SelectedSourceUnitRow],
        budget: &mut NativeJoinBudget,
        cursor: &mut Cursor<'_>,
    ) -> Result<AdmittedEqualityDecision, AdmittedEqualityReadError> {
        let work = &mut EqualityRead {
            native: budget,
            cursor,
        };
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
        charge_storage(
            work,
            application,
            application,
            super::native_join_storage::node(application),
        )?;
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
        charge_storage(work, application, application, 1)?;
        let mut row = None;
        let mut seen_rows = BTreeSet::new();
        for candidate in application_rows {
            charge_work(work, application, &candidate.application)?;
            if candidate.application.package.as_ref() != self.wire.name.as_ref() {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::ForeignEqualityWitness,
                    application,
                    &candidate.application,
                    0,
                ));
            }
            if seen_rows.contains(&(&candidate.application, &candidate.occurrence)) {
                return Err(read_error(
                    work,
                    AdmittedEqualityReadErrorCode::DuplicateEqualityWitness,
                    application,
                    &candidate.application,
                    0,
                ));
            }
            charge_storage(work, application, &candidate.application, 1)?;
            seen_rows.insert((&candidate.application, &candidate.occurrence));
            charge_storage(
                work,
                application,
                &candidate.application,
                super::native_join_storage::node(&candidate.application),
            )?;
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
        charge_storage(work, application, application, 1)?;
        let mut units = Vec::new();
        for unit in &decision.units {
            let projected = quantity_unit(
                self,
                application,
                row,
                decision,
                unit,
                fact_rows,
                source_unit_rows,
                work,
            )?;
            charge_storage(work, application, &unit.unit, 1)?;
            units.push(projected);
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
            (Vec::new(), Vec::new())
        };
        charge_storage(work, application, application, 3)?;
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
        charge_storage(work, application, application, 1)?;
        let continuation = work.cursor.pending().clone();
        let result = mint_admitted_equality_decision_with_funding(
            ReaderSeal,
            descriptor,
            work.cursor,
            &|ordinal| read_event(&continuation, ordinal),
            &mut |_, request| fund_native(work.native, request),
        );
        match result {
            Ok(decision) => Ok(decision),
            Err(EqualityMaterializationFundingError::Materialization(cause)) => {
                Err(materialization_refusal(work, application, cause))
            }
            Err(EqualityMaterializationFundingError::Caller {
                locus,
                cause: StorageDenied,
            }) => {
                let mut error = read_error(
                    work,
                    AdmittedEqualityReadErrorCode::StorageLimit,
                    application,
                    application,
                    0,
                );
                error.materialization_locus = Some(locus);
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use filament_exact::{accounting_v2::SelectedAccount, ScalarLimits};
    use filament_semantic_value::reader_admission::EqualityMaterializationLocus;

    fn accounting_denial(
        counter: Counter,
        limit: u64,
        next: u64,
        prior: u64,
    ) -> (SelectedAccount, GrantStop) {
        let mut limits = ScalarLimits {
            integer_bits: u64::MAX,
            decimal_digits: u64::MAX,
            scale_expansion: u64::MAX,
            text_input_bytes: u64::MAX,
            text_scalars: u64::MAX,
            normalized_scalars: u64::MAX,
            unit_edges: u64::MAX,
            value_occurrences: u64::MAX,
            work_units: u64::MAX,
            result_units: u64::MAX,
            projection_bytes: 0,
        };
        let sizes = match counter {
            Counter::Size(kind) => {
                match kind {
                    LimitKind::IntegerBits => limits.integer_bits = limit,
                    LimitKind::DecimalDigits => limits.decimal_digits = limit,
                    LimitKind::ScaleExpansion => limits.scale_expansion = limit,
                    LimitKind::TextInputBytes => limits.text_input_bytes = limit,
                    LimitKind::TextScalars => limits.text_scalars = limit,
                    LimitKind::NormalizedScalars => limits.normalized_scalars = limit,
                    LimitKind::UnitEdges => limits.unit_edges = limit,
                    LimitKind::ValueOccurrences => limits.value_occurrences = limit,
                    LimitKind::WorkUnits
                    | LimitKind::ResultUnits
                    | LimitKind::ProjectionBytes
                    | LimitKind::LiveOccurrences => {
                        unreachable!("cumulative counters are not semantic-size increments")
                    }
                }
                vec![filament_exact::accounting_v2::SizeIncrement { kind, amount: next }]
            }
            Counter::Work => {
                limits.work_units = limit;
                Vec::new()
            }
            Counter::Results => {
                limits.result_units = limit;
                Vec::new()
            }
            Counter::Projection => {
                limits.projection_bytes = limit;
                Vec::new()
            }
        };
        let mut account = SelectedAccount::new(limits, equality_event(0))
            .expect("fixture stream begins with a non-bulk event");
        let mut cursor = account.cursor();
        if prior != 0 {
            grant_read_work(&mut cursor, prior).unwrap();
        }
        let ordinal = cursor.pending().stream_ordinal;
        let cause = filament_semantic_value::accounting::grant(
            &mut cursor,
            filament_exact::accounting_v2::GrantRequest {
                event: equality_event(ordinal),
                next_pending: equality_event(ordinal + 1),
                work: if counter == Counter::Work { next } else { 0 },
                results: if counter == Counter::Results { next } else { 0 },
                projection: if counter == Counter::Projection {
                    next
                } else {
                    0
                },
                sizes,
            },
        )
        .expect_err("fixture limits deny the requested counter");
        (account, cause)
    }

    /// Trace: FR-353-AC-4.
    /// Provenance: IR-1209 FSV resource translation at the admitted boundary.
    #[test]
    fn qsv_work_denial_keeps_exact_charge_and_locus() {
        let application = super::super::test_support::node_id('a');
        let (mut account, denied) = accounting_denial(Counter::Work, 8, 2, 8);
        let cause = EqualityMaterializationError::Accounting {
            locus: EqualityMaterializationLocus::Unit { row: 0 },
            cause: denied,
        };
        let mut budget = NativeJoinBudget::new(0, u64::MAX);
        let mut cursor = account.cursor();
        let mut read = EqualityRead {
            native: &mut budget,
            cursor: &mut cursor,
        };
        let refused = materialization_refusal(&mut read, &application, cause.clone());
        assert_eq!(refused.code, AdmittedEqualityReadErrorCode::WorkLimit);
        assert_eq!(refused.consumed_work, 8);
        assert_eq!(refused.attempted_work, 2);
        assert_eq!(refused.materialization.as_deref(), Some(&cause));
        assert_eq!(
            refused.accounting.as_deref(),
            match &cause {
                EqualityMaterializationError::Accounting { cause, .. } => Some(cause),
                _ => None,
            }
        );

        let (mut account, denied) =
            accounting_denial(Counter::Size(LimitKind::TextInputBytes), 4, 7, 7);
        let resource = EqualityMaterializationError::Accounting {
            locus: EqualityMaterializationLocus::EnumMember { row: 1 },
            cause: denied,
        };
        let mut budget = NativeJoinBudget::new(0, u64::MAX);
        let mut cursor = account.cursor();
        let mut read = EqualityRead {
            native: &mut budget,
            cursor: &mut cursor,
        };
        let refused = materialization_refusal(&mut read, &application, resource.clone());
        assert_eq!(refused.code, AdmittedEqualityReadErrorCode::Resource);
        assert_eq!(refused.consumed_work, 7);
        assert_eq!(refused.attempted_work, 0);
        assert_eq!(refused.materialization.as_deref(), Some(&resource));
    }

    /// Trace: FR-358-AC-7, FR-353-AC-4.
    #[test]
    fn equality_qsv_owned_refusal_requires_dynamic_storage_before_boxing() {
        let application = super::super::test_support::node_id('a');
        let amount = u64::MAX;
        let locus = EqualityMaterializationLocus::Unit { row: 3 };
        let (mut account, denied) =
            accounting_denial(Counter::Size(LimitKind::TextInputBytes), 0, amount, 0);
        let cause = EqualityMaterializationError::Accounting {
            locus,
            cause: denied,
        };
        let floor = diagnostic_floor(&application, &application);
        let owned = u128::from(amount.div_ceil(8)).saturating_add(4);
        let full = floor.saturating_add(owned);
        assert!(owned > 1);
        let mut exact = NativeJoinBudget::new(10, u64::try_from(full).expect("finite fixture"));
        let mut cursor = account.cursor();
        let mut read = EqualityRead {
            native: &mut exact,
            cursor: &mut cursor,
        };
        let complete = materialization_refusal(&mut read, &application, cause.clone());
        assert_eq!(complete.materialization.as_deref(), Some(&cause));
        assert_eq!(complete.materialization_locus, Some(locus));
        assert_eq!(u128::from(exact.consumed().storage), full);

        let mut short = NativeJoinBudget::new(10, u64::try_from(full - 1).expect("finite fixture"));
        let mut read = EqualityRead {
            native: &mut short,
            cursor: &mut cursor,
        };
        let compact = materialization_refusal(&mut read, &application, cause);
        assert_eq!(compact.code, AdmittedEqualityReadErrorCode::Resource);
        assert_eq!(compact.materialization, None);
        assert_eq!(
            compact.materialization_code,
            Some(EqualityMaterializationCode::Resource)
        );
        assert_eq!(compact.materialization_locus, Some(locus));
        assert_eq!(compact.at.as_deref(), Some(&application));
        assert_eq!(u128::from(short.consumed().storage), floor);
        assert_eq!(
            short.first_unpaid().expect("full cause denied").amount,
            full
        );
    }
}
