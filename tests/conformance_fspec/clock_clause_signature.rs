// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Strict state-clause admission against the landed FR-341 clock vectors.
use super::*;

fn read(wire: &Value, document: &Value) -> CheckedPackageV2ReadResult {
    let bytes = serde_json::to_vec(document).expect("selected document JSON");
    read_package_with_document_override(
        wire,
        "clock clause signature",
        &proposal_dir_of(&fixtures_dir()).join("domain-package-clock-clause-only.json"),
        true,
        CheckedPackageReadLimits::bounded(),
        Some(&bytes),
    )
    .expect("clock signature evidence")
}

fn positive(mixed: bool) -> (Value, Value) {
    let proposal = proposal_dir_of(&fixtures_dir());
    let fixture = if mixed {
        "clock-clause-mixed.json"
    } else {
        "clock-clause-clock-only.json"
    };
    let document = if mixed {
        "domain-package-clock-clause-mixed.json"
    } else {
        "domain-package-clock-clause-only.json"
    };
    (
        read_json(&fixtures_dir().join(fixture)).expect("published clock package"),
        read_json(&proposal.join(document)).expect("published clock document"),
    )
}

fn admits(wire: &Value, document: &Value) {
    let result = read(wire, document);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "clock signature must admit: {result:#?}"
    );
}

#[trace("FR-040-AC-40", "FSpec-FR-341-AC-27")]
#[test]
fn published_clock_clause_signatures_have_exact_strict_reader_outcomes() {
    let proposal = proposal_dir_of(&fixtures_dir());
    let vectors = read_json(&proposal.join("clock-clause-signature-vectors.json"))
        .expect("published signature catalog");
    let cases = vectors["cases"].as_array().expect("clock signature cases");
    assert_eq!(cases.len(), 4);
    for case in cases {
        let wire = read_json(&proposal.join(case["fixture"].as_str().unwrap()))
            .expect("published package");
        let document = read_json(&proposal.join(case["document"].as_str().unwrap()))
            .expect("selected document");
        let result = read(&wire, &document);
        if case["expected"] == "admitted" {
            let CheckedPackageV2ReadResult::Admitted(package) = result else {
                panic!("{}: expected admission, got {result:#?}", case["id"])
            };
            let clauses: Vec<_> = package
                .graph()
                .nodes()
                .filter(|node| node.semantic_form().as_ref() == "state_clause")
                .collect();
            assert_eq!(
                clauses.len(),
                2,
                "each positive retains real precondition and postcondition nodes"
            );
        } else if case["expected"] == "refused" {
            let CheckedPackageV2ReadResult::Refused(refusal) = result else {
                panic!("{}: expected refusal, got {result:#?}", case["id"])
            };
            assert_eq!(refusal.code, Code::IllTyped, "{}: {refusal:#?}", case["id"]);
            assert_eq!(refusal.cause, Some(Cause::OperatorIneligible));
            assert_eq!(
                code_word(refusal.code),
                case["expected_code"].as_str().unwrap()
            );
            assert_eq!(
                cause_word(refusal.cause.unwrap()),
                case["expected_cause"].as_str().unwrap()
            );
            assert_eq!(
                refusal.loci[0].path.as_ref().map(|path| path.as_str()),
                Some(format!("{}/body/arguments/0", case["locus"].as_str().unwrap()).as_str())
            );
            assert_eq!(
                serde_json::to_value(refusal.locus.as_ref().unwrap()).unwrap(),
                wire["semantic_graph"]["nodes"][10]["node_id"]
            );
        } else {
            panic!(
                "unknown published Clock signature outcome: {}",
                case["expected"]
            );
        }
    }
}

fn operation(document: &mut Value) -> &mut Value {
    &mut document["types"]
        .as_array_mut()
        .expect("types")
        .iter_mut()
        .find(|ty| ty["identity"] == "ix://acme/orders/Order")
        .expect("Order")["operations"][0]
}

fn slot(type_ref: &str) -> Value {
    json!({"typeRef":type_ref,"nullable":false,
        "multiplicity":{"lower":1,"upper":1,"ordered":false,"unique":true}})
}

