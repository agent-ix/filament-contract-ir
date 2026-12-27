// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Strict-reader and lazy-cursor probes for FSpec FR-322's function body walk.

use crate::support::checked_package::{
    application_key_in_group, application_node_key, canonical, evidence_for, family_key, node_id,
    reassign_node_id, rebuild_body_locations, rebuild_complete_source_map, refresh_identity,
    settle, v2_all_families,
};
use filament_contract_model::{
    CheckedBodyLocationOrigin, CheckedNodeId, CheckedPackageReadLimits, CheckedPackageRefusalCause,
    CheckedPackageRefusalCode, CheckedPackageV2, CheckedPackageV2ReadResult,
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

fn admitted(package: &Value) -> Box<CheckedPackageV2> {
    match read(package) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("body-walk package must admit: {other:?}"),
    }
}

fn reference(key: &str) -> Value {
    json!({"term":"reference","target":node_id(key)})
}

fn expression_application(
    package: &mut Value,
    form: &str,
    operator: &str,
    identity: &str,
    result: &str,
    arguments: Vec<Value>,
) -> Value {
    let body = json!({
        "term":"application", "operator":operator,
        "operation":{"identity":identity,"laws":[],"mode":null,"member":null,"leaves":[]},
        "result_type":node_id(result), "arguments":arguments,
    });
    let key = application_node_key("expression", form, result, &body);
    let node = json!({
        "node_id":node_id(&key), "schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"expression", "semantic_form":form,
        "semantic_type":node_id(result), "dependencies":[],
        "occurrences":[{"role":"expression","ordinal":0}], "body":body,
    });
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node.clone());
    node["node_id"].clone()
}

fn function(
    package: &mut Value,
    name: &str,
    result: &str,
    body: Value,
    parameters: Vec<Value>,
    form: &str,
    recursion_group: Option<&str>,
) -> Value {
    let qualified_name = ["Example", name];
    let key = format!("qualified:Example/{name}");
    let mut node = json!({
        "node_id":node_id(&key), "schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"function", "semantic_form":form, "check_mode":"linked",
        "semantic_type":node_id(result), "dependencies":[],
        "occurrences":[{"role":"declaration","ordinal":0}],
        "declaration":{"qualified_name":qualified_name},
        "owner":{"kind":"source","authority":"agent-ix","identity":"filament.fixture.source/v1"},
        "body":{"term":"aggregate","members":[
            {"term":"binding","name":"parameters","value":{"term":"aggregate","members":parameters}},
            {"term":"binding","name":"body","value":body},
        ]},
    });
    if let Some(group) = recursion_group {
        node["recursion_group"] = json!(group);
    }
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node.clone());
    node["node_id"].clone()
}

fn package_with_rows(mut package: Value) -> Value {
    settle(&mut package);
    rebuild_body_locations(&mut package);
    refresh_identity(&mut package);
    package
}

fn assign_recursion_group(package: &mut Value, name: &str, members: &[Value]) {
    for node in package["semantic_graph"]["nodes"].as_array_mut().unwrap() {
        if members.contains(&node["node_id"]) {
            node["recursion_group"] = json!(name);
        }
    }
    let nodes = package["semantic_graph"]["nodes"].as_array().unwrap();
    let group: Vec<Value> = nodes
        .iter()
        .filter(|node| node["recursion_group"] == name)
        .map(|node| node["node_id"].clone())
        .collect();
    let replacements: Vec<(Value, Value)> = nodes
        .iter()
        .filter(|node| node["recursion_group"] == name && node["body"]["term"] == "application")
        .map(|node| {
            let key = application_key_in_group(node, &group);
            (node["node_id"].clone(), node_id(&key))
        })
        .collect();
    for (old, fresh) in replacements {
        reassign_node_id(package, &old, &fresh);
    }
}

fn function_id(package: &Value, name: &str) -> CheckedNodeId {
    let node = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| {
            node["node_tag"] == "function" && node["declaration"]["qualified_name"][1] == name
        })
        .unwrap();
    serde_json::from_value(node["node_id"].clone()).unwrap()
}

fn cursor_rows(package: &CheckedPackageV2, function: &CheckedNodeId) -> Vec<(CheckedNodeId, u64)> {
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = workspace(1 << 28);
    let mut cursor = package
        .body_locations_with_native_budget(function, &bounds, &storage)
        .unwrap();
    let mut result = Vec::new();
    while let Some(location) = cursor.next_location().unwrap() {
        let CheckedBodyLocationOrigin::FunctionBody {
            function: owner, ..
        } = &location.row.location.origin;
        assert_eq!(owner, function);
        result.push((location.row.application.clone(), location.row.term_ordinal));
    }
    result
}

