// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Public reader checks for the first protocol validation passes.

use crate::checked_package_v2_dependency_selections::dependency_selection_inputs::dependency_selection_package;
use crate::checked_package_v2_whole_read_accounting::fspec_inputs;
use crate::support::checked_package::protocol_ports::role_port_fixture;
use crate::support::checked_package::{
    admitted_dependency, admitted_protocol_families, application_node_key, canonical, evidence_for,
    evidence_with_document, family_key, family_model_document, fixture_source, model_owner,
    node_id, owned_structural_node, protocol_named_node, protocol_role_node,
    read_with_dependencies, reassign_node_id, rebuild_source_map, refresh_identity,
    refresh_identity_projection, refusal, refusal_at_id, rename_node, resolved_fixture_id,
    select_model, selected_interface_model_node, settle, source_owner, structural_fixture_id,
    structural_id, structural_key, v2_all_families, wire_form, COMPLETE_VALUE_FEATURE,
};
use filament_contract_model::{
    CheckedNodeId, CheckedNodePathSegment, CheckedPackageEvidence, CheckedPackageReadLimits,
    CheckedPackageRefusal, CheckedPackageRefusalCause, CheckedPackageRefusalCode, CheckedPackageV2,
    CheckedPackageV2ReadResult, CheckedProtocolActivation, CheckedProtocolActivationRow,
    CheckedProtocolRefusalDetail, CheckedTerm,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};

fn read(package: &Value) -> CheckedPackageV2ReadResult {
    crate::read_and_account(
        &canonical(package),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(package),
    )
}

fn settle_after_structural_rekey(package: &mut Value) {
    // The first pass rekeys declared nodes after joining dependencies; the second
    // joins and sorts those dependencies using the new structural identities.
    settle(package);
    settle(package);
}

fn read_with_model(
    package: &Value,
    evidence: &CheckedPackageEvidence,
) -> CheckedPackageV2ReadResult {
    crate::read_and_account(
        &canonical(package),
        CheckedPackageReadLimits::bounded(),
        evidence,
    )
}

fn protocol_population_query(package: &mut Value) -> (Value, Value) {
    let object = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
        .expect("selected object type")["node_id"]
        .clone();
    let population = node_id("fixture/protocol-body/population/orders");
    let reference = node_id("fixture/protocol-body/type/order-reference");
    let set = node_id("fixture/protocol-body/type/orders-set");
    let query = node_id("fixture/protocol-body/expression/all-orders");
    let size = node_id("fixture/protocol-body/expression/orders-size");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([
            json!({
                "node_id": population, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "relation", "semantic_form": "population",
                "semantic_type": population, "dependencies": [],
                "occurrences": [{"role": "generated", "ordinal": 0}],
                "owner": {"kind": "model", "identity": "test/families",
                    "node": "ix://test/families/Orders"},
                "body": {"term": "aggregate", "members": []}
            }),
            json!({
                "node_id": reference, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "composite_type", "semantic_form": "reference",
                "semantic_type": reference, "dependencies": [object],
                "occurrences": [{"role": "type", "ordinal": 0}],
                "body": {"term": "aggregate", "members": [{"term": "reference", "target": object}]}
            }),
            json!({
                "node_id": set, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "composite_type", "semantic_form": "set",
                "semantic_type": set, "dependencies": [reference],
                "occurrences": [{"role": "type", "ordinal": 0}],
                "body": {"term": "aggregate", "members": [{"term": "reference", "target": reference}]}
            }),
            json!({
                "node_id": query, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "expression", "semantic_form": "query",
                "semantic_type": set, "dependencies": [],
                "occurrences": [{"role": "expression", "ordinal": 0}],
                "body": {"term": "application", "operator": "query",
                    "operation": {"identity": "filament.op.model.all_instances", "laws": [],
                        "mode": null, "member": {"kind": "type_argument", "declaration": object},
                        "leaves": []}, "result_type": set,
                    "arguments": [{"term": "reference", "target": population}]}
            }),
            json!({
                "node_id": size, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "expression", "semantic_form": "collection",
                "semantic_type": node_id(&family_key("a3a3")), "dependencies": [],
                "occurrences": [{"role": "expression", "ordinal": 0}],
                "body": {"term": "application", "operator": "collection",
                    "operation": {"identity": "filament.op.collection.size", "laws": [],
                        "mode": null, "member": {"kind": "type_argument", "declaration": node_id(&family_key("a3a3"))},
                        "leaves": []}, "result_type": node_id(&family_key("a3a3")),
                    "arguments": [{"term": "reference", "target": query}]}
            }),
        ]);
    settle(package);
    let mut document = family_model_document();
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": "test/families", "name": "population"},
            "construct": {"meaning": "filament.meaning.model.population/v1"}
        }));
    document["populations"] = json!([{
        "identity": "ix://test/families/Orders", "displayName": "Orders",
        "kind": {"module": "test/families", "name": "population"},
        "members": ["ix://test/families/Account"], "extent": "closed",
        "origin": {"source": {"sourceIdentity": "ix://test/families/Account",
            "path": "models/Account/populations.md", "startLine": 1, "startColumn": 1}}
    }]);
    (size, document)
}

/// Trace: FR-038-AC-291
#[trace("TC-048")]
#[test]
fn protocol_finish_reads_over_at_its_stage() {
    let mut package = v2_all_families();
    let clause = clause_position(&package);
    let finish = protocol_position(&package, "obligation");
    let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] =
        json!({"term": "reference", "target": over});
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

/// Trace: FR-038-AC-291
#[trace("TC-048")]
#[test]
fn protocol_check_refuses_over_before_scope() {
    let mut package = v2_all_families();
    let clause = clause_position(&package);
    let root = protocol_position(&package, "control");
    let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    package["semantic_graph"]["nodes"][root]["body"]["operation"]["member"]["operator"] =
        json!("check");
    package["semantic_graph"]["nodes"][root]["body"]["arguments"] = json!([
        {"term": "binding", "name": "condition", "value": {"term": "reference", "target": over}}
    ]);
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("check must refuse model-state input");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible)
    );
    assert_eq!(
        refusal.protocol_detail.as_deref(),
        Some(&CheckedProtocolRefusalDetail::ModelStateRead {
            slot: "check.condition".into()
        })
    );
}

/// Trace: FR-038-AC-291
#[trace("TC-048")]
#[test]
fn protocol_check_refuses_finish_binder_before_finish() {
    let mut package = v2_all_families();
    let root = protocol_position(&package, "control");
    let finish = protocol_position(&package, "obligation");
    let binder = package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    package["semantic_graph"]["nodes"][root]["body"]["operation"]["member"]["operator"] =
        json!("check");
    package["semantic_graph"]["nodes"][root]["body"]["arguments"] = json!([
        {"term": "binding", "name": "condition", "value": {"term": "reference", "target": binder}}
    ]);
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("check must refuse a finish binder before finish");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::BinderScope { stage, read, .. })
        if stage.as_ref() == "run" && read.as_ref() == "stage"));
}

/// Trace: FR-038-AC-291
#[trace("TC-048")]
#[test]
fn await_event_binder_is_readable_on_then_but_not_timeout() {
    let (mut package, children) = protocol_holder_case("await");
    let event = children[0];
    let then = children[1];
    let timeout = children[2];
    let binder = package["semantic_graph"]["nodes"][event]["body"]["arguments"][2]["value"]
        ["target"]
        .clone();
    let check_body = json!([
        {"term": "binding", "name": "condition", "value": {"term": "reference", "target": binder}}
    ]);
    package["semantic_graph"]["nodes"][then]["body"]["operation"]["member"]["operator"] =
        json!("check");
    package["semantic_graph"]["nodes"][then]["body"]["arguments"] = check_body.clone();
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    package["semantic_graph"]["nodes"][then]["body"]["operation"]["member"]["operator"] =
        json!("sequence");
    package["semantic_graph"]["nodes"][then]["body"]["arguments"] = json!([
        {"term": "binding", "name": "children", "value": {"term": "aggregate", "members": []}}
    ]);
    package["semantic_graph"]["nodes"][timeout]["body"]["operation"]["member"]["operator"] =
        json!("check");
    package["semantic_graph"]["nodes"][timeout]["body"]["arguments"] = check_body;
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("timeout must not read the matched event binder");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::BinderScope { stage, read, .. })
        if stage.as_ref() == "run" && read.as_ref() == "stage"));
}

/// Trace: FR-038-AC-291
#[trace("TC-048")]
#[test]
fn sequence_successor_and_finish_read_predecessor_binders() {
    let (mut package, effect, _) = package_with_admitted_effect();
    let attempt_binder = package["semantic_graph"]["nodes"][effect - 1]["body"]["arguments"][4]
        ["value"]["target"]
        .clone();
    let effect_binder = package["semantic_graph"]["nodes"][effect]["body"]["arguments"][1]["value"]
        ["target"]
        .clone();
    package["semantic_graph"]["nodes"][effect]["body"]["arguments"][3]["value"] =
        json!({"term": "reference", "target": attempt_binder});
    let finish = protocol_position(&package, "obligation");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] =
        json!({"term": "reference", "target": effect_binder});
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

pub(super) fn decision_fact_fixture() -> (Value, usize, usize, usize) {
    let (mut package, effect, _) = package_with_admitted_effect();
    let root = protocol_position(&package, "control");
    let attempt = effect - 1;
    let old_binder = package["semantic_graph"]["nodes"][attempt]["body"]["arguments"][4]["value"]
        ["target"]
        .clone();
    let record_body = json!({"term": "aggregate", "members": [
        {"term": "binding", "name": "ok", "value": {"term": "reference",
            "target": node_id(&family_key("aaaa"))}}
    ]});
    let record_key = "fixture/protocol-body/structural_key/241".to_owned();
    let mut record = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "composite_type")
        .expect("composite type")
        .clone();
    record["node_id"] = node_id(&record_key);
    record["semantic_form"] = json!("record");
    record["semantic_type"] = node_id(&record_key);
    record["body"] = record_body;
    record["dependencies"] = json!([node_id(&family_key("aaaa"))]);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(record);
    let binder_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == old_binder)
        .expect("attempt binder");
    package["semantic_graph"]["nodes"][binder_position]["semantic_type"] = node_id(&record_key);
    let binder_key = "fixture/protocol-body/structural_key/266".to_owned();
    rename_node(
        &mut package,
        old_binder["path"][0].as_str().expect("old binder key"),
        &binder_key,
    );
    let binder = node_id(&binder_key);
    let effect_binder = package["semantic_graph"]["nodes"][effect]["body"]["arguments"][1]["value"]
        ["target"]
        .clone();
    let role = package["semantic_graph"]["nodes"][attempt]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let existing = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "expression" && node["semantic_form"] == "reference")
        .expect("reference expression")
        .clone();
    let field_body = json!({
        "term": "application", "operator": "query",
        "operation": {"identity": "filament.op.record.project", "laws": [], "mode": null,
            "member": {"kind": "field", "declaration": node_id(&record_key),
                "name": "ok"}, "leaves": []},
        "result_type": node_id(&family_key("aaaa")),
        "arguments": [{"term": "reference", "target": binder}],
    });
    let mut field = existing;
    field["semantic_form"] = json!("query");
    field["body"] = field_body;
    field["node_id"] = node_id("fixture/protocol-body/application_node_key/297");
    let field_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(field);
    let field_target = package["semantic_graph"]["nodes"][field_position]["node_id"].clone();
    let child_body = package["semantic_graph"]["nodes"][root]["body"].clone();
    let mut children = Vec::new();
    for name in ["Left", "Right"] {
        let mut body = child_body.clone();
        body["arguments"][0]["value"]["members"] = json!([]);
        let child = protocol_named_node(
            "control",
            &["Example", "OrderFlow", "run", "Main", "Decision", name],
            body,
            &[],
        );
        children.push(child["node_id"].clone());
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(child);
    }
    let mut choice_body = package["semantic_graph"]["nodes"][root]["body"].clone();
    choice_body["operation"]["member"]["operator"] = json!("choice");
    choice_body["arguments"] = json!([
        {"term": "binding", "name": "owner", "value": {"term": "reference", "target": role}},
        {"term": "binding", "name": "visible", "value": {"term": "aggregate", "members": [
            {"term": "reference", "target": field_target}
        ]}},
        {"term": "binding", "name": "cases", "value": {"term": "aggregate", "members": [
            {"term": "aggregate", "members": [
                {"term": "binding", "name": "label", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "Left"}},
                {"term": "binding", "name": "guard", "value": {"term": "reference", "target": field_target}},
                {"term": "binding", "name": "body", "value": {"term": "reference", "target": children[0]}}
            ]},
            {"term": "aggregate", "members": [
                {"term": "binding", "name": "label", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "Right"}},
                {"term": "binding", "name": "guard", "value": {"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}},
                {"term": "binding", "name": "body", "value": {"term": "reference", "target": children[1]}}
            ]}
        ]}}
    ]);
    let choice = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "Decision"],
        choice_body,
        &[],
    );
    let decision = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    let choice_target = choice["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(choice);
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["members"]
        .as_array_mut()
        .expect("root children")
        .push(json!({"term": "reference", "target": choice_target}));
    settle(&mut package);
    let effect_binder_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == effect_binder)
        .expect("effect binder");
    crate::checked_package_v2_frame_entries::add_local_state_operation_contract_records(
        &mut package,
    );
    (package, decision, field_position, effect_binder_position)
}

fn decision_slot_read_at(
    package: &mut Value,
    decision: usize,
    operator: &str,
    slot: &str,
    target: &Value,
) {
    let mut read_target = target.clone();
    if slot == "visible" {
        let is_expression = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["node_id"] == *target)
            .is_some_and(|node| node["node_tag"] == "expression");
        if !is_expression {
            let mut expression = package["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .find(|node| {
                    node["node_tag"] == "expression" && node["semantic_form"] == "reference"
                })
                .expect("reference expression")
                .clone();
            expression["body"] = json!({"term": "reference", "target": target});
            expression["node_id"] = node_id(&format!(
                "fixture/protocol-body/decision-read/{}",
                package["semantic_graph"]["nodes"]
                    .as_array()
                    .expect("nodes")
                    .len()
            ));
            expression["dependencies"] = json!([target]);
            read_target = expression["node_id"].clone();
            package["semantic_graph"]["nodes"]
                .as_array_mut()
                .expect("nodes")
                .push(expression);
        }
        let read = json!({"term": "reference", "target": read_target});
        package["semantic_graph"]["nodes"][decision]["body"]["arguments"][1]["value"]["members"] =
            json!([read]);
    } else if operator == "choice" {
        let read = json!({"term": "reference", "target": read_target});
        package["semantic_graph"]["nodes"][decision]["body"]["arguments"][2]["value"]["members"]
            [0]["members"][1]["value"] = read;
    } else {
        let read = json!({"term": "reference", "target": read_target});
        package["semantic_graph"]["nodes"][decision]["body"]["arguments"][4]["value"] = read;
    }
    settle(package);
}

fn decision_slot_read(package: &mut Value, operator: &str, slot: &str, target: &Value) {
    let decision = holder_position(package);
    decision_slot_read_at(package, decision, operator, slot, target);
}

fn decision_conjunction(package: &mut Value, left: &Value, right: &Value) -> Value {
    let mut expression = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "expression" && node["semantic_form"] == "reference")
        .expect("reference expression")
        .clone();
    expression["semantic_form"] = json!("binary");
    expression["body"] = json!({
        "term": "application", "operator": "binary",
        "operation": {"identity": "filament.op.boolean.and", "laws": [], "mode": null,
            "member": null, "leaves": []},
        "result_type": node_id(&family_key("aaaa")),
        "arguments": [
            {"term": "reference", "target": left},
            {"term": "reference", "target": right},
        ],
    });
    expression["node_id"] = node_id("fixture/protocol-body/application_node_key/455");
    let mut dependencies = vec![left.clone(), right.clone()];
    dependencies.sort_by_key(checked_node_id);
    expression["dependencies"] = json!(dependencies);
    let target = expression["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(expression);
    target
}

fn bare_record_expression(package: &mut Value, binder: &Value) -> Value {
    let binder_position = node_position_for_key(package, binder);
    let record_type = package["semantic_graph"]["nodes"][binder_position]["semantic_type"].clone();
    let mut expression = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "expression" && node["semantic_form"] == "reference")
        .expect("reference expression")
        .clone();
    expression["semantic_type"] = record_type.clone();
    expression["body"] = json!({"term": "reference", "target": binder});
    expression["node_id"] = node_id("fixture/protocol-body/structural_key/484");
    expression["dependencies"] = json!([binder]);
    let key = expression["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(expression);
    key
}

fn boolean_rooted_bare_record_read(package: &mut Value, binder: &Value) -> (Value, Value) {
    let boolean = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["node_tag"] == "expression"
                && node["semantic_form"] == "reference"
                && node["semantic_type"] == node_id(&family_key("aaaa"))
        })
        .expect("Boolean reference expression")["node_id"]
        .clone();
    let bare = bare_record_expression(package, binder);
    let root = decision_conjunction(package, &bare, &boolean);
    (root, bare)
}

fn assert_protocol_refusal_at(refusal: &CheckedPackageRefusal, package: &Value, position: usize) {
    let expected_path = format!("/semantic_graph/nodes/{position}");
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(expected_path.as_str())
    );
    let expected_locus = checked_node_id(&package["semantic_graph"]["nodes"][position]["node_id"]);
    assert_eq!(refusal.locus.as_ref(), Some(&expected_locus));
}

fn node_position_for_key(package: &Value, key: &Value) -> usize {
    package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == *key)
        .expect("fixture node key")
}

fn checked_node_id(key: &Value) -> CheckedNodeId {
    serde_json::from_value(key.clone()).expect("fixture node id")
}

/// Trace: FR-038-AC-291, FR-038-AC-292
#[trace("TC-048")]
#[test]
fn decision_slots_bar_over_and_finish_before_fact_eligibility() {
    for operator in ["choice", "repeat"] {
        for slot in ["visible", "guard"] {
            let (package, _) = protocol_holder_case(operator);
            assert!(
                matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
                "baseline {operator} must admit"
            );
            let clause = clause_position(&package);
            let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
                ["target"]
                .clone();
            let finish = protocol_position(&package, "obligation");
            let binder = package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]
                ["value"]["target"]
                .clone();

            let mut model_state = package.clone();
            decision_slot_read(&mut model_state, operator, slot, &over);
            let CheckedPackageV2ReadResult::Refused(refusal) = read(&model_state) else {
                panic!("{operator} {slot} must refuse model state");
            };
            assert_eq!(
                refusal.code,
                CheckedPackageRefusalCode::IllTyped,
                "{operator} {slot}"
            );
            assert_eq!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::OperatorIneligible)
            );
            assert_protocol_refusal_at(
                &refusal,
                &model_state,
                node_position_for_key(&model_state, &over),
            );
            let expected_slot = if slot == "visible" {
                "visible"
            } else if operator == "choice" {
                "choice.guard"
            } else {
                "repeat.guard"
            };
            assert_eq!(
                refusal.protocol_detail.as_deref(),
                Some(&CheckedProtocolRefusalDetail::ModelStateRead {
                    slot: expected_slot.into()
                })
            );

            let mut out_of_scope = package;
            decision_slot_read(&mut out_of_scope, operator, slot, &binder);
            let CheckedPackageV2ReadResult::Refused(refusal) = read(&out_of_scope) else {
                panic!("{operator} {slot} must refuse the finish binder");
            };
            assert_eq!(
                refusal.code,
                CheckedPackageRefusalCode::MissingDeclaration,
                "{operator} {slot}"
            );
            assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
            assert_protocol_refusal_at(&refusal, &out_of_scope, holder_position(&out_of_scope));
            let clause = clause_position(&out_of_scope);
            let expected_owner =
                checked_node_id(&out_of_scope["semantic_graph"]["nodes"][clause]["node_id"]);
            assert!(matches!(refusal.protocol_detail.as_deref(),
                Some(CheckedProtocolRefusalDetail::BinderScope { stage, read, owner, .. })
                if stage.as_ref() == "run" && read.as_ref() == "stage"
                    && owner == &expected_owner));
        }
    }
}

/// Trace: FR-038-AC-292
#[trace("TC-048")]
#[test]
fn decision_guards_report_model_state_before_out_of_scope_finish() {
    for operator in ["choice", "repeat"] {
        let (mut package, _) = protocol_holder_case(operator);
        let clause = clause_position(&package);
        let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
            ["target"]
            .clone();
        let finish = protocol_position(&package, "obligation");
        let binder = package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]
            ["target"]
            .clone();
        let both = decision_conjunction(&mut package, &over, &binder);
        decision_slot_read(&mut package, operator, "guard", &both);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
            panic!("{operator} guard must refuse model state first");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible)
        );
        assert_protocol_refusal_at(&refusal, &package, node_position_for_key(&package, &over));
        let expected_slot = if operator == "choice" {
            "choice.guard"
        } else {
            "repeat.guard"
        };
        assert_eq!(
            refusal.protocol_detail.as_deref(),
            Some(&CheckedProtocolRefusalDetail::ModelStateRead {
                slot: expected_slot.into()
            })
        );
    }
}

/// Trace: FR-038-AC-292
#[trace("TC-048")]
#[test]
fn compensation_template_binders_are_foreign_in_each_decision_slot() {
    for operator in ["choice", "repeat"] {
        let (mut package, _, compensation) = package_with_admitted_compensation();
        let (holder_package, _) = protocol_holder_case(operator);
        let holder = holder_position(&holder_package);
        let holder_key = holder_package["semantic_graph"]["nodes"][holder]["node_id"].clone();
        let holder_nodes = holder_package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .filter(|node| {
                node["declaration"]["qualified_name"]
                    .as_array()
                    .is_some_and(|path| path.len() >= 5 && path[4] == "Holder")
            })
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(holder_nodes.len(), 3, "holder and its two children");
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .extend(holder_nodes);
        let root = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| {
                node["declaration"]["qualified_name"]
                    == json!(["Example", "OrderFlow", "run", "Main"])
            })
            .expect("root sequence");
        package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["members"]
            .as_array_mut()
            .expect("children")
            .push(json!({"term": "reference", "target": holder_key}));
        settle(&mut package);
        assert!(
            matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
            "{operator} with compensation must admit: {:?}",
            read(&package)
        );

        let binder = package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][5]
            ["value"]["members"][0]["members"][0]["value"]["target"]
            .clone();
        for slot in ["visible", "guard"] {
            let mut case = package.clone();
            decision_slot_read(&mut case, operator, slot, &binder);
            let CheckedPackageV2ReadResult::Refused(refusal) = read(&case) else {
                panic!("{operator} {slot} must refuse the template binder");
            };
            assert_eq!(
                refusal.code,
                CheckedPackageRefusalCode::MissingDeclaration,
                "{operator} {slot}"
            );
            assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
            assert_protocol_refusal_at(&refusal, &case, holder_position(&case));
            let clause = clause_position(&case);
            let expected_owner =
                checked_node_id(&case["semantic_graph"]["nodes"][clause]["node_id"]);
            assert!(matches!(refusal.protocol_detail.as_deref(),
                Some(CheckedProtocolRefusalDetail::BinderScope { stage, read, owner, .. })
                if stage.as_ref() == "run" && read.as_ref() == "foreign"
                    && owner == &expected_owner));
        }
    }
}

fn activation_record_field_fixture() -> (Value, Value, Value) {
    let (mut package, _) = protocol_holder_case("choice");
    let clause = clause_position(&package);
    let record_body = json!({"term": "aggregate", "members": [
        {"term": "binding", "name": "ready", "value": {"term": "reference",
            "target": node_id(&family_key("aaaa"))}}
    ]});
    let record_key = "fixture/protocol-body/structural_key/733".to_owned();
    let mut record = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "composite_type")
        .expect("composite type")
        .clone();
    record["node_id"] = node_id(&record_key);
    record["semantic_form"] = json!("record");
    record["semantic_type"] = node_id(&record_key);
    record["body"] = record_body;
    record["dependencies"] = json!([node_id(&family_key("aaaa"))]);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(record);

    let trigger = clause_parameter(&mut package, "opened", "1");
    let trigger_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == trigger)
        .expect("trigger");
    package["semantic_graph"]["nodes"][trigger_position]["semantic_type"] = node_id(&record_key);
    let trigger_key = "fixture/protocol-body/structural_key/760".to_owned();
    package["semantic_graph"]["nodes"][trigger_position]["node_id"] = node_id(&trigger_key);
    let trigger = node_id(&trigger_key);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][1]["value"]["members"] = json!([
        {"term": "binding", "name": "kind", "value": {"term": "literal",
            "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "each"}},
        {"term": "binding", "name": "trigger", "value": {"term": "reference",
            "target": trigger}},
    ]);
    relevel_finish_binder(&mut package, 2);

    let mut field = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "expression" && node["semantic_form"] == "reference")
        .expect("reference expression")
        .clone();
    field["semantic_form"] = json!("query");
    field["semantic_type"] = node_id(&family_key("aaaa"));
    field["body"] = json!({
        "term": "application", "operator": "query",
        "operation": {"identity": "filament.op.record.project", "laws": [], "mode": null,
            "member": {"kind": "field", "declaration": node_id(&record_key),
                "name": "ready"}, "leaves": []},
        "result_type": node_id(&family_key("aaaa")),
        "arguments": [{"term": "reference", "target": trigger}],
    });
    field["node_id"] = node_id("fixture/protocol-body/application_node_key/788");
    field["dependencies"] = json!([trigger]);
    let field_key = field["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(field);
    settle(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "activation fixture must admit before decision read: {:?}",
        read(&package)
    );

    (package, trigger, field_key)
}

fn record_capture_fixture() -> (Value, Value, Value) {
    let (mut package, trigger, trigger_field) = activation_record_field_fixture();
    let record = package["semantic_graph"]["nodes"][node_position_for_key(&package, &trigger)]
        ["semantic_type"]
        .clone();
    let capture = clause_parameter(&mut package, "snapshot", "2");
    let position = node_position_for_key(&package, &capture);
    package["semantic_graph"]["nodes"][position]["semantic_type"] = record.clone();
    let key = "fixture/protocol-body/structural_key/819".to_owned();
    rename_node(
        &mut package,
        capture["path"][0].as_str().expect("capture key"),
        &key,
    );
    let capture = node_id(&key);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"] = json!([{"term": "aggregate", "members": [
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": capture}},
        {"term": "binding", "name": "initializer", "value": {"term": "reference", "target": trigger}}
    ]}]);
    relevel_finish_binder(&mut package, 3);
    let mut field =
        package["semantic_graph"]["nodes"][node_position_for_key(&package, &trigger_field)].clone();
    field["body"]["arguments"][0]["target"] = capture.clone();
    field["node_id"] = node_id("fixture/protocol-body/application_node_key/835");
    field["dependencies"] = json!([capture]);
    let field_key = field["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(field);
    settle(&mut package);
    (package, capture, field_key)
}

fn activation_with_sent_field_fixture() -> (Value, usize, Value, Value) {
    let (mut package, decision, field, got, sent) = receive_fact_fixture();
    let record = package["semantic_graph"]["nodes"][node_position_for_key(&package, &sent)]
        ["semantic_type"]
        .clone();
    let opened = clause_parameter(&mut package, "opened", "1");
    let opened_position = node_position_for_key(&package, &opened);
    package["semantic_graph"]["nodes"][opened_position]["semantic_type"] = record.clone();
    let opened_key = "fixture/protocol-body/structural_key/860".to_owned();
    rename_node(
        &mut package,
        opened["path"][0].as_str().expect("opened key"),
        &opened_key,
    );
    let opened = node_id(&opened_key);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][1]["value"]["members"] = json!([
        {"term": "binding", "name": "kind", "value": {"term": "literal",
            "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "each"}},
        {"term": "binding", "name": "trigger", "value": {"term": "reference", "target": opened}},
    ]);
    rename_parameter_level(&mut package, &sent, 2);
    rename_parameter_level(&mut package, &got, 3);
    let finish = protocol_position(&package, "obligation");
    let finish_binder = package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    rename_parameter_level(&mut package, &finish_binder, 4);
    let send = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "protocol"
                && node["semantic_form"] == "control"
                && node["body"]["operation"]["member"]["operator"] == "send"
        })
        .expect("send control");
    let sent =
        package["semantic_graph"]["nodes"][send]["body"]["arguments"][1]["value"]["target"].clone();
    let mut sent_field = package["semantic_graph"]["nodes"][field].clone();
    sent_field["body"]["arguments"][0]["target"] = sent.clone();
    sent_field["node_id"] = node_id(&application_node_key(
        "expression",
        "query",
        &family_key("aaaa"),
        &sent_field["body"],
    ));
    sent_field["dependencies"] = json!([sent]);
    let sent_field_key = sent_field["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(sent_field);
    settle(&mut package);
    (package, decision, opened, sent_field_key)
}

fn rename_parameter_level(package: &mut Value, old: &Value, level: usize) {
    let position = node_position_for_key(package, old);
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["body"]["members"][1]["value"]["value"] = json!(level.to_string());
    let key = format!(
        "fixture/protocol-body/parameter-level/{}/{}",
        old["path"][0].as_str().expect("old parameter key"),
        level
    );
    rename_node(
        package,
        old["path"][0].as_str().expect("old parameter key"),
        &key,
    );
}

fn decision_package_for_operator_at(package: &Value, decision: usize, operator: &str) -> Value {
    let mut decision_package = package.clone();
    if operator == "repeat" {
        let cases = &decision_package["semantic_graph"]["nodes"][decision]["body"]["arguments"][2]
            ["value"]["members"];
        let body = cases[0]["members"][2]["value"].clone();
        let exhausted = cases[1]["members"][2]["value"].clone();
        let body_position = decision_package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["node_id"] == body["target"])
            .expect("body");
        decision_package["semantic_graph"]["nodes"][body_position]["body"]["operation"]["member"]
            ["operator"] = json!("fence");
        decision_package["semantic_graph"]["nodes"][body_position]["body"]["arguments"] = json!([{"term": "binding", "name": "ordering", "value": {"term": "literal",
                    "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "seq_cst"}}]);
        let role = decision_package["semantic_graph"]["nodes"][decision]["body"]["arguments"][0]
            ["value"]
            .clone();
        let decision_body = &mut decision_package["semantic_graph"]["nodes"][decision]["body"];
        decision_body["operation"]["member"]["operator"] = json!("repeat");
        decision_body["arguments"] = json!([
            {"term": "binding", "name": "owner", "value": role},
            {"term": "binding", "name": "visible", "value": {"term": "aggregate", "members": []}},
            {"term": "binding", "name": "maximum", "value": {"term": "aggregate", "members": [
                {"term": "literal", "type": node_id(&family_key("a3a3")),
                    "value_kind": "integer", "value": "1"}]}},
            {"term": "binding", "name": "proof", "value": {"term": "aggregate", "members": []}},
            {"term": "binding", "name": "guard", "value": {"term": "literal",
                "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}},
            {"term": "binding", "name": "body", "value": body},
            {"term": "binding", "name": "exhausted", "value": {"term": "aggregate",
                "members": [exhausted]}},
        ]);
        settle(&mut decision_package);
        assert!(
            matches!(
                read(&decision_package),
                CheckedPackageV2ReadResult::Admitted(_)
            ),
            "repeat fixture must admit: {:?}",
            read(&decision_package)
        );
    }
    decision_package
}

fn decision_package_for_operator(package: &Value, operator: &str) -> Value {
    decision_package_for_operator_at(package, holder_position(package), operator)
}

/// Trace: FR-038-AC-292
#[trace("TC-048")]
#[test]
fn activation_record_field_is_ineligible_in_each_decision_slot() {
    let (package, trigger, field_key) = activation_record_field_fixture();
    for operator in ["choice", "repeat"] {
        let decision_package = decision_package_for_operator(&package, operator);
        for slot in ["visible", "guard"] {
            let mut case = decision_package.clone();
            decision_slot_read(&mut case, operator, slot, &field_key);
            let CheckedPackageV2ReadResult::Refused(refusal) = read(&case) else {
                panic!("{operator} {slot} must reject an activation record fact");
            };
            assert_eq!(refusal.code, CheckedPackageRefusalCode::WrongSnapshot);
            assert_eq!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::WrongObservation)
            );
            assert_protocol_refusal_at(&refusal, &case, node_position_for_key(&case, &field_key));
            let decision = holder_position(&case);
            let expected_owner = checked_node_id(
                &case["semantic_graph"]["nodes"][decision]["body"]["arguments"][0]["value"]
                    ["target"],
            );
            let expected_field = checked_node_id(&field_key);
            let expected_binder = checked_node_id(&trigger);
            assert!(matches!(refusal.protocol_detail.as_deref(),
                Some(CheckedProtocolRefusalDetail::DecisionFact { node, owner, reason, read })
                if node == &expected_field && owner == &expected_owner
                    && read.binder == expected_binder
                    && reason.as_ref() == "ineligible-kind" && read.field.as_ref() == "ready"));
        }
        let finish = protocol_position(&decision_package, "obligation");
        let finish_binder = decision_package["semantic_graph"]["nodes"][finish]["body"]
            ["arguments"][0]["value"]["target"]
            .clone();
        let mut paired = decision_package;
        let both = decision_conjunction(&mut paired, &finish_binder, &field_key);
        decision_slot_read(&mut paired, operator, "guard", &both);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&paired) else {
            panic!("{operator} guard must reject an unavailable finish before activation fact");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
        assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
        assert_protocol_refusal_at(&refusal, &paired, holder_position(&paired));
        let clause = clause_position(&paired);
        let expected_owner = checked_node_id(&paired["semantic_graph"]["nodes"][clause]["node_id"]);
        assert!(matches!(refusal.protocol_detail.as_deref(),
            Some(CheckedProtocolRefusalDetail::BinderScope { stage, read, owner, .. })
            if stage.as_ref() == "run" && read.as_ref() == "stage"
                && owner == &expected_owner));
    }
}

/// Trace: FR-038-AC-292
#[trace("TC-048")]
#[test]
fn bare_activation_record_read_refuses_in_each_decision_slot() {
    let (package, trigger, _field_key) = activation_record_field_fixture();
    for operator in ["choice", "repeat"] {
        let decision_package = decision_package_for_operator(&package, operator);
        for slot in ["visible", "guard"] {
            let mut case = decision_package.clone();
            let (root, bare) = boolean_rooted_bare_record_read(&mut case, &trigger);
            decision_slot_read(&mut case, operator, slot, &root);
            let CheckedPackageV2ReadResult::Refused(refusal) = read(&case) else {
                panic!("{operator} {slot} must reject bare activation read");
            };
            assert_eq!(
                refusal.code,
                CheckedPackageRefusalCode::IllTyped,
                "{operator} {slot}"
            );
            assert_eq!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::OperatorIneligible)
            );
            assert_protocol_refusal_at(&refusal, &case, node_position_for_key(&case, &bare));
            let expected_slot = if slot == "visible" {
                "visible"
            } else if operator == "choice" {
                "choice.guard"
            } else {
                "repeat.guard"
            };
            assert_eq!(
                refusal.protocol_detail.as_deref(),
                Some(&CheckedProtocolRefusalDetail::ModelStateRead {
                    slot: expected_slot.into()
                })
            );
        }
    }
}

/// Trace: FR-038-AC-292
#[trace("TC-048")]
#[test]
fn bare_activation_precedes_sent_field_in_either_guard_operand_order() {
    let (package, decision, opened, sent_field) = activation_with_sent_field_fixture();
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "mixed fixture must admit before decision read: {:?}",
        read(&package)
    );
    for operator in ["choice", "repeat"] {
        let decision_package = decision_package_for_operator_at(&package, decision, operator);
        for reverse in [false, true] {
            let mut case = decision_package.clone();
            let bare = bare_record_expression(&mut case, &opened);
            let root = if reverse {
                decision_conjunction(&mut case, &sent_field, &bare)
            } else {
                decision_conjunction(&mut case, &bare, &sent_field)
            };
            decision_slot_read_at(&mut case, decision, operator, "guard", &root);
            let CheckedPackageV2ReadResult::Refused(refusal) = read(&case) else {
                panic!("{operator} guard must reject bare opened before sent field");
            };
            assert_eq!(
                refusal.code,
                CheckedPackageRefusalCode::IllTyped,
                "reverse={reverse}"
            );
            assert_eq!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::OperatorIneligible)
            );
            assert_protocol_refusal_at(&refusal, &case, node_position_for_key(&case, &bare));
            assert_eq!(
                refusal.protocol_detail.as_deref(),
                Some(&CheckedProtocolRefusalDetail::ModelStateRead {
                    slot: (if operator == "choice" {
                        "choice.guard"
                    } else {
                        "repeat.guard"
                    })
                    .into()
                })
            );
        }
    }
}

/// Trace: FR-038-AC-292
#[trace("TC-048")]
#[test]
fn bare_receive_record_read_refuses_in_each_decision_slot() {
    let (package, decision, _field, got, _sent) = receive_fact_fixture();
    for operator in ["choice", "repeat"] {
        let decision_package = decision_package_for_operator_at(&package, decision, operator);
        for slot in ["visible", "guard"] {
            let mut case = decision_package.clone();
            let (root, bare) = boolean_rooted_bare_record_read(&mut case, &got);
            decision_slot_read_at(&mut case, decision, operator, slot, &root);
            let CheckedPackageV2ReadResult::Refused(refusal) = read(&case) else {
                panic!("{operator} {slot} must reject bare receive read");
            };
            assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
            assert_eq!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::OperatorIneligible)
            );
            assert_protocol_refusal_at(&refusal, &case, node_position_for_key(&case, &bare));
            let expected_slot = if slot == "visible" {
                "visible"
            } else if operator == "choice" {
                "choice.guard"
            } else {
                "repeat.guard"
            };
            assert_eq!(
                refusal.protocol_detail.as_deref(),
                Some(&CheckedProtocolRefusalDetail::ModelStateRead {
                    slot: expected_slot.into()
                })
            );
        }
    }
}

/// Trace: FR-038-AC-292
#[trace("TC-048")]
#[test]
fn bare_record_capture_refuses_while_its_field_and_scalar_capture_admit() {
    let (record_package, capture, field) = record_capture_fixture();
    assert!(
        matches!(
            read(&record_package),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "record capture fixture must admit: {:?}",
        read(&record_package)
    );
    let (mut scalar_package, _) = protocol_holder_case("choice");
    let scalar = clause_parameter(&mut scalar_package, "captured_flag", "1");
    let clause = clause_position(&scalar_package);
    scalar_package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"] = json!([{"term": "aggregate", "members": [
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": scalar}},
        {"term": "binding", "name": "initializer", "value": {"term": "literal",
            "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}}
    ]}]);
    relevel_finish_binder(&mut scalar_package, 2);
    settle(&mut scalar_package);
    assert!(
        matches!(
            read(&scalar_package),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "scalar capture fixture must admit: {:?}",
        read(&scalar_package)
    );

    for operator in ["choice", "repeat"] {
        let record_decision = decision_package_for_operator(&record_package, operator);
        let scalar_decision = decision_package_for_operator(&scalar_package, operator);
        for slot in ["visible", "guard"] {
            let mut case = record_decision.clone();
            let (root, bare) = boolean_rooted_bare_record_read(&mut case, &capture);
            decision_slot_read(&mut case, operator, slot, &root);
            let CheckedPackageV2ReadResult::Refused(refusal) = read(&case) else {
                panic!("{operator} {slot} must reject bare record capture");
            };
            assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
            assert_eq!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::OperatorIneligible)
            );
            assert_protocol_refusal_at(&refusal, &case, node_position_for_key(&case, &bare));
            let expected_slot = if slot == "visible" {
                "visible"
            } else if operator == "choice" {
                "choice.guard"
            } else {
                "repeat.guard"
            };
            assert_eq!(
                refusal.protocol_detail.as_deref(),
                Some(&CheckedProtocolRefusalDetail::ModelStateRead {
                    slot: expected_slot.into()
                })
            );

            let mut field_case = record_decision.clone();
            decision_slot_read(&mut field_case, operator, slot, &field);
            assert!(
                matches!(read(&field_case), CheckedPackageV2ReadResult::Admitted(_)),
                "{operator} {slot} field of protocol capture must admit: {:?}",
                read(&field_case)
            );
            let mut scalar_case = scalar_decision.clone();
            decision_slot_read(&mut scalar_case, operator, slot, &scalar);
            assert!(
                matches!(read(&scalar_case), CheckedPackageV2ReadResult::Admitted(_)),
                "{operator} {slot} scalar capture must admit: {:?}",
                read(&scalar_case)
            );
        }
    }
}

/// Trace: FR-038-AC-292
#[trace("TC-048")]
#[test]
fn decision_fact_requires_individual_visible_entry_and_eligible_binder() {
    let (package, decision, field, effect_binder) = decision_fact_fixture();
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let mut unlisted = package.clone();
    unlisted["semantic_graph"]["nodes"][decision]["body"]["arguments"][1]["value"]["members"] =
        json!([]);
    settle(&mut unlisted);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&unlisted) else {
        panic!("unlisted decision fact must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::WrongSnapshot);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::WrongObservation)
    );
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::DecisionFact { reason, read, .. })
        if reason.as_ref() == "unlisted" && read.field.as_ref() == "ok"));

    let mut ineligible = package;
    ineligible["semantic_graph"]["nodes"][field]["body"]["arguments"][0]["target"] =
        ineligible["semantic_graph"]["nodes"][effect_binder]["node_id"].clone();
    settle(&mut ineligible);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&ineligible) else {
        panic!("effect binder is ineligible at a decision");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::WrongSnapshot);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::WrongObservation)
    );
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::DecisionFact { reason, read, .. })
        if reason.as_ref() == "ineligible-kind" && read.field.as_ref() == "ok"));
}

/// Trace: FR-038-AC-292
#[trace("TC-048")]
#[test]
fn decision_fact_other_role_and_composite_entry_do_not_grant_observation() {
    let (package, decision, field, _) = decision_fact_fixture();
    let mut other_role = package.clone();
    let role_body = other_role["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == "role")
        .expect("role")["body"]
        .clone();
    let other = protocol_named_node(
        "role",
        &["Example", "OrderFlow", "role", "Other"],
        role_body,
        &[],
    );
    let other_target = other["node_id"].clone();
    other_role["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(other);
    let clause = clause_position(&other_role);
    let roles = other_role["semantic_graph"]["nodes"][clause]["body"]["arguments"][3]["value"]
        ["members"]
        .as_array_mut()
        .expect("roles");
    roles.push(json!({"term": "reference", "target": other_target}));
    roles.sort_by(|left, right| {
        checked_node_id(&left["target"]).cmp(&checked_node_id(&right["target"]))
    });
    other_role["semantic_graph"]["nodes"][decision]["body"]["arguments"][0]["value"] =
        json!({"term": "reference", "target": other_target});
    settle(&mut other_role);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&other_role) else {
        panic!("another role cannot read the attempt's fact");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::WrongSnapshot);
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::DecisionFact { reason, .. })
        if reason.as_ref() == "other-role"));

    let mut composite = package;
    let mut entry = composite["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "expression" && node["semantic_form"] == "reference")
        .expect("reference expression")
        .clone();
    let field_target = composite["semantic_graph"]["nodes"][field]["node_id"].clone();
    entry["semantic_form"] = json!("binary");
    entry["body"] = json!({
        "term": "application", "operator": "binary",
        "operation": {"identity": "filament.op.boolean.and", "laws": [], "mode": null,
            "member": null, "leaves": []},
        "result_type": node_id(&family_key("aaaa")),
        "arguments": [
            {"term": "reference", "target": field_target},
            {"term": "literal", "type": node_id(&family_key("aaaa")),
                "value_kind": "boolean", "value": true}
        ]
    });
    entry["node_id"] = node_id("fixture/protocol-body/application_node_key/1355");
    entry["dependencies"] = json!([field_target]);
    let entry_target = entry["node_id"].clone();
    composite["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(entry);
    composite["semantic_graph"]["nodes"][decision]["body"]["arguments"][1]["value"]["members"] =
        json!([{"term": "reference", "target": entry_target}]);
    settle(&mut composite);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&composite) else {
        panic!("listing a containing entry does not list its field operand");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::WrongSnapshot);
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::DecisionFact { reason, .. })
        if reason.as_ref() == "unlisted"));
}

/// Trace: FR-038-AC-292
#[trace("TC-048")]
#[test]
fn nested_projection_exposes_its_unlisted_inner_fact() {
    let (mut package, decision, field, _) = decision_fact_fixture();
    let record = package["semantic_graph"]["nodes"][field]["body"]["operation"]["member"]
        ["declaration"]
        .clone();
    let binder =
        package["semantic_graph"]["nodes"][field]["body"]["arguments"][0]["target"].clone();
    let mut outer_record = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_id"] == record)
        .expect("record")
        .clone();
    outer_record["body"] = json!({"term": "aggregate", "members": [
        {"term": "binding", "name": "inner", "value": {"term": "reference", "target": record}}
    ]});
    let outer_key = "fixture/protocol-body/structural_key/1399".to_owned();
    outer_record["node_id"] = node_id(&outer_key);
    outer_record["semantic_type"] = node_id(&outer_key);
    outer_record["dependencies"] = json!([record]);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(outer_record);

    let binder_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == binder)
        .expect("binder");
    package["semantic_graph"]["nodes"][binder_position]["semantic_type"] = node_id(&outer_key);
    let binder_key = "fixture/protocol-body/structural_key/1416".to_owned();
    rename_node(
        &mut package,
        binder["path"][0].as_str().expect("binder key"),
        &binder_key,
    );

    let mut outer_field = package["semantic_graph"]["nodes"][field].clone();
    package["semantic_graph"]["nodes"][field]["body"]["operation"]["member"]["declaration"] =
        node_id(&outer_key);
    package["semantic_graph"]["nodes"][field]["body"]["operation"]["member"]["name"] =
        json!("inner");
    package["semantic_graph"]["nodes"][field]["body"]["result_type"] = record.clone();
    package["semantic_graph"]["nodes"][field]["semantic_type"] = record;
    settle(&mut package);

    let inner = package["semantic_graph"]["nodes"][field]["node_id"].clone();
    outer_field["body"]["arguments"][0]["target"] = inner;
    outer_field["node_id"] = node_id("fixture/protocol-body/application_node_key/1434");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(outer_field);
    settle(&mut package);
    let outer = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .last()
        .expect("outer projection")["node_id"]
        .clone();
    package["semantic_graph"]["nodes"][decision]["body"]["arguments"][1]["value"]["members"] =
        json!([]);
    package["semantic_graph"]["nodes"][decision]["body"]["arguments"][2]["value"]["members"][0]
        ["members"][1]["value"] = json!({"term": "reference", "target": outer});
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("nested unlisted fact must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::WrongSnapshot);
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::DecisionFact { reason, read, .. })
        if reason.as_ref() == "unlisted" && read.field.as_ref() == "inner"));
}

/// Trace: FR-038-AC-292
#[trace("TC-048")]
#[test]
fn repeat_decision_uses_visible_facts_after_binder_scope() {
    let (package, decision, field, _) = decision_fact_fixture();
    let mut out_of_scope = package.clone();
    let finish = protocol_position(&out_of_scope, "obligation");
    let finish_binder = out_of_scope["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]
        ["value"]["target"]
        .clone();
    out_of_scope["semantic_graph"]["nodes"][field]["body"]["arguments"][0]["target"] =
        finish_binder;
    settle(&mut out_of_scope);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&out_of_scope) else {
        panic!("scope must precede decision-fact eligibility");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::BinderScope { stage, read, .. })
        if stage.as_ref() == "run" && read.as_ref() == "stage"));

    let mut repeated = package;
    let cases = repeated["semantic_graph"]["nodes"][decision]["body"]["arguments"][2]["value"]
        ["members"]
        .as_array()
        .expect("cases");
    let body = cases[0]["members"][2]["value"].clone();
    let exhausted = cases[1]["members"][2]["value"].clone();
    let body_position = repeated["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == body["target"])
        .expect("repeat body");
    repeated["semantic_graph"]["nodes"][body_position]["body"]["operation"]["member"]["operator"] =
        json!("fence");
    repeated["semantic_graph"]["nodes"][body_position]["body"]["arguments"] = json!([
        {"term": "binding", "name": "ordering", "value": {"term": "literal",
            "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "seq_cst"}}
    ]);
    let role =
        repeated["semantic_graph"]["nodes"][decision]["body"]["arguments"][0]["value"].clone();
    let fact = repeated["semantic_graph"]["nodes"][field]["node_id"].clone();
    repeated["semantic_graph"]["nodes"][decision]["body"]["operation"]["member"]["operator"] =
        json!("repeat");
    repeated["semantic_graph"]["nodes"][decision]["body"]["arguments"] = json!([
        {"term": "binding", "name": "owner", "value": role},
        {"term": "binding", "name": "visible", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "maximum", "value": {"term": "aggregate", "members": [
            {"term": "literal", "type": node_id(&family_key("a3a3")),
                "value_kind": "integer", "value": "1"}
        ]}},
        {"term": "binding", "name": "proof", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "guard", "value": {"term": "reference", "target": fact}},
        {"term": "binding", "name": "body", "value": body},
        {"term": "binding", "name": "exhausted", "value": {"term": "aggregate", "members": [exhausted]}}
    ]);
    settle(&mut repeated);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&repeated) else {
        panic!("repeat guard must list an observed field");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::WrongSnapshot);
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::DecisionFact { reason, .. })
        if reason.as_ref() == "unlisted"));
}

/// Trace: FR-038-AC-292
#[trace("TC-048")]
#[test]
fn event_fact_is_visible_to_its_role() {
    let (mut package, _, field, event_binder_position) = decision_fact_fixture();
    let record = package["semantic_graph"]["nodes"][field]["body"]["operation"]["member"]
        ["declaration"]
        .clone();
    let old_binder = package["semantic_graph"]["nodes"][event_binder_position]["node_id"].clone();
    package["semantic_graph"]["nodes"][event_binder_position]["semantic_type"] = record.clone();
    let binder_key = "fixture/protocol-body/structural_key/1544".to_owned();
    rename_node(
        &mut package,
        old_binder["path"][0].as_str().expect("old binder key"),
        &binder_key,
    );
    let event_binder = node_id(&binder_key);
    let event = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "protocol"
                && node["semantic_form"] == "control"
                && node["body"]["operation"]["member"]["operator"] == "effect"
        })
        .expect("effect control");
    let attempt = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "protocol"
                && node["semantic_form"] == "control"
                && node["body"]["operation"]["member"]["operator"] == "attempt"
        })
        .expect("attempt control");
    let role = package["semantic_graph"]["nodes"][attempt]["body"]["arguments"][0]["value"].clone();
    let constraint =
        package["semantic_graph"]["nodes"][event]["body"]["arguments"][3]["value"].clone();
    package["semantic_graph"]["nodes"][event]["body"]["operation"]["member"]["operator"] =
        json!("event");
    package["semantic_graph"]["nodes"][event]["body"]["arguments"] = json!([
        {"term": "binding", "name": "role", "value": role},
        {"term": "binding", "name": "compensation", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": event_binder}},
        {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "constraint", "value": constraint}
    ]);
    package["semantic_graph"]["nodes"][field]["body"]["arguments"][0]["target"] = event_binder;
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

/// Trace: FR-038-AC-292
#[trace("TC-048")]
#[test]
fn commit_record_is_ineligible_at_a_decision() {
    let (mut package, _, field, commit_binder_position) = decision_fact_fixture();
    let record = package["semantic_graph"]["nodes"][field]["body"]["operation"]["member"]
        ["declaration"]
        .clone();
    let old_binder = package["semantic_graph"]["nodes"][commit_binder_position]["node_id"].clone();
    package["semantic_graph"]["nodes"][commit_binder_position]["semantic_type"] = record.clone();
    let binder_key = "fixture/protocol-body/structural_key/1607".to_owned();
    rename_node(
        &mut package,
        old_binder["path"][0].as_str().expect("old binder key"),
        &binder_key,
    );
    let binder = node_id(&binder_key);
    let commit = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "protocol"
                && node["semantic_form"] == "control"
                && node["body"]["operation"]["member"]["operator"] == "effect"
        })
        .expect("effect control");
    let attempt = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "protocol"
                && node["semantic_form"] == "control"
                && node["body"]["operation"]["member"]["operator"] == "attempt"
        })
        .expect("attempt control");
    let role = package["semantic_graph"]["nodes"][attempt]["body"]["arguments"][0]["value"].clone();
    let constraint =
        package["semantic_graph"]["nodes"][commit]["body"]["arguments"][3]["value"].clone();
    package["semantic_graph"]["nodes"][commit]["body"]["operation"]["member"]["operator"] =
        json!("commit");
    package["semantic_graph"]["nodes"][commit]["body"]["arguments"] = json!([
        {"term": "binding", "name": "role", "value": role},
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder.clone()}},
        {"term": "binding", "name": "constraint", "value": constraint}
    ]);
    package["semantic_graph"]["nodes"][field]["body"]["arguments"][0]["target"] = binder;
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("commit binder is ineligible at a decision");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::WrongSnapshot);
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::DecisionFact { reason, .. })
        if reason.as_ref() == "ineligible-kind"));
}

fn receive_fact_fixture() -> (Value, usize, usize, Value, Value) {
    let (mut package, decision, field, receive_binder_position) = decision_fact_fixture();
    let record = package["semantic_graph"]["nodes"][field]["body"]["operation"]["member"]
        ["declaration"]
        .clone();
    let old_binder = package["semantic_graph"]["nodes"][receive_binder_position]["node_id"].clone();
    package["semantic_graph"]["nodes"][receive_binder_position]["semantic_type"] = record.clone();
    package["semantic_graph"]["nodes"][receive_binder_position]["body"]["members"][0]["value"]
        ["value"] = json!("got");
    let binder_key = "fixture/protocol-body/structural_key/1670".to_owned();
    rename_node(
        &mut package,
        old_binder["path"][0].as_str().expect("old binder key"),
        &binder_key,
    );
    let received = node_id(&binder_key);
    let role = protocol_position(&package, "role");
    let channel = add_member_channel(&mut package, role);
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"] =
        json!({"term": "reference", "target": record});
    let channel_target = package["semantic_graph"]["nodes"][channel]["node_id"].clone();
    let mut queue_body = package["semantic_graph"]["nodes"][channel]["body"].clone();
    queue_body["operation"]["member"]["operator"] = json!("queue");
    queue_body["arguments"] = json!([
        {"term": "binding", "name": "channel", "value": {"term": "reference", "target": channel_target}},
        {"term": "binding", "name": "capacity", "value": {"term": "aggregate", "members": [
            {"term": "binding", "name": "kind", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "literal"}},
            {"term": "binding", "name": "value", "value": {"term": "literal", "type": node_id(&family_key("a3a3")), "value_kind": "integer", "value": "4"}}
        ]}},
        {"term": "binding", "name": "overflow", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "reject"}},
        {"term": "binding", "name": "loss", "value": {"term": "aggregate", "members": []}}
    ]);
    let mut queue = protocol_named_node("queue", &[], queue_body, &[]);
    queue
        .as_object_mut()
        .expect("queue node")
        .remove("declaration");
    queue["occurrences"][0]["role"] = json!("generated");
    let queue_target = queue["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(queue);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][6]["value"]["members"] =
        json!([{"term": "reference", "target": queue_target}]);

    let send = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "protocol"
                && node["semantic_form"] == "control"
                && node["body"]["operation"]["member"]["operator"] == "attempt"
        })
        .expect("attempt control");
    let receive = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "protocol"
                && node["semantic_form"] == "control"
                && node["body"]["operation"]["member"]["operator"] == "effect"
        })
        .expect("effect control");
    let sent = package["semantic_graph"]["nodes"][send]["body"]["arguments"][4]["value"].clone();
    let sent_binder = sent["target"].clone();
    let sent_constraint =
        package["semantic_graph"]["nodes"][send]["body"]["arguments"][6]["value"].clone();
    let received_constraint =
        package["semantic_graph"]["nodes"][receive]["body"]["arguments"][3]["value"].clone();
    let send_target = package["semantic_graph"]["nodes"][send]["node_id"].clone();
    package["semantic_graph"]["nodes"][send]["body"]["operation"]["member"]["operator"] =
        json!("send");
    package["semantic_graph"]["nodes"][send]["body"]["arguments"] = json!([
        {"term": "binding", "name": "channel", "value": {"term": "reference", "target": channel_target}},
        {"term": "binding", "name": "binder", "value": sent},
        {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "constraint", "value": sent_constraint}
    ]);
    package["semantic_graph"]["nodes"][receive]["body"]["operation"]["member"]["operator"] =
        json!("receive");
    package["semantic_graph"]["nodes"][receive]["body"]["arguments"] = json!([
        {"term": "binding", "name": "channel", "value": {"term": "reference", "target": channel_target}},
        {"term": "binding", "name": "of", "value": {"term": "reference", "target": send_target}},
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": received}},
        {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "constraint", "value": received_constraint}
    ]);
    package["semantic_graph"]["nodes"][field]["body"]["arguments"][0]["target"] = received.clone();
    settle(&mut package);
    (package, decision, field, received, sent_binder)
}

/// Trace: FR-038-AC-292
#[trace("TC-048")]
#[test]
fn receive_fact_is_visible_to_its_channels_to_role() {
    let (package, decision, field, _received, sent_binder) = receive_fact_fixture();
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let mut other_role = package.clone();
    let role_body = other_role["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == "role")
        .expect("role")["body"]
        .clone();
    let other = protocol_named_node(
        "role",
        &["Example", "OrderFlow", "role", "Other"],
        role_body,
        &[],
    );
    let other_target = other["node_id"].clone();
    other_role["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(other);
    let clause = clause_position(&other_role);
    let roles = other_role["semantic_graph"]["nodes"][clause]["body"]["arguments"][3]["value"]
        ["members"]
        .as_array_mut()
        .expect("roles");
    roles.push(json!({"term": "reference", "target": other_target}));
    roles.sort_by(|left, right| {
        checked_node_id(&left["target"]).cmp(&checked_node_id(&right["target"]))
    });
    other_role["semantic_graph"]["nodes"][decision]["body"]["arguments"][0]["value"] =
        json!({"term": "reference", "target": other_target});
    settle(&mut other_role);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&other_role) else {
        panic!("another role cannot read the receive record");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::WrongSnapshot);
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::DecisionFact { reason, .. })
        if reason.as_ref() == "other-role"));

    let mut wrong = package;
    wrong["semantic_graph"]["nodes"][field]["body"]["arguments"][0]["target"] = sent_binder;
    settle(&mut wrong);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong) else {
        panic!("send binder must be ineligible at a receive decision");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::WrongSnapshot);
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::DecisionFact { reason, .. })
        if reason.as_ref() == "ineligible-kind"));
}

/// Trace: FR-038-AC-291
#[trace("TC-048")]
#[test]
fn choice_case_binder_does_not_escape_to_finish() {
    let (mut package, children) = protocol_holder_case("choice");
    let branch = children[0];
    let binder = clause_parameter(&mut package, "branch", "1");
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    let body = &mut package["semantic_graph"]["nodes"][branch]["body"];
    body["operation"]["member"]["operator"] = json!("event");
    body["arguments"] = json!([
        {"term": "binding", "name": "role", "value": {"term": "reference", "target": role}},
        {"term": "binding", "name": "compensation", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
        {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "constraint", "value": {"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}}
    ]);
    let finish = protocol_position(&package, "obligation");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] =
        json!({"term": "reference", "target": binder});
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("choice case binder must not escape to finish");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::BinderScope { stage, read, .. })
        if stage.as_ref() == "finish" && read.as_ref() == "stage"));
}

/// Trace: FR-038-AC-291
#[trace("TC-048")]
#[test]
fn all_join_exposes_branch_binder_and_any_join_does_not() {
    let (mut package, children) = protocol_holder_case("parallel");
    let branch = children[0];
    let binder = clause_parameter(&mut package, "branch", "1");
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    let body = &mut package["semantic_graph"]["nodes"][branch]["body"];
    body["operation"]["member"]["operator"] = json!("event");
    body["arguments"] = json!([
        {"term": "binding", "name": "role", "value": {"term": "reference", "target": role}},
        {"term": "binding", "name": "compensation", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
        {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "constraint", "value": {"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}}
    ]);
    let finish = protocol_position(&package, "obligation");
    let original_finish_binder = package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]
        ["value"]["target"]
        .clone();
    let joined_finish_binder = clause_parameter(&mut package, "joined_finish", "2");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]["target"] =
        joined_finish_binder;
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] =
        json!({"term": "reference", "target": binder});
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let holder = holder_position(&package);
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]["members"][0]
        ["value"]["value"] = json!("any");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]["target"] =
        original_finish_binder;
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("any join must not expose an optional branch binder");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::BinderScope { stage, .. }) if stage.as_ref() == "finish"));
}

/// Trace: FR-038-AC-291
#[trace("TC-048")]
#[test]
fn compensation_capture_stages_and_trigger_guard_scope() {
    let (mut package, _, compensation) = package_with_admitted_compensation();
    let forward = package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][1]["value"]
        ["target"]
        .clone();
    let clause = clause_position(&package);
    let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][5]["value"]["members"]
        [0]["members"][1]["value"] = json!({"term": "reference", "target": forward});
    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][7]["value"]["members"]
        [0]["members"][1]["value"] = json!({"term": "reference", "target": over});
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][6]["value"]["members"]
        [1]["value"] = json!({"term": "reference", "target": forward});
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("trigger guard must not read forward binder");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::BinderScope { stage, read, .. })
        if stage.as_ref() == "trigger-guard" && read.as_ref() == "stage"));

    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][6]["value"]["members"]
        [1]["value"] = json!({"term": "reference", "target": over});
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("trigger guard must bar model state before scope");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible)
    );
    assert_eq!(
        refusal.protocol_detail.as_deref(),
        Some(&CheckedProtocolRefusalDetail::ModelStateRead {
            slot: "trigger.guard".into()
        })
    );
}

/// Trace: FR-038-AC-291
#[trace("TC-048")]
#[test]
fn protocol_capture_initializer_refuses_its_own_forward_read() {
    let mut package = v2_all_families();
    let capture = clause_parameter(&mut package, "captured", "1");
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"] = json!([{"term": "aggregate", "members": [
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": capture}},
        {"term": "binding", "name": "initializer", "value": {"term": "reference", "target": capture}}
    ]}]);
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("capture must not read itself before it is initialized");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::BinderScope { stage, read, .. })
        if stage.as_ref() == "protocol-capture" && read.as_ref() == "forward"));
}

/// Trace: FR-372-AC-4
#[trace("FR-372-AC-4")]
#[test]
fn protocol_capture_admits_population_query_in_the_protocol_state() {
    let mut package = v2_all_families();
    let clause = clause_position(&package);
    let object = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
        .expect("selected object type")["node_id"]
        .clone();
    let population = json!({"package": "test/families",
        "path": ["relation", "population", "ix://test/families/Orders"], "ordinal": 0});
    let reference_key = "fixture/protocol-body/type/order-reference";
    let reference = node_id(reference_key);
    let set_key = "fixture/protocol-body/type/orders-set";
    let set = node_id(set_key);
    let query_key = "fixture/protocol-body/expression/all-orders";
    let query = node_id(query_key);
    let size_key = "fixture/protocol-body/expression/orders-size";
    let size = node_id(size_key);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([
            json!({
                "node_id": population, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "relation", "semantic_form": "population",
                "semantic_type": population, "dependencies": [],
                "occurrences": [{"role": "generated", "ordinal": 0}],
                "owner": {"kind": "model", "identity": "test/families",
                    "node": "ix://test/families/Orders"},
                "body": {"term": "aggregate", "members": []}
            }),
            json!({
                "node_id": reference, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "composite_type", "semantic_form": "reference",
                "semantic_type": reference, "dependencies": [object],
                "occurrences": [{"role": "type", "ordinal": 0}],
                "body": {"term": "aggregate", "members": [{"term": "reference", "target": object}]}
            }),
            json!({
                "node_id": set, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "composite_type", "semantic_form": "set",
                "semantic_type": set, "dependencies": [reference],
                "occurrences": [{"role": "type", "ordinal": 0}],
                "body": {"term": "aggregate", "members": [{"term": "reference", "target": reference}]}
            }),
            json!({
                "node_id": query, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "expression", "semantic_form": "query",
                "semantic_type": set, "dependencies": [],
                "occurrences": [{"role": "expression", "ordinal": 0}],
                "body": {"term": "application", "operator": "query",
                    "operation": {"identity": "filament.op.model.all_instances", "laws": [],
                        "mode": null, "member": {"kind": "type_argument", "declaration": object},
                        "leaves": []}, "result_type": set,
                    "arguments": [{"term": "reference", "target": population}]}
            }),
            json!({
                "node_id": size, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "expression", "semantic_form": "collection",
                "semantic_type": node_id(&family_key("a3a3")), "dependencies": [],
                "occurrences": [{"role": "expression", "ordinal": 0}],
                "body": {"term": "application", "operator": "collection",
                    "operation": {"identity": "filament.op.collection.size", "laws": [],
                        "mode": null, "member": {"kind": "type_argument", "declaration": node_id(&family_key("a3a3"))},
                        "leaves": []}, "result_type": node_id(&family_key("a3a3")),
                    "arguments": [{"term": "reference", "target": query}]}
            }),
        ]);
    settle(&mut package);
    let mut model_document = family_model_document();
    model_document["constructs"]
        .as_array_mut()
        .expect("model constructs")
        .push(json!({
            "kind": {"module": "test/families", "name": "population"},
            "construct": {"meaning": "filament.meaning.model.population/v1"}
        }));
    model_document["populations"] = json!([{
        "identity": "ix://test/families/Orders", "displayName": "Orders",
        "kind": {"module": "test/families", "name": "population"},
        "members": ["ix://test/families/Account"], "extent": "closed",
        "origin": {"source": {"sourceIdentity": "ix://test/families/Account",
            "path": "models/Account/populations.md", "startLine": 1, "startColumn": 1}}
    }]);
    let read_with_population = |package: &Value| {
        let evidence = evidence_with_document(package, "test/families", &model_document);
        crate::read_and_account(
            &canonical(package),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        )
    };
    let unbound = read_with_population(&package);
    assert!(
        matches!(unbound, CheckedPackageV2ReadResult::Admitted(_)),
        "unbound population query fixture must admit before protocol capture: {unbound:?}"
    );
    let binder = clause_parameter(&mut package, "n", "1");
    let binder_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == binder)
        .expect("capture binder");
    package["semantic_graph"]["nodes"][binder_position]["semantic_type"] =
        node_id(&family_key("a3a3"));
    let binder_key = node_id("fixture/protocol-body/structural_key/2424");
    reassign_node_id(&mut package, &binder, &binder_key);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"] = json!([{"term": "aggregate", "members": [
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder_key}},
        {"term": "binding", "name": "initializer", "value": {"term": "reference", "target": size}}
    ]}]);
    relevel_finish_binder(&mut package, 2);
    settle(&mut package);
    let result = read_with_population(&package);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "protocol-context population capture should admit: {result:?}"
    );

    let mut owned = package.clone();
    let owned_clause = clause_position(&owned);
    let over = owned["semantic_graph"]["nodes"][owned_clause]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let object = owned["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
        .expect("object type")["node_id"]
        .clone();
    let object_position = node_position_for_key(&package, &object);
    retarget_parameter_to_object_reference(&mut owned, &over);
    let owned_clause = clause_position(&owned);
    owned["semantic_graph"]["nodes"][owned_clause]["node_id"]["path"]
        .as_array_mut()
        .expect("protocol clause path")
        .push(json!({"node": object_position}));
    owned["semantic_graph"]["nodes"][owned_clause]["owner_model"] = object.clone();
    owned["semantic_graph"]["nodes"][owned_clause]["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .push(object);
    owned["semantic_graph"]["nodes"][owned_clause]["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .sort_by_key(checked_node_id);
    let finish = protocol_position(&owned, "obligation");
    owned["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] = json!({
        "term": "literal", "type": node_id(&family_key("aaaa")),
        "value_kind": "boolean", "value": true
    });
    settle(&mut owned);
    let owned_result = read_with_population(&owned);
    assert!(
        matches!(owned_result, CheckedPackageV2ReadResult::Admitted(_)),
        "selected model population capture should admit when the clause is owned: {owned_result:?}"
    );

    let mut ownerless = package.clone();
    let ownerless_clause = clause_position(&ownerless);
    let over = ownerless["semantic_graph"]["nodes"][ownerless_clause]["body"]["arguments"][0]
        ["value"]["target"]
        .clone();
    let over_position = node_position_for_key(&ownerless, &over);
    ownerless["semantic_graph"]["nodes"][over_position]["semantic_type"] =
        node_id(&family_key("aaaa"));
    ownerless["semantic_graph"]["nodes"][over_position]["dependencies"] = json!([]);
    let ownerless_over = node_id("fixture/protocol-body/structural_key/2429");
    reassign_node_id(&mut ownerless, &over, &ownerless_over);
    ownerless["semantic_graph"]["nodes"][ownerless_clause]
        .as_object_mut()
        .expect("protocol clause")
        .remove("owner_model");
    settle(&mut ownerless);
    let ownerless_result = read_with_population(&ownerless);
    assert!(
        matches!(ownerless_result, CheckedPackageV2ReadResult::Admitted(_)),
        "ownerless protocol state should read selected model population: {ownerless_result:?}"
    );

    let mut out_of_scope = package.clone();
    let outside = clause_parameter(&mut out_of_scope, "outside", "1");
    let outside_position = node_position_for_key(&out_of_scope, &outside);
    out_of_scope["semantic_graph"]["nodes"][outside_position]["semantic_type"] =
        node_id(&family_key("a3a3"));
    let outside_key = node_id("fixture/protocol-body/structural_key/2428");
    reassign_node_id(&mut out_of_scope, &outside, &outside_key);
    let clause = clause_position(&out_of_scope);
    out_of_scope["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"]
        [0]["members"][1]["value"] = json!({
        "term": "reference", "target": outside_key
    });
    settle(&mut out_of_scope);
    let refusal = read_with_population(&out_of_scope);
    assert!(
        matches!(
            refusal,
            CheckedPackageV2ReadResult::Refused(ref refusal)
                if refusal.code == CheckedPackageRefusalCode::MissingDeclaration
        ),
        "a direct out-of-scope read remains refused: {refusal:?}"
    );
}

/// Trace: FR-372-AC-4
#[trace("FR-372-AC-4")]
#[test]
fn protocol_capture_reads_population_when_owned_by_another_selected_model() {
    let mut package = v2_all_families();
    let other_model = "test/other";
    let other_object_identity = "ix://test/other/Customer";
    select_model(&mut package, other_model);
    let other_object = structural_id(
        other_model,
        vec![
            json!("model"),
            json!("object_type"),
            json!(other_object_identity),
        ],
        0,
    );
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": other_object,
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "model", "semantic_form": "object_type",
            "semantic_type": other_object, "dependencies": [],
            "occurrences": [{"role": "type", "ordinal": 0}],
            "owner": {"kind": "model", "identity": other_model,
                "node": other_object_identity},
            "body": {"term": "aggregate", "members": []}
        }));

    let (size, population_document) = protocol_population_query(&mut package);
    let clause = clause_position(&package);
    let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let reference_body = json!({"term": "aggregate", "members": [
        {"term": "reference", "target": other_object}
    ]});
    let reference = node_id(&structural_key(
        "composite_type",
        "reference",
        None,
        &reference_body,
    ));
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": reference,
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "composite_type", "semantic_form": "reference",
            "semantic_type": reference, "dependencies": [other_object],
            "occurrences": [{"role": "type", "ordinal": 0}],
            "body": reference_body
        }));
    let over_position = node_position_for_key(&package, &over);
    package["semantic_graph"]["nodes"][over_position]["semantic_type"] = reference;
    let other_object_position = node_position_for_key(&package, &other_object);
    package["semantic_graph"]["nodes"][clause]["owner_model"] = other_object.clone();
    package["semantic_graph"]["nodes"][clause]["node_id"]["path"]
        .as_array_mut()
        .expect("protocol clause path")
        .push(json!({"node": other_object_position}));
    package["semantic_graph"]["nodes"][clause]["dependencies"]
        .as_array_mut()
        .expect("clause dependencies")
        .push(other_object.clone());
    package["semantic_graph"]["nodes"][clause]["dependencies"]
        .as_array_mut()
        .expect("clause dependencies")
        .sort_by_key(checked_node_id);
    reassign_node_id(
        &mut package,
        &over,
        &node_id("fixture/protocol-body/other-selected-model-over"),
    );

    let binder = clause_parameter(&mut package, "n", "1");
    let binder_position = node_position_for_key(&package, &binder);
    package["semantic_graph"]["nodes"][binder_position]["semantic_type"] =
        node_id(&family_key("a3a3"));
    let binder_key = node_id("fixture/protocol-body/other-owner-capture-n");
    reassign_node_id(&mut package, &binder, &binder_key);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"] = json!([{"term": "aggregate", "members": [
        {"term": "binding", "name": "binder", "value": {
            "term": "reference", "target": binder_key
        }},
        {"term": "binding", "name": "initializer", "value": {
            "term": "reference", "target": size
        }}
    ]}]);
    let finish = protocol_position(&package, "obligation");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] = json!({
        "term": "literal", "type": node_id(&family_key("aaaa")),
        "value_kind": "boolean", "value": true
    });
    relevel_finish_binder(&mut package, 2);
    settle_after_structural_rekey(&mut package);

    let mut family_document = family_model_document();
    family_document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": "test/families", "name": "population"},
            "construct": {"meaning": "filament.meaning.model.population/v1"}
        }));
    family_document["populations"] = population_document["populations"].clone();
    let other_document = json!({
        "contractVersion": "2.0.0",
        "package": {"identity": other_model, "version": "1"},
        "constructs": [{
            "kind": {"module": other_model, "name": "entity"},
            "construct": {"meaning": "filament.meaning.model.object-type/v1"}
        }],
        "types": [{
            "identity": other_object_identity, "displayName": "Customer",
            "kind": {"module": other_model, "name": "entity"},
            "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
            "supertypes": [], "fields": [], "operations": []
        }]
    });
    let mut evidence = CheckedPackageEvidence::new();
    evidence
        .insert_domain_package_document("test/families", canonical(&family_document))
        .expect("population model evidence");
    evidence
        .insert_domain_package_document(other_model, canonical(&other_document))
        .expect("owner model evidence");
    evidence.support_feature(COMPLETE_VALUE_FEATURE);

    let clause = clause_position(&package);
    assert_eq!(
        package["semantic_graph"]["nodes"][clause]["owner_model"],
        other_object
    );
    let population = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "population")
        .expect("population");
    assert_eq!(population["owner"]["identity"], "test/families");
    let result = crate::read_and_account(
        &canonical(&package),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    );
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "a protocol capture may read the population when its clause is owned by another selected model: {result:?}"
    );
}

/// Trace: FR-372-AC-4
#[trace("FR-372-AC-4")]
#[test]
fn protocol_compensation_registration_and_activation_captures_admit_population_query() {
    for capture_index in [5, 7] {
        let (mut package, _, compensation) = package_with_admitted_compensation();
        let (size, document) = protocol_population_query(&mut package);
        let captures = &mut package["semantic_graph"]["nodes"][compensation]["body"]["arguments"]
            [capture_index]["value"]["members"];
        captures[0]["members"][1]["value"] = json!({"term": "reference", "target": size});
        settle(&mut package);
        let evidence = evidence_with_document(&package, "test/families", &document);
        let result = crate::read_and_account(
            &canonical(&package),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        );
        assert!(
            matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
            "population query should admit in compensation capture {capture_index}: {result:?}"
        );
    }
}

/// Trace: FR-372-AC-4
#[trace("FR-372-AC-4")]
#[test]
fn protocol_send_event_and_finish_constraints_admit_population_query() {
    for context in ["send", "event", "finish"] {
        let mut package = match context {
            "send" => package_with_send().0,
            "event" => package_with_step_control("event").0,
            "finish" => v2_all_families(),
            _ => unreachable!("listed population context"),
        };
        let (size, document) = protocol_population_query(&mut package);
        let integer = node_id(&family_key("a3a3"));
        let zero = node_id("fixture/protocol-body/population/zero");
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id": zero, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "value", "semantic_form": "literal", "semantic_type": integer,
                "dependencies": [], "occurrences": [{"role": "expression", "ordinal": 0}],
                "body": {"term": "literal", "type": integer,
                    "value_kind": "integer", "value": "0"}
            }));
        let predicate = boolean_expression(&mut package, "filament.op.integer.ge", &[size, zero]);
        if context == "finish" {
            let finish = protocol_position(&package, "obligation");
            package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] =
                json!({"term": "reference", "target": predicate});
        } else {
            let argument = if context == "send" { 3 } else { 4 };
            let control = package["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .position(|node| {
                    node["node_tag"] == "protocol"
                        && node["semantic_form"] == "control"
                        && node["body"]["operation"]["member"]["operator"] == context
                })
                .expect("target control");
            package["semantic_graph"]["nodes"][control]["body"]["arguments"][argument]["value"] =
                json!({"term": "reference", "target": predicate});
        }
        settle(&mut package);
        let evidence = evidence_with_document(&package, "test/families", &document);
        let result = crate::read_and_account(
            &canonical(&package),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        );
        assert!(
            matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
            "population query should admit in {context} constraint: {result:?}"
        );
    }
}

/// Trace: FR-372-AC-4
#[trace("FR-372-AC-4")]
#[test]
fn protocol_population_query_is_barred_from_activation_choice_and_check_guards() {
    for (context, slot) in [
        ("activation", "activation.guard"),
        ("choice", "choice.guard"),
        ("check", "check.condition"),
    ] {
        let (mut package, check_children) = match context {
            "activation" => (terminal_condition_package().0, None),
            "choice" => (protocol_holder_case("choice").0, None),
            "check" => {
                let (package, children) = protocol_holder_case("await");
                (package, Some(children))
            }
            _ => unreachable!("listed barred protocol context"),
        };
        let (size, document) = protocol_population_query(&mut package);
        let integer = node_id(&family_key("a3a3"));
        let zero = node_id(&format!("fixture/protocol-body/population/zero/{context}"));
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id": zero, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "value", "semantic_form": "literal", "semantic_type": integer,
                "dependencies": [], "occurrences": [{"role": "expression", "ordinal": 0}],
                "body": {"term": "literal", "type": integer,
                    "value_kind": "integer", "value": "0"}
            }));
        let predicate = boolean_expression(&mut package, "filament.op.integer.ge", &[size, zero]);
        match context {
            "activation" => {
                let clause = clause_position(&package);
                activate_each(&mut package, clause, 2);
                package["semantic_graph"]["nodes"][clause]["body"]["arguments"][1]["value"]["members"]
                    .as_array_mut()
                    .expect("activation bindings")
                    .push(json!({
                        "term": "binding", "name": "guard", "value": {"term": "reference", "target": predicate}
                    }));
            }
            "choice" => {
                let choice = holder_position(&package);
                package["semantic_graph"]["nodes"][choice]["body"]["arguments"][2]["value"]
                    ["members"][0]["members"]
                    .as_array_mut()
                    .expect("choice case bindings")
                    .iter_mut()
                    .find(|member| member["name"] == "guard")
                    .expect("choice guard")["value"] =
                    json!({"term": "reference", "target": predicate});
            }
            "check" => {
                let check = check_children.as_ref().expect("await children")[1];
                package["semantic_graph"]["nodes"][check]["body"]["operation"]["member"]
                    ["operator"] = json!("check");
                package["semantic_graph"]["nodes"][check]["body"]["arguments"] = json!([{
                    "term": "binding", "name": "condition", "value": {"term": "reference", "target": predicate}
                }]);
            }
            _ => unreachable!("listed barred protocol context"),
        }
        settle(&mut package);
        let evidence = evidence_with_document(&package, "test/families", &document);
        let result = crate::read_and_account(
            &canonical(&package),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        );
        let CheckedPackageV2ReadResult::Refused(refusal) = result else {
            panic!("population query must be barred in {context}: {result:?}");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::IllTyped,
            "{context}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            "{context}"
        );
        assert_eq!(
            refusal.protocol_detail.as_deref(),
            Some(&CheckedProtocolRefusalDetail::ModelStateRead { slot: slot.into() }),
            "{context}"
        );
    }
}

/// Trace: FR-372-AC-5
#[trace("FR-372-AC-5")]
#[test]
fn protocol_reference_capture_stops_binder_closure_at_the_carrier() {
    let (mut package, _) = protocol_holder_case("choice");
    let clause = clause_position(&package);
    let boolean = node_id(&family_key("aaaa"));
    let referenced = protocol_position(&package, "obligation");
    let referenced_id = package["semantic_graph"]["nodes"][referenced]["node_id"].clone();
    let carrier_id = node_id("fixture/protocol-body/protocol-reference-carrier");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": carrier_id, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "protocol", "semantic_form": "protocol_reference",
            "semantic_type": boolean, "dependencies": [referenced_id],
            "occurrences": [{"role": "expression", "ordinal": 0}],
            "body": {"term": "reference", "target": referenced_id},
        }));
    settle(&mut package);
    let binder = clause_parameter(&mut package, "captured_flag", "1");
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"] = json!([{"term": "aggregate", "members": [
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
        {"term": "binding", "name": "initializer", "value": {"term": "reference", "target": carrier_id}}
    ]}]);
    relevel_finish_binder(&mut package, 2);
    settle(&mut package);
    let result = read(&package);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "the carrier must stop closure before the referenced protocol's binders: {result:?}"
    );

    let mut direct_finish_binder = package.clone();
    let referenced = protocol_position(&direct_finish_binder, "obligation");
    let finish_binder = direct_finish_binder["semantic_graph"]["nodes"][referenced]["body"]
        ["arguments"][0]["value"]["target"]
        .clone();
    let clause = clause_position(&direct_finish_binder);
    direct_finish_binder["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]
        ["members"][0]["members"][1]["value"] = json!({
        "term": "reference", "target": finish_binder
    });
    settle(&mut direct_finish_binder);
    assert!(
        matches!(
            read(&direct_finish_binder),
            CheckedPackageV2ReadResult::Refused(ref refusal)
                if refusal.code == CheckedPackageRefusalCode::MissingDeclaration
                    && refusal.cause == Some(CheckedPackageRefusalCause::MissingName)
        ),
        "the carrier does not expose the referenced clause's finish binder directly"
    );

    let mut finish_carrier = package.clone();
    let finish = protocol_position(&finish_carrier, "obligation");
    let finish_target = package["semantic_graph"]["nodes"][protocol_position(&package, "control")]
        ["node_id"]
        .clone();
    let finish_carrier_id = append_protocol_reference_carrier(&mut finish_carrier, &finish_target);
    finish_carrier["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] =
        json!({"term": "reference", "target": finish_carrier_id});
    settle(&mut finish_carrier);
    assert!(
        matches!(
            read(&finish_carrier),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "the finish constraint may hold the protocol-reference carrier: {:?}",
        read(&finish_carrier)
    );

    let (mut each_guard, clause, _) = terminal_condition_package();
    let _trigger = activate_each(&mut each_guard, clause, 2);
    let each_target = each_guard["semantic_graph"]["nodes"]
        [protocol_position(&each_guard, "obligation")]["node_id"]
        .clone();
    let carrier = append_protocol_reference_carrier(&mut each_guard, &each_target);
    each_guard["semantic_graph"]["nodes"][clause]["body"]["arguments"][1]["value"]["members"]
        .as_array_mut()
        .expect("activation")
        .push(json!({
            "term": "binding", "name": "guard", "value": {"term": "reference", "target": carrier}
        }));
    settle(&mut each_guard);
    assert!(
        matches!(read(&each_guard), CheckedPackageV2ReadResult::Admitted(_)),
        "each activation guard may hold the carrier: {:?}",
        read(&each_guard)
    );

    let (mut terminal, _clause, terminal_node) = terminal_condition_package();
    let referenced = protocol_position(&terminal, "obligation");
    let target = terminal["semantic_graph"]["nodes"][referenced]["node_id"].clone();
    let carrier = append_protocol_reference_carrier(&mut terminal, &target);
    terminal["semantic_graph"]["nodes"][terminal_node]["body"]["arguments"][1]["value"]
        ["members"] = json!([{"term": "reference", "target": carrier}]);
    settle(&mut terminal);
    assert!(
        matches!(read(&terminal), CheckedPackageV2ReadResult::Admitted(_)),
        "terminal condition may hold the carrier: {:?}",
        read(&terminal)
    );

    let (mut repeat_guard, _) = protocol_holder_case("repeat");
    let target = repeat_guard["semantic_graph"]["nodes"]
        [protocol_position(&repeat_guard, "obligation")]["node_id"]
        .clone();
    let carrier = append_protocol_reference_carrier(&mut repeat_guard, &target);
    let holder = holder_position(&repeat_guard);
    repeat_guard["semantic_graph"]["nodes"][holder]["body"]["arguments"][4]["value"] =
        json!({"term": "reference", "target": carrier});
    settle(&mut repeat_guard);
    assert!(
        matches!(read(&repeat_guard), CheckedPackageV2ReadResult::Admitted(_)),
        "repeat guard may hold the carrier: {:?}",
        read(&repeat_guard)
    );

    let (mut check_condition, children) = protocol_holder_case("await");
    let target = check_condition["semantic_graph"]["nodes"]
        [protocol_position(&check_condition, "obligation")]["node_id"]
        .clone();
    let carrier = append_protocol_reference_carrier(&mut check_condition, &target);
    let then = children[1];
    check_condition["semantic_graph"]["nodes"][then]["body"]["operation"]["member"]["operator"] =
        json!("check");
    check_condition["semantic_graph"]["nodes"][then]["body"]["arguments"] = json!([{
        "term": "binding", "name": "condition", "value": {"term": "reference", "target": carrier}
    }]);
    settle(&mut check_condition);
    assert!(
        matches!(
            read(&check_condition),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "check condition may hold the carrier: {:?}",
        read(&check_condition)
    );

    let mut barred_state = each_guard;
    let over = barred_state["semantic_graph"]["nodes"][clause_position(&barred_state)]["body"]
        ["arguments"][0]["value"]["target"]
        .clone();
    let clause = clause_position(&barred_state);
    let carrier = barred_state["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "protocol_reference")
        .expect("carrier")["node_id"]
        .clone();
    let conjunction = decision_conjunction(&mut barred_state, &carrier, &over);
    barred_state["semantic_graph"]["nodes"][clause]["body"]["arguments"][1]["value"]["members"]
        .as_array_mut()
        .expect("activation")
        .iter_mut()
        .find(|member| member["name"] == "guard")
        .expect("activation guard")["value"] = json!({"term": "reference", "target": conjunction});
    settle(&mut barred_state);
    let CheckedPackageV2ReadResult::Refused(barred_refusal) = read(&barred_state) else {
        panic!("model state remains barred beside the carrier");
    };
    assert_eq!(barred_refusal.code, CheckedPackageRefusalCode::IllTyped);
    assert_eq!(
        barred_refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible)
    );
    assert!(matches!(
        barred_refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::ModelStateRead { slot }) if slot.as_ref() == "activation.guard"
    ));
}

fn append_protocol_reference_carrier(package: &mut Value, target: &Value) -> Value {
    let carrier = node_id("fixture/protocol-body/extra-protocol-reference-carrier");
    let boolean = node_id(&family_key("aaaa"));
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": carrier, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "protocol", "semantic_form": "protocol_reference",
            "semantic_type": boolean, "dependencies": [target],
            "occurrences": [{"role": "expression", "ordinal": 0}],
            "body": {"term": "reference", "target": target},
        }));
    carrier
}

fn terminal_condition_package() -> (Value, usize, usize) {
    let mut package = v2_all_families();
    let clause = clause_position(&package);
    let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let finish = protocol_position(&package, "obligation");
    let mut body = package["semantic_graph"]["nodes"][finish]["body"].clone();
    body["operation"]["member"]["operator"] = json!("terminal");
    body["arguments"] = json!([
        {"term": "binding", "name": "mode", "value": {
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": "when"}},
        {"term": "binding", "name": "condition", "value": {
            "term": "aggregate", "members": [{"term": "reference", "target": over}]}}
    ]);
    let terminal = protocol_named_node(
        "obligation",
        &["Example", "OrderFlow", "terminal"],
        body,
        &[],
    );
    let terminal_key = terminal["node_id"].clone();
    let terminal_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(terminal);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][9]["value"]["members"] =
        json!([{"term": "reference", "target": terminal_key}]);
    settle(&mut package);
    (package, clause, terminal_position)
}

/// FSpec #536 TC-947 TM9: removing the terminal disposition changes the
/// clause body while its declared identity remains stable.
#[trace("TC-947")]
#[test]
fn tm9_removing_terminal_retains_declared_clause_id() {
    let (mut package, clause, terminal) = terminal_condition_package();
    let original_id = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
    let original_body = package["semantic_graph"]["nodes"][clause]["body"].clone();
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "terminal-bearing clause must admit: {:?}",
        read(&package)
    );
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][9]["value"]["members"] =
        json!([]);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .remove(terminal);
    settle(&mut package);
    assert_ne!(
        package["semantic_graph"]["nodes"][clause]["body"],
        original_body
    );
    assert_eq!(
        package["semantic_graph"]["nodes"][clause]["node_id"],
        original_id
    );
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package) else {
        panic!(
            "TM9 clause without terminal must admit: {:?}",
            read(&package)
        );
    };
    assert_eq!(
        serde_json::to_value(
            admitted
                .document_held_id(clause)
                .expect("graph node")
                .clone()
        )
        .expect("retained id"),
        original_id
    );
}

fn activate_each(package: &mut Value, clause: usize, finish_level: usize) -> Value {
    let trigger = clause_parameter(package, "opened", "1");
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][1]["value"]["members"] = json!([
        {"term": "binding", "name": "kind", "value": {
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": "each"}},
        {"term": "binding", "name": "trigger", "value": {
            "term": "reference", "target": trigger}}
    ]);
    relevel_finish_binder(package, finish_level);
    settle(package);
    trigger
}

/// Trace: FR-038-AC-326
#[trace("TC-048")]
#[test]
fn terminal_reads_over_under_origin_and_each_activation() {
    let (mut package, clause, _) = terminal_condition_package();
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    activate_each(&mut package, clause, 2);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

/// Trace: FR-038-AC-326
#[trace("TC-048")]
#[test]
fn terminal_each_refuses_capture_and_activation_binder_but_origin_reads_capture() {
    let (mut package, clause, terminal) = terminal_condition_package();
    let capture = clause_parameter(&mut package, "captured", "1");
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"] = json!([{"term": "aggregate", "members": [
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": capture}},
        {"term": "binding", "name": "initializer", "value": {"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}}
    ]}]);
    package["semantic_graph"]["nodes"][terminal]["body"]["arguments"][1]["value"]["members"][0] =
        json!({"term": "reference", "target": capture});
    relevel_finish_binder(&mut package, 2);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let trigger = activate_each(&mut package, clause, 3);
    let each_capture = relevel_parameter(&mut package, &capture, 2);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"][0]
        ["members"][0]["value"]["target"] = each_capture.clone();
    for (name, target) in [("capture", each_capture), ("activation binder", trigger)] {
        package["semantic_graph"]["nodes"][terminal]["body"]["arguments"][1]["value"]["members"]
            [0] = json!({"term": "reference", "target": target});
        settle(&mut package);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
            panic!("terminal under each must refuse {name}");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
        assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("/semantic_graph/nodes/{terminal}").as_str())
        );
        assert_eq!(
            refusal.locus,
            Some(
                serde_json::from_value(
                    package["semantic_graph"]["nodes"][terminal]["node_id"].clone()
                )
                .expect("terminal key")
            )
        );
        assert!(
            matches!(refusal.protocol_detail.as_deref(),
            Some(CheckedProtocolRefusalDetail::BinderScope { stage, read, .. })
            if stage.as_ref() == "terminal" && read.as_ref() == "stage"),
            "terminal under each reported wrong scope for {name}: {refusal:?}"
        );
    }
}

/// Trace: FR-038-AC-291
#[trace("TC-048")]
#[test]
fn role_lifetime_reads_c0_and_refuses_a_finish_binder() {
    let (mut package, role) = package_with_replicated_role();
    let clause = clause_position(&package);
    let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let finish = protocol_position(&package, "obligation");
    let finish_binder = package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let replication =
        &mut package["semantic_graph"]["nodes"][role]["body"]["arguments"][1]["value"]["members"];
    replication[3]["value"]["value"] = json!("until");
    replication
        .as_array_mut()
        .expect("replication")
        .push(json!({
            "term": "binding", "name": "until", "value": {"term": "reference", "target": over}
        }));
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    package["semantic_graph"]["nodes"][role]["body"]["arguments"][1]["value"]["members"][4]
        ["value"]["target"] = finish_binder;
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("role lifetime must not read finish binder");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::BinderScope { stage, .. })
        if stage.as_ref() == "role-lifetime"));
}

/// Trace: FR-038-AC-291
#[trace("TC-048")]
#[test]
fn fifo_key_reads_message_binder_and_refuses_a_finish_binder() {
    let (mut package, _) = package_with_member_queue();
    let channel = protocol_position(&package, "channel");
    let binder = clause_parameter(&mut package, "message", "1");
    let finish = protocol_position(&package, "obligation");
    let finish_binder = package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"]["members"] = json!([
        {"term": "binding", "name": "kind", "value": {
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": "fifo"}},
        {"term": "binding", "name": "binder", "value": {
            "term": "reference", "target": binder}},
        {"term": "binding", "name": "key", "value": {
            "term": "reference", "target": binder}}
    ]);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"]["members"][2]
        ["value"]["target"] = finish_binder;
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("FIFO key must not read finish binder");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::BinderScope { stage, .. })
        if stage.as_ref() == "channel-key"));
}

/// Trace: FR-038-AC-291
#[trace("TC-048")]
#[test]
fn repeat_body_binder_is_readable_there_but_does_not_escape_to_finish() {
    let (mut package, children) = protocol_holder_case("repeat");
    let body = children[0];
    let binder = clause_parameter(&mut package, "repeated_event", "1");
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    package["semantic_graph"]["nodes"][body]["body"]["operation"]["member"]["operator"] =
        json!("event");
    package["semantic_graph"]["nodes"][body]["body"]["arguments"] = json!([
        {"term": "binding", "name": "role", "value": {"term": "reference", "target": role}},
        {"term": "binding", "name": "compensation", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
        {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "constraint", "value": {"term": "reference", "target": binder}}
    ]);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let finish = protocol_position(&package, "obligation");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] =
        json!({"term": "reference", "target": binder});
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("repeat body binder must not escape to finish");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::BinderScope { stage, .. })
        if stage.as_ref() == "finish"));
}

/// Trace: FR-038-AC-291
#[trace("TC-048")]
#[test]
fn compensation_retry_and_recovery_read_captures_but_bar_over() {
    let (mut package, _, compensation) = package_with_admitted_compensation();
    let clause = clause_position(&package);
    let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let registration = package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][5]
        ["value"]["members"][0]["members"][0]["value"]["target"]
        .clone();
    let recovery = package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][12]
        ["value"]["members"][0]["value"]["target"]
        .clone();
    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][10]["value"]["members"]
        [2]["value"] = json!({"term": "reference", "target": registration});
    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][12]["value"]["members"]
        [1]["value"] = json!({"term": "reference", "target": recovery});
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][10]["value"]["members"]
        [2]["value"] = json!({"term": "reference", "target": over});
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("retry relation must bar over");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible)
    );
    assert_eq!(
        refusal.protocol_detail.as_deref(),
        Some(&CheckedProtocolRefusalDetail::ModelStateRead {
            slot: "retry.relation".into()
        })
    );

    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][10]["value"]["members"]
        [2]["value"] = json!({"term": "reference", "target": registration});
    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][12]["value"]["members"]
        [1]["value"] = json!({"term": "reference", "target": over});
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("recovery predicate must bar over");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible)
    );
    assert_eq!(
        refusal.protocol_detail.as_deref(),
        Some(&CheckedProtocolRefusalDetail::ModelStateRead {
            slot: "recovery.predicate".into()
        })
    );
}

fn clause_position(package: &Value) -> usize {
    package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "protocol" && node["semantic_form"] == "protocol_clause"
        })
        .expect("protocol clause")
}

pub(super) fn admitted_object_owned_protocol_families() -> Value {
    let mut package = v2_all_families();
    let clause = clause_position(&package);
    let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let over_position = node_position_for_key(&package, &over);
    let object = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
        .expect("object type")["node_id"]
        .clone();
    let object_position = node_position_for_key(&package, &object);
    let reference_body = json!({"term": "aggregate", "members": [
        {"term": "reference", "target": object}
    ]});
    let reference = node_id(&structural_key(
        "composite_type",
        "reference",
        None,
        &reference_body,
    ));
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": reference, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "composite_type", "semantic_form": "reference",
            "semantic_type": reference, "dependencies": [object],
            "occurrences": [{"role": "type", "ordinal": 0}],
            "body": reference_body
        }));
    package["semantic_graph"]["nodes"][over_position]["semantic_type"] = reference.clone();
    package["semantic_graph"]["nodes"][over_position]["dependencies"] = json!([]);
    let over_key = node_id("fixture/protocol-body/object-over-parameter");
    reassign_node_id(&mut package, &over, &over_key);
    package["semantic_graph"]["nodes"][clause]["node_id"]["path"]
        .as_array_mut()
        .expect("protocol clause path")
        .push(json!({"node": object_position}));
    package["semantic_graph"]["nodes"][clause]["owner_model"] = object.clone();
    let dependencies = package["semantic_graph"]["nodes"][clause]["dependencies"]
        .as_array_mut()
        .expect("dependencies");
    dependencies.push(object);
    dependencies.sort_by_key(checked_node_id);
    let finish = protocol_position(&package, "obligation");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] = json!({
        "term": "literal", "type": node_id(&family_key("aaaa")),
        "value_kind": "boolean", "value": true
    });
    settle_after_structural_rekey(&mut package);
    package
}

/// Trace: FR-064-AC-3, FR-064-AC-4, FR-064-AC-6
#[trace("FR-064-AC-3", "FR-064-AC-6")]
#[test]
fn protocol_owner_edge_has_closed_wire_presence_and_local_shape() {
    let package = admitted_object_owned_protocol_families();
    let position = clause_position(&package);
    let baseline = read(&package);
    assert!(
        matches!(baseline, CheckedPackageV2ReadResult::Admitted(_)),
        "baseline {baseline:?}"
    );

    let mut absent = package.clone();
    absent["semantic_graph"]["nodes"][position]
        .as_object_mut()
        .expect("clause")
        .remove("owner_model");
    assert_eq!(
        read(&absent),
        refusal(
            CheckedPackageRefusalCode::MalformedWire,
            &format!("/semantic_graph/nodes/{position}")
        )
    );

    let mut forbidden = package.clone();
    forbidden["semantic_graph"]["nodes"][0]["owner_model"] =
        package["semantic_graph"]["nodes"][position]["owner_model"].clone();
    assert_eq!(
        read(&forbidden),
        refusal(
            CheckedPackageRefusalCode::MalformedWire,
            "/semantic_graph/nodes/0/owner_model"
        )
    );

    let mut external = package;
    let package_name = external["name"].clone();
    let target = external["semantic_graph"]["nodes"][position]["owner_model"].clone();
    external["semantic_graph"]["nodes"][position]["owner_model"] = json!({
        "package": package_name,
        "node": target,
    });
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&external) else {
        panic!("external owner key must fail closed wire decoding");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|p| p.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/owner_model").as_str())
    );

    let mut package = admitted_object_owned_protocol_families();
    let position = clause_position(&package);
    package["semantic_graph"]["nodes"][position]["owner_model"] = node_id(&family_key("1010"));
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("namespace node must not own a protocol clause");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|p| p.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/owner_model").as_str())
    );
}

/// Trace: FR-038-AC-629
#[trace("FR-038-AC-629")]
#[test]
fn protocol_owner_retarget_with_stale_key_path_refuses_and_updated_path_admits() {
    const OTHER_MODEL: &str = "ix://test/families/Other";

    let mut package = admitted_object_owned_protocol_families();
    let mut model_document = family_model_document();
    model_document["types"]
        .as_array_mut()
        .expect("model types")
        .push(json!({
            "identity": OTHER_MODEL,
            "displayName": "Other",
            "kind": {"module": "test/families", "name": "entity"},
            "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
            "supertypes": [], "fields": [], "operations": [],
        }));

    let other_id = json!({
        "package": "test/families",
        "path": ["model", "object_type", OTHER_MODEL],
        "ordinal": 0,
    });
    let other_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": other_id,
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "model",
            "semantic_form": "object_type",
            "semantic_type": other_id,
            "dependencies": [],
            "occurrences": [{"role": "generated", "ordinal": 0}],
            "owner": model_owner("test/families", OTHER_MODEL),
            "body": {"term": "aggregate", "members": []},
        }));
    settle(&mut package);

    let evidence = evidence_with_document(&package, "test/families", &model_document);
    let baseline = read_with_model(&package, &evidence);
    assert!(
        matches!(baseline, CheckedPackageV2ReadResult::Admitted(_)),
        "the original owner and matching path admit before mutation: {baseline:?}"
    );

    let clause = clause_position(&package);
    let original_owner = package["semantic_graph"]["nodes"][clause]["owner_model"].clone();
    let original_owner_position = node_position_for_key(&package, &original_owner);
    assert_eq!(
        package["semantic_graph"]["nodes"][clause]["node_id"]["path"]
            .as_array()
            .and_then(|path| path.last()),
        Some(&json!({"node": original_owner_position})),
        "settle preserves the clause owner's graph-index path segment"
    );
    let resolved_clause = resolved_fixture_id(
        &package["semantic_graph"]["nodes"][clause]["node_id"],
        package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes"),
    );
    let resolved_owner_segment = filament_contract_model::CheckedNodePathSegment::Node(
        std::sync::Arc::new(structural_fixture_id(&original_owner)),
    );
    assert_eq!(
        resolved_clause.path.last(),
        Some(&resolved_owner_segment),
        "the clause's resolved Index segment names the owner's structural key"
    );
    let mut stale = package.clone();
    stale["semantic_graph"]["nodes"][clause]["owner_model"] = other_id.clone();
    let dependencies = stale["semantic_graph"]["nodes"][clause]["dependencies"]
        .as_array_mut()
        .expect("dependencies");
    dependencies.retain(|dependency| dependency != &original_owner);
    dependencies.push(other_id.clone());
    dependencies.sort_by_key(checked_node_id);
    settle(&mut stale);

    let CheckedPackageV2ReadResult::Refused(refusal) = read_with_model(&stale, &evidence) else {
        panic!("retargeting the owner and dependency but keeping the old path must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidPackage,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::StaleNodeKey),
        "{refusal:?}"
    );
    assert_eq!(
        serde_json::to_value(refusal.cause).expect("cause tag serializes"),
        json!("stale-node-key")
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{clause}/owner_model").as_str()),
        "{refusal:?}"
    );
    let clause_key = checked_node_id(&stale["semantic_graph"]["nodes"][clause]["node_id"]);
    assert_eq!(refusal.locus.as_ref(), Some(&clause_key), "{refusal:?}");

    // The same retargeted clause on its declaration path alone carries no
    // operand that names the new owner.
    let mut bare = stale;
    bare["semantic_graph"]["nodes"][clause]["node_id"]["path"]
        .as_array_mut()
        .expect("owner operand path")
        .pop()
        .expect("owner operand segment");
    settle_after_structural_rekey(&mut bare);
    let clause = clause_position(&bare);
    assert_eq!(
        bare["semantic_graph"]["nodes"][clause]["node_id"]["path"],
        json!(["Example", "OrderFlow"])
    );
    assert_eq!(
        bare["semantic_graph"]["nodes"][clause]["owner_model"],
        other_id
    );
    assert_stale_owner_refusal(&bare, read_with_model(&bare, &evidence));
    let clause = clause_position(&package);

    let mut updated = package;
    updated["semantic_graph"]["nodes"][clause]["owner_model"] = other_id.clone();
    let dependencies = updated["semantic_graph"]["nodes"][clause]["dependencies"]
        .as_array_mut()
        .expect("dependencies");
    dependencies.retain(|dependency| dependency != &original_owner);
    dependencies.push(other_id);
    dependencies.sort_by_key(checked_node_id);
    updated["semantic_graph"]["nodes"][clause]["node_id"]["path"]
        .as_array_mut()
        .expect("owner operand path")
        .last_mut()
        .expect("owner operand segment")
        .clone_from(&json!({"node": other_position}));
    settle(&mut updated);
    let updated_result = read_with_model(&updated, &evidence);
    assert!(
        matches!(updated_result, CheckedPackageV2ReadResult::Admitted(_)),
        "updating the owner operand segment to the new owner admits: {updated_result:?}"
    );
}

/// Requires the owner-edge refusal at the clause's `owner_model`, with the
/// clause as graph-node locus.
fn assert_stale_owner_refusal(package: &Value, result: CheckedPackageV2ReadResult) {
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("an owner edge the clause path does not name refuses: {result:?}");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidPackage,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::StaleNodeKey),
        "{refusal:?}"
    );
    let clause = clause_position(package);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{clause}/owner_model").as_str()),
        "{refusal:?}"
    );
    let clause_key = checked_node_id(&package["semantic_graph"]["nodes"][clause]["node_id"]);
    assert_eq!(refusal.locus.as_ref(), Some(&clause_key), "{refusal:?}");
}

#[trace("TC-048", "FR-038-AC-629")]
#[test]
fn protocol_owner_declaration_only_path_refuses() {
    let mut package = admitted_object_owned_protocol_families();
    let admitted = read(&package);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "the clause admits on its owner operand path: {admitted:?}"
    );

    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["node_id"]["path"]
        .as_array_mut()
        .expect("protocol clause path")
        .pop()
        .expect("owner operand segment");
    settle_after_structural_rekey(&mut package);
    let clause = clause_position(&package);
    assert_eq!(
        package["semantic_graph"]["nodes"][clause]["node_id"]["path"],
        json!(["Example", "OrderFlow"])
    );

    assert_stale_owner_refusal(&package, read(&package));
}

#[trace("TC-048", "FR-038-AC-629")]
#[test]
fn protocol_owner_dependency_position_operand_refuses() {
    let (name, dependency) =
        admitted_dependency(&dependency_selection_package("test/owner-library"));
    let mut package = admitted_object_owned_protocol_families();
    package["lock"]["dependency_selections"] = json!([{"identity": name}]);
    settle_after_structural_rekey(&mut package);
    let mut wire = wire_form(&package);
    let selected = read_with_dependencies(&wire, &[(name.as_str(), &dependency)]);
    assert!(
        matches!(selected, CheckedPackageV2ReadResult::Admitted(_)),
        "the package admits with the selected dependency: {selected:?}"
    );

    // The clause's own `node_id` slot now names a dependency position.
    let clause = clause_position(&wire);
    let slot = wire["semantic_graph"]["nodes"][clause]["node_id"]["path"][2]["operand"]
        .as_u64()
        .expect("owner operand slot");
    let slot = usize::try_from(slot).expect("slot fits usize");
    wire["semantic_graph"]["operand_rows"][clause][slot] = json!({"package": name, "node": 0});

    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with_dependencies(&wire, &[(name.as_str(), &dependency)])
    else {
        panic!("an owner operand naming a dependency position refuses");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::MalformedWire,
        "{refusal:?}"
    );
    assert_eq!(refusal.cause, None, "{refusal:?}");
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{clause}/node_id/path/2/operand").as_str()),
        "{refusal:?}"
    );
}

#[trace("TC-048", "FR-038-AC-629")]
#[test]
fn protocol_ownerless_clause_with_an_operand_refuses() {
    let mut package = admitted_protocol_families();
    let admitted = read(&package);
    assert!(
        matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
        "the ownerless clause admits on its declaration path: {admitted:?}"
    );

    let clause = clause_position(&package);
    let unowned = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
    assert_eq!(unowned["path"], json!(["Example", "OrderFlow"]));
    let boolean = node_position_for_key(&package, &node_id(&family_key("aaaa")));
    let mut extended = unowned.clone();
    extended["path"]
        .as_array_mut()
        .expect("protocol clause path")
        .push(json!({"node": boolean}));
    reassign_node_id(&mut package, &unowned, &extended);

    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("an ownerless clause with an operand refuses");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidPackage,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DeclarationNominalMismatch),
        "{refusal:?}"
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{clause}/node_id/path").as_str()),
        "{refusal:?}"
    );
}

#[trace("TC-048", "FR-038-AC-629")]
#[test]
fn fspec_object_owned_clause_admits_on_its_owner_operand_path() {
    let proposal = match std::env::var_os("FILAMENT_SPECIFICATION_DIR") {
        Some(root) => std::path::PathBuf::from(root).join("proposals/checked-package-v2"),
        None if std::env::var_os("FSPEC_CONFORMANCE").is_none() => return,
        None => panic!("FILAMENT_SPECIFICATION_DIR required for owner conformance"),
    };
    let fixtures = proposal.join("fixtures");
    let mut package = fspec_inputs::read_json(&fixtures.join("positive-all-families.json"))
        .expect("published package");
    fspec_inputs::supply_positive_function_check_mode(&mut package);
    let evidence = fspec_inputs::evidence_for_published(
        &package,
        "positive-all-families.json",
        &proposal.join(fspec_inputs::DOMAIN_DOCUMENT),
        true,
        None,
        &fixtures,
    )
    .expect("published evidence");

    let result = read_with_model(&package, &evidence);
    let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
        panic!("the published owned clause admits: {result:?}");
    };
    let clause = clause_position(&package);
    let node = admitted
        .graph()
        .node(clause)
        .expect("clause position exists");
    let resolved = admitted
        .resolve_node_held(clause, &node.resolved_node().node_id)
        .expect("the clause path resolves");
    let [CheckedNodePathSegment::Name(module), CheckedNodePathSegment::Name(declaration), CheckedNodePathSegment::Node(operand)] =
        resolved.path.as_slice()
    else {
        panic!("the declaration path and one owner operand: {resolved:?}");
    };
    assert_eq!([&**module, &**declaration], ["Example", "Handshake"]);
    let owner_path = |path: &[CheckedNodePathSegment]| {
        path.iter()
            .map(|segment| match segment {
                CheckedNodePathSegment::Name(name) => name.to_string(),
                other => panic!("the owner path holds an operand: {other:?}"),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        owner_path(&operand.path),
        ["model", "object_type", "ix://acme/orders/Order"]
    );
}

#[trace("TC-048", "FR-038-AC-629")]
#[test]
fn protocol_owner_path_longer_than_declaration_must_name_the_owner() {
    let package = admitted_object_owned_protocol_families();
    let clause = clause_position(&package);
    let boolean_position = node_position_for_key(&package, &node_id(&family_key("aaaa")));

    let mut other = package.clone();
    other["semantic_graph"]["nodes"][clause]["node_id"]["path"] =
        json!(["Example", "OrderFlow", {"node": boolean_position}]);
    settle_after_structural_rekey(&mut other);
    let clause = clause_position(&other);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&other) else {
        panic!("an operand naming a node other than the owner refuses");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::StaleNodeKey)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{clause}/owner_model").as_str())
    );

    let mut longer = package;
    longer["semantic_graph"]["nodes"][clause]["node_id"]["path"]
        .as_array_mut()
        .expect("protocol clause path")
        .push(json!({"node": boolean_position}));
    settle_after_structural_rekey(&mut longer);
    let clause = clause_position(&longer);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&longer) else {
        panic!("two segments past the declaration path refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DeclarationNominalMismatch)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{clause}/node_id/path").as_str())
    );
}

#[trace("TC-048", "FR-038-AC-629")]
#[test]
fn protocol_owner_clause_without_declaration_refuses_at_the_wire() {
    let package = admitted_object_owned_protocol_families();
    let clause = clause_position(&package);
    let owner = package["semantic_graph"]["nodes"][clause]["owner_model"].clone();
    let owner_operand = json!({"node": node_position_for_key(&package, &owner)});
    let boolean = node_id(&family_key("aaaa"));
    let other_operand = json!({"node": node_position_for_key(&package, &boolean)});

    for last in [Some(owner_operand), Some(other_operand), None] {
        let mut undeclared = package.clone();
        let node = &mut undeclared["semantic_graph"]["nodes"][clause];
        node.as_object_mut()
            .expect("protocol clause")
            .remove("declaration")
            .expect("clause declaration");
        let path = node["node_id"]["path"]
            .as_array_mut()
            .expect("protocol clause path");
        path.pop().expect("owner operand segment");
        // With no operand the path ends in a name.
        path.extend(last);
        settle_after_structural_rekey(&mut undeclared);
        let clause = clause_position(&undeclared);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&undeclared) else {
            panic!("an owned clause without a declaration refuses");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::MalformedWire,
            "{refusal:?}"
        );
        assert_eq!(refusal.cause, None, "{refusal:?}");
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("/semantic_graph/nodes/{clause}").as_str()),
            "{refusal:?}"
        );
    }
}

/// Trace: FR-064-AC-7
#[trace("FR-064-AC-7")]
#[test]
fn ownerless_protocol_clause_over_a_bounded_integer_is_admitted() {
    let boolean = admitted_protocol_families();
    assert!(
        matches!(read(&boolean), CheckedPackageV2ReadResult::Admitted(_)),
        "ownerless Boolean over should admit"
    );

    let mut package = admitted_protocol_families();
    let clause = clause_position(&package);
    let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let bounded = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["node_tag"] == "bounded_domain" && node["semantic_form"] == "integer_range"
        })
        .expect("bounded integer type")["node_id"]
        .clone();
    let over_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == over)
        .expect("over parameter");
    package["semantic_graph"]["nodes"][over_position]["semantic_type"] = bounded.clone();
    let over_key = node_id("fixture/protocol-body/structural_key/2426");
    reassign_node_id(&mut package, &over, &over_key);
    let object_owner = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
        .expect("object type")["node_id"]
        .clone();
    let mut owner_on_non_object = package.clone();
    owner_on_non_object["semantic_graph"]["nodes"][clause]["owner_model"] = object_owner;
    settle(&mut owner_on_non_object);
    let owner_on_non_object_result = read(&owner_on_non_object);
    assert!(
        matches!(
            &owner_on_non_object_result,
            CheckedPackageV2ReadResult::Refused(ref refusal)
                if refusal.code == CheckedPackageRefusalCode::MalformedWire
        ),
        "owner_model on non-object over must refuse: {owner_on_non_object_result:?}"
    );
    let finish = protocol_position(&package, "obligation");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] = json!({
        "term": "literal", "type": node_id(&family_key("aaaa")),
        "value_kind": "boolean", "value": true
    });
    package["semantic_graph"]["nodes"][clause]
        .as_object_mut()
        .expect("protocol clause")
        .remove("owner_model");
    settle(&mut package);
    let result = read(&package);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "ownerless non-object clause should admit: {result:?}"
    );

    let mut malformed = package.clone();
    malformed["semantic_graph"]["nodes"][clause]["body"]["arguments"] = json!([]);
    settle(&mut malformed);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&malformed) else {
        panic!("ownerless non-object clause with malformed layout must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);

    let mut ownerless_bad_scope = v2_all_families();
    let capture = clause_parameter(&mut ownerless_bad_scope, "ownerless_capture", "1");
    let clause = clause_position(&ownerless_bad_scope);
    ownerless_bad_scope["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"] = json!({"term": "aggregate", "members": [{
        "term": "aggregate", "members": [
            {"term": "binding", "name": "binder", "value": {
                "term": "reference", "target": capture
            }},
            {"term": "binding", "name": "initializer", "value": {
                "term": "reference", "target": capture
            }}
        ]
    }]});
    settle(&mut ownerless_bad_scope);
    let ownerless_bad_scope_result = read(&ownerless_bad_scope);
    assert!(
        matches!(
            ownerless_bad_scope_result,
            CheckedPackageV2ReadResult::Refused(ref refusal)
                if refusal.code == CheckedPackageRefusalCode::MissingDeclaration
                    && refusal.cause == Some(CheckedPackageRefusalCause::MissingName)
        ),
        "ownerless admission still checks capture initializer scope: {ownerless_bad_scope_result:?}"
    );

    for (ordinal, form) in ["option", "sequence", "tuple", "record"]
        .into_iter()
        .enumerate()
    {
        let mut package = admitted_protocol_families();
        let clause = clause_position(&package);
        let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
            ["target"]
            .clone();
        let over_position = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["node_id"] == over)
            .expect("over parameter");
        let integer = node_id(&family_key("a3a3"));
        let boolean = node_id(&family_key("aaaa"));
        let (body, dependencies) = match form {
            "option" | "sequence" => (
                json!({"term": "aggregate", "members": [
                    {"term": "reference", "target": integer}
                ]}),
                vec![integer],
            ),
            "tuple" => (
                json!({"term": "aggregate", "members": [
                    {"term": "reference", "target": boolean},
                    {"term": "reference", "target": integer}
                ]}),
                vec![boolean, integer],
            ),
            "record" => (
                json!({"term": "aggregate", "members": [
                    {"term": "binding", "name": "count", "value": {
                        "term": "reference", "target": integer
                    }}
                ]}),
                vec![integer],
            ),
            _ => unreachable!("listed non-object type form"),
        };
        let type_key = node_id(&format!(
            "fixture/protocol-body/structural_key/non-object-{ordinal}"
        ));
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id": type_key,
                "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "composite_type", "semantic_form": form,
                "semantic_type": type_key, "dependencies": dependencies,
                "occurrences": [{"role": "type", "ordinal": 0}],
                "body": body
            }));
        package["semantic_graph"]["nodes"][over_position]["semantic_type"] = type_key.clone();
        let typed_over = node_id(&format!(
            "fixture/protocol-body/structural_key/non-object-over-{ordinal}"
        ));
        reassign_node_id(&mut package, &over, &typed_over);
        let finish = protocol_position(&package, "obligation");
        package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] = json!({
            "term": "literal", "type": node_id(&family_key("aaaa")),
            "value_kind": "boolean", "value": true
        });
        package["semantic_graph"]["nodes"][clause]
            .as_object_mut()
            .expect("protocol clause")
            .remove("owner_model");
        settle(&mut package);
        let result = read(&package);
        assert!(
            matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
            "ownerless non-object over type {form} should admit: {result:?}"
        );

        let selected_object = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
            .expect("selected object type")["node_id"]
            .clone();
        package["semantic_graph"]["nodes"][clause]["owner_model"] = selected_object.clone();
        package["semantic_graph"]["nodes"][clause]["dependencies"]
            .as_array_mut()
            .expect("dependencies")
            .push(selected_object);
        package["semantic_graph"]["nodes"][clause]["dependencies"]
            .as_array_mut()
            .expect("dependencies")
            .sort_by_key(checked_node_id);
        settle(&mut package);
        assert!(
            matches!(
                read(&package),
                CheckedPackageV2ReadResult::Refused(ref refusal)
                    if refusal.code == CheckedPackageRefusalCode::MalformedWire
            ),
            "owner edge on non-object over type {form} must refuse"
        );
    }

    for (ordinal, form) in [
        "text_bounds",
        "decimal_range",
        "rational_range",
        "float_rounding",
        "collection_bounds",
    ]
    .into_iter()
    .enumerate()
    {
        let mut package = admitted_protocol_families();
        let clause = clause_position(&package);
        let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
            ["target"]
            .clone();
        let over_position = node_position_for_key(&package, &over);
        let bounded = protocol_bounded_domain(&mut package, form);
        package["semantic_graph"]["nodes"][over_position]["semantic_type"] = bounded;
        reassign_node_id(
            &mut package,
            &over,
            &node_id(&format!("fixture/protocol-body/ownerless-over-{ordinal}")),
        );
        let finish = protocol_position(&package, "obligation");
        package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] = json!({
            "term": "literal", "type": node_id(&family_key("aaaa")),
            "value_kind": "boolean", "value": true
        });
        settle(&mut package);
        assert!(
            matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
            "ownerless non-object over bounded_domain/{form} should admit"
        );

        let selected_object = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
            .expect("selected object type")["node_id"]
            .clone();
        package["semantic_graph"]["nodes"][clause]["owner_model"] = selected_object.clone();
        package["semantic_graph"]["nodes"][clause]["dependencies"]
            .as_array_mut()
            .expect("dependencies")
            .push(selected_object);
        package["semantic_graph"]["nodes"][clause]["dependencies"]
            .as_array_mut()
            .expect("dependencies")
            .sort_by_key(checked_node_id);
        settle(&mut package);
        assert!(
            matches!(read(&package), CheckedPackageV2ReadResult::Refused(_)),
            "an owner edge on non-object over bounded_domain/{form} must refuse"
        );
    }
}

/// Trace: FR-064-AC-8
#[trace("FR-064-AC-8")]
#[test]
fn protocol_owner_requirement_follows_indirect_object_over_types() {
    for (ordinal, form) in ["reference", "option", "sequence"].into_iter().enumerate() {
        let mut package = admitted_protocol_families();
        let clause = clause_position(&package);
        let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
            ["target"]
            .clone();
        let over_position = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["node_id"] == over)
            .expect("over parameter");
        let object_type = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
            .expect("object type")["node_id"]
            .clone();
        let body = json!({"term": "aggregate", "members": [
            {"term": "reference", "target": object_type}
        ]});
        let type_key = node_id(&structural_key("composite_type", form, None, &body));
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id": type_key,
                "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "composite_type", "semantic_form": form,
                "semantic_type": type_key, "dependencies": [object_type],
                "occurrences": [{"role": "type", "ordinal": 0}],
                "body": body
            }));
        package["semantic_graph"]["nodes"][over_position]["semantic_type"] = type_key.clone();
        let typed_over = node_id(&format!(
            "fixture/protocol-body/structural_key/indirect-over-{ordinal}"
        ));
        reassign_node_id(&mut package, &over, &typed_over);
        package["semantic_graph"]["nodes"][clause]["owner_model"] = object_type.clone();
        let object_type_position = node_position_for_key(&package, &object_type);
        package["semantic_graph"]["nodes"][clause]["node_id"]["path"]
            .as_array_mut()
            .expect("protocol clause path")
            .push(json!({"node": object_type_position}));
        let finish = protocol_position(&package, "obligation");
        package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] = json!({
            "term": "literal", "type": node_id(&family_key("aaaa")),
            "value_kind": "boolean", "value": true
        });
        settle(&mut package);
        let result = read(&package);
        assert!(
            matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
            "owner edge should admit indirect object over type {form}: {result:?}"
        );

        let other_identity = "ix://test/families/Other";
        let other_id = structural_id(
            "test/families",
            vec![json!("model"), json!("object_type"), json!(other_identity)],
            0,
        );
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id": other_id, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "model", "semantic_form": "object_type",
                "semantic_type": other_id, "dependencies": [],
                "occurrences": [{"role": "type", "ordinal": 0}],
                "owner": {"kind": "model", "identity": "test/families", "node": other_identity},
                "body": {"term": "aggregate", "members": []}
            }));
        package["semantic_graph"]["nodes"][clause]["owner_model"] = other_id.clone();
        let other_position = node_position_for_key(&package, &other_id);
        package["semantic_graph"]["nodes"][clause]["node_id"]["path"]
            .as_array_mut()
            .expect("protocol clause path")
            .last_mut()
            .expect("owner operand segment")
            .clone_from(&json!({"node": other_position}));
        package["semantic_graph"]["nodes"][clause]["dependencies"]
            .as_array_mut()
            .expect("dependencies")
            .push(other_id);
        package["semantic_graph"]["nodes"][clause]["dependencies"]
            .as_array_mut()
            .expect("dependencies")
            .sort_by_key(checked_node_id);
        settle(&mut package);
        let mut document = family_model_document();
        document["types"]
            .as_array_mut()
            .expect("types")
            .push(json!({
                "identity": other_identity, "displayName": "Other",
                "kind": {"module": "test/families", "name": "entity"},
                "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
                "supertypes": [], "fields": [], "operations": []
            }));
        let evidence = evidence_with_document(&package, "test/families", &document);
        let other_owner_result = crate::read_and_account(
            &canonical(&package),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        );
        assert!(
            matches!(other_owner_result, CheckedPackageV2ReadResult::Admitted(_)),
            "owner edge to another selected object type must remain authoritative: {other_owner_result:?}"
        );

        let mut ownerless = package.clone();
        ownerless["semantic_graph"]["nodes"][clause]
            .as_object_mut()
            .expect("protocol clause")
            .remove("owner_model");
        settle(&mut ownerless);
        let ownerless_evidence = evidence_with_document(&ownerless, "test/families", &document);
        let ownerless_result = crate::read_and_account(
            &canonical(&ownerless),
            CheckedPackageReadLimits::bounded(),
            &ownerless_evidence,
        );
        let CheckedPackageV2ReadResult::Refused(refusal) = ownerless_result else {
            panic!("ownerless indirect object over type {form} must refuse");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
    }
}

/// Trace: FR-064-AC-7
#[trace("FR-064-AC-7")]
#[test]
fn ownerless_protocol_clause_over_a_model_record_is_admitted() {
    let identity = "ix://test/families/Parts";
    let record_id = structural_id(
        "test/families",
        vec![json!("model"), json!("record_value_type"), json!(identity)],
        0,
    );
    let mut package = admitted_protocol_families();
    let clause = clause_position(&package);
    let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let over_position = node_position_for_key(&package, &over);
    let mut record = selected_interface_model_node();
    record["semantic_form"] = json!("record_value_type");
    record["node_id"] = serde_json::to_value(&record_id).expect("record id");
    record["semantic_type"] = record["node_id"].clone();
    record["owner"]["node"] = json!(identity);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(record);
    package["semantic_graph"]["nodes"][over_position]["semantic_type"] =
        serde_json::to_value(&record_id).expect("record id");
    let typed_over = node_id("fixture/protocol-body/model-record-over");
    reassign_node_id(&mut package, &over, &typed_over);
    package["semantic_graph"]["nodes"][clause]
        .as_object_mut()
        .expect("protocol clause")
        .remove("owner_model");
    let finish = protocol_position(&package, "obligation");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] = json!({
        "term": "literal", "type": node_id(&family_key("aaaa")),
        "value_kind": "boolean", "value": true
    });
    settle(&mut package);

    let mut document = family_model_document();
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": "test/families", "name": "record"},
            "construct": {"meaning": "filament.meaning.model.record-value-type/v1"}
        }));
    document["types"]
        .as_array_mut()
        .expect("types")
        .push(json!({
            "identity": identity, "displayName": "Parts",
            "kind": {"module": "test/families", "name": "record"},
            "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
            "supertypes": [], "fields": [], "operations": []
        }));
    let evidence = evidence_with_document(&package, "test/families", &document);
    let result = crate::read_and_account(
        &canonical(&package),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    );
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "ownerless clause over a selected model record should admit: {result:?}"
    );
}

/// Trace: FR-064-AC-3, FR-064-AC-4
#[trace("FR-064-AC-3")]
#[test]
fn protocol_owner_dependency_precedes_key_and_target_meaning() {
    let mut package = admitted_object_owned_protocol_families();
    let position = clause_position(&package);
    let owner = package["semantic_graph"]["nodes"][position]["owner_model"].clone();
    package["semantic_graph"]["nodes"][position]["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .retain(|entry| entry != &owner);
    refresh_identity(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("missing owner dependency must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|p| p.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/dependencies").as_str())
    );

    for duplicate in [true, false] {
        let mut package = admitted_object_owned_protocol_families();
        let position = clause_position(&package);
        let entries = package["semantic_graph"]["nodes"][position]["dependencies"]
            .as_array_mut()
            .expect("dependencies");
        if duplicate {
            entries.push(owner.clone());
        } else {
            entries.reverse();
        }
        refresh_identity(&mut package);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
            panic!("duplicate or out-of-order owner dependency must refuse");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|p| p.as_str()),
            Some(format!("/semantic_graph/nodes/{position}/dependencies").as_str())
        );
    }

    let mut package = admitted_object_owned_protocol_families();
    let position = clause_position(&package);
    package["semantic_graph"]["nodes"][position]["owner_model"] = node_id(&family_key("aaaa"));
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("non-model owner target must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|p| p.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/owner_model").as_str())
    );
}

/// Trace: FR-064-AC-3, FR-064-AC-4
#[trace("FR-064-AC-3")]
#[test]
fn protocol_owner_or_extra_dependency_refuses_at_graph_join() {
    for omit_owner in [true, false] {
        let mut package = admitted_object_owned_protocol_families();
        let position = clause_position(&package);
        let owner = package["semantic_graph"]["nodes"][position]["owner_model"].clone();
        let extra = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .map(|node| &node["node_id"])
            .find(|id| {
                !package["semantic_graph"]["nodes"][position]["dependencies"]
                    .as_array()
                    .expect("dependencies")
                    .contains(id)
            })
            .expect("unreferenced local node")
            .clone();
        let dependencies = package["semantic_graph"]["nodes"][position]["dependencies"]
            .as_array_mut()
            .expect("dependencies");
        if omit_owner {
            dependencies.retain(|id| id != &owner);
        } else {
            dependencies.push(extra);
            dependencies.sort_by_key(checked_node_id);
        }
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
            panic!("owner or extra dependency must refuse at the graph join");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            "omit_owner={omit_owner}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("/semantic_graph/nodes/{position}/dependencies").as_str())
        );
    }

    let mut package = admitted_object_owned_protocol_families();
    let position = clause_position(&package);
    let body_target = package["semantic_graph"]["nodes"][position]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    package["semantic_graph"]["nodes"][position]["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .retain(|id| id != &body_target);
    refresh_identity(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("unlisted body reference must refuse at the dependency join");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(refusal.cause, None);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/dependencies").as_str())
    );
}

/// Trace: FR-064-AC-2, FR-064-AC-4
#[trace("FR-064-AC-4")]
#[test]
fn protocol_owner_retarget_to_selected_non_object_model_refuses() {
    let mut package = admitted_object_owned_protocol_families();
    let position = clause_position(&package);
    let old_key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    let old_owner = package["semantic_graph"]["nodes"][position]["owner_model"].clone();
    let second_model = selected_interface_model_node();
    let second_key = second_model["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(second_model);
    package["semantic_graph"]["nodes"][position]["owner_model"] = second_key.clone();
    settle(&mut package);
    assert_eq!(
        package["semantic_graph"]["nodes"][position]["node_id"],
        old_key
    );
    assert_ne!(
        package["semantic_graph"]["nodes"][position]["owner_model"],
        old_owner
    );
    let result = read(&package);
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("selected interface model must not own a protocol clause: {result:?}");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/owner_model").as_str())
    );
}

/// Trace: FR-064-AC-4
#[trace("FR-064-AC-4")]
#[test]
fn protocol_owner_selected_state_machine_and_record_value_type_refuse_at_edge() {
    for (label, form, meaning) in [
        (
            "state machine",
            "state_machine",
            "filament.meaning.model.state-machine/v1",
        ),
        (
            "record value type",
            "record_value_type",
            "filament.meaning.model.record-value-type/v1",
        ),
    ] {
        let mut package = admitted_object_owned_protocol_families();
        let mut document = family_model_document();
        document["constructs"][1]["construct"]["meaning"] = json!(meaning);
        if form == "state_machine" {
            let owner = document["types"][1]["identity"]
                .as_str()
                .expect("interface identity")
                .to_owned();
            document["types"][1]["operations"] = json!([{
                "identity":format!("{owner}/toggle"), "name":"toggle", "params":[]
            }]);
            document["types"][1]["states"] = json!([{
                "identity":format!("{owner}/open"), "name":"open"
            }]);
            document["types"][1]["transitions"] = json!([{
                "identity":format!("{owner}/transition"),
                "from":format!("{owner}/open"), "to":format!("{owner}/open"),
                "trigger":format!("{owner}/toggle"), "emits":[]
            }]);
        }

        let mut declaration = selected_interface_model_node();
        declaration["semantic_form"] = json!(form);
        let target = node_id(&format!("fixture/protocol-body/non-object-owner/{form}"));
        declaration["node_id"] = target.clone();
        declaration["semantic_type"] = target.clone();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(declaration);
        settle(&mut package);

        let evidence = evidence_with_document(&package, "test/families", &document);
        let baseline = read_with_model(&package, &evidence);
        assert!(
            matches!(baseline, CheckedPackageV2ReadResult::Admitted(_)),
            "{label} selected document must admit before retargeting: {baseline:?}"
        );

        let clause = clause_position(&package);
        package["semantic_graph"]["nodes"][clause]["owner_model"] = target;
        settle(&mut package);
        let CheckedPackageV2ReadResult::Refused(refusal) = read_with_model(&package, &evidence)
        else {
            panic!("selected {label} must refuse at protocol owner edge");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidModelBinding,
            "{label}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            "{label}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("/semantic_graph/nodes/{clause}/owner_model").as_str()),
            "{label}"
        );
    }
}

/// Trace: FR-064-AC-4
#[trace("FR-064-AC-4")]
#[test]
fn protocol_owner_unselected_object_refuses_at_target_before_clause() {
    let mut package = admitted_object_owned_protocol_families();
    let capture = clause_parameter(&mut package, "captured", "1");
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"] = json!([{"term": "aggregate", "members": [
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": capture}},
        {"term": "binding", "name": "initializer", "value": {"term": "reference", "target": capture}}
    ]}]);
    let mut unselected = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "object_type")
        .expect("selected object type")
        .clone();
    let unselected_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    unselected["node_id"] = node_id(&"f".repeat(64));
    unselected["semantic_type"] = unselected["node_id"].clone();
    unselected["owner"]["identity"] = json!("test/unselected");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(unselected.clone());
    package["semantic_graph"]["nodes"][clause]["owner_model"] = unselected["node_id"].clone();
    settle_after_structural_rekey(&mut package);

    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("unselected object target must refuse in graph owner join");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::MissingDeclaration,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MissingSelection)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{unselected_position}/node_id").as_str())
    );
    assert_eq!(
        refusal.locus.as_ref(),
        Some(
            &serde_json::from_value(
                package["semantic_graph"]["nodes"][unselected_position]["node_id"].clone()
            )
            .expect("target node id")
        )
    );
}

/// Trace: FR-064-AC-4
#[trace("FR-064-AC-4")]
#[test]
fn protocol_owner_selected_wrong_kinds_and_missing_target_refuse_at_edge() {
    let package = admitted_object_owned_protocol_families();
    for (label, target) in [
        ("source declaration", node_id(&family_key("8080"))),
        ("selected relation", node_id(&family_key("2020"))),
        (
            "model root",
            package["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .find(|node| node["semantic_form"] == "model_root")
                .expect("model root")["node_id"]
                .clone(),
        ),
        ("missing local target", node_id(&"f".repeat(64))),
    ] {
        let mut candidate = package.clone();
        let clause = clause_position(&candidate);
        candidate["semantic_graph"]["nodes"][clause]["owner_model"] = target;
        settle(&mut candidate);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&candidate) else {
            panic!("{label} must refuse at clause edge");
        };
        let (code, cause) = if label == "missing local target" {
            (
                CheckedPackageRefusalCode::MissingDeclaration,
                CheckedPackageRefusalCause::MissingName,
            )
        } else {
            (
                CheckedPackageRefusalCode::InvalidModelBinding,
                CheckedPackageRefusalCause::MalformedDeclaration,
            )
        };
        assert_eq!(refusal.code, code, "{label}");
        assert_eq!(refusal.cause, Some(cause), "{label}");
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("/semantic_graph/nodes/{clause}/owner_model").as_str()),
            "{label}"
        );
    }
}

/// Trace: FR-064-AC-4
#[trace("FR-064-AC-4")]
#[test]
fn protocol_owner_wrong_kind_precedes_same_clause_capture_scope() {
    let mut package = admitted_object_owned_protocol_families();
    let capture = clause_parameter(&mut package, "captured", "1");
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"] = json!([{"term": "aggregate", "members": [
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": capture}},
        {"term": "binding", "name": "initializer", "value": {"term": "reference", "target": capture}}
    ]}]);
    package["semantic_graph"]["nodes"][clause]["owner_model"] = node_id(&family_key("1616"));
    settle(&mut package);

    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("wrong-kind owner must refuse before capture scope");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{clause}/owner_model").as_str())
    );
}

/// Trace: FR-064-AC-3
#[trace("FR-064-AC-3")]
#[test]
fn owner_edge_on_ownerless_clause_precedes_protocol_role_validation() {
    let (mut package, role) = package_with_member_role_on(admitted_protocol_families());
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][role]["body"]["arguments"][0]["value"]["target"] =
        node_id(&family_key("a4a4"));
    package["semantic_graph"]["nodes"][clause]["owner_model"] = node_id(&family_key("1515"));
    settle(&mut package);

    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("owner edge on a non-object over clause must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{clause}").as_str())
    );
    let role_target =
        package["semantic_graph"]["nodes"][role]["body"]["arguments"][0]["value"]["target"].clone();
    package["semantic_graph"]["nodes"][clause]
        .as_object_mut()
        .expect("clause")
        .remove("owner_model");
    settle(&mut package);
    let role_refusal = read(&package);
    let CheckedPackageV2ReadResult::Refused(role_refusal) = role_refusal else {
        panic!("the role target still has an independent refusal");
    };
    assert_eq!(
        role_refusal.code,
        CheckedPackageRefusalCode::InvalidModelBinding,
        "target={role_target}"
    );
    assert_eq!(
        role_refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        role_refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{role}/body/arguments/0/value/target").as_str())
    );
}

fn append_duplicate_clause(package: &mut Value, body: Value) -> (usize, Value) {
    let original = clause_position(package);
    let dependencies = package["semantic_graph"]["nodes"][original]["dependencies"]
        .as_array()
        .expect("dependencies")
        .iter()
        .map(|id| id["path"][0].as_str().expect("digest").to_owned())
        .collect::<Vec<_>>();
    let mut duplicate = protocol_named_node(
        "protocol_clause",
        &["Example", "OrderFlow"],
        body,
        &dependencies,
    );
    duplicate["node_id"]["ordinal"] = json!(1);
    let key = duplicate["node_id"].clone();
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(duplicate);
    settle(package);
    (position, key)
}

fn clause_parameter(package: &mut Value, name: &str, level: &str) -> Value {
    let over = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["node_tag"] == "value"
                && node["semantic_form"] == "parameter"
                && node["body"]["members"][0]["value"]["value"] == "over"
        })
        .expect("over parameter")
        .clone();
    let mut parameter = over;
    parameter["body"]["members"][0]["value"]["value"] = json!(name);
    parameter["body"]["members"][1]["value"]["value"] = json!(level);
    let key = format!("fixture/protocol-body/clause-parameter/{name}/{level}");
    parameter["node_id"] = node_id(&key);
    let target = parameter["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(parameter);
    target
}

fn retarget_parameter_to_object_reference(package: &mut Value, target: &Value) -> Value {
    let object = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
        .expect("object type")["node_id"]
        .clone();
    let body = json!({"term": "aggregate", "members": [
        {"term": "reference", "target": object}
    ]});
    let reference = node_id(&structural_key("composite_type", "reference", None, &body));
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": reference, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "composite_type", "semantic_form": "reference",
            "semantic_type": reference, "dependencies": [object],
            "occurrences": [{"role": "type", "ordinal": 0}], "body": body,
        }));
    let position = node_position_for_key(package, target);
    package["semantic_graph"]["nodes"][position]["semantic_type"] = reference;
    let updated = node_id("fixture/protocol-body/object-reference-binder");
    reassign_node_id(package, target, &updated);
    updated
}

fn relevel_parameter(package: &mut Value, target: &Value, level: usize) -> Value {
    let mut parameter = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_id"] == *target)
        .expect("parameter target")
        .clone();
    assert_eq!(parameter["semantic_form"], "parameter");
    parameter["body"]["members"][1]["value"]["value"] = json!(level.to_string());
    let key = format!(
        "fixture/protocol-body/relevel-parameter/{}/{}",
        target["path"][0].as_str().expect("parameter path"),
        level
    );
    parameter["node_id"] = node_id(&key);
    let target = parameter["node_id"].clone();
    if package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .any(|node| node["node_id"] == target)
    {
        return target;
    }
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(parameter);
    target
}

fn relevel_finish_binder(package: &mut Value, level: usize) {
    let finish = protocol_position(package, "obligation");
    let target = package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let replacement = relevel_parameter(package, &target, level);
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]["target"] =
        replacement;
}

fn temporal_clause(package: &Value) -> Value {
    package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "temporal" && node["semantic_form"] == "temporal_clause")
        .expect("temporal clause")
        .clone()
}

fn require_temporal(package: &mut Value, keys: &[Value]) {
    let clause = clause_position(package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][7]["value"]["members"] =
        Value::Array(
            keys.iter()
                .map(|key| json!({"term": "reference", "target": key}))
                .collect(),
        );
    settle(package);
}

/// Trace: FR-038-AC-324
#[trace("TC-048")]
#[test]
fn activation_relation_has_exact_origin_and_each_rows_without_extras() {
    let mut package = v2_all_families();
    let clause = clause_position(&package);
    let temporal = temporal_clause(&package)["node_id"].clone();
    let empty = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("base protocol should admit: {other:?}"),
    };
    assert!(empty.protocol_activation_relation().is_empty());

    require_temporal(&mut package, std::slice::from_ref(&temporal));
    let clause_key = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
    let expected = vec![CheckedProtocolActivationRow {
        clause: serde_json::from_value(clause_key).expect("clause key"),
        activation: CheckedProtocolActivation::Origin,
        required_temporal: serde_json::from_value(temporal.clone()).expect("temporal key"),
    }];
    let admitted = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("origin protocol should admit: {other:?}"),
    };
    let before = admitted.clone();
    assert_eq!(admitted.protocol_activation_relation(), expected);
    assert_eq!(admitted.protocol_activation_relation(), expected);
    assert_eq!(*admitted, *before);
    let equal = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("equal protocol should admit: {other:?}"),
    };
    assert_eq!(equal.protocol_activation_relation(), expected);

    let trigger = clause_parameter(&mut package, "opened", "1");
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][1]["value"]["members"] = json!([
        {"term": "binding", "name": "kind", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "each"}},
        {"term": "binding", "name": "trigger", "value": {"term": "reference", "target": trigger}},
    ]);
    relevel_finish_binder(&mut package, 2);
    settle(&mut package);
    let admitted = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("each protocol should admit: {other:?}"),
    };
    assert_eq!(
        admitted.protocol_activation_relation(),
        vec![CheckedProtocolActivationRow {
            clause: serde_json::from_value(
                package["semantic_graph"]["nodes"][clause]["node_id"].clone()
            )
            .expect("clause key"),
            activation: CheckedProtocolActivation::Each {
                trigger: serde_json::from_value(trigger).expect("trigger key")
            },
            required_temporal: serde_json::from_value(temporal).expect("temporal key"),
        }]
    );
}

/// Trace: FR-038-AC-324
#[trace("TC-048")]
#[test]
fn activation_relation_orders_distinct_requirements_and_ignores_other_temporal_clauses() {
    let mut package = v2_all_families();
    let first = temporal_clause(&package)["node_id"].clone();
    let mut second = temporal_clause(&package);
    second["body"]["arguments"][1]["value"] = json!("other-clause");
    let second_key = "fixture/protocol-body/application_node_key/2979".to_owned();
    second["node_id"] = node_id(&second_key);
    let second_id = second["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(second);
    settle(&mut package);

    require_temporal(&mut package, std::slice::from_ref(&first));
    let admitted = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("unrelated temporal clause should admit: {other:?}"),
    };
    assert_eq!(admitted.protocol_activation_relation().len(), 1);
    assert_eq!(
        admitted.protocol_activation_relation()[0].required_temporal,
        serde_json::from_value(first.clone()).expect("first key")
    );

    let mut keys = [first, second_id];
    keys.sort_by_key(checked_node_id);
    require_temporal(&mut package, &keys);
    let admitted = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("two requirements should admit: {other:?}"),
    };
    let rows = admitted.protocol_activation_relation();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.iter()
            .map(|row| serde_json::to_value(&row.required_temporal).expect("temporal id"))
            .collect::<Vec<_>>(),
        keys.to_vec()
    );
    assert_eq!(rows[0].clause, rows[1].clause);
    assert_eq!(rows[0].activation, CheckedProtocolActivation::Origin);
    assert_eq!(rows[1].activation, CheckedProtocolActivation::Origin);
}

/// Trace: FR-038-AC-324
#[trace("TC-048")]
#[test]
fn activation_relation_orders_rows_across_local_protocol_clauses() {
    let mut package = v2_all_families();
    let clause = clause_position(&package);
    let temporal = temporal_clause(&package)["node_id"].clone();
    require_temporal(&mut package, std::slice::from_ref(&temporal));

    let clone_member = |package: &Value, form: &str, name: &str| {
        let original = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == form)
            .expect("protocol member");
        let dependencies = original["dependencies"]
            .as_array()
            .expect("dependencies")
            .iter()
            .map(|id| id["path"][0].as_str().expect("digest").to_owned())
            .collect::<Vec<_>>();
        protocol_named_node(
            form,
            &["Example", "OtherFlow", name, "Main"],
            original["body"].clone(),
            &dependencies,
        )
    };
    let run = clone_member(&package, "control", "run");
    let finish = {
        let original = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["node_tag"] == "protocol" && node["semantic_form"] == "obligation")
            .expect("finish");
        let dependencies = original["dependencies"]
            .as_array()
            .expect("dependencies")
            .iter()
            .map(|id| id["path"][0].as_str().expect("digest").to_owned())
            .collect::<Vec<_>>();
        protocol_named_node(
            "obligation",
            &["Example", "OtherFlow", "finish", "Closed"],
            original["body"].clone(),
            &dependencies,
        )
    };
    let run_id = run["node_id"].clone();
    let finish_id = finish["node_id"].clone();
    let mut body = package["semantic_graph"]["nodes"][clause]["body"].clone();
    body["arguments"][11]["value"]["target"] = run_id.clone();
    body["arguments"][12]["value"]["target"] = finish_id.clone();
    let over = body["arguments"][0]["value"]["target"]["path"][0]
        .as_str()
        .expect("over");
    let dependencies = [
        over,
        run_id["path"][0].as_str().expect("run"),
        finish_id["path"][0].as_str().expect("finish"),
        temporal["path"][0].as_str().expect("temporal"),
    ]
    .into_iter()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    let other = protocol_named_node(
        "protocol_clause",
        &["Example", "OtherFlow"],
        body,
        &dependencies,
    );
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([run, finish, other]);
    settle(&mut package);
    let admitted = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("two local protocols should admit: {other:?}"),
    };
    let rows = admitted.protocol_activation_relation();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].clause < rows[1].clause);
    assert_eq!(rows[0].required_temporal, rows[1].required_temporal);
}

/// Trace: FR-038-AC-284, FR-038-AC-285
#[trace("TC-048")]
#[test]
fn clause_references_check_dependencies_before_target_forms() {
    let mut package = v2_all_families();
    let clause = clause_position(&package);
    let root = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][11]["value"]
        ["target"]
        .clone();
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]["target"] = root;
    let wrong_relationship = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]
        ["value"]["target"]
        .clone();
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][4]["value"]["members"] =
        json!([{"term": "reference", "target": wrong_relationship}]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{clause}/body/arguments/0/value/target"),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key,
        )
    );
}

/// Trace: FR-038-AC-284, FR-038-AC-285, FR-038-AC-458
#[trace("TC-048", "FR-038-AC-458")]
#[test]
fn clause_relationship_wrong_export_has_distinct_cause() {
    let mut package = v2_all_families();
    let clause = clause_position(&package);
    let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][4]["value"]["members"] =
        json!([{"term": "reference", "target": over}]);
    settle(&mut package);
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{clause}/body/arguments/4/value/members/0/target"),
            Some(CheckedPackageRefusalCause::WrongExport),
            &over,
        )
    );
}

/// Trace: FR-038-AC-284, FR-038-AC-291, FR-038-AC-324
#[trace("TC-048")]
#[test]
fn clause_each_trigger_admits_and_checks_parameter_level() {
    let mut package = v2_all_families();
    let trigger = clause_parameter(&mut package, "opened", "1");
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][1]["value"]["members"] = json!([
        {"term": "binding", "name": "kind", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "each"}},
        {"term": "binding", "name": "trigger", "value": {"term": "reference", "target": trigger}},
    ]);
    relevel_finish_binder(&mut package, 2);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    let trigger_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == trigger)
        .expect("trigger binder");
    package["semantic_graph"]["nodes"][trigger_position]["body"]["members"][1]["value"]["value"] =
        json!("2");
    let wrong_key = "fixture/protocol-body/structural_key/3193".to_owned();
    package["semantic_graph"]["nodes"][trigger_position]["node_id"] = node_id(&wrong_key);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][1]["value"]["members"][1]
        ["value"]["target"] = node_id(&wrong_key);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][trigger_position]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{trigger_position}"),
            None,
            &key,
        )
    );
}

/// Trace: FR-038-AC-284, FR-038-AC-324, FR-038-AC-327
#[trace("TC-048")]
#[test]
fn clause_each_trigger_requires_declared_dependency() {
    let mut package = admitted_object_owned_protocol_families();
    let trigger = clause_parameter(&mut package, "opened", "1");
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][1]["value"]["members"] = json!([
        {"term": "binding", "name": "kind", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "each"}},
        {"term": "binding", "name": "trigger", "value": {"term": "reference", "target": trigger}},
    ]);
    settle(&mut package);
    package["semantic_graph"]["nodes"][clause]["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .retain(|dependency| dependency != &trigger);
    refresh_identity(&mut package);
    let key = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{clause}/dependencies"),
            None,
            &key,
        )
    );
}

/// Trace: FR-038-AC-284
#[trace("TC-048")]
#[test]
fn clause_each_guard_requires_boolean_root() {
    let mut package = v2_all_families();
    let trigger = clause_parameter(&mut package, "opened", "1");
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][1]["value"]["members"] = json!([
        {"term": "binding", "name": "kind", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "each"}},
        {"term": "binding", "name": "trigger", "value": {"term": "reference", "target": trigger}},
        {"term": "binding", "name": "guard", "value": {"term": "reference", "target": node_id(&family_key("a1a1"))}},
    ]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!("/semantic_graph/nodes/{clause}/body/arguments/1/value/members/2/value"),
            Some(CheckedPackageRefusalCause::NonBooleanRoot),
            &key,
        )
    );
}

/// Trace: FR-038-AC-284
#[trace("TC-048")]
#[test]
fn clause_capture_checks_binder_form_and_ordered_level() {
    let mut package = v2_all_families();
    let binder = clause_parameter(&mut package, "captured", "1");
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"] = json!([{"term": "aggregate", "members": [
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
        {"term": "binding", "name": "initializer", "value": {"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}},
    ]}]);
    relevel_finish_binder(&mut package, 2);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    let root = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][11]["value"]
        ["target"]
        .clone();
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"][0]
        ["members"][0]["value"]["target"] = root;
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!(
                "/semantic_graph/nodes/{clause}/body/arguments/2/value/members/0/members/0/value/target"
            ),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key,
        )
    );
}

/// Trace: FR-038-AC-283, FR-038-AC-284, FR-038-AC-291
#[trace("TC-048", "FR-038-AC-283")]
#[test]
fn clause_capture_order_sets_each_binder_level() {
    let mut package = v2_all_families();
    let first = clause_parameter(&mut package, "first", "1");
    let second = clause_parameter(&mut package, "second", "2");
    let clause = clause_position(&package);
    let capture = |binder: Value| {
        json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
            {"term": "binding", "name": "initializer", "value": {"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}},
        ]})
    };
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"] =
        json!([capture(first), capture(second)]);
    relevel_finish_binder(&mut package, 3);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    let original_clause_key = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
    let original_body = package["semantic_graph"]["nodes"][clause]["body"].clone();
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"]
        .as_array_mut()
        .expect("captures")
        .swap(0, 1);
    settle(&mut package);
    assert_eq!(
        package["semantic_graph"]["nodes"][clause]["node_id"],
        original_clause_key
    );
    assert_ne!(
        package["semantic_graph"]["nodes"][clause]["body"],
        original_body
    );
    let second_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["body"]["members"][0]["value"]["value"] == "second")
        .expect("second binder");
    let key = package["semantic_graph"]["nodes"][second_position]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{second_position}"),
            None,
            &key,
        )
    );
}

/// Trace: FR-038-AC-291
#[trace("TC-048")]
#[test]
fn clause_rejects_second_capture_with_readable_name() {
    let mut package = v2_all_families();
    let first = clause_parameter(&mut package, "captured", "1");
    let second = clause_parameter(&mut package, "captured", "2");
    let clause = clause_position(&package);
    let capture = |binder: Value| {
        json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
            {"term": "binding", "name": "initializer", "value": {"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}},
        ]})
    };
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][2]["value"]["members"] =
        json!([capture(first), capture(second)]);
    settle(&mut package);
    let second_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    let key = package["semantic_graph"]["nodes"][second_position]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::AmbiguousDeclaration,
            &format!("/semantic_graph/nodes/{second_position}"),
            Some(CheckedPackageRefusalCause::AmbiguousName),
            &key,
        )
    );
}

/// Trace: FR-038-AC-284, FR-038-AC-324, FR-038-AC-327
#[trace("TC-048")]
#[test]
fn clause_required_temporal_target_checks_membership_then_dependencies() {
    let mut package = admitted_object_owned_protocol_families();
    let temporal = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "temporal" && node["semantic_form"] == "temporal_clause")
        .expect("temporal clause")["node_id"]
        .clone();
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][7]["value"]["members"] =
        json!([{"term": "reference", "target": temporal}]);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][7]["value"]["members"] = json!([
        {"term": "reference", "target": temporal},
        {"term": "reference", "target": temporal},
    ]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{clause}"),
            None,
            &key,
        )
    );
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][7]["value"]["members"] =
        json!([{"term": "reference", "target": temporal}]);
    settle(&mut package);
    package["semantic_graph"]["nodes"][clause]["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .retain(|dependency| dependency != &temporal);
    refresh_identity(&mut package);
    let key = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{clause}/dependencies"),
            None,
            &key,
        )
    );
}

/// Trace: FR-038-AC-285, FR-038-AC-327
#[trace("TC-048", "TC-946")]
#[test]
fn protocol_member_body_targets_require_exact_dependencies() {
    let cases = [
        ("role", package_with_member_role().0),
        ("channel", package_with_member_queue().0),
        ("queue", package_with_member_queue().0),
        ("obligation", admitted_protocol_families()),
        ("compensation", package_with_admitted_compensation().0),
        ("control", protocol_holder_case("parallel").0),
    ];
    for (form, mut package) in cases {
        let admitted = read(&package);
        assert!(
            matches!(admitted, CheckedPackageV2ReadResult::Admitted(_)),
            "{form} fixture must admit: {admitted:?}"
        );
        let position = if form == "control" {
            holder_position(&package)
        } else {
            protocol_position(&package, form)
        };
        let mut extra_package = package.clone();
        let extra = extra_package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .map(|node| &node["node_id"])
            .find(|id| {
                !extra_package["semantic_graph"]["nodes"][position]["dependencies"]
                    .as_array()
                    .expect("dependencies")
                    .contains(id)
            })
            .expect("unreferenced node")
            .clone();
        let dependencies = extra_package["semantic_graph"]["nodes"][position]["dependencies"]
            .as_array_mut()
            .expect("dependencies");
        dependencies.push(extra);
        dependencies.sort_by_key(checked_node_id);
        refresh_identity(&mut extra_package);
        let key = extra_package["semantic_graph"]["nodes"][position]["node_id"].clone();
        assert_eq!(
            read(&extra_package),
            refusal_at_id(
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                &format!("/semantic_graph/nodes/{position}/dependencies"),
                None,
                &key,
            ),
            "extra dependency on {form}"
        );

        let omitted = package["semantic_graph"]["nodes"][position]["dependencies"]
            .as_array()
            .expect("dependencies")
            .first()
            .expect("protocol body target")
            .clone();
        package["semantic_graph"]["nodes"][position]["dependencies"]
            .as_array_mut()
            .expect("dependencies")
            .retain(|dependency| dependency != &omitted);
        refresh_identity(&mut package);
        let key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
        assert_eq!(
            read(&package),
            refusal_at_id(
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                &format!("/semantic_graph/nodes/{position}/dependencies"),
                None,
                &key,
            ),
            "{form}"
        );
    }
}

/// Trace: FR-038-AC-285, FR-038-AC-327
#[trace("TC-048", "TC-946")]
#[test]
fn listed_protocol_body_target_missing_from_graph_reaches_body_join() {
    let (mut package, role) = package_with_member_role();
    let missing = node_id(&"f".repeat(64));
    package["semantic_graph"]["nodes"][role]["body"]["arguments"][0]["value"]["target"] =
        missing.clone();
    settle(&mut package);
    assert!(package["semantic_graph"]["nodes"][role]["dependencies"]
        .as_array()
        .expect("dependencies")
        .contains(&missing));
    let key = package["semantic_graph"]["nodes"][role]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::MissingDeclaration,
            &format!("/semantic_graph/nodes/{role}/body/arguments/0/value/target"),
            Some(CheckedPackageRefusalCause::MissingName),
            &key,
        )
    );
}

/// Trace: FR-038-AC-285, FR-038-AC-324, FR-038-AC-327
#[trace("TC-048", "TC-946")]
#[test]
fn listed_clause_targets_missing_from_graph_reach_their_body_joins() {
    let missing = node_id(&"f".repeat(64));
    for (label, mut package, ordinal) in [
        ("C13a compensation", v2_all_families(), 8),
        ("A8a requirement", v2_all_families(), 7),
    ] {
        let clause = clause_position(&package);
        package["semantic_graph"]["nodes"][clause]["body"]["arguments"][ordinal]["value"]
            ["members"] = json!([{"term": "reference", "target": missing}]);
        settle(&mut package);
        assert!(package["semantic_graph"]["nodes"][clause]["dependencies"]
            .as_array()
            .expect("dependencies")
            .contains(&missing));
        let key = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
        assert_eq!(
            read(&package),
            refusal_at_id(
                CheckedPackageRefusalCode::MissingDeclaration,
                &format!(
                    "/semantic_graph/nodes/{clause}/body/arguments/{ordinal}/value/members/0/target"
                ),
                Some(CheckedPackageRefusalCause::MissingName),
                &key,
            ),
            "{label}"
        );
    }

    let mut package = v2_all_families();
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][1]["value"]["members"] = json!([
        {"term": "binding", "name": "kind", "value": {
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": "each"}},
        {"term": "binding", "name": "trigger", "value": {
            "term": "reference", "target": missing}},
    ]);
    settle(&mut package);
    assert!(package["semantic_graph"]["nodes"][clause]["dependencies"]
        .as_array()
        .expect("dependencies")
        .contains(&missing));
    let key = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::MissingDeclaration,
            &format!(
                "/semantic_graph/nodes/{clause}/body/arguments/1/value/members/1/value/target"
            ),
            Some(CheckedPackageRefusalCause::MissingName),
            &key,
        ),
        "A9a trigger"
    );
}

#[trace("TC-048", "FR-038-AC-456")]
#[test]
fn protocol_clause_requires_the_selected_profile_law_in_the_public_reader() {
    let mut package = v2_all_families();
    let position = clause_position(&package);
    package["semantic_graph"]["nodes"][position]["body"]["operation"]["laws"] = json!([]);
    settle(&mut package);
    refresh_identity(&mut package);
    let key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    let CheckedPackageV2ReadResult::Refused(actual) = read(&package) else {
        panic!("missing law must refuse");
    };
    let mut expected = refusal_at_id(
        CheckedPackageRefusalCode::InvalidPackage,
        &format!("/semantic_graph/nodes/{position}"),
        Some(CheckedPackageRefusalCause::OperationLawMissing),
        &key,
    );
    expected.document_pointer = Some(
        filament_contract_model::JsonPointer::parse(&format!(
            "/semantic_graph/nodes/{position}/body/operation/laws"
        ))
        .expect("test pointer"),
    );
    assert_eq!(actual, expected);
}

#[trace("TC-048")]
#[test]
fn malformed_protocol_enum_names_the_schema_node() {
    let mut package = v2_all_families();
    let position = clause_position(&package);
    package["semantic_graph"]["nodes"][position]["body"]["arguments"][1]["value"]["members"][0]
        ["value"]["value"] = json!("unknown-activation");
    assert_eq!(
        read(&package),
        refusal(
            CheckedPackageRefusalCode::MalformedWire,
            &format!("/semantic_graph/nodes/{position}"),
        )
    );

    let mut package = v2_all_families();
    let semantic_type = package["semantic_graph"]["nodes"][position]["semantic_type"].clone();
    package["semantic_graph"]["nodes"][position]["body"]["arguments"][10]["value"]["members"] = json!([{
        "term": "literal", "type": semantic_type,
        "value_kind": "text", "value": "unknown-scheduling"
    }]);
    assert_eq!(
        read(&package),
        refusal(
            CheckedPackageRefusalCode::MalformedWire,
            &format!("/semantic_graph/nodes/{position}"),
        )
    );
}

#[trace("TC-048")]
#[test]
fn protocol_operator_refusal_precedes_duplicate_declaration() {
    let mut package = v2_all_families();
    let original = clause_position(&package);
    let mut body = package["semantic_graph"]["nodes"][original]["body"].clone();
    body["operator"] = json!("call");
    let (position, key) = append_duplicate_clause(&mut package, body);
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!("/semantic_graph/nodes/{position}"),
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            &key,
        )
    );
}

#[trace("TC-048")]
#[test]
fn valid_protocol_operators_still_refuse_duplicate_declarations() {
    let mut package = v2_all_families();
    let original = clause_position(&package);
    let mut body = package["semantic_graph"]["nodes"][original]["body"].clone();
    let semantic_type = package["semantic_graph"]["nodes"][original]["semantic_type"].clone();
    body["arguments"][10]["value"]["members"] = json!([{
        "term": "literal", "type": semantic_type,
        "value_kind": "text", "value": "adversarial"
    }]);
    let (duplicate_position, duplicate_key) = append_duplicate_clause(&mut package, body);
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::AmbiguousDeclaration,
            &format!("/semantic_graph/nodes/{duplicate_position}/declaration/qualified_name"),
            Some(CheckedPackageRefusalCause::AmbiguousName),
            &duplicate_key,
        )
    );
}

fn protocol_position(package: &Value, form: &str) -> usize {
    package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_tag"] == "protocol" && node["semantic_form"] == form)
        .expect("protocol node")
}

#[trace("TC-048")]
#[test]
fn protocol_role_and_root_control_can_share_a_name() {
    let mut package = v2_all_families();
    let mut role = protocol_role_node();
    role["declaration"]["qualified_name"][3] = json!("Main");
    let role_key = role["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(role);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][3]["value"]["members"] =
        json!([{"term": "reference", "target": role_key}]);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

/// Trace: FR-038-AC-283
#[trace("TC-048", "FR-038-AC-283")]
#[test]
fn protocol_listed_role_must_use_its_clause_and_fixed_segment() {
    for declaration in [
        json!(["Other", "Protocol", "role", "Worker"]),
        json!(["Example", "OrderFlow", "channel", "Worker"]),
    ] {
        let mut package = v2_all_families();
        let mut role = protocol_role_node();
        role["declaration"]["qualified_name"] = declaration.clone();
        role["node_id"]["path"] = declaration;
        let key = role["node_id"].clone();
        let position = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .len();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(role);
        let clause = clause_position(&package);
        package["semantic_graph"]["nodes"][clause]["body"]["arguments"][3]["value"]["members"] =
            json!([{"term": "reference", "target": key}]);
        settle(&mut package);
        let key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
        assert_eq!(
            read(&package),
            refusal_at_id(
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                &format!("/semantic_graph/nodes/{position}"),
                None,
                &key,
            )
        );
    }
}

/// Trace: FR-038-AC-283
#[trace("TC-048", "FR-038-AC-283")]
#[test]
fn nested_control_uses_its_holder_path() {
    let mut package = v2_all_families();
    let root = protocol_position(&package, "control");
    let body = package["semantic_graph"]["nodes"][root]["body"].clone();
    let child = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Done"],
        body,
        &[],
    );
    let child_key = child["node_id"].clone();
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(child);
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["members"] =
        json!([{"term": "reference", "target": child_key}]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{position}"),
            None,
            &key,
        )
    );

    package["semantic_graph"]["nodes"][position]["declaration"]["qualified_name"] =
        json!(["Other", "Protocol", "run", "Main", "Done"]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{position}"),
            None,
            &key,
        )
    );

    package["semantic_graph"]["nodes"][position]["declaration"]["qualified_name"] =
        json!(["Example", "OrderFlow", "run", "Main", "Done"]);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

fn protocol_holder_case(operator: &str) -> (Value, Vec<usize>) {
    protocol_holder_case_on(v2_all_families(), operator)
}

pub(super) fn protocol_holder_case_on(mut package: Value, operator: &str) -> (Value, Vec<usize>) {
    let root = protocol_position(&package, "control");
    let leaf_body = package["semantic_graph"]["nodes"][root]["body"].clone();
    let role = protocol_role_node();
    let role_target = role["node_id"].clone();
    let binder_target = package["semantic_graph"]["nodes"]
        [protocol_position(&package, "obligation")]["body"]["arguments"][0]["value"]["target"]
        .clone();
    let awaited_binder = if operator == "await" {
        let matched = clause_parameter(&mut package, "matched", "2");
        let finished = clause_parameter(&mut package, "finished_after_await", "2");
        let finish = protocol_position(&package, "obligation");
        package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]["target"] =
            finished;
        Some(matched)
    } else {
        None
    };
    let names: &[&str] = if operator == "await" {
        &["Event", "Then", "Timeout"]
    } else {
        &["Left", "Right"]
    };
    let mut positions = Vec::new();
    let mut targets = Vec::new();
    for (ordinal, name) in names.iter().enumerate() {
        let mut path = vec!["Example", "OrderFlow", "run", "Main", "Holder"];
        path.push(name);
        let mut child_body = leaf_body.clone();
        if ordinal == 0 && operator == "repeat" {
            child_body["operation"]["member"]["operator"] = json!("fence");
            child_body["arguments"] = json!([{"term": "binding", "name": "ordering", "value": {
                "term": "literal", "type": node_id(&family_key("a1a1")),
                "value_kind": "text", "value": "seq_cst"
            }}]);
        }
        if ordinal == 0 && operator == "await" {
            child_body["operation"]["member"]["operator"] = json!("event");
            child_body["arguments"] = json!([
                {"term": "binding", "name": "role", "value": {"term": "reference", "target": role_target}},
                {"term": "binding", "name": "compensation", "value": {"term": "aggregate", "members": []}},
                {"term": "binding", "name": "binder", "value": {"term": "reference", "target": awaited_binder.as_ref().expect("awaited binder")}},
                {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
                {"term": "binding", "name": "constraint", "value": {"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}}
            ]);
        }
        let node = protocol_named_node("control", &path, child_body, &[]);
        targets.push(node["node_id"].clone());
        positions.push(
            package["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .len(),
        );
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(node);
    }
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(role);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][3]["value"]["members"] =
        json!([{"term": "reference", "target": role_target}]);
    let reference = |target: &Value| json!({"term": "reference", "target": target});
    let binding =
        |name: &str, value: Value| json!({"term": "binding", "name": name, "value": value});
    let group = |members: Vec<Value>| json!({"term": "aggregate", "members": members});
    let text = |value: &str| {
        json!({
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": value
        })
    };
    let integer = |value: &str| {
        json!({
            "term": "literal", "type": node_id(&family_key("a3a3")),
            "value_kind": "integer", "value": value
        })
    };
    let boolean = || {
        json!({
            "term": "literal", "type": node_id(&family_key("aaaa")),
            "value_kind": "boolean", "value": true
        })
    };
    let mut body = leaf_body;
    body["operation"]["member"]["operator"] = json!(operator);
    if operator == "await" {
        body["temporal_profile"] = json!({"authority":"agent-ix", "identity":"filament.temporal.event-position.false-extension/v1"});
    }
    body["arguments"] = match operator {
        "choice" => json!([
            binding("owner", reference(&role_target)),
            binding("visible", group(vec![])),
            binding(
                "cases",
                group(vec![
                    group(vec![
                        binding("label", text("Left")),
                        binding("guard", boolean()),
                        binding("body", reference(&targets[0]))
                    ]),
                    group(vec![
                        binding("label", text("Right")),
                        binding("guard", boolean()),
                        binding("body", reference(&targets[1]))
                    ]),
                ])
            ),
        ]),
        "parallel" => json!([
            binding("memory", group(vec![])),
            binding(
                "branches",
                group(vec![
                    group(vec![
                        binding("label", text("Left")),
                        binding("body", reference(&targets[0]))
                    ]),
                    group(vec![
                        binding("label", text("Right")),
                        binding("body", reference(&targets[1]))
                    ]),
                ])
            ),
            binding("join", group(vec![binding("policy", text("all"))])),
            binding("joined", group(vec![text("Left"), text("Right")])),
            binding("outstanding", group(vec![])),
        ]),
        "repeat" => json!([
            binding("owner", reference(&role_target)),
            binding("visible", group(vec![])),
            binding("maximum", group(vec![integer("1")])),
            binding("proof", group(vec![])),
            binding("guard", boolean()),
            binding("body", reference(&targets[0])),
            binding("exhausted", group(vec![reference(&targets[1])])),
        ]),
        "await" => json!([
            binding(
                "after",
                group(vec![
                    binding("kind", text("event")),
                    binding("target", reference(&targets[0]))
                ])
            ),
            binding("clock", text("clock")),
            binding(
                "within",
                group(vec![
                    binding("lower", integer("0")),
                    binding("upper", integer("1"))
                ])
            ),
            binding("event", reference(&targets[0])),
            binding("then", reference(&targets[1])),
            binding("timeout", reference(&targets[2])),
        ]),
        other => panic!("unknown holder fixture: {other}"),
    };
    let anchor = if operator == "await" {
        let mut anchor_body = package["semantic_graph"]["nodes"][positions[0]]["body"].clone();
        anchor_body["arguments"][2]["value"]["target"] = binder_target;
        let anchor = protocol_named_node(
            "control",
            &["Example", "OrderFlow", "run", "Main", "Anchor"],
            anchor_body,
            &[],
        );
        let target = anchor["node_id"].clone();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(anchor);
        body["arguments"][0]["value"]["members"][1]["value"]["target"] = target.clone();
        Some(target)
    } else {
        None
    };
    let holder = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "Holder"],
        body,
        &[],
    );
    let holder_key = holder["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(holder);
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["members"] =
        if let Some(anchor) = anchor {
            json!([reference(&anchor), reference(&holder_key)])
        } else {
            json!([reference(&holder_key)])
        };
    settle(&mut package);
    (package, positions)
}

fn holder_position(package: &Value) -> usize {
    package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["declaration"]["qualified_name"]
                == json!(["Example", "OrderFlow", "run", "Main", "Holder"])
        })
        .expect("holder")
}

fn predicate_join_protocol_cycle(mixed_carrier_cycle: bool) -> (Value, Vec<usize>) {
    let (mut package, _) = protocol_holder_case("parallel");
    let clause = clause_position(&package);
    let holder = holder_position(&package);
    let run_control = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "protocol"
                && node["semantic_form"] == "control"
                && node["declaration"]["qualified_name"]
                    == json!(["Example", "OrderFlow", "run", "Main"])
        })
        .expect("protocol run control");
    for node in package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
    {
        let qualified = node["declaration"]["qualified_name"].as_array();
        if qualified.is_some_and(|name| {
            name.first().and_then(Value::as_str) == Some("Example")
                && name.get(1).and_then(Value::as_str) == Some("OrderFlow")
        }) {
            node["declaration"]["qualified_name"][1] = json!("Flow");
        }
        if !mixed_carrier_cycle && node["declaration"]["qualified_name"][3] == "Main" {
            node["declaration"]["qualified_name"][3] = json!("Flow");
        }
        if !mixed_carrier_cycle && node["declaration"]["qualified_name"][5] == "Left" {
            node["declaration"]["qualified_name"][5] = json!("Plain");
        }
    }
    settle(&mut package);
    let boolean_type = node_id(&family_key("aaaa"));
    let clause_id = package["semantic_graph"]["nodes"][clause]["node_id"].clone();

    let run_control_id = package["semantic_graph"]["nodes"][run_control]["node_id"].clone();
    let mut group_positions = vec![run_control, holder];
    let function_target = if mixed_carrier_cycle {
        group_positions.push(clause);
        let body = json!({"term": "reference", "target": clause_id});
        let carrier_key = "fixture/protocol-body/structural_key/4130".to_owned();
        let carrier_id = node_id(&carrier_key);
        let carrier = json!({
            "node_id": carrier_id,
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "protocol",
            "semantic_form": "protocol_reference",
            "semantic_type": boolean_type,
            "dependencies": [clause_id],
            "occurrences": [{"role": "expression", "ordinal": 0}],
            "body": body,
        });
        let position = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .len();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(carrier);
        group_positions.push(position);
        carrier_id
    } else {
        run_control_id
    };

    let function_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "function"
                && node["semantic_form"] == "pure_function"
                && node["declaration"]["qualified_name"] == json!(["Example", "Function"])
        })
        .expect("source-owned predicate function");
    if !mixed_carrier_cycle {
        package["semantic_graph"]["nodes"][function_position]["declaration"]["qualified_name"] =
            json!(["Example", "joinPred"]);
        settle(&mut package);
    }
    let function_id = package["semantic_graph"]["nodes"][function_position]["node_id"].clone();
    package["semantic_graph"]["nodes"][function_position]["body"] =
        json!({"term": "reference", "target": function_target});
    package["semantic_graph"]["nodes"][function_position]["dependencies"] =
        json!([function_target]);
    group_positions.push(function_position);

    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]["members"] = json!([
        {"term": "binding", "name": "policy", "value": {
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": "predicate"
        }},
        {"term": "binding", "name": "predicate", "value": {
            "term": "reference", "target": function_id
        }}
    ]);
    settle(&mut package);
    for &position in &group_positions {
        package["semantic_graph"]["nodes"][position]["recursion_group"] =
            json!("predicate-protocol-cycle");
    }
    rebuild_source_map(&mut package);
    refresh_identity(&mut package);
    (package, group_positions)
}

#[trace("FR-038-AC-241", "TC-946")]
#[test]
fn tc_946_predicate_join_function_cycle_uses_the_full_protocol_component() {
    let (package, positions) = predicate_join_protocol_cycle(false);
    let paths = positions
        .iter()
        .map(|&position| {
            serde_json::to_string(&package["semantic_graph"]["nodes"][position]["node_id"]["path"])
                .expect("declared path")
        })
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(paths.len(), 3, "K14 declared members keep distinct paths");
    let plain = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["declaration"]["qualified_name"][5] == "Plain")
        .expect("acyclic Plain control");
    assert!(plain.get("recursion_group").is_none_or(Value::is_null));
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package) else {
        panic!(
            "FSpec #536 K14 distinct-path predicate cycle admits: {:?}",
            read(&package)
        );
    };
    let admitted_graph = admitted.graph().to_owned_wire();
    assert_exact_protocol_cycle_group(&admitted_graph.nodes, &positions);
}

#[trace("FR-038-AC-241", "FR-046-AC-3", "FR-048-AC-3", "TC-946")]
#[test]
fn tc_946_mixed_protocol_carrier_and_function_cycle_admits() {
    let (package, positions) = predicate_join_protocol_cycle(true);
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package) else {
        panic!("the mixed protocol cycle admits: {:?}", read(&package));
    };
    let admitted_graph = admitted.graph().to_owned_wire();
    assert_exact_protocol_cycle_group(&admitted_graph.nodes, &positions);
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("mixed cycle nodes");
    assert!(positions.iter().any(|&at| matches!(
        admitted
            .graph()
            .node(at)
            .expect("graph position exists")
            .to_owned_wire()
            .body,
        CheckedTerm::Application { .. }
    )));
    assert!(positions.iter().any(|&at| !matches!(
        admitted
            .graph()
            .node(at)
            .expect("graph position exists")
            .to_owned_wire()
            .body,
        CheckedTerm::Application { .. }
    )));
    let mut declared = 0;
    let mut anonymous = 0;
    for &at in &positions {
        let id = &nodes[at]["node_id"];
        assert_eq!(
            serde_json::to_value(admitted.document_held_id(at).expect("graph node").clone())
                .expect("typed group id"),
            *id
        );
        if nodes[at]["declaration"]["qualified_name"].is_array() {
            declared += 1;
            assert_eq!(id["path"], nodes[at]["declaration"]["qualified_name"]);
        } else {
            anonymous += 1;
            assert!(id["path"].as_array().is_some_and(|path| !path.is_empty()));
        }
    }
    assert!(
        declared >= 3,
        "the K14 cycle includes multiple declarations"
    );
    assert!(
        anonymous >= 1,
        "the mixed cycle includes an anonymous carrier"
    );
    let mut permuted = package.clone();
    let first = positions[0];
    let last = *positions.last().expect("cycle members");
    permuted["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("mixed cycle nodes")
        .swap(first, last);
    let CheckedPackageV2ReadResult::Admitted(reordered) = read(&permuted) else {
        panic!("permuted mixed cycle must admit");
    };
    assert_ne!(admitted.graph(), reordered.graph());
    assert_eq!(
        admitted.graph().node(first).expect("graph position exists"),
        reordered.graph().node(last).expect("graph position exists")
    );
    assert_eq!(
        admitted.graph().node(last).expect("graph position exists"),
        reordered
            .graph()
            .node(first)
            .expect("graph position exists")
    );
}

fn assert_exact_protocol_cycle_group(
    nodes: &[filament_contract_model::CheckedSemanticNodeV2],
    positions: &[usize],
) {
    let group = nodes[positions[0]]
        .recursion_group
        .as_deref()
        .expect("group label")
        .to_owned();
    let members = positions
        .iter()
        .copied()
        .collect::<std::collections::HashSet<_>>();
    for (position, node) in nodes.iter().enumerate() {
        assert_eq!(
            node.recursion_group.as_deref() == Some(&group),
            members.contains(&position),
            "recursion group membership at graph position {position}"
        );
    }
}

fn holder_refusal(
    package: &Value,
    code: CheckedPackageRefusalCode,
    cause: Option<CheckedPackageRefusalCause>,
    path: &str,
) {
    let position = holder_position(package);
    let key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    assert_eq!(
        read(package),
        refusal_at_id(
            code,
            &format!("/semantic_graph/nodes/{position}{path}"),
            cause,
            &key
        )
    );
}

/// Trace: FR-038-AC-284, FR-038-AC-288
#[trace("TC-048")]
#[test]
fn choice_labels_precede_guard_type_and_parallel_join_is_checked() {
    let (mut package, _) = protocol_holder_case("choice");
    let holder = holder_position(&package);
    let cases =
        &mut package["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]["members"];
    cases[1]["members"][0]["value"]["value"] = json!("Left");
    cases[0]["members"][1]["value"]["value_kind"] = json!("text");
    cases[0]["members"][1]["value"]["value"] = json!("false");
    settle(&mut package);
    holder_refusal(
        &package,
        CheckedPackageRefusalCode::AmbiguousDeclaration,
        Some(CheckedPackageRefusalCause::AmbiguousName),
        "",
    );

    let (mut package, _) = protocol_holder_case("parallel");
    let holder = holder_position(&package);
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][3]["value"]["members"]
        .as_array_mut()
        .expect("joined")
        .pop();
    settle(&mut package);
    holder_refusal(
        &package,
        CheckedPackageRefusalCode::InvalidPackage,
        Some(CheckedPackageRefusalCause::InvalidValue),
        "/body/arguments/3/value",
    );
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn control_choice_guard_and_parallel_join_labels_refuse_at_the_member() {
    let (mut package, _) = protocol_holder_case("choice");
    let holder = holder_position(&package);
    let guard = &mut package["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]
        ["members"][0]["members"][1]["value"];
    guard["value_kind"] = json!("text");
    guard["value"] = json!("false");
    settle(&mut package);
    holder_refusal(
        &package,
        CheckedPackageRefusalCode::IllTyped,
        Some(CheckedPackageRefusalCause::NonBooleanRoot),
        "/body/arguments/2/value/members/0/members/1/value",
    );

    let (mut package, _) = protocol_holder_case("parallel");
    let holder = holder_position(&package);
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][3]["value"]["members"][1]
        ["value"] = json!("Absent");
    settle(&mut package);
    holder_refusal(
        &package,
        CheckedPackageRefusalCode::MissingDeclaration,
        Some(CheckedPackageRefusalCause::MissingName),
        "/body/arguments/3/value/members/1",
    );
}

/// Trace: FR-038-AC-283, FR-038-AC-284, FR-038-AC-288
#[trace("TC-048", "FR-038-AC-283")]
#[test]
fn sequence_admits_ordered_controls_and_refuses_role_child() {
    let (mut package, children) = protocol_holder_case("parallel");
    let holder = holder_position(&package);
    let targets: Vec<Value> = children
        .iter()
        .map(|&position| package["semantic_graph"]["nodes"][position]["node_id"].clone())
        .collect();
    package["semantic_graph"]["nodes"][holder]["body"]["operation"]["member"]["operator"] =
        json!("sequence");
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"] = json!([{
        "term": "binding", "name": "children", "value": {
            "term": "aggregate", "members": targets.iter().map(|target| json!({"term": "reference", "target": target})).collect::<Vec<_>>()
        }
    }]);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let original_key = package["semantic_graph"]["nodes"][holder]["node_id"].clone();
    let original_body = package["semantic_graph"]["nodes"][holder]["body"].clone();
    let mut reversed = package.clone();
    reversed["semantic_graph"]["nodes"][holder]["body"]["arguments"][0]["value"]["members"]
        .as_array_mut()
        .expect("sequence children")
        .reverse();
    settle(&mut reversed);
    assert_eq!(
        reversed["semantic_graph"]["nodes"][holder]["node_id"],
        original_key
    );
    assert_ne!(
        reversed["semantic_graph"]["nodes"][holder]["body"],
        original_body
    );
    assert!(matches!(
        read(&reversed),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let mut empty = package.clone();
    let holder = holder_position(&empty);
    empty["semantic_graph"]["nodes"][holder]["body"]["arguments"][0]["value"]["members"] =
        json!([]);
    for &child in children.iter().rev() {
        empty["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .remove(child);
    }
    settle(&mut empty);
    assert!(matches!(
        read(&empty),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let role = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "role")
        .expect("role")["node_id"]
        .clone();
    let holder = holder_position(&package);
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][0]["value"]["members"][0]
        ["target"] = role;
    settle(&mut package);
    holder_refusal(
        &package,
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        "/body/arguments/0/value/members/0/target",
    );
}

/// Trace: FR-038-AC-282, FR-038-AC-288
#[trace("TC-048")]
#[test]
fn choice_case_order_and_parallel_quorum_bounds_refuse() {
    let (mut package, _) = protocol_holder_case("choice");
    let holder = holder_position(&package);
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]["members"]
        .as_array_mut()
        .expect("cases")
        .pop();
    assert_eq!(
        read(&package),
        refusal(
            CheckedPackageRefusalCode::MalformedWire,
            &format!("/semantic_graph/nodes/{holder}")
        )
    );

    let (mut package, _) = protocol_holder_case("choice");
    let holder = holder_position(&package);
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]["members"]
        .as_array_mut()
        .expect("cases")
        .reverse();
    settle(&mut package);
    holder_refusal(
        &package,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        "",
    );

    let (mut package, _) = protocol_holder_case("parallel");
    let holder = holder_position(&package);
    let integer_type = node_id(&family_key("a3a3"));
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]["members"] = json!([
        {"term": "binding", "name": "policy", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "quorum"}},
        {"term": "binding", "name": "count", "value": {"term": "literal", "type": integer_type, "value_kind": "integer", "value": "3"}}
    ]);
    settle(&mut package);
    holder_refusal(
        &package,
        CheckedPackageRefusalCode::InvalidPackage,
        Some(CheckedPackageRefusalCause::InvalidValue),
        "/body/arguments/2/value/members/1/value",
    );
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn parallel_any_quorum_and_predicate_joins_admit() {
    for policy in ["any", "quorum", "predicate"] {
        let (mut package, _) = protocol_holder_case("parallel");
        let holder = holder_position(&package);
        let function = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["node_tag"] == "function")
            .expect("function")["node_id"]
            .clone();
        let text = |value: &str| {
            json!({
                "term": "literal", "type": node_id(&family_key("a1a1")),
                "value_kind": "text", "value": value
            })
        };
        let mut fields = vec![json!({"term": "binding", "name": "policy", "value": text(policy)})];
        if policy == "quorum" {
            fields.push(json!({"term": "binding", "name": "count", "value": {
                "term": "literal", "type": node_id(&family_key("a3a3")),
                "value_kind": "integer", "value": "1"
            }}));
        }
        if policy == "predicate" {
            fields.push(json!({"term": "binding", "name": "predicate", "value": {
                "term": "reference", "target": function
            }}));
        }
        package["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]["members"] =
            json!(fields);
        package["semantic_graph"]["nodes"][holder]["body"]["arguments"][3]["value"]["members"] =
            json!([text("Left")]);
        settle(&mut package);
        assert!(
            matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
            "{policy} join"
        );
    }
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn parallel_predicate_target_requires_function_form() {
    let (mut package, _) = protocol_holder_case("parallel");
    let holder = holder_position(&package);
    let role = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "role")
        .expect("role")["node_id"]
        .clone();
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]["members"] = json!([
        {"term": "binding", "name": "policy", "value": {
            "term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "predicate"
        }},
        {"term": "binding", "name": "predicate", "value": {"term": "reference", "target": role}}
    ]);
    settle(&mut package);
    holder_refusal(
        &package,
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        "/body/arguments/2/value/members/1/value/target",
    );
}

/// Trace: FR-038-AC-282, FR-038-AC-288
#[trace("TC-048")]
#[test]
fn parallel_memory_and_outstanding_reject_unknown_spelling_at_wire_boundary() {
    for (argument, value) in [(0, "weak"), (4, "pause")] {
        let (mut package, _) = protocol_holder_case("parallel");
        let holder = holder_position(&package);
        package["semantic_graph"]["nodes"][holder]["body"]["arguments"][argument]["value"]
            ["members"] = json!([{
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": value
        }]);
        assert_eq!(
            read(&package),
            refusal(
                CheckedPackageRefusalCode::MalformedWire,
                &format!("/semantic_graph/nodes/{holder}")
            ),
            "{value}"
        );
    }
}

/// Trace: FR-038-AC-283
#[trace("TC-048", "FR-038-AC-283")]
#[test]
fn choice_parallel_repeat_and_await_hold_controls_at_their_own_paths() {
    for operator in ["choice", "parallel", "repeat", "await"] {
        let (package, children) = protocol_holder_case(operator);
        assert!(
            matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
            "{operator} holder with correctly named children must admit"
        );
        for (child_index, &position) in children.iter().enumerate() {
            let mut wrong = package.clone();
            let name = wrong["semantic_graph"]["nodes"][position]["declaration"]["qualified_name"]
                .as_array()
                .expect("path")
                .last()
                .expect("name")
                .clone();
            wrong["semantic_graph"]["nodes"][position]["declaration"]["qualified_name"] =
                json!(["Example", "OrderFlow", "run", "Main", name]);
            settle_after_structural_rekey(&mut wrong);
            let key = wrong["semantic_graph"]["nodes"][position]["node_id"].clone();
            assert_eq!(
                read(&wrong),
                refusal_at_id(
                    CheckedPackageRefusalCode::InvalidSemanticGraph,
                    &format!("/semantic_graph/nodes/{position}"),
                    None,
                    &key,
                ),
                "{operator} child {child_index} must use its holder path"
            );
        }
    }
}

/// Trace: FR-038-AC-288, FR-038-AC-290
#[trace("TC-048")]
#[test]
fn repeat_checks_owner_body_exhausted_and_optional_pair() {
    let (package, children) = protocol_holder_case("repeat");
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    let holder = holder_position(&package);

    let mut missing_exhausted = package.clone();
    missing_exhausted["semantic_graph"]["nodes"][holder]["body"]["arguments"][6]["value"] =
        json!({"term": "aggregate", "members": []});
    settle(&mut missing_exhausted);
    assert_eq!(
        read(&missing_exhausted),
        refusal(
            CheckedPackageRefusalCode::MalformedWire,
            &format!("/semantic_graph/nodes/{holder}")
        )
    );

    let mut wrong_body = package.clone();
    wrong_body["semantic_graph"]["nodes"][holder]["body"]["arguments"][5]["value"]["target"] =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    settle(&mut wrong_body);
    holder_refusal(
        &wrong_body,
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        "/body/arguments/5/value/target",
    );

    let mut no_bound = package;
    no_bound["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]["members"] =
        json!([]);
    no_bound["semantic_graph"]["nodes"][holder]["body"]["arguments"][6]["value"]["members"] =
        json!([]);
    no_bound["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .remove(children[1]);
    settle(&mut no_bound);
    assert!(matches!(
        read(&no_bound),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    assert_ne!(children[0], children[1]);
}

/// Trace: FR-038-AC-288, FR-038-AC-290
#[trace("TC-048")]
#[test]
fn repeat_admits_proof_and_zero_maximum_and_refuses_both_unpaired_directions() {
    let (package, children) = protocol_holder_case("repeat");
    let holder = holder_position(&package);
    let mut with_proof = package.clone();
    with_proof["semantic_graph"]["nodes"][holder]["body"]["arguments"][3]["value"]["members"] = json!([
        {"term": "binding", "name": "invariant", "value": {"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}},
        {"term": "binding", "name": "variant", "value": {"term": "literal", "type": node_id(&family_key("a3a3")), "value_kind": "integer", "value": "1"}}
    ]);
    settle(&mut with_proof);
    assert!(matches!(
        read(&with_proof),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let mut zero = with_proof.clone();
    zero["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]["members"][0]
        ["value"] = json!("0");
    settle(&mut zero);
    let zero_result = read(&zero);
    assert!(
        matches!(zero_result, CheckedPackageV2ReadResult::Admitted(_)),
        "pre-test repeat with zero maximum admits: {zero_result:?}"
    );

    let mut unbounded_proof = with_proof.clone();
    unbounded_proof["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]
        ["members"] = json!([]);
    unbounded_proof["semantic_graph"]["nodes"][holder]["body"]["arguments"][6]["value"]
        ["members"] = json!([]);
    unbounded_proof["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .remove(children[1]);
    settle(&mut unbounded_proof);
    assert!(matches!(
        read(&unbounded_proof),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    for missing in [2, 6] {
        let mut unpaired = with_proof.clone();
        unpaired["semantic_graph"]["nodes"][holder]["body"]["arguments"][missing]["value"]
            ["members"] = json!([]);
        settle(&mut unpaired);
        assert_eq!(
            read(&unpaired),
            refusal(
                CheckedPackageRefusalCode::MalformedWire,
                &format!("/semantic_graph/nodes/{holder}")
            ),
            "unpaired argument {missing} must refuse"
        );
    }

    let mut proof_only = with_proof;
    for absent in [2, 6] {
        proof_only["semantic_graph"]["nodes"][holder]["body"]["arguments"][absent]["value"]
            ["members"] = json!([]);
    }
    proof_only["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .remove(children[1]);
    settle(&mut proof_only);
    assert!(matches!(
        read(&proof_only),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

/// Trace: FR-372-AC-6
#[trace("FR-372-AC-6")]
#[test]
fn repeat_admits_post_test_and_refuses_an_unknown_test_mode() {
    let (package, _) = protocol_holder_case("repeat");
    let holder = holder_position(&package);
    let mut post_test = package.clone();
    post_test["semantic_graph"]["nodes"][holder]["body"]["arguments"]
        .as_array_mut()
        .expect("repeat arguments")
        .push(json!({"term": "binding", "name": "test", "value": {
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": "post"
        }}));
    settle(&mut post_test);
    let post_test_holder = holder_position(&post_test);
    let mut pre_test_after = package.clone();
    settle(&mut pre_test_after);
    let pre_test_after_holder = holder_position(&pre_test_after);
    assert_eq!(
        canonical(&package["semantic_graph"]["nodes"][holder]),
        canonical(&pre_test_after["semantic_graph"]["nodes"][pre_test_after_holder]),
        "pre-test repeat node bytes remain unchanged when the optional test member is absent"
    );
    assert_eq!(
        package["semantic_graph"]["nodes"][holder]["node_id"],
        pre_test_after["semantic_graph"]["nodes"][pre_test_after_holder]["node_id"],
        "pre-test repeat identity remains stable"
    );
    assert_ne!(
        repeat_body_derived_id(&package, holder),
        repeat_body_derived_id(&post_test, post_test_holder),
        "adding the post-test member changes the body-derived repeat identity"
    );
    assert!(matches!(
        read(&post_test),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let mut pre_test_zero = package.clone();
    pre_test_zero["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]["members"]
        [0]["value"] = json!("0");
    settle(&mut pre_test_zero);
    assert!(
        matches!(
            read(&pre_test_zero),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "pre-test repeat with maximum zero is admitted at its node"
    );

    let mut zero_maximum = post_test.clone();
    let post_holder = holder_position(&zero_maximum);
    zero_maximum["semantic_graph"]["nodes"][post_holder]["body"]["arguments"][2]["value"]
        ["members"][0]["value"] = json!("0");
    settle(&mut zero_maximum);
    assert!(
        matches!(
            read(&zero_maximum),
            CheckedPackageV2ReadResult::Refused(ref refusal)
                if refusal.code == CheckedPackageRefusalCode::InvalidPackage
                    && refusal.cause == Some(CheckedPackageRefusalCause::InvalidValue)
        ),
        "post-test repeat with maximum zero refuses at the repeat node"
    );

    for maximum in [None, Some("1"), Some("3")] {
        let (mut bounded_post, children) = protocol_holder_case("repeat");
        let holder = holder_position(&bounded_post);
        if let Some(maximum) = maximum {
            bounded_post["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]
                ["members"][0]["value"] = json!(maximum);
        } else {
            bounded_post["semantic_graph"]["nodes"][holder]["body"]["arguments"][6]["value"]
                ["members"] = json!([]);
            bounded_post["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]
                ["members"] = json!([]);
            bounded_post["semantic_graph"]["nodes"]
                .as_array_mut()
                .expect("nodes")
                .remove(children[1]);
        }
        let holder = holder_position(&bounded_post);
        bounded_post["semantic_graph"]["nodes"][holder]["body"]["arguments"]
            .as_array_mut()
            .expect("repeat arguments")
            .push(json!({"term": "binding", "name": "test", "value": {
                "term": "literal", "type": node_id(&family_key("a1a1")),
                "value_kind": "text", "value": "post"
            }}));
        settle(&mut bounded_post);
        let result = read(&bounded_post);
        assert!(
            matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
            "post-test maximum {maximum:?} should admit: {result:?}"
        );
    }

    let mut pre_test = package.clone();
    pre_test["semantic_graph"]["nodes"][holder]["body"]["arguments"]
        .as_array_mut()
        .expect("repeat arguments")
        .push(json!({"term": "binding", "name": "test", "value": {
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": "pre"
        }}));
    settle(&mut pre_test);
    assert!(matches!(
        read(&pre_test),
        CheckedPackageV2ReadResult::Refused(ref refusal)
            if refusal.code == CheckedPackageRefusalCode::MalformedWire
    ));

    let (mut missing_test_binder, _) = protocol_holder_case("repeat");
    let holder = holder_position(&missing_test_binder);
    let finish = protocol_position(&missing_test_binder, "obligation");
    let finish_binder = missing_test_binder["semantic_graph"]["nodes"][finish]["body"]["arguments"]
        [0]["value"]["target"]
        .clone();
    missing_test_binder["semantic_graph"]["nodes"][holder]["body"]["arguments"][4]["value"] =
        json!({"term": "reference", "target": finish_binder});
    settle(&mut missing_test_binder);
    assert!(
        matches!(
            read(&missing_test_binder),
            CheckedPackageV2ReadResult::Refused(ref refusal)
                if refusal.code == CheckedPackageRefusalCode::MissingDeclaration
        ),
        "a repeat guard without test must refuse a binder outside the repeat body"
    );

    post_test["semantic_graph"]["nodes"][holder]["body"]["arguments"][7]["value"]["value"] =
        json!("middle");
    settle(&mut post_test);
    assert!(matches!(
        read(&post_test),
        CheckedPackageV2ReadResult::Refused(ref refusal)
            if refusal.code == CheckedPackageRefusalCode::MalformedWire
    ));
}

fn repeat_body_derived_id(package: &Value, holder: usize) -> Value {
    let body = package["semantic_graph"]["nodes"][holder]["body"].clone();
    let semantic_type = package["semantic_graph"]["nodes"][holder]["semantic_type"]["path"][0]
        .as_str()
        .expect("repeat semantic type path")
        .to_owned();
    node_id(&application_node_key(
        "protocol",
        "control",
        &semantic_type,
        &body,
    ))
}

/// Trace: FR-372-AC-7
#[trace("FR-372-AC-7")]
#[test]
fn repeat_back_edge_slots_admit_only_every_path_binders() {
    for test in [None, Some("post")] {
        let (mut package, children) = protocol_holder_case("repeat");
        let holder = holder_position(&package);
        let got = clause_parameter(&mut package, "got", "1");
        let got = retarget_parameter_to_object_reference(&mut package, &got);

        let role = package["semantic_graph"]["nodes"][holder]["body"]["arguments"][0]["value"]
            ["target"]
            .clone();
        package["semantic_graph"]["nodes"][children[0]]["body"]["operation"]["member"]
            ["operator"] = json!("event");
        package["semantic_graph"]["nodes"][children[0]]["body"]["arguments"] = json!([
            {"term": "binding", "name": "role", "value": {"term": "reference", "target": role}},
            {"term": "binding", "name": "compensation", "value": {"term": "aggregate", "members": []}},
            {"term": "binding", "name": "binder", "value": {"term": "reference", "target": got.clone()}},
            {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
            {"term": "binding", "name": "constraint", "value": {"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}}
        ]);
        let observed = boolean_expression(
            &mut package,
            "filament.op.reference.eq",
            &[got.clone(), got.clone()],
        );
        package["semantic_graph"]["nodes"][holder]["body"]["arguments"][1]["value"] =
            json!({"term": "aggregate", "members": [{"term": "reference", "target": observed}]});
        package["semantic_graph"]["nodes"][holder]["body"]["arguments"][3]["value"] = json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "invariant", "value": {"term": "reference", "target": observed}},
            {"term": "binding", "name": "variant", "value": {"term": "reference", "target": observed}}
        ]});
        if let Some(test) = test {
            package["semantic_graph"]["nodes"][holder]["body"]["arguments"][4]["value"] =
                json!({"term": "reference", "target": observed});
            package["semantic_graph"]["nodes"][holder]["body"]["arguments"]
                .as_array_mut()
                .expect("repeat arguments")
                .push(json!({"term": "binding", "name": "test", "value": {
                    "term": "literal", "type": node_id(&family_key("a1a1")),
                    "value_kind": "text", "value": test
                }}));
        }
        settle(&mut package);
        let result = read(&package);
        assert!(
            matches!(&result, CheckedPackageV2ReadResult::Admitted(_)),
            "repeat back-edge slots should admit for test={test:?}: {result:?}"
        );
    }

    let (mut package, children) = protocol_holder_case("repeat");
    let holder = holder_position(&package);
    let got = clause_parameter(&mut package, "got", "1");
    let got = retarget_parameter_to_object_reference(&mut package, &got);
    let role = package["semantic_graph"]["nodes"][holder]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let event_id = package["semantic_graph"]["nodes"][children[0]]["node_id"].clone();
    package["semantic_graph"]["nodes"][children[0]]["body"]["operation"]["member"]["operator"] =
        json!("event");
    package["semantic_graph"]["nodes"][children[0]]["body"]["arguments"] = json!([
        {"term": "binding", "name": "role", "value": {"term": "reference", "target": role}},
        {"term": "binding", "name": "compensation", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": got.clone()}},
        {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "constraint", "value": {"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}}
    ]);
    package["semantic_graph"]["nodes"][children[0]]["declaration"]["qualified_name"] = json!([
        "Example",
        "OrderFlow",
        "run",
        "Main",
        "Holder",
        "BranchChoice",
        "Left"
    ]);
    let nested_event_id = json!({
        "package": "test/families",
        "path": ["Example", "OrderFlow", "run", "Main", "Holder", "BranchChoice", "Left"],
        "ordinal": 0
    });
    reassign_node_id(&mut package, &event_id, &nested_event_id);
    let event_id = nested_event_id;
    let right_path = [
        "Example",
        "OrderFlow",
        "run",
        "Main",
        "Holder",
        "BranchChoice",
        "RightBranch",
    ];
    let other = clause_parameter(&mut package, "other", "1");
    let mut right_body = package["semantic_graph"]["nodes"][children[1]]["body"].clone();
    right_body["operation"]["member"]["operator"] = json!("event");
    right_body["arguments"] = json!([
        {"term": "binding", "name": "role", "value": {"term": "reference", "target": role}},
        {"term": "binding", "name": "compensation", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": other}},
        {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "constraint", "value": {"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}}
    ]);
    let right = protocol_named_node("control", &right_path, right_body, &[]);
    let right_id = right["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(right);
    let label = |value: &str| json!({"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": value});
    let truth = || json!({"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true});
    let choice_body = {
        let mut body = package["semantic_graph"]["nodes"][children[1]]["body"].clone();
        body["operation"]["member"]["operator"] = json!("choice");
        body["arguments"] = json!([
            {"term": "binding", "name": "owner", "value": {"term": "reference", "target": role}},
            {"term": "binding", "name": "visible", "value": {"term": "aggregate", "members": []}},
            {"term": "binding", "name": "cases", "value": {"term": "aggregate", "members": [
                {"term": "aggregate", "members": [
                    {"term": "binding", "name": "label", "value": label("Left")},
                    {"term": "binding", "name": "guard", "value": truth()},
                    {"term": "binding", "name": "body", "value": {"term": "reference", "target": event_id}}
                ]},
                {"term": "aggregate", "members": [
                    {"term": "binding", "name": "label", "value": label("Right")},
                    {"term": "binding", "name": "guard", "value": truth()},
                    {"term": "binding", "name": "body", "value": {"term": "reference", "target": right_id}}
                ]}
            ]}}
        ]);
        body
    };
    let choice_deps = [
        event_id["path"][0].as_str().expect("event key").to_owned(),
        right_id["path"][0].as_str().expect("right key").to_owned(),
        role["path"][0].as_str().expect("role key").to_owned(),
    ];
    let choice_path = [
        "Example",
        "OrderFlow",
        "run",
        "Main",
        "Holder",
        "BranchChoice",
    ];
    let choice = protocol_named_node("control", &choice_path, choice_body, &choice_deps);
    let choice_id = choice["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(choice);
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][5]["value"]["target"] =
        choice_id;
    let observed = boolean_expression(
        &mut package,
        "filament.op.reference.eq",
        &[got.clone(), got],
    );
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][1]["value"] =
        json!({"term": "aggregate", "members": [{"term": "reference", "target": observed}]});
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("repeat back-edge read from one choice branch must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::MissingDeclaration,
        "unexpected one-branch refusal: {refusal:?}"
    );
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
}

/// Trace: FR-038-AC-288, FR-038-AC-456
#[trace("TC-048", "FR-038-AC-456")]
#[test]
fn repeat_non_boolean_guard_refuses_at_guard_not_wire() {
    let (mut package, _) = protocol_holder_case("repeat");
    let holder = holder_position(&package);
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][4]["value"] = json!({
        "term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "yes"
    });
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][holder]["node_id"].clone();
    let mut expected = refusal_at_id(
        CheckedPackageRefusalCode::IllTyped,
        &format!("/semantic_graph/nodes/{holder}"),
        Some(CheckedPackageRefusalCause::NonBooleanRoot),
        &key,
    );
    expected.document_pointer = Some(
        filament_contract_model::JsonPointer::parse(&format!(
            "/semantic_graph/nodes/{holder}/body/arguments/4/value"
        ))
        .expect("guard pointer"),
    );
    assert_eq!(read(&package), expected);
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn await_checks_anchor_form_and_event_eligibility() {
    let (package, children) = protocol_holder_case("await");
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );
    let holder = holder_position(&package);

    let mut wrong_anchor = package.clone();
    wrong_anchor["semantic_graph"]["nodes"][holder]["body"]["arguments"][0]["value"]["members"]
        [1]["value"]["target"] =
        wrong_anchor["semantic_graph"]["nodes"][children[1]]["node_id"].clone();
    settle(&mut wrong_anchor);
    holder_refusal(
        &wrong_anchor,
        CheckedPackageRefusalCode::InvalidModelBinding,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        "/body/arguments/0/value/members/1/value/target",
    );

    let mut wrong_event = package;
    let role_position = protocol_position(&wrong_event, "role");
    let channel_position = add_member_channel(&mut wrong_event, role_position);
    let channel = wrong_event["semantic_graph"]["nodes"][channel_position]["node_id"].clone();
    let binder = wrong_event["semantic_graph"]["nodes"][children[0]]["body"]["arguments"][2]
        ["value"]["target"]
        .clone();
    wrong_event["semantic_graph"]["nodes"][children[0]]["body"]["operation"]["member"]
        ["operator"] = json!("send");
    wrong_event["semantic_graph"]["nodes"][children[0]]["body"]["arguments"] = json!([
        {"term": "binding", "name": "channel", "value": {"term": "reference", "target": channel}},
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
        {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "constraint", "value": {"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}}
    ]);
    settle(&mut wrong_event);
    holder_refusal(
        &wrong_event,
        CheckedPackageRefusalCode::UnsupportedConstruct,
        Some(CheckedPackageRefusalCause::DeclarationForm),
        "",
    );
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_event) else {
        panic!("ineligible send event must refuse");
    };
    assert_eq!(
        refusal.protocol_detail.as_deref(),
        Some(&CheckedProtocolRefusalDetail::AwaitedEvent {
            form: "send".into(),
            profile: filament_contract_model::CheckedArtifactRef {
                authority: "agent-ix".into(),
                identity: "filament.protocol.finite-global/v1".into(),
            },
        })
    );
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn await_inverted_interval_refuses_with_written_bounds() {
    let (mut package, _) = protocol_holder_case("await");
    let holder = holder_position(&package);
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]["members"][0]
        ["value"]["value"] = json!("2");
    settle(&mut package);
    holder_refusal(
        &package,
        CheckedPackageRefusalCode::IllTyped,
        Some(CheckedPackageRefusalCause::TypeMismatch),
        "/body/arguments/2/value",
    );
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("inverted await interval must refuse");
    };
    assert_eq!(
        refusal.protocol_detail.as_deref(),
        Some(&CheckedProtocolRefusalDetail::Interval {
            member: "within".into(),
            expected: "closed interval with lower <= upper".into(),
            actual: "[2, 1]".into(),
        })
    );
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn await_effect_event_requires_an_attempt_source() {
    let (mut package, children) = protocol_holder_case("await");
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    let reference = || json!({"term": "reference", "target": role});
    let binding =
        |name: &str, value: Value| json!({"term": "binding", "name": name, "value": value});
    let arguments = json!([
        binding("of", reference()),
        binding("binder", reference()),
        binding("related", json!({"term": "aggregate", "members": []})),
        binding(
            "constraint",
            json!({
                "term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true
            })
        )
    ]);
    package["semantic_graph"]["nodes"][children[0]]["body"]["operation"]["member"]["operator"] =
        json!("effect");
    package["semantic_graph"]["nodes"][children[0]]["body"]["arguments"] = arguments;
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][children[0]]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!(
                "/semantic_graph/nodes/{}/body/arguments/0/value/target",
                children[0]
            ),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key
        )
    );
}

/// Trace: FR-038-AC-288, FR-038-AC-290
#[trace("TC-048", "FR-038-AC-454")]
#[test]
fn await_admits_compensation_anchor_form() {
    let (mut state, _) = crate::checked_package_v2_frame_entries::state_operand_fixture();
    let object = state["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
        .expect("selected object type")["node_id"]
        .clone();
    let stale = state["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "composite_type" && node["semantic_form"] == "reference")
        .expect("reference type")["body"]["members"][0]["target"]
        .clone();
    reassign_node_id(&mut state, &stale, &object);
    let (mut package, children) = protocol_holder_case_on(state, "await");
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "await baseline: {:?}",
        read(&package)
    );
    let holder = holder_position(&package);
    let compensation = compensation_template(
        &mut package,
        &["Example", "OrderFlow", "compensate", "Undo"],
    );
    let awaited = package["semantic_graph"]["nodes"][children[0]]["body"]["arguments"][2]["value"]
        ["target"]
        .clone();
    let awaited = relevel_parameter(&mut package, &awaited, 4);
    package["semantic_graph"]["nodes"][children[0]]["body"]["arguments"][2]["value"]["target"] =
        awaited;
    let target = compensation["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(compensation);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][8]["value"]["members"] =
        json!([{"term": "reference", "target": target}]);
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][0]["value"]["members"][0]
        ["value"]["value"] = json!("compensation");
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][0]["value"]["members"][1]
        ["value"]["target"] = target;
    let root = protocol_position(&package, "control");
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["members"]
        .as_array_mut()
        .expect("root sequence")
        .rotate_right(2);
    settle(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "compensation anchor must admit: {:?}",
        read(&package)
    );

    let mut late_forward = package;
    let root = protocol_position(&late_forward, "control");
    late_forward["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["members"]
        .as_array_mut()
        .expect("root sequence")
        .rotate_left(2);
    settle(&mut late_forward);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&late_forward) else {
        panic!("compensation forward effect after await must cycle");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DefinitionCycle)
    );
    assert!(matches!(
        refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::CausalCycle { controls }) if controls.len() >= 2
    ));
}

fn compensation_template(package: &mut Value, declaration: &[&str]) -> Value {
    let role =
        package["semantic_graph"]["nodes"][protocol_position(package, "role")]["node_id"].clone();
    let root = protocol_position(package, "control");
    let nested_await = package["semantic_graph"]["nodes"][root]["body"]["operation"]["member"]
        ["operator"]
        == "sequence";
    let attempt_binder = clause_parameter(package, "attempt", "1");
    let effect_binder = clause_parameter(package, "effect", "2");
    let event_binder = clause_parameter(package, "event", "3");
    let finish_binder = clause_parameter(package, "closed_after_effect", "4");
    let forward_binder = clause_parameter(package, "forward", "1");
    let trigger_binder = clause_parameter(package, "trigger", "3");
    let recovery_binder = clause_parameter(package, "recovery", "7");
    let finish = protocol_position(package, "obligation");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]["target"] =
        finish_binder;
    let root_event = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["semantic_form"] == "control"
                && node["body"]["operation"]["member"]["operator"] == "event"
                && (!nested_await || node["declaration"]["qualified_name"][4] == "Anchor")
        })
        .expect("event control");
    package["semantic_graph"]["nodes"][root_event]["body"]["arguments"][2]["value"]["target"] =
        event_binder;
    let anchor = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "operation_anchor")
        .expect("operation anchor")["node_id"]
        .clone();
    let namespace = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "namespace")
        .expect("namespace model")
        .clone();
    let mut record_type = namespace;
    record_type["semantic_form"] = json!("record_value_type");
    let record_key = "fixture/protocol-body/structural_key/4978".to_owned();
    record_type["node_id"] = node_id(&record_key);
    let record_target = record_type["node_id"].clone();
    let parameter = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "value" && node["semantic_form"] == "parameter")
        .expect("parameter")
        .clone();
    let retry_binder = |name: &str, level: usize| {
        let mut node = parameter.clone();
        node["semantic_type"] = record_target.clone();
        node["body"]["members"][0]["value"]["value"] = json!(name);
        node["body"]["members"][1]["value"]["value"] = json!(level.to_string());
        node["node_id"] = node_id(&format!(
            "fixture/protocol-body/retry-binder/{name}/{level}"
        ));
        node
    };
    let earlier = retry_binder("earlier", 5);
    let later = retry_binder("later", 6);
    let earlier_target = earlier["node_id"].clone();
    let later_target = later["node_id"].clone();
    let capture_binder = |name: &str, level: usize| {
        let mut node = parameter.clone();
        node["body"]["members"][0]["value"]["value"] = json!(name);
        node["body"]["members"][1]["value"]["value"] = json!(level.to_string());
        node["node_id"] = node_id(&format!(
            "fixture/protocol-body/capture-binder/{name}/{level}"
        ));
        node
    };
    let registration = capture_binder("registration", 2);
    let activation = capture_binder("activation", 4);
    let registration_target = registration["node_id"].clone();
    let activation_target = activation["node_id"].clone();
    let group = || json!({"term": "aggregate", "members": []});
    let binding =
        |name: &str, value: Value| json!({"term": "binding", "name": name, "value": value});
    let reference = |target: &Value| json!({"term": "reference", "target": target});
    let boolean = || {
        json!({"term": "literal", "type": node_id(&family_key("aaaa")),
        "value_kind": "boolean", "value": true})
    };
    let integer = |value: &str| {
        json!({"term": "literal", "type": node_id(&family_key("a3a3")),
        "value_kind": "integer", "value": value})
    };
    let mut attempt_body = package["semantic_graph"]["nodes"][root]["body"].clone();
    attempt_body["operation"]["member"]["operator"] = json!("attempt");
    attempt_body["arguments"] = json!([
        binding("role", reference(&role)),
        binding("operation", reference(&anchor)),
        binding("ordering", group()),
        binding("contracts", group()),
        binding("binder", reference(&attempt_binder)),
        binding("related", group()),
        binding("constraint", boolean())
    ]);
    let attempt = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "ForwardAttempt"],
        attempt_body,
        &[],
    );
    let attempt_target = attempt["node_id"].clone();
    let mut effect_body = package["semantic_graph"]["nodes"][root]["body"].clone();
    effect_body["operation"]["member"]["operator"] = json!("effect");
    effect_body["arguments"] = json!([
        binding("of", reference(&attempt_target)),
        binding("binder", reference(&effect_binder)),
        binding("related", group()),
        binding("constraint", boolean())
    ]);
    let effect = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "ForwardEffect"],
        effect_body,
        &[],
    );
    let effect_target = effect["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([
            record_type,
            earlier,
            later,
            registration,
            activation,
            attempt,
            effect,
        ]);
    let root_body = &mut package["semantic_graph"]["nodes"][root]["body"];
    if root_body["operation"]["member"]["operator"] == "sequence" {
        root_body["arguments"][0]["value"]["members"]
            .as_array_mut()
            .expect("sequence children")
            .extend([reference(&attempt_target), reference(&effect_target)]);
    } else {
        let original_target = package["semantic_graph"]["nodes"][root]["node_id"].clone();
        package["semantic_graph"]["nodes"][root]["declaration"]["qualified_name"] =
            json!(["Example", "OrderFlow", "run", "Main", "Event"]);
        let event_target = node_id("qualified:Example/OrderFlow/run/Main/Event");
        // Assign the moved control its declared structural path before adding
        // the replacement sequence at Main. Retarget existing references to
        // the moved event while Main remains available for the sequence.
        reassign_node_id(package, &original_target, &event_target);
        let mut sequence_body = package["semantic_graph"]["nodes"][root]["body"].clone();
        sequence_body["operation"]["member"]["operator"] = json!("sequence");
        sequence_body["arguments"] = json!([binding(
            "children",
            json!({"term": "aggregate", "members": [
                reference(&attempt_target),
                reference(&effect_target),
                reference(&event_target)
            ]})
        )]);
        let sequence = protocol_named_node(
            "control",
            &["Example", "OrderFlow", "run", "Main"],
            sequence_body,
            &[],
        );
        let sequence_target = sequence["node_id"].clone();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(sequence);
        let clause = clause_position(package);
        package["semantic_graph"]["nodes"][clause]["body"]["arguments"][11]["value"]["target"] =
            sequence_target;
    }
    let body =
        package["semantic_graph"]["nodes"][protocol_position(package, "control")]["body"].clone();
    let mut compensation = protocol_named_node("compensation", declaration, body, &[]);
    compensation["body"]["operation"]["member"]["operator"] = json!("compensate");
    compensation["body"]["temporal_profile"] = json!({"authority":"agent-ix", "identity":"filament.temporal.event-position.false-extension/v1"});
    compensation["body"]["arguments"] = json!([
        binding("forward", reference(&effect_target)),
        binding("forward_binder", reference(&forward_binder)),
        binding("role", reference(&role)),
        binding("operation", reference(&anchor)),
        binding(
            "clock",
            json!({"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "clock"})
        ),
        binding(
            "registration_captures",
            json!({"term": "aggregate", "members": [
                {"term": "aggregate", "members": [
                    binding("binder", reference(&registration_target)),
                    binding("initializer", boolean())
                ]}
            ]})
        ),
        binding(
            "trigger",
            json!({"term": "aggregate", "members": [
                binding("binder", reference(&trigger_binder)), binding("guard", boolean())
            ]})
        ),
        binding(
            "activation_captures",
            json!({"term": "aggregate", "members": [
                {"term": "aggregate", "members": [
                    binding("binder", reference(&activation_target)),
                    binding("initializer", boolean())
                ]}
            ]})
        ),
        binding(
            "within",
            json!({"term": "aggregate", "members": [
                binding("lower", integer("0")), binding("upper", integer("1"))
            ]})
        ),
        binding(
            "attempts",
            json!({"term": "aggregate", "members": [
                binding("maximum", integer("1")), binding("record_type", reference(&record_target))
            ]})
        ),
        binding(
            "retry",
            json!({"term": "aggregate", "members": [
                binding("earlier", reference(&earlier_target)),
                binding("later", reference(&later_target)), binding("relation", boolean())
            ]})
        ),
        binding("commit", group()),
        binding(
            "recovery",
            json!({"term": "aggregate", "members": [
                binding("binder", reference(&recovery_binder)), binding("predicate", boolean())
            ]})
        )
    ]);
    compensation
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn repeat_maximum_and_await_interval_reject_negative_bounds_at_wire() {
    let (mut repeated, _) = protocol_holder_case("repeat");
    let holder = holder_position(&repeated);
    repeated["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]["members"][0]
        ["value"] = json!("-1");
    assert_eq!(
        read(&repeated),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidPackage,
            &format!("/semantic_graph/nodes/{holder}/body/arguments/2/value/members/0"),
            Some(CheckedPackageRefusalCause::InvalidValue),
            &repeated["semantic_graph"]["nodes"][holder]["node_id"],
        )
    );

    let (mut awaited, _) = protocol_holder_case("await");
    let holder = holder_position(&awaited);
    awaited["semantic_graph"]["nodes"][holder]["body"]["arguments"][2]["value"]["members"][1]
        ["value"]["value"] = json!("-1");
    assert_eq!(
        read(&awaited),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidPackage,
            &format!("/semantic_graph/nodes/{holder}/body/arguments/2/value/members/1/value"),
            Some(CheckedPackageRefusalCause::InvalidValue),
            &awaited["semantic_graph"]["nodes"][holder]["node_id"],
        )
    );
}

/// Trace: FR-038-AC-283
#[trace("TC-048", "FR-038-AC-283")]
#[test]
fn protocol_declaration_occurrences_reject_generated_role() {
    let mut package = v2_all_families();
    let position = clause_position(&package);
    package["semantic_graph"]["nodes"][position]["occurrences"][0]["role"] = json!("generated");
    rebuild_source_map(&mut package);
    refresh_identity(&mut package);
    assert_eq!(
        read(&package),
        refusal(
            CheckedPackageRefusalCode::MalformedWire,
            &format!("/semantic_graph/nodes/{position}"),
        )
    );
}

/// Trace: FR-038-AC-283
#[trace("TC-048", "FR-038-AC-283")]
#[test]
fn declared_role_source_occurrences_leave_structural_identity_stable() {
    let (mut package, position) = package_with_member_role();
    let original_key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    let package_name = package["name"].clone();
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let source_row = package["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .find(|row| row["node_id"] == original_key)
        .expect("role source row")
        .clone();
    package["semantic_graph"]["nodes"][position]["occurrences"]
        .as_array_mut()
        .expect("role occurrences")
        .push(json!({"role": "declaration", "ordinal": 1}));
    let mut second_row = source_row.clone();
    second_row["ordinal"] = json!(1);
    second_row["regions"][0]["start"] = json!(1000);
    second_row["regions"][0]["end"] = json!(1005);
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(second_row);
    refresh_identity(&mut package);

    assert_eq!(
        package["semantic_graph"]["nodes"][position]["node_id"],
        original_key
    );
    assert_eq!(package["name"], package_name);
    let admitted = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(admitted) => admitted,
        other => panic!("second declared role source must admit: {other:?}"),
    };
    assert_eq!(
        admitted
            .graph()
            .node(position)
            .expect("graph position exists")
            .occurrences()
            .len(),
        2
    );
    assert_eq!(
        admitted
            .source_map()
            .iter()
            .filter(|row| row.node_id
                == admitted
                    .document_held_id(position)
                    .expect("graph node")
                    .clone())
            .count(),
        2
    );

    let second_region = &mut package["source_map"]
        .as_array_mut()
        .expect("source map")
        .iter_mut()
        .find(|row| row["node_id"] == original_key && row["ordinal"] == json!(1))
        .expect("second role source row")["regions"][0];
    second_region["start"] = json!(2000);
    second_region["end"] = json!(2005);
    refresh_identity(&mut package);
    assert_eq!(package["name"], package_name);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

/// Trace: FR-038-AC-283
#[trace("TC-048", "FR-038-AC-283")]
#[test]
fn reordered_role_declaration_sources_preserve_set_backed_identities() {
    let (mut package, first) = package_with_member_role();
    let second_node = protocol_named_node(
        "role",
        &["Example", "OrderFlow", "role", "Other"],
        protocol_role_node()["body"].clone(),
        &[family_key("1616")],
    );
    let second_key = second_node["node_id"].clone();
    let second = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(second_node);
    let first_key = package["semantic_graph"]["nodes"][first]["node_id"].clone();
    let mut role_keys = [first_key.clone(), second_key.clone()];
    role_keys.sort_by_key(checked_node_id);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][3]["value"]["members"] =
        json!(role_keys
            .iter()
            .map(|key| json!({"term": "reference", "target": key}))
            .collect::<Vec<_>>());
    settle(&mut package);
    let first_key = package["semantic_graph"]["nodes"][first]["node_id"].clone();
    let second_key = package["semantic_graph"]["nodes"][second]["node_id"].clone();
    let clause_key = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
    let package_name = package["name"].clone();
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "source-reorder baseline: {:?}",
        read(&package)
    );

    let rows = package["source_map"].as_array_mut().expect("source map");
    let first_row = rows
        .iter()
        .position(|row| row["node_id"] == first_key)
        .expect("first role source");
    let second_row = rows
        .iter()
        .position(|row| row["node_id"] == second_key)
        .expect("second role source");
    let first_region = rows[first_row]["regions"].clone();
    let second_region = rows[second_row]["regions"].clone();
    let first_start = first_region[0]["start"].as_u64().expect("first start");
    let second_start = second_region[0]["start"].as_u64().expect("second start");
    assert!(first_start < second_start);
    rows[first_row]["regions"] = second_region;
    rows[second_row]["regions"] = first_region;
    assert_eq!(rows[first_row]["regions"][0]["start"], json!(second_start));
    assert_eq!(rows[second_row]["regions"][0]["start"], json!(first_start));
    refresh_identity(&mut package);

    assert_eq!(
        package["semantic_graph"]["nodes"][first]["node_id"],
        first_key
    );
    assert_eq!(
        package["semantic_graph"]["nodes"][second]["node_id"],
        second_key
    );
    assert_eq!(
        package["semantic_graph"]["nodes"][clause]["node_id"],
        clause_key
    );
    assert_eq!(package["name"], package_name);
    let admitted = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(admitted) => admitted,
        other => panic!("source-reordered role declarations must admit: {other:?}"),
    };
    assert_eq!(
        admitted
            .document_held_id(first)
            .expect("graph node")
            .clone(),
        admitted.source_map()[first_row].node_id
    );
    assert_eq!(
        admitted
            .document_held_id(second)
            .expect("graph node")
            .clone(),
        admitted.source_map()[second_row].node_id
    );
    assert_eq!(
        admitted.source_map()[first_row].regions[0].start,
        second_start
    );
    assert_eq!(
        admitted.source_map()[second_row].regions[0].start,
        first_start
    );
}

/// Trace: FR-038-AC-283
#[trace("TC-048", "FR-038-AC-283")]
#[test]
fn wrong_role_path_rekeys_but_refuses_at_declaration() {
    let (mut package, position) = package_with_member_role();
    let original_key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    let package_name = package["name"].clone();
    package["semantic_graph"]["nodes"][position]["declaration"]["qualified_name"][2] =
        json!("channel");
    settle_after_structural_rekey(&mut package);
    assert_ne!(
        package["semantic_graph"]["nodes"][position]["node_id"],
        original_key
    );
    assert_eq!(package["name"], package_name);
    let key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{position}"),
            None,
            &key,
        )
    );
}

/// Trace: FR-038-AC-283
#[trace("TC-048", "FR-038-AC-283")]
#[test]
fn changed_role_name_with_retained_structural_path_refuses() {
    let (mut package, position) = package_with_member_role();
    let retained_key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    package["semantic_graph"]["nodes"][position]["declaration"]["qualified_name"][3] =
        json!("Other");
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidPackage,
            &format!("/semantic_graph/nodes/{position}/node_id/path"),
            Some(CheckedPackageRefusalCause::DeclarationNominalMismatch),
            &retained_key,
        )
    );
}

/// Trace: FR-038-AC-283
#[trace("TC-048", "FR-038-AC-283")]
#[test]
fn queue_requires_no_declaration_and_generated_occurrences() {
    for keep_declaration in [true, false] {
        let mut package = v2_all_families();
        let clause = clause_position(&package);
        let target = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
        let text_type = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "text")
            .expect("text type")["node_id"]
            .clone();
        let integer_type = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "integer")
            .expect("integer type")["node_id"]
            .clone();
        let text = |value: &str| json!({"term": "literal", "type": text_type, "value_kind": "text", "value": value});
        let binding =
            |name: &str, value: Value| json!({"term": "binding", "name": name, "value": value});
        let mut node = protocol_role_node();
        node["semantic_form"] = json!("queue");
        node["body"]["operation"]["member"]["operator"] = json!("queue");
        node["body"]["arguments"] = json!([
            binding("channel", json!({"term": "reference", "target": target})),
            binding(
                "capacity",
                json!({"term": "aggregate", "members": [
                    binding("kind", text("literal")),
                    binding("value", json!({"term": "literal", "type": integer_type,
                        "value_kind": "integer", "value": "1"}))
                ]})
            ),
            binding("overflow", text("reject")),
            binding("loss", json!({"term": "aggregate", "members": []})),
        ]);
        if !keep_declaration {
            node.as_object_mut().expect("node").remove("declaration");
        } else {
            node["occurrences"][0]["role"] = json!("generated");
        }
        let position = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .len();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(node);
        settle(&mut package);
        assert_eq!(
            read(&package),
            refusal(
                CheckedPackageRefusalCode::MalformedWire,
                &format!("/semantic_graph/nodes/{position}"),
            )
        );
    }
}

/// Trace: FR-038-AC-283
#[trace("TC-048", "FR-038-AC-283")]
#[test]
fn admitted_queue_has_only_generated_occurrences_and_no_declaration() {
    let (package, position) = package_with_member_queue();
    assert!(package["semantic_graph"]["nodes"][position]
        .get("declaration")
        .is_none());
    assert_eq!(
        package["semantic_graph"]["nodes"][position]["occurrences"],
        json!([{"role": "generated", "ordinal": 0}])
    );
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let mut declaration_role = package.clone();
    declaration_role["semantic_graph"]["nodes"][position]["occurrences"][0]["role"] =
        json!("declaration");
    rebuild_source_map(&mut declaration_role);
    refresh_identity(&mut declaration_role);
    assert_eq!(
        read(&declaration_role),
        refusal(
            CheckedPackageRefusalCode::MalformedWire,
            &format!("/semantic_graph/nodes/{position}"),
        )
    );

    let mut named_queue = package;
    named_queue["semantic_graph"]["nodes"][position]["declaration"] =
        json!({"qualified_name": ["Example", "OrderFlow", "queue", "Work"]});
    refresh_identity(&mut named_queue);
    assert_eq!(
        read(&named_queue),
        refusal(
            CheckedPackageRefusalCode::MalformedWire,
            &format!("/semantic_graph/nodes/{position}"),
        )
    );
}

#[trace("TC-048")]
#[test]
fn duplicate_role_name_precedes_its_member_target_defect() {
    let mut package = v2_all_families();
    let first = protocol_role_node();
    let target = package["semantic_graph"]["nodes"][0]["node_id"].clone();
    let mut second_body = first["body"].clone();
    second_body["arguments"][0]["value"]["target"] = target.clone();
    let mut second = protocol_named_node(
        "role",
        &["Example", "OrderFlow", "role", "Worker"],
        second_body,
        &[target["path"][0].as_str().expect("digest").to_owned()],
    );
    second["node_id"]["ordinal"] = json!(1);
    let first_key = first["node_id"].clone();
    let second_key = second["node_id"].clone();
    let base = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([first, second]);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][3]["value"]["members"] = json!([
        {"term": "reference", "target": first_key},
        {"term": "reference", "target": second_key},
    ]);
    settle(&mut package);
    let position = base + 1;
    let key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::AmbiguousDeclaration,
            &format!("/semantic_graph/nodes/{position}/declaration/qualified_name"),
            Some(CheckedPackageRefusalCause::AmbiguousName),
            &key,
        )
    );
}

#[trace("TC-048")]
#[test]
fn duplicate_control_names_under_one_holder_refuse_in_structural_order() {
    let mut package = v2_all_families();
    let root = protocol_position(&package, "control");
    let first_body = package["semantic_graph"]["nodes"][root]["body"].clone();
    let mut second_body = first_body.clone();
    second_body["operation"]["member"]["operator"] = json!("check");
    let boolean = package["semantic_graph"]["nodes"][root]["semantic_type"].clone();
    second_body["arguments"] = json!([{
        "term": "binding", "name": "condition", "value": {
            "term": "literal", "type": boolean, "value_kind": "boolean", "value": true
        }
    }]);
    let path = &["Example", "OrderFlow", "run", "Main", "Done"];
    let first = protocol_named_node("control", path, first_body, &[]);
    let mut second = protocol_named_node("control", path, second_body, &[]);
    second["node_id"]["ordinal"] = json!(1);
    let first_key = first["node_id"].clone();
    let second_key = second["node_id"].clone();
    let base = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([first, second]);
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["members"] = json!([
        {"term": "reference", "target": first_key},
        {"term": "reference", "target": second_key}
    ]);
    settle(&mut package);
    let position = base + 1;
    let key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::AmbiguousDeclaration,
            &format!("/semantic_graph/nodes/{position}/declaration/qualified_name"),
            Some(CheckedPackageRefusalCause::AmbiguousName),
            &key,
        )
    );
}

#[trace("TC-048")]
#[test]
fn protocol_application_placement_precedes_duplicate_declaration() {
    let mut package = v2_all_families();
    let clause = clause_position(&package);
    let mut duplicate_body = package["semantic_graph"]["nodes"][clause]["body"].clone();
    let boolean = package["semantic_graph"]["nodes"][clause]["semantic_type"].clone();
    duplicate_body["arguments"][10]["value"]["members"] = json!([{
        "term": "literal", "type": boolean,
        "value_kind": "text", "value": "adversarial"
    }]);
    append_duplicate_clause(&mut package, duplicate_body);
    let function = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "function"
                && node["semantic_form"] == "pure_function"
                && node["body"]["term"] == "application"
        })
        .expect("function application");
    package["semantic_graph"]["nodes"][function]["body"] =
        package["semantic_graph"]["nodes"][clause]["body"].clone();
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][function]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!("/semantic_graph/nodes/{function}"),
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            &key,
        )
    );
}

fn package_with_member_role() -> (Value, usize) {
    package_with_member_role_on(v2_all_families())
}

fn whole_model_role(identity: &str) -> (Value, usize) {
    let (mut package, role) = package_with_member_role();
    package["semantic_graph"]["nodes"][role]["body"]["arguments"][0]["value"] = json!({
        "term": "literal", "type": node_id(&family_key("a1a1")),
        "value_kind": "text", "value": identity,
    });
    settle(&mut package);
    (package, role)
}

fn package_with_member_role_on(mut package: Value) -> (Value, usize) {
    let role = protocol_role_node();
    let key = role["node_id"].clone();
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(role);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][3]["value"]["members"] =
        json!([{"term": "reference", "target": key}]);
    settle(&mut package);
    (package, position)
}

fn package_with_replicated_role() -> (Value, usize) {
    let (mut package, role) = package_with_member_role();
    let model =
        package["semantic_graph"]["nodes"][role]["body"]["arguments"][0]["value"]["target"].clone();
    let reference_body = json!({"term": "aggregate", "members": [
        {"term": "reference", "target": model}
    ]});
    let reference_type = "fixture/protocol-body/structural_key/5746".to_owned();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": node_id(&reference_type),
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "composite_type", "semantic_form": "reference",
            "semantic_type": node_id(&reference_type), "dependencies": [model],
            "occurrences": [{"role": "type", "ordinal": 0}],
            "body": reference_body,
        }));
    let mut binder = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_id"] == node_id(&family_key("p-close")))
        .expect("parameter")
        .clone();
    binder["semantic_type"] = node_id(&reference_type);
    let binder_key = "fixture/protocol-body/structural_key/5766".to_owned();
    binder["node_id"] = node_id(&binder_key);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(binder);
    package["semantic_graph"]["nodes"][role]["body"]["arguments"][1]["value"]["members"] = json!([
        {"term": "binding", "name": "population", "value": {
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": "orders"}},
        {"term": "binding", "name": "max", "value": {
            "term": "literal", "type": node_id(&family_key("a3a3")),
            "value_kind": "integer", "value": "2"}},
        {"term": "binding", "name": "binder", "value": {
            "term": "reference", "target": node_id(&binder_key)}},
        {"term": "binding", "name": "lifetime", "value": {
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": "workflow"}},
    ]);
    settle(&mut package);
    (package, role)
}

fn package_with_member_channel() -> (Value, usize, usize) {
    let (mut package, role) = package_with_member_role();
    let position = add_member_channel(&mut package, role);
    (package, role, position)
}

fn add_member_channel(package: &mut Value, role: usize) -> usize {
    let role_key = package["semantic_graph"]["nodes"][role]["node_id"].clone();
    let boolean = node_id(&family_key("aaaa"));
    let text = |value: &str| {
        json!({
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": value
        })
    };
    let binding =
        |name: &str, value: Value| json!({"term": "binding", "name": name, "value": value});
    let reference = |target: &Value| json!({"term": "reference", "target": target});
    let mut body =
        package["semantic_graph"]["nodes"][protocol_position(package, "control")]["body"].clone();
    body["operation"]["member"]["operator"] = json!("channel");
    body["arguments"] = json!([
        binding("from", reference(&role_key)),
        binding("to", reference(&role_key)),
        binding("carries", reference(&boolean)),
        binding(
            "ordering",
            json!({"term": "aggregate", "members": [binding("kind", text("unordered"))]})
        ),
        binding("delivery", text("unknown")),
    ]);
    let channel = protocol_named_node(
        "channel",
        &["Example", "OrderFlow", "channel", "Link"],
        body,
        &[
            role_key["path"][0].as_str().expect("digest").to_owned(),
            family_key("aaaa"),
        ],
    );
    let channel_key = channel["node_id"].clone();
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(channel);
    let clause = clause_position(package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][5]["value"]["members"] =
        json!([reference(&channel_key)]);
    settle(package);
    position
}

fn package_with_member_queue() -> (Value, usize) {
    let (mut package, _, channel) = package_with_member_channel();
    let channel_key = package["semantic_graph"]["nodes"][channel]["node_id"].clone();
    let text = |value: &str| {
        json!({
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": value
        })
    };
    let binding =
        |name: &str, value: Value| json!({"term": "binding", "name": name, "value": value});
    let mut body = package["semantic_graph"]["nodes"][channel]["body"].clone();
    body["operation"]["member"]["operator"] = json!("queue");
    body["arguments"] = json!([
        binding(
            "channel",
            json!({"term": "reference", "target": channel_key})
        ),
        binding(
            "capacity",
            json!({"term": "aggregate", "members": [
                binding("kind", text("literal")),
                binding("value", json!({"term": "literal", "type": node_id(&family_key("a3a3")),
                    "value_kind": "integer", "value": "4"})),
            ]})
        ),
        binding("overflow", text("reject")),
        binding("loss", json!({"term": "aggregate", "members": []})),
    ]);
    let mut queue = protocol_named_node("queue", &[], body, &[]);
    queue
        .as_object_mut()
        .expect("queue node")
        .remove("declaration");
    queue["occurrences"][0]["role"] = json!("generated");
    let queue_key = queue["node_id"].clone();
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(queue);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][6]["value"]["members"] =
        json!([{"term": "reference", "target": queue_key}]);
    settle(&mut package);
    (package, position)
}

pub(super) fn package_with_send() -> (Value, usize, usize) {
    let (mut package, _) = package_with_member_queue();
    let channel = protocol_position(&package, "channel");
    let root = protocol_position(&package, "control");
    let binder = package["semantic_graph"]["nodes"][protocol_position(&package, "obligation")]
        ["body"]["arguments"][0]["value"]["target"]
        .clone();
    let channel_key = package["semantic_graph"]["nodes"][channel]["node_id"].clone();
    let body = &mut package["semantic_graph"]["nodes"][root]["body"];
    body["operation"]["member"]["operator"] = json!("send");
    body["arguments"] = json!([
        {"term": "binding", "name": "channel", "value": {"term": "reference", "target": channel_key}},
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
        {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "constraint", "value": {
            "term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true
        }}
    ]);
    let finish_binder = clause_parameter(&mut package, "finished", "2");
    let finish = protocol_position(&package, "obligation");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]["target"] =
        finish_binder;
    settle(&mut package);
    (package, root, channel)
}

fn package_with_step_control(operator: &str) -> (Value, usize) {
    package_with_step_control_on(v2_all_families(), operator)
}

fn package_with_step_control_on(mut package: Value, operator: &str) -> (Value, usize) {
    // StatePackage's reference type is built from its historical object key.
    // The composed package uses the source-owned object's structural ID.
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let object = nodes
        .iter()
        .find(|node| node["node_tag"] == "model" && node["semantic_form"] == "object_type")
        .expect("selected object type")["node_id"]
        .clone();
    if let Some(stale) = nodes
        .iter()
        .find(|node| {
            node["node_tag"] == "composite_type"
                && node["semantic_form"] == "reference"
                && node["node_id"]["path"][0]
                    .as_str()
                    .is_some_and(|part| part.starts_with("fixture/frame/reference/"))
        })
        .map(|node| node["body"]["members"][0]["target"].clone())
    {
        if stale != object {
            reassign_node_id(&mut package, &stale, &object);
        }
    }
    let (mut package, _) = package_with_member_role_on(package);
    let root = protocol_position(&package, "control");
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    let binder = package["semantic_graph"]["nodes"][protocol_position(&package, "obligation")]
        ["body"]["arguments"][0]["value"]["target"]
        .clone();
    let boolean = json!({
        "term": "literal", "type": node_id(&family_key("aaaa")),
        "value_kind": "boolean", "value": true
    });
    let arguments = match operator {
        "attempt" => {
            json!([
                {"term": "binding", "name": "role", "value": {"term": "reference", "target": role}},
                {"term": "binding", "name": "operation", "value": {"term": "reference", "target": role}},
                {"term": "binding", "name": "ordering", "value": {"term": "aggregate", "members": []}},
                {"term": "binding", "name": "contracts", "value": {"term": "aggregate", "members": []}},
                {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
                {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
                {"term": "binding", "name": "constraint", "value": boolean}
            ])
        }
        "event" => json!([
            {"term": "binding", "name": "role", "value": {"term": "reference", "target": role}},
            {"term": "binding", "name": "compensation", "value": {"term": "aggregate", "members": []}},
            {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
            {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
            {"term": "binding", "name": "constraint", "value": boolean}
        ]),
        "commit" => json!([
            {"term": "binding", "name": "role", "value": {"term": "reference", "target": role}},
            {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
            {"term": "binding", "name": "constraint", "value": boolean}
        ]),
        "effect" => json!([
            {"term": "binding", "name": "of", "value": {"term": "reference", "target": role}},
            {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
            {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
            {"term": "binding", "name": "constraint", "value": boolean}
        ]),
        _ => panic!("unsupported fixture operator"),
    };
    let body = &mut package["semantic_graph"]["nodes"][root]["body"];
    body["operation"]["member"]["operator"] = json!(operator);
    body["arguments"] = arguments;
    let finish_binder = clause_parameter(&mut package, "finished", "2");
    let finish = protocol_position(&package, "obligation");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]["target"] =
        finish_binder;
    settle(&mut package);
    (package, root)
}

/// Trace: FR-038-AC-288
#[trace("TC-048", "FR-038-AC-454")]
#[test]
fn event_and_commit_check_local_references_and_boolean_constraints() {
    for operator in ["event", "commit"] {
        let (mut package, root) = package_with_step_control(operator);
        assert!(
            matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
            "{operator}: {:?}",
            read(&package)
        );
        let ordinal = if operator == "event" { 4 } else { 2 };
        package["semantic_graph"]["nodes"][root]["body"]["arguments"][ordinal]["value"] = json!({"term": "literal", "type": node_id(&family_key("a1a1")),
                "value_kind": "text", "value": "wrong"});
        settle(&mut package);
        let key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
        assert_eq!(
            read(&package),
            refusal_at_id(
                CheckedPackageRefusalCode::IllTyped,
                &format!("/semantic_graph/nodes/{root}/body/arguments/{ordinal}/value"),
                Some(CheckedPackageRefusalCause::NonBooleanRoot),
                &key
            )
        );
    }
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn attempt_requires_a_state_operation_anchor() {
    let (package, root) = package_with_step_control("attempt");
    let key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{root}/body/arguments/1/value/target"),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key
        )
    );
}

fn package_with_admitted_attempt() -> (Value, usize, Value) {
    let (state, _) = crate::checked_package_v2_frame_entries::state_operand_fixture();
    let (mut package, root) = package_with_step_control_on(state, "attempt");
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let anchor = nodes
        .iter()
        .find(|node| node["semantic_form"] == "operation_anchor")
        .expect("operation anchor")["node_id"]
        .clone();
    let precondition = nodes
        .iter()
        .find(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "precondition"
        })
        .expect("precondition")["node_id"]
        .clone();
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][1]["value"]["target"] =
        anchor.clone();
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][3]["value"]["members"] =
        json!([{"term": "reference", "target": precondition}]);
    settle(&mut package);
    (package, root, anchor)
}

pub(crate) fn package_with_operation_contract_record() -> (Value, usize) {
    let (package, claim_position) =
        crate::checked_package_v2_frame_entries::state_operand_fixture();
    let fixture = add_state_clause_operation_contract_record(package, claim_position);
    assert!(
        matches!(read(&fixture.0), CheckedPackageV2ReadResult::Admitted(_)),
        "operation-contract fixture must admit before mutation: {:?}",
        read(&fixture.0)
    );
    fixture
}

pub(crate) fn add_state_clause_operation_contract_record(
    package: Value,
    claim_position: usize,
) -> (Value, usize) {
    add_state_clause_operation_contract_record_for_occurrence(package, claim_position, 0)
}

pub(crate) fn add_state_clause_operation_contract_record_for_occurrence(
    mut package: Value,
    claim_position: usize,
    occurrence_ordinal: u64,
) -> (Value, usize) {
    let claim = package["semantic_graph"]["nodes"][claim_position].clone();
    let claim_id = claim["node_id"].clone();
    let occurrence = claim["occurrences"]
        .as_array()
        .expect("claim occurrences")
        .iter()
        .find(|occurrence| {
            occurrence["role"] == "claim"
                && occurrence["ordinal"].as_u64() == Some(occurrence_ordinal)
        })
        .expect("requested claim occurrence")
        .clone();
    let result_bound = claim["semantic_type"].clone();
    let scalar_type = |form: &str| {
        package["semantic_graph"]["nodes"]
            .as_array()
            .expect("graph nodes")
            .iter()
            .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == form)
            .expect("scalar type")
            .get("node_id")
            .expect("type id")
            .clone()
    };
    let integer_type = scalar_type("integer");
    let string_type_id = node_id("fixture/operation-contract-string");
    let mut string_type_node = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .iter()
        .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "text")
        .expect("text scalar type")
        .clone();
    string_type_node["node_id"] = string_type_id.clone();
    string_type_node["semantic_type"] = string_type_id.clone();
    string_type_node["semantic_form"] = json!("string");
    if !package["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .iter()
        .any(|node| node["node_id"] == string_type_id)
    {
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("graph nodes")
            .push(string_type_node);
    }
    let occurrence_ordinal = occurrence["ordinal"]
        .as_u64()
        .expect("claim occurrence ordinal");
    let binding = |name: &str, value: Value| json!({"term":"binding", "name":name, "value":value});
    let literal = |ty: &Value, kind: &str, value: Value| json!({"term":"literal", "type":ty, "value_kind":kind, "value":value});
    let body = json!({"term":"aggregate", "members":[
        binding("claim", json!({"term":"reference", "target":claim_id})),
        binding("occurrence", json!({"term":"aggregate", "members":[
            binding("role", literal(&string_type_id, "string", occurrence["role"].clone())),
            binding("ordinal", literal(&integer_type, "integer", json!(occurrence_ordinal)))
        ]})),
        binding("result_bound", json!({"term":"reference", "target":result_bound})),
        binding("invariant", literal(&result_bound, "boolean", json!(true))),
        binding("operation", json!({"term":"aggregate", "members":[]})),
        binding("model_objects", json!({"term":"aggregate", "members":[]})),
        binding("populations", json!({"term":"aggregate", "members":[]}))
    ]});
    let mut dependencies = vec![
        claim_id.clone(),
        result_bound.clone(),
        string_type_id,
        integer_type,
    ];
    dependencies.sort_by_key(structural_fixture_id);
    let graph_position = |target: &Value| {
        package["semantic_graph"]["nodes"]
            .as_array()
            .expect("graph nodes")
            .iter()
            .position(|node| node["node_id"] == *target)
            .expect("record dependency position")
    };
    let path = json!([
        "claim", "operation_contract", {"node":graph_position(&claim_id)},
        occurrence["role"], occurrence_ordinal.to_string(), "bound",
        {"node":graph_position(&result_bound)}, "invariant", "true", "operation", "none",
        "objects", "0", "populations", "0", "extent", "bounded"
    ]);
    let record_id = structural_id(
        package["name"].as_str().expect("package name"),
        path.as_array().expect("identity path").clone(),
        0,
    );
    let record_ordinal = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .iter()
        .filter(|node| node["semantic_form"] == "operation_contract")
        .count();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("graph nodes")
        .push(json!({
            "node_id":record_id, "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"claim", "semantic_form":"operation_contract",
            "semantic_type":result_bound, "dependencies":dependencies, "occurrences":[
                {"role":"generated", "ordinal":record_ordinal}
            ], "body":body
        }));
    settle(&mut package);
    let settled_claim_id = package["semantic_graph"]["nodes"][claim_position]["node_id"].clone();
    let record_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .iter()
        .position(|node| {
            node["semantic_form"] == "operation_contract"
                && node["body"]["members"].as_array().is_some_and(|members| {
                    let claim_matches = members.iter().any(|member| {
                        member["name"] == "claim"
                            && member["value"]["term"] == "reference"
                            && member["value"]["target"] == settled_claim_id
                    });
                    let occurrence_matches = members
                        .iter()
                        .find(|member| member["name"] == "occurrence")
                        .and_then(|member| member["value"]["members"].as_array())
                        .and_then(|members| {
                            members.iter().find(|member| member["name"] == "ordinal")
                        })
                        .is_some_and(|member| {
                            member["value"]["value"].as_u64() == Some(occurrence_ordinal)
                        });
                    claim_matches && occurrence_matches
                })
        })
        .expect("operation-contract record");
    let claim = package["semantic_graph"]["nodes"][claim_position].clone();
    let claim_source_id = claim["node_id"].clone();
    let claim_occurrence = claim["occurrences"]
        .as_array()
        .expect("settled claim occurrences")
        .iter()
        .find(|occurrence| {
            occurrence["role"] == "claim"
                && occurrence["ordinal"].as_u64() == Some(occurrence_ordinal)
        })
        .expect("settled requested claim occurrence")
        .clone();
    let record_reference = document_held_record_id(&package, record_position);
    let raw_record_id = package["semantic_graph"]["nodes"][record_position]["node_id"].clone();
    for entry in package["source_map"].as_array_mut().expect("source map") {
        if entry["role"] == "generated" && entry["node_id"] == raw_record_id {
            entry["node_id"] = record_reference.clone();
        }
    }
    let source_entries = package["source_map"].as_array().expect("source map");
    let claim_source = source_entries
        .iter()
        .position(|entry| {
            (entry["node_id"] == claim_source_id || entry["node_id"] == claim_id)
                && entry["role"] == claim_occurrence["role"]
                && entry["ordinal"] == claim_occurrence["ordinal"]
        })
        .or_else(|| {
            source_entries.iter().position(|entry| {
                (entry["node_id"] == claim_source_id || entry["node_id"] == claim_id)
                    && entry["role"] == claim_occurrence["role"]
            })
        })
        .expect("claim source entry");
    let claim_regions = package["source_map"][claim_source]["regions"].clone();
    package["source_map"][claim_source]["node_id"] = claim_source_id;
    package["source_map"][claim_source]["ordinal"] = claim_occurrence["ordinal"].clone();
    let record_source = package["source_map"]
        .as_array_mut()
        .expect("source map")
        .iter_mut()
        .find(|entry| entry["node_id"] == record_reference && entry["role"] == "generated")
        .expect("record source entry");
    record_source["regions"] = claim_regions;
    package["requirement_items"] = json!([{
        "claim":{"node":claim["node_id"], "occurrence":occurrence.clone()},
        "kind":"operation-contract", "extent":{"classification":"bounded"},
        "record":record_reference
    }]);
    package["checked_term_data"]["clause_population_bounds"]
        .as_array_mut()
        .expect("population-bound groups")
        .push(json!({
            "clause":claim["node_id"],
            "occurrence":occurrence,
            "bounds":[]
        }));
    (package, record_position)
}

fn document_held_record_id(package: &Value, record_position: usize) -> Value {
    let node = &package["semantic_graph"]["nodes"][record_position];
    let mut id = node["node_id"].clone();
    let path = id["path"].as_array_mut().expect("node identity path");
    for segment in path {
        let Some(slot) = segment["operand"].as_u64() else {
            continue;
        };
        let dependency = &node["dependencies"][usize::try_from(slot).expect("operand slot")];
        let position = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("graph nodes")
            .iter()
            .position(|candidate| candidate["node_id"] == *dependency)
            .expect("dependency position");
        *segment = json!({"node":position});
    }
    id
}

#[trace("TC-488", "FR-376-AC-2")]
#[test]
fn operation_contract_admission_requires_canonical_identity_path() {
    let (mut package, record_position) = package_with_operation_contract_record();
    package["semantic_graph"]["nodes"][record_position]["node_id"]["path"][0] =
        json!("noncanonical");
    settle(&mut package);
    let record_reference = document_held_record_id(&package, record_position);
    package["requirement_items"][0]["record"] = record_reference.clone();
    let raw_record_id = package["semantic_graph"]["nodes"][record_position]["node_id"].clone();
    for entry in package["source_map"].as_array_mut().expect("source map") {
        if entry["role"] == "generated" && entry["node_id"] == raw_record_id {
            entry["node_id"] = record_reference.clone();
        }
    }
    let result = read(&package);
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("operation-contract identity path mismatch must be refused: {result:?}");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    let expected_path = format!("/semantic_graph/nodes/{record_position}/node_id/path");
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(expected_path.as_str())
    );
}

#[trace("TC-488", "FR-376-AC-2")]
#[test]
fn operation_contract_admission_requires_row_extent_in_identity_path() {
    let (mut package, _) = package_with_operation_contract_record();
    let bound = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .iter()
        .find(|node| node["semantic_form"] == "operation_contract")
        .expect("record node")["semantic_type"]
        .clone();
    package["requirement_items"][0]["extent"] = json!({
        "classification":"unbounded",
        "domains":[{"domain":{"type":"node", "node":bound, "path":[]}, "kind":"integer"}]
    });
    let result = read(&package);
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("operation-contract extent/path mismatch must be refused: {result:?}");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some("/requirement_items/0/extent")
    );
}

#[trace("TC-488", "FR-376-AC-2")]
#[test]
fn operation_contract_admission_requires_record_and_claim_source_regions_to_match() {
    let (mut package, record_position) = package_with_operation_contract_record();
    let record_id = package["requirement_items"][0]["record"].clone();
    let source_map = package["source_map"].as_array_mut().expect("source map");
    let record_source = source_map
        .iter_mut()
        .find(|entry| entry["node_id"] == record_id && entry["role"] == "generated")
        .expect("record source entry");
    let region = &mut record_source["regions"][0];
    let start = region["start"].as_u64().expect("region start");
    region["start"] = json!(start + 1);
    let end = region["end"].as_u64().expect("region end");
    region["end"] = json!(end + 1);

    let result = read(&package);
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("operation-contract source-region mismatch must be refused: {result:?}");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    let expected_path = format!("/semantic_graph/nodes/{record_position}/occurrences");
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(expected_path.as_str())
    );
}

#[trace("TC-488", "FR-376-AC-2")]
#[test]
fn later_malformed_requirement_row_precedes_operation_record_ordinal_check() {
    let (mut package, record_position) = package_with_operation_contract_record();
    package["semantic_graph"]["nodes"][record_position]["occurrences"][0]["ordinal"] = json!(1);
    let record_id = package["requirement_items"][0]["record"].clone();
    let record_source = package["source_map"]
        .as_array_mut()
        .expect("source map")
        .iter_mut()
        .find(|entry| entry["node_id"] == record_id && entry["role"] == "generated")
        .expect("record source entry");
    record_source["ordinal"] = json!(1);
    let mut later_malformed = package["requirement_items"][0].clone();
    later_malformed["kind"] = json!("value-validity");
    later_malformed
        .as_object_mut()
        .expect("requirement row")
        .remove("record");
    package["requirement_items"]
        .as_array_mut()
        .expect("requirement rows")
        .push(later_malformed);

    let result = read(&package);
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("later malformed row must be refused before ordinal mismatch: {result:?}");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some("/requirement_items/1")
    );
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn attempt_admits_operation_contract_and_rejects_wrong_contract_kind_and_anchor() {
    let (package, root, anchor) = package_with_admitted_attempt();
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );

    let mut wrong_kind = package.clone();
    let invariant = wrong_kind["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "invariant"
        })
        .expect("invariant")["node_id"]
        .clone();
    wrong_kind["semantic_graph"]["nodes"][root]["body"]["arguments"][3]["value"]["members"][0]
        ["target"] = invariant;
    settle(&mut wrong_kind);
    let key = wrong_kind["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&wrong_kind),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{root}/body/arguments/3/value/members/0/target"),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key
        )
    );

    let mut wrong_anchor = package;
    let anchor_position = wrong_anchor["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == anchor)
        .expect("anchor position");
    let mut withdraw = wrong_anchor["semantic_graph"]["nodes"][anchor_position].clone();
    withdraw["body"]["members"][1]["value"]["value"] = json!("withdraw");
    let withdraw_key = "fixture/protocol-body/structural_key/6107".to_owned();
    withdraw["node_id"] = node_id(&withdraw_key);
    wrong_anchor["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(withdraw);
    wrong_anchor["semantic_graph"]["nodes"][root]["body"]["arguments"][1]["value"]["target"] =
        node_id(&withdraw_key);
    settle(&mut wrong_anchor);
    let key = wrong_anchor["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&wrong_anchor),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{root}/body/arguments/3/value/members/0/target"),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key
        )
    );
}

fn package_with_admitted_effect() -> (Value, usize, Value) {
    let (mut package, root, anchor) = package_with_admitted_attempt();
    let attempt_body = package["semantic_graph"]["nodes"][root]["body"].clone();
    let binder = clause_parameter(&mut package, "effect", "2");
    let attempt = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "Attempt"],
        attempt_body,
        &[],
    );
    let attempt_key = attempt["node_id"].clone();
    let mut effect_body = package["semantic_graph"]["nodes"][root]["body"].clone();
    effect_body["operation"]["member"]["operator"] = json!("effect");
    effect_body["arguments"] = json!([
        {"term": "binding", "name": "of", "value": {"term": "reference", "target": attempt_key}},
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
        {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "constraint", "value": {"term": "literal",
            "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}}
    ]);
    let effect = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "Effect"],
        effect_body,
        &[],
    );
    let effect_key = effect["node_id"].clone();
    let effect_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        + 1;
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([attempt, effect]);
    package["semantic_graph"]["nodes"][root]["body"]["operation"]["member"]["operator"] =
        json!("sequence");
    package["semantic_graph"]["nodes"][root]["body"]["arguments"] = json!([
        {"term": "binding", "name": "children", "value": {"term": "aggregate", "members": [
            {"term": "reference", "target": attempt_key},
            {"term": "reference", "target": effect_key}
        ]}}
    ]);
    let finish_binder = clause_parameter(&mut package, "finished_after_effect", "3");
    let finish = protocol_position(&package, "obligation");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]["target"] =
        finish_binder;
    settle(&mut package);
    (package, effect_position, anchor)
}

/// Trace: FR-038-AC-288, FR-038-AC-290
#[trace("TC-048")]
#[test]
fn effect_admits_a_referenced_attempt_in_the_same_control_tree() {
    let (package, effect, _) = package_with_admitted_effect();
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );
    let mut reversed = package;
    let root = protocol_position(&reversed, "control");
    reversed["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["members"]
        .as_array_mut()
        .expect("sequence children")
        .swap(0, 1);
    settle(&mut reversed);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&reversed) else {
        panic!("effect before its attempt must form a causal cycle");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DefinitionCycle)
    );
    let Some(CheckedProtocolRefusalDetail::CausalCycle { controls }) =
        refusal.protocol_detail.as_deref()
    else {
        panic!("cycle must name the effect and attempt");
    };
    let expected: Vec<filament_contract_model::CheckedNodeId> = [effect, effect - 1]
        .into_iter()
        .map(|position| {
            serde_json::from_value(reversed["semantic_graph"]["nodes"][position]["node_id"].clone())
                .expect("control identity")
        })
        .collect();
    assert_eq!(controls, &expected);
}

/// FSpec TC-946 K5: a declared effect keeps its structural id when `of`
/// changes, while a non-attempt control target is refused at the exact edge.
#[trace("TC-946", "FR-038-AC-288")]
#[test]
fn effect_retarget_from_attempt_to_sequence_control_refuses() {
    let (mut package, applied, _) = package_with_admitted_effect();
    let main = protocol_position(&package, "control");
    let applied_id = package["semantic_graph"]["nodes"][applied]["node_id"].clone();
    let before = package["semantic_graph"]["nodes"][applied]["body"].clone();
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "attempt/effect/sequence base: {:?}",
        read(&package)
    );
    package["semantic_graph"]["nodes"][applied]["body"]["arguments"][0]["value"]["target"] =
        package["semantic_graph"]["nodes"][main]["node_id"].clone();
    settle(&mut package);
    assert_ne!(package["semantic_graph"]["nodes"][applied]["body"], before);
    assert_eq!(
        package["semantic_graph"]["nodes"][applied]["node_id"],
        applied_id
    );
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("effect of sequence control must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{applied}/body/arguments/0/value/target").as_str())
    );
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn effect_requires_an_attempt_target() {
    let (package, root) = package_with_step_control("effect");
    let key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{root}/body/arguments/0/value/target"),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key
        )
    );
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn event_compensation_requires_a_template_target() {
    let (mut package, root) = package_with_step_control("event");
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][1]["value"]["members"] =
        json!([{"term": "reference", "target": role}]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{root}/body/arguments/1/value/members/0/target"),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key
        )
    );
}

pub(crate) fn package_with_admitted_compensation() -> (Value, usize, usize) {
    package_with_admitted_compensation_for("event")
}

fn package_with_admitted_compensation_for(operator: &str) -> (Value, usize, usize) {
    let (mut package, root) = if operator == "send" {
        let (state, _) = crate::checked_package_v2_frame_entries::state_operand_fixture();
        let (mut package, root) = package_with_step_control_on(state, "event");
        let (send_package, send_root, send_channel) = package_with_send();
        let send_nodes = send_package["semantic_graph"]["nodes"]
            .as_array()
            .expect("send fixture nodes");
        let channel = send_nodes[send_channel].clone();
        let channel_id = channel["node_id"].clone();
        let mut send_control = send_nodes[send_root].clone();
        let send_name = ["Example", "OrderFlow", "run", "Main", "ClockFixtureSend"];
        send_control["node_id"] = node_id("qualified:Example/OrderFlow/run/Main/ClockFixtureSend");
        send_control["declaration"]["qualified_name"] = json!(send_name);
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("state fixture nodes")
            .push(channel);
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("state fixture nodes")
            .push(send_control);
        let clause = clause_position(&package);
        package["semantic_graph"]["nodes"][clause]["body"]["arguments"][5]["value"]["members"] =
            json!([{"term": "reference", "target": channel_id}]);
        (package, root)
    } else {
        let (state, _) = crate::checked_package_v2_frame_entries::state_operand_fixture();
        package_with_step_control_on(state, operator)
    };
    let local = compensation_template(
        &mut package,
        &["Example", "OrderFlow", "compensate", "Undo"],
    );
    if operator == "send" {
        let nodes = package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes");
        let event_binder = nodes[root]["body"]["arguments"]
            .as_array()
            .expect("event bindings")
            .iter()
            .find(|binding| binding["name"] == "binder")
            .expect("event binder")["value"]
            .clone();
        let send = nodes
            .iter_mut()
            .find(|node| {
                node["semantic_form"] == "control"
                    && node["body"]["operation"]["member"]["operator"] == "send"
            })
            .expect("send control");
        let send_binder = send["body"]["arguments"]
            .as_array_mut()
            .expect("send bindings")
            .iter_mut()
            .find(|binding| binding["name"] == "binder")
            .expect("send binder");
        send_binder["value"] = event_binder;
    }
    let local_key = local["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(local);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][8]["value"]["members"] =
        json!([{"term": "reference", "target": local_key}]);
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][1]["value"]["members"] =
        json!([{"term": "reference", "target": local_key}]);
    settle(&mut package);
    let compensation = protocol_position(&package, "compensation");
    (package, root, compensation)
}

pub(super) fn compensation_clock_case(
    case: &Value,
    declarations: &[Value],
) -> (Value, std::collections::BTreeMap<String, Value>) {
    assert_eq!(
        case["lock_temporal_profile"],
        if case["id"] == "CB-08" {
            "none"
        } else {
            "event_position"
        }
    );
    let clock_of = |key: &str| {
        declarations
            .iter()
            .find(|declaration| declaration["key"] == key)
            .expect("published declaration")["clock"]
            .clone()
    };
    let control_operator = if case["id"] == "CB-07" {
        "send"
    } else {
        "event"
    };
    let (mut package, _, first) = package_with_admitted_compensation_for(control_operator);
    let mut second = package["semantic_graph"]["nodes"][first].clone();
    second["node_id"] = node_id("qualified:Example/OrderFlow/compensate/UndoSecond");
    second["declaration"]["qualified_name"] =
        json!(["Example", "OrderFlow", "compensate", "UndoSecond"]);
    package["semantic_graph"]["nodes"][first]["body"]["arguments"][4]["value"]["value"] =
        clock_of("k1");
    second["body"]["arguments"][4]["value"]["value"] = clock_of("k2");
    let second_id = second["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(second);
    let protocol_clause = clause_position(&package);
    let reference = json!({"term": "reference", "target": second_id});
    package["semantic_graph"]["nodes"][protocol_clause]["body"]["arguments"][8]["value"]["members"]
        .as_array_mut()
        .expect("compensations")
        .push(reference);

    let temporal_clause = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "temporal" && node["semantic_form"] == "temporal_clause"
        })
        .expect("temporal clause");
    if case["id"] == "CB-01" {
        package["semantic_graph"]["nodes"][temporal_clause]["body"]["arguments"][1]["value"] =
            clock_of("c");
    } else {
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .remove(temporal_clause);
        package
            .as_object_mut()
            .expect("package")
            .remove("temporal_bindings");
    }
    if case["id"] == "CB-08" {
        let selections = package["lock"]["profile_selections"]
            .as_array_mut()
            .expect("selections");
        for selection in selections {
            if selection["role"] == "temporal_profile" {
                selection["definition"]["identity"] = json!("filament.temporal.infinite-trace/v1");
            }
        }
        for node in package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
        {
            if node["node_tag"] == "protocol" && node["semantic_form"] == "compensation" {
                node["body"]["temporal_profile"]["identity"] =
                    json!("filament.temporal.infinite-trace/v1");
            }
            if let Some(laws) = node
                .get_mut("body")
                .and_then(|body| body.get_mut("operation"))
                .and_then(|operation| operation.get_mut("laws"))
                .and_then(Value::as_array_mut)
            {
                for law in laws {
                    if law["role"] == "temporal_profile" {
                        law["definition"]["identity"] =
                            json!("filament.temporal.infinite-trace/v1");
                    }
                }
            }
        }
    }
    settle(&mut package);
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let mut ids = std::collections::BTreeMap::new();
    ids.insert(
        "k1".to_owned(),
        nodes[protocol_position(&package, "compensation")]["node_id"].clone(),
    );
    ids.insert("k2".to_owned(), second_id);
    let mut rows = case["rows"].as_array().expect("rows").clone();
    for declaration in declarations {
        if declaration["form"] == "control"
            && rows
                .iter()
                .any(|row| row["declaration"] == declaration["key"])
        {
            let key = declaration["key"]
                .as_str()
                .expect("control declaration key");
            let operator = declaration["operator"]
                .as_str()
                .expect("control declaration operator");
            let control = nodes
                .iter()
                .find(|node| {
                    node["semantic_form"] == "control"
                        && node["body"]["operation"]["member"]["operator"] == operator
                })
                .expect("published control operator");
            ids.insert(key.to_owned(), control["node_id"].clone());
        }
    }
    if case["id"] == "CB-01" {
        let clause = nodes
            .iter()
            .find(|node| {
                node["node_tag"] == "temporal" && node["semantic_form"] == "temporal_clause"
            })
            .expect("temporal clause");
        ids.insert("c".to_owned(), clause["node_id"].clone());
    }
    for row in &mut rows {
        let key = row["declaration"].as_str().expect("declaration key");
        row["declaration"] = ids[key].clone();
        // The vector's clause row names the published unit `example`: lock it
        // beside this package's own source rather than rewriting the row.
        if let Some(unit) = row.get("source_unit").cloned() {
            let sources = package["lock"]["sources"].as_array_mut().expect("sources");
            if !sources.contains(&unit) {
                sources.push(unit);
                sources.sort_by_key(|source| source.to_string());
            }
        }
    }
    if case["id"] == "CB-01" {
        rows.sort_by(|left, right| {
            let left: CheckedNodeId =
                serde_json::from_value(left["declaration"].clone()).expect("id");
            let right: CheckedNodeId =
                serde_json::from_value(right["declaration"].clone()).expect("id");
            left.cmp(&right)
        });
    }
    if case["id"] != "CB-08" {
        package["temporal_bindings"] = Value::Array(rows);
    }
    refresh_identity_projection(&mut package);
    (package, ids)
}

/// Trace: FR-038-AC-412, FR-038-AC-413, FR-038-AC-414, FR-038-AC-415,
/// FR-038-AC-416, FR-019-AC-22; FSpec TC-233 TB-01..TB-03.
#[trace(
    "TC-048",
    "TC-058",
    "FR-038-AC-412",
    "FR-038-AC-413",
    "FR-038-AC-414",
    "FR-038-AC-415",
    "FR-038-AC-416",
    "FR-019-AC-22",
    "FR-322-AC-503"
)]
#[test]
fn compensation_clock_rows_follow_published_cases() {
    let root = match std::env::var_os("FILAMENT_SPECIFICATION_DIR") {
        Some(root) => root,
        None if std::env::var_os("FSPEC_CONFORMANCE").is_none() => return,
        None => panic!("FILAMENT_SPECIFICATION_DIR required for compensation conformance"),
    };
    let root = std::path::PathBuf::from(root);
    let path = root.join("proposals/checked-package-v2/temporal-clock-binding-vectors.json");
    let vectors: Value =
        serde_json::from_slice(&std::fs::read(path).expect("published vectors")).expect("vectors");
    let cases = vectors["compensation_cases"].as_array().expect("CB cases");
    let declarations = vectors["compensation_declarations"]
        .as_array()
        .expect("published declarations");
    for (case, expected_id) in cases.iter().zip([
        "CB-01", "CB-02", "CB-03", "CB-04", "CB-05", "CB-06", "CB-07", "CB-08",
    ]) {
        assert_eq!(case["id"], expected_id);
    }
    assert_eq!(cases.len(), 8);
    for case in cases {
        let id = case["id"].as_str().expect("case id");
        let (package, ids) = compensation_clock_case(case, declarations);
        match read(&package) {
            CheckedPackageV2ReadResult::Admitted(admitted) if case["expected"] == "admitted" => {
                if id == "CB-08" {
                    assert!(admitted.temporal_bindings().is_none(), "{id}");
                    continue;
                }
                let rows = admitted.temporal_bindings().expect("admitted clock rows");
                assert_eq!(
                    rows.len(),
                    case["rows"].as_array().expect("rows").len(),
                    "{id}"
                );
                for (row, published) in rows
                    .iter()
                    .zip(package["temporal_bindings"].as_array().expect("rows"))
                {
                    let expected: CheckedNodeId =
                        serde_json::from_value(published["declaration"].clone()).expect("id");
                    assert_eq!(row.declaration, expected, "{id}");
                    assert_eq!(
                        row.clock_name.as_ref(),
                        published["clock_name"].as_str().expect("clock name"),
                        "{id}"
                    );
                    let expected: filament_contract_model::ClockConfiguration =
                        serde_json::from_value(published["clock"].clone()).expect("clock");
                    assert_eq!(row.clock, expected, "{id}");
                }
                assert_ne!(ids["k1"], ids["k2"], "{id}");
                // FR-322-AC-503: a compensation row carries no `source_unit`
                // (the await row is covered by
                // `await_clock_row_is_admitted_and_round_trips`).
                for (at, row) in package["temporal_bindings"]
                    .as_array()
                    .expect("rows")
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| row.get("source_unit").is_none())
                {
                    let mut extra = package.clone();
                    extra["temporal_bindings"][at]["source_unit"] =
                        extra["lock"]["sources"][0].clone();
                    assert_eq!(
                        read(&extra),
                        refusal_at_id(
                            CheckedPackageRefusalCode::InvalidPackage,
                            &format!("/temporal_bindings/{at}"),
                            Some(CheckedPackageRefusalCause::TimedNodeReference),
                            &row["declaration"],
                        ),
                        "{id}: row {at}"
                    );
                }
                if id == "CB-01" {
                    let mut missing = package.clone();
                    missing
                        .as_object_mut()
                        .expect("package")
                        .remove("temporal_bindings");
                    refresh_identity_projection(&mut missing);
                    let nodes = missing["semantic_graph"]["nodes"]
                        .as_array()
                        .expect("nodes");
                    let first = nodes
                        .iter()
                        .enumerate()
                        .filter(|(_, node)| {
                            ["c", "k1", "k2"]
                                .iter()
                                .any(|key| node["node_id"] == ids[*key])
                        })
                        .min_by_key(|(position, _)| *position)
                        .expect("required declaration");
                    assert_eq!(
                        read(&missing),
                        refusal_at_id(
                            CheckedPackageRefusalCode::InvalidPackage,
                            &format!("/semantic_graph/nodes/{}/body", first.0),
                            Some(CheckedPackageRefusalCause::TimedNodeReference),
                            &first.1["node_id"],
                        )
                    );
                }
            }
            CheckedPackageV2ReadResult::Refused(actual) if case["expected"] == "refused" => {
                assert_eq!(case["code"], "invalid_package", "{id}");
                let cause = if id == "CB-04" {
                    CheckedPackageRefusalCause::ConflictingDefinition
                } else {
                    CheckedPackageRefusalCause::TimedNodeReference
                };
                assert_eq!(
                    case["cause"],
                    if id == "CB-04" {
                        "conflicting-definition"
                    } else {
                        "timed-node-reference"
                    },
                    "{id}"
                );
                let key = match id {
                    "CB-03" | "CB-05" => &ids["k2"],
                    "CB-04" | "CB-06" => &ids["k1"],
                    "CB-07" => &ids["sd"],
                    _ => panic!("unexpected refused case {id}"),
                };
                let pointer = if id == "CB-03" {
                    let position = package["semantic_graph"]["nodes"]
                        .as_array()
                        .expect("nodes")
                        .iter()
                        .position(|node| node["node_id"] == *key)
                        .expect("missing node");
                    format!("/semantic_graph/nodes/{position}/body")
                } else {
                    case["locus"].as_str().expect("locus").to_owned()
                };
                let expected = refusal_at_id(
                    CheckedPackageRefusalCode::InvalidPackage,
                    &pointer,
                    Some(cause),
                    key,
                );
                assert_eq!(actual, expected, "{id}");
            }
            other => panic!("{id}: unexpected package result {other:?}"),
        }
    }
}

#[trace("TC-048", "FR-038-AC-414", "FR-038-AC-415", "FR-322-AC-503")]
#[test]
fn await_clock_row_is_admitted_and_round_trips() {
    let (mut package, _) = protocol_holder_case("await");
    let position = holder_position(&package);
    let awaited = package["semantic_graph"]["nodes"][position].clone();
    assert_eq!(awaited["body"]["operation"]["member"]["operator"], "await");
    let declaration = awaited["node_id"].clone();
    let occurrence = awaited["occurrences"]
        .as_array()
        .expect("await occurrences")
        .iter()
        .find(|occurrence| occurrence["role"] == "declaration")
        .expect("await declaration occurrence")["ordinal"]
        .clone();
    crate::support::checked_package::refresh_temporal_bindings(&mut package);
    crate::support::checked_package::refresh_temporal_bindings(&mut package);
    crate::support::checked_package::recompute_declaration_regions(&mut package);
    crate::support::checked_package::rebuild_use_locations(&mut package);
    assert_eq!(
        package["temporal_bindings"]
            .as_array()
            .expect("temporal bindings")
            .iter()
            .filter(|row| row["declaration"] == declaration)
            .count(),
        1,
        "repeated fixture refreshes keep one await clock row"
    );
    let await_row_index = package["temporal_bindings"]
        .as_array()
        .expect("temporal bindings")
        .iter()
        .position(|row| row["declaration"] == declaration)
        .expect("fixture includes the await clock row");
    let selected_clock = package["temporal_bindings"][await_row_index]["clock"].clone();
    let await_clock_argument = &awaited["body"]["arguments"][1];
    let selected_clock_name = if await_clock_argument["term"] == "binding" {
        await_clock_argument["value"]["value"].clone()
    } else {
        await_clock_argument["value"].clone()
    };
    let expected_clock: filament_contract_model::ClockConfiguration =
        serde_json::from_value(selected_clock.clone()).expect("selected clock");
    let expected_clock_name: String =
        serde_json::from_value(selected_clock_name.clone()).expect("selected clock name");
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package) else {
        panic!(
            "await-keyed clock row must be admitted: {:?}",
            read(&package)
        );
    };
    let rows = admitted.temporal_bindings().expect("admitted clock rows");
    let expected_declaration: CheckedNodeId =
        serde_json::from_value(declaration.clone()).expect("await key");
    let expected_occurrence = occurrence.as_u64().expect("occurrence ordinal");
    assert!(rows.iter().any(|row| {
        row.declaration == expected_declaration
            && row.occurrence == expected_occurrence
            && row.clock_name.as_ref() == expected_clock_name
            && row.clock == expected_clock
    }));

    let mut missing = package.clone();
    missing["temporal_bindings"]
        .as_array_mut()
        .expect("rows")
        .retain(|row| row["declaration"] != declaration);
    refresh_identity_projection(&mut missing);
    assert_eq!(
        read(&missing),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidPackage,
            &format!("/semantic_graph/nodes/{position}/body"),
            Some(CheckedPackageRefusalCause::TimedNodeReference),
            &declaration,
        )
    );

    let await_row_index = |package: &Value| {
        package["temporal_bindings"]
            .as_array()
            .expect("rows")
            .iter()
            .position(|row| row["declaration"] == declaration)
            .expect("await row")
    };
    let mut duplicate = package.clone();
    let row_index = await_row_index(&duplicate);
    let duplicate_row = duplicate["temporal_bindings"][row_index].clone();
    duplicate["temporal_bindings"]
        .as_array_mut()
        .expect("rows")
        .insert(row_index + 1, duplicate_row);
    refresh_identity_projection(&mut duplicate);
    assert_eq!(
        read(&duplicate),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidPackage,
            &format!("/temporal_bindings/{}", row_index + 1),
            Some(CheckedPackageRefusalCause::ConflictingDefinition),
            &declaration,
        )
    );

    // FR-322-AC-503: an await row carries no `source_unit`.
    let mut sourced = package.clone();
    let row_index = await_row_index(&sourced);
    sourced["temporal_bindings"][row_index]["source_unit"] = sourced["lock"]["sources"][0].clone();
    refresh_identity_projection(&mut sourced);
    assert_eq!(
        read(&sourced),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidPackage,
            &format!("/temporal_bindings/{row_index}"),
            Some(CheckedPackageRefusalCause::TimedNodeReference),
            &declaration,
        )
    );

    let mut wrong_name = package.clone();
    let row_index = await_row_index(&wrong_name);
    wrong_name["temporal_bindings"][row_index]["clock_name"] = json!("wrong-clock");
    refresh_identity_projection(&mut wrong_name);
    assert_eq!(
        read(&wrong_name),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidPackage,
            &format!("/temporal_bindings/{row_index}/clock_name"),
            Some(CheckedPackageRefusalCause::TimedNodeReference),
            &declaration,
        )
    );

    let mut wrong_kind = package.clone();
    let row_index = await_row_index(&wrong_kind);
    wrong_kind["temporal_bindings"][row_index]["clock"] =
        json!({"kind": "timestamped_event", "timestamp_unit": "tick"});
    refresh_identity_projection(&mut wrong_kind);
    assert_eq!(
        read(&wrong_kind),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidPackage,
            &format!("/temporal_bindings/{row_index}/clock/kind"),
            Some(CheckedPackageRefusalCause::TimedNodeReference),
            &declaration,
        )
    );
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn event_admits_its_clause_template_and_refuses_a_foreign_template() {
    let (mut package, root, compensation) = package_with_admitted_compensation();
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );

    let foreign = protocol_named_node(
        "compensation",
        &["Example", "Elsewhere", "compensate", "Undo"],
        package["semantic_graph"]["nodes"][compensation]["body"].clone(),
        &[],
    );
    let foreign_key = foreign["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(foreign);
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][1]["value"]["members"][0]
        ["target"] = foreign_key;
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{root}/body/arguments/1/value/members/0/target"),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key
        )
    );
}

/// Trace: FR-038-AC-282, FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_admits_local_bindings_and_rejects_wrong_target_forms() {
    let (package, _, compensation) = package_with_admitted_compensation();
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    for (ordinal, pointer) in [
        (
            0,
            format!("/semantic_graph/nodes/{compensation}/body/arguments/0/value/target"),
        ),
        (
            11,
            format!(
                "/semantic_graph/nodes/{compensation}/body/arguments/11/value/members/0/target"
            ),
        ),
    ] {
        let mut wrong = package.clone();
        if ordinal == 0 {
            wrong["semantic_graph"]["nodes"][compensation]["body"]["arguments"][0]["value"]
                ["target"] = role.clone();
        } else {
            wrong["semantic_graph"]["nodes"][compensation]["body"]["arguments"][11]["value"]
                ["members"] = json!([{"term": "reference", "target": role}]);
        }
        settle(&mut wrong);
        let key = wrong["semantic_graph"]["nodes"][compensation]["node_id"].clone();
        assert_eq!(
            read(&wrong),
            refusal_at_id(
                CheckedPackageRefusalCode::InvalidModelBinding,
                &pointer,
                Some(CheckedPackageRefusalCause::MalformedDeclaration),
                &key,
            ),
            "argument {ordinal}"
        );
    }
}

fn package_with_native_compensation_record() -> (Value, usize) {
    let (mut package, _, compensation) = package_with_admitted_compensation();
    let record = package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][9]["value"]
        ["members"][1]["value"]["target"]
        .clone();
    let position = node_position_for_key(&package, &record);
    let boolean = node_id(&family_key("aaaa"));
    package["semantic_graph"]["nodes"][position] = json!({
        "node_id": record,
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "composite_type", "semantic_form": "record",
        "semantic_type": record, "dependencies": [boolean],
        "occurrences": [{"role": "type", "ordinal": 0}],
        "body": {"term": "aggregate", "members": [
            {"term": "binding", "name": "ok", "value": {
                "term": "reference", "target": boolean
            }}
        ]}
    });
    settle(&mut package);
    (package, compensation)
}

#[trace("FR-038-AC-289")]
#[test]
fn compensation_admits_native_record_attempt_type() {
    let (package, _) = package_with_native_compensation_record();
    let result = read(&package);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "native compensation attempt record must pass the complete strict read: {result:?}"
    );
}

#[trace("FR-038-AC-289")]
#[test]
fn compensation_refuses_native_non_record_attempt_type() {
    let (mut package, compensation) = package_with_native_compensation_record();
    let option = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "composite_type" && node["semantic_form"] == "option")
        .expect("complete fixture option type")["node_id"]
        .clone();
    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][9]["value"]["members"]
        [1]["value"]["target"] = option;
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][compensation]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!(
                "/semantic_graph/nodes/{compensation}/body/arguments/9/value/members/1/value/target"
            ),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key,
        )
    );
}

/// Trace: FR-038-AC-282, FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_nonempty_captures_admit_and_check_record_binders() {
    let (package, _, compensation) = package_with_admitted_compensation();
    for ordinal in [5, 7] {
        assert_eq!(
            package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][ordinal]["value"]
                ["members"]
                .as_array()
                .expect("capture records")
                .len(),
            1,
        );
    }
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );

    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    for ordinal in [5, 7] {
        let mut wrong_target = package.clone();
        wrong_target["semantic_graph"]["nodes"][compensation]["body"]["arguments"][ordinal]
            ["value"]["members"][0]["members"][0]["value"]["target"] = role.clone();
        settle(&mut wrong_target);
        let key = wrong_target["semantic_graph"]["nodes"][compensation]["node_id"].clone();
        assert_eq!(
            read(&wrong_target),
            refusal_at_id(
                CheckedPackageRefusalCode::InvalidModelBinding,
                &format!(
                    "/semantic_graph/nodes/{compensation}/body/arguments/{ordinal}/value/members/0/members/0/value/target"
                ),
                Some(CheckedPackageRefusalCause::MalformedDeclaration),
                &key,
            ),
            "capture binder at argument {ordinal}"
        );
    }

    let mut wrong_shape = package;
    wrong_shape["semantic_graph"]["nodes"][compensation]["body"]["arguments"][7]["value"]
        ["members"][0]["members"]
        .as_array_mut()
        .expect("capture fields")
        .swap(0, 1);
    assert_eq!(
        read(&wrong_shape),
        refusal(
            CheckedPackageRefusalCode::MalformedWire,
            &format!("/semantic_graph/nodes/{compensation}"),
        )
    );
}

/// Trace: FR-038-AC-282, FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_rejects_zero_attempts_inverted_window_and_non_boolean_guard() {
    let (package, _, compensation) = package_with_admitted_compensation();
    let cases = [
        (
            9,
            0,
            "0",
            CheckedPackageRefusalCode::IllTyped,
            CheckedPackageRefusalCause::TypeMismatch,
        ),
        (
            8,
            0,
            "2",
            CheckedPackageRefusalCode::IllTyped,
            CheckedPackageRefusalCause::TypeMismatch,
        ),
    ];
    for (ordinal, member, value, code, cause) in cases {
        let mut wrong = package.clone();
        wrong["semantic_graph"]["nodes"][compensation]["body"]["arguments"][ordinal]["value"]
            ["members"][member]["value"]["value"] = json!(value);
        settle(&mut wrong);
        let path = if ordinal == 9 {
            format!("/semantic_graph/nodes/{compensation}/body/arguments/9/value/members/0/value")
        } else {
            format!("/semantic_graph/nodes/{compensation}/body/arguments/8/value")
        };
        let key = wrong["semantic_graph"]["nodes"][compensation]["node_id"].clone();
        assert_eq!(read(&wrong), refusal_at_id(code, &path, Some(cause), &key));
    }
    let mut wrong = package;
    wrong["semantic_graph"]["nodes"][compensation]["body"]["arguments"][6]["value"]["members"][1]
        ["value"] = json!({
        "term": "literal", "type": node_id(&family_key("a3a3")),
        "value_kind": "integer", "value": "1"
    });
    settle(&mut wrong);
    let key = wrong["semantic_graph"]["nodes"][compensation]["node_id"].clone();
    assert_eq!(
        read(&wrong),
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!("/semantic_graph/nodes/{compensation}/body/arguments/6/value/members/1/value"),
            Some(CheckedPackageRefusalCause::NonBooleanRoot),
            &key,
        )
    );
}

/// Trace: FR-038-AC-282, FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_negative_window_bound_refuses_at_strict_wire() {
    let (mut package, _, compensation) = package_with_admitted_compensation();
    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][8]["value"]["members"]
        [0]["value"]["value"] = json!("-1");
    let key = package["semantic_graph"]["nodes"][compensation]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidPackage,
            &format!("/semantic_graph/nodes/{compensation}/body/arguments/8/value/members/0/value"),
            Some(CheckedPackageRefusalCause::InvalidValue),
            &key,
        )
    );
}

/// Trace: FR-038-AC-282, FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_malformed_attempt_count_refuses_without_panicking() {
    let (mut package, _, compensation) = package_with_admitted_compensation();
    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][9]["value"]["members"]
        [0]["value"]["value"] = json!("not-an-integer");
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][compensation]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::MalformedWire,
            &format!("/semantic_graph/nodes/{compensation}/body/arguments/9/value/members/0/value"),
            None,
            &key,
        )
    );
}

/// Trace: FR-038-AC-282, FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_text_and_integer_literals_require_their_scalar_types() {
    let (package, _, compensation) = package_with_admitted_compensation();
    let cases = [
        (
            4,
            None,
            format!("/semantic_graph/nodes/{compensation}/body/arguments/4/value"),
        ),
        (
            8,
            Some(0),
            format!("/semantic_graph/nodes/{compensation}/body/arguments/8/value/members/0/value"),
        ),
        (
            9,
            Some(0),
            format!("/semantic_graph/nodes/{compensation}/body/arguments/9/value/members/0/value"),
        ),
    ];
    for (ordinal, member, path) in cases {
        let mut wrong = package.clone();
        let literal = &mut wrong["semantic_graph"]["nodes"][compensation]["body"]["arguments"]
            [ordinal]["value"];
        if let Some(member) = member {
            literal["members"][member]["value"]["type"] = node_id(&family_key("aaaa"));
        } else {
            literal["type"] = node_id(&family_key("aaaa"));
        }
        settle(&mut wrong);
        let key = wrong["semantic_graph"]["nodes"][compensation]["node_id"].clone();
        assert_eq!(
            read(&wrong),
            refusal_at_id(
                CheckedPackageRefusalCode::IllTyped,
                &path,
                Some(CheckedPackageRefusalCause::TypeMismatch),
                &key,
            ),
            "literal at argument {ordinal}"
        );
    }
}

/// Trace: FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_requires_forward_and_retry_binder_types() {
    let (package, _, compensation) = package_with_admitted_compensation();
    let forward_binder = package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][1]
        ["value"]["target"]
        .clone();
    let earlier_binder = package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][10]
        ["value"]["members"][0]["value"]["target"]
        .clone();
    for (ordinal, replacement) in [(1, earlier_binder), (10, forward_binder)] {
        let mut wrong = package.clone();
        if ordinal == 1 {
            wrong["semantic_graph"]["nodes"][compensation]["body"]["arguments"][1]["value"]
                ["target"] = replacement;
        } else {
            wrong["semantic_graph"]["nodes"][compensation]["body"]["arguments"][10]["value"]
                ["members"][0]["value"]["target"] = replacement;
        }
        settle(&mut wrong);
        let key = wrong["semantic_graph"]["nodes"][compensation]["node_id"].clone();
        assert_eq!(
            read(&wrong),
            refusal_at_id(
                CheckedPackageRefusalCode::IllTyped,
                &format!("/semantic_graph/nodes/{compensation}"),
                Some(CheckedPackageRefusalCause::TypeMismatch),
                &key,
            ),
            "binder at argument {ordinal}"
        );
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong) else {
            panic!("mismatched binder must refuse");
        };
        assert!(matches!(
            refusal.protocol_detail.as_deref(),
            Some(CheckedProtocolRefusalDetail::PayloadType { expected, actual })
                if expected != actual
        ));
    }
}

pub(crate) fn package_with_present_commit() -> (Value, usize, usize) {
    let (mut package, _, compensation) = package_with_admitted_compensation();
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    let binder = clause_parameter(&mut package, "commit", "4");
    let finish_binder = clause_parameter(&mut package, "closed_after_commit", "5");
    let finish = protocol_position(&package, "obligation");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][0]["value"]["target"] =
        finish_binder;
    let mut body = package["semantic_graph"]["nodes"][compensation]["body"].clone();
    body["operation"]["member"]["operator"] = json!("commit");
    body["arguments"] = json!([
        {"term": "binding", "name": "role", "value": {"term": "reference", "target": role}},
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
        {"term": "binding", "name": "constraint", "value": {"term": "literal",
            "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}}
    ]);
    let commit = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "Commit"],
        body,
        &[],
    );
    let commit_target = commit["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(commit);
    let clause = clause_position(&package);
    let root_target =
        &package["semantic_graph"]["nodes"][clause]["body"]["arguments"][11]["value"]["target"];
    let root = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| &node["node_id"] == root_target)
        .expect("root control");
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["members"]
        .as_array_mut()
        .expect("sequence children")
        .push(json!({"term": "reference", "target": commit_target}));
    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][11]["value"]["members"] =
        json!([{"term": "reference", "target": commit_target}]);
    settle(&mut package);
    (package, compensation, root)
}

/// Trace: FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_admits_present_commit_and_refuses_wrong_record_type() {
    let (package, compensation, _) = package_with_present_commit();
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );

    let mut wrong = package;
    wrong["semantic_graph"]["nodes"][compensation]["body"]["arguments"][9]["value"]["members"][1]
        ["value"]["target"] = role;
    settle(&mut wrong);
    let key = wrong["semantic_graph"]["nodes"][compensation]["node_id"].clone();
    assert_eq!(
        read(&wrong),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!(
                "/semantic_graph/nodes/{compensation}/body/arguments/9/value/members/1/value/target"
            ),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key,
        )
    );
}

/// Trace: FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_refuses_a_commit_taken_before_its_forward_effect() {
    let (mut package, compensation, root) = package_with_present_commit();
    let children = package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]
        ["members"]
        .as_array_mut()
        .expect("sequence children");
    let commit_reference = children.pop().expect("commit child");
    children.insert(1, commit_reference);
    settle(&mut package);
    let commit_target = &package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][11]
        ["value"]["members"][0]["target"];
    let effect_target = &package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][0]
        ["value"]["target"];
    let commit = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| &node["node_id"] == commit_target)
        .expect("commit node");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("a preceding commit must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::UnsupportedConstruct
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DeclarationForm)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{commit}"))
    );
    assert_eq!(
        refusal
            .locus
            .as_ref()
            .map(|node| serde_json::to_value(node).expect("locus")),
        Some(commit_target.clone())
    );
    let Some(CheckedProtocolRefusalDetail::CommitPosition {
        profile,
        member,
        commit,
        effect,
        reason,
    }) = refusal.protocol_detail.as_deref()
    else {
        panic!("commit position detail must be retained");
    };
    assert_eq!(
        profile.identity.as_ref(),
        "filament.protocol.finite-global/v1"
    );
    assert_eq!(member.as_ref(), "commit");
    assert_eq!(
        serde_json::to_value(commit).expect("commit id"),
        commit_target.clone()
    );
    assert_eq!(
        serde_json::to_value(effect).expect("effect id"),
        effect_target.clone()
    );
    assert_eq!(reason.as_ref(), "commit-precedes-effect");
}

fn compensation_with_branch_before_effect(operator: &str, policy: &str) -> (Value, usize) {
    let (mut package, compensation, root) = package_with_present_commit();
    let children = package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]
        ["members"]
        .as_array()
        .expect("sequence children");
    let attempt = children[0].clone();
    let effect = children[1].clone();
    let event = children[2].clone();
    let commit = children[3].clone();
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    let text = |value: &str| {
        json!({"term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": value})
    };
    let binding =
        |name: &str, value: Value| json!({"term": "binding", "name": name, "value": value});
    let left = json!({"term": "aggregate", "members": [
        binding("label", text("Left")),
        binding("guard", json!({"term": "literal", "type": node_id(&family_key("aaaa")),
            "value_kind": "boolean", "value": true})),
        binding("body", commit.clone())
    ]});
    let right = json!({"term": "aggregate", "members": [
        binding("label", text("Right")),
        binding("guard", json!({"term": "literal", "type": node_id(&family_key("aaaa")),
            "value_kind": "boolean", "value": true})),
        binding("body", event.clone())
    ]});
    let mut body = package["semantic_graph"]["nodes"][root]["body"].clone();
    body["operation"]["member"]["operator"] = json!(operator);
    body["arguments"] = if operator == "choice" {
        json!([
            binding("owner", json!({"term": "reference", "target": role})),
            binding("visible", json!({"term": "aggregate", "members": []})),
            binding(
                "cases",
                json!({"term": "aggregate", "members": [left, right]})
            )
        ])
    } else {
        let mut left = left;
        let mut right = right;
        left["members"].as_array_mut().expect("fields").remove(1);
        right["members"].as_array_mut().expect("fields").remove(1);
        json!([
            binding("memory", json!({"term": "aggregate", "members": []})),
            binding(
                "branches",
                json!({"term": "aggregate", "members": [left, right]})
            ),
            binding(
                "join",
                json!({"term": "aggregate", "members": [binding("policy", text(policy))]})
            ),
            binding(
                "joined",
                json!({"term": "aggregate", "members": [text("Left"), text("Right")]})
            ),
            binding("outstanding", json!({"term": "aggregate", "members": []}))
        ])
    };
    let holder = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "Holder"],
        body,
        &[],
    );
    let holder_target = holder["node_id"].clone();
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    for (target, name) in [(&commit, "Commit"), (&event, "Event")] {
        let child = nodes
            .iter_mut()
            .find(|node| node["node_id"] == target["target"])
            .expect("branch child");
        child["declaration"]["qualified_name"] =
            json!(["Example", "OrderFlow", "run", "Main", "Holder", name]);
    }
    nodes.push(holder);
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["members"] =
        json!([attempt, {"term": "reference", "target": holder_target}, effect]);
    let commit_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == commit["target"])
        .expect("commit control");
    let event_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == event["target"])
        .expect("event control");
    let commit_binder = clause_parameter(&mut package, "branch_commit", "2");
    let event_binder = clause_parameter(&mut package, "branch_event", "2");
    package["semantic_graph"]["nodes"][commit_position]["body"]["arguments"][1]["value"]
        ["target"] = commit_binder;
    package["semantic_graph"]["nodes"][event_position]["body"]["arguments"][2]["value"]["target"] =
        event_binder;
    relevel_finish_binder(&mut package, 3);
    settle_after_structural_rekey(&mut package);
    (package, compensation)
}

/// Trace: FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_commit_in_one_choice_or_non_all_branch_does_not_dominate() {
    for (operator, policy) in [("choice", ""), ("parallel", "any")] {
        let (package, _) = compensation_with_branch_before_effect(operator, policy);
        assert!(
            matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
            "{operator}: {:?}",
            read(&package)
        );
    }
    let (package, _) = compensation_with_branch_before_effect("parallel", "all");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("parallel all commits must dominate");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::UnsupportedConstruct
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DeclarationForm)
    );
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::CommitPosition { reason, .. })
            if reason.as_ref() == "commit-precedes-effect"));
}

/// Trace: FR-038-AC-284, FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_commit_in_every_branch_refuses_before_repeated_membership() {
    for (operator, policy) in [("choice", ""), ("parallel", "any")] {
        let (mut package, _) = compensation_with_branch_before_effect(operator, policy);
        let holder = holder_position(&package);
        let branches = if operator == "choice" { 2 } else { 1 };
        let body = if operator == "choice" { 2 } else { 1 };
        let commit = package["semantic_graph"]["nodes"][holder]["body"]["arguments"][branches]
            ["value"]["members"][0]["members"][body]["value"]
            .clone();
        package["semantic_graph"]["nodes"][holder]["body"]["arguments"][branches]["value"]
            ["members"][1]["members"][body]["value"] = commit;
        settle(&mut package);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
            panic!("{operator} with commit in every branch must refuse");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::UnsupportedConstruct,
            "{operator}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::DeclarationForm)
        );
    }
}

/// Trace: FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_commit_in_repeat_body_does_not_dominate() {
    let (mut package, _) = compensation_with_branch_before_effect("parallel", "all");
    let holder = holder_position(&package);
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    let branches =
        &package["semantic_graph"]["nodes"][holder]["body"]["arguments"][1]["value"]["members"];
    let commit = branches[0]["members"][1]["value"].clone();
    let event = branches[1]["members"][1]["value"].clone();
    let body = &mut package["semantic_graph"]["nodes"][holder]["body"];
    body["operation"]["member"]["operator"] = json!("repeat");
    body["arguments"] = json!([
        {"term": "binding", "name": "owner", "value": {"term": "reference", "target": role}},
        {"term": "binding", "name": "visible", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "maximum", "value": {"term": "aggregate", "members": [
            {"term": "literal", "type": node_id(&family_key("a3a3")), "value_kind": "integer", "value": "1"}
        ]}},
        {"term": "binding", "name": "proof", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "guard", "value": {"term": "literal", "type": node_id(&family_key("aaaa")),
            "value_kind": "boolean", "value": true}},
        {"term": "binding", "name": "body", "value": commit},
        {"term": "binding", "name": "exhausted", "value": {"term": "aggregate", "members": [event]}}
    ]);
    settle(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );
}

/// Trace: FR-038-AC-284, FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_dominance_precedes_unattached_control_membership() {
    let (mut package, _, root) = package_with_present_commit();
    let children = package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]
        ["members"]
        .as_array_mut()
        .expect("sequence children");
    let commit = children.pop().expect("commit child");
    children.insert(1, commit.clone());
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let mut orphan_body = nodes
        .iter()
        .find(|node| node["node_id"] == commit["target"])
        .expect("commit node")["body"]
        .clone();
    orphan_body["arguments"][2]["value"]["value"] = json!(false);
    nodes.push(protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "Orphan"],
        orphan_body,
        &[],
    ));
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("dominance must precede unattached membership");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::UnsupportedConstruct
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DeclarationForm)
    );
}

/// Trace: FR-038-AC-284, FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_first_template_dominance_precedes_later_template_bounds() {
    let (mut package, compensation, root) = package_with_present_commit();
    let children = package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]
        ["members"]
        .as_array_mut()
        .expect("sequence children");
    let commit = children.pop().expect("commit child");
    children.insert(1, commit);
    settle(&mut package);
    let first = package["semantic_graph"]["nodes"][compensation]["node_id"].clone();
    let mut later_body = package["semantic_graph"]["nodes"][compensation]["body"].clone();
    later_body["arguments"][9]["value"]["members"][0]["value"]["value"] = json!("0");
    later_body["arguments"][4]["value"]["value"] = json!("later");
    let later = protocol_named_node(
        "compensation",
        &["Example", "OrderFlow", "compensate", "ZLater"],
        later_body,
        &[],
    );
    assert!(checked_node_id(&first) < checked_node_id(&later["node_id"]));
    let later_target = later["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(later);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][8]["value"]["members"] = json!([
        {"term": "reference", "target": first},
        {"term": "reference", "target": later_target}
    ]);
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("first template dominance must precede later bounds");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::UnsupportedConstruct
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DeclarationForm)
    );
}

/// Trace: FR-038-AC-289
#[trace("TC-048")]
#[test]
fn compensation_commit_in_a_sibling_branch_is_unordered_against_effect() {
    let (mut package, _) = compensation_with_branch_before_effect("parallel", "all");
    let clause = clause_position(&package);
    let root_target = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][11]["value"]
        ["target"]
        .clone();
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let root = nodes
        .iter()
        .position(|node| node["node_id"] == root_target)
        .expect("root");
    let children = nodes[root]["body"]["arguments"][0]["value"]["members"]
        .as_array()
        .expect("sequence children");
    let effect = children[2].clone();
    let holder_target = children[1]["target"].clone();
    let holder = nodes
        .iter()
        .position(|node| node["node_id"] == holder_target)
        .expect("holder");
    let event =
        nodes[holder]["body"]["arguments"][1]["value"]["members"][1]["members"][1]["value"].clone();
    nodes[holder]["body"]["arguments"][1]["value"]["members"][1]["members"][1]["value"] =
        effect.clone();
    nodes[root]["body"]["arguments"][0]["value"]["members"][2] = event.clone();
    for (target, path) in [
        (
            &effect,
            json!([
                "Example",
                "OrderFlow",
                "run",
                "Main",
                "Holder",
                "ForwardEffect"
            ]),
        ),
        (
            &event,
            json!(["Example", "OrderFlow", "run", "Main", "Event"]),
        ),
    ] {
        let child = nodes
            .iter_mut()
            .find(|node| node["node_id"] == target["target"])
            .expect("moved control");
        child["declaration"]["qualified_name"] = path;
    }
    let event_position = nodes
        .iter()
        .position(|node| node["node_id"] == event["target"])
        .expect("moved event");
    let event_binder = nodes[event_position]["body"]["arguments"][2]["value"]["target"].clone();
    let event_binder = relevel_parameter(&mut package, &event_binder, 4);
    package["semantic_graph"]["nodes"][event_position]["body"]["arguments"][2]["value"]["target"] =
        event_binder;
    relevel_finish_binder(&mut package, 5);
    settle_after_structural_rekey(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn attempt_ordering_rejects_an_unknown_spelling_at_wire_validation() {
    let (mut package, root) = package_with_step_control("attempt");
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][2]["value"]["members"] = json!([{"term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": "unordered"}]);
    assert_eq!(
        read(&package),
        refusal(
            CheckedPackageRefusalCode::MalformedWire,
            &format!("/semantic_graph/nodes/{root}")
        )
    );
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn check_condition_refuses_non_boolean_at_its_slot_and_fence_rejects_relaxed() {
    let mut package = v2_all_families();
    let root = protocol_position(&package, "control");
    let body = &mut package["semantic_graph"]["nodes"][root]["body"];
    body["operation"]["member"]["operator"] = json!("check");
    body["arguments"] = json!([{"term": "binding", "name": "condition", "value": {
        "term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true
    }}]);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"] = json!({
        "term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "yes"
    });
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!("/semantic_graph/nodes/{root}/body/arguments/0/value"),
            Some(CheckedPackageRefusalCause::NonBooleanRoot),
            &key,
        )
    );

    let body = &mut package["semantic_graph"]["nodes"][root]["body"];
    body["operation"]["member"]["operator"] = json!("fence");
    body["arguments"] = json!([{"term": "binding", "name": "ordering", "value": {
        "term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "seq_cst"
    }}]);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["value"] =
        json!("relaxed");
    assert_eq!(
        read(&package),
        refusal(
            CheckedPackageRefusalCode::MalformedWire,
            &format!("/semantic_graph/nodes/{root}"),
        )
    );
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn send_admits_channel_payload_and_checks_binder_type_and_condition() {
    let (package, root, channel) = package_with_send();
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let mut wrong_channel = package.clone();
    wrong_channel["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["target"] =
        wrong_channel["semantic_graph"]["nodes"][protocol_position(&wrong_channel, "role")]
            ["node_id"]
            .clone();
    settle(&mut wrong_channel);
    let key = wrong_channel["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&wrong_channel),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{root}/body/arguments/0/value/target"),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key,
        )
    );

    let mut wrong_type = package.clone();
    wrong_type["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"] =
        node_id(&family_key("a1a1"));
    settle(&mut wrong_type);
    let key = wrong_type["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&wrong_type),
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!("/semantic_graph/nodes/{root}"),
            Some(CheckedPackageRefusalCause::TypeMismatch),
            &key,
        )
    );
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_type) else {
        panic!("wrong payload type must refuse");
    };
    assert_eq!(
        refusal.protocol_detail.as_deref(),
        Some(&CheckedProtocolRefusalDetail::PayloadType {
            expected: serde_json::from_value(node_id(&family_key("a1a1"))).expect("text ID"),
            actual: serde_json::from_value(node_id(&family_key("aaaa"))).expect("boolean ID"),
        })
    );

    let mut non_boolean = package;
    non_boolean["semantic_graph"]["nodes"][root]["body"]["arguments"][3]["value"] = json!({
        "term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "yes"
    });
    settle(&mut non_boolean);
    let key = non_boolean["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&non_boolean),
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!("/semantic_graph/nodes/{root}/body/arguments/3/value"),
            Some(CheckedPackageRefusalCause::NonBooleanRoot),
            &key,
        )
    );
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn receive_requires_a_send_target_before_payload_type_checks() {
    let (mut package, root, _) = package_with_send();
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    let body = &mut package["semantic_graph"]["nodes"][root]["body"];
    body["operation"]["member"]["operator"] = json!("receive");
    let arguments = body["arguments"].as_array_mut().expect("send arguments");
    arguments.insert(
        1,
        json!({
            "term": "binding", "name": "of", "value": {"term": "reference", "target": role}
        }),
    );
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{root}/body/arguments/1/value/target"),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key,
        )
    );
}

/// Trace: FR-038-AC-288, FR-038-AC-290
#[trace("TC-048", "TC-948")]
#[test]
fn receive_accepts_its_send_channel_and_refuses_another_channel() {
    let (mut package, root, channel) = package_with_send();
    let send_body = package["semantic_graph"]["nodes"][root]["body"].clone();
    let send = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "Send"],
        send_body.clone(),
        &[],
    );
    let send_key = send["node_id"].clone();
    let send_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(send);

    let mut receive_body = send_body;
    receive_body["operation"]["member"]["operator"] = json!("receive");
    receive_body["arguments"]
        .as_array_mut()
        .expect("arguments")
        .insert(
            1,
            json!({
                "term": "binding", "name": "of", "value": {"term": "reference", "target": send_key}
            }),
        );
    let receive_binder = clause_parameter(&mut package, "received", "2");
    receive_body["arguments"][2]["value"]["target"] = receive_binder;
    let receive = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "Receive"],
        receive_body,
        &[],
    );
    let receive_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    let receive_key = receive["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(receive);

    let root_body = &mut package["semantic_graph"]["nodes"][root]["body"];
    root_body["operation"]["member"]["operator"] = json!("sequence");
    root_body["arguments"] = json!([{"term": "binding", "name": "children", "value": {
        "term": "aggregate", "members": [
            {"term": "reference", "target": send_key},
            {"term": "reference", "target": receive_key}
        ]
    }}]);
    relevel_finish_binder(&mut package, 3);
    settle(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "send and receive on one channel must admit locally: {:?}",
        read(&package)
    );

    // FSpec TC-948 S1: reversing a send/receive sequence changes its body,
    // while the declared Main identity remains attached to that control.
    let mut reversed = package.clone();
    let main_id = package["semantic_graph"]["nodes"][root]["node_id"].clone();
    let main_body = package["semantic_graph"]["nodes"][root]["body"].clone();
    reversed["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["members"]
        .as_array_mut()
        .expect("sequence children")
        .swap(0, 1);
    settle(&mut reversed);
    assert_ne!(reversed["semantic_graph"]["nodes"][root]["body"], main_body);
    assert_eq!(
        reversed["semantic_graph"]["nodes"][root]["node_id"],
        main_id
    );
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&reversed) else {
        panic!("receive sequenced before its send must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DefinitionCycle)
    );
    let Some(CheckedProtocolRefusalDetail::CausalCycle { controls }) =
        refusal.protocol_detail.as_deref()
    else {
        panic!("cycle must name its controls");
    };
    let expected: Vec<filament_contract_model::CheckedNodeId> = [receive_position, send_position]
        .into_iter()
        .map(|position| {
            serde_json::from_value(reversed["semantic_graph"]["nodes"][position]["node_id"].clone())
                .expect("control identity")
        })
        .collect();
    assert_eq!(controls, &expected);

    let mut parallel = package.clone();
    parallel["semantic_graph"]["nodes"][root]["body"]["operation"]["member"]["operator"] =
        json!("parallel");
    parallel["semantic_graph"]["nodes"][root]["body"]["arguments"] = json!([
        {"term": "binding", "name": "memory", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "branches", "value": {"term": "aggregate", "members": [
            {"term": "aggregate", "members": [
                {"term": "binding", "name": "label", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "Left"}},
                {"term": "binding", "name": "body", "value": {"term": "reference", "target": receive_key}}
            ]},
            {"term": "aggregate", "members": [
                {"term": "binding", "name": "label", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "Right"}},
                {"term": "binding", "name": "body", "value": {"term": "reference", "target": send_key}}
            ]}
        ]}},
        {"term": "binding", "name": "join", "value": {"term": "aggregate", "members": [
            {"term": "binding", "name": "policy", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "all"}}
        ]}},
        {"term": "binding", "name": "joined", "value": {"term": "aggregate", "members": [
            {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "Left"},
            {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "Right"}
        ]}},
        {"term": "binding", "name": "outstanding", "value": {"term": "aggregate", "members": []}}
    ]);
    let receive_binder = parallel["semantic_graph"]["nodes"][receive_position]["body"]["arguments"]
        [2]["value"]["target"]
        .clone();
    let receive_binder = relevel_parameter(&mut parallel, &receive_binder, 1);
    parallel["semantic_graph"]["nodes"][receive_position]["body"]["arguments"][2]["value"]
        ["target"] = receive_binder;
    settle(&mut parallel);
    assert!(
        matches!(read(&parallel), CheckedPackageV2ReadResult::Admitted(_)),
        "independent parallel send and receive must admit: {:?}",
        read(&parallel)
    );

    let mut wrong_binder = package.clone();
    let mut text_binder = wrong_binder["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "value" && node["semantic_form"] == "parameter")
        .expect("parameter")
        .clone();
    text_binder["semantic_type"] = node_id(&family_key("a1a1"));
    text_binder["body"]["members"][0]["value"]["value"] = json!("wrong_receive");
    let text_key = "fixture/protocol-body/structural_key/7463".to_owned();
    text_binder["node_id"] = node_id(&text_key);
    wrong_binder["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(text_binder);
    wrong_binder["semantic_graph"]["nodes"][receive_position]["body"]["arguments"][2]["value"]
        ["target"] = node_id(&text_key);
    settle(&mut wrong_binder);
    let wrong_id: filament_contract_model::CheckedNodeId = serde_json::from_value(
        wrong_binder["semantic_graph"]["nodes"][receive_position]["node_id"].clone(),
    )
    .expect("receive identity");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_binder) else {
        panic!("wrong receive binder type must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::TypeMismatch)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{receive_position}").as_str())
    );
    assert_eq!(refusal.locus, Some(wrong_id));

    let other = protocol_named_node(
        "channel",
        &["Example", "OrderFlow", "channel", "Other"],
        package["semantic_graph"]["nodes"][channel]["body"].clone(),
        &[],
    );
    let other_key = other["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(other);
    let clause = clause_position(&package);
    let channels = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][5]["value"]
        ["members"]
        .as_array_mut()
        .expect("channels");
    channels.push(json!({"term": "reference", "target": other_key}));
    channels.sort_by(|left, right| {
        checked_node_id(&left["target"]).cmp(&checked_node_id(&right["target"]))
    });
    package["semantic_graph"]["nodes"][receive_position]["body"]["arguments"][0]["value"]
        ["target"] = other_key;
    settle(&mut package);
    let receive_id: filament_contract_model::CheckedNodeId = serde_json::from_value(
        package["semantic_graph"]["nodes"][receive_position]["node_id"].clone(),
    )
    .expect("receive identity");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("receive on unrelated channel must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{receive_position}").as_str())
    );
    assert_eq!(refusal.locus, Some(receive_id));
    assert_ne!(send_position, receive_position);
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn send_related_records_require_exact_shape_and_canonical_order() {
    let (mut package, root, _) = package_with_send();
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    let record = json!({"term": "aggregate", "members": [
        {"term": "binding", "name": "relationship", "value": {"term": "reference", "target": role}},
        {"term": "binding", "name": "from", "value": {"term": "reference", "target": role}},
        {"term": "binding", "name": "to", "value": {"term": "reference", "target": role}}
    ]});
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][2]["value"]["members"] =
        json!([record.clone(), record]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{root}"),
            None,
            &key,
        )
    );

    package["semantic_graph"]["nodes"][root]["body"]["arguments"][2]["value"]["members"]
        .as_array_mut()
        .expect("related")
        .pop();
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][2]["value"]["members"][0]
        ["members"][1]["name"] = json!("wrong");
    assert_eq!(
        read(&package),
        refusal(
            CheckedPackageRefusalCode::MalformedWire,
            &format!("/semantic_graph/nodes/{root}"),
        )
    );
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn send_related_requires_listed_relationship_and_typed_ends() {
    let (mut package, root, _) = package_with_send();
    let relationship = node_id(&family_key("2020"));
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    let record = |target: Value| {
        json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "relationship", "value": {"term": "reference", "target": target}},
            {"term": "binding", "name": "from", "value": {"term": "literal",
                "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}},
            {"term": "binding", "name": "to", "value": {"term": "literal",
                "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}}
        ]})
    };
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][2]["value"]["members"] =
        json!([record(role)]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!(
                "/semantic_graph/nodes/{root}/body/arguments/2/value/members/0/members/0/value/target"
            ),
            Some(CheckedPackageRefusalCause::WrongExport),
            &key,
        )
    );

    package["semantic_graph"]["nodes"][root]["body"]["arguments"][2]["value"]["members"] =
        json!([record(relationship.clone())]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::MissingDeclaration,
            &format!(
                "/semantic_graph/nodes/{root}/body/arguments/2/value/members/0/members/0/value/target"
            ),
            Some(CheckedPackageRefusalCause::MissingName),
            &key,
        )
    );

    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][4]["value"]["members"] =
        json!([{"term": "reference", "target": relationship.clone()}]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!(
                "/semantic_graph/nodes/{root}/body/arguments/2/value/members/0/members/1/value"
            ),
            Some(CheckedPackageRefusalCause::TypeMismatch),
            &key,
        )
    );
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("wrong related end must refuse");
    };
    assert_eq!(
        refusal.protocol_detail.as_deref(),
        Some(&CheckedProtocolRefusalDetail::RelatedEndType {
            relationship: serde_json::from_value(relationship).expect("relationship ID"),
            end: "from".into(),
            expected: serde_json::from_value(node_id(&family_key("1515")))
                .expect("source endpoint ID"),
            actual: Some(
                serde_json::from_value(node_id(&family_key("aaaa"))).expect("Boolean type ID")
            ),
        })
    );
}

/// Trace: FR-038-AC-288
#[trace("TC-048")]
#[test]
fn send_related_accepts_selected_relationship_reference_ends() {
    let (mut package, root, channel) = package_with_send();
    let object = node_id(&family_key("1515"));
    let mut reference_type = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "composite_type" && node["semantic_form"] == "option")
        .expect("option type")
        .clone();
    reference_type["semantic_form"] = json!("reference");
    reference_type["body"] = json!({"term": "aggregate", "members": [
        {"term": "reference", "target": object}
    ]});
    let reference_key = "fixture/protocol-body/structural_key/7667".to_owned();
    reference_type["node_id"] = node_id(&reference_key);
    reference_type["semantic_type"] = node_id(&reference_key);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(reference_type);

    let mut binder = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "value" && node["semantic_form"] == "parameter")
        .expect("parameter")
        .clone();
    binder["semantic_type"] = node_id(&reference_key);
    binder["body"]["members"][0]["value"]["value"] = json!("payload");
    binder["body"]["members"][1]["value"]["value"] = json!("2");
    let binder_key = "fixture/protocol-body/structural_key/7685".to_owned();
    binder["node_id"] = node_id(&binder_key);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(binder.clone());

    binder["body"]["members"][0]["value"]["value"] = json!("peer");
    binder["body"]["members"][1]["value"]["value"] = json!("1");
    let peer_key = "fixture/protocol-body/structural_key/7694".to_owned();
    binder["node_id"] = node_id(&peer_key);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(binder);

    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"] =
        node_id(&reference_key);
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][1]["value"]["target"] =
        node_id(&binder_key);
    let relationship = node_id(&family_key("2020"));
    let related_end = json!({"term": "reference", "target": node_id(&binder_key)});
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][2]["value"]["members"] = json!([{"term": "aggregate", "members": [
        {"term": "binding", "name": "relationship", "value": {"term": "reference", "target": relationship}},
        {"term": "binding", "name": "from", "value": related_end},
        {"term": "binding", "name": "to", "value": related_end}
    ]}]);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][4]["value"]["members"] =
        json!([{"term": "reference", "target": relationship}]);
    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    let mut event_body = package["semantic_graph"]["nodes"][root]["body"].clone();
    event_body["operation"]["member"]["operator"] = json!("event");
    event_body["arguments"] = json!([
        {"term": "binding", "name": "role", "value": {"term": "reference", "target": role}},
        {"term": "binding", "name": "compensation", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "binder", "value": {"term": "reference", "target": node_id(&peer_key)}},
        {"term": "binding", "name": "related", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "constraint", "value": {"term": "literal",
            "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true}}
    ]);
    let event = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "Peer"],
        event_body,
        &[],
    );
    let event_key = event["node_id"].clone();
    let old_send_key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
    let mut send_key = old_send_key.clone();
    send_key["path"] = json!(["Example", "OrderFlow", "run", "Main", "Send"]);
    package["semantic_graph"]["nodes"][root]["declaration"]["qualified_name"] =
        json!(["Example", "OrderFlow", "run", "Main", "Send"]);
    reassign_node_id(&mut package, &old_send_key, &send_key);
    let mut sequence_body = package["semantic_graph"]["nodes"][root]["body"].clone();
    sequence_body["operation"]["member"]["operator"] = json!("sequence");
    sequence_body["arguments"] = json!([{"term": "binding", "name": "children", "value": {
    "term": "aggregate", "members": [
        {"term": "reference", "target": event_key},
        {"term": "reference", "target": send_key}
    ]}}]);
    let sequence = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main"],
        sequence_body,
        &[],
    );
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][11]["value"]["target"] =
        sequence["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([event, sequence]);
    relevel_finish_binder(&mut package, 3);
    settle(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "selected relationship ends of the binder's reference type must admit: {:?}",
        read(&package)
    );

    let record = |to: &str| {
        json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "relationship", "value": {"term": "reference", "target": relationship}},
            {"term": "binding", "name": "from", "value": {"term": "reference", "target": node_id(&binder_key)}},
            {"term": "binding", "name": "to", "value": {"term": "reference", "target": node_id(to)}}
        ]})
    };
    let (first, second) = if binder_key < peer_key {
        (record(&binder_key), record(&peer_key))
    } else {
        (record(&peer_key), record(&binder_key))
    };
    let related =
        &mut package["semantic_graph"]["nodes"][root]["body"]["arguments"][2]["value"]["members"];
    *related = json!([first.clone(), second.clone()]);
    settle(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "distinct related records in JCS order must admit: {:?}",
        read(&package)
    );

    package["semantic_graph"]["nodes"][root]["body"]["arguments"][2]["value"]["members"] =
        json!([second, first.clone()]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{root}"),
            None,
            &key,
        )
    );

    let mut bad_to = first;
    bad_to["members"][2]["value"] = json!({
        "term": "literal", "type": node_id(&family_key("aaaa")),
        "value_kind": "boolean", "value": true
    });
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][2]["value"]["members"] =
        json!([bad_to]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("wrong to endpoint must refuse");
    };
    assert_eq!(
        refusal,
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!(
                "/semantic_graph/nodes/{root}/body/arguments/2/value/members/0/members/2/value"
            ),
            Some(CheckedPackageRefusalCause::TypeMismatch),
            &key,
        )
    );
    assert_eq!(
        refusal.protocol_detail.as_deref(),
        Some(&CheckedProtocolRefusalDetail::RelatedEndType {
            relationship: serde_json::from_value(relationship).expect("relationship ID"),
            end: "to".into(),
            expected: serde_json::from_value(node_id(&family_key("1515")))
                .expect("target endpoint ID"),
            actual: Some(
                serde_json::from_value(node_id(&family_key("aaaa"))).expect("Boolean type ID")
            ),
        })
    );
}

/// Trace: FR-038-AC-286
#[trace("TC-947")]
#[test]
fn protocol_queue_checks_channel_form() {
    let (mut package, queue) = package_with_member_queue();
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    package["semantic_graph"]["nodes"][queue]["body"]["arguments"][0]["value"]["target"] =
        node_id(&family_key("a4a4"));
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][queue]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{queue}/body/arguments/0/value/target"),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key,
        )
    );
}

/// A literal queue capacity of 0 is a rendezvous channel (FSpec TC-947 QU3,
/// FR-465 "a non-negative integer"; FSL FR-509-AC-9): it admits, and the
/// package read, written and read again is the same package (QSL-2503).
#[trace("TC-947", "FR-038-AC-286")]
#[test]
fn protocol_queue_admits_zero_and_positive_literal_capacity_and_round_trips() {
    for capacity in ["0", "1", "4"] {
        let (mut package, queue) = package_with_member_queue();
        package["semantic_graph"]["nodes"][queue]["body"]["arguments"][1]["value"]["members"][1]
            ["value"]["value"] = json!(capacity);
        settle(&mut package);
        let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package) else {
            panic!("capacity {capacity} admits");
        };
        let encoded = filament_contract_model::encode_checked_package_v2(
            admitted.name(),
            admitted.lock(),
            &admitted.graph().to_owned_wire(),
            filament_contract_model::CheckedPackageSourceCorrespondenceRef {
                source_map: admitted.source_map(),
                refinement_step_rows: admitted.refinement_step_rows(),
            },
            filament_contract_model::CheckedPackageSidecarsRef {
                checked_term_data: admitted.checked_term_data(),
                temporal_bindings: admitted.temporal_bindings(),
                temporal_clause_names: admitted.temporal_clause_names(),
                claim_names: admitted.claim_names(),
                schedulability_claims: admitted.schedulability_claim_rows(),
                operation_effects: admitted.operation_effect_rows(),
                operation_bodies: admitted.operation_body_rows(),
            },
            admitted.capability_report(),
            admitted.diagnostics(),
            filament_canonical::Limits::new(1 << 24),
        )
        .expect("re-encoding");
        let CheckedPackageV2ReadResult::Admitted(again) = crate::read_and_account(
            &encoded,
            CheckedPackageReadLimits::bounded(),
            &evidence_for(&package),
        ) else {
            panic!("capacity {capacity} re-reads");
        };
        assert_eq!(admitted, again, "capacity {capacity}");
    }
}

/// Trace: FR-038-AC-286
#[trace("TC-947", "FR-038-AC-286")]
#[test]
fn protocol_queue_rejects_negative_literal_capacity() {
    let (mut package, queue) = package_with_member_queue();
    package["semantic_graph"]["nodes"][queue]["body"]["arguments"][1]["value"]["members"][1]
        ["value"]["value"] = json!("-1");
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][queue]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidPackage,
            &format!("/semantic_graph/nodes/{queue}/body/arguments/1/value/members/1/value"),
            Some(CheckedPackageRefusalCause::InvalidValue),
            &key,
        )
    );
}

/// FSpec FR-465-AC-10 (TC-947 CH13a, CH14a): a channel's delivery text admits
/// a canonical count interval `[lo,hi]` with `lo <= hi` beside the four policy
/// words, and refuses every other spelling `malformed_wire` at the channel node.
#[trace("TC-947", "FR-038-AC-286")]
#[test]
fn protocol_channel_delivery_admits_canonical_count_interval() {
    let delivery = |spelling: &str| {
        let (mut package, queue) = package_with_member_queue();
        let target = package["semantic_graph"]["nodes"][queue]["body"]["arguments"][0]["value"]
            ["target"]
            .clone();
        let channel = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["node_id"] == target)
            .expect("the queue's channel");
        package["semantic_graph"]["nodes"][channel]["body"]["arguments"][4]["value"]["value"] =
            json!(spelling);
        settle(&mut package);
        (read(&package), channel)
    };
    for admitted in [
        "unknown",
        "at-most-once",
        "at-least-once",
        "exactly-once-premise",
        "[0,3]",
        "[0,0]",
        "[2,2]",
        "[0,18446744073709551615]",
    ] {
        assert!(
            matches!(
                delivery(admitted).0,
                CheckedPackageV2ReadResult::Admitted(_)
            ),
            "{admitted} is admitted"
        );
    }
    for refused in [
        "[4,3]",
        "[0, 3]",
        "[00,3]",
        "[+0,3]",
        "[-1,3]",
        "[0.5,3]",
        "[0,18446744073709551616]",
        "[3]",
        "[0,3",
        "0,3",
        "[0,3]x",
        "[,3]",
        "exactly-once",
    ] {
        let (result, channel) = delivery(refused);
        assert_eq!(
            result,
            refusal(
                CheckedPackageRefusalCode::MalformedWire,
                &format!("/semantic_graph/nodes/{channel}"),
            ),
            "{refused} refuses malformed_wire at the channel node"
        );
    }
}

/// Trace: FR-038-AC-287
#[trace("TC-947")]
#[test]
fn protocol_finish_constraint_must_be_boolean() {
    let mut package = v2_all_families();
    let finish = protocol_position(&package, "obligation");
    package["semantic_graph"]["nodes"][finish]["body"]["arguments"][1]["value"] = json!({
        "term": "literal", "type": node_id(&family_key("a3a3")),
        "value_kind": "integer", "value": "1"
    });
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][finish]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!("/semantic_graph/nodes/{finish}"),
            Some(CheckedPackageRefusalCause::NonBooleanRoot),
            &key,
        )
    );
}

/// Trace: FR-038-AC-287
#[trace("TC-947")]
#[test]
fn protocol_terminal_when_requires_boolean_condition() {
    let mut package = v2_all_families();
    let finish = protocol_position(&package, "obligation");
    let mut body = package["semantic_graph"]["nodes"][finish]["body"].clone();
    body["operation"]["member"]["operator"] = json!("terminal");
    body["arguments"] = json!([
        {"term": "binding", "name": "mode", "value": {
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": "any"}},
        {"term": "binding", "name": "condition", "value": {
            "term": "aggregate", "members": []}},
    ]);
    let terminal = protocol_named_node(
        "obligation",
        &["Example", "OrderFlow", "terminal"],
        body,
        &[],
    );
    let key = terminal["node_id"].clone();
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(terminal);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][9]["value"]["members"] =
        json!([{"term": "reference", "target": key}]);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    package["semantic_graph"]["nodes"][position]["body"]["arguments"][0]["value"]["value"] =
        json!("when");
    package["semantic_graph"]["nodes"][position]["body"]["arguments"][1]["value"]["members"] = json!([{"term": "literal", "type": node_id(&family_key("a3a3")),
            "value_kind": "integer", "value": "1"}]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!("/semantic_graph/nodes/{position}"),
            Some(CheckedPackageRefusalCause::NonBooleanRoot),
            &key,
        )
    );
}

/// Trace: FR-038-AC-286
#[trace("TC-947")]
#[test]
fn protocol_channel_checks_endpoint_and_message_type() {
    let (mut package, _) = package_with_member_queue();
    let channel = protocol_position(&package, "channel");
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"] =
        node_id(&family_key("a4a4"));
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][channel]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{channel}/body/arguments/2/value/target"),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key,
        )
    );
}

/// Trace: FR-372-AC-1
#[trace("FR-372-AC-1")]
#[test]
fn protocol_channel_admits_bounded_domain_carries() {
    for form in [
        "integer_range",
        "text_bounds",
        "decimal_range",
        "rational_range",
        "float_rounding",
        "collection_bounds",
    ] {
        let (mut package, _) = package_with_member_queue();
        let bounded = if form == "integer_range" {
            package["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .find(|node| {
                    node["node_tag"] == "bounded_domain" && node["semantic_form"] == "integer_range"
                })
                .expect("bounded integer type")["node_id"]
                .clone()
        } else {
            protocol_bounded_domain(&mut package, form)
        };
        let channel = protocol_position(&package, "channel");
        package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"] =
            bounded.clone();
        settle(&mut package);
        assert!(
            matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
            "bounded_domain/{form} carries should admit"
        );
        assert_eq!(
            package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"],
            bounded,
            "channel retains bounded_domain/{form}"
        );
    }

    let (mut package, _) = package_with_member_queue();
    let channel = protocol_position(&package, "channel");
    let expression = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "expression")
        .expect("expression target")["node_id"]
        .clone();
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"] =
        expression;
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][channel]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{channel}/body/arguments/2/value/target"),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key,
        ),
        "an expression node is not an admissible carries type"
    );
}

pub(super) fn protocol_bounded_domain(package: &mut Value, form: &str) -> Value {
    let integer = node_id(&family_key("a3a3"));
    let text = node_id(&family_key("a1a1"));
    let mut extra_nodes = Vec::new();
    let (base, base_key, dependencies, body) = match form {
        "integer_range" => {
            let body = json!({"term": "aggregate", "members": [
                {"term": "binding", "name": "min", "value": {"term": "literal", "type": integer, "value_kind": "integer", "value": "0"}},
                {"term": "binding", "name": "max", "value": {"term": "literal", "type": integer, "value_kind": "integer", "value": "99"}}
            ]});
            (
                integer.clone(),
                family_key("a3a3"),
                vec![integer.clone()],
                body,
            )
        }
        "text_bounds" => {
            let body = json!({"term": "aggregate", "members": [
                {"term": "binding", "name": "min", "value": {"term": "literal", "type": integer, "value_kind": "integer", "value": "0"}},
                {"term": "binding", "name": "max", "value": {"term": "literal", "type": integer, "value_kind": "integer", "value": "8"}},
                {"term": "binding", "name": "text_profile", "value": {"term": "literal", "type": text, "value_kind": "text", "value": "nfc"}}
            ]});
            (text.clone(), family_key("a1a1"), vec![text.clone()], body)
        }
        "decimal_range" | "rational_range" => {
            let scalar = if form == "decimal_range" {
                "decimal"
            } else {
                "rational"
            };
            let scalar_id = node_id(&format!("fixture/protocol-body/scalar/{scalar}"));
            extra_nodes.push(json!({
                "node_id": scalar_id, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "scalar_type", "semantic_form": scalar,
                "semantic_type": scalar_id, "dependencies": [],
                "occurrences": [{"role": "type", "ordinal": 0}],
                "body": {"term": "aggregate", "members": []}
            }));
            let bounds = if form == "decimal_range" {
                vec![
                    ("coefficient_min", "-100"),
                    ("coefficient_max", "100"),
                    ("scale_min", "0"),
                    ("scale_max", "0"),
                ]
            } else {
                vec![
                    ("numerator_min", "-10"),
                    ("numerator_max", "10"),
                    ("denominator_min", "1"),
                    ("denominator_max", "10"),
                ]
            };
            let mut members = bounds
                .into_iter()
                .map(|(name, value)| {
                    json!({"term": "binding", "name": name, "value": {
                        "term": "literal", "type": integer, "value_kind": "integer", "value": value
                    }})
                })
                .collect::<Vec<_>>();
            if form == "decimal_range" {
                members.push(json!({"term": "binding", "name": "rounding", "value": {
                    "term": "literal", "type": text, "value_kind": "text", "value": "nearest-even"
                }}));
            }
            (
                scalar_id.clone(),
                format!("fixture/protocol-body/scalar/{scalar}"),
                Vec::new(),
                json!({"term": "aggregate", "members": members}),
            )
        }
        "float_rounding" => {
            let float_key = "fixture/protocol-body/scalar/float64";
            let float = node_id(float_key);
            extra_nodes.push(json!({
                "node_id": float, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "scalar_type", "semantic_form": "float64",
                "semantic_type": float, "dependencies": [],
                "occurrences": [{"role": "type", "ordinal": 0}],
                "body": {"term": "aggregate", "members": []}
            }));
            (
                float.clone(),
                float_key.to_owned(),
                vec![float],
                json!({"term": "aggregate", "members": [{
                    "term": "binding", "name": "rounding", "value": {
                        "term": "literal", "type": text, "value_kind": "text", "value": "nearest-even"
                    }
                }]}),
            )
        }
        "collection_bounds" => {
            let bool_type = node_id(&family_key("aaaa"));
            let collection_body = json!({"term": "aggregate", "members": [
                {"term": "reference", "target": bool_type}
            ]});
            let collection_key =
                structural_key("composite_type", "sequence", None, &collection_body);
            let collection = node_id(&collection_key);
            extra_nodes.push(json!({
                "node_id": collection, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "composite_type", "semantic_form": "sequence",
                "semantic_type": collection, "dependencies": [bool_type],
                "occurrences": [{"role": "type", "ordinal": 0}], "body": collection_body
            }));
            (
                collection.clone(),
                collection_key,
                vec![collection],
                json!({"term": "aggregate", "members": [
                    {"term": "binding", "name": "min", "value": {"term": "literal", "type": integer, "value_kind": "integer", "value": "0"}},
                    {"term": "binding", "name": "max", "value": {"term": "literal", "type": integer, "value_kind": "integer", "value": "3"}}
                ]}),
            )
        }
        _ => unreachable!("tested bounded domain form"),
    };
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend(extra_nodes);
    let bounded = node_id(&structural_key(
        "bounded_domain",
        form,
        Some(&base_key),
        &body,
    ));
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": bounded, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "bounded_domain", "semantic_form": form,
            "semantic_type": base, "dependencies": dependencies,
            "occurrences": [{"role": "type", "ordinal": 0}], "body": body
        }));
    if form == "float_rounding" {
        package["lock"]["definition_selections"] = json!([{
            "authority": "agent-ix", "identity": "filament.value.ieee754-2019-default/v1"
        }]);
    }
    bounded
}

#[trace("FR-352-AC-49")]
#[test]
fn bounded_exact_scalar_projection_preserves_admitted_domains() {
    use filament_contract_model::{
        exact_fixture, ExactTypeProjectionBoundedError, ExactTypeProjectionErrorCode,
        SelectedExactIdentities, SelectedSourceCollectionRow,
    };
    use filament_exact::{
        Bounds, Cancel, CollectionKind, CollectionType, FloatType, IeeeWidth, Integer, LimitKind,
        RoundingMode, Stop, ValueType,
    };

    let numerator = exact_fixture::interval(Integer::from(-10_i64), Integer::from(10_i64)).unwrap();
    let denominator = exact_fixture::interval(Integer::from(1_i64), Integer::from(10_i64)).unwrap();
    let rational = exact_fixture::rational_domain(numerator, denominator).unwrap();
    let decimal = exact_fixture::decimal_type(
        Integer::from(-100_i64),
        Integer::from(100_i64),
        0,
        0,
        RoundingMode::NearestEven,
    )
    .unwrap();
    let float = FloatType::new(IeeeWidth::Binary64, RoundingMode::NearestEven);

    for (form, expected) in [
        ("rational_range", ValueType::Rational(rational)),
        ("decimal_range", ValueType::Decimal(decimal)),
        ("float_rounding", ValueType::Float(float)),
    ] {
        let mut wire = v2_all_families();
        let domain = protocol_bounded_domain(&mut wire, form);
        let body = json!({"term": "aggregate", "members": [
            {"term": "reference", "target": domain},
        ]});
        let sequence = node_id(&structural_key("composite_type", "sequence", None, &body));
        let nodes = wire["semantic_graph"]["nodes"].as_array_mut().unwrap();
        let sequence_position = nodes.len();
        nodes.push(json!({
            "node_id": sequence, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "composite_type", "semantic_form": "sequence", "semantic_type": sequence,
            "dependencies": [domain], "occurrences": [{"role": "type", "ordinal": 0}], "body": body,
        }));
        settle(&mut wire);
        let admission = read(&wire);
        let CheckedPackageV2ReadResult::Admitted(package) = admission else {
            panic!("{form} must pass package admission: {admission:?}");
        };
        let graph = package.resolved_graph();
        let node = graph
            .nodes
            .iter()
            .find(|node| node.semantic_form.as_ref() == form)
            .unwrap();
        let bounds = exact_fixture::bounds();
        let storage = exact_fixture::storage();
        let selected = SelectedExactIdentities::empty();
        let projection = package
            .project_exact_type_bounded(&node.node_id, &selected, &bounds, &storage)
            .unwrap();
        assert_eq!(projection.node(), &node.node_id);
        assert_eq!(projection.type_node(), &node.node_id);
        assert_eq!(projection.value_type(), &expected, "{form}");

        let sequence = &graph.nodes[sequence_position].node_id;
        let collection = |element| {
            exact_fixture::collection(CollectionType::new(CollectionKind::Sequence, element, None))
        };
        let selected_collection = |value_type: &ValueType| {
            selected
                .with_source_collection_rows_bounded(
                    &package,
                    [SelectedSourceCollectionRow {
                        structural_node: sequence.clone(),
                        base_node: sequence.clone(),
                        key_node: None,
                        element_node: node.node_id.clone(),
                        value_type: exact_fixture::copy_value(value_type).into(),
                    }],
                    &bounds,
                    &storage,
                )
                .unwrap()
        };
        let expected_collection = collection(expected);
        let selected_sequence = selected_collection(&expected_collection);
        let projected = package
            .project_exact_type_bounded(sequence, &selected_sequence, &bounds, &storage)
            .unwrap();
        assert_eq!(projected.value_type(), &expected_collection);

        let altered = selected_collection(&collection(ValueType::Boolean));
        let failure = package
            .project_exact_type_bounded(sequence, &altered, &bounds, &storage)
            .unwrap_err();
        assert!(matches!(
            failure,
            ExactTypeProjectionBoundedError::Refused(error)
                if error.code == ExactTypeProjectionErrorCode::MismatchedIdentityWitness
                    && error.at.as_deref() == Some(&node.node_id)
        ));

        let mut limits = *bounds.limits();
        limits.text_input_bytes = 1;
        let short = Bounds::new(limits, Cancel::new());
        let live = storage.live();
        let stop = package
            .project_exact_type_bounded(&node.node_id, &selected, &short, &storage)
            .unwrap_err();
        assert!(matches!(
            stop,
            ExactTypeProjectionBoundedError::Stopped(Stop::ValueLimit {
                limit: LimitKind::TextInputBytes,
                bound: 1,
                ..
            })
        ));
        assert_eq!(storage.live(), live);
    }
}

/// Trace: FR-038-AC-286
#[trace("TC-947")]
#[test]
fn protocol_channel_admits_fifo_with_message_binder_and_stable_key() {
    let (mut package, _) = package_with_member_queue();
    let channel = protocol_position(&package, "channel");
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"]["members"] = json!([
        {"term": "binding", "name": "kind", "value": {
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": "fifo"}},
        {"term": "binding", "name": "binder", "value": {
            "term": "reference", "target": node_id(&family_key("p-close"))}},
        {"term": "binding", "name": "key", "value": {
            "term": "literal", "type": node_id(&family_key("aaaa")),
            "value_kind": "boolean", "value": true}},
    ]);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

/// Trace: FR-372-AC-2
#[trace("FR-372-AC-2")]
#[test]
fn protocol_channel_admits_a_bounded_integer_fifo_key() {
    let (mut package, _) = package_with_member_queue();
    let channel = protocol_position(&package, "channel");
    let bounded = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["node_tag"] == "bounded_domain" && node["semantic_form"] == "integer_range"
        })
        .expect("bounded integer type")["node_id"]
        .clone();
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"]["members"] = json!([
        {"term": "binding", "name": "kind", "value": {
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": "fifo"}},
        {"term": "binding", "name": "binder", "value": {
            "term": "reference", "target": node_id(&family_key("p-close"))}},
        {"term": "binding", "name": "key", "value": {
            "term": "literal", "type": bounded,
            "value_kind": "integer", "value": "1"}},
    ]);
    settle(&mut package);
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

/// Trace: FR-372-AC-2
#[trace("FR-372-AC-2")]
#[test]
fn protocol_channel_admits_fifo_keys_with_stable_structural_leaves() {
    for (ordinal, form) in ["option", "sequence", "record"].into_iter().enumerate() {
        let (mut package, _) = package_with_member_queue();
        let leaf = if form == "record" {
            protocol_bounded_domain(&mut package, "decimal_range")
        } else {
            package["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .find(|node| {
                    node["node_tag"] == "bounded_domain" && node["semantic_form"] == "integer_range"
                })
                .expect("bounded integer type")["node_id"]
                .clone()
        };
        let body = match form {
            "option" | "sequence" => json!({"term": "aggregate", "members": [
                {"term": "reference", "target": leaf.clone()}
            ]}),
            "record" => json!({"term": "aggregate", "members": [
                {"term": "binding", "name": "amount", "value": {
                    "term": "reference", "target": leaf.clone()
                }}
            ]}),
            _ => unreachable!("listed stable key type"),
        };
        let dependencies = vec![leaf];
        let type_key = structural_key("composite_type", form, None, &body);
        let type_id = node_id(&type_key);
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id": type_id,
                "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "composite_type", "semantic_form": form,
                "semantic_type": type_id, "dependencies": dependencies,
                "occurrences": [{"role": "type", "ordinal": 0}],
                "body": body
            }));
        let binder = clause_parameter(&mut package, &format!("stable_key_{ordinal}"), "1");
        let binder_position = node_position_for_key(&package, &binder);
        package["semantic_graph"]["nodes"][binder_position]["semantic_type"] = type_id.clone();
        let channel = protocol_position(&package, "channel");
        package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"] =
            type_id.clone();
        package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"] = json!({
            "term": "aggregate", "members": [
                {"term": "binding", "name": "kind", "value": {
                    "term": "literal", "type": node_id(&family_key("a1a1")),
                    "value_kind": "text", "value": "fifo"
                }},
                {"term": "binding", "name": "binder", "value": {
                    "term": "reference", "target": binder
                }},
                {"term": "binding", "name": "key", "value": {
                    "term": "reference", "target": binder
                }}
            ]
        });
        settle(&mut package);
        let result = read(&package);
        assert!(
            matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
            "FIFO key with stable {form} leaves should admit: {result:?}"
        );
    }
}

/// Trace: FR-372-AC-2
#[trace("FR-372-AC-2", "FR-352-AC-50")]
#[test]
fn protocol_channel_admits_fifo_carried_quantity_key() {
    use filament_contract_model::exact_fixture;
    use filament_exact::{Integer, QuantityCarrier, RoundingMode};

    let interval = |lower: i64, upper: i64| {
        exact_fixture::interval(Integer::from(lower), Integer::from(upper)).unwrap()
    };
    let decimal = exact_fixture::decimal_type(
        Integer::from(-100_i64),
        Integer::from(100_i64),
        0,
        0,
        RoundingMode::NearestEven,
    )
    .unwrap();
    let rational = exact_fixture::rational_domain(interval(-10, 10), interval(1, 10)).unwrap();
    for (form, rounding, expected_carrier) in [
        (
            "integer_range",
            RoundingMode::Exact,
            QuantityCarrier::Integer {
                domain: interval(0, 1000),
                rounding: RoundingMode::Exact,
            },
        ),
        (
            "decimal_range",
            RoundingMode::NearestEven,
            QuantityCarrier::Decimal(decimal),
        ),
        (
            "rational_range",
            RoundingMode::Exact,
            QuantityCarrier::Rational(rational),
        ),
    ] {
        check_fifo_carried_quantity_key(form, rounding, &expected_carrier);
    }
}

fn check_fifo_carried_quantity_key(
    form: &str,
    rounding: filament_exact::RoundingMode,
    expected_carrier: &filament_exact::QuantityCarrier,
) {
    use filament_contract_model::{
        exact_fixture, ExactTypeProjectionBoundedError, ExactTypeProjectionErrorCode,
        SelectedExactDeclarationForm, SelectedExactDeclarationRow, SelectedExactIdentities,
        SelectedExactIdentity, SelectedSourceCollectionRow,
    };
    use filament_exact::{CollectionKind, CollectionType, PathSegment, UnitId, ValueType};

    let (mut package, _) = package_with_member_queue();
    let dimension_identity = "ix://test/families/dimension/Length";
    let unit_identity = "ix://test/families/unit/metre";
    let dimension = structural_id(
        "test/families",
        vec![
            json!("scalar_type"),
            json!("dimension"),
            json!(dimension_identity),
        ],
        0,
    );
    let unit = structural_id(
        "test/families",
        vec![json!("scalar_type"), json!("unit"), json!(unit_identity)],
        0,
    );
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([
            json!({
                "node_id": dimension,
                "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "scalar_type", "semantic_form": "dimension",
                "semantic_type": dimension, "dependencies": [],
                "occurrences": [{"role": "generated", "ordinal": 0}],
                "owner": {"kind": "model", "identity": "test/families", "node": dimension_identity},
                "body": {"term": "aggregate", "members": []}
            }),
            json!({
                "node_id": unit,
                "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "scalar_type", "semantic_form": "unit",
                "semantic_type": dimension, "dependencies": [dimension],
                "occurrences": [{"role": "generated", "ordinal": 0}],
                "owner": {"kind": "model", "identity": "test/families", "node": unit_identity},
                "body": {"term": "aggregate", "members": []}
            }),
        ]);
    let carrier = if form == "integer_range" {
        package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| {
                node["node_tag"] == "bounded_domain" && node["semantic_form"] == "integer_range"
            })
            .expect("integer carrier")["node_id"]
            .clone()
    } else {
        protocol_bounded_domain(&mut package, form)
    };
    let rounding = rounding.as_str();
    let text = node_id(&family_key("a1a1"));
    let quantity = structural_id(
        "test/families",
        vec![
            json!("scalar_type"),
            json!("carried_quantity"),
            json!(unit),
            json!(carrier),
            json!("rounding"),
            json!(text),
            json!(rounding),
        ],
        0,
    );
    let mut quantity_dependencies = vec![unit.clone(), carrier.clone()];
    quantity_dependencies.sort_by_key(checked_node_id);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": quantity,
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "scalar_type", "semantic_form": "carried_quantity",
            "semantic_type": quantity,
            "dependencies": quantity_dependencies,
            "occurrences": [{"role": "type", "ordinal": 0}],
            "body": {"term": "aggregate", "members": [
                {"term": "binding", "name": "unit", "value": {"term": "reference", "target": unit}},
                {"term": "binding", "name": "carrier", "value": {"term": "reference", "target": carrier}},
                {"term": "binding", "name": "rounding", "value": {
                    "term": "literal", "type": text, "value_kind": "text", "value": rounding
                }}
            ]}
        }));
    let binder = clause_parameter(&mut package, "quantity_key", "1");
    let binder_position = node_position_for_key(&package, &binder);
    package["semantic_graph"]["nodes"][binder_position]["semantic_type"] = quantity.clone();
    let channel = protocol_position(&package, "channel");
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"] =
        quantity;
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"] = json!({
        "term": "aggregate", "members": [
            {"term": "binding", "name": "kind", "value": {
                "term": "literal", "type": text, "value_kind": "text", "value": "fifo"
            }},
            {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
            {"term": "binding", "name": "key", "value": {"term": "reference", "target": binder}}
        ]
    });
    settle_after_structural_rekey(&mut package);
    let mut document = family_model_document();
    document["dimensions"] = json!([{
        "identity": dimension_identity, "name": "Length", "base": true, "terms": []
    }]);
    document["units"] = json!([{
        "identity": unit_identity, "name": "metre", "dimension": dimension_identity,
        "scale": "1", "offset": "0"
    }]);
    let evidence = evidence_with_document(&package, "test/families", &document);
    crate::support::checked_package::index_fixture_node_ids(&mut package);
    let result = crate::read_and_account(
        &canonical(&package),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    );
    let CheckedPackageV2ReadResult::Admitted(admitted) = result else {
        panic!("carried Quantity FIFO key over {form} should admit: {result:?}");
    };
    let graph = admitted.resolved_graph();
    let quantity = graph
        .nodes
        .iter()
        .find(|node| node.semantic_form.as_ref() == "carried_quantity")
        .unwrap();
    let parameter = graph
        .nodes
        .iter()
        .find(|node| {
            node.semantic_form.as_ref() == "parameter" && node.semantic_type == quantity.node_id
        })
        .unwrap();
    let unit_node = checked_node_id(&unit);
    let bounds = exact_fixture::bounds();
    let storage = exact_fixture::storage();
    let missing = admitted
        .project_exact_type_bounded(
            &quantity.node_id,
            &SelectedExactIdentities::empty(),
            &bounds,
            &storage,
        )
        .unwrap_err();
    assert!(matches!(
        missing,
        ExactTypeProjectionBoundedError::Refused(error)
            if error.code == ExactTypeProjectionErrorCode::UnavailableIdentityWitness
                && error.at.as_deref() == Some(&unit_node)
    ));
    let unit_id = UnitId::Declared(
        exact_fixture::node_key("test/families", vec![PathSegment::Text("metre".into())], 0)
            .unwrap(),
    );
    let unit_row = SelectedExactDeclarationRow::new(
        unit_node,
        "test/families",
        SelectedExactDeclarationForm::DeclaredUnit,
        unit_identity,
        SelectedExactIdentity::DeclaredUnit(unit_id.clone()),
    );
    let with_unit = |package| {
        SelectedExactIdentities::from_stage_rows_bounded(
            package,
            [unit_row.clone()],
            [],
            &bounds,
            &storage,
        )
        .unwrap()
    };
    let selected = with_unit(&admitted);
    for node in [quantity, parameter] {
        let projection = admitted
            .project_exact_type_bounded(&node.node_id, &selected, &bounds, &storage)
            .unwrap();
        let ValueType::CarriedQuantity(carried) = projection.value_type() else {
            panic!("declared carried quantity");
        };
        assert_eq!(projection.type_node(), &quantity.node_id);
        assert_eq!(carried.unit(), &unit_id, "{form}");
        assert_eq!(carried.carrier(), expected_carrier, "{form}");
    }
    let foreign = crate::read_and_account(
        &canonical(&package),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    );
    let CheckedPackageV2ReadResult::Admitted(foreign) = foreign else {
        panic!("independent package read should admit: {foreign:?}");
    };
    let refusal = foreign
        .project_exact_type_bounded(&quantity.node_id, &selected, &bounds, &storage)
        .unwrap_err();
    assert!(matches!(
        refusal,
        ExactTypeProjectionBoundedError::Refused(error)
            if error.code == ExactTypeProjectionErrorCode::ForeignNode
    ));

    // FSL represents `Quantity<m>` as a one-term compound unit; exponent 2
    // exercises a compound-unit quantity as a separate FIFO key.
    for (binder_name, exponent) in [("quantity_m_key", "1"), ("compound_quantity_key", "2")] {
        let mut compound_package = package.clone();
        let integer = compound_package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "integer")
            .expect("integer type")["node_id"]
            .clone();
        let compound_unit = structural_id(
            "test/families",
            vec![
                json!("scalar_type"),
                json!("compound_unit"),
                unit.clone(),
                json!(exponent),
            ],
            0,
        );
        let compound_body = json!({"term": "aggregate", "members": [
            {"term": "aggregate", "members": [
                {"term": "binding", "name": "unit", "value": {"term": "reference", "target": unit}},
                {"term": "binding", "name": "exponent", "value": {
                    "term": "literal", "type": integer, "value_kind": "integer", "value": exponent
                }}
            ]}
        ]});
        compound_package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "node_id": compound_unit,
                "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "scalar_type", "semantic_form": "compound_unit",
                "semantic_type": compound_unit, "dependencies": [unit],
                "occurrences": [{"role": "type", "ordinal": 0}],
                "body": compound_body
            }));
        let compound_binder = clause_parameter(&mut compound_package, binder_name, "1");
        let compound_binder_position = node_position_for_key(&compound_package, &compound_binder);
        compound_package["semantic_graph"]["nodes"][compound_binder_position]["semantic_type"] =
            compound_unit.clone();
        let channel = protocol_position(&compound_package, "channel");
        compound_package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]
            ["target"] = compound_unit;
        compound_package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"] = json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "kind", "value": {
                "term": "literal", "type": text, "value_kind": "text", "value": "fifo"
            }},
            {"term": "binding", "name": "binder", "value": {"term": "reference", "target": compound_binder}},
            {"term": "binding", "name": "key", "value": {"term": "reference", "target": compound_binder}}
        ]});
        settle_after_structural_rekey(&mut compound_package);
        let compound_evidence =
            evidence_with_document(&compound_package, "test/families", &document);
        crate::support::checked_package::index_fixture_node_ids(&mut compound_package);
        let compound_result = crate::read_and_account(
            &canonical(&compound_package),
            CheckedPackageReadLimits::bounded(),
            &compound_evidence,
        );
        assert!(
            matches!(compound_result, CheckedPackageV2ReadResult::Admitted(_)),
            "compound-unit Quantity FIFO key (exponent {exponent}) should admit: {compound_result:?}"
        );
    }

    let mut sequence_package = package.clone();
    let quantity_type = sequence_package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["node_tag"] == "scalar_type" && node["semantic_form"] == "carried_quantity"
        })
        .expect("quantity type")["node_id"]
        .clone();
    let sequence_body = json!({"term": "aggregate", "members": [
        {"term": "reference", "target": quantity_type}
    ]});
    let sequence_key = structural_key("composite_type", "sequence", None, &sequence_body);
    let sequence_type = node_id(&sequence_key);
    sequence_package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": sequence_type, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "composite_type", "semantic_form": "sequence",
            "semantic_type": sequence_type, "dependencies": [quantity_type],
            "occurrences": [{"role": "type", "ordinal": 0}], "body": sequence_body
        }));
    let sequence_binder = clause_parameter(&mut sequence_package, "sequence_quantity_key", "1");
    let sequence_binder_position = node_position_for_key(&sequence_package, &sequence_binder);
    sequence_package["semantic_graph"]["nodes"][sequence_binder_position]["semantic_type"] =
        sequence_type.clone();
    let channel = protocol_position(&sequence_package, "channel");
    sequence_package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]
        ["target"] = sequence_type;
    sequence_package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"] = json!({
        "term": "aggregate", "members": [
            {"term": "binding", "name": "kind", "value": {
                "term": "literal", "type": text, "value_kind": "text", "value": "fifo"
            }},
            {"term": "binding", "name": "binder", "value": {"term": "reference", "target": sequence_binder}},
            {"term": "binding", "name": "key", "value": {"term": "reference", "target": sequence_binder}}
        ]
    });
    settle_after_structural_rekey(&mut sequence_package);
    let sequence_evidence = evidence_with_document(&sequence_package, "test/families", &document);
    crate::support::checked_package::index_fixture_node_ids(&mut sequence_package);
    let sequence_result = crate::read_and_account(
        &canonical(&sequence_package),
        CheckedPackageReadLimits::bounded(),
        &sequence_evidence,
    );
    let CheckedPackageV2ReadResult::Admitted(admitted) = sequence_result else {
        panic!("Sequence<Quantity> FIFO key should admit: {sequence_result:?}");
    };
    let graph = admitted.resolved_graph();
    let element = &graph
        .nodes
        .iter()
        .find(|node| node.semantic_form.as_ref() == "carried_quantity")
        .unwrap()
        .node_id;
    let sequence = &graph
        .nodes
        .iter()
        .find(|node| {
            node.semantic_form.as_ref() == "sequence"
                && node.dependencies.as_slice() == std::slice::from_ref(element)
        })
        .unwrap()
        .node_id;
    let selected = with_unit(&admitted);
    let carried = admitted
        .project_exact_type_bounded(element, &selected, &bounds, &storage)
        .unwrap();
    let expected = exact_fixture::collection(CollectionType::new(
        CollectionKind::Sequence,
        exact_fixture::copy_value(carried.value_type()),
        None,
    ));
    let selected = selected
        .with_source_collection_rows_bounded(
            &admitted,
            [SelectedSourceCollectionRow {
                structural_node: sequence.clone(),
                base_node: sequence.clone(),
                key_node: None,
                element_node: element.clone(),
                value_type: exact_fixture::copy_value(&expected).into(),
            }],
            &bounds,
            &storage,
        )
        .unwrap();
    let projected = admitted
        .project_exact_type_bounded(sequence, &selected, &bounds, &storage)
        .unwrap();
    assert_eq!(projected.value_type(), &expected);
}

/// A FIFO channel keyed by a type built over a model-owned unit node
/// (`Quantity<m>`, FR-322 "Derived type forms"), a `bytes` / `json_object`
/// scalar and an optional `float64` leaf. `shape` selects the key type.
fn fifo_unit_key_result(shape: &str) -> CheckedPackageV2ReadResult {
    let (mut package, _) = package_with_member_queue();
    let dimension_identity = "ix://test/families/dimension/Length";
    let unit_identity = "ix://test/families/unit/metre";
    let dimension = structural_id(
        "test/families",
        vec![
            json!("scalar_type"),
            json!("dimension"),
            json!(dimension_identity),
        ],
        0,
    );
    let unit = structural_id(
        "test/families",
        vec![json!("scalar_type"), json!("unit"), json!(unit_identity)],
        0,
    );
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    nodes.extend([
        json!({
            "node_id": dimension,
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "scalar_type", "semantic_form": "dimension",
            "semantic_type": dimension, "dependencies": [],
            "occurrences": [{"role": "generated", "ordinal": 0}],
            "owner": {"kind": "model", "identity": "test/families", "node": dimension_identity},
            "body": {"term": "aggregate", "members": []}
        }),
        json!({
            "node_id": unit,
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "scalar_type", "semantic_form": "unit",
            "semantic_type": dimension, "dependencies": [dimension],
            "occurrences": [{"role": "generated", "ordinal": 0}],
            "owner": {"kind": "model", "identity": "test/families", "node": unit_identity},
            "body": {"term": "aggregate", "members": []}
        }),
    ]);
    let mut scalar = |form: &str| {
        let id = node_id(&format!("fixture/protocol-body/fifo/unit-key/{form}"));
        nodes.push(json!({
            "node_id": id,
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "scalar_type", "semantic_form": form,
            "semantic_type": id, "dependencies": [],
            "occurrences": [{"role": "type", "ordinal": 0}],
            "body": {"term": "aggregate", "members": []}
        }));
        id
    };
    let float64 = scalar("float64");
    let bytes = scalar("bytes");
    let json_object = scalar("json_object");
    let dimension_equivalence = (shape == "dimension_equivalence").then(|| {
        let source = fixture_source();
        let owner = json!({"kind": "source", "authority": source["authority"],
            "identity": source["identity"]});
        let mut ends = Vec::new();
        for name in ["Alpha", "Beta"] {
            let id = json!({"package": "test/families", "path": ["Measure", name], "ordinal": 0});
            nodes.push(json!({
                "node_id": id, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "scalar_type", "semantic_form": "dimension",
                "semantic_type": id, "dependencies": [],
                "declaration": {"qualified_name": ["Measure", name]},
                "occurrences": [{"role": "declaration", "ordinal": 0}],
                "owner": owner,
                "body": {"term": "dimension", "base": true, "terms": []}
            }));
            ends.push(id);
        }
        let id = json!({"package": "test/families",
            "path": ["scalar_type", "dimension_equivalence", ends[0], ends[1]], "ordinal": 0});
        nodes.push(json!({
            "node_id": id, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "scalar_type", "semantic_form": "dimension_equivalence",
            "semantic_type": id, "dependencies": ends,
            "occurrences": [{"role": "anchor", "ordinal": 0}],
            "owner": owner,
            "body": {"term": "dimension_equivalence", "dimension_node_ids": ends,
                "root_scale": {"numerator": "1", "denominator": "1"}}
        }));
        id
    });
    let mut composite = |form: &str, members: Value, dependencies: Vec<Value>| {
        let body = json!({"term": "aggregate", "members": members});
        let id = node_id(&structural_key("composite_type", form, None, &body));
        nodes.push(json!({
            "node_id": id,
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "composite_type", "semantic_form": form,
            "semantic_type": id, "dependencies": dependencies,
            "occurrences": [{"role": "type", "ordinal": 0}],
            "body": body
        }));
        id
    };
    let reference = |target: &Value| json!({"term": "reference", "target": target});
    let field = |name: &str, target: &Value| json!({"term": "binding", "name": name, "value": reference(target)});
    let key_type = match shape {
        "quantity" => unit.clone(),
        "option_quantity" => composite("option", json!([reference(&unit)]), vec![unit.clone()]),
        "sequence_quantity" => composite("sequence", json!([reference(&unit)]), vec![unit.clone()]),
        "bytes" => bytes,
        "json_object" => json_object,
        "sequence_option_quantity" => {
            let option = composite("option", json!([reference(&unit)]), vec![unit.clone()]);
            composite("sequence", json!([reference(&option)]), vec![option])
        }
        "record_quantity_float64" => composite(
            "record",
            json!([field("length", &unit), field("ratio", &float64)]),
            vec![unit.clone(), float64],
        ),
        "dimension" => dimension.clone(),
        "dimension_equivalence" => dimension_equivalence.expect("fixture node"),
        "tuple_quantity_float64" => composite(
            "tuple",
            json!([reference(&unit), reference(&float64)]),
            vec![unit.clone(), float64],
        ),
        "union_float64" => {
            let id = node_id("fixture/protocol-body/fifo/FloatShape");
            nodes.push(owned_structural_node(
                json!({
                    "node_id": id, "schema_version": "filament.checked-semantic-graph/v2",
                    "node_tag": "composite_type", "semantic_form": "union",
                    "semantic_type": id, "dependencies": [float64],
                    "occurrences": [{"role": "declaration", "ordinal": 0}],
                    "declaration": {"qualified_name": ["FloatShape"]},
                    "body": {"term": "aggregate", "members": [
                        {"term": "binding", "name": "Reading", "value": {
                            "term": "aggregate", "members": [reference(&float64)]
                        }},
                        {"term": "binding", "name": "Empty", "value": {
                            "term": "aggregate", "members": []
                        }}
                    ]}
                }),
                source_owner(&fixture_source()),
            ));
            id
        }
        "sequence_tuple_quantity_float64" => {
            let tuple = composite(
                "tuple",
                json!([reference(&unit), reference(&float64)]),
                vec![unit.clone(), float64],
            );
            composite("sequence", json!([reference(&tuple)]), vec![tuple])
        }
        "sequence_option_float64" => {
            let option = composite("option", json!([reference(&float64)]), vec![float64]);
            composite("sequence", json!([reference(&option)]), vec![option])
        }
        other => unreachable!("fixture key shape {other}"),
    };
    let text = node_id(&family_key("a1a1"));
    let binder = clause_parameter(&mut package, "unit_key", "1");
    let binder_position = node_position_for_key(&package, &binder);
    package["semantic_graph"]["nodes"][binder_position]["semantic_type"] = key_type.clone();
    let channel = protocol_position(&package, "channel");
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"] =
        key_type;
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"] = json!({
        "term": "aggregate", "members": [
            {"term": "binding", "name": "kind", "value": {
                "term": "literal", "type": text, "value_kind": "text", "value": "fifo"
            }},
            {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
            {"term": "binding", "name": "key", "value": {"term": "reference", "target": binder}}
        ]
    });
    settle_after_structural_rekey(&mut package);
    let mut document = family_model_document();
    document["dimensions"] = json!([{
        "identity": dimension_identity, "name": "Length", "base": true, "terms": []
    }]);
    document["units"] = json!([{
        "identity": unit_identity, "name": "metre", "dimension": dimension_identity,
        "scale": "1", "offset": "0"
    }]);
    let evidence = evidence_with_document(&package, "test/families", &document);
    crate::support::checked_package::index_fixture_node_ids(&mut package);
    crate::read_and_account(
        &canonical(&package),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    )
}

/// FR-726-AC-2 / FR-372-AC-2: `Quantity<m>` (the unit node), `Option<Quantity<m>>` and
/// `Sequence<Quantity<m>>` are FIFO-key-stable, as are `bytes` and
/// `json_object` (FR-726 Description).
#[trace("TC-1770", "FR-726-AC-2", "FR-372-AC-2")]
#[test]
fn protocol_channel_admits_fifo_unit_quantity_keys() {
    for shape in [
        "quantity",
        "option_quantity",
        "sequence_quantity",
        "sequence_option_quantity",
        "bytes",
        "json_object",
    ] {
        let result = fifo_unit_key_result(shape);
        assert!(
            matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
            "FIFO key {shape} should admit: {result:?}"
        );
    }
}

/// FR-726-AC-3 / FR-372-AC-3: a float leaf at any depth keeps a key out, and
/// a `dimension` or `dimension_equivalence` node is not a value type.
#[trace("TC-1770", "FR-726-AC-3", "FR-372-AC-3")]
#[test]
fn protocol_channel_fifo_refuses_float_leaves_and_non_value_types() {
    for shape in [
        "record_quantity_float64",
        "tuple_quantity_float64",
        "union_float64",
        "sequence_tuple_quantity_float64",
        "sequence_option_float64",
        "dimension",
        "dimension_equivalence",
    ] {
        let result = fifo_unit_key_result(shape);
        let CheckedPackageV2ReadResult::Refused(refusal) = &result else {
            panic!("FIFO key {shape} must refuse: {result:?}");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped, "{shape}");
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            "{shape}"
        );
        let path = refusal.loci[0].path.as_ref().expect("key path").to_string();
        assert!(
            path.ends_with("/body/arguments/3/value/members/2/value"),
            "{shape}: {path}"
        );
    }
}

/// Trace: FR-372-AC-2
#[trace("FR-372-AC-2")]
#[test]
fn protocol_channel_admits_fifo_model_owned_stable_value_forms() {
    for (ordinal, form, kind, meaning) in [
        (
            0,
            "record_value_type",
            "record",
            "filament.meaning.model.record-value-type/v1",
        ),
        (
            1,
            "variant_type",
            "variant",
            "filament.meaning.model.variant-type/v1",
        ),
    ] {
        let identity = format!("ix://test/families/FifoType{ordinal}");
        let id = structural_id(
            "test/families",
            vec![json!("model"), json!(form), json!(identity)],
            0,
        );
        let (mut package, _) = package_with_member_queue();
        let mut model_type = selected_interface_model_node();
        model_type["semantic_form"] = json!(form);
        model_type["node_id"] = id.clone();
        model_type["semantic_type"] = id.clone();
        model_type["owner"]["node"] = json!(identity);
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(model_type);
        let binder = clause_parameter(&mut package, &format!("model_key_{ordinal}"), "1");
        let binder_position = node_position_for_key(&package, &binder);
        package["semantic_graph"]["nodes"][binder_position]["semantic_type"] = id.clone();
        let channel = protocol_position(&package, "channel");
        package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"] = id;
        package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"] = json!({
            "term": "aggregate", "members": [
                {"term": "binding", "name": "kind", "value": {
                    "term": "literal", "type": node_id(&family_key("a1a1")),
                    "value_kind": "text", "value": "fifo"
                }},
                {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
                {"term": "binding", "name": "key", "value": {"term": "reference", "target": binder}}
            ]
        });
        settle(&mut package);

        let mut document = family_model_document();
        document["constructs"]
            .as_array_mut()
            .expect("constructs")
            .push(json!({
                "kind": {"module": "test/families", "name": kind},
                "construct": {"meaning": meaning}
            }));
        let mut declaration = json!({
            "identity": identity, "displayName": format!("FifoType{ordinal}"),
            "kind": {"module": "test/families", "name": kind},
            "roles": [], "extensions": [], "unknownPolicy": "reject"
        });
        match form {
            "value_type" => {
                declaration["scalar"] = json!("integer");
                declaration["constraints"] = json!([
                    {"keyword": "min", "operands": {"value": 0}},
                    {"keyword": "max", "operands": {"value": 99}}
                ]);
            }
            "record_value_type" => {
                declaration["supertypes"] = json!([]);
                declaration["fields"] = json!([]);
                declaration["operations"] = json!([]);
                declaration["constraints"] = json!([]);
            }
            "variant_type" => {
                declaration["variants"] = json!([
                    {"identity": format!("{identity}/First"), "name": "First"},
                    {"identity": format!("{identity}/Second"), "name": "Second"}
                ]);
            }
            _ => unreachable!("covered model value form"),
        }
        document["types"]
            .as_array_mut()
            .expect("types")
            .push(declaration);
        let evidence = evidence_with_document(&package, "test/families", &document);
        let result = crate::read_and_account(
            &canonical(&package),
            CheckedPackageReadLimits::bounded(),
            &evidence,
        );
        assert!(
            matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
            "FIFO key with model-owned {form} should admit: {result:?}"
        );
    }
}

/// One model-document declaration of a FIFO key fixture: its short name, its
/// FR-322 form and the document members that form carries.
struct ModelDecl {
    name: &'static str,
    form: &'static str,
    members: Value,
}

fn model_record(name: &'static str, fields: &[(&str, &str, bool)]) -> ModelDecl {
    let identity = format!("ix://test/families/{name}");
    let fields = fields
        .iter()
        .map(|(field, type_ref, many)| {
            let multiplicity = if *many {
                json!({"lower": 0, "upper": 3, "ordered": true, "unique": false})
            } else {
                json!({"lower": 1, "upper": 1, "ordered": false, "unique": true})
            };
            json!({
                "identity": format!("{identity}/{field}"), "name": field, "typeRef": type_ref,
                "presence": "required", "nullable": false, "defaultKind": "none",
                "multiplicity": multiplicity
            })
        })
        .collect::<Vec<_>>();
    ModelDecl {
        name,
        form: "record_value_type",
        members: json!({"supertypes": [], "fields": fields, "operations": [], "constraints": []}),
    }
}

/// A core `Option<inner>` value definition of the model document.
fn model_option(name: &'static str, inner: &str) -> ModelDecl {
    ModelDecl {
        name,
        form: "option",
        members: json!({"kind": "option", "inner": inner}),
    }
}

/// A core value definition (`map`, `option`) of the model document.
fn model_definition(name: &'static str, members: Value) -> ModelDecl {
    ModelDecl {
        name,
        form: "option",
        members,
    }
}

/// A model value type over `scalar`, which FR-322 step 4 maps to a member
/// type only for an integer, rational or string scalar.
fn model_value(name: &'static str, scalar: &str) -> ModelDecl {
    ModelDecl {
        name,
        form: "value",
        members: json!({
            "roles": [], "extensions": [], "unknownPolicy": "reject",
            "scalar": scalar, "constraints": []
        }),
    }
}

/// `model_record` with declared `supertypes`.
fn model_record_over(
    name: &'static str,
    supertypes: &[&str],
    fields: &[(&str, &str, bool)],
) -> ModelDecl {
    let mut record = model_record(name, fields);
    record.members["supertypes"] = json!(supertypes);
    record
}

const MAP_OF_FLOAT: &str = r#"{"kind":"map","keys":"ix://filament/native/String","values":"ix://filament/native/Float64","bound":{"lower":0,"upper":3}}"#;

fn model_tuple(name: &'static str, positions: &[&str]) -> ModelDecl {
    let identity = format!("ix://test/families/{name}");
    let positions = positions
        .iter()
        .enumerate()
        .map(|(at, type_ref)| json!({"identity": format!("{identity}/p{at}"), "typeRef": type_ref}))
        .collect::<Vec<_>>();
    ModelDecl {
        name,
        form: "tuple_value_type",
        members: json!({"positions": positions}),
    }
}

fn model_variant(name: &'static str, payload: &str) -> ModelDecl {
    let identity = format!("ix://test/families/{name}");
    ModelDecl {
        name,
        form: "variant_type",
        members: json!({"variants": [
            {"identity": format!("{identity}/None"), "name": "None"},
            {"identity": format!("{identity}/Some"), "name": "Some", "payloadType": payload}
        ]}),
    }
}

/// A FIFO channel keyed by the model declaration `key` of `declarations`.
fn fifo_model_key_result(declarations: &[ModelDecl], key: &str) -> CheckedPackageV2ReadResult {
    let (package, evidence) = fifo_model_key_package(declarations, key);
    crate::read_and_account(
        &canonical(&package),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    )
}

fn fifo_model_key_package(
    declarations: &[ModelDecl],
    key: &str,
) -> (Value, CheckedPackageEvidence) {
    let (mut package, _) = package_with_member_queue();
    let mut document = family_model_document();
    let mut key_id = None;
    for declaration in declarations {
        if declaration.form == "value" {
            let mut entry = declaration.members.clone();
            entry["identity"] = json!(format!("ix://test/families/{}", declaration.name));
            entry["kind"] = json!({"module": "test/families", "name": "digit"});
            document["constructs"]
                .as_array_mut()
                .expect("constructs")
                .push(json!({
                    "kind": {"module": "test/families", "name": "digit"},
                    "construct": {"meaning": "filament.meaning.model.value-type/v1"}
                }));
            document["types"].as_array_mut().expect("types").push(entry);
            continue;
        }
        if declaration.form == "option" {
            let mut entry = declaration.members.clone();
            entry["identity"] = json!(format!("ix://test/families/{}", declaration.name));
            document["types"].as_array_mut().expect("types").push(entry);
            continue;
        }
        let (kind, meaning) = match declaration.form {
            "record_value_type" => ("record", "filament.meaning.model.record-value-type/v1"),
            "tuple_value_type" => ("tuple", "filament.meaning.model.tuple-value-type/v1"),
            _ => ("variant", "filament.meaning.model.variant-type/v1"),
        };
        let identity = format!("ix://test/families/{}", declaration.name);
        let id = structural_id(
            "test/families",
            vec![
                json!("model"),
                json!(declaration.form),
                json!(identity.clone()),
            ],
            0,
        );
        let mut node = selected_interface_model_node();
        node["semantic_form"] = json!(declaration.form);
        node["node_id"] = id.clone();
        node["semantic_type"] = id.clone();
        node["owner"]["node"] = json!(identity.clone());
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(node);
        document["constructs"]
            .as_array_mut()
            .expect("constructs")
            .push(json!({
                "kind": {"module": "test/families", "name": kind},
                "construct": {"meaning": meaning}
            }));
        let mut entry = json!({
            "identity": identity, "displayName": declaration.name,
            "kind": {"module": "test/families", "name": kind},
            "roles": [], "extensions": [], "unknownPolicy": "reject"
        });
        for (member, value) in declaration.members.as_object().expect("members") {
            entry[member] = value.clone();
        }
        document["types"].as_array_mut().expect("types").push(entry);
        if declaration.name == key {
            key_id = Some(id);
        }
    }
    let id = key_id.expect("key declaration");
    let binder = clause_parameter(&mut package, "model_record_key", "1");
    let binder_position = node_position_for_key(&package, &binder);
    package["semantic_graph"]["nodes"][binder_position]["semantic_type"] = id.clone();
    let channel = protocol_position(&package, "channel");
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"] = id;
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"] = json!({
        "term": "aggregate", "members": [
            {"term": "binding", "name": "kind", "value": {
                "term": "literal", "type": node_id(&family_key("a1a1")),
                "value_kind": "text", "value": "fifo"
            }},
            {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
            {"term": "binding", "name": "key", "value": {"term": "reference", "target": binder}}
        ]
    });
    settle(&mut package);
    let evidence = evidence_with_document(&package, "test/families", &document);
    (package, evidence)
}

const NATIVE_FLOAT64: &str = "ix://filament/native/Float64";
const NATIVE_FLOAT32: &str = "ix://filament/native/Float32";
const NATIVE_INT: &str = "ix://filament/native/Integer";
const NATIVE_BOOL: &str = "ix://filament/native/Boolean";

/// FR-726-AC-2: a model record, tuple or variant whose document-declared
/// leaves are FIFO-key-stable is admitted, also nested.
#[trace("TC-1770", "FR-726-AC-2", "FR-372-AC-2")]
#[test]
fn protocol_channel_admits_fifo_model_values_without_float_leaves() {
    let plain = || model_record("Plain", &[("count", NATIVE_INT, false)]);
    for (case, declarations, key) in [
        ("record", vec![plain()], "Plain"),
        (
            "record in record",
            vec![
                plain(),
                model_record("Outer", &[("inner", "ix://test/families/Plain", false)]),
            ],
            "Outer",
        ),
        (
            "sequence of record",
            vec![
                plain(),
                model_record("Series", &[("items", "ix://test/families/Plain", true)]),
            ],
            "Series",
        ),
        (
            "recursive record",
            vec![model_record(
                "Tree",
                &[
                    ("count", NATIVE_INT, false),
                    ("children", "ix://test/families/Tree", true),
                ],
            )],
            "Tree",
        ),
        (
            "record holding an Option of integer",
            vec![
                model_option("OptInt", NATIVE_INT),
                model_record("Outer", &[("count", "ix://test/families/OptInt", false)]),
            ],
            "Outer",
        ),
        (
            "alias of an integer",
            vec![
                model_definition("Count", json!({"kind": "alias", "target": NATIVE_INT})),
                model_record("Outer", &[("count", "ix://test/families/Count", false)]),
            ],
            "Outer",
        ),
        (
            "boolean value type member",
            vec![
                model_value("Flag", "boolean"),
                model_record("Outer", &[("flag", "ix://test/families/Flag", false)]),
            ],
            "Outer",
        ),
        (
            "uuid value type member",
            vec![
                model_value("Ident", "uuid"),
                model_record("Outer", &[("id", "ix://test/families/Ident", false)]),
            ],
            "Outer",
        ),
        (
            "decimal value type member",
            vec![
                model_value("Money", "decimal"),
                model_record("Outer", &[("amount", "ix://test/families/Money", false)]),
            ],
            "Outer",
        ),
        (
            "option over a decimal value type",
            vec![
                model_value("Money", "decimal"),
                model_option("OptMoney", "ix://test/families/Money"),
                model_record("Outer", &[("amount", "ix://test/families/OptMoney", false)]),
            ],
            "Outer",
        ),
        (
            "native decimal, rational and text members",
            vec![model_record(
                "Outer",
                &[
                    ("decimal", "ix://filament/native/Decimal", false),
                    ("rational", "ix://filament/native/Rational", false),
                    ("text", "ix://filament/native/Text", false),
                ],
            )],
            "Outer",
        ),
        (
            "map of integers",
            vec![
                {
                    let mut map: Value = serde_json::from_str(MAP_OF_FLOAT).expect("map");
                    map["identity"] = json!("ix://test/families/IntMap");
                    map["values"] = json!(NATIVE_INT);
                    model_definition("IntMap", map)
                },
                model_record("Outer", &[("map", "ix://test/families/IntMap", false)]),
            ],
            "Outer",
        ),
        (
            "record holding a tuple",
            vec![
                model_tuple("Pair", &[NATIVE_BOOL, NATIVE_INT]),
                model_record("Outer", &[("pair", "ix://test/families/Pair", false)]),
            ],
            "Outer",
        ),
        (
            "variant payload record",
            vec![plain(), model_variant("Maybe", "ix://test/families/Plain")],
            "Maybe",
        ),
    ] {
        let result = fifo_model_key_result(&declarations, key);
        assert!(
            matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
            "{case} should admit: {result:?}"
        );
    }
}

/// FR-726-AC-3: a float32 or float64 leaf declared in the model document
/// refuses the key, however deep the record, tuple or variant holds it.
#[trace("TC-1770", "FR-726-AC-3", "FR-372-AC-3")]
#[test]
fn protocol_channel_fifo_refuses_model_values_with_float_leaves() {
    let reading = || model_record("Reading", &[("value", NATIVE_FLOAT64, false)]);
    for (case, declarations, key) in [
        ("record float64", vec![reading()], "Reading"),
        (
            "record float32",
            vec![model_record("Reading", &[("value", NATIVE_FLOAT32, false)])],
            "Reading",
        ),
        (
            "record in record",
            vec![
                reading(),
                model_record("Outer", &[("inner", "ix://test/families/Reading", false)]),
            ],
            "Outer",
        ),
        (
            "sequence of record",
            vec![
                reading(),
                model_record("Series", &[("items", "ix://test/families/Reading", true)]),
            ],
            "Series",
        ),
        (
            "sequence of float",
            vec![model_record("Series", &[("items", NATIVE_FLOAT64, true)])],
            "Series",
        ),
        (
            "record holding an Option of float",
            vec![
                model_option("OptFloat", NATIVE_FLOAT64),
                model_record(
                    "Outer",
                    &[("reading", "ix://test/families/OptFloat", false)],
                ),
            ],
            "Outer",
        ),
        (
            "record holding a tuple with a float position",
            vec![
                model_tuple("Pair", &[NATIVE_BOOL, NATIVE_FLOAT64]),
                model_record("Outer", &[("pair", "ix://test/families/Pair", false)]),
            ],
            "Outer",
        ),
        (
            "variant payload tuple with a float position",
            vec![
                model_tuple("Pair", &[NATIVE_BOOL, "ix://test/families/Reading"]),
                reading(),
                model_variant("Maybe", "ix://test/families/Pair"),
            ],
            "Maybe",
        ),
        (
            "variant payload",
            vec![model_variant("Maybe", NATIVE_FLOAT64)],
            "Maybe",
        ),
        (
            "variant payload record",
            vec![
                reading(),
                model_variant("Maybe", "ix://test/families/Reading"),
            ],
            "Maybe",
        ),
        (
            "record holding a float variant",
            vec![
                model_variant("Maybe", NATIVE_FLOAT64),
                model_record("Outer", &[("maybe", "ix://test/families/Maybe", false)]),
            ],
            "Outer",
        ),
    ] {
        let result = fifo_model_key_result(&declarations, key);
        let CheckedPackageV2ReadResult::Refused(refusal) = &result else {
            panic!("{case} must refuse: {result:?}");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::IllTyped,
            "{case}: {refusal:?}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            "{case}"
        );
        let path = refusal.loci[0].path.as_ref().expect("key path").to_string();
        assert!(
            path.ends_with("/body/arguments/3/value/members/2/value"),
            "{case}: {path}"
        );
    }
}

/// FR-726-AC-3: a model-owned key whose document declares a float leaf the
/// FR-322 step-4 member types do not show (a map key or value, a value type
/// over a float scalar, an option over either, an alias), a float on a
/// supertype at any distance, or a clock leaf, is refused.
#[trace("TC-1770", "FR-726-AC-3", "FR-372-AC-3")]
#[test]
fn protocol_channel_fifo_refuses_model_members_it_cannot_prove_stable() {
    let reading = || model_record("Reading", &[("value", NATIVE_FLOAT64, false)]);
    let fmap = || {
        let mut map: Value = serde_json::from_str(MAP_OF_FLOAT).expect("map definition");
        map["identity"] = json!("ix://test/families/FMap");
        model_definition("FMap", map)
    };
    for (case, declarations, key) in [
        (
            "inherited float field",
            vec![
                reading(),
                model_record_over(
                    "Derived",
                    &["ix://test/families/Reading"],
                    &[("count", NATIVE_INT, false)],
                ),
            ],
            "Derived",
        ),
        (
            "float two supertypes up",
            vec![
                reading(),
                model_record_over("Middle", &["ix://test/families/Reading"], &[]),
                model_record_over("Derived", &["ix://test/families/Middle"], &[]),
            ],
            "Derived",
        ),
        (
            "alias of a float",
            vec![
                model_definition("Score", json!({"kind": "alias", "target": NATIVE_FLOAT64})),
                model_record("Outer", &[("score", "ix://test/families/Score", false)]),
            ],
            "Outer",
        ),
        (
            "map with float keys",
            vec![
                {
                    let mut map: Value = serde_json::from_str(MAP_OF_FLOAT).expect("map");
                    map["identity"] = json!("ix://test/families/FloatKeys");
                    map["keys"] = json!(NATIVE_FLOAT32);
                    map["values"] = json!(NATIVE_INT);
                    model_definition("FloatKeys", map)
                },
                model_record("Outer", &[("map", "ix://test/families/FloatKeys", false)]),
            ],
            "Outer",
        ),
        (
            "map member",
            vec![
                fmap(),
                model_record("Outer", &[("map", "ix://test/families/FMap", false)]),
            ],
            "Outer",
        ),
        (
            "option over a map member",
            vec![
                fmap(),
                model_option("OptMap", "ix://test/families/FMap"),
                model_record("Outer", &[("map", "ix://test/families/OptMap", false)]),
            ],
            "Outer",
        ),
        (
            "float scalar value type",
            vec![
                model_value("Temperature", "float64"),
                model_record(
                    "Outer",
                    &[("reading", "ix://test/families/Temperature", false)],
                ),
            ],
            "Outer",
        ),
        (
            "option over a float scalar value type",
            vec![
                model_value("Temperature", "float32"),
                model_option("OptTemperature", "ix://test/families/Temperature"),
                model_record(
                    "Outer",
                    &[("reading", "ix://test/families/OptTemperature", false)],
                ),
            ],
            "Outer",
        ),
        (
            "clock member",
            vec![model_record(
                "Outer",
                &[("clock", "ix://filament/native/Clock", false)],
            )],
            "Outer",
        ),
        (
            "tuple key with a float position",
            vec![model_tuple("Pair", &[NATIVE_BOOL, NATIVE_FLOAT64])],
            "Pair",
        ),
    ] {
        let result = fifo_model_key_result(&declarations, key);
        let CheckedPackageV2ReadResult::Refused(refusal) = &result else {
            panic!("{case} must refuse: {result:?}");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::IllTyped,
            "{case}: {refusal:?}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            "{case}"
        );
        let path = refusal.loci[0].path.as_ref().expect("key path").to_string();
        assert!(
            path.ends_with("/body/arguments/3/value/members/2/value"),
            "{case}: {path}"
        );
    }
}

/// FR-726-AC-2: a stable inherited field, and a tuple, are admitted as keys
/// (FR-465 reader step 2 admits `tuple_value_type` as `carries`).
#[trace("TC-1770", "FR-726-AC-2", "FR-372-AC-2")]
#[test]
fn protocol_channel_admits_fifo_inherited_and_tuple_model_keys() {
    for (case, declarations, key) in [
        (
            "stable inherited field",
            vec![
                model_record("Base", &[("count", NATIVE_INT, false)]),
                model_record_over("Derived", &["ix://test/families/Base"], &[]),
            ],
            "Derived",
        ),
        (
            "tuple key",
            vec![model_tuple("Pair", &[NATIVE_BOOL, NATIVE_INT])],
            "Pair",
        ),
    ] {
        let result = fifo_model_key_result(&declarations, key);
        assert!(
            matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
            "{case} should admit: {result:?}"
        );
    }
}

/// The model-document walk is charged to the read context. The same document
/// keyed `fifo` (the walk runs) costs more to read than declared `unordered`
/// (it does not), and the difference grows with the chain the walk follows.
/// Trace: FR-372-AC-2
#[trace("FR-372-AC-2")]
#[test]
fn protocol_channel_admits_fifo_model_value_type_with_bounded_integer() {
    let (mut package, _) = package_with_member_queue();
    let bounded = protocol_bounded_domain(&mut package, "integer_range");
    let binder = clause_parameter(&mut package, "model_integer_key", "1");
    let binder_position = node_position_for_key(&package, &binder);
    package["semantic_graph"]["nodes"][binder_position]["semantic_type"] = bounded.clone();
    let channel = protocol_position(&package, "channel");
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"] =
        bounded;
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"] = json!({
        "term": "aggregate", "members": [
            {"term": "binding", "name": "kind", "value": {
                "term": "literal", "type": node_id(&family_key("a1a1")),
                "value_kind": "text", "value": "fifo"
            }},
            {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
            {"term": "binding", "name": "key", "value": {"term": "reference", "target": binder}}
        ]
    });
    settle(&mut package);
    let mut document = family_model_document();
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": "test/families", "name": "value_type"},
            "construct": {"meaning": "filament.meaning.model.value-type/v1"}
        }));
    document["types"]
        .as_array_mut()
        .expect("types")
        .push(json!({
            "identity": "ix://test/families/Count", "displayName": "Count",
            "kind": {"module": "test/families", "name": "value_type"},
            "roles": [], "extensions": [], "unknownPolicy": "reject",
            "scalar": "integer", "constraints": [
                {"keyword": "min", "operands": {"value": "0"}},
                {"keyword": "max", "operands": {"value": "99"}}
            ]
        }));
    let evidence = evidence_with_document(&package, "test/families", &document);
    let result = crate::read_and_account(
        &canonical(&package),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    );
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "FIFO model value type with bounded integer leaves should admit: {result:?}"
    );
}

/// Trace: FR-372-AC-3
#[trace("FR-372-AC-3")]
#[test]
fn protocol_channel_fifo_refuses_float_key() {
    let (mut package, _) = package_with_member_queue();
    let channel = protocol_position(&package, "channel");
    let body = json!({"term": "aggregate", "members": []});
    let digest = "fixture/protocol-body/structural_key/8028".to_owned();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": node_id(&digest),
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "scalar_type", "semantic_form": "float32",
            "semantic_type": node_id(&digest), "dependencies": [],
            "occurrences": [{"role": "generated", "ordinal": 0}],
            "body": body,
        }));
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"]["members"] = json!([
        {"term": "binding", "name": "kind", "value": {
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": "fifo"}},
        {"term": "binding", "name": "binder", "value": {
            "term": "reference", "target": node_id(&family_key("p-close"))}},
        {"term": "binding", "name": "key", "value": {
            "term": "literal", "type": node_id(&digest),
            "value_kind": "float32_bits", "value": "3f800000"}},
    ]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][channel]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!("/semantic_graph/nodes/{channel}/body/arguments/3/value/members/2/value"),
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            &key,
        )
    );

    let float_domain = protocol_bounded_domain(&mut package, "float_rounding");
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"] =
        float_domain.clone();
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"]["members"] = json!([{"term": "binding", "name": "kind", "value": {
        "term": "literal", "type": node_id(&family_key("a1a1")),
        "value_kind": "text", "value": "unordered"
    }}]);
    package["semantic_graph"]["nodes"][channel]["dependencies"] = json!([float_domain]);
    settle(&mut package);
    let unordered_result = read(&package);
    assert!(
        matches!(unordered_result, CheckedPackageV2ReadResult::Admitted(_)),
        "an unordered channel admits the float carries type: {unordered_result:?}"
    );
}

/// Trace: FR-372-AC-3
#[trace("FR-372-AC-3")]
#[test]
fn protocol_channel_fifo_refuses_float_keys_in_nested_types() {
    for (ordinal, form) in [
        "float64",
        "float_rounding",
        "option_float32",
        "record_float64",
    ]
    .into_iter()
    .enumerate()
    {
        let (mut package, _) = package_with_member_queue();
        let key_type = if form == "float_rounding" {
            protocol_bounded_domain(&mut package, "float_rounding")
        } else {
            let float_form = if form == "option_float32" {
                "float32"
            } else if form == "record_float64" {
                "float64"
            } else {
                form
            };
            let float_key = format!("fixture/protocol-body/fifo/{form}/scalar");
            let float_id = node_id(&float_key);
            package["semantic_graph"]["nodes"]
                .as_array_mut()
                .expect("nodes")
                .push(json!({
                    "node_id": float_id,
                    "schema_version": "filament.checked-semantic-graph/v2",
                    "node_tag": "scalar_type", "semantic_form": float_form,
                    "semantic_type": float_id, "dependencies": [],
                    "occurrences": [{"role": "type", "ordinal": 0}],
                    "body": {"term": "aggregate", "members": []}
                }));
            if form == "option_float32" || form == "record_float64" {
                let composite = if form == "option_float32" {
                    "option"
                } else {
                    "record"
                };
                let body = if composite == "option" {
                    json!({"term": "aggregate", "members": [
                        {"term": "reference", "target": float_id}
                    ]})
                } else {
                    json!({"term": "aggregate", "members": [
                        {"term": "binding", "name": "value", "value": {
                            "term": "reference", "target": float_id
                        }}
                    ]})
                };
                let composite_key = structural_key("composite_type", composite, None, &body);
                let composite_id = node_id(&composite_key);
                package["semantic_graph"]["nodes"]
                    .as_array_mut()
                    .expect("nodes")
                    .push(json!({
                        "node_id": composite_id,
                        "schema_version": "filament.checked-semantic-graph/v2",
                        "node_tag": "composite_type", "semantic_form": composite,
                        "semantic_type": composite_id, "dependencies": [float_id],
                        "occurrences": [{"role": "type", "ordinal": 0}],
                        "body": body
                    }));
                composite_id
            } else {
                float_id
            }
        };
        let binder = clause_parameter(&mut package, &format!("float_key_{ordinal}"), "1");
        let binder_position = node_position_for_key(&package, &binder);
        package["semantic_graph"]["nodes"][binder_position]["semantic_type"] = key_type.clone();
        let channel = protocol_position(&package, "channel");
        package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"] =
            key_type;
        package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"] = json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "kind", "value": {
                "term": "literal", "type": node_id(&family_key("a1a1")),
                "value_kind": "text", "value": "fifo"
            }},
            {"term": "binding", "name": "binder", "value": {
                "term": "reference", "target": binder
            }},
            {"term": "binding", "name": "key", "value": {
                "term": "reference", "target": binder
            }}
        ]});
        settle(&mut package);
        let key = package["semantic_graph"]["nodes"][channel]["node_id"].clone();
        assert_eq!(
            read(&package),
            refusal_at_id(
                CheckedPackageRefusalCode::IllTyped,
                &format!("/semantic_graph/nodes/{channel}/body/arguments/3/value/members/2/value"),
                Some(CheckedPackageRefusalCause::OperatorIneligible),
                &key,
            ),
            "FIFO key with {form} must be excluded"
        );
    }
}

/// Trace: FR-372-AC-3
#[trace("FR-372-AC-3")]
#[test]
fn protocol_channel_fifo_refuses_an_event_type_leaf() {
    let (mut package, _) = package_with_member_queue();
    let event_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_tag"] == "model" && node["semantic_form"] == "namespace")
        .expect("anonymous model node to turn into the event declaration");
    let event_key = "qualified:Example/Deposited";
    let event_id = node_id(event_key);
    rename_node(&mut package, &family_key("1010"), event_key);
    let source = package["lock"]["sources"][0].clone();
    package["semantic_graph"]["nodes"][event_position]["semantic_form"] = json!("event_type");
    package["semantic_graph"]["nodes"][event_position]["semantic_type"] = event_id.clone();
    package["semantic_graph"]["nodes"][event_position]["dependencies"] = json!([]);
    package["semantic_graph"]["nodes"][event_position]["occurrences"] =
        json!([{"role": "declaration", "ordinal": 0}]);
    package["semantic_graph"]["nodes"][event_position]["declaration"] =
        json!({"qualified_name": ["Example", "Deposited"]});
    package["semantic_graph"]["nodes"][event_position]["owner"] = source_owner(&source);
    let body = json!({"term": "aggregate", "members": [
        {"term": "binding", "name": "event", "value": {"term": "reference", "target": event_id}}
    ]});
    let record_key = structural_key("composite_type", "record", None, &body);
    let record_id = node_id(&record_key);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": record_id,
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "composite_type", "semantic_form": "record",
            "semantic_type": record_id, "dependencies": [event_id],
            "occurrences": [{"role": "type", "ordinal": 0}], "body": body
        }));
    let binder = clause_parameter(&mut package, "event_key", "1");
    let binder_position = node_position_for_key(&package, &binder);
    package["semantic_graph"]["nodes"][binder_position]["semantic_type"] = record_id.clone();
    let channel = protocol_position(&package, "channel");
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][2]["value"]["target"] =
        record_id;
    package["semantic_graph"]["nodes"][channel]["body"]["arguments"][3]["value"] = json!({
        "term": "aggregate", "members": [
            {"term": "binding", "name": "kind", "value": {
                "term": "literal", "type": node_id(&family_key("a1a1")),
                "value_kind": "text", "value": "fifo"
            }},
            {"term": "binding", "name": "binder", "value": {"term": "reference", "target": binder}},
            {"term": "binding", "name": "key", "value": {"term": "reference", "target": binder}}
        ]
    });
    settle(&mut package);
    let channel_key = package["semantic_graph"]["nodes"][channel]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!("/semantic_graph/nodes/{channel}/body/arguments/3/value/members/2/value"),
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            &channel_key,
        )
    );
}

/// Trace: FR-038-AC-281, FR-038-AC-284
#[trace("TC-947")]
#[test]
fn protocol_role_checks_model_form_at_target() {
    let (mut package, position) = package_with_member_role();
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    let wrong = node_id(&family_key("a4a4"));
    package["semantic_graph"]["nodes"][position]["body"]["arguments"][0]["value"]["target"] = wrong;
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{position}/body/arguments/0/value/target"),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key,
        )
    );
}

/// Trace: FR-038-AC-282, FR-038-AC-283, FR-038-AC-286
#[trace("TC-947", "FR-038-AC-283")]
#[test]
fn protocol_whole_model_role_admits_selected_text_without_model_dependency() {
    let (mut package, role) = whole_model_role("test/families");
    assert_eq!(
        package["semantic_graph"]["nodes"][role]["dependencies"],
        json!([])
    );
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let first_key = package["semantic_graph"]["nodes"][role]["node_id"].clone();
    select_model(&mut package, "test/other");
    refresh_identity(&mut package);
    assert_eq!(
        package["semantic_graph"]["nodes"][role]["node_id"],
        first_key
    );
    let first_body = package["semantic_graph"]["nodes"][role]["body"].clone();
    package["semantic_graph"]["nodes"][role]["body"]["arguments"][0]["value"]["value"] =
        json!("test/other");
    settle(&mut package);
    assert_eq!(
        package["semantic_graph"]["nodes"][role]["node_id"],
        first_key
    );
    assert_ne!(package["semantic_graph"]["nodes"][role]["body"], first_body);
    assert_eq!(
        package["semantic_graph"]["nodes"][role]["dependencies"],
        json!([])
    );
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

/// Trace: FR-038-AC-282, FR-038-AC-286
#[trace("TC-947")]
#[test]
fn protocol_clause_admits_two_whole_model_roles_across_over_types() {
    for over in [family_key("a3a3"), family_key("a1a1")] {
        let (mut package, first) = whole_model_role("test/families");
        let mut over_parameter = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| {
                node["node_tag"] == "value"
                    && node["semantic_form"] == "parameter"
                    && node["body"]["members"][0]["value"]["value"] == "over"
            })
            .expect("over parameter")
            .clone();
        over_parameter["semantic_type"] = node_id(&over);
        let over_key = "fixture/protocol-body/structural_key/8149".to_owned();
        over_parameter["node_id"] = node_id(&over_key);
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(over_parameter);
        select_model(&mut package, "test/other");

        let mut second_body = package["semantic_graph"]["nodes"][first]["body"].clone();
        second_body["arguments"][0]["value"]["value"] = json!("test/other");
        let second_node = protocol_named_node(
            "role",
            &["Example", "OrderFlow", "role", "Other"],
            second_body,
            &[],
        );
        let second = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .len();
        let first_key = package["semantic_graph"]["nodes"][first]["node_id"].clone();
        let second_key = second_node["node_id"].clone();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(second_node);
        let mut role_keys = [first_key.clone(), second_key.clone()];
        role_keys.sort_by_key(checked_node_id);
        let clause = clause_position(&package);
        package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"] =
            json!({"term": "reference", "target": node_id(&over_key)});
        package["semantic_graph"]["nodes"][clause]["body"]["arguments"][3]["value"]["members"] =
            json!(role_keys
                .iter()
                .map(|key| json!({"term": "reference", "target": key}))
                .collect::<Vec<_>>());
        settle(&mut package);

        assert_ne!(first_key, second_key);
        assert_eq!(first_key, protocol_role_node()["node_id"]);
        assert_eq!(
            package["semantic_graph"]["nodes"][first]["dependencies"],
            json!([])
        );
        assert_eq!(
            package["semantic_graph"]["nodes"][second]["dependencies"],
            json!([])
        );
        assert!(
            matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
            "typed over parameter should admit: {:?}",
            read(&package)
        );

        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .retain(|node| {
                !(node["semantic_form"] == "model_root"
                    && node["owner"]["identity"] == "test/other")
            });
        settle(&mut package);
        let second = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["node_id"] == second_key)
            .expect("second role");
        let key = second_key.clone();
        assert_eq!(
            read(&package),
            refusal_at_id(
                CheckedPackageRefusalCode::MissingDeclaration,
                &format!("/semantic_graph/nodes/{second}"),
                Some(CheckedPackageRefusalCause::MissingSelection),
                &key,
            )
        );
    }
}

/// Trace: FR-038-AC-282, FR-038-AC-286
#[trace("TC-947")]
#[test]
fn protocol_whole_model_role_checks_selection_before_replication() {
    let (mut package, role) = package_with_replicated_role();
    package["semantic_graph"]["nodes"][role]["body"]["arguments"][0]["value"] = json!({
        "term": "literal", "type": node_id(&family_key("a1a1")),
        "value_kind": "text", "value": "test/missing",
    });
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][role]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::MissingDeclaration,
            &format!("/semantic_graph/nodes/{role}"),
            Some(CheckedPackageRefusalCause::MissingSelection),
            &key,
        )
    );

    package["semantic_graph"]["nodes"][role]["body"]["arguments"][0]["value"]["value"] =
        json!("test/families");
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][role]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidModelBinding,
            &format!("/semantic_graph/nodes/{role}"),
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            &key,
        )
    );
}

/// Trace: FR-038-AC-282, FR-038-AC-286
#[trace("TC-947")]
#[test]
fn protocol_role_model_rejects_non_reference_non_text_wire() {
    let (mut package, role) = package_with_member_role();
    package["semantic_graph"]["nodes"][role]["body"]["arguments"][0]["value"] = json!({
        "term": "literal", "type": node_id(&family_key("a3a3")),
        "value_kind": "integer", "value": "1"
    });
    settle(&mut package);
    assert_eq!(
        read(&package),
        refusal(
            CheckedPackageRefusalCode::MalformedWire,
            &format!("/semantic_graph/nodes/{role}"),
        )
    );
}

/// Trace: FR-038-AC-281, FR-038-AC-284, FR-038-AC-327
#[trace("TC-947")]
#[test]
fn protocol_role_dependency_join_precedes_wrong_model_form() {
    let (mut package, position) = package_with_member_role();
    package["semantic_graph"]["nodes"][position]["body"]["arguments"][0]["value"]["target"] =
        node_id(&family_key("a4a4"));
    settle(&mut package);
    package["semantic_graph"]["nodes"][position]["dependencies"] = json!([]);
    refresh_identity(&mut package);
    let key = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{position}/dependencies"),
            None,
            &key,
        )
    );
}

/// Trace: FR-038-AC-286
#[trace("TC-947")]
#[test]
fn protocol_role_max_precedes_wrong_replication_binder_type() {
    let (mut package, role) = package_with_member_role();
    let text = |value: &str| {
        json!({
            "term": "literal", "type": node_id(&family_key("a1a1")),
            "value_kind": "text", "value": value
        })
    };
    package["semantic_graph"]["nodes"][role]["body"]["arguments"][1]["value"]["members"] = json!([
        {"term": "binding", "name": "population", "value": text("orders")},
        {"term": "binding", "name": "max", "value": {
            "term": "literal", "type": node_id(&family_key("a3a3")),
            "value_kind": "integer", "value": "0"}},
        {"term": "binding", "name": "binder", "value": {
            "term": "reference", "target": node_id(&family_key("p-close"))}},
        {"term": "binding", "name": "lifetime", "value": text("workflow")},
    ]);
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][role]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!("/semantic_graph/nodes/{role}/body/arguments/1/value/members/1/value"),
            Some(CheckedPackageRefusalCause::TypeMismatch),
            &key,
        )
    );
}

/// Trace: FR-038-AC-286
#[trace("TC-947")]
#[test]
fn protocol_replicated_role_admits_positive_max_and_reference_binder() {
    let (package, _) = package_with_replicated_role();
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

/// Trace: FR-038-AC-286
#[trace("TC-947")]
#[test]
fn protocol_replicated_role_rejects_wrong_binder_type_after_positive_max() {
    let (mut package, role) = package_with_replicated_role();
    package["semantic_graph"]["nodes"][role]["body"]["arguments"][1]["value"]["members"][2]
        ["value"]["target"] = node_id(&family_key("p-close"));
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][role]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::IllTyped,
            &format!("/semantic_graph/nodes/{role}"),
            Some(CheckedPackageRefusalCause::TypeMismatch),
            &key,
        )
    );
}

/// Trace: FR-038-AC-285, FR-038-AC-286
#[trace("TC-947")]
#[test]
fn protocol_queue_rejects_foreign_clause_channel() {
    let (mut package, queue) = package_with_member_queue();
    let original_role = protocol_position(&package, "role");
    let original_channel = protocol_position(&package, "channel");
    let original_root = protocol_position(&package, "control");
    let original_finish = protocol_position(&package, "obligation");
    let original_clause = clause_position(&package);

    let foreign_role = protocol_named_node(
        "role",
        &["Example", "Elsewhere", "role", "Worker"],
        package["semantic_graph"]["nodes"][original_role]["body"].clone(),
        &[],
    );
    let foreign_role_key = foreign_role["node_id"].clone();
    let mut foreign_channel_body =
        package["semantic_graph"]["nodes"][original_channel]["body"].clone();
    for ordinal in [0, 1] {
        foreign_channel_body["arguments"][ordinal]["value"]["target"] = foreign_role_key.clone();
    }
    let foreign_channel = protocol_named_node(
        "channel",
        &["Example", "Elsewhere", "channel", "Link"],
        foreign_channel_body,
        &[],
    );
    let foreign_channel_key = foreign_channel["node_id"].clone();
    let foreign_root = protocol_named_node(
        "control",
        &["Example", "Elsewhere", "run", "Main"],
        package["semantic_graph"]["nodes"][original_root]["body"].clone(),
        &[],
    );
    let foreign_root_key = foreign_root["node_id"].clone();
    let foreign_finish = protocol_named_node(
        "obligation",
        &["Example", "Elsewhere", "finish", "Closed"],
        package["semantic_graph"]["nodes"][original_finish]["body"].clone(),
        &[],
    );
    let foreign_finish_key = foreign_finish["node_id"].clone();
    let mut foreign_clause_body =
        package["semantic_graph"]["nodes"][original_clause]["body"].clone();
    for (ordinal, target) in [(3, foreign_role_key), (5, foreign_channel_key.clone())] {
        foreign_clause_body["arguments"][ordinal]["value"]["members"] =
            json!([{"term": "reference", "target": target}]);
    }
    foreign_clause_body["arguments"][6]["value"]["members"] = json!([]);
    foreign_clause_body["arguments"][11]["value"]["target"] = foreign_root_key;
    foreign_clause_body["arguments"][12]["value"]["target"] = foreign_finish_key;
    let foreign_clause = protocol_named_node(
        "protocol_clause",
        &["Example", "Elsewhere"],
        foreign_clause_body,
        &[],
    );
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([
            foreign_role,
            foreign_channel,
            foreign_root,
            foreign_finish,
            foreign_clause,
        ]);

    let mut second_queue = package["semantic_graph"]["nodes"][queue].clone();
    second_queue["body"]["arguments"][1]["value"]["members"][1]["value"]["value"] = json!("5");
    second_queue["node_id"] = node_id(&family_key("queue-original-placeholder"));
    let second_queue_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(second_queue);
    settle(&mut package);
    let second_queue_key =
        package["semantic_graph"]["nodes"][second_queue_position]["node_id"].clone();
    let original_queue_key = package["semantic_graph"]["nodes"][queue]["node_id"].clone();
    package["semantic_graph"]["nodes"][original_clause]["body"]["arguments"][6]["value"]
        ["members"] = json!([
        {"term": "reference", "target": original_queue_key},
        {"term": "reference", "target": second_queue_key}
    ]);
    package["semantic_graph"]["nodes"][original_clause]["body"]["arguments"][6]["value"]["members"]
        .as_array_mut()
        .expect("queues")
        .sort_by(|left, right| {
            checked_node_id(&left["target"]).cmp(&checked_node_id(&right["target"]))
        });
    package["semantic_graph"]["nodes"][queue]["body"]["arguments"][0]["value"]["target"] =
        foreign_channel_key;
    settle(&mut package);
    package["semantic_graph"]["nodes"][original_clause]["body"]["arguments"][6]["value"]["members"]
        .as_array_mut()
        .expect("queues")
        .sort_by(|left, right| {
            checked_node_id(&left["target"]).cmp(&checked_node_id(&right["target"]))
        });
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][queue]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{queue}"),
            None,
            &key,
        )
    );
}

/// Trace: FR-038-AC-285
#[trace("TC-048")]
#[test]
fn protocol_membership_refuses_unlisted_role_and_repeated_control_holder() {
    let (mut unlisted, role) = package_with_member_role();
    let clause = clause_position(&unlisted);
    unlisted["semantic_graph"]["nodes"][clause]["body"]["arguments"][3]["value"]["members"] =
        json!([]);
    settle(&mut unlisted);
    let key = unlisted["semantic_graph"]["nodes"][role]["node_id"].clone();
    assert_eq!(
        read(&unlisted),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{role}"),
            None,
            &key,
        )
    );

    let (mut repeated_listing, listed_role) = package_with_member_role();
    let clause = clause_position(&repeated_listing);
    let role_target = repeated_listing["semantic_graph"]["nodes"][listed_role]["node_id"].clone();
    repeated_listing["semantic_graph"]["nodes"][clause]["body"]["arguments"][3]["value"]
        ["members"] = json!([
        {"term": "reference", "target": role_target},
        {"term": "reference", "target": role_target}
    ]);
    settle(&mut repeated_listing);
    let key = repeated_listing["semantic_graph"]["nodes"][listed_role]["node_id"].clone();
    assert_eq!(
        read(&repeated_listing),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{listed_role}"),
            None,
            &key,
        )
    );

    let mut repeated = v2_all_families();
    let root = protocol_position(&repeated, "control");
    let child = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "Child"],
        repeated["semantic_graph"]["nodes"][root]["body"].clone(),
        &[],
    );
    let child_key = child["node_id"].clone();
    let child_position = repeated["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    repeated["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(child);
    let root_body = &mut repeated["semantic_graph"]["nodes"][root]["body"];
    root_body["operation"]["member"]["operator"] = json!("sequence");
    root_body["arguments"] = json!([{"term": "binding", "name": "children", "value": {
        "term": "aggregate", "members": [
            {"term": "reference", "target": child_key},
            {"term": "reference", "target": child_key}
        ]
    }}]);
    settle(&mut repeated);
    let key = repeated["semantic_graph"]["nodes"][child_position]["node_id"].clone();
    assert_eq!(
        read(&repeated),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{child_position}"),
            None,
            &key,
        )
    );
}

/// Trace: FR-038-AC-285
#[trace("TC-048")]
#[test]
fn protocol_membership_requires_exactly_one_queue_per_channel() {
    let (without_queue, _, channel) = package_with_member_channel();
    let key = without_queue["semantic_graph"]["nodes"][channel]["node_id"].clone();
    assert_eq!(
        read(&without_queue),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{channel}"),
            None,
            &key,
        )
    );

    let (mut two_queues, first) = package_with_member_queue();
    let mut second = two_queues["semantic_graph"]["nodes"][first].clone();
    second["body"]["arguments"][1]["value"]["members"][1]["value"]["value"] = json!("5");
    second["node_id"] = node_id(&family_key("queue-two-placeholder"));
    let second_position = two_queues["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    two_queues["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(second);
    settle(&mut two_queues);
    let second_key = two_queues["semantic_graph"]["nodes"][second_position]["node_id"].clone();
    let clause = clause_position(&two_queues);
    two_queues["semantic_graph"]["nodes"][clause]["body"]["arguments"][6]["value"]["members"]
        .as_array_mut()
        .expect("queue list")
        .push(json!({"term": "reference", "target": second_key}));
    two_queues["semantic_graph"]["nodes"][clause]["body"]["arguments"][6]["value"]["members"]
        .as_array_mut()
        .expect("queue list")
        .sort_by(|left, right| {
            checked_node_id(&left["target"]).cmp(&checked_node_id(&right["target"]))
        });
    settle(&mut two_queues);
    let channel = protocol_position(&two_queues, "channel");
    let key = two_queues["semantic_graph"]["nodes"][channel]["node_id"].clone();
    assert_eq!(
        read(&two_queues),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{channel}"),
            None,
            &key,
        )
    );
}

/// Trace: FR-038-AC-285
#[trace("TC-048")]
#[test]
fn await_anchor_reference_does_not_hold_an_unattached_control() {
    let (mut package, children) = protocol_holder_case("await");
    let event = children[0];
    let orphan = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "Detached"],
        package["semantic_graph"]["nodes"][event]["body"].clone(),
        &[],
    );
    let orphan_target = orphan["node_id"].clone();
    let orphan_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(orphan);
    let holder = holder_position(&package);
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][0]["value"]["members"][1]
        ["value"]["target"] = orphan_target;
    settle(&mut package);
    let key = package["semantic_graph"]["nodes"][orphan_position]["node_id"].clone();
    assert_eq!(
        read(&package),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{orphan_position}"),
            None,
            &key,
        )
    );
}

/// Trace: FR-038-AC-290
#[trace("TC-048")]
#[test]
fn repeat_body_without_necessary_step_refuses_after_local_checks() {
    let (mut package, children) = protocol_holder_case("repeat");
    let body = &mut package["semantic_graph"]["nodes"][children[0]]["body"];
    body["operation"]["member"]["operator"] = json!("check");
    body["arguments"] = json!([{
        "term": "binding", "name": "condition", "value": {
            "term": "literal", "type": node_id(&family_key("aaaa")),
            "value_kind": "boolean", "value": true
        }
    }]);
    settle(&mut package);
    let holder = holder_position(&package);
    let key = package["semantic_graph"]["nodes"][holder]["node_id"].clone();
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("repeat without progress must refuse");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::UnsupportedConstruct
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DeclarationForm)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{holder}"))
    );
    assert_eq!(
        refusal
            .locus
            .as_ref()
            .map(|id| serde_json::to_value(id).expect("locus")),
        Some(key)
    );
    assert!(matches!(
        refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::RepeatProgress { .. })
    ));
}

fn nested_repeat_case() -> (Value, usize, usize) {
    let (mut package, children) = protocol_holder_case("repeat");
    let nested = children[0];
    let body = package["semantic_graph"]["nodes"][nested]["body"].clone();
    let step = protocol_named_node(
        "control",
        &[
            "Example",
            "OrderFlow",
            "run",
            "Main",
            "Holder",
            "Left",
            "Body",
        ],
        body,
        &[],
    );
    let step_target = step["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(step);
    let outer = holder_position(&package);
    let mut nested_body = package["semantic_graph"]["nodes"][outer]["body"].clone();
    nested_body["arguments"][5]["value"]["target"] = step_target;
    nested_body["arguments"][6]["value"]["members"] = json!([]);
    nested_body["arguments"][2]["value"]["members"] = json!([]);
    package["semantic_graph"]["nodes"][nested]["body"] = nested_body;
    settle(&mut package);
    (package, outer, nested)
}

fn relocate_control(package: &mut Value, position: usize, path: &[&str]) {
    let stale = package["semantic_graph"]["nodes"][position]["node_id"]["path"][0]
        .as_str()
        .expect("old key")
        .to_owned();
    let body = package["semantic_graph"]["nodes"][position]["body"].clone();
    let fresh = protocol_named_node("control", path, body, &[]);
    let digest = fresh["node_id"]["path"][0].as_str().expect("new key");
    rename_node(package, &stale, digest);
    package["semantic_graph"]["nodes"][position]["declaration"] = fresh["declaration"].clone();
}

fn boolean_expression(package: &mut Value, identity: &str, operands: &[Value]) -> Value {
    let mut expression = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == "expression" && node["semantic_form"] == "reference")
        .expect("reference expression")
        .clone();
    let form = if operands.len() == 1 {
        "unary"
    } else {
        "binary"
    };
    expression["semantic_form"] = json!(form);
    expression["body"] = json!({
        "term": "application", "operator": form,
        "operation": {"identity": identity, "laws": [], "mode": null, "member": null, "leaves": []},
        "result_type": node_id(&family_key("aaaa")),
        "arguments": operands.iter().map(|target| json!({"term": "reference", "target": target})).collect::<Vec<_>>()
    });
    expression["node_id"] = node_id(&format!(
        "fixture/protocol-body/boolean-expression/{}",
        package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .len()
    ));
    let mut dependencies = operands.to_vec();
    dependencies.sort_by_key(checked_node_id);
    dependencies.dedup();
    expression["dependencies"] = json!(dependencies);
    let target = expression["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(expression);
    target
}

fn boolean_atoms(package: &mut Value) -> (Value, Value) {
    let template = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["node_tag"] == "value"
                && node["semantic_form"] == "literal"
                && node["semantic_type"] == node_id(&family_key("aaaa"))
        })
        .expect("Boolean value literal")
        .clone();
    let mut targets = Vec::new();
    for label in ["8834", "8835"] {
        let mut atom = template.clone();
        atom["node_id"] = node_id(&format!("fixture/protocol-body/structural_key/{label}"));
        // An expression with a nonlogical aggregate body is an opaque atom;
        // a value/literal is a constant and cannot host this body.
        atom["node_tag"] = json!("expression");
        atom["semantic_form"] = json!("binary");
        atom["dependencies"] = json!([]);
        atom["body"] = json!({"term":"aggregate", "members":[template["body"].clone()]});
        targets.push(atom["node_id"].clone());
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(atom);
    }
    (targets.remove(0), targets.remove(0))
}

/// Trace: FR-038-AC-344, FR-038-AC-345, FR-038-AC-346, FR-038-AC-351, FR-038-AC-355
#[trace(
    "TC-048",
    "FR-038-AC-344",
    "FR-038-AC-345",
    "FR-038-AC-346",
    "FR-038-AC-351",
    "FR-038-AC-355"
)]
#[test]
fn nested_repeat_guard_and_maximum_determine_outer_progress() {
    let (package, outer, nested) = nested_repeat_case();
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:#?}",
        read(&package)
    );
    let mut false_guard = package.clone();
    false_guard["semantic_graph"]["nodes"][nested]["body"]["arguments"][4]["value"]["value"] =
        json!(false);
    settle(&mut false_guard);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&false_guard) else {
        panic!("false nested guard must refuse outer repeat");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::UnsupportedConstruct
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DeclarationForm)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{outer}"))
    );
    assert!(matches!(
        refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::RepeatProgress { .. })
    ));

    let mut zero = package;
    zero["semantic_graph"]["nodes"][nested]["body"]["arguments"][2]["value"]["members"] = json!([{
        "term": "literal", "type": node_id(&family_key("a3a3")), "value_kind": "integer", "value": "0"
    }]);
    let exhausted_body = zero["semantic_graph"]["nodes"][outer]["body"].clone();
    let mut exhausted_body = exhausted_body;
    exhausted_body["operation"]["member"]["operator"] = json!("check");
    exhausted_body["arguments"] = json!([{
        "term": "binding", "name": "condition", "value": {
            "term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true
        }
    }]);
    let exhausted_node = protocol_named_node(
        "control",
        &[
            "Example",
            "OrderFlow",
            "run",
            "Main",
            "Holder",
            "Left",
            "Exhausted",
        ],
        exhausted_body,
        &[],
    );
    let exhausted = exhausted_node["node_id"].clone();
    zero["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(exhausted_node);
    zero["semantic_graph"]["nodes"][nested]["body"]["arguments"][6]["value"]["members"] =
        json!([{"term": "reference", "target": exhausted}]);
    let mut positive = zero.clone();
    positive["semantic_graph"]["nodes"][nested]["body"]["arguments"][2]["value"]["members"][0]
        ["value"] = json!("1");
    settle(&mut positive);
    assert!(
        matches!(read(&positive), CheckedPackageV2ReadResult::Admitted(_)),
        "positive nested maximum: {:?}",
        read(&positive)
    );
    settle(&mut zero);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&zero) else {
        panic!("zero nested maximum must refuse outer repeat");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::UnsupportedConstruct
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{outer}"))
    );
}

/// Trace: FR-038-AC-347
#[trace("TC-048", "FR-038-AC-347")]
#[test]
fn nested_repeat_exhausted_step_cannot_supply_outer_progress() {
    let (mut package, outer, nested) = nested_repeat_case();
    let step = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    let exhausted_body = package["semantic_graph"]["nodes"][step]["body"].clone();
    let exhausted = protocol_named_node(
        "control",
        &[
            "Example",
            "OrderFlow",
            "run",
            "Main",
            "Holder",
            "Left",
            "Exhausted",
        ],
        exhausted_body,
        &[],
    );
    let exhausted_key = exhausted["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(exhausted);
    let body = &mut package["semantic_graph"]["nodes"][step]["body"];
    body["operation"]["member"]["operator"] = json!("check");
    body["arguments"] = json!([{
        "term": "binding", "name": "condition", "value": {
            "term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true
        }
    }]);
    package["semantic_graph"]["nodes"][nested]["body"]["arguments"][2]["value"]["members"] = json!([{
        "term": "literal", "type": node_id(&family_key("a3a3")), "value_kind": "integer", "value": "1"
    }]);
    package["semantic_graph"]["nodes"][nested]["body"]["arguments"][6]["value"]["members"] =
        json!([{"term": "reference", "target": exhausted_key}]);
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!(
            "nonstepping nested body must refuse outer repeat: {:?}",
            read(&package)
        );
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::UnsupportedConstruct
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DeclarationForm)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{outer}"))
    );
}

fn set_nested_guard(package: &mut Value, nested: usize, guard: &Value, visible: &[Value]) {
    let mut visible = visible.to_vec();
    visible.sort_by_key(checked_node_id);
    package["semantic_graph"]["nodes"][nested]["body"]["arguments"][1]["value"]["members"] =
        json!(visible
            .into_iter()
            .map(|target| json!({"term": "reference", "target": target}))
            .collect::<Vec<_>>());
    package["semantic_graph"]["nodes"][nested]["body"]["arguments"][4]["value"] =
        json!({"term": "reference", "target": guard});
    settle(package);
}

/// Trace: FR-038-AC-349, FR-038-AC-350, FR-038-AC-352
#[trace("TC-048", "FR-038-AC-349", "FR-038-AC-350", "FR-038-AC-352")]
#[test]
fn nested_repeat_keeps_visible_composites_and_ordered_equalities_as_atoms() {
    let (mut package, outer, nested) = nested_repeat_case();
    let (a, b) = boolean_atoms(&mut package);
    let not_a = boolean_expression(
        &mut package,
        "filament.op.boolean.not",
        std::slice::from_ref(&a),
    );
    let not_b = boolean_expression(
        &mut package,
        "filament.op.boolean.not",
        std::slice::from_ref(&b),
    );
    let a_or_not_a = boolean_expression(
        &mut package,
        "filament.op.boolean.or",
        &[a.clone(), not_a.clone()],
    );
    let b_or_not_b = boolean_expression(
        &mut package,
        "filament.op.boolean.or",
        &[b.clone(), not_b.clone()],
    );
    let tautology = boolean_expression(
        &mut package,
        "filament.op.boolean.and",
        &[a_or_not_a, b_or_not_b],
    );
    set_nested_guard(&mut package, nested, &tautology, &[]);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "two-atom tautology: {:?}",
        read(&package)
    );

    let composite = boolean_expression(
        &mut package,
        "filament.op.boolean.and",
        &[a.clone(), b.clone()],
    );
    let negations = boolean_expression(&mut package, "filament.op.boolean.or", &[not_a, not_b]);
    let composite_guard = boolean_expression(
        &mut package,
        "filament.op.boolean.or",
        &[composite.clone(), negations],
    );
    set_nested_guard(&mut package, nested, &composite_guard, &[composite]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!(
            "listed composite must remain independent: {:?}",
            read(&package)
        );
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::UnsupportedConstruct
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{outer}"))
    );

    let equal = boolean_expression(
        &mut package,
        "filament.op.boolean.eq",
        &[a.clone(), b.clone()],
    );
    let reversed = boolean_expression(&mut package, "filament.op.boolean.eq", &[b, a]);
    let not_equal = boolean_expression(
        &mut package,
        "filament.op.boolean.not",
        std::slice::from_ref(&equal),
    );
    let same_identity = boolean_expression(
        &mut package,
        "filament.op.boolean.or",
        &[equal.clone(), not_equal],
    );
    set_nested_guard(
        &mut package,
        nested,
        &same_identity,
        std::slice::from_ref(&equal),
    );
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "same equality atom: {:?}",
        read(&package)
    );
    let not_reversed = boolean_expression(
        &mut package,
        "filament.op.boolean.not",
        std::slice::from_ref(&reversed),
    );
    let distinct_identity = boolean_expression(
        &mut package,
        "filament.op.boolean.or",
        &[equal.clone(), not_reversed],
    );
    set_nested_guard(&mut package, nested, &distinct_identity, &[equal, reversed]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!(
            "reversed equality must remain distinct: {:?}",
            read(&package)
        );
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::UnsupportedConstruct
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{outer}"))
    );
}

/// Trace: FR-038-AC-345, FR-038-AC-352
#[trace("TC-048", "FR-038-AC-345", "FR-038-AC-352")]
#[test]
fn nested_repeat_stops_at_first_false_two_atom_valuation() {
    let (mut package, outer, nested) = nested_repeat_case();
    let (a, b) = boolean_atoms(&mut package);
    let guard = boolean_expression(
        &mut package,
        "filament.op.boolean.or",
        &[a.clone(), b.clone()],
    );
    set_nested_guard(&mut package, nested, &guard, &[]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!(
            "all-false valuation must permit an exit: {:?}",
            read(&package)
        );
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::UnsupportedConstruct
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DeclarationForm)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{outer}"))
    );
}

/// Trace: FR-038-AC-352, FR-038-AC-353
#[trace("TC-048", "FR-038-AC-351", "FR-038-AC-352", "FR-038-AC-353")]
#[test]
fn nested_repeat_guard_refuses_unsupported_construct() {
    let (mut package, outer, nested) = nested_repeat_case();
    let (a, b) = boolean_atoms(&mut package);
    let not_a = boolean_expression(
        &mut package,
        "filament.op.boolean.not",
        std::slice::from_ref(&a),
    );
    let not_b = boolean_expression(
        &mut package,
        "filament.op.boolean.not",
        std::slice::from_ref(&b),
    );
    let a_or_not_a =
        boolean_expression(&mut package, "filament.op.boolean.or", &[a.clone(), not_a]);
    let b_or_not_b =
        boolean_expression(&mut package, "filament.op.boolean.or", &[b.clone(), not_b]);
    let tautology = boolean_expression(
        &mut package,
        "filament.op.boolean.and",
        &[a_or_not_a, b_or_not_b],
    );
    let disjunction = boolean_expression(&mut package, "filament.op.boolean.or", &[a, b]);
    set_nested_guard(&mut package, nested, &disjunction, &[]);
    let disjunction_result = read(&package);
    assert!(
        matches!(disjunction_result, CheckedPackageV2ReadResult::Refused(ref refusal)
        if refusal.code == CheckedPackageRefusalCode::UnsupportedConstruct
            && refusal.loci[0].path.as_ref().is_some_and(|path| path.as_str() == format!("/semantic_graph/nodes/{outer}")))
        , "nested disjunction guard: {disjunction_result:?}"
    );
    set_nested_guard(&mut package, nested, &tautology, &[]);
    let tautology_result = read(&package);
    assert!(matches!(
        tautology_result,
        CheckedPackageV2ReadResult::Admitted(_)
    ), "nested tautology has an infeasible exit and admits: {tautology_result:?}");

    set_nested_guard(
        &mut package,
        nested,
        &tautology,
        std::slice::from_ref(&disjunction),
    );
    set_nested_guard(&mut package, nested, &tautology, &[]);

    package["semantic_graph"]["nodes"][nested]["body"]["arguments"][2]["value"]["members"] = json!([{
        "term": "literal", "type": node_id(&family_key("a3a3")), "value_kind": "integer", "value": "0"
    }]);
    let mut exhausted_body = package["semantic_graph"]["nodes"][nested]["body"].clone();
    exhausted_body["operation"]["member"]["operator"] = json!("check");
    exhausted_body["arguments"] = json!([{
        "term": "binding", "name": "condition", "value": {
            "term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": true
        }
    }]);
    let exhausted = protocol_named_node(
        "control",
        &[
            "Example",
            "OrderFlow",
            "run",
            "Main",
            "Holder",
            "Left",
            "Exhausted",
        ],
        exhausted_body,
        &[],
    );
    let exhausted_target = exhausted["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(exhausted);
    package["semantic_graph"]["nodes"][nested]["body"]["arguments"][6]["value"]["members"] =
        json!([{"term": "reference", "target": exhausted_target}]);
    settle(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Refused(ref refusal)
        if refusal.code == CheckedPackageRefusalCode::UnsupportedConstruct
            && refusal.loci[0].path.as_ref().is_some_and(|path| path.as_str() == format!("/semantic_graph/nodes/{outer}")))
    );
}

/// Trace: FR-038-AC-356
#[trace("TC-048", "FR-038-AC-356")]
#[test]
fn nested_repeat_causal_cycle_precedes_valuation_and_progress() {
    let (mut package, children) = protocol_holder_case("await");
    let holder = holder_position(&package);
    let outer = children[1];
    let (repeat_fixture, repeat_outer, repeat_inner) = nested_repeat_case();
    let fence_body = repeat_fixture["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .last()
        .expect("fence")["body"]
        .clone();
    let fence = protocol_named_node(
        "control",
        &[
            "Example",
            "OrderFlow",
            "run",
            "Main",
            "Holder",
            "Then",
            "Inner",
            "Body",
        ],
        fence_body,
        &[],
    );
    let fence_target = fence["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(fence);
    let mut inner_body = repeat_fixture["semantic_graph"]["nodes"][repeat_inner]["body"].clone();
    inner_body["arguments"][5]["value"]["target"] = fence_target;
    inner_body["arguments"][2]["value"]["members"] = json!([]);
    inner_body["arguments"][6]["value"]["members"] = json!([]);
    let inner = protocol_named_node(
        "control",
        &[
            "Example",
            "OrderFlow",
            "run",
            "Main",
            "Holder",
            "Then",
            "Inner",
        ],
        inner_body,
        &[],
    );
    let nested = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    let inner_target = inner["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(inner);
    let mut outer_body = repeat_fixture["semantic_graph"]["nodes"][repeat_outer]["body"].clone();
    outer_body["arguments"][5]["value"]["target"] = inner_target;
    outer_body["arguments"][2]["value"]["members"] = json!([]);
    outer_body["arguments"][6]["value"]["members"] = json!([]);
    package["semantic_graph"]["nodes"][outer]["body"] = outer_body;
    let (a, b) = boolean_atoms(&mut package);
    let guard = boolean_expression(&mut package, "filament.op.boolean.or", &[a, b]);
    set_nested_guard(&mut package, nested, &guard, &[]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("outer repeat must refuse after a complete valuation");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::UnsupportedConstruct,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{outer}"))
    );
    let event = package["semantic_graph"]["nodes"][children[0]]["node_id"].clone();
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][0]["value"]["members"][1]
        ["value"]["target"] = event;
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("causal cycle must refuse before unsupported repeat semantics");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DefinitionCycle)
    );
}

/// Trace: FR-038-AC-348
#[trace("TC-048", "FR-038-AC-348")]
#[test]
fn nested_repeat_sequence_and_parallel_supply_step_but_choice_requires_each_case() {
    let (mut package, outer, sequence) = nested_repeat_case();
    let sibling = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    let sibling_target = package["semantic_graph"]["nodes"][sibling]["node_id"].clone();
    let body = package["semantic_graph"]["nodes"][sibling]["body"].clone();
    let inner_body = protocol_named_node(
        "control",
        &[
            "Example",
            "OrderFlow",
            "run",
            "Main",
            "Holder",
            "Left",
            "Nested",
            "Body",
        ],
        body,
        &[],
    );
    let inner_body_target = inner_body["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(inner_body);
    let mut repeat_body = package["semantic_graph"]["nodes"][sequence]["body"].clone();
    repeat_body["arguments"][4]["value"]["value"] = json!(false);
    repeat_body["arguments"][5]["value"]["target"] = inner_body_target;
    let inner = protocol_named_node(
        "control",
        &[
            "Example",
            "OrderFlow",
            "run",
            "Main",
            "Holder",
            "Left",
            "Nested",
        ],
        repeat_body,
        &[],
    );
    let inner_target = inner["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(inner);
    let owner =
        package["semantic_graph"]["nodes"][sequence]["body"]["arguments"][0]["value"].clone();
    let sequence_body = &mut package["semantic_graph"]["nodes"][sequence]["body"];
    sequence_body["operation"]["member"]["operator"] = json!("sequence");
    sequence_body["arguments"] = json!([{
        "term": "binding", "name": "children", "value": {"term": "aggregate", "members": [
            {"term": "reference", "target": inner_target},
            {"term": "reference", "target": sibling_target}
        ]}
    }]);
    settle(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "sequence sibling: {:?}",
        read(&package)
    );
    let branch = |label: &str, target: &Value, guard: bool| {
        json!({
            "term": "aggregate", "members": [
                {"term": "binding", "name": "label", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": label}},
                {"term": "binding", "name": "guard", "value": {"term": "literal", "type": node_id(&family_key("aaaa")), "value_kind": "boolean", "value": guard}},
                {"term": "binding", "name": "body", "value": {"term": "reference", "target": target}}
            ]
        })
    };
    let mut left = branch("Left", &inner_target, true);
    let mut right = branch("Right", &sibling_target, true);
    left["members"].as_array_mut().expect("branch").remove(1);
    right["members"].as_array_mut().expect("branch").remove(1);
    let body = &mut package["semantic_graph"]["nodes"][sequence]["body"];
    body["operation"]["member"]["operator"] = json!("parallel");
    body["arguments"] = json!([
        {"term": "binding", "name": "memory", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "branches", "value": {"term": "aggregate", "members": [left, right]}},
        {"term": "binding", "name": "join", "value": {"term": "aggregate", "members": [
            {"term": "binding", "name": "policy", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "all"}}
        ]}},
        {"term": "binding", "name": "joined", "value": {"term": "aggregate", "members": [
            {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "Left"},
            {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "Right"}
        ]}},
        {"term": "binding", "name": "outstanding", "value": {"term": "aggregate", "members": []}}
    ]);
    settle(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "parallel step: {:?}",
        read(&package)
    );
    let body = &mut package["semantic_graph"]["nodes"][sequence]["body"];
    body["operation"]["member"]["operator"] = json!("choice");
    body["arguments"] = json!([
        {"term": "binding", "name": "owner", "value": owner},
        {"term": "binding", "name": "visible", "value": {"term": "aggregate", "members": []}},
        {"term": "binding", "name": "cases", "value": {"term": "aggregate", "members": [
            branch("Left", &inner_target, true), branch("Right", &sibling_target, true)
        ]}}
    ]);
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!(
            "choice with one nonstepping case must refuse outer repeat: {:?}",
            read(&package)
        );
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::UnsupportedConstruct
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{outer}"))
    );
}

/// Trace: FR-038-AC-348
#[trace("TC-048", "FR-038-AC-348")]
#[test]
fn await_supplies_outer_repeat_step_when_success_repeat_can_exit() {
    let (mut package, children) = protocol_holder_case("await");
    let outer = holder_position(&package);
    for (position, name) in children.iter().copied().zip(["Event", "Then", "Timeout"]) {
        relocate_control(
            &mut package,
            position,
            &[
                "Example",
                "OrderFlow",
                "run",
                "Main",
                "Holder",
                "Await",
                name,
            ],
        );
    }
    let (repeat_fixture, repeat_outer, repeat_inner) = nested_repeat_case();
    let fence_body = repeat_fixture["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .last()
        .expect("fence")["body"]
        .clone();
    let fence = protocol_named_node(
        "control",
        &[
            "Example",
            "OrderFlow",
            "run",
            "Main",
            "Holder",
            "Await",
            "Then",
            "Body",
        ],
        fence_body,
        &[],
    );
    let fence_target = fence["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(fence);
    let mut nested_body = repeat_fixture["semantic_graph"]["nodes"][repeat_inner]["body"].clone();
    nested_body["arguments"][2]["value"]["members"] = json!([]);
    nested_body["arguments"][4]["value"]["value"] = json!(false);
    nested_body["arguments"][5]["value"]["target"] = fence_target;
    nested_body["arguments"][6]["value"]["members"] = json!([]);
    package["semantic_graph"]["nodes"][children[1]]["body"] = nested_body;
    let await_body = package["semantic_graph"]["nodes"][outer]["body"].clone();
    let awaited = protocol_named_node(
        "control",
        &["Example", "OrderFlow", "run", "Main", "Holder", "Await"],
        await_body,
        &[],
    );
    let await_target = awaited["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(awaited);
    let mut outer_body = repeat_fixture["semantic_graph"]["nodes"][repeat_outer]["body"].clone();
    outer_body["arguments"][2]["value"]["members"] = json!([]);
    outer_body["arguments"][5]["value"]["target"] = await_target;
    outer_body["arguments"][6]["value"]["members"] = json!([]);
    package["semantic_graph"]["nodes"][outer]["body"] = outer_body;
    settle(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "await supplies outer progress: {:?}",
        read(&package)
    );
}

/// Trace: FR-038-AC-351
#[trace("TC-048", "FR-038-AC-351")]
#[test]
fn nested_repeat_referenced_boolean_literal_is_constant() {
    let (mut package, _, nested) = nested_repeat_case();
    let literal = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["node_tag"] == "value"
                && node["semantic_form"] == "literal"
                && node["semantic_type"] == node_id(&family_key("aaaa"))
        })
        .expect("Boolean value literal");
    package["semantic_graph"]["nodes"][literal]["body"] = json!({
        "term": "literal", "type": node_id(&family_key("aaaa")),
        "value_kind": "boolean", "value": true
    });
    let literal_target = package["semantic_graph"]["nodes"][literal]["node_id"].clone();
    set_nested_guard(&mut package, nested, &literal_target, &[]);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "referenced literal: {:?}",
        read(&package)
    );
    let (atom, _) = boolean_atoms(&mut package);
    let guard = boolean_expression(
        &mut package,
        "filament.op.boolean.or",
        &[atom, literal_target],
    );
    set_nested_guard(&mut package, nested, &guard, &[]);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "atom or true: {:?}",
        read(&package)
    );
}

/// Trace: FR-038-AC-354
#[trace("TC-048", "FR-038-AC-354")]
#[test]
fn standalone_repeat_does_not_valuate_thirty_visible_atoms() {
    let (mut package, _) = protocol_holder_case("repeat");
    let repeat = holder_position(&package);
    let (mut previous, _) = boolean_atoms(&mut package);
    let mut literal = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| {
            node["node_tag"] == "value"
                && node["semantic_form"] == "literal"
                && node["semantic_type"] == node_id(&family_key("aaaa"))
        })
        .expect("Boolean literal")
        .clone();
    literal["body"] = json!({
        "term": "literal", "type": node_id(&family_key("aaaa")),
        "value_kind": "boolean", "value": true
    });
    literal["node_id"] = node_id("fixture/protocol-body/structural_key/9670");
    let true_literal = literal["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(literal);
    let mut visible = Vec::new();
    for _ in 0..30 {
        previous = boolean_expression(&mut package, "filament.op.boolean.not", &[previous]);
        visible.push(previous.clone());
    }
    let guard = boolean_expression(
        &mut package,
        "filament.op.boolean.and",
        &[visible[0].clone(), true_literal.clone()],
    );
    let true_guard = boolean_expression(
        &mut package,
        "filament.op.boolean.or",
        &[visible[0].clone(), true_literal],
    );
    set_nested_guard(&mut package, repeat, &guard, &visible);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "standalone guard: {:?}",
        read(&package)
    );
    set_nested_guard(&mut package, repeat, &true_guard, &visible);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "true replacement: {:?}",
        read(&package)
    );
}

/// Trace: FR-038-AC-290
#[trace("TC-048")]
#[test]
fn await_anchored_to_its_own_event_refuses_causal_cycle() {
    let (mut package, children) = protocol_holder_case("await");
    let holder = holder_position(&package);
    let event = package["semantic_graph"]["nodes"][children[0]]["node_id"].clone();
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][0]["value"]["members"][1]
        ["value"]["target"] = event;
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("await after its own event must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DefinitionCycle)
    );
    let Some(CheckedProtocolRefusalDetail::CausalCycle { controls }) =
        refusal.protocol_detail.as_deref()
    else {
        panic!("cycle must name its controls");
    };
    let expected: Vec<filament_contract_model::CheckedNodeId> = [holder, children[0]]
        .into_iter()
        .map(|position| {
            serde_json::from_value(package["semantic_graph"]["nodes"][position]["node_id"].clone())
                .expect("control identity")
        })
        .collect();
    assert_eq!(controls, &expected);
}

/// Trace: FR-038-AC-284, FR-038-AC-290
#[trace("TC-048")]
#[test]
fn await_after_later_sibling_cycles_before_clause_guard_slot() {
    let (mut package, children) = protocol_holder_case("await");
    let root = protocol_position(&package, "control");
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]["members"]
        .as_array_mut()
        .expect("sequence children")
        .swap(0, 1);
    let trigger = clause_parameter(&mut package, "opened", "1");
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][1]["value"]["members"] = json!([
        {"term": "binding", "name": "kind", "value": {"term": "literal", "type": node_id(&family_key("a1a1")), "value_kind": "text", "value": "each"}},
        {"term": "binding", "name": "trigger", "value": {"term": "reference", "target": trigger}},
        {"term": "binding", "name": "guard", "value": {"term": "reference", "target": node_id(&family_key("a1a1"))}}
    ]);
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("await anchored at a later sibling must cycle");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::DefinitionCycle)
    );
    let Some(CheckedProtocolRefusalDetail::CausalCycle { controls }) =
        refusal.protocol_detail.as_deref()
    else {
        panic!("cycle must name the await and later anchor");
    };
    let holder = holder_position(&package);
    let expected: Vec<filament_contract_model::CheckedNodeId> = [holder, children[0], children[1]]
        .into_iter()
        .map(|position| {
            serde_json::from_value(package["semantic_graph"]["nodes"][position]["node_id"].clone())
                .expect("control identity")
        })
        .chain(std::iter::once(
            serde_json::from_value(
                package["semantic_graph"]["nodes"][root]["body"]["arguments"][0]["value"]
                    ["members"][1]["target"]
                    .clone(),
            )
            .expect("later anchor identity"),
        ))
        .collect();
    assert_eq!(controls, &expected);
}

fn typed_fairness_cases() -> Value {
    json!({"positive": [
        {"id":"root", "member":{"kind":"fairness", "fairness_kind":"weak", "granularity":"whole", "target":{"kind":"protocol_root", "node":null}}},
        {"id":"attempt", "member":{"kind":"fairness", "fairness_kind":"strong", "granularity":"each", "target":{"kind":"attempt_node", "node":null}}},
        {"id":"parallel", "member":{"kind":"fairness", "fairness_kind":"weak", "granularity":"whole", "target":{"kind":"parallel_branch", "parallel":null, "branch":"Right"}}},
        {"id":"compensation", "member":{"kind":"fairness", "fairness_kind":"weak", "granularity":"each", "target":{"kind":"compensation_template", "node":null}}}
    ]})
}

fn with_protocol_fairness(package: Value, member: Value) -> (Value, usize) {
    let clause = clause_position(&package);
    with_protocol_fairness_on(package, member, clause)
}

fn with_protocol_fairness_on(mut package: Value, member: Value, clause: usize) -> (Value, usize) {
    crate::checked_package_v2_temporal::select_profile(
        &mut package,
        "filament.temporal.infinite-trace/v1",
    );
    let fair = package["semantic_graph"]["nodes"].as_array().unwrap().len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(crate::checked_package_v2_temporal::fairness(member));
    let fair_key = package["semantic_graph"]["nodes"][fair]["node_id"].clone();
    let temporal = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|n| n["node_tag"] == "temporal" && n["semantic_form"] == "temporal_clause")
        .unwrap();
    package["semantic_graph"]["nodes"][temporal]["body"]["arguments"][4] =
        json!({"term":"aggregate", "members":[{"term":"reference", "target":fair_key}]});
    let temporal_key = package["semantic_graph"]["nodes"][temporal]["node_id"].clone();
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][7]["value"]["members"] =
        json!([{"term":"reference", "target":temporal_key}]);
    settle_after_structural_rekey(&mut package);
    if package["semantic_graph"]["nodes"][fair]["body"]["operation"]["member"]["target"]["kind"]
        == "protocol_root"
    {
        let clause_key = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
        if package["semantic_graph"]["nodes"][fair]["body"]["operation"]["member"]["target"]["node"]
            == clause_key
        {
            // The root, requirement and fairness reference form one explicit SCC.
            for (ordinal, position) in [(1, temporal), (2, fair)] {
                let old = package["semantic_graph"]["nodes"][position]["node_id"].clone();
                let mut new = clause_key.clone();
                new["ordinal"] = json!(ordinal);
                reassign_node_id(&mut package, &old, &new);
            }
            for position in [clause, temporal, fair] {
                package["semantic_graph"]["nodes"][position]["recursion_group"] =
                    json!("protocol-fairness-cycle");
            }
            settle_after_structural_rekey(&mut package);
        }
    }
    (package, fair)
}

fn admitted_protocol_fairness_case(kind: &str) -> (Value, usize, CheckedPackageV2) {
    let vectors = typed_fairness_cases();
    let vector = vectors["positive"]
        .as_array()
        .unwrap()
        .iter()
        .find(|vector| vector["member"]["target"]["kind"] == kind)
        .expect("catalogued protocol fairness kind");
    let mut member = vector["member"].clone();
    let (package, target_position) = match kind {
        "attempt_node" => {
            let (p, root, _) = package_with_admitted_attempt();
            (p, root)
        }
        "parallel_branch" => {
            let (p, _) = protocol_holder_case("parallel");
            let root = holder_position(&p);
            member["target"]["branch"] = json!("Right");
            (p, root)
        }
        "compensation_template" => {
            let (p, _, compensation) = package_with_admitted_compensation();
            (p, compensation)
        }
        "protocol_root" => {
            let p = v2_all_families();
            let root = clause_position(&p);
            (p, root)
        }
        _ => unreachable!(),
    };
    let identity_field = if kind == "parallel_branch" {
        "parallel"
    } else {
        "node"
    };
    member["target"][identity_field] =
        package["semantic_graph"]["nodes"][target_position]["node_id"].clone();
    let (package, fair) = with_protocol_fairness(package, member);
    let admitted = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(p) => *p,
        other => panic!("{kind}: {other:?}"),
    };
    (package, fair, admitted)
}

pub(crate) fn admitted_protocol_fairness_for_node_map(kind: &str) -> CheckedPackageV2 {
    admitted_protocol_fairness_case(kind).2
}

#[trace("TC-048", "FR-038-AC-98", "FR-038-AC-103", "FR-349-AC-9")]
#[test]
fn typed_protocol_fairness_preserves_each_selected_target() {
    for kind in [
        "protocol_root",
        "attempt_node",
        "parallel_branch",
        "compensation_template",
    ] {
        let (package, fair, admitted) = admitted_protocol_fairness_case(kind);
        let CheckedTerm::Application { operation, .. } = &admitted
            .graph()
            .node(fair)
            .expect("graph position exists")
            .to_owned_wire()
            .body
        else {
            panic!("fairness application")
        };
        let Some(filament_contract_model::CheckedOperationMember::Fairness { target, .. }) =
            operation.read().unwrap().member
        else {
            panic!("typed fairness target")
        };
        assert_eq!(
            serde_json::to_value(target).unwrap(),
            package["semantic_graph"]["nodes"][fair]["body"]["operation"]["member"]["target"]
        );
    }
}

fn external_compensation_fairness() -> (Value, usize, usize) {
    let (package, _, compensation) = package_with_admitted_compensation();
    let compensation_key = package["semantic_graph"]["nodes"][compensation]["node_id"].clone();
    let member = json!({
        "kind": "fairness",
        "fairness_kind": "weak",
        "granularity": "each",
        "target": {"kind": "compensation_template", "node": compensation_key}
    });
    let (mut package, fair) = with_protocol_fairness(package, member);
    let clause = clause_position(&package);
    package["semantic_graph"]["nodes"][clause]["body"]["arguments"][7]["value"]["members"] =
        json!([]);
    settle_after_structural_rekey(&mut package);
    (package, fair, clause)
}

/// Trace: FR-038-AC-383
#[trace("TC-048")]
#[test]
fn external_temporal_compensation_fairness_uses_the_templates_owner() {
    let (package, fair, clause) = external_compensation_fairness();
    assert_eq!(
        package["semantic_graph"]["nodes"][clause]["body"]["arguments"][7]["value"]["members"],
        json!([])
    );
    let compensation = protocol_position(&package, "compensation");
    let expected = package["semantic_graph"]["nodes"][compensation]["node_id"].clone();
    let admitted = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("external compensation fairness must admit: {other:?}"),
    };
    let CheckedTerm::Application { operation, .. } = &admitted
        .graph()
        .node(fair)
        .expect("graph position exists")
        .to_owned_wire()
        .body
    else {
        panic!("fairness application must be retained");
    };
    let Some(filament_contract_model::CheckedOperationMember::Fairness { target, .. }) =
        operation.read().expect("admitted operation").member
    else {
        panic!("fairness member must be retained");
    };
    assert_eq!(serde_json::to_value(target).unwrap()["node"], expected);
}

/// Trace: FR-038-AC-384
#[trace("TC-048")]
#[test]
fn external_temporal_compensation_fairness_refuses_orphan_and_invalid_targets() {
    for case in [
        "orphan-fairness",
        "unlisted",
        "foreign",
        "wrong-form",
        "wrong-root",
    ] {
        let (mut package, fair, clause) = external_compensation_fairness();
        let mut code = CheckedPackageRefusalCode::MissingDeclaration;
        let mut cause = CheckedPackageRefusalCause::MissingName;
        match case {
            "orphan-fairness" => {
                let temporal = package["semantic_graph"]["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .position(|node| {
                        node["node_tag"] == "temporal" && node["semantic_form"] == "temporal_clause"
                    })
                    .unwrap();
                package["semantic_graph"]["nodes"][temporal]["body"]["arguments"][4] =
                    json!({"term": "aggregate", "members": []});
            }
            "unlisted" => {
                package["semantic_graph"]["nodes"][clause]["body"]["arguments"][8]["value"]
                    ["members"] = json!([]);
            }
            "foreign" => {
                package["semantic_graph"]["nodes"][fair]["body"]["operation"]["member"]["target"]
                    ["node"]["package"] = json!("foreign");
            }
            "wrong-form" => {
                let control = protocol_position(&package, "control");
                let control_key = package["semantic_graph"]["nodes"][control]["node_id"].clone();
                package["semantic_graph"]["nodes"][fair]["body"]["operation"]["member"]["target"]
                    ["node"] = control_key;
                code = CheckedPackageRefusalCode::InvalidModelBinding;
                cause = CheckedPackageRefusalCause::MalformedDeclaration;
            }
            "wrong-root" => {
                let clause_key = package["semantic_graph"]["nodes"][clause]["node_id"].clone();
                package["semantic_graph"]["nodes"][fair]["body"]["operation"]["member"]["target"]
                    ["node"] = clause_key;
                code = CheckedPackageRefusalCode::InvalidModelBinding;
                cause = CheckedPackageRefusalCause::MalformedDeclaration;
            }
            _ => unreachable!(),
        }
        settle_after_structural_rekey(&mut package);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
            panic!("{case} must refuse");
        };
        assert_eq!(refusal.code, code, "{case}: {refusal:?}");
        assert_eq!(refusal.cause, Some(cause), "{case}");
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            format!("/semantic_graph/nodes/{fair}/body/operation/member/target/node"),
            "{case}"
        );
        assert_eq!(
            refusal.locus.as_ref(),
            Some(
                &serde_json::from_value(
                    package["semantic_graph"]["nodes"][fair]["node_id"].clone()
                )
                .unwrap()
            ),
            "{case}"
        );
    }
}

/// Trace: FR-038-AC-384
#[trace("TC-048")]
#[test]
fn requirement_linked_fairness_still_refuses_another_clauses_compensation() {
    let (mut package, _, compensation) = package_with_admitted_compensation();
    let compensation_key = package["semantic_graph"]["nodes"][compensation]["node_id"].clone();
    let other_clause = add_minimal_protocol_named(&mut package, "OtherFlow");
    let member = json!({
        "kind": "fairness",
        "fairness_kind": "weak",
        "granularity": "each",
        "target": {"kind": "compensation_template", "node": compensation_key}
    });
    let (package, fair) = with_protocol_fairness_on(package, member, other_clause);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("requirement-linked fairness must not select another clause's compensation");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::MissingDeclaration,
        "{refusal:?}"
    );
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        format!("/semantic_graph/nodes/{fair}/body/operation/member/target/node")
    );
}

#[trace("TC-048", "FR-038-AC-98", "FR-038-AC-103")]
#[test]
fn typed_protocol_fairness_checks_identity_then_kind_then_branch() {
    let vectors = typed_fairness_cases();
    let positive = vectors["positive"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "parallel")
        .unwrap()["member"]
        .clone();
    for (case, kind, field, code, cause) in [
        (
            "missing",
            "parallel_branch",
            "parallel",
            CheckedPackageRefusalCode::MissingDeclaration,
            CheckedPackageRefusalCause::MissingName,
        ),
        (
            "foreign",
            "parallel_branch",
            "parallel",
            CheckedPackageRefusalCode::MissingDeclaration,
            CheckedPackageRefusalCause::MissingName,
        ),
        (
            "wrong-kind",
            "attempt_node",
            "node",
            CheckedPackageRefusalCode::InvalidModelBinding,
            CheckedPackageRefusalCause::MalformedDeclaration,
        ),
        (
            "wrong-root",
            "protocol_root",
            "node",
            CheckedPackageRefusalCode::InvalidModelBinding,
            CheckedPackageRefusalCause::MalformedDeclaration,
        ),
        (
            "branch",
            "parallel_branch",
            "branch",
            CheckedPackageRefusalCode::MissingDeclaration,
            CheckedPackageRefusalCause::MissingName,
        ),
    ] {
        let (package, _) = protocol_holder_case("parallel");
        let root = holder_position(&package);
        let mut key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
        if case == "missing" {
            key["ordinal"] = json!(999);
        }
        if case == "foreign" {
            key["package"] = json!("foreign");
        }
        let mut member = positive.clone();
        member["target"] = if kind == "parallel_branch" {
            json!({"kind":kind, "parallel":key, "branch":"missing"})
        } else {
            json!({"kind":kind, "node":key})
        };
        let (package, fair) = with_protocol_fairness(package, member);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
            panic!("{case} must refuse")
        };
        assert_eq!(refusal.code, code, "{case}: {refusal:?}");
        assert_eq!(refusal.cause, Some(cause), "{case}");
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            format!("/semantic_graph/nodes/{fair}/body/operation/member/target/{field}"),
            "{case}"
        );
    }
}

#[trace("TC-048", "FR-038-AC-103")]
#[test]
fn typed_protocol_fairness_never_selects_another_local_clause() {
    let mut package = v2_all_families();
    let clause = clause_position(&package);
    let root = protocol_position(&package, "control");
    let finish = protocol_position(&package, "obligation");
    let other_run = protocol_named_node(
        "control",
        &["Example", "OtherFlow", "run", "Main"],
        package["semantic_graph"]["nodes"][root]["body"].clone(),
        &[],
    );
    let other_finish = protocol_named_node(
        "obligation",
        &["Example", "OtherFlow", "finish", "Closed"],
        package["semantic_graph"]["nodes"][finish]["body"].clone(),
        &[],
    );
    let mut body = package["semantic_graph"]["nodes"][clause]["body"].clone();
    body["arguments"][11]["value"]["target"] = other_run["node_id"].clone();
    body["arguments"][12]["value"]["target"] = other_finish["node_id"].clone();
    body["arguments"][7]["value"]["members"] = json!([]);
    let other = protocol_named_node("protocol_clause", &["Example", "OtherFlow"], body, &[]);
    let key = other["node_id"].clone();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .extend([other_run, other_finish, other]);
    settle_after_structural_rekey(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );
    let member = json!({"kind":"fairness", "fairness_kind":"weak", "granularity":"whole", "target":{"kind":"protocol_root", "node":key}});
    let (package, fair) = with_protocol_fairness(package, member);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("other clause must refuse")
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        format!("/semantic_graph/nodes/{fair}/body/operation/member/target/node")
    );
}

#[trace("TC-048", "FR-038-AC-103", "FR-038-AC-104")]
#[test]
fn typed_protocol_fairness_join_precedes_profile_and_interval_defects() {
    for bounded in [false, true] {
        let (package, _) = protocol_holder_case("parallel");
        let parallel =
            package["semantic_graph"]["nodes"][holder_position(&package)]["node_id"].clone();
        let member = json!({"kind":"fairness", "fairness_kind":"weak", "granularity":"whole", "target":{"kind":"parallel_branch", "parallel":parallel, "branch":"absent"}});
        let (mut package, fair) = with_protocol_fairness(package, member);
        if bounded {
            crate::checked_package_v2_temporal::select_profile(
                &mut package,
                "filament.temporal.event-position.false-extension/v1",
            );
        } else {
            for node in package["semantic_graph"]["nodes"].as_array_mut().unwrap() {
                if node["body"]["operation"]["identity"] == "filament.op.temporal.eventually" {
                    node["body"]["operation"]["member"]["interval"] =
                        json!({"lower":"3", "upper":"0"});
                }
            }
        }
        settle_after_structural_rekey(&mut package);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
            panic!("bad target must refuse first")
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::MissingDeclaration,
            "{refusal:?}"
        );
        assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            format!("/semantic_graph/nodes/{fair}/body/operation/member/target/branch")
        );
    }
}

fn add_minimal_main_protocol(package: &mut Value) -> usize {
    add_minimal_protocol_named(package, "OrderFlow")
}

fn add_minimal_protocol_named(package: &mut Value, name: &str) -> usize {
    let original = clause_position(package);
    let old_finish = protocol_position(package, "obligation");
    let old_binder = package["semantic_graph"]["nodes"][old_finish]["body"]["arguments"][0]
        ["value"]["target"]
        .clone();
    let mut binder = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["node_id"] == old_binder)
        .unwrap()
        .clone();
    let binder_key = node_id("fixture/fairness/main-close");
    binder["node_id"] = binder_key.clone();
    binder["body"]["members"][0]["value"]["value"] = json!("closed_main");
    binder["body"]["members"][1]["value"]["value"] = json!("1");
    let base = v2_all_families();
    let base_run = protocol_position(&base, "control");
    let run = protocol_named_node(
        "control",
        &["Example", name, "run", "Main"],
        base["semantic_graph"]["nodes"][base_run]["body"].clone(),
        &[],
    );
    let mut finish_body = package["semantic_graph"]["nodes"][old_finish]["body"].clone();
    reassign_node_id(&mut finish_body, &old_binder, &binder_key);
    let finish = protocol_named_node(
        "obligation",
        &["Example", name, "finish", "Closed"],
        finish_body,
        &[],
    );
    let mut body = package["semantic_graph"]["nodes"][original]["body"].clone();
    for ordinal in 2..10 {
        body["arguments"][ordinal]["value"]["members"] = json!([]);
    }
    body["arguments"][11]["value"]["target"] = run["node_id"].clone();
    body["arguments"][12]["value"]["target"] = finish["node_id"].clone();
    let mut clause = protocol_named_node("protocol_clause", &["Example", name], body, &[]);
    let owner = package["semantic_graph"]["nodes"][original]["owner_model"].clone();
    if !owner.is_null() {
        let owner_position = node_position_for_key(package, &owner);
        clause["node_id"]["path"]
            .as_array_mut()
            .expect("protocol clause path")
            .push(json!({"node": owner_position}));
        clause["owner_model"] = owner;
    }
    let position = package["semantic_graph"]["nodes"].as_array().unwrap().len() + 3;
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .extend([binder, run, finish, clause]);
    settle_after_structural_rekey(package);
    position
}

pub(super) fn instantiate_fairness_reader_vector(vector: &Value) -> (Value, usize) {
    let mut member = vector["member"].clone();
    let field = if member["target"]["kind"] == "parallel_branch" {
        "parallel"
    } else {
        "node"
    };
    let original = member["target"][field].clone();
    let other = vector["target_context"]["other_protocols"]
        .as_array()
        .is_some_and(|rows| !rows.is_empty());
    let context = if other {
        &vector["target_context"]["other_protocols"][0]
    } else {
        &vector["target_context"]
    };
    let control = context["controls"].as_array().and_then(|rows| {
        rows.iter()
            .find(|n| n["node_id"] == original)
            .or_else(|| rows.first())
    });
    let compensation = context["compensations"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|n| n["node_id"] == original));
    let (mut package, actual) = if compensation {
        let (p, _, node) = package_with_admitted_compensation();
        (p, node)
    } else {
        match control.and_then(|n| n["operator"].as_str()) {
            Some("attempt") => {
                let (p, node, _) = package_with_admitted_attempt();
                (p, node)
            }
            Some("parallel") => {
                let (p, _) = protocol_holder_case("parallel");
                let node = holder_position(&p);
                (p, node)
            }
            _ => {
                let p = v2_all_families();
                let node = protocol_position(&p, "control");
                (p, node)
            }
        }
    };
    let actual = if context["protocol"]["node_id"] == original {
        clause_position(&package)
    } else {
        actual
    };
    let mapped = context["protocol"]["node_id"] == original
        || control.is_some_and(|n| n["node_id"] == original)
        || compensation;
    let mut selected = if mapped {
        package["semantic_graph"]["nodes"][actual]["node_id"].clone()
    } else {
        original.clone()
    };
    let foreign = original["package"] == "foreign";
    if other {
        let mut replacements = Vec::new();
        for node in package["semantic_graph"]["nodes"].as_array_mut().unwrap() {
            if node["node_tag"] == "protocol"
                && node["declaration"]["qualified_name"][1] == "OrderFlow"
            {
                let old = node["node_id"].clone();
                node["declaration"]["qualified_name"][1] = json!("OtherFlow");
                let mut new = old.clone();
                new["path"][1] = json!("OtherFlow");
                replacements.push((old, new));
            }
        }
        for (old, new) in replacements {
            reassign_node_id(&mut package, &old, &new);
            if selected == old {
                selected = new;
            }
        }
    }
    selected["package"] = if foreign {
        json!("foreign")
    } else {
        package["name"].clone()
    };
    member["target"][field] = selected;
    let clause = if other {
        add_minimal_main_protocol(&mut package)
    } else {
        clause_position(&package)
    };
    with_protocol_fairness_on(package, member, clause)
}

#[trace("TC-048", "FR-038-AC-98", "FR-038-AC-103")]
#[test]
fn fspec_typed_fairness_reader_vectors_match_owner_refusals() {
    let root = match std::env::var_os("FILAMENT_SPECIFICATION_DIR") {
        Some(root) => root,
        None if std::env::var_os("FSPEC_CONFORMANCE").is_none() => return,
        None => panic!("FILAMENT_SPECIFICATION_DIR required for owner conformance"),
    };
    let path = std::path::PathBuf::from(root)
        .join("proposals/checked-package-v2/temporal-fairness-target-vectors.json");
    let vectors: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let rows = vectors["reader_cases"].as_array().unwrap();
    assert_eq!(rows.len(), 11, "run every published strict-reader refusal");
    for vector in rows {
        let (package, fair) = instantiate_fairness_reader_vector(vector);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
            panic!("{} must refuse", vector["id"])
        };
        assert_eq!(
            serde_json::to_value(refusal.code).unwrap(),
            vector["expected"]["code"],
            "{}: {refusal:?}",
            vector["id"]
        );
        assert_eq!(
            serde_json::to_value(refusal.cause).unwrap(),
            vector["expected"]["cause"],
            "{}",
            vector["id"]
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            format!(
                "/semantic_graph/nodes/{fair}/body/operation/member{}",
                vector["expected"]["locus"].as_str().unwrap()
            ),
            "{}",
            vector["id"]
        );
    }
}

fn slot_application(
    package: &mut Value,
    form: &str,
    operation: &str,
    result: &Value,
    arguments: Value,
    member: Value,
) -> Value {
    let target = boolean_expression(package, "filament.op.boolean.not", &[]);
    let at = node_position_for_key(package, &target);
    let node = &mut package["semantic_graph"]["nodes"][at];
    node["semantic_form"] = json!(form);
    node["semantic_type"] = result.clone();
    node["body"]["operator"] = json!(form);
    node["body"]["operation"]["identity"] = json!(operation);
    node["body"]["operation"]["member"] = member;
    node["body"]["result_type"] = result.clone();
    node["body"]["arguments"] = arguments;
    target
}

fn set_recovery_predicate(package: &mut Value, compensation: usize, target: &Value) {
    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][12]["value"]["members"]
        [1]["value"] = json!({"term":"reference", "target":target});
}

fn slot_let_fixture(initializer_reads_local: bool) -> (Value, usize) {
    let (mut package, _, compensation) = package_with_admitted_compensation();
    let boolean = node_id(&family_key("aaaa"));
    let local = clause_parameter(&mut package, "slot_local", "8");
    let at = node_position_for_key(&package, &local);
    package["semantic_graph"]["nodes"][at]["semantic_type"] = boolean.clone();
    let initializer = if initializer_reads_local {
        json!({"term":"reference", "target":local})
    } else {
        json!({"term":"literal", "type":boolean, "value_kind":"boolean", "value":true})
    };
    let expression = slot_application(
        &mut package,
        "let",
        "filament.op.control.let",
        &boolean,
        json!([{"term":"binding", "name":"slot_local", "binder":local, "value":initializer}, {"term":"reference", "target":local}]),
        Value::Null,
    );
    set_recovery_predicate(&mut package, compensation, &expression);
    settle(&mut package);
    (package, compensation)
}

fn case_arm(member: &str, binders: &[Value], body: Value) -> Value {
    json!({"term":"binding", "name":member, "value":{"term":"aggregate", "members":[
        {"term":"aggregate", "members":binders.iter().map(|binder| json!({"term":"reference", "target":binder})).collect::<Vec<_>>()},
        body
    ]}})
}

fn slot_case_fixture() -> (Value, usize, Value, Value, Value, Value) {
    let (mut package, _, compensation) = package_with_admitted_compensation();
    let integer = node_id(&family_key("a3a3"));
    let boolean = node_id(&family_key("aaaa"));
    let shape = node_id("fixture/protocol-body/Shape");
    let two = node_id("fixture/protocol-body/two");
    let circle = node_id("fixture/protocol-body/circle");
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    nodes.push(owned_structural_node(json!({
        "node_id":shape, "schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"composite_type", "semantic_form":"union", "semantic_type":shape,
        "dependencies":[integer], "occurrences":[{"role":"declaration","ordinal":0}],
        "declaration":{"qualified_name":["Shape"]},
        "body":{"term":"aggregate","members":[
            {"term":"binding","name":"Circle","value":{"term":"aggregate","members":[{"term":"reference","target":integer}]}},
            {"term":"binding","name":"Empty","value":{"term":"aggregate","members":[]}}
        ]}
    }), source_owner(&fixture_source())));
    nodes.push(json!({
        "node_id":two, "schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"value", "semantic_form":"literal", "semantic_type":integer,
        "dependencies":[], "occurrences":[{"role":"expression","ordinal":0}],
        "body":{"term":"literal","type":integer,"value_kind":"integer","value":"2"}
    }));
    nodes.push(json!({
        "node_id":circle, "schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"value", "semantic_form":"union_value", "semantic_type":shape,
        "dependencies":[two], "occurrences":[{"role":"expression","ordinal":0}],
        "body":{"term":"aggregate","members":[{"term":"binding","name":"Circle","value":
            {"term":"aggregate","members":[{"term":"reference","target":two}]}}]}
    }));
    let arm_r = clause_parameter(&mut package, "arm_r", "0");
    let at = node_position_for_key(&package, &arm_r);
    package["semantic_graph"]["nodes"][at]["semantic_type"] = integer.clone();
    let case = slot_application(
        &mut package,
        "case",
        "filament.op.control.case",
        &integer,
        json!([
            {"term":"reference","target":circle},
            case_arm("Circle", std::slice::from_ref(&arm_r), json!({"term":"reference","target":arm_r})),
            case_arm("Empty", &[], json!({"term":"literal","type":integer,"value_kind":"integer","value":"0"}))
        ]),
        Value::Null,
    );
    let predicate = boolean_expression(
        &mut package,
        "filament.op.integer.ge",
        &[case.clone(), two.clone()],
    );
    set_recovery_predicate(&mut package, compensation, &predicate);
    settle_after_structural_rekey(&mut package);
    let compensation = protocol_position(&package, "compensation");
    (package, compensation, case, arm_r, circle, boolean)
}

#[trace("FR-038-AC-473")]
#[test]
fn recovery_case_arm_binder_is_local_to_its_arm_body() {
    let (package, _, case, binder, _, _) = slot_case_fixture();
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package) else {
        panic!("case arm binder must admit: {:?}", read(&package));
    };
    let case_id = checked_node_id(&case);
    let binder_id = checked_node_id(&binder);
    let Some(CheckedTerm::Application { arguments, .. }) = admitted.term(&case_id) else {
        panic!("admitted case body");
    };
    let [_, CheckedTerm::Binding { value: circle, .. }, CheckedTerm::Binding { value: empty, .. }] =
        arguments.as_slice()
    else {
        panic!("admitted case arms");
    };
    let CheckedTerm::Aggregate {
        members: circle, ..
    } = circle.as_ref()
    else {
        panic!("Circle arm");
    };
    let [CheckedTerm::Aggregate {
        members: binders, ..
    }, CheckedTerm::Reference { target: body }] = circle.as_slice()
    else {
        panic!("Circle binder and body");
    };
    assert_eq!(
        binders.as_slice(),
        &[CheckedTerm::Reference {
            target: binder_id.clone()
        }]
    );
    assert_eq!(body, &binder_id);
    let CheckedTerm::Aggregate { members: empty, .. } = empty.as_ref() else {
        panic!("Empty arm");
    };
    assert!(matches!(&empty[1], CheckedTerm::Literal { value, .. } if value.as_str() == Some("0")));
}

fn assert_recovery_case_binder_refusal(package: &Value, compensation: usize) {
    let CheckedPackageV2ReadResult::Refused(refusal) = read(package) else {
        panic!("out-of-scope case binder must refuse: {:?}", read(package));
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert_protocol_refusal_at(&refusal, package, compensation);
    let owner = checked_node_id(&package["semantic_graph"]["nodes"][compensation]["node_id"]);
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::BinderScope {name, stage, read, owner: actual})
        if name.as_ref() == "arm_r" && stage.as_ref() == "recovery"
            && read.as_ref() == "stage" && actual == &owner));
}

#[trace("FR-038-AC-473")]
#[test]
fn recovery_case_arm_binder_does_not_escape_to_the_outer_predicate() {
    let (mut package, compensation, _, binder, _, _) = slot_case_fixture();
    let predicate = package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][12]
        ["value"]["members"][1]["value"]["target"]
        .clone();
    let at = node_position_for_key(&package, &predicate);
    package["semantic_graph"]["nodes"][at]["body"]["arguments"][1]["target"] = binder;
    settle(&mut package);
    let compensation = protocol_position(&package, "compensation");
    assert_recovery_case_binder_refusal(&package, compensation);
}

#[trace("FR-038-AC-473")]
#[test]
fn recovery_case_arm_binder_does_not_escape_to_its_scrutinee() {
    let (mut package, _, case, binder, circle, _) = slot_case_fixture();
    let shape = package["semantic_graph"]["nodes"][node_position_for_key(&package, &circle)]
        ["semantic_type"]
        .clone();
    let integer = node_id(&family_key("a3a3"));
    let empty = node_id("fixture/protocol-body/case-empty-scrutinee");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id":empty, "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"value", "semantic_form":"union_value", "semantic_type":shape,
            "dependencies":[], "occurrences":[{"role":"expression","ordinal":0}],
            "body":{"term":"aggregate","members":[
                {"term":"binding","name":"Empty","value":{"term":"aggregate","members":[]}}
            ]}
        }));
    let union = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_tag"] == "composite_type" && node["semantic_form"] == "union")
        .expect("Shape union");
    package["semantic_graph"]["nodes"][union]["body"]["members"][0]["value"]["members"] =
        json!([{"term":"reference","target":shape}]);
    package["semantic_graph"]["nodes"][union]["dependencies"] = json!([shape]);
    package["semantic_graph"]["nodes"][union]["recursion_group"] = json!("case-recursive-union");
    let at = node_position_for_key(&package, &circle);
    package["semantic_graph"]["nodes"][at]["body"]["members"][0]["value"]["members"][0]["target"] =
        empty;
    let at = node_position_for_key(&package, &binder);
    package["semantic_graph"]["nodes"][at]["semantic_type"] = shape;
    let at = node_position_for_key(&package, &case);
    package["semantic_graph"]["nodes"][at]["body"]["arguments"][1]["value"]["members"][1] =
        json!({"term":"literal","type":integer,"value_kind":"integer","value":"1"});
    settle_after_structural_rekey(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "recursive Shape baseline must admit: {:?}",
        read(&package)
    );

    let at = node_position_for_key(&package, &case);
    package["semantic_graph"]["nodes"][at]["body"]["arguments"][0]["target"] = binder;
    settle(&mut package);
    let compensation = protocol_position(&package, "compensation");
    assert_recovery_case_binder_refusal(&package, compensation);
}

#[trace("FR-038-AC-473")]
#[test]
fn recovery_case_same_name_sibling_binders_remain_identity_distinct() {
    let (mut package, _, case, circle_binder, _, _) = slot_case_fixture();
    let integer = node_id(&family_key("a3a3"));
    let empty_binder = clause_parameter(&mut package, "arm_other", "0");
    let at = node_position_for_key(&package, &empty_binder);
    package["semantic_graph"]["nodes"][at]["semantic_type"] = integer.clone();
    package["semantic_graph"]["nodes"][at]["body"]["members"][0]["value"]["value"] = json!("arm_r");
    let union = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_tag"] == "composite_type" && node["semantic_form"] == "union")
        .expect("Shape union");
    package["semantic_graph"]["nodes"][union]["body"]["members"][1]["value"]["members"] =
        json!([{"term":"reference","target":integer}]);
    let at = node_position_for_key(&package, &case);
    package["semantic_graph"]["nodes"][at]["body"]["arguments"][2] = case_arm(
        "Empty",
        std::slice::from_ref(&empty_binder),
        json!({"term":"reference","target":empty_binder}),
    );
    settle_after_structural_rekey(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "same-name sibling binders must each admit in their own arm: {:?}",
        read(&package)
    );

    let at = node_position_for_key(&package, &case);
    package["semantic_graph"]["nodes"][at]["body"]["arguments"][2]["value"]["members"][1] =
        json!({"term":"reference","target":circle_binder});
    settle(&mut package);
    let compensation = protocol_position(&package, "compensation");
    assert_recovery_case_binder_refusal(&package, compensation);
}

#[trace("FR-038-AC-473")]
#[test]
fn recovery_case_shared_body_is_checked_under_each_arm_scope() {
    let (mut package, _, case, binder, _, _) = slot_case_fixture();
    let integer = node_id(&family_key("a3a3"));
    let shared = slot_application(
        &mut package,
        "binary",
        "filament.op.integer.add",
        &integer,
        json!([
            {"term":"reference","target":binder},
            {"term":"literal","type":integer,"value_kind":"integer","value":"0"}
        ]),
        Value::Null,
    );
    let at = node_position_for_key(&package, &case);
    for arm in [1, 2] {
        package["semantic_graph"]["nodes"][at]["body"]["arguments"][arm]["value"]["members"][1] =
            json!({"term":"reference","target":shared});
    }
    settle(&mut package);
    let compensation = protocol_position(&package, "compensation");
    assert_recovery_case_binder_refusal(&package, compensation);
}

#[trace("FR-038-AC-473")]
#[test]
fn recovery_case_local_cannot_launder_a_known_stage_binder_or_barred_state() {
    let (mut package, compensation, case, binder, circle, _) = slot_case_fixture();
    let boolean = node_id(&family_key("aaaa"));
    let former_predicate = package["semantic_graph"]["nodes"][compensation]["body"]["arguments"]
        [12]["value"]["members"][1]["value"]["target"]
        .clone();
    let known = package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][1]["value"]
        ["target"]
        .clone();
    let at = node_position_for_key(&package, &known);
    assert_eq!(
        package["semantic_graph"]["nodes"][at]["semantic_type"],
        boolean
    );
    let literal = node_id("fixture/protocol-body/case-boolean-payload");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id":literal, "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"value", "semantic_form":"literal", "semantic_type":boolean,
            "dependencies":[], "occurrences":[{"role":"expression","ordinal":0}],
            "body":{"term":"literal","type":boolean,"value_kind":"boolean","value":true}
        }));
    let union = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_tag"] == "composite_type" && node["semantic_form"] == "union")
        .expect("Shape union");
    package["semantic_graph"]["nodes"][union]["body"]["members"][0]["value"]["members"] =
        json!([{"term":"reference","target":boolean}]);
    package["semantic_graph"]["nodes"][union]["dependencies"] = json!([boolean]);
    let at = node_position_for_key(&package, &circle);
    package["semantic_graph"]["nodes"][at]["body"]["members"][0]["value"]["members"][0]["target"] =
        literal.clone();
    let at = node_position_for_key(&package, &binder);
    package["semantic_graph"]["nodes"][at]["semantic_type"] = boolean.clone();
    package["semantic_graph"]["nodes"][at]["body"]["members"][0]["value"]["value"] =
        json!("forward");
    let at = node_position_for_key(&package, &case);
    package["semantic_graph"]["nodes"][at]["semantic_type"] = boolean.clone();
    package["semantic_graph"]["nodes"][at]["body"]["result_type"] = boolean.clone();
    package["semantic_graph"]["nodes"][at]["body"]["arguments"][2]["value"]["members"][1] =
        json!({"term":"literal","type":boolean,"value_kind":"boolean","value":false});
    let at = node_position_for_key(&package, &former_predicate);
    package["semantic_graph"]["nodes"][at]["body"]["operation"]["identity"] =
        json!("filament.op.boolean.and");
    package["semantic_graph"]["nodes"][at]["body"]["arguments"][1]["target"] = literal;
    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][12]["value"]["members"]
        [1]["value"] = json!({"term":"reference","target":case});
    settle_after_structural_rekey(&mut package);
    let at = node_position_for_key(&package, &case);
    package["semantic_graph"]["nodes"][at]["body"]["arguments"][1]["value"]["members"][1] =
        json!({"term":"reference","target":binder});
    settle(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "same-name local Boolean binder must admit: {:?}",
        read(&package)
    );

    let at = node_position_for_key(&package, &case);
    package["semantic_graph"]["nodes"][at]["body"]["arguments"][1]["value"]["members"][1] =
        json!({"term":"reference","target":known});
    settle(&mut package);
    let compensation = protocol_position(&package, "compensation");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("known stage binder cannot be laundered by a same-name case local");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert_protocol_refusal_at(&refusal, &package, compensation);
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::BinderScope {name, stage, read, ..})
        if name.as_ref() == "forward" && stage.as_ref() == "recovery" && read.as_ref() == "stage"));

    let clause = clause_position(&package);
    let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let at = node_position_for_key(&package, &case);
    package["semantic_graph"]["nodes"][at]["body"]["arguments"][2]["value"]["members"][1] =
        json!({"term":"reference","target":over});
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("barred state read must refuse before binder scope");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible)
    );
    assert!(matches!(refusal.protocol_detail.as_deref(),
        Some(CheckedProtocolRefusalDetail::ModelStateRead {slot})
        if slot.as_ref() == "recovery.predicate"));
}

#[trace("FR-038-AC-465")]
#[test]
fn recovery_slot_let_body_reads_its_own_local_binder() {
    let (package, _) = slot_let_fixture(false);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );
}

#[trace("FR-038-AC-466")]
#[test]
fn recovery_slot_let_initializer_cannot_read_its_local_binder() {
    let (package, compensation) = slot_let_fixture(true);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("out-of-scope local must refuse")
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert!(
        matches!(refusal.protocol_detail.as_deref(), Some(CheckedProtocolRefusalDetail::BinderScope {name, stage, read, ..}) if name.as_ref()=="slot_local" && stage.as_ref()=="recovery" && read.as_ref()=="stage")
    );
    assert_eq!(
        refusal.locus,
        Some(
            serde_json::from_value(
                package["semantic_graph"]["nodes"][compensation]["node_id"].clone()
            )
            .unwrap()
        )
    );
}

#[trace("FR-038-AC-463")]
#[test]
fn role_accepts_a_selected_port_member_without_changing_legacy_roles() {
    let (package, document, _) = role_port_fixture();
    let result = crate::read_and_account(
        &canonical(&package),
        CheckedPackageReadLimits::bounded(),
        &evidence_with_document(&package, "test/families", &document),
    );
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "{result:?}"
    );
    assert!(matches!(
        read(&admitted_protocol_families()),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

#[trace("FR-038-AC-465")]
#[test]
fn recovery_slots_bind_sum_count_and_quantifier_parameters() {
    for operation in [
        "filament.op.collection.sum.integer",
        "filament.op.collection.count",
        "filament.op.collection.forall",
    ] {
        let (mut package, _, compensation) = package_with_admitted_compensation();
        let integer = node_id(&family_key("a3a3"));
        let boolean = node_id(&family_key("aaaa"));
        let local = clause_parameter(&mut package, "slot_item", "8");
        let at = node_position_for_key(&package, &local);
        package["semantic_graph"]["nodes"][at]["semantic_type"] = integer.clone();
        let mut sequence = package["semantic_graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| {
                node["node_tag"] == "composite_type" && node["semantic_form"] == "reference"
            })
            .unwrap()
            .clone();
        let sequence_type = node_id("fixture/protocol-body/slot-sequence");
        sequence["node_id"] = sequence_type.clone();
        sequence["semantic_form"] = json!("sequence");
        sequence["semantic_type"] = sequence_type.clone();
        sequence["body"] =
            json!({"term":"aggregate", "members":[{"term":"reference", "target":integer}]});
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(sequence);
        let literal =
            |n| json!({"term":"literal", "type":integer, "value_kind":"integer", "value":n});
        let source = slot_application(
            &mut package,
            "collection",
            "filament.op.collection.sequence",
            &sequence_type,
            json!([literal("1"), literal("2")]),
            Value::Null,
        );
        let predicate = slot_application(
            &mut package,
            "binary",
            "filament.op.integer.ge",
            &boolean,
            json!([{"term":"reference", "target":local},literal("0")]),
            Value::Null,
        );
        let is_sum = operation.ends_with("sum.integer");
        let is_quantifier = operation.ends_with("forall");
        let result_type = if is_quantifier { &boolean } else { &integer };
        let query = slot_application(
            &mut package,
            if is_quantifier {
                "quantify"
            } else {
                "collection"
            },
            operation,
            result_type,
            json!([{"term":"reference", "target":source}, {"term":"binding", "name":"slot_item", "value":{"term":"reference", "target":if is_sum {local} else {predicate}}}]),
            if is_quantifier {
                Value::Null
            } else {
                json!({"kind":"type_argument", "declaration":integer})
            },
        );
        let top = if is_quantifier {
            query
        } else {
            slot_application(
                &mut package,
                "binary",
                "filament.op.integer.ge",
                &boolean,
                json!([{"term":"reference", "target":query},literal("0")]),
                Value::Null,
            )
        };
        set_recovery_predicate(&mut package, compensation, &top);
        settle(&mut package);
        assert!(
            matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
            "{operation}: {:?}",
            read(&package)
        );
    }
}

#[trace("FR-038-AC-465", "FR-038-AC-466")]
#[test]
fn local_scope_is_nested_and_does_not_leak_through_a_shared_node() {
    let (mut package, compensation) = slot_let_fixture(false);
    let first = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|node| node["body"]["operation"]["identity"] == "filament.op.control.let")
        .unwrap();
    let outer = package["semantic_graph"]["nodes"][first]["body"]["arguments"][1]["target"].clone();
    let boolean = node_id(&family_key("aaaa"));
    let inner = clause_parameter(&mut package, "slot_inner", "9");
    let at = node_position_for_key(&package, &inner);
    package["semantic_graph"]["nodes"][at]["semantic_type"] = boolean.clone();
    let conjunction = boolean_expression(
        &mut package,
        "filament.op.boolean.and",
        &[outer.clone(), inner.clone()],
    );
    let inner_let = slot_application(
        &mut package,
        "let",
        "filament.op.control.let",
        &boolean,
        json!([{"term":"binding","name":"slot_inner","binder":inner,"value":{"term":"reference","target":outer}},{"term":"reference","target":conjunction}]),
        Value::Null,
    );
    package["semantic_graph"]["nodes"][first]["body"]["arguments"][1] =
        json!({"term":"reference","target":inner_let});
    settle(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );
    let let_id = package["semantic_graph"]["nodes"][first]["node_id"].clone();
    let outside = boolean_expression(&mut package, "filament.op.boolean.and", &[let_id, outer]);
    set_recovery_predicate(&mut package, compensation, &outside);
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("local cannot leak into a sibling")
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert!(
        matches!(refusal.protocol_detail.as_deref(),Some(CheckedProtocolRefusalDetail::BinderScope{name,stage,read,..}) if name.as_ref()=="slot_local" && stage.as_ref()=="recovery" && read.as_ref()=="stage")
    );
}

#[trace("FR-038-AC-466")]
#[test]
fn same_name_let_cannot_launder_a_forward_protocol_capture() {
    let (mut package, _, compensation) = package_with_admitted_compensation();
    let capture = &package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][5]
        ["value"]["members"][0];
    let binder = capture["members"][0]["value"]["target"].clone();
    let initializer = capture["members"][1]["value"].clone();
    let at = node_position_for_key(&package, &binder);
    let name =
        package["semantic_graph"]["nodes"][at]["body"]["members"][0]["value"]["value"].clone();
    let ty = package["semantic_graph"]["nodes"][at]["semantic_type"].clone();
    let expression = slot_application(
        &mut package,
        "let",
        "filament.op.control.let",
        &ty,
        json!([{"term":"binding","name":name,"binder":binder,"value":initializer},{"term":"reference","target":binder}]),
        Value::Null,
    );
    package["semantic_graph"]["nodes"][compensation]["body"]["arguments"][5]["value"]["members"]
        [0]["members"][1]["value"] = json!({"term":"reference","target":expression});
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("a self/forward capture is not an expression-local variable")
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert!(
        matches!(refusal.protocol_detail.as_deref(),Some(CheckedProtocolRefusalDetail::BinderScope{stage,read,..}) if stage.as_ref()=="registration-capture" && read.as_ref()=="forward")
    );
}

#[trace("FR-038-AC-466")]
#[test]
fn unused_local_binding_does_not_hide_barred_initializer_model_state() {
    let (mut package, _, compensation) = package_with_admitted_compensation();
    let clause = clause_position(&package);
    let over = package["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let boolean = node_id(&family_key("aaaa"));
    let shadow = clause_parameter(&mut package, "over", "9");
    let expression = slot_application(
        &mut package,
        "let",
        "filament.op.control.let",
        &boolean,
        json!([{"term":"binding","name":"over","binder":shadow,"value":{"term":"reference","target":over}},{"term":"literal","type":boolean,"value_kind":"boolean","value":true}]),
        Value::Null,
    );
    set_recovery_predicate(&mut package, compensation, &expression);
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("barred model-state read must refuse before binder scope")
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
    assert!(
        matches!(refusal.protocol_detail.as_deref(),Some(CheckedProtocolRefusalDetail::ModelStateRead{slot}) if slot.as_ref()=="recovery.predicate")
    );
}

fn read_port(package: &Value, document: &Value) -> CheckedPackageV2ReadResult {
    crate::read_and_account(
        &canonical(package),
        CheckedPackageReadLimits::bounded(),
        &evidence_with_document(package, "test/families", document),
    )
}

#[trace("FR-038-AC-464")]
#[test]
fn port_roles_refuse_wrong_selected_identity_and_member_kind() {
    let (package, document, role) = role_port_fixture();
    for (package_name, node) in [
        ("other/package", "ix://test/families/PumpOutlet"),
        ("test/families", "ix://test/families/Account"),
        ("test/families", "ix://test/families/PortNamedPart"),
        ("test/families", "ix://test/families/PortNamedConnection"),
        ("test/families", "not-a-declaration"),
    ] {
        let mut wrong = package.clone();
        let group =
            &mut wrong["semantic_graph"]["nodes"][role]["body"]["arguments"][2]["value"]["members"];
        group[0]["value"]["value"] = json!(package_name);
        group[1]["value"]["value"] = json!(node);
        settle(&mut wrong);
        let CheckedPackageV2ReadResult::Refused(refusal) = read_port(&wrong, &document) else {
            panic!("invalid member must refuse")
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidModelBinding,
            "{refusal:?}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MalformedDeclaration)
        );
        assert_protocol_refusal_at(&refusal, &wrong, role);
        assert!(
            matches!(refusal.protocol_detail.as_deref(),Some(CheckedProtocolRefusalDetail::ModelMember{package,node:actual}) if package.as_ref()==package_name && actual.as_ref()==node)
        );
    }
}

#[trace("FR-038-AC-464")]
#[test]
fn role_member_group_is_closed_nonempty_and_selection_checks_precede_member_checks() {
    let (package, document, role) = role_port_fixture();
    let original =
        package["semantic_graph"]["nodes"][role]["body"]["arguments"][2]["value"].clone();
    for variant in 0..7 {
        let mut wrong = package.clone();
        let member = &mut wrong["semantic_graph"]["nodes"][role]["body"]["arguments"][2]["value"];
        match variant {
            0 | 1 => member["members"][variant]["value"]["value"] = json!(""),
            2 => member["members"]
                .as_array_mut()
                .unwrap()
                .push(original["members"][0].clone()),
            3 => member["members"] = json!([]),
            4 => member["members"].as_array_mut().unwrap().reverse(),
            5 => member["members"][0]["value"]["value"] = json!(7),
            6 => *member = json!({"term":"reference","target":node_id(&family_key("1515"))}),
            _ => unreachable!(),
        }
        settle(&mut wrong);
        let CheckedPackageV2ReadResult::Refused(refusal) = read_port(&wrong, &document) else {
            panic!("invalid member layout {variant}")
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::MalformedWire,
            "{variant}: {refusal:?}"
        );
    }
    for (identity, code, cause) in [
        (
            "test/families",
            CheckedPackageRefusalCode::InvalidModelBinding,
            CheckedPackageRefusalCause::MalformedDeclaration,
        ),
        (
            "missing/model",
            CheckedPackageRefusalCode::MissingDeclaration,
            CheckedPackageRefusalCause::MissingSelection,
        ),
    ] {
        let mut wrong = package.clone();
        wrong["semantic_graph"]["nodes"][role]["body"]["arguments"][0]["value"] = json!({"term":"literal","type":node_id(&family_key("a1a1")),"value_kind":"text","value":identity});
        settle(&mut wrong);
        let CheckedPackageV2ReadResult::Refused(refusal) = read_port(&wrong, &document) else {
            panic!("a whole-model role cannot carry a member")
        };
        assert_eq!(refusal.code, code);
        assert_eq!(refusal.cause, Some(cause));
        assert_protocol_refusal_at(&refusal, &wrong, role);
    }
}

#[trace("FR-038-AC-463")]
#[test]
fn port_member_borrowed_read_and_typed_writer_preserve_the_exact_pair() {
    let (package, document, role) = role_port_fixture();
    let CheckedPackageV2ReadResult::Admitted(admitted) = read_port(&package, &document) else {
        panic!("Port role admits")
    };
    let id: CheckedNodeId =
        serde_json::from_value(package["semantic_graph"]["nodes"][role]["node_id"].clone())
            .unwrap();
    assert_eq!(
        admitted.protocol_role_model_member(&id),
        Some(("test/families", "ix://test/families/PumpOutlet"))
    );
    let encoded = filament_contract_model::encode_checked_package_v2(
        admitted.name(),
        admitted.lock(),
        &admitted.graph().to_owned_wire(),
        filament_contract_model::CheckedPackageSourceCorrespondenceRef {
            source_map: admitted.source_map(),
            refinement_step_rows: admitted.refinement_step_rows(),
        },
        filament_contract_model::CheckedPackageSidecarsRef {
            checked_term_data: admitted.checked_term_data(),
            temporal_bindings: admitted.temporal_bindings(),
            temporal_clause_names: admitted.temporal_clause_names(),
            claim_names: admitted.claim_names(),
            schedulability_claims: admitted.schedulability_claim_rows(),
            operation_effects: admitted.operation_effect_rows(),
            operation_bodies: admitted.operation_body_rows(),
        },
        admitted.capability_report(),
        admitted.diagnostics(),
        filament_canonical::Limits::new(1 << 24),
    )
    .unwrap();
    let CheckedPackageV2ReadResult::Admitted(again) = crate::read_and_account(
        &encoded,
        CheckedPackageReadLimits::bounded(),
        &evidence_with_document(&package, "test/families", &document),
    ) else {
        panic!("typed re-encoding admits")
    };
    assert_eq!(admitted, again);
    assert_eq!(
        again.protocol_role_model_member(&id),
        admitted.protocol_role_model_member(&id)
    );
    let mut legacy = package.clone();
    legacy["semantic_graph"]["nodes"][role]["body"]["arguments"]
        .as_array_mut()
        .unwrap()
        .pop();
    settle(&mut legacy);
    let CheckedPackageV2ReadResult::Admitted(legacy_read) = read_port(&legacy, &document) else {
        panic!("two-argument role stays valid")
    };
    assert_eq!(legacy_read.protocol_role_model_member(&id), None);
    legacy["semantic_graph"]["nodes"][role]["body"]["arguments"][0]["value"] = json!({"term":"literal","type":node_id(&family_key("a1a1")),"value_kind":"text","value":"test/families"});
    settle(&mut legacy);
    assert!(matches!(
        read_port(&legacy, &document),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

/// The protocol step's position tables, binder scopes, slot walks and
/// compensation checks are charged at protocol loci before they are made
/// (FR-038-AC-504).
#[trace("TC-472", "FR-038-AC-504")]
#[test]
fn protocol_step_tables_and_walks_are_charged_to_the_read_budget() {
    let (package, ..) = decision_fact_fixture();
    let bytes = canonical(&package);
    let evidence = evidence_for(&package);
    let result = filament_contract_model::CheckedPackageV2::read_with_budget_bounded(
        &bytes,
        CheckedPackageReadLimits::bounded(),
        &evidence,
        &filament_contract_model::exact_fixture::bounds(),
        &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
    );
    assert!(matches!(
        &result,
        filament_contract_model::CheckedPackageV2BudgetedReadResult::Admitted(_)
    ), "protocol step tables are admitted with unbounded storage: {result:?}; population bounds: {:?}; requirement items: {:?}", package["checked_term_data"]["clause_population_bounds"], package["requirement_items"]);
}

fn boundary_binding(package: &Value, role: usize, text: Value) -> Value {
    let mut literal = package["semantic_graph"]["nodes"][role]["body"]["arguments"][2]["value"]
        ["members"][0]["value"]
        .clone();
    literal["value"] = text;
    json!({"term":"binding","name":"boundary","value":literal})
}

fn role_arguments(package: &mut Value, role: usize) -> &mut Vec<Value> {
    package["semantic_graph"]["nodes"][role]["body"]["arguments"]
        .as_array_mut()
        .unwrap()
}

#[trace("FR-038-AC-564")]
#[test]
fn observe_only_role_boundary_admits_and_round_trips_after_the_member() {
    let (package, document, role) = role_port_fixture();
    let id: CheckedNodeId =
        serde_json::from_value(package["semantic_graph"]["nodes"][role]["node_id"].clone())
            .unwrap();
    // A role on a Port with `boundary` last (after `model_member`), then a role
    // without a member that carries `boundary` directly after `replication`.
    let mut with_member = package.clone();
    let boundary = boundary_binding(&package, role, json!("observe-only"));
    role_arguments(&mut with_member, role).push(boundary.clone());
    let mut without_member = package.clone();
    role_arguments(&mut without_member, role).pop();
    role_arguments(&mut without_member, role).push(boundary);
    settle(&mut with_member);
    settle(&mut without_member);
    for (variant, candidate) in [("member", &with_member), ("bare", &without_member)] {
        let CheckedPackageV2ReadResult::Admitted(admitted) = read_port(candidate, &document) else {
            panic!("{variant}: observe-only role admits")
        };
        assert_eq!(
            admitted.protocol_role_boundary(&id),
            Some(filament_contract_model::CheckedProtocolBoundary::ObserveOnly)
        );
        assert_eq!(
            admitted.protocol_role_model_member(&id).is_some(),
            variant == "member"
        );
        let encoded = filament_contract_model::encode_checked_package_v2(
            admitted.name(),
            admitted.lock(),
            &admitted.graph().to_owned_wire(),
            filament_contract_model::CheckedPackageSourceCorrespondenceRef {
                source_map: admitted.source_map(),
                refinement_step_rows: admitted.refinement_step_rows(),
            },
            filament_contract_model::CheckedPackageSidecarsRef {
                checked_term_data: admitted.checked_term_data(),
                temporal_bindings: admitted.temporal_bindings(),
                temporal_clause_names: admitted.temporal_clause_names(),
                claim_names: admitted.claim_names(),
                schedulability_claims: admitted.schedulability_claim_rows(),
                operation_effects: admitted.operation_effect_rows(),
                operation_bodies: admitted.operation_body_rows(),
            },
            admitted.capability_report(),
            admitted.diagnostics(),
            filament_canonical::Limits::new(1 << 24),
        )
        .unwrap();
        let CheckedPackageV2ReadResult::Admitted(again) = crate::read_and_account(
            &encoded,
            CheckedPackageReadLimits::bounded(),
            &evidence_with_document(candidate, "test/families", &document),
        ) else {
            panic!("{variant}: typed re-encoding admits")
        };
        assert_eq!(admitted, again);
        assert_eq!(
            again.protocol_role_boundary(&id),
            Some(filament_contract_model::CheckedProtocolBoundary::ObserveOnly)
        );
    }
    // A role written without `observe` carries no boundary.
    let CheckedPackageV2ReadResult::Admitted(plain) = read_port(&package, &document) else {
        panic!("unmarked role admits")
    };
    assert_eq!(plain.protocol_role_boundary(&id), None);
}

#[trace("FR-038-AC-565")]
#[test]
fn role_boundary_refuses_unknown_text_and_misplaced_member_malformed_wire() {
    let (package, document, role) = role_port_fixture();
    let valid = boundary_binding(&package, role, json!("observe-only"));
    for (variant, mutate) in [
        ("unknown text", 0),
        ("empty text", 1),
        ("non-text value", 2),
        ("before replication", 3),
        ("before model_member", 4),
        ("repeated", 5),
        ("unknown text without member", 6),
        ("non-text value without member", 7),
    ] {
        let mut wrong = package.clone();
        let arguments = role_arguments(&mut wrong, role);
        match mutate {
            0 => arguments.push(boundary_binding(&package, role, json!("observe"))),
            1 => arguments.push(boundary_binding(&package, role, json!(""))),
            2 => arguments.push(boundary_binding(&package, role, json!(7))),
            3 => arguments.insert(1, valid.clone()),
            4 => arguments.insert(2, valid.clone()),
            5 => {
                arguments.push(valid.clone());
                arguments.push(valid.clone());
            }
            6 => {
                arguments.pop();
                arguments.push(boundary_binding(&package, role, json!("observe")));
            }
            7 => {
                arguments.pop();
                arguments.push(boundary_binding(&package, role, json!(7)));
            }
            _ => unreachable!(),
        }
        settle(&mut wrong);
        let CheckedPackageV2ReadResult::Refused(refusal) = read_port(&wrong, &document) else {
            panic!("{variant}: must refuse")
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::MalformedWire,
            "{variant}: {refusal:?}"
        );
        assert_eq!(refusal.cause, None, "{variant}");
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("/semantic_graph/nodes/{role}").as_str()),
            "{variant}: {refusal:?}"
        );
    }
}

/// A text literal `text`, typed as the first text literal the package holds.
fn any_text_literal(package: &Value, text: Value) -> Value {
    fn find(value: &Value) -> Option<Value> {
        match value {
            Value::Object(map) => {
                if map.get("term").and_then(Value::as_str) == Some("literal")
                    && map.get("value_kind").and_then(Value::as_str) == Some("text")
                {
                    return Some(value.clone());
                }
                map.values().find_map(find)
            }
            Value::Array(items) => items.iter().find_map(find),
            _ => None,
        }
    }
    let mut literal = find(&package["semantic_graph"]).expect("a text literal");
    literal["value"] = text;
    literal
}

/// Appends the `boundary` binding with `text` as the last argument of `position`.
fn mark_boundary(package: &mut Value, position: usize, text: Value) {
    let binding = json!({
        "term": "binding", "name": "boundary", "value": any_text_literal(package, text)
    });
    package["semantic_graph"]["nodes"][position]["body"]["arguments"]
        .as_array_mut()
        .expect("arguments")
        .push(binding);
}

fn id_at(package: &Value, position: usize) -> CheckedNodeId {
    checked_node_id(&package["semantic_graph"]["nodes"][position]["node_id"])
}

/// The refusal of `package`, asserted to be the observe-only boundary refusal
/// at `position` for `action` naming `boundary`.
fn assert_observe_only_refusal(
    package: &Value,
    position: usize,
    action: &str,
    boundary: &CheckedNodeId,
) {
    let CheckedPackageV2ReadResult::Refused(refusal) = read(package) else {
        panic!("{action} behind an observe-only boundary must refuse")
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::IllTyped,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}").as_str()),
        "{action}"
    );
    assert!(
        matches!(refusal.protocol_detail.as_deref(),
            Some(CheckedProtocolRefusalDetail::ObserveOnlyBoundary { action: found, boundary: node })
                if found.as_ref() == action && node == boundary),
        "{action}: {:?}",
        refusal.protocol_detail
    );
}

/// A `recommend` control: the admitted `attempt` without its `ordering`.
fn package_with_admitted_recommend() -> (Value, usize) {
    let (mut package, root, _) = package_with_admitted_attempt();
    let body = &mut package["semantic_graph"]["nodes"][root]["body"];
    body["operation"]["member"]["operator"] = json!("recommend");
    body["arguments"]
        .as_array_mut()
        .expect("arguments")
        .remove(2);
    settle(&mut package);
    (package, root)
}

#[trace("FR-038-AC-566")]
#[test]
fn recommend_control_admits_with_the_attempt_checks_and_without_ordering() {
    let (package, root) = package_with_admitted_recommend();
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );
    // Its contracts, references and constraint check as an attempt's do.
    let mut wrong_contract = package.clone();
    wrong_contract["semantic_graph"]["nodes"][root]["body"]["arguments"][2]["value"]["members"] = json!([{"term": "reference", "target": package["semantic_graph"]["nodes"][root]["body"]["arguments"][1]["value"]["target"]}]);
    settle(&mut wrong_contract);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_contract) else {
        panic!("a recommend contract must be a state clause of the anchor")
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    // An `ordering` member belongs to `attempt` only.
    let mut ordered = package.clone();
    ordered["semantic_graph"]["nodes"][root]["body"]["arguments"]
        .as_array_mut()
        .expect("arguments")
        .insert(
            2,
            json!({"term": "binding", "name": "ordering", "value": {"term": "aggregate", "members": []}}),
        );
    settle(&mut ordered);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&ordered) else {
        panic!("recommend has no ordering")
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
}

/// FR-038-AC-566: the `contracts` and `related` sets of a `recommend` are
/// canonical, as an `attempt`'s are.
#[trace("FR-038-AC-566")]
#[test]
fn recommend_contracts_and_related_refuse_a_noncanonical_set() {
    let (package, root) = package_with_admitted_recommend();
    let contract = package["semantic_graph"]["nodes"][root]["body"]["arguments"][2]["value"]
        ["members"][0]
        .clone();
    let mut contracts = package.clone();
    contracts["semantic_graph"]["nodes"][root]["body"]["arguments"][2]["value"]["members"] =
        json!([contract.clone(), contract]);
    settle(&mut contracts);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&contracts) else {
        panic!("a repeated contract is a noncanonical set")
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{root}").as_str())
    );

    let role =
        package["semantic_graph"]["nodes"][protocol_position(&package, "role")]["node_id"].clone();
    let record = json!({"term": "aggregate", "members": [
        {"term": "binding", "name": "relationship", "value": {"term": "reference", "target": role}},
        {"term": "binding", "name": "from", "value": {"term": "reference", "target": role}},
        {"term": "binding", "name": "to", "value": {"term": "reference", "target": role}}
    ]});
    let mut related = package;
    related["semantic_graph"]["nodes"][root]["body"]["arguments"][4]["value"]["members"] =
        json!([record.clone(), record]);
    settle(&mut related);
    let key = related["semantic_graph"]["nodes"][root]["node_id"].clone();
    assert_eq!(
        read(&related),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{root}"),
            None,
            &key,
        )
    );
}

/// `package_with_admitted_attempt` with its `contracts` set listing the
/// operation's precondition and two postconditions (the shape of the SB
/// two-location read-modify-write attempt: three contracts), with the node
/// ids of the set in the order `order` names them.
fn attempt_with_three_contracts(order: [usize; 3]) -> (Value, usize, Vec<Value>) {
    let (mut package, root, _) = package_with_admitted_attempt();
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let precondition = nodes
        .iter()
        .find(|node| {
            node["semantic_form"] == "state_clause"
                && node["body"]["operation"]["member"]["clause"] == "precondition"
        })
        .expect("precondition")
        .clone();
    let mut ids = vec![precondition["node_id"].clone()];
    for name in ["post-a", "post-b"] {
        let mut postcondition = precondition.clone();
        postcondition["body"]["operation"]["member"]["clause"] = json!("postcondition");
        let segments = postcondition["node_id"]["path"]
            .as_array_mut()
            .expect("path");
        let last = segments.len() - 1;
        let renamed = format!("{}-{name}", segments[last].as_str().unwrap_or("clause"));
        segments[last] = json!(renamed);
        ids.push(postcondition["node_id"].clone());
        nodes.push(postcondition);
    }
    ids.sort_by_key(|id| id.to_string());
    let members: Vec<Value> = order
        .iter()
        .map(|&at| json!({"term": "reference", "target": ids[at]}))
        .collect();
    package["semantic_graph"]["nodes"][root]["body"]["arguments"][3]["value"]["members"] =
        json!(members);
    settle(&mut package);
    (package, root, ids)
}

/// FR-038-AC-596: a reference set is ordered by structural node-id order of its
/// targets, so the three-contract attempt of the SB two-location
/// read-modify-write admits; an out-of-order set and a repeated target
/// still refuse `invalid_semantic_graph` at the node.
#[trace("TC-048", "FR-038-AC-596")]
#[test]
fn reference_sets_compare_by_resolved_structural_key() {
    let (package, root, _) = attempt_with_three_contracts([0, 1, 2]);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );
    for (what, order) in [
        ("a set out of structural order", [0, 2, 1]),
        ("a reversed set", [2, 1, 0]),
        ("a repeated target", [0, 1, 1]),
        ("a repeated first target", [0, 0, 1]),
    ] {
        let (package, root, _) = attempt_with_three_contracts(order);
        let key = package["semantic_graph"]["nodes"][root]["node_id"].clone();
        assert_eq!(
            read(&package),
            refusal_at_id(
                CheckedPackageRefusalCode::InvalidSemanticGraph,
                &format!("/semantic_graph/nodes/{root}"),
                None,
                &key,
            ),
            "{what}"
        );
    }
    let _ = root;
}

/// Reverses resolved graph positions before the fixture writer allocates
/// node-local operand slots. Foreign package positions belong to another graph.
fn reverse_reference_set_graph(package: &mut Value) {
    fn remap(value: &mut Value, count: usize) {
        match value {
            Value::Array(items) => {
                for item in items {
                    remap(item, count);
                }
            }
            Value::Object(object) => {
                if object.contains_key("package") && object.contains_key("node") {
                    return;
                }
                if object.len() == 1 {
                    if let Some(position) = object.get("node").and_then(Value::as_u64) {
                        object.insert(
                            "node".into(),
                            json!(count - 1 - usize::try_from(position).expect("position")),
                        );
                        return;
                    }
                }
                for item in object.values_mut() {
                    remap(item, count);
                }
            }
            _ => {}
        }
    }
    assert!(package["semantic_graph"].get("operand_rows").is_none());
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let count = nodes.len();
    nodes.reverse();
    remap(package, count);
    settle(package);
}

/// FSpec FR-322-AC-95 permits a reversed graph. Reference-set order follows
/// resolved structural keys, so reversing graph positions preserves admission.
#[trace("TC-048", "FR-038-AC-596")]
#[test]
fn reference_sets_admit_a_reversed_graph() {
    let (mut package, _, _) = attempt_with_three_contracts([0, 1, 2]);
    reverse_reference_set_graph(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );
}

fn operand_bearing_visible_set(operator: &str) -> (Value, usize) {
    let (mut package, _) = protocol_holder_case(operator);
    let holder = holder_position(&package);
    let (low, high) = boolean_atoms(&mut package);
    // Graph positions deliberately disagree with the atoms' structural order.
    // Their flat IDs have no index operands to remap when the two rows move.
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let count = nodes.len();
    nodes.swap(count - 2, count - 1);
    // The first member encounters high before low. Its second operand is
    // structurally smaller, but gets the later node-local wire slot.
    let first = boolean_expression(
        &mut package,
        "filament.op.boolean.and",
        &[high.clone(), low.clone()],
    );
    let second = boolean_expression(
        &mut package,
        "filament.op.boolean.and",
        &[high.clone(), high.clone()],
    );
    let low_position = node_position_for_key(&package, &low);
    let high_position = node_position_for_key(&package, &high);
    for (target, right) in [(&first, low_position), (&second, high_position)] {
        let key = structural_id(
            package["name"].as_str().expect("package name"),
            vec![
                json!("expression"),
                json!("binary"),
                json!("filament.op.boolean.and"),
                json!({"node": high_position}),
                json!({"node": right}),
            ],
            0,
        );
        reassign_node_id(&mut package, target, &key);
    }
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let visible = nodes[nodes.len() - 2..]
        .iter()
        .map(|node| json!({"term":"reference", "target":node["node_id"]}))
        .collect::<Vec<_>>();
    package["semantic_graph"]["nodes"][holder]["body"]["arguments"][1]["value"]["members"] =
        json!(visible);
    settle(&mut package);
    (package, holder)
}

#[trace("TC-048", "FR-038-AC-596")]
#[test]
fn reference_sets_operand_keys_admit_despite_wire_slot_order() {
    for operator in ["choice", "repeat"] {
        let (package, holder) = operand_bearing_visible_set(operator);
        let CheckedPackageV2ReadResult::Admitted(admitted) = read(&package) else {
            panic!("{operator}: {:?}", read(&package));
        };
        let CheckedTerm::Application { arguments, .. } = &admitted
            .graph()
            .node(holder)
            .expect("graph position exists")
            .to_owned_wire()
            .body
        else {
            panic!("control application")
        };
        let CheckedTerm::Binding { value, .. } = &arguments[1] else {
            panic!("visible binding")
        };
        let CheckedTerm::Aggregate { members, .. } = value.as_ref() else {
            panic!("visible set")
        };
        let [CheckedTerm::Reference { target: first }, CheckedTerm::Reference { target: second }] =
            members.as_slice()
        else {
            panic!("two visible references")
        };
        assert!(
            first > second,
            "wire operand slots must disagree with structural order: {first:?}, {second:?}"
        );
        let first_key = admitted
            .resolve_node_held(holder, first)
            .expect("first resolved key");
        let second_key = admitted
            .resolve_node_held(holder, second)
            .expect("second resolved key");
        assert!(
            first_key < second_key,
            "resolved structural keys must be strictly ascending"
        );
        let mut reversed = package;
        reverse_reference_set_graph(&mut reversed);
        assert!(
            matches!(read(&reversed), CheckedPackageV2ReadResult::Admitted(_)),
            "reversed {operator}: {:?}",
            read(&reversed)
        );
    }
}

#[trace("TC-048", "FR-038-AC-596")]
#[test]
fn reference_sets_choice_repeat_visible_refuse_order_and_duplicates() {
    for operator in ["choice", "repeat"] {
        let (package, holder) = operand_bearing_visible_set(operator);
        for duplicate in [false, true] {
            let mut wrong = package.clone();
            let members = wrong["semantic_graph"]["nodes"][holder]["body"]["arguments"][1]["value"]
                ["members"]
                .as_array_mut()
                .expect("visible");
            if duplicate {
                members[1] = members[0].clone();
            } else {
                members.swap(0, 1);
            }
            settle(&mut wrong);
            let key = wrong["semantic_graph"]["nodes"][holder]["node_id"].clone();
            assert_eq!(
                read(&wrong),
                refusal_at_id(
                    CheckedPackageRefusalCode::InvalidSemanticGraph,
                    &format!("/semantic_graph/nodes/{holder}"),
                    None,
                    &key
                ),
                "{operator}, duplicate={duplicate}"
            );
        }
    }
}

#[trace("TC-048", "FR-038-AC-596")]
#[test]
fn reference_sets_fairness_prepass_preserves_temporal_precedence() {
    let (package, fair, _) = admitted_protocol_fairness_case("parallel_branch");
    let clause = clause_position(&package);
    let mut wrong = package;
    let requirements = wrong["semantic_graph"]["nodes"][clause]["body"]["arguments"][7]["value"]
        ["members"]
        .as_array_mut()
        .expect("requirements");
    requirements.push(requirements[0].clone());
    settle(&mut wrong);
    let key = wrong["semantic_graph"]["nodes"][clause]["node_id"].clone();
    assert_eq!(
        read(&wrong),
        refusal_at_id(
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            &format!("/semantic_graph/nodes/{clause}"),
            None,
            &key
        )
    );
    wrong["semantic_graph"]["nodes"][fair]["body"]["operation"]["member"]["target"]["branch"] =
        json!("absent");
    settle(&mut wrong);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong) else {
        panic!("combined defects refuse")
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{fair}/body/operation/member/target/branch").as_str())
    );
}

#[trace("FR-038-AC-567")]
#[test]
fn control_boundary_admits_after_the_layout_and_refuses_unknown_text() {
    let (package, root) = package_with_admitted_recommend();
    let mut marked = package.clone();
    mark_boundary(&mut marked, root, json!("observe-only"));
    settle(&mut marked);
    assert_eq!(
        marked["semantic_graph"]["nodes"][root]["node_id"],
        package["semantic_graph"]["nodes"][root]["node_id"],
        "the mark is part of the body and not of the node id"
    );
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&marked) else {
        panic!("an observe-only recommend admits: {:?}", read(&marked))
    };
    // The typed writer re-encodes the mark and the readback is equal.
    let encoded = filament_contract_model::encode_checked_package_v2(
        admitted.name(),
        admitted.lock(),
        &admitted.graph().to_owned_wire(),
        filament_contract_model::CheckedPackageSourceCorrespondenceRef {
            source_map: admitted.source_map(),
            refinement_step_rows: admitted.refinement_step_rows(),
        },
        filament_contract_model::CheckedPackageSidecarsRef {
            checked_term_data: admitted.checked_term_data(),
            temporal_bindings: admitted.temporal_bindings(),
            temporal_clause_names: admitted.temporal_clause_names(),
            claim_names: admitted.claim_names(),
            schedulability_claims: admitted.schedulability_claim_rows(),
            operation_effects: admitted.operation_effect_rows(),
            operation_bodies: admitted.operation_body_rows(),
        },
        admitted.capability_report(),
        admitted.diagnostics(),
        filament_canonical::Limits::new(1 << 24),
    )
    .unwrap();
    let CheckedPackageV2ReadResult::Admitted(again) = crate::read_and_account(
        &encoded,
        CheckedPackageReadLimits::bounded(),
        &evidence_for(&marked),
    ) else {
        panic!("typed re-encoding admits")
    };
    assert_eq!(admitted, again);
    for (variant, text) in [
        ("unknown text", json!("observe")),
        ("empty text", json!("")),
        ("non-text value", json!(7)),
    ] {
        let mut wrong = package.clone();
        mark_boundary(&mut wrong, root, text);
        settle(&mut wrong);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong) else {
            panic!("{variant}: must refuse")
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::MalformedWire,
            "{variant}"
        );
        assert_eq!(refusal.cause, None, "{variant}");
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("/semantic_graph/nodes/{root}").as_str()),
            "{variant}"
        );
    }
    // Not last, and repeated.
    let mut before = marked.clone();
    let arguments = before["semantic_graph"]["nodes"][root]["body"]["arguments"]
        .as_array_mut()
        .expect("arguments");
    let last = arguments.pop().expect("boundary");
    arguments.insert(0, last);
    settle(&mut before);
    let mut twice = marked.clone();
    mark_boundary(&mut twice, root, json!("observe-only"));
    settle(&mut twice);
    for (variant, wrong) in [("first", before), ("repeated", twice)] {
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong) else {
            panic!("{variant}: must refuse")
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::MalformedWire,
            "{variant}"
        );
    }
}

#[trace("FR-038-AC-567")]
#[test]
fn repeat_without_test_carries_the_boundary_in_its_test_place() {
    let (mut package, _) = protocol_holder_case("repeat");
    let holder = holder_position(&package);
    let CheckedPackageV2ReadResult::Admitted(_) = read(&package) else {
        panic!("the repeat fixture admits: {:?}", read(&package))
    };
    mark_boundary(&mut package, holder, json!("observe-only"));
    settle(&mut package);
    assert!(
        matches!(read(&package), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&package)
    );
}

#[trace("FR-038-AC-568")]
#[test]
fn role_observe_only_refuses_the_attempt_it_performs() {
    let (package, root, _) = package_with_admitted_attempt();
    let role = protocol_position(&package, "role");
    let mut marked = package.clone();
    mark_boundary(&mut marked, role, json!("observe-only"));
    settle(&mut marked);
    let boundary = id_at(&marked, role);
    assert_observe_only_refusal(&marked, root, "attempt", &boundary);
    // The same package admits with the mark removed.
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

#[trace("FR-038-AC-568")]
#[test]
fn control_observe_only_marks_itself_and_the_controls_below() {
    // The attempt carrying the mark is behind its own boundary.
    let (package, root, _) = package_with_admitted_attempt();
    let mut itself = package.clone();
    mark_boundary(&mut itself, root, json!("observe-only"));
    settle(&mut itself);
    let own = id_at(&itself, root);
    assert_observe_only_refusal(&itself, root, "attempt", &own);

    // A sequence holds an attempt and its effect: the mark reaches both, and
    // the first in node-key order is the refusal.
    let (package, effect, _) = package_with_admitted_effect();
    let attempt = effect - 1;
    let sequence = protocol_position(&package, "control");
    let mut region = package.clone();
    mark_boundary(&mut region, sequence, json!("observe-only"));
    settle(&mut region);
    let boundary = id_at(&region, sequence);
    let first = if id_at(&region, attempt) < id_at(&region, effect) {
        (attempt, "attempt")
    } else {
        (effect, "effect")
    };
    assert_observe_only_refusal(&region, first.0, first.1, &boundary);

    // An outer and an inner mark name the innermost control: the attempt
    // carrying its own mark under the marked sequence names itself.
    let mut inner = region.clone();
    mark_boundary(&mut inner, attempt, json!("observe-only"));
    settle(&mut inner);
    assert_observe_only_refusal(&inner, attempt, "attempt", &id_at(&inner, attempt));
}

/// A `send` on a channel from the first role to a second role `Auditor`:
/// returns the package, the send, the `from` role and the `to` role.
fn package_with_two_role_send() -> (Value, usize, usize, usize) {
    let (package, send, channel) = package_with_send();
    let from_key = package["semantic_graph"]["nodes"][channel]["body"]["arguments"][0]["value"]
        ["target"]
        .clone();
    let from = (0..package["semantic_graph"]["nodes"].as_array().unwrap().len())
        .find(|&position| package["semantic_graph"]["nodes"][position]["node_id"] == from_key)
        .expect("the from role");
    let role_node = package["semantic_graph"]["nodes"][from].clone();
    let model = role_node["body"]["arguments"][0]["value"]["target"].clone();
    let second = protocol_named_node(
        "role",
        &["Example", "OrderFlow", "role", "Auditor"],
        role_node["body"].clone(),
        &[model["path"][0].as_str().expect("digest").to_owned()],
    );
    let second_key = second["node_id"].clone();
    let clause = clause_position(&package);
    for pair in [[&from_key, &second_key], [&second_key, &from_key]] {
        let mut candidate = package.clone();
        candidate["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(second.clone());
        candidate["semantic_graph"]["nodes"][clause]["body"]["arguments"][3]["value"]["members"] =
            json!(pair.map(|key| json!({"term": "reference", "target": key})));
        candidate["semantic_graph"]["nodes"][channel]["body"]["arguments"][1]["value"]["target"] =
            second_key.clone();
        settle(&mut candidate);
        if matches!(read(&candidate), CheckedPackageV2ReadResult::Admitted(_)) {
            let to = (0..candidate["semantic_graph"]["nodes"]
                .as_array()
                .unwrap()
                .len())
                .find(|&position| {
                    candidate["semantic_graph"]["nodes"][position]["node_id"] == second_key
                })
                .expect("the to role");
            return (candidate, send, from, to);
        }
    }
    panic!("the two-role send package admits in one role order")
}

/// FSpec FR-822-AC-2: a `send` is performed by its channel's `from` role, not
/// its `to` role.
#[trace("FR-038-AC-568")]
#[test]
fn observe_only_send_is_performed_by_the_channel_from_role() {
    let (package, send, from, to) = package_with_two_role_send();
    let mut receiver_only = package.clone();
    mark_boundary(&mut receiver_only, to, json!("observe-only"));
    settle(&mut receiver_only);
    assert!(
        matches!(
            read(&receiver_only),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "a send on a channel to an observe-only role admits: {:?}",
        read(&receiver_only)
    );
    let mut sender = package;
    mark_boundary(&mut sender, from, json!("observe-only"));
    settle(&mut sender);
    assert_observe_only_refusal(&sender, send, "send", &id_at(&sender, from));
}

/// Turns every `attempt` of `package` into a `recommend` (it loses its
/// `ordering`) and the `effect` that reported on it into an `event` of the
/// same role, because an `effect` needs an `attempt`.
fn attempts_to_recommends(package: &mut Value) {
    let count = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    for position in 0..count {
        let operator = package["semantic_graph"]["nodes"][position]["body"]["operation"]["member"]
            ["operator"]
            .clone();
        if operator == "attempt" {
            let body = &mut package["semantic_graph"]["nodes"][position]["body"];
            body["operation"]["member"]["operator"] = json!("recommend");
            body["arguments"]
                .as_array_mut()
                .expect("arguments")
                .remove(2);
        }
    }
    for position in 0..count {
        let node = &package["semantic_graph"]["nodes"][position];
        if node["body"]["operation"]["member"]["operator"] != "effect" {
            continue;
        }
        let attempt = node["body"]["arguments"][0]["value"]["target"].clone();
        let role = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|candidate| candidate["node_id"] == attempt)
            .expect("the effect's attempt")["body"]["arguments"][0]
            .clone();
        let body = &mut package["semantic_graph"]["nodes"][position]["body"];
        body["operation"]["member"]["operator"] = json!("event");
        let arguments = body["arguments"].as_array_mut().expect("arguments");
        arguments[0] = role;
        arguments.insert(
            1,
            json!({"term": "binding", "name": "compensation", "value": {"term": "aggregate", "members": []}}),
        );
    }
    settle(package);
}

/// FSpec FR-466 check 7, last sentence: a `recommend` binder is never a
/// decision fact, so a decision reading it refuses as it does for a `send`.
#[trace("FR-038-AC-566")]
#[test]
fn a_recommend_binder_is_never_a_decision_fact() {
    let (mut package, decision, field, _) = decision_fact_fixture();
    attempts_to_recommends(&mut package);
    let _ = (decision, field);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("a decision cannot read a recommend binder")
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::WrongSnapshot);
    assert!(
        matches!(refusal.protocol_detail.as_deref(),
            Some(CheckedProtocolRefusalDetail::DecisionFact { reason, .. })
                if reason.as_ref() == "ineligible-kind"),
        "{:?}",
        refusal.protocol_detail
    );
}

#[trace("FR-038-AC-568")]
#[test]
fn observe_only_names_the_control_before_the_role_and_refuses_each_action_alone() {
    // The innermost control wins over the performing role.
    let (package, root, _) = package_with_admitted_attempt();
    let role = protocol_position(&package, "role");
    let mut both = package.clone();
    mark_boundary(&mut both, role, json!("observe-only"));
    mark_boundary(&mut both, root, json!("observe-only"));
    settle(&mut both);
    assert_observe_only_refusal(&both, root, "attempt", &id_at(&both, root));
    // An effect behind its own mark is refused while its unmarked attempt is admitted.
    let (package, effect, _) = package_with_admitted_effect();
    let mut alone = package.clone();
    mark_boundary(&mut alone, effect, json!("observe-only"));
    settle(&mut alone);
    assert_observe_only_refusal(&alone, effect, "effect", &id_at(&alone, effect));
    // An event with no compensation is not an offending action, even performed
    // by an observe-only role.
    let (package, event) = package_with_step_control("event");
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    let role = protocol_position(&package, "role");
    let mut marked = package.clone();
    mark_boundary(&mut marked, role, json!("observe-only"));
    mark_boundary(&mut marked, event, json!("observe-only"));
    settle(&mut marked);
    assert!(
        matches!(read(&marked), CheckedPackageV2ReadResult::Admitted(_)),
        "{:?}",
        read(&marked)
    );
}

#[trace("FR-038-AC-568")]
#[test]
fn observe_only_boundary_admits_the_recommend_and_other_non_offending_controls() {
    let (package, root) = package_with_admitted_recommend();
    let role = protocol_position(&package, "role");
    let mut marked = package.clone();
    mark_boundary(&mut marked, role, json!("observe-only"));
    mark_boundary(&mut marked, root, json!("observe-only"));
    settle(&mut marked);
    let CheckedPackageV2ReadResult::Admitted(admitted) = read(&marked) else {
        panic!(
            "recommend behind both boundaries admits: {:?}",
            read(&marked)
        )
    };
    assert_eq!(
        admitted.protocol_role_boundary(&id_at(&marked, role)),
        Some(filament_contract_model::CheckedProtocolBoundary::ObserveOnly)
    );
}

#[trace("FR-038-AC-568")]
#[test]
fn role_observe_only_refuses_commit_event_for_send_and_compensate() {
    // commit
    let (package, root) = package_with_step_control("commit");
    let role = protocol_position(&package, "role");
    let mut marked = package.clone();
    mark_boundary(&mut marked, role, json!("observe-only"));
    settle(&mut marked);
    assert_observe_only_refusal(&marked, root, "commit", &id_at(&marked, role));
    // send on a channel whose `from` is the role
    let (package, root, channel) = package_with_send();
    let from = checked_node_id(
        &package["semantic_graph"]["nodes"][channel]["body"]["arguments"][0]["value"]["target"],
    );
    let role = (0..package["semantic_graph"]["nodes"].as_array().unwrap().len())
        .find(|&position| id_at(&package, position) == from)
        .expect("the channel's from role");
    let mut marked = package.clone();
    mark_boundary(&mut marked, role, json!("observe-only"));
    settle(&mut marked);
    assert_observe_only_refusal(&marked, root, "send", &id_at(&marked, role));
    // event with a compensation: the first offender in the control pass; the
    // template follows once the event no longer carries the registration.
    let (package, event, compensation) = package_with_admitted_compensation();
    let role = protocol_position(&package, "role");
    let mut marked = package.clone();
    mark_boundary(&mut marked, role, json!("observe-only"));
    settle(&mut marked);
    assert_observe_only_refusal(&marked, event, "event-for", &id_at(&marked, role));
    // The template of a second, observe-only role: the event registering it is
    // performed by the first role and stays admitted.
    let role_node = package["semantic_graph"]["nodes"][role].clone();
    let model = role_node["body"]["arguments"][0]["value"]["target"].clone();
    let second = protocol_named_node(
        "role",
        &["Example", "OrderFlow", "role", "Auditor"],
        role_node["body"].clone(),
        &[model["path"][0].as_str().expect("digest").to_owned()],
    );
    let second_key = second["node_id"].clone();
    let first_key = role_node["node_id"].clone();
    let clause = clause_position(&package);
    let mut admitted_order = None;
    for pair in [[&first_key, &second_key], [&second_key, &first_key]] {
        let mut template = package.clone();
        template["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(second.clone());
        template["semantic_graph"]["nodes"][clause]["body"]["arguments"][3]["value"]["members"] =
            json!(pair.map(|key| json!({"term": "reference", "target": key})));
        template["semantic_graph"]["nodes"][compensation]["body"]["arguments"][2]["value"]
            ["target"] = second_key.clone();
        settle(&mut template);
        if matches!(read(&template), CheckedPackageV2ReadResult::Admitted(_)) {
            admitted_order = Some(template);
            break;
        }
    }
    let mut template = admitted_order.expect("the template of a second role admits");
    let second_position = (0..template["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .len())
        .find(|&position| {
            template["semantic_graph"]["nodes"][position]["declaration"]["qualified_name"]
                == json!(["Example", "OrderFlow", "role", "Auditor"])
        })
        .expect("second role");
    mark_boundary(&mut template, second_position, json!("observe-only"));
    settle(&mut template);
    assert_observe_only_refusal(
        &template,
        compensation,
        "compensate",
        &id_at(&template, second_position),
    );
}

#[trace("FR-038-AC-569")]
#[test]
fn boundary_on_a_node_that_is_not_a_role_or_control_refuses_malformed_wire() {
    let package = v2_all_families();
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let mut checked = 0;
    for (position, node) in nodes.iter().enumerate() {
        let is_application = node["body"]["term"] == "application";
        let protocol_leaf = node["node_tag"] == "protocol"
            && matches!(node["semantic_form"].as_str(), Some("role" | "control"));
        if !is_application || protocol_leaf {
            continue;
        }
        let mut wrong = package.clone();
        mark_boundary(&mut wrong, position, json!("observe-only"));
        settle(&mut wrong);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong) else {
            panic!("a boundary on node {position} must refuse")
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::MalformedWire,
            "node {position} ({}): {refusal:?}",
            node["semantic_form"]
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("/semantic_graph/nodes/{position}").as_str()),
            "node {position}"
        );
        checked += 1;
    }
    assert!(
        checked >= 3,
        "the fixture must exercise several node forms: {checked}"
    );
}

#[path = "checked_package_v2_step_read.rs"]
pub(crate) mod step_read;
