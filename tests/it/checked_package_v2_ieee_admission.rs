// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Reader-boundary witnesses for IEEE literal/type agreement, cross-width
//! conversion results, and recursive equality leaves (FR-038-AC-222/223/231).
//! Every package carries freshly assigned structural node IDs.

use crate::support::checked_package::{
    boolean_key, canonical, evidence_for, node_id, pointer, refresh_identity, resolve_operands,
    settle, v2_all_families,
};
use filament_contract_model::{
    CheckedPackageReadLimits, CheckedPackageRefusalCause, CheckedPackageRefusalCode,
    CheckedPackageV2ReadResult,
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

fn ieee_type_id(family: &str) -> Value {
    node_id(&format!("scalar_type/{family}"))
}

fn with_ieee_literal(kind: &str, declared_family: &str) -> (Value, usize) {
    let mut package = v2_all_families();
    let empty = json!({"term": "aggregate", "members": []});
    let type_node = |family: &str| {
        let id = ieee_type_id(family);
        json!({
            "node_id": id,
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "scalar_type", "semantic_form": family,
            "semantic_type": id, "dependencies": [],
            "occurrences": [{"role": "generated", "ordinal": 0}],
            "body": empty,
        })
    };
    let float32 = type_node("float32");
    let float64 = type_node("float64");
    let float32_id = float32["node_id"].clone();
    let float64_id = float64["node_id"].clone();
    let semantic_type = if kind == "float32_bits" {
        float32_id.clone()
    } else {
        float64_id.clone()
    };
    let declared = if declared_family == "float32" {
        float32_id
    } else {
        float64_id
    };
    let body = json!({
        "term": "literal", "type": declared.clone(), "value_kind": kind,
        "value": if kind == "float32_bits" { "3f800000" } else { "3ff0000000000000" },
    });
    let literal = json!({
        "node_id": node_id("ieee/literal"),
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "value", "semantic_form": "literal",
        "semantic_type": semantic_type,
        "dependencies": [],
        "occurrences": [{"role": "generated", "ordinal": 0}],
        "body": body,
    });
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    nodes.push(float32);
    nodes.push(float64);
    let position = nodes.len();
    nodes.push(literal);
    settle(&mut package);
    (package, position)
}

#[trace("TC-048", "FR-038-AC-222")]
#[test]
fn tc_048_ieee_bits_literal_requires_its_own_declared_family() {
    for (kind, correct, wrong) in [
        ("float32_bits", "float32", "float64"),
        ("float64_bits", "float64", "float32"),
    ] {
        let (positive, _) = with_ieee_literal(kind, correct);
        match read(&positive) {
            CheckedPackageV2ReadResult::Admitted(_) => {}
            other => panic!("{kind} with its own declared family must admit, got {other:?}"),
        }
        let (adverse, position) = with_ieee_literal(kind, wrong);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&adverse) else {
            panic!("{kind} with the opposite declared family must refuse");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible)
        );
        assert_eq!(
            refusal.loci[0].path.clone(),
            Some(pointer(&format!(
                "/semantic_graph/nodes/{position}/body/type"
            )))
        );
        assert_eq!(
            serde_json::to_value(refusal.locus()).expect("locus"),
            adverse["semantic_graph"]["nodes"][position]["node_id"]
        );
    }
}

fn with_ieee_float_operands(
    first_kind: &str,
    second_kind: &str,
    declared_family: &str,
) -> (Value, usize) {
    let (mut package, _) = with_ieee_literal("float32_bits", "float32");
    let declared = ieee_type_id(declared_family);
    let law = json!({
        "authority": "agent-ix", "identity": "filament.value.ieee754-2019-default/v1",
    });
    package["lock"]["definition_selections"] = json!([law.clone()]);
    let literal = |value_kind: &str| {
        json!({
            "term": "literal", "type": declared.clone(),
            "value_kind": value_kind,
            "value": if value_kind == "float32_bits" {"3f800000"} else {"3ff0000000000000"},
        })
    };
    let body = json!({
        "term": "application", "operator": "call",
        "operation": {
            "identity": "filament.op.ieee.numeric_equal",
            "laws": [{"role": "ieee_profile", "definition": law}],
            "mode": null, "member": null, "leaves": [],
        },
        "result_type": node_id(&boolean_key()),
        "arguments": [literal(first_kind), literal(second_kind)],
    });
    let application = json!({
        "node_id": node_id("ieee/numeric_equal"),
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "expression", "semantic_form": "call",
        "semantic_type": node_id(&boolean_key()), "dependencies": [],
        "occurrences": [{"role": "generated", "ordinal": 0}],
        "body": body,
    });
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let position = nodes.len();
    nodes.push(application);
    settle(&mut package);
    (package, position)
}