fn interleaved_protocol_body() -> (Value, Value) {
    let mut package = v2_all_families();
    let boolean = family_key("aaaa");
    let target = node_id(&family_key("5050"));
    let carrier = node_id("fixture/protocol-visit");
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "node_id": carrier, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "protocol", "semantic_form": "protocol_reference",
            "semantic_type": node_id(&boolean), "dependencies": [target],
            "occurrences": [
                {"role": "expression", "ordinal": 0},
                {"role": "expression", "ordinal": 1}
            ],
            "body": {"term": "reference", "target": target},
        }));
    let body = expression_application(
        &mut package,
        "conditional",
        "conditional",
        "filament.op.control.if",
        &boolean,
        vec![json!({"term": "reference", "target": carrier}); 3],
    );
    function(
        &mut package,
        "interleaved",
        &boolean,
        json!({"term": "reference", "target": body}),
        vec![],
        "pure_function",
        None,
    );
    settle(&mut package);
    rebuild_complete_source_map(&mut package);
    let owner = function_id(&package, "interleaved");
    package["checked_term_data"]["body_locations"] = json!([
        (0, 0), (0, 2), (1, 1)
    ].map(|(occurrence, rank)| json!({
        "application": carrier,
        "occurrence": {"role": "expression", "ordinal": occurrence},
        "term_ordinal": rank,
        "location": {
            "origin": {"kind": "function_body", "function": owner, "name": "interleaved", "index": 0},
            "up": if rank == 0 { 0 } else { 1 },
            "down": [rank]
        }
    })));
    refresh_identity(&mut package);
    (package, carrier)
}

#[trace("FSpec-FR-322-AC-684", "FSpec-FR-322-AC-685")]
#[test]
fn protocol_reference_body_walk_preserves_interleaved_visits_and_paths() {
    let (package, carrier) = interleaved_protocol_body();
    let function = function_id(&package, "interleaved");
    let admitted = admitted(&package);
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = workspace(1 << 20);
    let mut cursor = admitted
        .body_locations_with_native_budget(&function, &bounds, &storage)
        .unwrap();
    for (rank, occurrence) in [0, 1, 0].into_iter().enumerate() {
        let visit = cursor.next_location().unwrap().unwrap();
        assert_eq!(json!(visit.row.application), carrier);
        assert_eq!(visit.row.occurrence.ordinal, occurrence);
        assert_eq!(visit.row.term_ordinal, rank as u64);
        assert_eq!(json!(visit.path), json!([rank]));
    }
    assert!(cursor.next_location().unwrap().is_none());
}

#[trace("FSpec-FR-322-AC-685")]
#[test]
fn protocol_reference_body_walk_refuses_missing_duplicate_and_wrong_rank() {
    let (package, _) = interleaved_protocol_body();
    let mutations = [
        (None, "/checked_term_data/body_locations"),
        (Some(0), "/checked_term_data/body_locations/2/term_ordinal"),
        (Some(3), "/checked_term_data/body_locations/1/term_ordinal"),
    ];
    for (rank, path) in mutations {
        let mut changed = package.clone();
        let rows = changed["checked_term_data"]["body_locations"]
            .as_array_mut()
            .unwrap();
        if let Some(rank) = rank {
            rows[2]["term_ordinal"] = json!(rank);
        } else {
            rows.remove(2);
        }
        refresh_identity(&mut changed);
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&changed) else {
            panic!("invalid carrier rank admitted at {path}");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::InvalidValue)
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|p| p.as_str()),
            Some(path)
        );
    }
}