fn refuse_signature(wire: &Value, document: &Value) {
    let CheckedPackageV2ReadResult::Refused(refusal) = read(wire, document) else {
        panic!("invalid data signature must refuse")
    };
    assert_eq!(refusal.code, Code::IllTyped, "{refusal:#?}");
    assert_eq!(refusal.cause, Some(Cause::OperatorIneligible));
    assert!(
        refusal.loci[0]
            .path
            .as_ref()
            .is_some_and(|path| path.as_str().ends_with("/body/arguments/0")),
        "{refusal:#?}"
    );
}

fn set_binders(wire: &mut Value, clause: usize, indexes: &[usize]) {
    let nodes = wire["semantic_graph"]["nodes"].as_array().expect("nodes");
    let ids: Vec<_> = indexes
        .iter()
        .map(|index| nodes[*index]["node_id"].clone())
        .collect();
    let mut dependencies = ids.clone();
    dependencies.push(nodes[9]["node_id"].clone());
    dependencies.sort_by(|left, right| {
        fixture_support::resolved_fixture_id(left, nodes)
            .cmp(&fixture_support::resolved_fixture_id(right, nodes))
    });
    dependencies.dedup();
    wire["semantic_graph"]["nodes"][clause]["body"]["arguments"][0]["members"] = json!(ids
        .into_iter()
        .map(|id| json!({"term":"reference","target":id}))
        .collect::<Vec<_>>());
    wire["semantic_graph"]["nodes"][clause]["dependencies"] = json!(dependencies);
}

fn add_node(wire: &mut Value, node: Value) -> usize {
    let at = wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    let root_region = wire["source_map"][3]["regions"].clone();
    let row = json!({"node_id":node["node_id"],"role":node["occurrences"][0]["role"],"ordinal":0,"regions":root_region});
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(node);
    wire["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(row);
    at
}

fn data_result(wire: &mut Value, document: &mut Value) -> (usize, usize) {
    operation(document)["returns"] = slot("ix://filament/native/Boolean");
    let mut result = wire["semantic_graph"]["nodes"][7].clone();
    result["body"]["members"][0]["value"]["value"] = json!("result");
    result["semantic_type"] = wire["semantic_graph"]["nodes"][0]["node_id"].clone();
    result["node_id"] = json!({"package":"example","path":["value","parameter","name",{"node":2},"result","level",{"node":1},"1",{"node":0}],"ordinal":0});
    let result = add_node(wire, result);
    let mut n = wire["semantic_graph"]["nodes"][7].clone();
    n["body"]["members"][1]["value"]["value"] = json!("2");
    n["node_id"]["path"][7] = json!("2");
    let n = add_node(wire, n);
    set_binders(wire, 11, &[6, result, n]);
    (result, n)
}

#[trace(
    "FR-040-AC-40",
    "FR-040-AC-9",
    "FSpec-FR-341-AC-5",
    "FSpec-FR-341-AC-27"
)]
#[test]
fn clock_clause_signatures_preserve_clock_results_and_distinct_data_result_order() {
    for mixed in [false, true] {
        let (wire, mut document) = positive(mixed);
        operation(&mut document)["returns"] = slot("ix://filament/native/Clock");
        admits(&wire, &document);
    }
    let (mut wire, mut document) = positive(true);
    let (result, n) = data_result(&mut wire, &mut document);
    admits(&wire, &document);
    let mut reordered = wire.clone();
    set_binders(&mut reordered, 11, &[6, n, result]);
    refuse_signature(&reordered, &document);
    let mut missing_result = wire.clone();
    set_binders(&mut missing_result, 11, &[6, n]);
    refuse_signature(&missing_result, &document);
    wire["semantic_graph"]["nodes"][result]["semantic_type"] =
        wire["semantic_graph"]["nodes"][1]["node_id"].clone();
    refuse_signature(&wire, &document);
}