fn with_ieee_float_operand(kind: &str, declared_family: &str) -> (Value, usize) {
    let matching = if declared_family == "float32" {
        "float32_bits"
    } else {
        "float64_bits"
    };
    with_ieee_float_operands(kind, matching, declared_family)
}

fn familyless_type(package: &Value, tag: &str, form: &str) -> Value {
    package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["node_tag"] == tag && node["semantic_form"] == form)
        .unwrap_or_else(|| panic!("fixture lacks {tag}/{form}"))["node_id"]
        .clone()
}

fn ieee_profile() -> Value {
    json!({
        "authority": "agent-ix", "identity": "filament.value.ieee754-2019-default/v1",
    })
}

fn ieee_leaf(path: &[&str]) -> Value {
    json!({
        "path": path, "mode": null,
        "laws": [{"role": "ieee_profile", "definition": ieee_profile()}],
    })
}

fn binding(name: &str, ty: &Value, kind: &str, value: &str) -> Value {
    json!({"term": "binding", "name": name, "value": {
        "term": "literal", "type": ty, "value_kind": kind, "value": value,
    }})
}

fn bounded_type(id: &Value, form: &str, base: &Value, members: &[Value]) -> Value {
    json!({
        "node_id": id,
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "bounded_domain", "semantic_form": form,
        "semantic_type": base, "dependencies": [base],
        "occurrences": [{"role": "type", "ordinal": 0}],
        "body": {"term": "aggregate", "members": members},
    })
}

fn with_ieee_sequence_comparison(family: &str, operator: &str, bounded: bool) -> (Value, usize) {
    let (mut package, _) = with_ieee_literal("float32_bits", "float32");
    resolve_operands(&mut package);
    let mut element = familyless_type(&package, "scalar_type", family);
    let boolean = familyless_type(&package, "scalar_type", "boolean");
    let text = familyless_type(&package, "scalar_type", "text");
    let integer = familyless_type(&package, "scalar_type", "integer");
    package["lock"]["definition_selections"] = json!([ieee_profile()]);
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    if bounded {
        let rounded = node_id("ieee/sequence/rounded");
        nodes.push(bounded_type(
            &rounded,
            "float_rounding",
            &element,
            &[binding("rounding", &text, "text", "nearest-even")],
        ));
        element = rounded;
    }
    let sequence_id = node_id("ieee/sequence");
    nodes.push(json!({
        "node_id": sequence_id,
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "composite_type", "semantic_form": "sequence",
        "semantic_type": sequence_id, "dependencies": [element],
        "occurrences": [{"role": "type", "ordinal": 0}],
        "body": {"term": "aggregate", "members": [{"term": "reference", "target": element}]},
    }));
    let operand_type = if bounded {
        let bounds = node_id("ieee/sequence/bounds");
        nodes.push(bounded_type(
            &bounds,
            "collection_bounds",
            &sequence_id,
            &[
                binding("min", &integer, "integer", "0"),
                binding("max", &integer, "integer", "2"),
            ],
        ));
        bounds
    } else {
        sequence_id
    };
    let mut parameter = nodes
        .iter()
        .find(|node| node["node_tag"] == "value" && node["semantic_form"] == "parameter")
        .expect("fixture parameter")
        .clone();
    let parameter_id = node_id("ieee/sequence/operand");
    parameter["node_id"] = parameter_id.clone();
    parameter["semantic_type"] = operand_type;
    parameter["body"]["members"][0]["value"]["value"] = json!("ieeeSequence");
    nodes.push(parameter);

    let argument = json!({"term": "reference", "target": parameter_id});
    let position = nodes.len();
    nodes.push(json!({
        "node_id": node_id("ieee/sequence/comparison"),
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "expression", "semantic_form": "binary",
        "semantic_type": boolean, "dependencies": [],
        "occurrences": [{"role": "expression", "ordinal": 0}],
        "body": {
            "term": "application", "operator": "binary", "result_type": boolean,
            "operation": {
                "identity": format!("filament.op.structural.{operator}"),
                "laws": [], "mode": null, "member": null,
                "leaves": [ieee_leaf(&["inner"])],
            },
            "arguments": [argument, argument],
        },
    }));
    settle(&mut package);
    (package, position)
}