#[trace("FSpec-FR-322-AC-684", "FSpec-FR-322-AC-685")]
#[test]
fn protocol_reference_body_rank_uses_structural_owner_order_across_functions() {
    let (mut package, carrier) = interleaved_protocol_body();
    let boolean = family_key("aaaa");
    function(
        &mut package,
        "before",
        &boolean,
        json!({"term": "reference", "target": carrier}),
        vec![],
        "pure_function",
        None,
    );
    settle(&mut package);
    rebuild_complete_source_map(&mut package);
    let first = function_id(&package, "before");
    let later = function_id(&package, "interleaved");
    assert!(
        first < later,
        "full function identity orders the inserted owner first"
    );
    let rows = package["checked_term_data"]["body_locations"]
        .as_array_mut()
        .unwrap();
    for row in rows.iter_mut() {
        row["term_ordinal"] = json!(row["term_ordinal"].as_u64().unwrap() + 1);
    }
    rows.insert(0, json!({
        "application": carrier,
        "occurrence": {"role": "expression", "ordinal": 0},
        "term_ordinal": 0,
        "location": {
            "origin": {"kind": "function_body", "function": first, "name": "before", "index": 1},
            "up": 0, "down": [9]
        }
    }));
    refresh_identity(&mut package);

    let admitted = admitted(&package);
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = workspace(1 << 20);
    for (owner, expected) in [
        (first, &[(0, 0, 9)][..]),
        (later, &[(1, 0, 0), (2, 1, 1), (3, 0, 2)][..]),
    ] {
        let mut cursor = admitted
            .body_locations_with_native_budget(&owner, &bounds, &storage)
            .unwrap();
        for &(rank, occurrence, path) in expected {
            let row = cursor.next_location().unwrap().unwrap();
            assert_eq!(json!(row.row.application), carrier);
            assert_eq!(row.row.term_ordinal, rank);
            assert_eq!(row.row.occurrence.ordinal, occurrence);
            assert_eq!(json!(row.path), json!([path]));
        }
        assert!(cursor.next_location().unwrap().is_none());
    }

    let rows = package["checked_term_data"]["body_locations"]
        .as_array_mut()
        .unwrap();
    for row in &mut rows[1..] {
        row["term_ordinal"] = json!(row["term_ordinal"].as_u64().unwrap() + 1);
    }
    refresh_identity(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("a gap after the first owner must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some("/checked_term_data/body_locations/1/term_ordinal"),
    );
}

fn sidecar_rows(package: &Value, function: &CheckedNodeId) -> Vec<(CheckedNodeId, u64)> {
    package["checked_term_data"]["body_locations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["location"]["origin"]["function"] == json!(function))
        .map(|row| {
            (
                serde_json::from_value(row["application"].clone()).unwrap(),
                row["term_ordinal"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn call(package: &mut Value, target: &Value, result: &str) -> Value {
    expression_application(
        package,
        "call",
        "call",
        "filament.op.function.call",
        result,
        vec![json!({"term":"reference","target":target})],
    )
}

#[trace("TC-491", "FR-038-AC-581", "FR-322-AC-490")]
#[test]
fn caller_before_guarded_callee_keeps_each_walk_separate() {
    let boolean = family_key("aaaa");
    let mut package = v2_all_families();
    let guarded_term = expression_application(
        &mut package,
        "binary",
        "binary",
        "filament.op.boolean.and",
        &boolean,
        vec![
            json!({"term":"literal","type":node_id(&boolean),"value_kind":"boolean","value":true}),
            json!({"term":"literal","type":node_id(&boolean),"value_kind":"boolean","value":false}),
        ],
    );
    let guarded_body = expression_application(
        &mut package,
        "conditional",
        "conditional",
        "filament.op.control.if",
        &boolean,
        vec![
            json!({"term":"literal","type":node_id(&boolean),"value_kind":"boolean","value":true}),
            json!({"term":"reference","target":guarded_term}),
            json!({"term":"literal","type":node_id(&boolean),"value_kind":"boolean","value":false}),
        ],
    );
    let guarded = function(
        &mut package,
        "guarded",
        &boolean,
        json!({"term":"reference","target":guarded_body}),
        vec![],
        "pure_function",
        None,
    );
    let caller_call = call(&mut package, &guarded, &boolean);
    function(
        &mut package,
        "caller",
        &boolean,
        json!({"term":"reference","target":caller_call}),
        vec![],
        "pure_function",
        None,
    );
    let package = package_with_rows(package);
    let admitted = admitted(&package);
    let caller = function_id(&package, "caller");
    let guarded = function_id(&package, "guarded");
    let caller_call_id: CheckedNodeId = serde_json::from_value(caller_call.clone()).unwrap();
    assert_eq!(
        cursor_rows(&admitted, &caller),
        vec![(caller_call_id.clone(), 0)]
    );
    let guarded_rows = cursor_rows(&admitted, &guarded);
    assert_eq!(guarded_rows.len(), 1);
    let guarded_term_id: CheckedNodeId = serde_json::from_value(guarded_term).unwrap();
    assert!(guarded_rows
        .iter()
        .all(|(application, _)| application == &guarded_term_id));
}

#[trace("TC-491", "FR-038-AC-581", "FR-322-AC-490", "FR-322-AC-291")]
#[test]
fn shared_k_call_plus_one_is_walked_once_per_function() {
    let integer = family_key("a3a3");
    let mut package = v2_all_families();
    let k = function(
        &mut package,
        "k",
        &integer,
        json!({"term":"literal","type":node_id(&integer),"value_kind":"integer","value":"2"}),
        vec![],
        "pure_function",
        None,
    );
    let k_call = call(&mut package, &k, &integer);
    let shared_add = expression_application(
        &mut package,
        "binary",
        "binary",
        "filament.op.integer.add",
        &integer,
        vec![
            json!({"term":"reference","target":k_call}),
            json!({"term":"literal","type":node_id(&integer),"value_kind":"integer","value":"1"}),
        ],
    );
    function(
        &mut package,
        "first",
        &integer,
        json!({"term":"reference","target":shared_add}),
        vec![],
        "pure_function",
        None,
    );
    function(
        &mut package,
        "second",
        &integer,
        json!({"term":"reference","target":shared_add}),
        vec![],
        "pure_function",
        None,
    );
    let package = package_with_rows(package);
    let admitted = admitted(&package);
    let first_node = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| {
            node["node_tag"] == "function" && node["declaration"]["qualified_name"][1] == "first"
        })
        .unwrap();
    let shared_add_value = first_node["body"]["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|member| member["name"] == "body")
        .unwrap()["value"]["target"]
        .clone();
    let shared_add_id: CheckedNodeId = serde_json::from_value(shared_add_value.clone()).unwrap();
    let shared_add_node = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["node_id"] == shared_add_value)
        .unwrap();
    let k_call_id: CheckedNodeId =
        serde_json::from_value(shared_add_node["body"]["arguments"][0]["target"].clone()).unwrap();
    let expected = [(shared_add_id, 0), (k_call_id, 0)];
    for name in ["first", "second"] {
        let function = function_id(&package, name);
        let rows = cursor_rows(&admitted, &function);
        let ordinal = u64::from(name == "second");
        let expected = expected
            .iter()
            .map(|(application, _)| (application.clone(), ordinal))
            .collect::<Vec<_>>();
        assert_eq!(rows, expected);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows.iter().map(|(_, ordinal)| *ordinal).collect::<Vec<_>>(),
            [ordinal, ordinal]
        );
    }
    assert!(cursor_rows(&admitted, &function_id(&package, "k")).is_empty());
}

#[trace("TC-491", "FR-038-AC-581", "FR-322-AC-490")]
#[test]
fn mutual_even_odd_calls_do_not_cross_function_boundaries() {
    let boolean = family_key("aaaa");
    let mut package = v2_all_families();
    let even_id = node_id("qualified:Example/even");
    let odd_id = node_id("qualified:Example/odd");
    let even_call = call(&mut package, &odd_id, &boolean);
    let odd_call = call(&mut package, &even_id, &boolean);
    let even = function(
        &mut package,
        "even",
        &boolean,
        json!({"term":"reference","target":even_call}),
        vec![],
        "recursive_function",
        Some("parity"),
    );
    let odd = function(
        &mut package,
        "odd",
        &boolean,
        json!({"term":"reference","target":odd_call}),
        vec![],
        "recursive_function",
        Some("parity"),
    );
    assign_recursion_group(
        &mut package,
        "parity",
        &[even, even_call.clone(), odd, odd_call.clone()],
    );
    let package = package_with_rows(package);
    let admitted = admitted(&package);
    for name in ["even", "odd"] {
        let function = function_id(&package, name);
        let rows = cursor_rows(&admitted, &function);
        assert_eq!(rows, sidecar_rows(&package, &function));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, 0);
    }
}

#[trace("TC-491", "FR-038-AC-581", "FR-322-AC-490")]
#[test]
fn caller_before_unguarded_inc_does_not_enter_inc_body() {
    let integer = family_key("a3a3");
    let mut package = v2_all_families();
    let inc_parameter = node_id("value/parameter/inc-x");
    package["semantic_graph"]["nodes"].as_array_mut().unwrap().push(json!({
        "node_id":inc_parameter,"schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"value","semantic_form":"parameter","semantic_type":node_id(&integer),
        "dependencies":[],"occurrences":[{"role":"expression","ordinal":0}],
        "body":{"term":"aggregate","members":[
            {"term":"binding","name":"name","value":{"term":"literal","type":node_id(&family_key("a1a1")),"value_kind":"text","value":"x"}},
            {"term":"binding","name":"level","value":{"term":"literal","type":node_id(&family_key("a3a3")),"value_kind":"integer","value":"0"}}
        ]}
    }));
    let plus = expression_application(
        &mut package,
        "binary",
        "binary",
        "filament.op.integer.add",
        &integer,
        vec![
            json!({"term":"reference","target":inc_parameter.clone()}),
            json!({"term":"literal","type":node_id(&integer),"value_kind":"integer","value":"1"}),
        ],
    );
    let inc = function(
        &mut package,
        "inc",
        &integer,
        json!({"term":"reference","target":plus}),
        vec![reference("value/parameter/inc-x")],
        "pure_function",
        None,
    );
    let caller_call = expression_application(
        &mut package,
        "call",
        "call",
        "filament.op.function.call",
        &integer,
        vec![
            json!({"term":"reference","target":inc}),
            json!({"term":"literal","type":node_id(&integer),"value_kind":"integer","value":"4"}),
        ],
    );
    function(
        &mut package,
        "caller",
        &integer,
        json!({"term":"reference","target":caller_call}),
        vec![],
        "pure_function",
        None,
    );
    let package = package_with_rows(package);
    let admitted = admitted(&package);
    let caller_rows = cursor_rows(&admitted, &function_id(&package, "caller"));
    let inc_rows = cursor_rows(&admitted, &function_id(&package, "inc"));
    assert_eq!(
        caller_rows,
        sidecar_rows(&package, &function_id(&package, "caller"))
    );
    assert_eq!(
        inc_rows,
        sidecar_rows(&package, &function_id(&package, "inc"))
    );
    assert_eq!(caller_rows.len(), 1);
    assert_eq!(inc_rows.len(), 1);
    assert_eq!((caller_rows[0].1, inc_rows[0].1), (0, 0));
}

#[trace("TC-491", "FR-038-AC-581", "FR-322-AC-490", "FR-322-AC-291")]
#[test]
fn interleaved_function_rows_still_reject_a_duplicate_body_location_key() {
    let integer = family_key("a3a3");
    let mut package = v2_all_families();
    let shared = expression_application(
        &mut package,
        "binary",
        "binary",
        "filament.op.integer.add",
        &integer,
        vec![
            json!({"term":"literal","type":node_id(&integer),"value_kind":"integer","value":"1"}),
            json!({"term":"literal","type":node_id(&integer),"value_kind":"integer","value":"1"}),
        ],
    );
    function(
        &mut package,
        "owner_a",
        &integer,
        json!({"term":"reference","target":shared}),
        vec![],
        "pure_function",
        None,
    );
    function(
        &mut package,
        "owner_b",
        &integer,
        json!({"term":"reference","target":shared}),
        vec![],
        "pure_function",
        None,
    );
    let mut package = package_with_rows(package);
    let owner_a = function_id(&package, "owner_a");
    let owner_b = function_id(&package, "owner_b");
    let rows = package["checked_term_data"]["body_locations"]
        .as_array()
        .unwrap();
    let row_a = rows
        .iter()
        .find(|row| row["location"]["origin"]["function"] == json!(owner_a))
        .unwrap()
        .clone();
    let row_b = rows
        .iter()
        .find(|row| row["location"]["origin"]["function"] == json!(owner_b))
        .unwrap()
        .clone();
    assert_eq!(row_a["application"], row_b["application"]);
    assert_eq!(row_a["occurrence"], row_b["occurrence"]);
    assert_eq!(row_a["term_ordinal"], 0);
    assert_eq!(row_b["term_ordinal"], 1);

    // Mutate B's package-wide ordinal to duplicate A/0 at the next row.
    let mut duplicate_b = row_b;
    duplicate_b["term_ordinal"] = json!(0);
    package["checked_term_data"]["body_locations"] = json!([row_a, duplicate_b, row_a]);
    refresh_identity(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("an interleaved duplicate body-location key must be refused");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::ConflictingDefinition)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        "/checked_term_data/body_locations/1"
    );
}

#[trace("TC-491", "FR-038-AC-581", "FR-322-AC-490")]
#[test]
fn a_function_node_at_the_body_root_is_rejected_before_body_walk() {
    let boolean = family_key("aaaa");
    let mut package = v2_all_families();
    let callee_term = expression_application(
        &mut package,
        "binary",
        "binary",
        "filament.op.boolean.and",
        &boolean,
        vec![
            json!({"term":"literal","type":node_id(&boolean),"value_kind":"boolean","value":true}),
            json!({"term":"literal","type":node_id(&boolean),"value_kind":"boolean","value":false}),
        ],
    );
    let callee = function(
        &mut package,
        "root_callee",
        &boolean,
        json!({"term":"reference","target":callee_term}),
        vec![],
        "pure_function",
        None,
    );
    function(
        &mut package,
        "root_caller",
        &boolean,
        json!({"term":"reference","target":callee}),
        vec![],
        "pure_function",
        None,
    );
    settle(&mut package);
    rebuild_body_locations(&mut package);
    let caller = package["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["declaration"]["qualified_name"][1] == "root_caller")
        .unwrap()["node_id"]
        .clone();
    package["checked_term_data"]["body_locations"]
        .as_array_mut()
        .unwrap()
        .retain(|row| row["location"]["origin"]["function"] != caller);
    refresh_identity(&mut package);

    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("a function node is not a valid expression result");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::TypeMismatch)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        "/semantic_graph/nodes/28"
    );
}

fn funded_fixture(
    depth: usize,
    shared: bool,
    wide: bool,
) -> (Box<CheckedPackageV2>, CheckedNodeId) {
    let integer = family_key("a3a3");
    let mut package = v2_all_families();
    let one =
        || json!({"term":"literal","type":node_id(&integer),"value_kind":"integer","value":"1"});
    // Keep graph references compact while the original fixture owner settles
    // their real structural IDs. Stringifying the preceding key at each level
    // would grow escaped test labels instead of exercising the body walker.
    let add = |package: &mut Value, arguments| {
        let label = format!(
            "funded-expression-{}",
            package["semantic_graph"]["nodes"].as_array().unwrap().len()
        );
        let body = json!({"term":"application","operator":"binary","operation":{"identity":"filament.op.integer.add","laws":[],"mode":null,"member":null,"leaves":[]},"result_type":node_id(&integer),"arguments":arguments});
        let mut node =
            crate::checked_package_v2_temporal::node_with_key(&label, "expression", "binary", body);
        node["semantic_type"] = node_id(&integer);
        node["occurrences"] = json!([{"role":"expression","ordinal":0}]);
        let id = node["node_id"].clone();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(node);
        id
    };
    let mut body = add(&mut package, vec![one(), one()]);
    for _ in 0..depth {
        body = add(
            &mut package,
            vec![json!({"term":"reference","target":body}), one()],
        );
    }
    if shared {
        body = add(
            &mut package,
            vec![
                json!({"term":"reference","target":body}),
                json!({"term":"reference","target":body}),
            ],
        );
    }
    function(
        &mut package,
        "funded",
        &integer,
        json!({"term":"reference","target":body}),
        vec![],
        "pure_function",
        None,
    );
    let mut package = package_with_rows(package);
    let id = function_id(&package, "funded");
    if wide {
        assert_eq!(depth, 0);
        assert!(!shared);
        let rows = package["checked_term_data"]["body_locations"]
            .as_array_mut()
            .unwrap();
        let row = rows
            .iter_mut()
            .find(|row| row["location"]["origin"]["function"] == json!(id))
            .unwrap();
        row["location"]["down"] = json!(["9007199254740992"]);
    }
    (admitted(&package), id)
}

/// A live storage owner holding at most `bound` bytes at once.
fn workspace(bound: u64) -> filament_exact::StorageBudget {
    filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, bound)
}

fn funded_native_run(
    package: &CheckedPackageV2,
    function: &CheckedNodeId,
    bounds: &filament_exact::Bounds,
    storage: &filament_exact::StorageBudget,
) -> Result<usize, filament_contract_model::CheckedBodyLocationCursorError<filament_exact::Stop>> {
    let mut cursor = package.body_locations_with_native_budget(function, bounds, storage)?;
    let mut count = 0;
    loop {
        match cursor.next_location() {
            Ok(Some(_)) => count += 1,
            Ok(None) => return Ok(count),
            Err(original) => {
                assert!(
                    cursor.next_location().unwrap().is_none(),
                    "failed native cursor is fused"
                );
                return Err(original);
            }
        }
    }
}

/// Every lent row with its rebuilt path, under the given caller context.
fn funded_rows(
    package: &CheckedPackageV2,
    function: &CheckedNodeId,
    storage: &filament_exact::StorageBudget,
) -> Vec<(
    filament_contract_model::CheckedBodySemanticLocation,
    Vec<filament_contract_model::CheckedKeyOrdinal>,
)> {
    let bounds = filament_contract_model::exact_fixture::bounds();
    let mut cursor = package
        .body_locations_with_native_budget(function, &bounds, storage)
        .unwrap();
    let mut rows = Vec::new();
    while let Some(location) = cursor.next_location().unwrap() {
        rows.push((location.row.clone(), location.path.to_vec()));
    }
    rows
}

#[trace(
    "FR-038-AC-665",
    "FR-038-AC-669",
    "FR-358-AC-2",
    "FR-358-AC-3",
    "TC-491"
)]
#[test]
fn funded_body_cursor_keeps_original_rows_least_storage_bound_and_repeated_deep_visits() {
    use filament_contract_model::CheckedBodyLocationCursorError as CursorError;
    use filament_exact::{CancelCause, PhysicalStop, Stop};
    let (package, function) = funded_fixture(32, true, false);
    let bounds = filament_contract_model::exact_fixture::bounds();
    let ample = workspace(1 << 28);
    let count = funded_native_run(&package, &function, &bounds, &ample).unwrap();
    assert_eq!(
        count, 67,
        "both incoming edges revisit all33 shared applications"
    );
    assert_eq!(ample.live(), 0, "a finished cursor holds no storage");

    // The least live-storage bound that admits the whole walk.
    let (mut low, mut high) = (0, 1_u64 << 28);
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        if funded_native_run(&package, &function, &bounds, &workspace(middle)).is_ok() {
            high = middle;
        } else {
            low = middle;
        }
    }
    let need = high;
    assert!(need > 0);
    let exact = workspace(need);
    assert_eq!(
        funded_native_run(&package, &function, &bounds, &exact).unwrap(),
        count
    );
    assert_eq!(exact.live(), 0);
    let short = workspace(need - 1);
    let CursorError::Budget(Stop::Physical(PhysicalStop::WorkspaceLimit { bound, .. })) =
        funded_native_run(&package, &function, &bounds, &short).unwrap_err()
    else {
        panic!("a storage bound below the need is a typed workspace stop");
    };
    assert_eq!(bound, need - 1);
    assert_eq!(short.live(), 0, "a stopped cursor returns every lease");
    let zero = workspace(0);
    assert!(matches!(
        funded_native_run(&package, &function, &bounds, &zero),
        Err(CursorError::Budget(Stop::Physical(
            PhysicalStop::WorkspaceLimit { bound: 0, .. }
        )))
    ));
    assert_eq!(zero.live(), 0);

    let cancelled = filament_contract_model::exact_fixture::bounds();
    cancelled.cancel().cancel(CancelCause::Deadline);
    let owner = workspace(1 << 28);
    assert!(matches!(
        funded_native_run(&package, &function, &cancelled, &owner),
        Err(CursorError::Budget(Stop::Cancelled {
            cause: CancelCause::Deadline
        }))
    ));
    assert_eq!(owner.live(), 0);

    // A dropped cursor and a restarted one share one owner without leaking.
    drop(
        package
            .body_locations_with_native_budget(&function, &bounds, &ample)
            .unwrap(),
    );
    assert_eq!(ample.live(), 0);
    assert_eq!(
        funded_native_run(&package, &function, &bounds, &ample).unwrap(),
        count
    );
    assert_eq!(
        funded_rows(&package, &function, &ample),
        funded_rows(&package, &function, &exact),
        "the least bound lends exactly the rows and paths an ample one does"
    );
    assert_eq!(funded_rows(&package, &function, &ample).len(), count);
}

