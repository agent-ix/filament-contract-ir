//! The closed-schema decode of the package document, without native recursion
//! following the nesting of a term.
//!
//! A node `body` and a diagnostic's `details` entry may nest as deep as the
//! strict parser's limit of 128. The outer typed decode retains handles into
//! the shared document and decodes admitted terms after the outer frame has
//! returned. A `NodeId.path` contains fixed-depth string or graph-index
//! segments, so a derived chain does not increase JSON nesting depth.
//!
//! The lossless-decode check (no member defaulted, nulled or dropped) compares
//! document nodes against their typed serialization one at a time, including
//! structural node identities.

use super::TermNode;
use super::checked_json::RootBodyHandle;
use super::{
    CheckedDeclaration, CheckedDiagnosticCause, CheckedDiagnosticCode, CheckedDiagnosticStage,
    CheckedDiagnosticV2, CheckedDiagnosticsV2, CheckedJson, CheckedNodeOwner,
    CheckedPackageEnvelope, CheckedPackageLockV2, RawCheckedPackageWireV2, RawSemanticGraphV2,
    RawSemanticNodeV2, ValidationFailure,
};
use crate::checked_package::common::{
    Step, Trail, decode_closed_document_with_classifier, node_pointer,
};
use crate::checked_package::shared::CheckedPackageRefusalCode;
use crate::checked_package::shared::{
    CheckedArtifactRef, CheckedCapability, CheckedNodeId, CheckedOccurrence, CheckedOperandEntry,
    CheckedSourceMapEntry, CheckedSourceRegion,
};
use filament_canonical::Document;
use ix_trace_rs::implements;
use serde::{Deserialize, Deserializer};
use std::sync::Arc;

#[cfg(test)]
fn test_context(storage_bound: u64) -> super::ReadContext<'static> {
    let bounds = crate::checked_package::v2::test_unbounded_bounds();
    let storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, storage_bound);
    super::ReadContext::bounded(&bounds, &storage)
}

/// Check a present position ordinal before semantic graph validation.
#[ix_trace_rs::string_edge]
fn key_ordinal_node(value: TermNode<'_>) -> bool {
    const MAX_SAFE_DIGITS: &str = "9007199254740991";
    if value
        .as_u64()
        .is_some_and(|number| number <= 9_007_199_254_740_991)
    {
        return true;
    }
    let Some(text) = value.as_str() else {
        return false;
    };
    !text.is_empty()
        && !text.starts_with('0')
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && (text.len() > MAX_SAFE_DIGITS.len()
            || (text.len() == MAX_SAFE_DIGITS.len() && text > MAX_SAFE_DIGITS))
}

fn position_member_shape(body: TermNode<'_>) -> bool {
    if body.get("term").and_then(TermNode::as_str) == Some("application") {
        if let Some(member) = body
            .get("operation")
            .and_then(|operation| operation.get("member"))
        {
            if member.get("kind").and_then(TermNode::as_str) == Some("position") {
                if let Some(position) = member.get("position") {
                    if !key_ordinal_node(position) {
                        return false;
                    }
                }
            }
        }
    }
    body.items()
        .is_none_or(|items| items.into_iter().all(position_member_shape))
        && body.members().is_none_or(|members| {
            members
                .into_iter()
                .all(|(_, value)| position_member_shape(value))
        })
}

// The borrowed intake mirrors only the closed containers that contain an
// arbitrary JSON term. Those terms are decoded after the outer typed wire
// frame has returned, keeping their recursion off its call stack. Every other
// member is decoded by the same public type as the admitted wire.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BorrowedWire {
    contract_version: Box<str>,
    name: Box<str>,
    lock: CheckedPackageLockV2,
    semantic_graph: BorrowedGraph,
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    source_map: Vec<CheckedSourceMapEntry>,
    #[serde(default, deserialize_with = "super::document_de::exact_optional_vec")]
    refinement_step_rows: Option<Vec<super::refinement::CheckedRefinementStepRowRegion>>,
    #[serde(default)]
    checked_term_data: Option<super::checked_term_data::CheckedTermDataV2>,
    #[serde(default, deserialize_with = "super::document_de::exact_optional_vec")]
    temporal_bindings: Option<Vec<super::temporal_binding::TemporalBinding>>,
    #[serde(default, deserialize_with = "super::document_de::exact_optional_vec")]
    temporal_clause_names: Option<Vec<super::TemporalClauseName>>,
    #[serde(default, deserialize_with = "super::document_de::exact_optional_vec")]
    claim_names: Option<Vec<super::ClaimNameRow>>,
    #[serde(default, deserialize_with = "super::document_de::exact_optional_vec")]
    protocol_correlation_occurrences: Option<Vec<super::ProtocolCorrelationRow>>,
    #[serde(
        default,
        deserialize_with = "super::document_de::exact_nonnull_optional_vec"
    )]
    protocol_requirement_occurrences: Option<Vec<super::ProtocolRequirementOccurrenceRow>>,
    #[serde(default, deserialize_with = "super::document_de::exact_optional_vec")]
    schedulability_claims: Option<Vec<super::CheckedSchedulabilityClaimRow>>,
    #[serde(default, deserialize_with = "super::document_de::exact_optional_vec")]
    requirement_items: Option<Vec<super::requirement_records::RequirementItemWireRow>>,
    #[serde(default, deserialize_with = "super::document_de::exact_optional_vec")]
    path_condition_frames: Option<Vec<super::requirement_records::PathConditionFrameWire>>,
    #[serde(
        default,
        deserialize_with = "super::document_de::exact_nonnull_optional_vec"
    )]
    operation_effects: Option<Vec<super::CheckedOperationEffectRow>>,
    #[serde(
        default,
        deserialize_with = "super::document_de::exact_nonnull_optional_vec"
    )]
    operation_bodies: Option<Vec<super::OperationBodyRow>>,
    #[serde(
        default,
        deserialize_with = "super::document_de::exact_nonnull_optional_vec"
    )]
    type_invariant_forms: Option<Vec<super::TypeInvariantFormRow>>,
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    capability_report: Vec<CheckedCapability>,
    diagnostics: BorrowedDiagnostics,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BorrowedGraph {
    graph_version: Box<str>,
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    nodes: Vec<BorrowedNode>,
    #[serde(deserialize_with = "super::document_de::exact_rows")]
    operand_rows: Vec<Vec<CheckedOperandEntry>>,
}

// Keep native wire errors at the logical ID boundary. The refinement below
// then locates an invalid ordinal or path segment without exposing an
// implementation-dependent Serde member path. The public ID deserializer
// remains the one owner of the flat ID grammar.
struct WireNodeId(CheckedNodeId);