fn assert_ieee_leaf_refusal(
    package: &Value,
    position: usize,
    relative_path: &str,
    cause: CheckedPackageRefusalCause,
) {
    let outcome = read(package);
    let node = &package["semantic_graph"]["nodes"][position];
    let CheckedPackageV2ReadResult::Refused(refusal) = outcome else {
        panic!("IEEE leaf mutation at {relative_path} on {node}: {outcome:?}");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(refusal.cause, Some(cause));
    assert_eq!(
        refusal.loci[0].path.clone(),
        Some(pointer(&format!(
            "/semantic_graph/nodes/{position}/body/operation/leaves{relative_path}"
        )))
    );
    assert_eq!(
        serde_json::to_value(refusal.locus()).expect("locus"),
        node["node_id"]
    );
}

#[trace("TC-048", "FR-038-AC-231", "FSpec-FR-322-AC-112")]
#[test]
fn tc_048_ieee_sequence_comparison_requires_exact_inner_profile_leaf() {
    for (family, bounded) in [("float64", false), ("float32", false), ("float64", true)] {
        for operator in ["eq", "ne"] {
            let (package, position) = with_ieee_sequence_comparison(family, operator, bounded);
            let outcome = read(&package);
            assert!(
                matches!(outcome, CheckedPackageV2ReadResult::Admitted(_)),
                "structural.{operator} on Sequence<{family}> (bounded: {bounded}): {outcome:?}"
            );

            for (field, value, expected_cause) in [
                (
                    "path",
                    json!(["inner", "inner"]),
                    CheckedPackageRefusalCause::OperationLawMismatch,
                ),
                (
                    "mode",
                    json!({"kind": "rounding", "value": "exact"}),
                    CheckedPackageRefusalCause::OperationModeMismatch,
                ),
                (
                    "laws",
                    json!([]),
                    CheckedPackageRefusalCause::OperationLawMismatch,
                ),
                (
                    "laws",
                    json!([{"role": "text_profile", "definition": ieee_profile()}]),
                    CheckedPackageRefusalCause::OperationLawMismatch,
                ),
                (
                    "laws",
                    json!([{"role": "ieee_profile", "definition": {
                        "authority": "agent-ix", "identity": "filament.value.unknown-ieee/v1",
                    }}]),
                    CheckedPackageRefusalCause::OperationLawMismatch,
                ),
            ] {
                let mut malformed = package.clone();
                malformed["semantic_graph"]["nodes"][position]["body"]["operation"]["leaves"][0]
                    [field] = value;
                settle(&mut malformed);
                assert_ieee_leaf_refusal(
                    &malformed,
                    position,
                    &format!("/0/{field}"),
                    expected_cause,
                );
            }
        }
    }

    let (mut missing, position) = with_ieee_sequence_comparison("float64", "eq", true);
    let mut unselected = missing.clone();
    unselected["lock"]["definition_selections"] = json!([]);
    settle(&mut unselected);
    assert_ieee_leaf_refusal(
        &unselected,
        position,
        "/0/laws/0/definition",
        CheckedPackageRefusalCause::OperationLawUnselected,
    );

    missing["semantic_graph"]["nodes"][position]["body"]["operation"]["leaves"] = json!([]);
    settle(&mut missing);
    assert_ieee_leaf_refusal(
        &missing,
        position,
        "",
        CheckedPackageRefusalCause::OperationLawMissing,
    );
}

#[trace("TC-048", "FR-038-AC-231", "FSpec-FR-322-AC-112")]
#[test]
fn tc_048_ieee_collection_leaf_sources_admit_an_empty_path() {
    let (mut contains, position) = with_ieee_sequence_comparison("float64", "eq", false);
    resolve_operands(&mut contains);
    let element = familyless_type(&contains, "scalar_type", "float64");
    let literal = json!({
        "term": "literal", "type": element, "value_kind": "float64_bits", "value": "3ff0000000000000",
    });
    let app = &mut contains["semantic_graph"]["nodes"][position];
    app["semantic_form"] = json!("collection");
    let body = &mut app["body"];
    body["operator"] = json!("collection");
    body["operation"]["identity"] = json!("filament.op.collection.contains");
    body["operation"]["leaves"] = json!([ieee_leaf(&[])]);
    body["arguments"][1] = literal.clone();

    let mut set = contains.clone();
    let result = node_id("ieee/set");
    let nodes = set["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    nodes.push(json!({
        "node_id": result,
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "composite_type", "semantic_form": "set",
        "semantic_type": result, "dependencies": [element],
        "occurrences": [{"role": "type", "ordinal": 0}],
        "body": {"term": "aggregate", "members": [{"term": "reference", "target": element}]},
    }));
    nodes[position]["semantic_type"] = result.clone();
    let body = &mut nodes[position]["body"];
    body["operation"]["identity"] = json!("filament.op.collection.set");
    body["result_type"] = result;
    body["arguments"] = json!([literal]);

    for (operation, mut package) in [("contains", contains), ("set", set)] {
        settle(&mut package);
        let outcome = read(&package);
        assert!(
            matches!(outcome, CheckedPackageV2ReadResult::Admitted(_)),
            "collection.{operation} with the IEEE element leaf at the empty path: {outcome:?}"
        );
        package["semantic_graph"]["nodes"][position]["body"]["operation"]["leaves"][0]["path"] =
            json!(["inner"]);
        settle(&mut package);
        assert_ieee_leaf_refusal(
            &package,
            position,
            "/0/path",
            CheckedPackageRefusalCause::OperationLawMismatch,
        );
    }
}