#[trace("FR-038-AC-665", "FR-358-AC-3", "TC-491")]
#[test]
fn funded_body_cursor_leases_wide_owned_text_and_preserves_original_caller_error_and_cancel() {
    use filament_contract_model::{
        CheckedBodyLocationCursorError as CursorError, CheckedKeyOrdinal, CheckedTraversalBudget,
    };
    use filament_exact::{Bounds, CancelCause, PhysicalStop, Stop, StorageBudget};
    let (plain, id) = funded_fixture(0, false, false);
    let (wide, wide_id) = funded_fixture(0, false, true);
    let bounds = filament_contract_model::exact_fixture::bounds();
    // The storage a cursor holds while it lends its one row.
    let leased_while_lent = |package: &CheckedPackageV2, function: &CheckedNodeId| {
        let storage = workspace(1 << 28);
        let mut cursor = package
            .body_locations_with_native_budget(function, &bounds, &storage)
            .unwrap();
        let row = cursor.next_location().unwrap().expect("one application");
        let path = row.path.to_vec();
        let live = storage.live();
        assert!(cursor.next_location().unwrap().is_none());
        drop(cursor);
        assert_eq!(storage.live(), 0);
        (live, path)
    };
    let (plain_live, plain_path) = leased_while_lent(&plain, &id);
    let (wide_live, wide_path) = leased_while_lent(&wide, &wide_id);
    assert!(plain_path.is_empty());
    assert!(
        matches!(&wide_path[..], [CheckedKeyOrdinal::BeyondSafe(text)] if text.as_ref() == "9007199254740992")
    );
    let entry = std::mem::size_of::<CheckedKeyOrdinal>() as u64;
    // The path block holds four ordinal slots and the text copies 16 bytes.
    assert_eq!(wide_live - plain_live, 4 * entry + 16);
    let storage = workspace(wide_live - 1);
    assert!(matches!(
        funded_native_run(&wide, &wide_id, &bounds, &storage),
        Err(CursorError::Budget(Stop::Physical(
            PhysicalStop::WorkspaceLimit { .. }
        )))
    ));
    assert_eq!(storage.live(), 0);

    // The caller's own error type receives the stop unchanged.
    #[derive(Debug, PartialEq)]
    struct Original(Stop);
    impl From<Stop> for Original {
        fn from(stop: Stop) -> Self {
            Self(stop)
        }
    }
    struct Caller {
        bounds: Bounds,
        storage: StorageBudget,
    }
    impl CheckedTraversalBudget for Caller {
        type Error = Original;
        fn bounds(&self) -> &Bounds {
            &self.bounds
        }
        fn storage(&self) -> &StorageBudget {
            &self.storage
        }
    }
    let mut caller = Caller {
        bounds: filament_contract_model::exact_fixture::bounds(),
        storage: workspace(0),
    };
    let Err(CursorError::Budget(Original(stop))) =
        plain.body_locations_with_budget(&id, &mut caller)
    else {
        panic!("the caller's own error type is returned");
    };
    assert!(matches!(
        stop,
        Stop::Physical(PhysicalStop::WorkspaceLimit { bound: 0, .. })
    ));
    caller.storage = workspace(1 << 28);
    caller.bounds.cancel().cancel(CancelCause::Deadline);
    assert!(matches!(
        plain.body_locations_with_budget(&id, &mut caller),
        Err(CursorError::Budget(Original(Stop::Cancelled {
            cause: CancelCause::Deadline
        })))
    ));

    // Cancelling between steps stops the next one and returns the leases.
    let during = filament_contract_model::exact_fixture::bounds();
    let storage = workspace(1 << 28);
    let mut cursor = wide
        .body_locations_with_native_budget(&wide_id, &during, &storage)
        .unwrap();
    assert!(cursor.next_location().unwrap().is_some());
    during.cancel().cancel(CancelCause::Requested);
    let CursorError::Budget(Stop::Cancelled { cause }) = cursor.next_location().err().unwrap()
    else {
        panic!("advance preserves original cancellation");
    };
    assert_eq!(cause, CancelCause::Requested);
    assert!(cursor.next_location().unwrap().is_none());
    drop(cursor);
    assert_eq!(storage.live(), 0);
}