impl<'de> Deserialize<'de> for WireNodeId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // The document deserializer decodes the id whole, so a fault inside
        // it is reported at the id and not at a member of it.
        struct Held;
        impl<'de> serde::de::Visitor<'de> for Held {
            type Value = WireNodeId;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a structural node id")
            }

            fn visit_unit<E: serde::de::Error>(self) -> Result<WireNodeId, E> {
                super::document_de::take_node_id()
                    .map(WireNodeId)
                    .ok_or_else(|| E::custom("no node id was decoded"))
            }

            fn visit_newtype_struct<D2: Deserializer<'de>>(
                self,
                inner: D2,
            ) -> Result<WireNodeId, D2::Error> {
                CheckedNodeId::deserialize(inner).map(WireNodeId)
            }
        }
        deserializer.deserialize_newtype_struct(super::document_de::NODE_ID_TOKEN, Held)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BorrowedNode {
    node_id: WireNodeId,
    #[serde(deserialize_with = "crate::checked_package::shared::deserialize_arc_str")]
    schema_version: Arc<str>,
    #[serde(deserialize_with = "crate::checked_package::shared::deserialize_arc_str")]
    node_tag: Arc<str>,
    #[serde(deserialize_with = "crate::checked_package::shared::deserialize_arc_str")]
    semantic_form: Arc<str>,
    semantic_type: WireNodeId,
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    dependencies: Vec<WireNodeId>,
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    occurrences: Vec<CheckedOccurrence>,
    #[serde(
        default,
        deserialize_with = "crate::checked_package::shared::deserialize_optional_arc_str"
    )]
    recursion_group: Option<Arc<str>>,
    #[serde(default, deserialize_with = "present_nullable")]
    declaration: Option<Option<CheckedDeclaration>>,
    #[serde(default)]
    owner: Option<CheckedNodeOwner>,
    #[serde(default)]
    owner_model: Option<WireNodeId>,
    #[serde(default)]
    check_mode: Option<super::CheckMode>,
    body: RootBodyHandle,
}