#[trace("FR-040-AC-40", "FSpec-FR-341-AC-28")]
#[test]
fn clock_clause_signatures_omit_optional_and_clock_only_collection_places() {
    let (wire, document) = positive(true);
    let mut optional = document.clone();
    operation(&mut optional)["params"][0]["presence"] = json!("optional");
    operation(&mut optional)["returns"] = slot("ix://filament/native/Clock");
    operation(&mut optional)["returns"]["multiplicity"]["lower"] = json!(0);
    admits(&wire, &optional);
    for (ordered, unique) in [(false, true), (false, false), (true, true), (true, false)] {
        let mut collection = document.clone();
        operation(&mut collection)["params"][0]["multiplicity"] =
            json!({"lower":0,"upper":3,"ordered":ordered,"unique":unique});
        admits(&wire, &collection);
    }
    for type_ref in ["ix://acme/orders/ClockRow", "ix://acme/orders/ClockMap"] {
        let mut collection = document.clone();
        operation(&mut collection)["params"][0]["typeRef"] = json!(type_ref);
        admits(&wire, &collection);
    }
    let (no_data_binder, mut data_map) = positive(false);
    operation(&mut data_map)["params"][0]["typeRef"] = json!("ix://acme/orders/ClockMap");
    data_map["types"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|ty| ty["identity"] == "ix://acme/orders/ClockMap")
        .unwrap()["values"] = json!("ix://filament/native/Integer");
    refuse_signature(&no_data_binder, &data_map);
}

#[trace("FR-040-AC-40", "FSpec-FR-341-AC-28")]
#[test]
fn clock_clause_signatures_retain_clock_reference_and_data_part_binders() {
    for data_part in [false, true] {
        let (mut wire, mut document) = positive(false);
        let ty = if data_part {
            "ix://acme/orders/Timer"
        } else {
            "ix://acme/orders/ClockRef"
        };
        if !data_part {
            document["types"].as_array_mut().unwrap().push(json!({"identity":ty,"kind":"reference","target":"ix://filament/native/Clock","displayName":"ClockRef","constraints":[],"roles":[],"extensions":[],"unknownPolicy":"reject"}));
        }
        operation(&mut document)["params"][0]["typeRef"] = json!(ty);
        let mut type_node = wire["semantic_graph"]["nodes"][if data_part { 4 } else { 0 }].clone();
        let key = if data_part {
            type_node["semantic_form"] = json!("record_value_type");
            type_node["owner"]["node"] = json!(ty);
            json!({"package":"acme/orders","path":["model","record_value_type",ty],"ordinal":0})
        } else {
            type_node["semantic_form"] = json!("clock_reference");
            json!({"package":"example","path":["scalar_type","clock_reference"],"ordinal":0})
        };
        type_node["node_id"] = key.clone();
        type_node["semantic_type"] = key.clone();
        let type_index = add_node(&mut wire, type_node);
        let previous = wire["semantic_graph"]["nodes"][7]["node_id"].clone();
        wire["semantic_graph"]["nodes"][7]["semantic_type"] = key;
        wire["semantic_graph"]["nodes"][7]["body"]["members"][0]["value"]["value"] = json!("c");
        wire["semantic_graph"]["nodes"][7]["node_id"]["path"][4] = json!("c");
        wire["semantic_graph"]["nodes"][7]["node_id"]["path"][8] = json!({"node":type_index});
        let current = wire["semantic_graph"]["nodes"][7]["node_id"].clone();
        fixture_support::reassign_node_id(&mut wire, &previous, &current);
        set_binders(&mut wire, 10, &[6, 7]);
        set_binders(&mut wire, 11, &[6, 7]);
        admits(&wire, &document);
        set_binders(&mut wire, 10, &[6]);
        refuse_signature(&wire, &document);
    }
}