/// The lease follows the allocated path block, not the single stored ordinal:
/// growth reserves four ordinal slots and the copied text its own bytes.
#[trace("FR-038-AC-665", "FR-038-AC-669")]
#[test]
fn funded_body_cursor_leases_the_allocated_path_block_and_returns_it_when_finished() {
    use filament_contract_model::CheckedKeyOrdinal;
    let run = |wide| {
        let (package, function) = funded_fixture(0, false, wide);
        let bounds = filament_contract_model::exact_fixture::bounds();
        let storage = workspace(1 << 28);
        let mut cursor = package
            .body_locations_with_native_budget(&function, &bounds, &storage)
            .unwrap();
        let before = storage.live();
        let row = cursor
            .next_location()
            .unwrap()
            .expect("one original application");
        if wide {
            assert!(
                matches!(row.path, [CheckedKeyOrdinal::BeyondSafe(text)] if text.as_ref() == "9007199254740992")
            );
        } else {
            assert!(row.path.is_empty());
        }
        let during = storage.live();
        assert!(cursor.next_location().unwrap().is_none());
        assert_eq!(storage.live(), 0, "the finished cursor returns every lease");
        drop(cursor);
        assert_eq!(storage.live(), 0);
        (before, during)
    };
    let (plain_before, plain) = run(false);
    let (wide_before, wide) = run(true);
    assert_eq!(
        plain_before, wide_before,
        "setup is independent of the path"
    );
    let entry = std::mem::size_of::<CheckedKeyOrdinal>() as u64;
    assert_eq!(
        wide - plain,
        4 * entry + 16,
        "growth reserves four ordinal slots, but retains only one"
    );
}