// The outer option records member presence; the inner option records JSON null.
fn present_nullable<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BorrowedDiagnostics {
    catalog: CheckedArtifactRef,
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    entries: Vec<BorrowedDiagnostic>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BorrowedDiagnostic {
    stage: CheckedDiagnosticStage,
    code: CheckedDiagnosticCode,
    cause_tag: CheckedDiagnosticCause,
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    details: Vec<CheckedJson>,
    #[serde(deserialize_with = "super::document_de::exact_vec")]
    loci: Vec<CheckedSourceRegion>,
}

/// The storage the decode reserved for `items`' block: exactly one item per
/// element of the decoded array (`document_de::exact_vec`).
fn decoded_block_bytes<T>(items: &[T]) -> u64 {
    filament_exact::length_amount(items.len().saturating_mul(std::mem::size_of::<T>()))
}

#[ix_trace_rs::string_edge]
pub(super) fn decode_borrowed_wire(
    document: &Arc<Document>,
    budget: &mut super::ReadContext<'_>,
) -> Result<(RawCheckedPackageWireV2, Vec<CheckedJson>), ValidationFailure> {
    let wire: BorrowedWire =
        decode_closed_document_with_classifier(document, budget, |code, steps, cx| {
            classify_wire_fault(document, code, steps, cx)
        })?;
    if wire
        .schedulability_claims
        .as_ref()
        .is_some_and(Vec::is_empty)
    {
        return Err(malformed(
            super::stage_storage::Path::root().key("schedulability_claims"),
            budget,
        ));
    }
    let graph = wire.semantic_graph;
    let diagnostics = wire.diagnostics;
    let mut nodes = super::read_charge::with_capacity_on(
        budget,
        super::read_charge::Site::new(
            super::PackageReadStage::WireDecode,
            0,
            "semantic_graph.nodes",
        ),
        graph.nodes.len(),
    )?;
    // The node bodies as handles into the retained document; validators read
    // these directly through TermNode.
    let mut bodies = super::read_charge::with_capacity_on(
        budget,
        super::read_charge::Site::new(
            super::PackageReadStage::WireDecode,
            0,
            "semantic_graph.nodes",
        ),
        graph.nodes.len(),
    )?;
    // The decoded node list, each node's decoded dependency list and the
    // decoded diagnostic list are consumed below: each block is freed once its
    // items move out, and the storage the decode reserved for it is released.
    let decoded_nodes = decoded_block_bytes(&graph.nodes);
    for (position, node) in graph.nodes.into_iter().enumerate() {
        if node.node_tag.as_ref() == "scalar_type"
            && node.semantic_form.as_ref() == "dimension_equivalence"
            && node.declaration.is_some()
        {
            return Err(ValidationFailure::refused(
                CheckedPackageRefusalCode::MalformedWire,
                node_pointer(position),
            ));
        }
        let body = node.body.into_checked_json();
        bodies.push(body.clone());
        if !position_member_shape(TermNode::of(&body)) {
            return Err(ValidationFailure::refused(
                CheckedPackageRefusalCode::MalformedWire,
                node_pointer(position),
            ));
        }
        let mut dependencies = super::read_charge::with_capacity_on(
            budget,
            super::read_charge::Site::new(
                super::PackageReadStage::WireDecode,
                position,
                "dependencies",
            ),
            node.dependencies.len(),
        )?;
        let decoded_dependencies = decoded_block_bytes(&node.dependencies);
        dependencies.extend(node.dependencies.into_iter().map(|id| id.0));
        super::read_charge::ReadStorage::release(budget, decoded_dependencies);
        nodes.push(RawSemanticNodeV2 {
            node_id: node.node_id.0,
            schema_version: node.schema_version,
            node_tag: node.node_tag,
            semantic_form: node.semantic_form,
            semantic_type: node.semantic_type.0,
            dependencies: super::read_charge::keep_on(budget, dependencies),
            occurrences: node.occurrences,
            recursion_group: node.recursion_group,
            declaration: node.declaration.flatten(),
            owner: node.owner,
            owner_model: node.owner_model.map(|id| id.0),
            check_mode: node.check_mode,
            body,
        });
    }
    super::read_charge::ReadStorage::release(budget, decoded_nodes);
    let mut diagnostic_entries = super::read_charge::with_capacity_on(
        budget,
        super::read_charge::Site::new(
            super::PackageReadStage::WireDecode,
            0,
            "diagnostics.entries",
        ),
        diagnostics.entries.len(),
    )?;
    let decoded_entries = decoded_block_bytes(&diagnostics.entries);
    for entry in diagnostics.entries {
        diagnostic_entries.push(CheckedDiagnosticV2 {
            stage: entry.stage,
            code: entry.code,
            cause_tag: entry.cause_tag,
            details: entry.details,
            loci: entry.loci,
        });
    }
    super::read_charge::ReadStorage::release(budget, decoded_entries);
    let nodes = super::read_charge::keep_on(budget, nodes);
    let bodies = super::read_charge::keep_on(budget, bodies);
    let diagnostic_entries = super::read_charge::keep_on(budget, diagnostic_entries);
    let envelope = CheckedPackageEnvelope {
        contract_version: wire.contract_version,
        name: wire.name,
        lock: wire.lock,
        semantic_graph: RawSemanticGraphV2 {
            graph_version: graph.graph_version,
            nodes,
            operand_rows: graph.operand_rows,
        },
        source_map: wire.source_map,
        refinement_step_rows: wire.refinement_step_rows,
        checked_term_data: wire.checked_term_data,
        temporal_bindings: wire.temporal_bindings,
        temporal_clause_names: wire.temporal_clause_names,
        claim_names: wire.claim_names,
        protocol_correlation_occurrences: wire.protocol_correlation_occurrences,
        protocol_requirement_occurrences: wire.protocol_requirement_occurrences,
        schedulability_claims: wire.schedulability_claims,
        requirement_items: wire.requirement_items,
        path_condition_frames: wire.path_condition_frames,
        operation_effects: wire.operation_effects,
        operation_bodies: wire.operation_bodies,
        type_invariant_forms: wire.type_invariant_forms,
        capability_report: wire.capability_report,
        diagnostics: CheckedDiagnosticsV2 {
            catalog: diagnostics.catalog,
            entries: diagnostic_entries,
        },
    };
    Ok((envelope, bodies))
}

/// Select the existing intake-specific code and position before paying for
/// the one final diagnostic. The decoder supplies at most TRACKED_DEPTH steps;
/// the longest refinement appends the two steps `path` and its bad segment.
#[ix_trace_rs::string_edge]
#[implements("FR-038-AC-677", "FSpec-FR-322-AC-665")]
fn classify_wire_fault(
    document: &Document,
    mut code: CheckedPackageRefusalCode,
    original: &[Step<'_>],
    cx: &mut super::ReadContext,
) -> ValidationFailure {
    use CheckedPackageRefusalCode::{MalformedWire, UnknownMember};
    const EXTRA: usize = 2;
    let mut steps = [Step::Index(0); super::document_de::TRACKED_DEPTH + EXTRA];
    steps[..original.len()].copy_from_slice(original);
    let mut length = original.len();
    let index = original
        .iter()
        .filter_map(|step| match step {
            Step::Index(index) => Some(*index),
            _ => None,
        })
        .next_back()
        .unwrap_or(0);
    if matches!(
        original,
        [
            Step::Key("semantic_graph"),
            Step::Key("operand_rows"),
            Step::Index(_),
            Step::Index(_),
            ..
        ]
    ) {
        code = MalformedWire;
        length = 4;
    }
    // Owner shape classification precedes diagnostic reservation, including
    // the final shortened pointer. Other namespaces never build a node prefix.
    let owner_shape = code == UnknownMember
        && matches!(
            original,
            [
                Step::Key("semantic_graph"),
                Step::Key("nodes"),
                Step::Index(_),
                Step::Key("owner" | "owner_model"),
                ..
            ]
        );
    if owner_shape {
        code = MalformedWire;
        length = 4;
    }
    if code == UnknownMember {
        match original {
            [
                Step::Key("source_map"),
                Step::Index(_),
                Step::Key("temporal_intervals"),
                ..,
            ] => code = MalformedWire,
            [
                Step::Key(
                    "temporal_clause_names"
                    | "claim_names"
                    | "protocol_correlation_occurrences"
                    | "protocol_requirement_occurrences"
                    | "schedulability_claims",
                ),
                Step::Index(_),
                ..,
            ] => {
                code = MalformedWire;
                length = 2;
            }
            [Step::Key(key), ..] if key.starts_with("checked_term_data") => {
                if matches!(
                    original,
                    [
                        Step::Key("checked_term_data"),
                        Step::Key("probabilistic_claims"),
                        Step::Index(_),
                        Step::Key(_)
                    ]
                ) {
                    length = 3;
                }
                code = MalformedWire;
            }
            [
                Step::Key("operation_effects" | "operation_bodies" | "type_invariant_forms"),
                ..,
            ] => code = MalformedWire,
            _ => {}
        }
    }
    // A declaration region that is no source region is refused at the member
    // itself, not at a part of it (FR-322-AC-461).
    if matches!(
        original,
        [
            Step::Key("temporal_clause_names" | "claim_names"),
            Step::Index(_),
            Step::Key("declaration_region"),
            ..
        ]
    ) {
        code = MalformedWire;
        length = 3;
    }
    if code == MalformedWire && !owner_shape {
        let at = &steps[..length];
        if let Some((first, second)) = invalid_node_id_suffix(document, at) {
            steps[length] = first;
            length += 1;
            if let Some(second) = second {
                steps[length] = second;
                length += 1;
            }
        } else if let Some(field) = invalid_clock_field(document, at) {
            steps[length] = Step::Key(field);
            length += 1;
        } else if missing_probabilistic_occurrence(document, at) {
            steps[length] = Step::Key("occurrence");
            length += 1;
        } else if let Some(field) = missing_use_location_field(document, at) {
            steps[length] = Step::Key(field);
            length += 1;
        } else if let Some(field) = missing_population_sidecar_field(document, at) {
            steps[length] = Step::Key(field);
            length += 1;
        } else if let Some(parent) = operation_effect_schema_parent_length(at) {
            length = parent;
        }
    }
    // Relative body-location shape faults name the closed location object;
    // origin grammar faults retain their more specific member pointers.
    if matches!(
        original,
        [
            Step::Key("checked_term_data"),
            Step::Key("body_locations"),
            Step::Index(_),
            Step::Key("location")
        ] | [
            Step::Key("checked_term_data"),
            Step::Key("body_locations"),
            Step::Index(_),
            Step::Key("location"),
            Step::Key("path" | "up" | "down")
        ]
    ) {
        code = MalformedWire;
        length = 4;
    }
    super::stage_storage::refuse(
        cx,
        &super::stage_storage::Site::new(
            super::PackageReadStage::WireDecode,
            index,
            "wire",
            super::stage_storage::Path::root(),
        ),
        super::stage_storage::Refusal::new(code, Trail::Base(&steps[..length])),
    )
}

#[ix_trace_rs::string_edge]
#[implements("FSpec-FR-322-AC-676", "FSpec-FR-322-AC-677")]
fn missing_population_sidecar_field(document: &Document, at: &[Step<'_>]) -> Option<&'static str> {
    let required: &[&str] = match at {
        [Step::Key("checked_term_data")] => {
            &["clause_population_bounds", "clause_population_domains"]
        }
        [
            Step::Key("checked_term_data"),
            Step::Key("clause_population_bounds"),
            Step::Index(_),
        ] => &["clause", "occurrence", "bounds"],
        [
            Step::Key("checked_term_data"),
            Step::Key("clause_population_domains"),
            Step::Index(_),
        ] => &["clause", "occurrence", "domains"],
        [
            Step::Key("checked_term_data"),
            Step::Key("clause_population_bounds"),
            Step::Index(_),
            Step::Key("bounds"),
            Step::Index(_),
        ] => &["model", "population", "bound"],
        [
            Step::Key("checked_term_data"),
            Step::Key("clause_population_domains"),
            Step::Index(_),
            Step::Key("domains"),
            Step::Index(_),
        ] => &["model", "population", "maximum"],
        [
            Step::Key("checked_term_data"),
            Step::Key("clause_population_bounds" | "clause_population_domains"),
            Step::Index(_),
            Step::Key("occurrence"),
        ] => &["role", "ordinal"],
        _ => return None,
    };
    let value = term_at_steps(document, at)?;
    required
        .iter()
        .copied()
        .find(|field| value.get(field).is_none())
}

fn operation_effect_schema_parent_length(at: &[Step<'_>]) -> Option<usize> {
    match at {
        [
            Step::Key("operation_bodies"),
            Step::Index(_),
            Step::Key(member),
        ] if !matches!(*member, "document" | "declaring" | "operation" | "body") => Some(2),
        [
            Step::Key("operation_bodies"),
            Step::Index(_),
            Step::Key("body"),
            ..,
        ] => Some(3),
        [
            Step::Key("operation_effects"),
            Step::Index(_),
            Step::Key(member),
        ] if !matches!(
            *member,
            "document" | "declaring" | "operation" | "effect" | "provenance"
        ) =>
        {
            Some(2)
        }
        [
            Step::Key("operation_effects"),
            Step::Index(_),
            Step::Key("effect"),
            Step::Key("modifies"),
            Step::Index(_),
            Step::Key("kind"),
        ] => Some(5),
        [
            Step::Key("operation_effects"),
            Step::Index(_),
            Step::Key("effect"),
            Step::Key(member),
        ] if !matches!(
            *member,
            "modifies" | "creates" | "deletes" | "deletes_scoped"
        ) =>
        {
            Some(3)
        }
        _ => None,
    }
}

fn missing_probabilistic_occurrence(document: &Document, at: &[Step<'_>]) -> bool {
    matches!(
        at,
        [
            Step::Key("checked_term_data"),
            Step::Key("probabilistic_claims"),
            Step::Index(_)
        ]
    ) && term_at_steps(document, at)
        .is_some_and(|row| row.get("declaration").is_some() && row.get("occurrence").is_none())
}

/// Closed consuming-use records name a missing member rather than their parent.
#[ix_trace_rs::string_edge]
#[implements("FR-038-AC-656")]
#[implements("FR-038-AC-677", "FSpec-FR-322-AC-665")]
fn missing_use_location_field(document: &Document, at: &[Step<'_>]) -> Option<&'static str> {
    let prefix = [Step::Key("checked_term_data"), Step::Key("use_locations")];
    if !at.starts_with(&prefix) || !matches!(at.get(2), Some(Step::Index(_))) {
        return None;
    }
    let value = term_at_steps(document, at)?;
    let required: &[&str] = match &at[3..] {
        [] => &[
            "root",
            "visit",
            "application",
            "occurrence",
            "term_ordinal",
            "region",
            "location",
        ],
        [Step::Key("root")] => &["declaration", "occurrence", "slot"],
        [Step::Key("root"), Step::Key("slot")] => {
            match value.get("kind").and_then(TermNode::as_str) {
                Some("temporal_interval") if value.get("index").is_some() => return Some("index"),
                None => &["kind"],
                Some("capture" | "hyper_match") => &["index"],
                Some(
                    "holds"
                    | "aggregate_predicate"
                    | "aggregate_value"
                    | "aggregate_filter"
                    | "aggregate_threshold"
                    | "temporal_interval",
                ) => &["formula_ordinal"],
                _ => &[],
            }
        }
        [Step::Key("location")] => &["up", "down"],
        _ => &[],
    };
    required
        .iter()
        .copied()
        .find(|field| value.get(field).is_none())
}

#[ix_trace_rs::string_edge]
fn invalid_clock_field(document: &Document, at: &[Step<'_>]) -> Option<&'static str> {
    if !matches!(at.first(), Some(Step::Key("temporal_bindings")))
        || !matches!(at.last(), Some(Step::Key("clock")))
        || at.len() < 2
    {
        return None;
    }
    let clock = term_at_steps(document, at)?;
    let field = match clock.get("kind")?.as_str()? {
        "event_position" => "sequence_authority",
        "timestamped_event" => "timestamp_unit",
        "fixed_sample" => "unit",
        _ => return None,
    };
    clock
        .get(field)
        .filter(|value| value.as_str().is_none())
        .map(|_| field)
}

/// V2 path objects are closed graph-local indices; nested IDs are refused at
/// the segment itself, before semantic-graph admission.
#[ix_trace_rs::string_edge]
fn invalid_node_id_suffix(
    document: &Document,
    at: &[Step<'_>],
) -> Option<(Step<'static>, Option<Step<'static>>)> {
    const MAX_SAFE: u64 = 9_007_199_254_740_991;
    let id = term_at_steps(document, at)?;
    if id.get("package").is_none() || id.get("path").is_none() {
        return None;
    }
    if id
        .get("ordinal")
        .is_some_and(|ordinal| ordinal.as_u64().is_none_or(|value| value > MAX_SAFE))
    {
        return Some((Step::Key("ordinal"), None));
    }
    for (index, segment) in id.get("path")?.items()?.enumerate() {
        if segment.as_str().is_some()
            || (segment.exact_members(&["node"])
                && segment
                    .get("node")
                    .and_then(TermNode::as_u64)
                    .is_some_and(|value| value <= MAX_SAFE))
        {
            continue;
        }
        return Some((Step::Key("path"), Some(Step::Index(index))));
    }
    None
}

fn term_at_steps<'d>(document: &'d Document, steps: &[Step<'_>]) -> Option<TermNode<'d>> {
    let mut current = TermNode::from_ref(document.root());
    for step in steps {
        current = match *step {
            Step::Key(key) => current.get(key)?,
            Step::Index(index) => current.items()?.nth(index)?,
        };
    }
    Some(current)
}

/// `malformed_wire` at `at`.
fn malformed(
    at: super::stage_storage::Path<'static>,
    cx: &mut super::ReadContext,
) -> ValidationFailure {
    super::stage_storage::refuse(
        cx,
        &super::stage_storage::Site::new(
            super::PackageReadStage::WireDecode,
            at.steps()
                .iter()
                .filter_map(|step| match step {
                    crate::checked_package::common::Step::Index(index) => Some(*index),
                    _ => None,
                })
                .next_back()
                .unwrap_or(0),
            "wire",
            at,
        ),
        super::stage_storage::Refusal::new(CheckedPackageRefusalCode::MalformedWire, at),
    )
}

/// Check the lossless closed decode against the retained source document.
/// The comparator follows document nodes as the typed serializer visits them;
/// it does not reparse a source slice or build a second JSON tree.
#[ix_trace_rs::string_edge]
pub(super) fn check_lossless_source(
    document: &Document,
    wire: &RawCheckedPackageWireV2,
    budget: &mut super::ReadContext<'_>,
) -> Result<(), ValidationFailure> {
    let cx = budget;
    let root = TermNode::from_ref(document.root());
    let root_at = super::stage_storage::Path::root();
    compare_root(root, "capability_report", &wire.capability_report, &[], cx)?;
    compare_root(root, "contract_version", &wire.contract_version, &[], cx)?;
    compare_root(root, "diagnostics", &wire.diagnostics, &["entries"], cx)?;
    compare_root(root, "lock", &wire.lock, &[], cx)?;
    compare_root(root, "name", &wire.name, &[], cx)?;
    compare_root(root, "semantic_graph", &wire.semantic_graph, &["nodes"], cx)?;

    let nodes_at = root_at.key("semantic_graph").key("nodes");
    let nodes = root
        .get("semantic_graph")
        .and_then(|graph| graph.get("nodes"))
        .and_then(TermNode::items)
        .ok_or_else(|| malformed(nodes_at, cx))?;
    if nodes.len() != wire.semantic_graph.nodes.len() {
        return Err(malformed(nodes_at, cx));
    }
    for (index, (original, node)) in nodes.zip(&wire.semantic_graph.nodes).enumerate() {
        let at = root_at.key("semantic_graph").key("nodes").index(index);
        super::lossless::compare(
            original,
            node,
            at,
            &[
                "body",
                "node_id",
                "semantic_type",
                "dependencies",
                "owner_model",
            ],
            cx,
        )?;
        for key in ["node_id", "semantic_type"] {
            let locus = at.key(key);
            let source = original.get(key).ok_or_else(|| malformed(locus, cx))?;
            let typed = if key == "node_id" {
                &node.node_id
            } else {
                &node.semantic_type
            };
            super::lossless::compare(source, typed, locus, &[], cx)?;
        }
        let dependencies_at = at.key("dependencies");
        let dependencies = original
            .get("dependencies")
            .and_then(TermNode::items)
            .ok_or_else(|| malformed(dependencies_at, cx))?;
        if dependencies.len() != node.dependencies.len() {
            return Err(malformed(dependencies_at, cx));
        }
        for (index, (source, id)) in dependencies.zip(&node.dependencies).enumerate() {
            super::lossless::compare(source, id, at.key("dependencies").index(index), &[], cx)?;
        }
        match (&node.owner_model, original.get("owner_model")) {
            (Some(id), Some(source)) => {
                super::lossless::compare(source, id, at.key("owner_model"), &[], cx)?
            }
            (None, None) => {}
            _ => return Err(malformed(at.key("owner_model"), cx)),
        }
    }

    compare_row_collection(root, "source_map", &wire.source_map, &[], cx)?;
    if let Some(rows) = &wire.refinement_step_rows {
        compare_row_collection(root, "refinement_step_rows", rows, &[], cx)?;
    } else if root.get("refinement_step_rows").is_some() {
        return Err(malformed(root_at.key("refinement_step_rows"), cx));
    }
    if let Some(data) = &wire.checked_term_data {
        compare_root(root, "checked_term_data", data, &[], cx)?;
    } else if root.get("checked_term_data").is_some() {
        return Err(malformed(root_at.key("checked_term_data"), cx));
    }
    compare_optional_rows(
        root,
        "temporal_bindings",
        wire.temporal_bindings.as_deref(),
        cx,
    )?;
    compare_optional_rows(
        root,
        "temporal_clause_names",
        wire.temporal_clause_names.as_deref(),
        cx,
    )?;
    compare_optional_rows(root, "claim_names", wire.claim_names.as_deref(), cx)?;
    // An empty member is a complete empty provenance (FR-831), so unlike the
    // other row members it is compared, not refused.
    match wire.protocol_correlation_occurrences.as_deref() {
        Some(rows) => {
            compare_row_collection(root, "protocol_correlation_occurrences", rows, &[], cx)?;
        }
        None if root.get("protocol_correlation_occurrences").is_some() => {
            return Err(malformed(
                root_at.key("protocol_correlation_occurrences"),
                cx,
            ));
        }
        None => {}
    }
    if let Some(rows) = wire.protocol_requirement_occurrences.as_deref() {
        compare_row_collection(
            root,
            super::protocol_requirement_occurrences::MEMBER,
            rows,
            &[],
            cx,
        )?;
    }
    compare_optional_rows(
        root,
        "schedulability_claims",
        wire.schedulability_claims.as_deref(),
        cx,
    )?;
    compare_optional_rows(
        root,
        "requirement_items",
        wire.requirement_items.as_deref(),
        cx,
    )?;
    compare_optional_rows(
        root,
        "path_condition_frames",
        wire.path_condition_frames.as_deref(),
        cx,
    )?;
    let entries = root
        .get("diagnostics")
        .and_then(|value| value.get("entries"))
        .and_then(TermNode::items)
        .ok_or_else(|| malformed(root_at.key("diagnostics").key("entries"), cx))?;
    compare_terms(
        root_at.key("diagnostics").key("entries"),
        entries,
        &wire.diagnostics.entries,
        &["details"],
        cx,
    )
}

fn compare_row_collection<T: serde::Serialize>(
    root: TermNode<'_>,
    key: &'static str,
    typed: &[T],
    skipped: &'static [&'static str],
    cx: &mut super::ReadContext,
) -> Result<(), ValidationFailure> {
    let at = super::stage_storage::Path::root().key(key);
    let rows = root
        .get(key)
        .and_then(TermNode::items)
        .ok_or_else(|| malformed(at, cx))?;
    compare_terms(at, rows, typed, skipped, cx)
}

fn compare_root<T: serde::Serialize>(
    root: TermNode<'_>,
    key: &'static str,
    typed: &T,
    skipped: &'static [&'static str],
    cx: &mut super::ReadContext,
) -> Result<(), ValidationFailure> {
    let at = super::stage_storage::Path::root().key(key);
    let raw = root.get(key).ok_or_else(|| malformed(at, cx))?;
    super::lossless::compare(raw, typed, at, skipped, cx)
}

fn compare_optional_rows<T: serde::Serialize>(
    root: TermNode<'_>,
    key: &'static str,
    typed: Option<&[T]>,
    cx: &mut super::ReadContext,
) -> Result<(), ValidationFailure> {
    let Some(typed) = typed else {
        return if root.get(key).is_some() {
            Err(malformed(super::stage_storage::Path::root().key(key), cx))
        } else {
            Ok(())
        };
    };
    if typed.is_empty() {
        return Err(malformed(super::stage_storage::Path::root().key(key), cx));
    }
    compare_row_collection(root, key, typed, &[], cx)
}

fn compare_terms<T: serde::Serialize>(
    at: super::stage_storage::Path<'static>,
    terms: super::TermItems<'_>,
    typed: &[T],
    skipped: &'static [&'static str],
    cx: &mut super::ReadContext,
) -> Result<(), ValidationFailure> {
    if terms.len() != typed.len() {
        return Err(malformed(at, cx));
    }
    for (index, (source, value)) in terms.zip(typed).enumerate() {
        super::lossless::compare(source, value, at.index(index), skipped, cx)?;
    }
    Ok(())
}

#[cfg(test)]
mod ordinal_locus_tests {
    use super::*;

    #[test]
    fn source_lookup_skips_deep_sibling_without_deserializing_it() {
        let deep = format!("{}0{}", "[".repeat(120), "]".repeat(120));
        let bytes = format!(
            "{{\"semantic_graph\":{{\"nodes\":[{{\"body\":{deep},\"node_id\":{{\"package\":\"p\",\"path\":[\"x\"],\"ordinal\":0}}}}]}}}}"
        );
        let document = filament_canonical::read(bytes.as_bytes(), u64::MAX).expect("document");
        let pointer = [
            Step::Key("semantic_graph"),
            Step::Key("nodes"),
            Step::Index(0),
            Step::Key("node_id"),
            Step::Key("ordinal"),
        ];
        assert_eq!(
            term_at_steps(&document, &pointer).and_then(TermNode::as_u64),
            Some(0)
        );
    }

    #[test]
    fn source_lookup_handles_escaped_member_and_string_contents() {
        let bytes = br#"{"a/b":{"~name":["quoted \" { [ }",{"node":3}]}}"#;
        let document = filament_canonical::read(bytes, u64::MAX).expect("document");
        let pointer = [
            Step::Key("a/b"),
            Step::Key("~name"),
            Step::Index(1),
            Step::Key("node"),
        ];
        assert_eq!(
            term_at_steps(&document, &pointer).and_then(TermNode::as_u64),
            Some(3)
        );
    }

    #[test]
    fn malformed_node_id_members_keep_their_exact_pointer() {
        let node = [
            Step::Key("semantic_graph"),
            Step::Key("nodes"),
            Step::Index(1),
            Step::Key("node_id"),
        ];
        for ordinal in ["9007199254740992", "1.5", "-1", "\"one\""] {
            let bytes = format!(
                "{{\"semantic_graph\":{{\"nodes\":[null,{{\"node_id\":{{\"package\":\"p\",\"path\":[\"x\"],\"ordinal\":{ordinal}}}}}]}}}}"
            );
            let document = filament_canonical::read(bytes.as_bytes(), u64::MAX).expect("document");
            assert_eq!(
                invalid_node_id_suffix(&document, &node),
                Some((Step::Key("ordinal"), None))
            );
        }

        let nested = br#"{"semantic_graph":{"nodes":[null,{"node_id":{"package":"p","path":[{"package":"p","path":["x"],"ordinal":1.5}],"ordinal":0}}]}}"#;
        let document = filament_canonical::read(nested, u64::MAX).expect("document");
        assert_eq!(
            invalid_node_id_suffix(&document, &node),
            Some((Step::Key("path"), Some(Step::Index(0))))
        );

        let dependency = br#"{"semantic_graph":{"nodes":[{"dependencies":[{"package":"p","path":["x"],"ordinal":"one"}]}]}}"#;
        let reference = [
            Step::Key("semantic_graph"),
            Step::Key("nodes"),
            Step::Index(0),
            Step::Key("dependencies"),
            Step::Index(0),
        ];
        let document = filament_canonical::read(dependency, u64::MAX).expect("document");
        assert_eq!(
            invalid_node_id_suffix(&document, &reference),
            Some((Step::Key("ordinal"), None))
        );
    }
}

#[cfg(test)]
mod lossless_budget_tests {
    use super::super::{smallest_allowance, workspace_limited};
    use super::*;
    use crate::checked_package::v2::monitor_plan::model_document_test_fixture as fixture;

    /// The actual intake comparison borrows healthy paths and reserves
    /// nothing, and reserves its sole malformed-field diagnostic only when a
    /// fault is found.
    #[ix_trace_rs::trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn lossless_intake_borrows_healthy_paths_and_reserves_only_the_first_fault() {
        let value = fixture::v2_all_families();
        let bytes = fixture::canonical(&value);
        let document = Arc::new(filament_canonical::read(&bytes, u64::MAX).unwrap());
        let mut decode_budget = test_context(u64::MAX);
        let (mut wire, _bodies) = decode_borrowed_wire(&document, &mut decode_budget).unwrap();
        let run = |wire: &RawCheckedPackageWireV2, limit| {
            let mut budget = test_context(limit);
            let mut result = None;
            let measured = allocation_counter::measure(|| {
                result = Some(check_lossless_source(&document, wire, &mut budget));
            });
            (result.unwrap(), measured.bytes_total, budget)
        };
        let (healthy, allocated, budget) = run(&wire, 0);
        healthy.expect("healthy original document agrees with its typed wire");
        assert_eq!((allocated, budget.read_allocation_mark()), (0, 0));
        wire.name = format!("{}-different", wire.name).into_boxed_str();
        let (failure, _, _) = run(&wire, u64::MAX);
        let failure = failure.unwrap_err();
        let ValidationFailure::Refused(refusal) = &failure else {
            panic!("the first changed name is malformed wire");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
        assert_eq!(refusal.primary_path().unwrap().as_str(), "/name");
        let needed = smallest_allowance(|limit| run(&wire, limit).0.as_ref() == Err(&failure));
        assert!(needed > 0, "the diagnostic holds live storage");
        let (exact, _, exact_budget) = run(&wire, needed);
        assert!(matches!(exact, Err(ValidationFailure::Refused(_))));
        let storage = exact_budget.storage().clone();
        drop(exact_budget);
        assert_eq!(storage.live(), 0);
        for limit in [0, needed - 1] {
            let (short, _, short_budget) = run(&wire, limit);
            assert!(workspace_limited(&short.unwrap_err()));
            let storage = short_budget.storage().clone();
            drop(short_budget);
            assert_eq!(storage.live(), 0);
        }
    }

    #[ix_trace_rs::trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn lossless_public_reader_preserves_dropped_null_first_fault() {
        use crate::checked_package::shared::CheckedPackageReadLimits;
        use crate::checked_package::v2::{CheckedPackageV2, CheckedPackageV2BudgetedReadResult};
        let mut value = fixture::v2_all_families();
        let evidence = fixture::evidence_for(&value);
        let nodes = value["semantic_graph"]["nodes"].as_array_mut().unwrap();
        let (index, node) = nodes
            .iter_mut()
            .enumerate()
            .find(|(_, node)| node.get("owner").is_none() && node.get("recursion_group").is_none())
            .expect("the complete fixture includes an unowned node");
        node["owner"] = serde_json::Value::Null;
        node["recursion_group"] = serde_json::Value::Null;
        let bytes = fixture::canonical(&value);
        let limits = CheckedPackageReadLimits {
            bytes: 1 << 30,
            nodes: 1 << 24,
            edges: 1 << 26,
            occurrences: 1 << 26,
            diagnostics: 1 << 24,
            work: u64::MAX,
        };
        let mut budget = test_context(u64::MAX);
        let result = CheckedPackageV2::read_with_budget(&bytes, limits, &evidence, &mut budget);
        let CheckedPackageV2BudgetedReadResult::Refused(refusal) = result else {
            panic!("the original null owner is not silently dropped: {result:?}");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
        assert_eq!(
            refusal.primary_path().unwrap().as_str(),
            format!("/semantic_graph/nodes/{index}/owner")
        );
    }
}

#[cfg(test)]
mod schema_policy_tests {
    use super::super::{smallest_allowance, workspace_limited};
    use super::*;
    use CheckedPackageRefusalCode::{MalformedWire, UnknownMember};

    fn verify(
        document: &Document,
        code: CheckedPackageRefusalCode,
        steps: &[Step<'_>],
        expected_code: CheckedPackageRefusalCode,
        expected_path: &str,
    ) {
        let run = |limit| {
            let mut budget = test_context(limit);
            let failure = classify_wire_fault(document, code, steps, &mut budget);
            (failure, budget)
        };
        let (failure, budget) = run(u64::MAX);
        let ValidationFailure::Refused(refusal) = &failure else {
            panic!("schema refusal")
        };
        assert_eq!(refusal.code, expected_code);
        assert_eq!(refusal.primary_path().unwrap().as_str(), expected_path);
        assert!(
            budget.read_allocation_mark() > 0,
            "the classified diagnostic holds live storage"
        );
        let needed = smallest_allowance(|limit| run(limit).0 == failure);
        assert!(needed > 0);
        let (exact, _) = run(needed);
        assert!(matches!(exact, ValidationFailure::Refused(_)));
        for limit in [0, needed - 1] {
            let (short, short_budget) = run(limit);
            assert!(workspace_limited(&short), "limit {limit}: {short:?}");
            let storage = short_budget.storage().clone();
            drop(short_budget);
            assert_eq!(storage.live(), 0);
        }
    }

    #[ix_trace_rs::trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn schema_policy_reserves_only_the_final_classified_path() {
        let empty = filament_canonical::read(b"{}", u64::MAX).unwrap();
        for (code, steps, expected_code, expected_path) in [
            (
                UnknownMember,
                vec![
                    Step::Key("temporal_clause_names"),
                    Step::Index(3),
                    Step::Key("unknown"),
                ],
                MalformedWire,
                "/temporal_clause_names/3",
            ),
            (
                UnknownMember,
                vec![
                    Step::Key("schedulability_claims"),
                    Step::Index(2),
                    Step::Key("unknown"),
                ],
                MalformedWire,
                "/schedulability_claims/2",
            ),
            (
                UnknownMember,
                vec![
                    Step::Key("checked_term_data"),
                    Step::Key("probabilistic_claims"),
                    Step::Index(0),
                    Step::Key("/~é"),
                ],
                MalformedWire,
                "/checked_term_data/probabilistic_claims/0",
            ),
            (
                UnknownMember,
                vec![
                    Step::Key("operation_effects"),
                    Step::Index(0),
                    Step::Key("unknown"),
                ],
                MalformedWire,
                "/operation_effects/0",
            ),
            (
                MalformedWire,
                vec![
                    Step::Key("operation_effects"),
                    Step::Index(0),
                    Step::Key("effect"),
                    Step::Key("modifies"),
                    Step::Index(4),
                    Step::Key("kind"),
                ],
                MalformedWire,
                "/operation_effects/0/effect/modifies/4",
            ),
            (
                MalformedWire,
                vec![
                    Step::Key("operation_effects"),
                    Step::Index(0),
                    Step::Key("effect"),
                    Step::Key("unknown"),
                ],
                MalformedWire,
                "/operation_effects/0/effect",
            ),
            (
                UnknownMember,
                vec![Step::Key("/~é")],
                UnknownMember,
                "/~1~0é",
            ),
        ] {
            verify(&empty, code, &steps, expected_code, expected_path);
        }
        let id =
            filament_canonical::read(br#"{"package":"p","path":[false],"ordinal":1.5}"#, u64::MAX)
                .unwrap();
        verify(&id, MalformedWire, &[], MalformedWire, "/ordinal");
        let clock = filament_canonical::read(br#"{"temporal_bindings":[{"clock":{"kind":"event_position","sequence_authority":false}}]}"#, u64::MAX).unwrap();
        verify(
            &clock,
            MalformedWire,
            &[
                Step::Key("temporal_bindings"),
                Step::Index(0),
                Step::Key("clock"),
            ],
            MalformedWire,
            "/temporal_bindings/0/clock/sequence_authority",
        );
        let row = filament_canonical::read(
            br#"{"checked_term_data":{"probabilistic_claims":[{"declaration":null}]}}"#,
            u64::MAX,
        )
        .unwrap();
        verify(
            &row,
            MalformedWire,
            &[
                Step::Key("checked_term_data"),
                Step::Key("probabilistic_claims"),
                Step::Index(0),
            ],
            MalformedWire,
            "/checked_term_data/probabilistic_claims/0/occurrence",
        );
    }

    #[ix_trace_rs::trace("TC-472", "FR-038-AC-510", "FR-038-AC-511")]
    #[test]
    fn owner_schema_classification_reserves_only_the_final_owner_path() {
        let document = filament_canonical::read(br#"{"semantic_graph":{"nodes":[{"owner":{"package":"p","path":[false],"ordinal":0}}]}}"#, u64::MAX).unwrap();
        for member in ["owner", "owner_model"] {
            let steps = [
                Step::Key("semantic_graph"),
                Step::Key("nodes"),
                Step::Index(0),
                Step::Key(member),
                Step::Key("extra"),
            ];
            let expected = format!("/semantic_graph/nodes/0/{member}");
            verify(&document, UnknownMember, &steps, MalformedWire, &expected);
            let mut budget = test_context(0);
            let stopped = classify_wire_fault(&document, UnknownMember, &steps, &mut budget);
            assert!(workspace_limited(&stopped), "{stopped:?}");
        }
        for member in ["digest_domain", "revision"] {
            verify(
                &document,
                UnknownMember,
                &[
                    Step::Key("lock"),
                    Step::Key("sources"),
                    Step::Index(0),
                    Step::Key(member),
                ],
                UnknownMember,
                &format!("/lock/sources/0/{member}"),
            );
        }
    }

    #[ix_trace_rs::trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn schema_policy_maximum_snapshot_plus_two_steps_and_deep_siblings_are_bounded() {
        let depth = super::super::document_de::TRACKED_DEPTH;
        let mut bytes = r#"{"package":"p","path":[false],"ordinal":0}"#.to_owned();
        for _ in 0..depth {
            bytes = format!(r#"{{"a/~é":{bytes}}}"#);
        }
        let document = filament_canonical::read(bytes.as_bytes(), u64::MAX).unwrap();
        let steps = vec![Step::Key("a/~é"); depth];
        let expected = format!("{}/path/0", "/a~1~0é".repeat(depth));
        verify(&document, MalformedWire, &steps, MalformedWire, &expected);
        let deep = format!("{}false{}", "[".repeat(120), "]".repeat(120));
        let document = filament_canonical::read(deep.as_bytes(), u64::MAX).unwrap();
        let steps = vec![Step::Index(0); depth];
        verify(
            &document,
            MalformedWire,
            &steps,
            MalformedWire,
            &"/0".repeat(depth),
        );
    }

    #[ix_trace_rs::trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn schema_intake_actual_decode_reserves_final_temporal_row_diagnostic() {
        use crate::checked_package::v2::monitor_plan::model_document_test_fixture as fixture;
        let mut wire = fixture::v2_all_families();
        wire["temporal_clause_names"] = serde_json::json!([{"unknown":false}]);
        let bytes = fixture::canonical(&wire);
        let document = Arc::new(filament_canonical::read(&bytes, u64::MAX).unwrap());
        let mut budget = test_context(u64::MAX);
        let ValidationFailure::Refused(refusal) =
            decode_borrowed_wire(&document, &mut budget).unwrap_err()
        else {
            panic!("temporal row schema refusal")
        };
        assert_eq!(refusal.code, MalformedWire);
        assert_eq!(
            refusal.primary_path().unwrap().as_str(),
            "/temporal_clause_names/0"
        );
        assert!(budget.read_allocation_mark() > 0);
        let storage = budget.storage().clone();
        drop(budget);
        assert_eq!(storage.live(), 0);
    }

    #[ix_trace_rs::trace("TC-048", "FR-038-AC-53", "TC-472", "FR-038-AC-511")]
    #[test]
    fn lock_source_unknown_member_public_reader_stops_at_the_storage_bound() {
        use crate::checked_package::shared::CheckedPackageReadLimits;
        use crate::checked_package::v2::monitor_plan::model_document_test_fixture as fixture;
        use crate::checked_package::v2::{CheckedPackageV2, CheckedPackageV2BudgetedReadResult};
        let base = fixture::v2_nominal();
        for (member, value) in [
            (
                "digest_domain",
                serde_json::json!("filament.source.bytes/v1"),
            ),
            (
                "revision",
                serde_json::json!({"namespace":"filament-draft","value":"1"}),
            ),
        ] {
            let mut wire = base.clone();
            wire["lock"]["sources"][0][member] = value;
            let evidence = fixture::evidence_for(&wire);
            let bytes = fixture::canonical(&wire);
            let run = |limit| {
                let mut budget = test_context(limit);
                let storage = budget.storage().clone();
                let result = CheckedPackageV2::read_with_budget(
                    &bytes,
                    CheckedPackageReadLimits::bounded(),
                    &evidence,
                    &mut budget,
                );
                (result, storage)
            };
            let (ample, storage) = run(u64::MAX);
            let CheckedPackageV2BudgetedReadResult::Refused(refusal) = &ample else {
                panic!("unknown source member")
            };
            assert_eq!(refusal.code, UnknownMember);
            assert_eq!(refusal.cause, None);
            assert_eq!(
                refusal.primary_path().unwrap().as_str(),
                format!("/lock/sources/0/{member}")
            );
            assert!(storage.live() > 0, "the retained refusal holds storage");
            let needed = smallest_allowance(|limit| run(limit).0 == ample);
            assert!(needed > 0);
            drop(ample);
            assert_eq!(storage.live(), 0, "dropping the refusal releases it");
            let (exact, exact_storage) = run(needed);
            assert!(matches!(
                exact,
                CheckedPackageV2BudgetedReadResult::Refused(_)
            ));
            drop(exact);
            assert_eq!(exact_storage.live(), 0);
            for limit in [0, needed - 1] {
                let (short, short_storage) = run(limit);
                assert!(
                    matches!(
                        short,
                        CheckedPackageV2BudgetedReadResult::Stopped(
                            filament_exact::Stop::Physical(
                                filament_exact::PhysicalStop::WorkspaceLimit { .. }
                            )
                        )
                    ),
                    "limit {limit}: {short:?}"
                );
                drop(short);
                assert_eq!(short_storage.live(), 0);
            }
        }
    }

    /// The public reader keeps its classified diagnostic live while the
    /// result is held: the smallest allowance admits the refusal and one byte
    /// less stops at the storage bound.
    #[ix_trace_rs::trace("TC-472", "FR-038-AC-511")]
    #[test]
    fn schema_public_reader_final_diagnostic_is_admitted_or_stopped() {
        use crate::checked_package::shared::CheckedPackageReadLimits;
        use crate::checked_package::v2::monitor_plan::model_document_test_fixture as fixture;
        use crate::checked_package::v2::{CheckedPackageV2, CheckedPackageV2BudgetedReadResult};
        let mut wire = fixture::v2_all_families();
        let evidence = fixture::evidence_for(&wire);
        wire["temporal_clause_names"] = serde_json::json!([{"unknown":false}]);
        let bytes = fixture::canonical(&wire);
        let limits = CheckedPackageReadLimits {
            bytes: 1 << 30,
            nodes: 1 << 24,
            edges: 1 << 26,
            occurrences: 1 << 26,
            diagnostics: 1 << 24,
            work: u64::MAX,
        };
        let run = |storage| {
            let mut budget = test_context(storage);
            let owner = budget.storage().clone();
            let result = CheckedPackageV2::read_with_budget(&bytes, limits, &evidence, &mut budget);
            (result, owner)
        };
        let (unlimited, owner) = run(u64::MAX);
        let CheckedPackageV2BudgetedReadResult::Refused(refusal) = &unlimited else {
            panic!("classified temporal refusal")
        };
        assert_eq!(refusal.code, MalformedWire);
        assert_eq!(
            refusal.primary_path().unwrap().as_str(),
            "/temporal_clause_names/0"
        );
        assert!(owner.live() > 0);
        let needed = smallest_allowance(|limit| run(limit).0 == unlimited);
        drop(unlimited);
        assert_eq!(owner.live(), 0);
        let (exact, exact_owner) = run(needed);
        assert!(matches!(
            exact,
            CheckedPackageV2BudgetedReadResult::Refused(_)
        ));
        drop(exact);
        assert_eq!(exact_owner.live(), 0);
        let (short, short_owner) = run(needed - 1);
        assert!(
            matches!(
                short,
                CheckedPackageV2BudgetedReadResult::Stopped(filament_exact::Stop::Physical(
                    filament_exact::PhysicalStop::WorkspaceLimit { .. }
                ))
            ),
            "{short:?}"
        );
        drop(short);
        assert_eq!(short_owner.live(), 0);
    }
}