#[trace("TC-048", "FR-038-AC-231", "FSpec-FR-322-AC-112")]
#[test]
fn tc_048_ieee_and_text_leaves_follow_record_declaration_order() {
    let (mut package, position) = with_ieee_sequence_comparison("float64", "eq", true);
    resolve_operands(&mut package);
    let text = familyless_type(&package, "scalar_type", "text");
    let integer = familyless_type(&package, "scalar_type", "integer");
    let catalog: Value = serde_json::from_str(
        filament_verification_contracts::operation_catalog::CHECKED_OPERATION_CATALOG_V1,
    )
    .expect("reader catalog");
    let text_profile = catalog["law_roles"]["text_profile"][0].clone();
    package["lock"]["definition_selections"] = json!([ieee_profile(), text_profile]);

    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let nfc = node_id("ieee/record/text");
    nodes.push(bounded_type(
        &nfc,
        "text_bounds",
        &text,
        &[
            binding("min", &integer, "integer", "0"),
            binding("max", &integer, "integer", "8"),
            binding("text_profile", &text, "text", "nfc"),
        ],
    ));
    let operand = nodes[position]["body"]["arguments"][0]["target"].clone();
    let parameter = nodes
        .iter()
        .position(|node| node["node_id"] == operand)
        .expect("comparison parameter");
    let numbers = nodes[parameter]["semantic_type"].clone();
    let record = node_id("ieee/record");
    nodes.push(json!({
        "node_id": record,
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "composite_type", "semantic_form": "record",
        "semantic_type": record, "dependencies": [numbers, nfc],
        "occurrences": [{"role": "type", "ordinal": 0}],
        "body": {"term": "aggregate", "members": [
            {"term": "binding", "name": "numbers", "value": {"term": "reference", "target": numbers}},
            {"term": "binding", "name": "label", "value": {"term": "reference", "target": nfc}},
        ]},
    }));
    nodes[parameter]["semantic_type"] = record;
    let ieee = ieee_leaf(&["field:numbers", "inner"]);
    let text = json!({
        "path": ["field:label"], "mode": {"kind": "text_profile", "value": "nfc"},
        "laws": [{"role": "text_profile", "definition": text_profile}],
    });
    nodes[position]["body"]["operation"]["leaves"] = json!([ieee, text]);
    settle(&mut package);
    let outcome = read(&package);
    assert!(
        matches!(outcome, CheckedPackageV2ReadResult::Admitted(_)),
        "IEEE and Text leaves in field declaration order: {outcome:?}"
    );
    package["semantic_graph"]["nodes"][position]["body"]["operation"]["leaves"] =
        json!([text, ieee]);
    settle(&mut package);
    assert_ieee_leaf_refusal(
        &package,
        position,
        "/0/path",
        CheckedPackageRefusalCause::OperationLawMismatch,
    );
}

