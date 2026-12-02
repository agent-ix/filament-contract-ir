// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Strict-reader and lazy-cursor probes for FSpec FR-322's function body walk.

use crate::support::checked_package::{
    application_key_in_group, application_node_key, canonical, evidence_for, family_key, node_id,
    reassign_node_id, rebuild_body_locations, refresh_identity, settle, v2_all_families,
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
    let mut cursor = package.body_locations(function, 100_000).unwrap();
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

fn funded_native_run(
    package: &CheckedPackageV2,
    function: &CheckedNodeId,
    budget: &mut filament_contract_model::NativeJoinBudget,
    cancel: &filament_exact::Cancel,
) -> Result<
    usize,
    filament_contract_model::CheckedBodyLocationCursorError<
        filament_contract_model::CheckedTraversalBudgetError,
    >,
> {
    let mut cursor = package.body_locations_with_native_budget(function, budget, cancel)?;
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

#[trace(
    "FR-038-AC-665",
    "FR-038-AC-669",
    "FR-358-AC-2",
    "FR-358-AC-3",
    "TC-491"
)]
#[test]
fn funded_body_cursor_keeps_original_prefix_exact_limits_and_repeated_deep_visits() {
    use filament_contract_model::{
        CheckedBodyLocationCursorError as CursorError, CheckedTraversalBudgetError as Error,
        NativeJoinBudget, NativeJoinChargeKind as Kind, NativeJoinLocus, NativeJoinLocusSource,
    };
    let (package, function) = funded_fixture(32, true, false);
    let original = NativeJoinLocus {
        source: NativeJoinLocusSource::Package,
        form: "caller_before_body",
    };
    let prepay = |budget: &mut NativeJoinBudget| {
        budget.accounted_charge(Kind::Work, 7, original).unwrap();
        budget.accounted_charge(Kind::Storage, 3, original).unwrap();
    };
    let cancel = filament_exact::Cancel::new();
    let mut measured = NativeJoinBudget::new(10_000_000, 10_000_000);
    prepay(&mut measured);
    let count = funded_native_run(&package, &function, &mut measured, &cancel).unwrap();
    assert_eq!(
        count, 67,
        "both incoming edges revisit all33 shared applications"
    );
    let paid = measured.consumed();
    let mut exact = NativeJoinBudget::new(paid.work, paid.storage);
    prepay(&mut exact);
    assert_eq!(
        funded_native_run(&package, &function, &mut exact, &cancel).unwrap(),
        count
    );
    assert_eq!(exact.consumed(), paid);
    assert_eq!(
        exact.read_storage_consumed(),
        0,
        "native logical storage is a separate owner"
    );
    for kind in [Kind::Work, Kind::Storage] {
        let mut short = NativeJoinBudget::new(
            paid.work - u64::from(kind == Kind::Work),
            paid.storage - u64::from(kind == Kind::Storage),
        );
        prepay(&mut short);
        let CursorError::Budget(Error::Exhausted {
            denied,
            bound,
            paid: prefix,
            locus,
        }) = funded_native_run(&package, &function, &mut short, &cancel).unwrap_err()
        else {
            panic!("original native denial required");
        };
        assert_eq!(denied.kind, kind);
        assert_eq!(short.first_unpaid(), Some(denied));
        assert_eq!(short.first_unpaid_locus(), Some(locus));
        assert_eq!(short.consumed(), prefix);
        assert_eq!(
            bound,
            if kind == Kind::Work {
                paid.work - 1
            } else {
                paid.storage - 1
            }
        );
        assert!(denied.amount > 0);
    }
    let mut zero = NativeJoinBudget::new(0, 0);
    assert!(
        matches!(package.body_locations_with_native_budget(&function, &mut zero, &cancel), Err(CursorError::Budget(Error::Exhausted { denied, paid, .. })) if denied.kind == Kind::Work && denied.amount == 1 && paid.work == 0 && paid.storage == 0)
    );
    let mut storage_zero = NativeJoinBudget::new(10_000_000, 0);
    assert!(
        matches!(package.body_locations_with_native_budget(&function, &mut storage_zero, &cancel), Err(CursorError::Budget(Error::Exhausted { denied, paid, .. })) if denied.kind == Kind::Storage && paid.work > 0 && paid.storage == 0)
    );
    let before = measured.consumed();
    drop(
        package
            .body_locations_with_native_budget(&function, &mut measured, &cancel)
            .unwrap(),
    );
    assert!(measured.consumed().work > before.work);
    assert!(measured.consumed().storage > before.storage);
    assert_eq!(
        funded_native_run(&package, &function, &mut measured, &cancel).unwrap(),
        count
    );
    let mut legacy = package.body_locations(&function, 100_000).unwrap();
    let mut original = NativeJoinBudget::new(10_000_000, 10_000_000);
    let mut funded = package
        .body_locations_with_native_budget(&function, &mut original, &cancel)
        .unwrap();
    for _ in 0..count {
        let left = legacy.next_location().unwrap().unwrap();
        let right = funded.next_location().unwrap().unwrap();
        assert_eq!(left.row, right.row);
        assert_eq!(left.path, right.path);
    }
    assert!(legacy.next_location().unwrap().is_none());
    assert!(funded.next_location().unwrap().is_none());
}