#[trace("FR-040-AC-40", "FR-040-AC-9", "FSpec-FR-341-AC-28")]
#[test]
fn clock_clause_signatures_refuse_wrong_types_bad_slots_and_foreign_operations() {
    let (wire, document) = positive(true);
    let mut wrong_type = wire.clone();
    wrong_type["semantic_graph"]["nodes"][7]["semantic_type"] =
        wire["semantic_graph"]["nodes"][0]["node_id"].clone();
    refuse_signature(&wrong_type, &document);
    for result in [false, true] {
        for malformed in [false, true] {
            let mut bad = document.clone();
            let slot = if result {
                operation(&mut bad)["returns"] = slot("ix://filament/native/Integer");
                &mut operation(&mut bad)["returns"]
            } else {
                &mut operation(&mut bad)["params"][1]
            };
            if malformed {
                slot.as_object_mut().unwrap().remove("typeRef");
            } else {
                slot["typeRef"] = json!("ix://acme/orders/Unresolved");
            }
            assert!(
                matches!(read(&wire, &bad), CheckedPackageV2ReadResult::Refused(_)),
                "bad data slot must not disappear beside a Clock"
            );
        }
    }
    // A resolved native with no value-node derivation is not proof of a
    // clock-only place. Supply no binder so a filter-on-None would admit.
    for result in [false, true] {
        let (no_data_binder, mut unmapped) = positive(false);
        if result {
            operation(&mut unmapped)["returns"] = slot("ix://filament/native/Rational");
        } else {
            let mut parameter = operation(&mut unmapped)["params"][0].clone();
            parameter["name"] = json!("unmapped");
            parameter["identity"] = json!("ix://acme/orders/Order/Work/unmapped");
            parameter["typeRef"] = json!("ix://filament/native/Rational");
            operation(&mut unmapped)["params"]
                .as_array_mut()
                .unwrap()
                .push(parameter);
        }
        refuse_signature(&no_data_binder, &unmapped);
    }
    let mut foreign = wire.clone();
    foreign["semantic_graph"]["nodes"][9]["body"]["members"][1]["value"]["value"] =
        json!("AnotherWork");
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&foreign, &document) else {
        panic!("foreign operation must refuse")
    };
    assert_eq!(refusal.code, Code::MissingDeclaration);
    assert_eq!(refusal.cause, Some(Cause::MissingName));
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some("/semantic_graph/nodes/9/body/members/1")
    );
}

#[trace(
    "FR-040-AC-40",
    "FSpec-FR-341-AC-28",
    "FSpec-FR-154-AC-23",
    "FSpec-FR-154-AC-52"
)]
#[test]
fn clock_clause_signatures_reject_original_clock_member_shape_defects() {
    let (wire, document) = positive(false);
    admits(&wire, &document);
    let mut optional = document.clone();
    operation(&mut optional)["params"][0]["presence"] = json!("optional");
    admits(&wire, &optional);
    for result in [false, true] {
        let mut valid = document.clone();
        if result {
            operation(&mut valid)["returns"] = slot("ix://filament/native/Clock");
        }
        admits(&wire, &valid);
        let mut edits = vec![
            ("nullable", Some(json!(true))),
            ("nullable", Some(Value::Null)),
            ("nullable", None),
            ("defaultKind", Some(json!("semantic"))),
            ("defaultValue", Some(json!(0))),
            ("unit", Some(json!("ms"))),
            ("decimal", Some(json!({}))),
            ("textProfile", Some(json!("nfc"))),
            ("constraints", Some(json!([{}]))),
        ];
        if !result {
            edits.extend([
                ("presence", Some(json!("maybe"))),
                ("presence", Some(Value::Null)),
                ("presence", None),
                ("defaultKind", None),
            ]);
        }
        for (member, value) in edits {
            let mut bad = valid.clone();
            let original = if result {
                &mut operation(&mut bad)["returns"]
            } else {
                &mut operation(&mut bad)["params"][0]
            };
            match value {
                Some(value) => {
                    original[member] = value;
                }
                None => {
                    original.as_object_mut().unwrap().remove(member);
                }
            }
            let CheckedPackageV2ReadResult::Refused(refusal) = read(&wire, &bad) else {
                panic!("invalid original Clock {member}, result={result}, must refuse with binders unchanged")
            };
            assert_eq!(
                refusal.code,
                Code::InvalidModelBinding,
                "{member}: {refusal:#?}"
            );
            assert_eq!(refusal.cause, Some(Cause::MalformedDeclaration));
        }
    }
}