fn assert_literal_type_refusal(package: &Value, position: usize, suffix: &str) {
    let CheckedPackageV2ReadResult::Refused(refusal) = read(package) else {
        panic!("literal at {position}{suffix} must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible)
    );
    assert_eq!(
        refusal.loci[0].path.clone(),
        Some(pointer(&format!(
            "/semantic_graph/nodes/{position}/body{suffix}/type"
        )))
    );
    assert_eq!(
        serde_json::to_value(refusal.locus()).expect("locus"),
        package["semantic_graph"]["nodes"][position]["node_id"]
    );
}

/// all-families fixture is tried as a declared IEEE literal type.
#[trace("TC-048", "FR-038-AC-222")]
#[test]
fn tc_048_ieee_bits_reject_every_familyless_declared_type() {
    let shapes = [
        ("value", "literal"),
        ("value", "parameter"),
        ("model", "namespace"),
        ("model", "process"),
        ("relation", "relationship"),
        ("state", "snapshot"),
        ("state", "frame"),
        ("temporal", "temporal_clause"),
        ("protocol", "protocol_clause"),
        ("claim", "verification_claim"),
        ("correspondence", "source_locus"),
    ];
    for kind in ["float32_bits", "float64_bits"] {
        let own_family = if kind == "float32_bits" {
            "float32"
        } else {
            "float64"
        };
        for (tag, form) in shapes {
            let (mut standalone, position) = with_ieee_literal(kind, own_family);
            let declared = familyless_type(&standalone, tag, form);
            standalone["semantic_graph"]["nodes"][position]["body"]["type"] = declared.clone();
            standalone["semantic_graph"]["nodes"][position]["dependencies"] = json!([]);
            settle(&mut standalone);
            assert_literal_type_refusal(&standalone, position, "");

            for operand in [0, 1] {
                let (mut nested, position) = with_ieee_float_operand(kind, own_family);
                nested["semantic_graph"]["nodes"][position]["body"]["arguments"][operand]["type"] =
                    declared.clone();
                settle(&mut nested);
                assert_literal_type_refusal(&nested, position, &format!("/arguments/{operand}"));
            }
        }
    }
}

/// operand family, so only the literal's own width rule separates the pair.
#[trace("TC-048", "FR-038-AC-222")]
#[test]
fn tc_048_ieee_literal_width_refuses_before_an_accepting_operand_family() {
    for (kind, declared_family, matching_kind) in [
        ("float32_bits", "float64", "float64_bits"),
        ("float64_bits", "float32", "float32_bits"),
    ] {
        let (positive, _) = with_ieee_float_operand(matching_kind, declared_family);
        match read(&positive) {
            CheckedPackageV2ReadResult::Admitted(_) => {}
            other => panic!("{matching_kind} control must admit, got {other:?}"),
        }
        let (adverse, position) = with_ieee_float_operand(kind, declared_family);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&adverse) else {
            panic!("{kind} at {declared_family} must refuse at its own type");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible)
        );
        assert_eq!(
            refusal.loci[0].path.clone(),
            Some(pointer(&format!(
                "/semantic_graph/nodes/{position}/body/arguments/0/type"
            )))
        );
        assert_eq!(
            serde_json::to_value(refusal.locus()).expect("locus"),
            adverse["semantic_graph"]["nodes"][position]["node_id"]
        );
    }
}