#[trace("FR-038-AC-665", "FR-358-AC-3", "TC-491")]
#[test]
fn funded_body_cursor_pays_wide_owned_text_and_preserves_original_caller_error_and_cancel() {
    use filament_contract_model::{
        CheckedBodyLocationCursorError as CursorError, CheckedTraversalBudget,
        CheckedTraversalBudgetError as Error, NativeJoinBudget,
    };
    let cancel = filament_exact::Cancel::new();
    let (plain, id) = funded_fixture(0, false, false);
    let (wide, wide_id) = funded_fixture(0, false, true);
    let mut plain_budget = NativeJoinBudget::new(10_000_000, 10_000_000);
    let mut wide_budget = NativeJoinBudget::new(10_000_000, 10_000_000);
    funded_native_run(&plain, &id, &mut plain_budget, &cancel).unwrap();
    funded_native_run(&wide, &wide_id, &mut wide_budget, &cancel).unwrap();
    // One initialized ordinal, one text owner and its16 copied bytes.
    // The other three reserved ordinal slots are not retained ownership.
    assert_eq!(
        wide_budget.consumed().storage - plain_budget.consumed().storage,
        1 + 1 + 16
    );
    let mut original = NativeJoinBudget::new(10_000_000, wide_budget.consumed().storage - 1);
    assert!(
        matches!(funded_native_run(&wide, &wide_id, &mut original, &cancel), Err(CursorError::Budget(Error::Exhausted { denied, .. })) if denied.kind == filament_contract_model::NativeJoinChargeKind::Storage)
    );
    #[derive(Debug, thiserror::Error)]
    #[error("original caller diagnostic {0}")]
    struct Original(u64);
    struct Borrowed<'a>(&'a Original);
    impl<'a> CheckedTraversalBudget for Borrowed<'a> {
        type Error = &'a Original;
        fn charge(
            &mut self,
            _: filament_contract_model::CheckedTraversalCharge,
        ) -> Result<(), Self::Error> {
            Err(self.0)
        }
    }
    static ORIGINAL: Original = Original(2790);
    let mut adapter = Borrowed(&ORIGINAL);
    assert!(
        matches!(plain.body_locations_with_budget(&id, &mut adapter), Err(CursorError::Budget(error)) if std::ptr::eq(error, &ORIGINAL))
    );
    let during = filament_exact::Cancel::new();
    let mut original = NativeJoinBudget::new(10_000_000, 10_000_000);
    let mut cursor = wide
        .body_locations_with_native_budget(&wide_id, &mut original, &during)
        .unwrap();
    assert!(cursor.next_location().unwrap().is_some());
    during.cancel(filament_exact::CancelCause::Requested);
    let CursorError::Budget(Error::Cancelled { cause, paid, .. }) =
        cursor.next_location().err().unwrap()
    else {
        panic!("advance preserves original cancellation");
    };
    assert_eq!(cause, filament_exact::CancelCause::Requested);
    assert!(cursor.next_location().unwrap().is_none());
    drop(cursor);
    assert_eq!(paid, original.consumed());
    assert_eq!(original.first_unpaid(), None);

    let handle = std::sync::Arc::new(std::sync::OnceLock::<filament_exact::Cancel>::new());
    let observed = std::sync::Arc::downgrade(&handle);
    let polls = std::sync::atomic::AtomicUsize::new(0);
    let cancel = filament_exact::Cancel::observing(move || {
        if polls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 4 {
            observed
                .upgrade()
                .unwrap()
                .get()
                .unwrap()
                .cancel(filament_exact::CancelCause::Deadline);
        }
    });
    assert!(handle.set(cancel.clone()).is_ok());
    let mut original = NativeJoinBudget::new(10_000_000, 10_000_000);
    let CursorError::Budget(Error::Cancelled { cause, paid, .. }) =
        funded_native_run(&wide, &wide_id, &mut original, &cancel).unwrap_err()
    else {
        panic!("original cancellation required");
    };
    assert_eq!(cause, filament_exact::CancelCause::Deadline);
    assert_eq!(paid, original.consumed());
    assert!(paid.work > 0);
    assert_eq!(
        original.first_unpaid(),
        None,
        "cancellation is not a fabricated native denial"
    );
}

/// Actual initialized path LEN is independent of its growth capacity. The
/// external caller selects owned bytes while the native caller selects units.
#[trace("FR-038-AC-665", "FR-038-AC-669")]
#[test]
fn funded_body_cursor_external_ownership_uses_stored_len_not_spare_capacity() {
    use filament_contract_model::{
        CheckedKeyOrdinal, CheckedTraversalBudget, CheckedTraversalCharge,
    };
    #[derive(Default)]
    struct Original {
        owned_bytes: u128,
        logical_units: u128,
        reservations: u128,
    }
    impl CheckedTraversalBudget for Original {
        type Error = std::convert::Infallible;
        fn charge(&mut self, event: CheckedTraversalCharge) -> Result<(), Self::Error> {
            match event {
                CheckedTraversalCharge::Storage { footprint, .. } => {
                    self.owned_bytes += footprint.owned_bytes;
                    self.logical_units += footprint.logical_units;
                }
                CheckedTraversalCharge::AllocationReservation { bytes, .. } => {
                    self.reservations += bytes as u128;
                }
                CheckedTraversalCharge::Work { .. } => {}
            }
            Ok(())
        }
    }
    let run = |wide| {
        let (package, function) = funded_fixture(0, false, wide);
        let mut original = Original::default();
        let mut cursor = package
            .body_locations_with_budget(&function, &mut original)
            .unwrap();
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
        assert!(cursor.next_location().unwrap().is_none());
        drop(cursor);
        original
    };
    let plain = run(false);
    let wide = run(true);
    let entry = std::mem::size_of::<CheckedKeyOrdinal>() as u128;
    let text = std::mem::size_of::<String>() as u128;
    assert_eq!(
        wide.owned_bytes - plain.owned_bytes,
        entry + text + 16,
        "one initialized ordinal, the actual temporary String header, and copied text LEN"
    );
    assert_eq!(wide.logical_units - plain.logical_units, 1 + 1 + 16);
    assert_eq!(
        wide.reservations - plain.reservations,
        4 * entry + 16,
        "growth reserves four ordinal slots, but retains only one"
    );
}