#[trace("FR-040-AC-40", "FSpec-FR-341-AC-28", "FSpec-FR-154-AC-52")]
#[test]
fn clock_clause_signatures_preserve_original_data_parameter_presence() {
    let (wire, document) = positive(true);
    admits(&wire, &document);
    let mut optional = document.clone();
    operation(&mut optional)["params"][1]["presence"] = json!("optional");
    refuse_signature(&wire, &optional);
    let mut wrapped = wire.clone();
    let integer = wrapped["semantic_graph"]["nodes"][1]["node_id"].clone();
    let key =
        json!({"package":"example","path":["composite_type","option",{"node":1}],"ordinal":0});
    let mut option = wrapped["semantic_graph"]["nodes"][5].clone();
    option["node_id"] = key.clone();
    option["semantic_type"] = key.clone();
    option["semantic_form"] = json!("option");
    option["body"] = json!({"term":"aggregate","members":[{"term":"reference","target":integer}]});
    option["dependencies"] = json!([integer]);
    let at = add_node(&mut wrapped, option);
    let previous = wrapped["semantic_graph"]["nodes"][7]["node_id"].clone();
    wrapped["semantic_graph"]["nodes"][7]["semantic_type"] = key;
    wrapped["semantic_graph"]["nodes"][7]["node_id"]["path"][8] = json!({"node":at});
    let current = wrapped["semantic_graph"]["nodes"][7]["node_id"].clone();
    fixture_support::reassign_node_id(&mut wrapped, &previous, &current);
    admits(&wrapped, &optional);
    refuse_signature(&wrapped, &document);
    for presence in [None, Some(Value::Null), Some(json!("maybe"))] {
        let mut bad = document.clone();
        match presence {
            Some(value) => operation(&mut bad)["params"][1]["presence"] = value,
            None => {
                operation(&mut bad)["params"][1]
                    .as_object_mut()
                    .unwrap()
                    .remove("presence");
            }
        }
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&wire, &bad) else {
            panic!("invalid data parameter presence must refuse")
        };
        assert_eq!(refusal.code, Code::InvalidModelBinding);
        assert_eq!(refusal.cause, Some(Cause::MalformedDeclaration));
    }
}

#[trace("FR-040-AC-40", "FSpec-FR-341-AC-28", "FSpec-FR-154-AC-23")]
#[test]
fn clock_clause_signatures_validate_early_and_late_collection_shapes_equally() {
    let (wire, document) = positive(false);
    let row = document["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|ty| ty["identity"] == "ix://acme/orders/ClockRow")
        .unwrap()
        .clone();
    for (name, alias) in [
        ("AClockRow", false),
        ("ZClockRow", false),
        ("AClockRow", true),
        ("ZClockRow", true),
    ] {
        for result in [false, true] {
            for nullable in [false, true] {
                let mut original = document.clone();
                let identity = format!("ix://acme/orders/{name}");
                let mut copy = row.clone();
                copy["identity"] = json!(identity);
                original["types"].as_array_mut().unwrap().push(copy);
                let type_ref = if alias {
                    let name = format!("{identity}Alias");
                    original["types"].as_array_mut().unwrap().push(json!({
                        "identity": name, "kind": "alias", "target": identity
                    }));
                    name
                } else {
                    identity
                };
                let member = if result {
                    operation(&mut original)["returns"] = slot(&type_ref);
                    &mut operation(&mut original)["returns"]
                } else {
                    operation(&mut original)["params"][0]["typeRef"] = json!(type_ref);
                    &mut operation(&mut original)["params"][0]
                };
                member["nullable"] = json!(nullable);
                if nullable {
                    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wire, &original)
                    else {
                        panic!(
                            "{name}, alias={alias}, result={result}: original shape must refuse unchanged [self]"
                        )
                    };
                    assert_eq!(refusal.code, Code::InvalidModelBinding);
                    assert_eq!(refusal.cause, Some(Cause::MalformedDeclaration));
                    assert!(refusal
                        .document_pointer
                        .clone()
                        .unwrap()
                        .as_str()
                        .ends_with("/nullable"));
                } else {
                    admits(&wire, &original);
                }
            }
        }
    }
}