/// when the first is valid; both wrong must still locate the first defect.
#[trace("TC-048", "FR-038-AC-222")]
#[test]
fn tc_048_ieee_literal_width_checks_both_arguments() {
    for (declared, matching, wrong) in [
        ("float32", "float32_bits", "float64_bits"),
        ("float64", "float64_bits", "float32_bits"),
    ] {
        for (first, second, offending) in [(matching, wrong, 1), (wrong, wrong, 0)] {
            let (package, position) = with_ieee_float_operands(first, second, declared);
            assert_literal_type_refusal(&package, position, &format!("/arguments/{offending}"));
        }
    }
}

fn with_ieee_conversion(
    identity: &str,
    member_family: &str,
    result_family: &str,
) -> (Value, usize) {
    let source_family = if identity.ends_with("to_float32") {
        "float64"
    } else {
        "float32"
    };
    with_ieee_conversion_source(identity, source_family, member_family, result_family)
}

pub(crate) fn with_ieee_conversion_source(
    identity: &str,
    source_family: &str,
    member_family: &str,
    result_family: &str,
) -> (Value, usize) {
    let (mut package, _) = with_ieee_literal("float32_bits", "float32");
    let type_id = ieee_type_id;
    let float32 = type_id("float32");
    let float64 = type_id("float64");
    let source = if source_family == "float64" {
        float64
    } else {
        float32
    };
    if member_family == "rational" || result_family == "rational" {
        package["semantic_graph"]["nodes"].as_array_mut().expect("nodes").push(json!({
            "node_id": ieee_type_id("rational"), "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "scalar_type", "semantic_form": "rational", "semantic_type": ieee_type_id("rational"),
            "dependencies": [], "occurrences": [{"role": "generated", "ordinal": 0}],
            "body": {"term": "aggregate", "members": []}
        }));
    }
    let destination = type_id(member_family);
    let result = type_id(result_family);
    let ieee_definition = json!({
        "authority": "agent-ix", "identity": "filament.value.ieee754-2019-default/v1",
    });
    package["lock"]["definition_selections"] = json!([ieee_definition.clone()]);
    let operation = json!({
        "identity": identity,
        "laws": [{"role": "ieee_profile", "definition": ieee_definition}],
        "mode": if identity.ends_with("to_float32") {
            json!({"kind": "rounding", "value": "exact"})
        } else {
            Value::Null
        },
        "member": {"kind": "type_argument", "declaration": destination.clone()},
        "leaves": [],
    });
    let body = json!({
        "term": "application", "operator": "convert", "operation": operation,
        "result_type": result.clone(),
        "arguments": [{
            "term": "literal", "type": source,
            "value_kind": if source_family == "float64" {"float64_bits"} else {"float32_bits"},
            "value": if source_family == "float64" {"3ff0000000000000"} else {"3f800000"},
        }],
    });
    let application = json!({
        "node_id": node_id("ieee/conversion"),
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "expression", "semantic_form": "call",
        "semantic_type": result,
        "dependencies": [destination],
        "occurrences": [{"role": "generated", "ordinal": 0}],
        "body": body,
    });
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let position = nodes.len();
    nodes.push(application);
    settle(&mut package);
    (package, position)
}

#[trace("TC-048", "FR-038-AC-223")]
#[test]
fn tc_048_cross_width_ieee_result_is_the_type_argument_of_the_catalogued_family() {
    for (identity, destination, other) in [
        ("filament.op.ieee.to_float32", "float32", "float64"),
        ("filament.op.ieee.to_float64", "float64", "float32"),
    ] {
        let (positive, _) = with_ieee_conversion(identity, destination, destination);
        match read(&positive) {
            CheckedPackageV2ReadResult::Admitted(_) => {}
            other => panic!("{identity} must admit its advertised result type, got {other:?}"),
        }
        for (member, result) in [(destination, other), (other, other)] {
            let (adverse, position) = with_ieee_conversion(identity, member, result);
            let CheckedPackageV2ReadResult::Refused(refusal) = read(&adverse) else {
                panic!("{identity} must refuse member {member}, result {result}");
            };
            assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
            assert_eq!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::OperatorIneligible)
            );
            assert_eq!(
                refusal.loci[0].path.clone(),
                Some(pointer(&format!(
                    "/semantic_graph/nodes/{position}/body/result_type"
                )))
            );
            assert_eq!(
                serde_json::to_value(refusal.locus()).expect("locus"),
                adverse["semantic_graph"]["nodes"][position]["node_id"]
            );
        }
        let (mut same_width, position) = with_ieee_conversion(identity, destination, destination);
        let width = ieee_type_id(destination);
        same_width["semantic_graph"]["nodes"][position]["body"]["arguments"][0] = json!({
            "term": "literal", "type": width,
            "value_kind": if destination == "float32" {"float32_bits"} else {"float64_bits"},
            "value": if destination == "float32" {"3f800000"} else {"3ff0000000000000"},
        });
        settle(&mut same_width);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&same_width) else {
            panic!("{identity} must not admit a same-width operand");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible)
        );
        assert_eq!(
            refusal.loci[0].path.clone(),
            Some(pointer(&format!(
                "/semantic_graph/nodes/{position}/body/arguments/0"
            )))
        );
        assert_eq!(
            serde_json::to_value(refusal.locus()).expect("locus"),
            same_width["semantic_graph"]["nodes"][position]["node_id"]
        );
    }
}

