// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! FR-380: expose exact admitted scalar claim rows to SMT consumers.

use crate::checked_package_v2_parameters::parameters_package;
use crate::support::checked_package::{
    canonical, evidence_for, index_fixture_node_ids, node_id, rebuild_complete_source_map, settle,
    structural_fixture_id,
};
use filament_contract_model::{
    CheckedNativeTraversalBudget, CheckedPackageReadLimits, CheckedPackageV2,
    CheckedPackageV2ReadResult, CheckedScalarClaimError, CheckedScalarClaimErrorCode,
    CheckedScalarClaimSelection, CheckedTerm,
};
use filament_exact::{StorageBudget, StorageClass};
use ix_trace_rs::trace;
use serde_json::{json, Value};

fn binding(name: &str, value: Value) -> Value {
    json!({"term":"binding","name":name,"value":value})
}

/// Build an admitted value-validity record with two occurrences of the same
/// expression. The large literal is stored as decimal text so the typed read
/// must preserve its mathematical-integer magnitude exactly.
fn scalar_claim_package() -> Value {
    let mut package = parameters_package();
    let package_name = package["name"].clone();
    let division_law = json!({
        "authority":"agent-ix",
        "identity":"filament.value.integer-division.truncating/v1"
    });
    package["lock"]["definition_selections"]
        .as_array_mut()
        .expect("definition selections")
        .push(division_law.clone());
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("graph nodes");
    let integer = node_id("scalar_type/integer");
    let text = node_id("scalar_type/text");
    let owner_position = nodes
        .iter()
        .position(|node| node["node_tag"] == "function")
        .expect("function owner");
    let parameter_key = "value/parameter/n/0";
    let app_key = "expression/integer_div";
    nodes.push(json!({
        "node_id": node_id(parameter_key),
        "schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"value", "semantic_form":"parameter", "semantic_type":integer,
        "dependencies":[], "occurrences":[{"role":"expression","ordinal":0}],
        "body":{"term":"aggregate","members":[
            binding("name",json!({"term":"literal","type":text,"value_kind":"text","value":"n"})),
            binding("level",json!({"term":"literal","type":integer,"value_kind":"integer","value":"0"}))
        ]}
    }));
    let mut application_dependencies = vec![node_id(parameter_key), integer.clone()];
    application_dependencies.sort_by_key(structural_fixture_id);
    nodes.push(json!({
        "node_id": node_id(app_key),
        "schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"expression", "semantic_form":"binary", "semantic_type":integer,
        "dependencies":application_dependencies,
        "occurrences":[{"role":"expression","ordinal":0},{"role":"expression","ordinal":1}],
        "body":{"term":"application","operator":"binary",
            "operation":{"identity":"filament.op.integer.div",
                "laws":[{"role":"integer_division","definition":division_law}],
                "mode":null,"member":null,"leaves":[]},
            "result_type":integer,
            "arguments":[{"term":"reference","target":node_id(parameter_key)},
                {"term":"literal","type":integer,"value_kind":"integer","value":"0"}]}
    }));
    let boolean = node_id("scalar_type/boolean");
    let mut guard_dependencies = vec![node_id(parameter_key), boolean.clone()];
    guard_dependencies.sort_by_key(structural_fixture_id);
    nodes.push(json!({
        "node_id":node_id("expression/integer_ge"),
        "schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"expression", "semantic_form":"binary", "semantic_type":boolean,
        "dependencies":guard_dependencies,
        "occurrences":[{"role":"expression","ordinal":0}],
        "body":{"term":"application","operator":"binary",
            "operation":{"identity":"filament.op.integer.ge","laws":[],"mode":null,"member":null,"leaves":[]},
            "result_type":boolean,
            "arguments":[{"term":"reference","target":node_id(parameter_key)},
                {"term":"literal","type":integer,"value_kind":"integer","value":"1267650600228229401496703205376"}]}
    }));
    let mut root_dependencies = vec![
        node_id("expression/integer_ge"),
        node_id(app_key),
        boolean.clone(),
        integer.clone(),
    ];
    root_dependencies.sort_by_key(structural_fixture_id);
    nodes.push(json!({
        "node_id":node_id("expression/conditional"),
        "schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"expression", "semantic_form":"conditional", "semantic_type":integer,
        "dependencies":root_dependencies,
        "occurrences":[{"role":"expression","ordinal":0}],
        "body":{"term":"application","operator":"conditional",
            "operation":{"identity":"filament.op.control.if","laws":[],"mode":null,"member":null,"leaves":[]},
            "result_type":integer,
            "arguments":[{"term":"reference","target":node_id("expression/integer_ge")},
                {"term":"reference","target":node_id(app_key)},
                {"term":"reference","target":node_id(app_key)}]}
    }));
    let parameter_position = nodes.len() - 4;
    let application_position = nodes.len() - 3;
    let guard_position = nodes.len() - 2;
    nodes[owner_position]["semantic_type"] = integer.clone();
    let mut owner_dependencies = vec![node_id(parameter_key), node_id("expression/conditional")];
    owner_dependencies.sort_by_key(structural_fixture_id);
    nodes[owner_position]["dependencies"] = json!(owner_dependencies);
    nodes[owner_position]["body"] = json!({"term":"aggregate","members":[
        binding("parameters",json!({"term":"aggregate","members":[
            {"term":"reference","target":node_id(parameter_key)}]})),
        binding("body",json!({"term":"reference","target":node_id("expression/conditional")}))
    ]});
    settle(&mut package);

    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("settled nodes");
    let owner = nodes[owner_position]["node_id"].clone();
    let parameter = nodes[parameter_position]["node_id"].clone();
    let application = nodes[application_position]["node_id"].clone();
    let guard = nodes[guard_position]["node_id"].clone();
    let bound = nodes
        .iter()
        .find(|node| node["semantic_form"] == "integer")
        .expect("integer bound")["node_id"]
        .clone();
    let mut dependencies = vec![
        owner.clone(),
        parameter.clone(),
        application.clone(),
        bound.clone(),
    ];
    dependencies.sort_by_key(structural_fixture_id);
    let bound_position = nodes
        .iter()
        .position(|node| node["node_id"] == bound)
        .expect("bound index");
    let mut record_positions = Vec::new();
    for occurrence in 0..2 {
        let mut path = json!([
            "claim", "value_validity", {"node":owner_position}, {"node":application_position},
            occurrence.to_string(), "bound", {"node":bound_position}, "conversion"
        ]);
        path.as_array_mut().expect("record path").extend([
            json!("path_condition"),
            json!(occurrence.to_string()),
            json!("roots"),
        ]);
        path.as_array_mut()
            .expect("record path")
            .extend([json!({"node":parameter_position}), json!("objects")]);
        let record_id = json!({"package":package_name,"path":path,"ordinal":0});
        let mut record_dependencies = dependencies.clone();
        record_dependencies.push(guard.clone());
        record_dependencies.sort_by_key(structural_fixture_id);
        record_dependencies.dedup();
        nodes.push(json!({
            "node_id":record_id,
            "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"claim", "semantic_form":"value_validity", "semantic_type":node_id("scalar_type/boolean"),
            "dependencies":record_dependencies,
            "occurrences":[{"role":"generated","ordinal":occurrence}],
            "body":{"term":"aggregate","members":[
                binding("owner",json!({"term":"reference","target":owner})),
                binding("application",json!({"term":"reference","target":application})),
                binding("occurrence",json!({"term":"literal","type":node_id("scalar_type/integer"),"value_kind":"integer","value":occurrence})),
                binding("result_bound",json!({"term":"reference","target":bound})),
                binding("conversion",json!({"term":"aggregate","members":[]})),
                binding("path_condition",json!({"term":"aggregate","members":[
                    {"term":"literal","type":node_id("scalar_type/integer"),"value_kind":"integer","value":occurrence}
                ]})),
                binding("extent_roots",json!({"term":"aggregate","members":[{"term":"reference","target":parameter}]})),
                binding("objects",json!({"term":"aggregate","members":[]}))
            ]}
        }));
        record_positions.push(nodes.len() - 1);
    }
    settle(&mut package);
    rebuild_complete_source_map(&mut package);
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let application = nodes[application_position]["node_id"].clone();
    let record_ids = record_positions
        .iter()
        .map(|position| nodes[*position]["node_id"].clone())
        .collect::<Vec<_>>();
    package["requirement_items"] = json!([
        {"claim":{"node":application,"occurrence":{"role":"expression","ordinal":0}},
            "kind":"value-validity","extent":{"classification":"unbounded","domains":[{
                "domain":{"type":"node","node":parameter.clone(),"path":[]},"kind":"integer"}]},
            "record":record_ids[0]},
        {"claim":{"node":application,"occurrence":{"role":"expression","ordinal":1}},
            "kind":"value-validity","extent":{"classification":"unbounded","domains":[{
                "domain":{"type":"node","node":parameter,"path":[]},"kind":"integer"}]},
            "record":record_ids[1]}
    ]);
    package["path_condition_frames"] = json!([
        {"parent":null,"guard":{"node":guard.clone(),"occurrence":{"role":"expression","ordinal":0}},"holds":true},
        {"parent":null,"guard":{"node":guard,"occurrence":{"role":"expression","ordinal":0}},"holds":false}
    ]);
    let source_map = package["source_map"].as_array_mut().expect("source map");
    for (ordinal, record) in record_ids.iter().enumerate() {
        let application_region = source_map
            .iter()
            .find(|row| row["node_id"] == application && row["ordinal"] == ordinal)
            .expect("application occurrence region")["regions"][0]
            .clone();
        let record_source = source_map
            .iter_mut()
            .find(|row| row["node_id"] == *record)
            .expect("record source row");
        record_source["regions"][0] = application_region;
    }
    package
}