fn assert_member_result_refusal(
    package: &Value,
    position: usize,
    suffix: &str,
    code: CheckedPackageRefusalCode,
    cause: CheckedPackageRefusalCause,
) {
    let CheckedPackageV2ReadResult::Refused(refusal) = read(package) else {
        panic!("member result must refuse at {suffix}");
    };
    assert_eq!(refusal.code, code, "{refusal:?}");
    assert_eq!(refusal.cause, Some(cause));
    assert_eq!(
        refusal.loci[0].path.clone(),
        Some(pointer(&format!(
            "/semantic_graph/nodes/{position}/body/{suffix}"
        )))
    );
    assert_eq!(
        serde_json::to_value(refusal.locus()).expect("locus"),
        package["semantic_graph"]["nodes"][position]["node_id"]
    );
}

#[trace("TC-048", "FR-038-AC-247", "FR-038-AC-248")]
#[test]
fn tc_048_to_rational_member_result_and_family_for_both_widths() {
    for source in ["float32", "float64"] {
        let (valid, _) = with_ieee_conversion_source(
            "filament.op.ieee.to_rational",
            source,
            "rational",
            "rational",
        );
        assert!(
            matches!(read(&valid), CheckedPackageV2ReadResult::Admitted(_)),
            "{source} rational/rational must admit"
        );
        for (member, result) in [(source, "rational"), ("rational", source), (source, source)] {
            let (adverse, position) =
                with_ieee_conversion_source("filament.op.ieee.to_rational", source, member, result);
            assert_member_result_refusal(
                &adverse,
                position,
                "result_type",
                CheckedPackageRefusalCode::IllTyped,
                CheckedPackageRefusalCause::OperatorIneligible,
            );
        }
    }
}

#[trace("TC-048", "FR-038-AC-249")]
#[test]
fn tc_048_type_argument_member_requires_closed_declaration() {
    let (valid, position) =
        with_ieee_conversion("filament.op.ieee.to_float32", "float32", "float32");
    for member in [
        json!({"kind": "type_argument"}),
        json!({"kind": "type_argument", "declaration": "bad"}),
        json!({"kind": "type_argument", "declaration": valid["semantic_graph"]["nodes"][position]["body"]["result_type"], "extra": true}),
        json!({"kind": "type_argument", "type_argument": valid["semantic_graph"]["nodes"][position]["body"]["result_type"]}),
    ] {
        let mut adverse = valid.clone();
        let dependency = member
            .get("declaration")
            .filter(|value| value.is_object())
            .cloned();
        adverse["semantic_graph"]["nodes"][position]["body"]["operation"]["member"] = member;
        // The malformed member has no structural declaration target. Keep
        // graph dependencies aligned so the operation member is first to fail.
        adverse["semantic_graph"]["nodes"][position]["dependencies"] =
            Value::Array(dependency.into_iter().collect());
        refresh_identity(&mut adverse);
        assert_member_result_refusal(
            &adverse,
            position,
            "operation/member",
            CheckedPackageRefusalCode::InvalidPackage,
            CheckedPackageRefusalCause::OperationMemberMismatch,
        );
    }
}