fn read(package: &Value) -> (CheckedPackageV2ReadResult, Value) {
    let mut wire = package.clone();
    index_fixture_node_ids(&mut wire);
    let bytes = canonical(&wire);
    let evidence = evidence_for(&wire);
    let result = CheckedPackageV2::read(&bytes, CheckedPackageReadLimits::bounded(), &evidence);
    (result, wire)
}

#[trace("FR-380-AC-1", "FR-380-AC-2")]
#[test]
fn public_div14_scalar_claim_view_preserves_exact_terms_and_rejects_swapped_selection() {
    let package = scalar_claim_package();
    let (read_result, wire) = read(&package);
    let CheckedPackageV2ReadResult::Admitted(admitted) = read_result else {
        panic!("the scalar-claim fixture is admitted")
    };
    let parameter_id = wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("indexed graph nodes")
        .iter()
        .find(|node| {
            node["node_tag"] == "value"
                && node["semantic_form"] == "parameter"
                && node["body"]["members"][0]["name"] == "name"
                && node["body"]["members"][0]["value"]["value"] == "n"
        })
        .expect("the added n scalar parameter")
        .get("node_id")
        .expect("parameter node identity");
    let parameter_id: filament_contract_model::CheckedNodeId =
        serde_json::from_value(parameter_id.clone()).expect("typed parameter identity");
    let owner_id = wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("indexed graph nodes")
        .iter()
        .find(|node| node["node_tag"] == "function")
        .expect("function owner")
        .get("node_id")
        .expect("function identity");
    let owner_id: filament_contract_model::CheckedNodeId =
        serde_json::from_value(owner_id.clone()).expect("typed function identity");
    let integer_type_id = wire["semantic_graph"]["nodes"]
        .as_array()
        .expect("indexed graph nodes")
        .iter()
        .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == "integer")
        .expect("the admitted integer result type")
        .get("node_id")
        .expect("integer type identity");
    let integer_type_id: filament_contract_model::CheckedNodeId =
        serde_json::from_value(integer_type_id.clone()).expect("typed integer type identity");
    let record_id: filament_contract_model::CheckedNodeId =
        serde_json::from_value(wire["requirement_items"][0]["record"].clone())
            .expect("typed value-validity record identity");
    let rows = admitted.requirement_items();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].claim, rows[1].claim);
    assert_ne!(rows[0].occurrence, rows[1].occurrence);

    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = StorageBudget::new(StorageClass::Workspace, 1 << 30);
    let mut original = CheckedNativeTraversalBudget::new(&bounds, &storage);
    let view = admitted
        .scalar_claim(
            CheckedScalarClaimSelection {
                request_index: 0,
                claim: &rows[0].claim,
                occurrence: &rows[0].occurrence,
            },
            &mut original,
        )
        .expect("the exact admitted claim selection is readable");
    assert_eq!(view.request_index, 0);
    assert_eq!(view.item.occurrence, rows[0].occurrence);
    assert_eq!(view.record.occurrence, rows[0].occurrence.ordinal);
    assert_eq!(view.record.node, record_id);
    assert_ne!(view.record.node, view.record.application);
    assert_eq!(view.record.owner, owner_id);
    assert_eq!(view.record.application, rows[0].claim);
    assert_eq!(view.record.result_bound, integer_type_id);
    assert!(matches!(
        &view.item.extent,
        filament_contract_model::RequirementExtent::Unbounded(_)
    ));
    assert_eq!(view.operation.identity, "filament.op.integer.div");
    assert_eq!(view.operation.laws.len(), 1);
    assert_eq!(
        view.operation.laws[0].definition.identity.as_ref(),
        "filament.value.integer-division.truncating/v1"
    );
    assert_eq!(
        serde_json::to_value(view.operation.laws[0].role).expect("law role serializes"),
        json!("integer_division")
    );
    assert!(view.operation.mode.is_none());
    assert_eq!(view.result_bound, &view.record.result_bound);
    assert!(std::ptr::eq(
        view.result_bound_term,
        admitted
            .term(view.result_bound)
            .expect("the selected result-bound term is admitted")
    ));
    assert_eq!(
        view.lock
            .definition_selections
            .iter()
            .find(|selection| {
                selection.identity.as_ref() == "filament.value.integer-division.truncating/v1"
            })
            .map(|selection| selection.identity.as_ref()),
        Some("filament.value.integer-division.truncating/v1")
    );
    assert_eq!(
        serde_json::to_value(&view.lock.profile_selections).expect("typed profiles serialize"),
        wire["lock"]["profile_selections"]
    );
    assert_eq!(
        serde_json::to_value(&view.lock.dependency_selections)
            .expect("typed dependencies serialize"),
        wire["lock"]["dependency_selections"]
    );
    assert!(std::ptr::eq(view.lock, admitted.lock()));
    let guards = view.guards.iter().collect::<Vec<_>>();
    assert_eq!(guards.len(), 1);
    assert!(guards[0].holds);
    let CheckedTerm::Application {
        result_type,
        arguments,
        ..
    } = view.application
    else {
        panic!("the selected DIV-14 claim retains its typed application")
    };
    assert_eq!(result_type, view.application_result_type);
    let Some(CheckedTerm::Reference { target }) = arguments.first() else {
        panic!("the selected division retains its first declared parameter")
    };
    assert_eq!(target, &parameter_id);
    let Some(parameter_term) = admitted.term(target) else {
        panic!("the selected parameter reference resolves in the admitted graph")
    };
    assert_eq!(
        serde_json::to_value(parameter_term).expect("parameter term serializes"),
        json!({"term":"aggregate","members":[
            binding("name",json!({"term":"literal","type":wire["semantic_graph"]["nodes"]
                .as_array().expect("nodes").iter()
                .find(|node| node["semantic_form"] == "text").expect("text type")["node_id"],
                "value_kind":"text","value":"n"})),
            binding("level",json!({"term":"literal","type":integer_type_id,
                "value_kind":"integer","value":"0"}))
        ]})
    );
    let Some(CheckedTerm::Literal { value, .. }) = arguments.get(1) else {
        panic!("the selected DIV-14 application retains its zero divisor")
    };
    assert_eq!(
        serde_json::to_value(value).expect("divisor payload serializes"),
        json!("0")
    );
    let Some(CheckedTerm::Application {
        operation,
        arguments: guard_arguments,
        ..
    }) = admitted.term(guards[0].guard)
    else {
        panic!("the selected occurrence retains its typed path guard")
    };
    assert_eq!(operation.identity(), Some("filament.op.integer.ge"));
    let Some(CheckedTerm::Literal {
        value: guard_threshold,
        ..
    }) = guard_arguments.get(1)
    else {
        panic!("the guard retains its exact large integer threshold")
    };
    assert_eq!(
        serde_json::to_value(guard_threshold).expect("guard threshold serializes"),
        json!("1267650600228229401496703205376"),
        "the admitted guard integer magnitude above 2^100 remains exact"
    );

    let second = admitted
        .scalar_claim(
            CheckedScalarClaimSelection {
                request_index: 1,
                claim: &rows[1].claim,
                occurrence: &rows[1].occurrence,
            },
            &mut original,
        )
        .expect("the second occurrence is independently selectable");
    assert_eq!(second.request_index, 1);
    assert_eq!(second.record.occurrence, 1);
    assert_eq!(
        second.guards.iter().next().map(|guard| guard.holds),
        Some(false)
    );

    let mut wrong_claim = rows[0].claim.clone();
    wrong_claim.ordinal = wrong_claim.ordinal.saturating_add(1);
    assert!(matches!(
        admitted.scalar_claim(
            CheckedScalarClaimSelection {
                request_index: 0,
                claim: &wrong_claim,
                occurrence: &rows[0].occurrence,
            },
            &mut original,
        ),
        Err(CheckedScalarClaimError::Selection {
            request_index: 0,
            code: CheckedScalarClaimErrorCode::ClaimMismatch,
        })
    ));
    assert!(matches!(
        admitted.scalar_claim(
            CheckedScalarClaimSelection {
                request_index: 2,
                claim: &rows[0].claim,
                occurrence: &rows[0].occurrence,
            },
            &mut original,
        ),
        Err(CheckedScalarClaimError::Selection {
            request_index: 2,
            code: CheckedScalarClaimErrorCode::MissingRequest,
        })
    ));
    let mut wrong_occurrence = rows[0].occurrence.clone();
    wrong_occurrence.ordinal = wrong_occurrence.ordinal.saturating_add(1);
    assert!(matches!(
        admitted.scalar_claim(
            CheckedScalarClaimSelection {
                request_index: 0,
                claim: &rows[0].claim,
                occurrence: &wrong_occurrence,
            },
            &mut original,
        ),
        Err(CheckedScalarClaimError::Selection {
            request_index: 0,
            code: CheckedScalarClaimErrorCode::OccurrenceMismatch,
        })
    ));
}
