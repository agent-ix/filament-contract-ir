// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Anonymous Map type admission at the public checked-package boundary.

use crate::support::checked_package::{
    bounds_body, canonical, evidence_for, index_fixture_node_ids, integer_key, node_id, settle,
    v2_all_families,
};
use filament_contract_model::{
    CheckedNodeId, CheckedNodeKind, CheckedPackageReadLimits, CheckedPackageRefusalCause,
    CheckedPackageRefusalCode, CheckedPackageV2, CheckedPackageV2ReadResult, CheckedTerm,
    CompositeTypeForm, ExactTypeProjectionErrorCode, SelectedExactIdentities,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};

pub(crate) fn map_package() -> (Value, usize) {
    keyed_map_package("text", "integer")
}

/// A package with a `Map<key, value>` node over fresh scalar type nodes of
/// the two forms, which must differ.
pub(crate) fn keyed_map_package(key: &str, value: &str) -> (Value, usize) {
    let mut package = v2_all_families();
    let name = package["name"].clone();
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let mut ids = Vec::new();
    for form in [key, value] {
        let id = json!({"package": name, "path": ["scalar_type", form], "ordinal": 0});
        ids.push(id.clone());
        nodes.push(json!({
            "node_id": id, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "scalar_type", "semantic_form": form, "semantic_type": id,
            "dependencies": [], "occurrences": [{"role": "type", "ordinal": 0}],
            "body": {"term": "aggregate", "members": []}
        }));
    }
    let mut dependencies = ids.clone();
    dependencies.sort_by_key(|id| serde_json::from_value::<CheckedNodeId>(id.clone()).expect("id"));
    let id =
        json!({"package": name, "path": ["composite_type", "map", ids[0], ids[1]], "ordinal": 0});
    let position = nodes.len();
    nodes.push(json!({
        "node_id": id, "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "composite_type", "semantic_form": "map", "semantic_type": id,
        "dependencies": dependencies, "occurrences": [{"role": "type", "ordinal": 0}],
        "body": {"term": "aggregate", "members": [
            {"term": "binding", "name": "key", "value": {"term": "reference", "target": ids[0]}},
            {"term": "binding", "name": "value", "value": {"term": "reference", "target": ids[1]}}
        ]}
    }));
    settle(&mut package);
    index_fixture_node_ids(&mut package);
    (package, position)
}

pub(crate) fn read(package: &Value) -> CheckedPackageV2ReadResult {
    crate::read_and_account(
        &canonical(package),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(package),
    )
}

#[trace("TC-048", "FR-038-AC-488", "FR-038-AC-489")]
#[test]
fn map_keeps_both_ordered_type_operands() {
    let (package, position) = map_package();
    let admitted = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(value) => value,
        other => panic!("Map<Text,Integer> must admit: {other:?}"),
    };
    let id: CheckedNodeId =
        serde_json::from_value(package["semantic_graph"]["nodes"][position]["node_id"].clone())
            .expect("map id");
    assert_eq!(
        admitted.node_kind(&id),
        Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Map))
    );
    let Some(CheckedTerm::Aggregate { members, .. }) = admitted.term(&id) else {
        panic!("map body");
    };
    assert_eq!(members.len(), 2);
    for (ordinal, name) in ["key", "value"].iter().enumerate() {
        let CheckedTerm::Binding {
            name: actual,
            value,
            ..
        } = &members[ordinal]
        else {
            panic!("binding");
        };
        assert_eq!(actual.as_ref(), *name);
        let CheckedTerm::Reference { target } = value.as_ref() else {
            panic!("reference");
        };
        let expected: CheckedNodeId = serde_json::from_value(
            package["semantic_graph"]["nodes"][position - 2 + ordinal]["node_id"].clone(),
        )
        .expect("type id");
        assert_eq!(target, &expected);
        assert_eq!(
            id.path[2 + ordinal],
            filament_contract_model::CheckedNodePathSegment::Index(
                u64::try_from(position - 2 + ordinal).expect("index")
            )
        );
    }
    assert_eq!(
        admitted
            .graph()
            .node(position)
            .expect("graph position exists")
            .dependencies
            .len(),
        2
    );
    let projection = admitted
        .project_exact_type(
            &id,
            &filament_contract_model::SelectedExactIdentities::empty(),
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .expect("Map<Text,Integer> has an exact value projection");
    let filament_exact::ValueType::Map(map) = projection.value_type() else {
        panic!("exact Map type");
    };
    assert_eq!(map.values(), &filament_exact::ValueType::Integer);
    let denied = admitted
        .project_exact_type(
            &id,
            &filament_contract_model::SelectedExactIdentities::empty(),
            &mut filament_contract_model::NativeJoinBudget::new(2, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(2).cursor(),
        )
        .expect_err("Map key inspection consumes the bounded work budget");
    assert_eq!(
        denied.code,
        filament_contract_model::ExactTypeProjectionErrorCode::ExhaustedWork
    );
}

#[trace("TC-048", "FR-038-AC-490")]
#[test]
fn malformed_and_mismatched_map_refuse_at_published_locations() {
    let (mut package, position) = map_package();
    package["semantic_graph"]["nodes"][position]["body"]["members"]
        .as_array_mut()
        .expect("members")
        .pop();
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("missing value must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
    assert_eq!(refusal.cause, None);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{position}/body"))
    );

    let (mut package, position) = map_package();
    let other = package["semantic_graph"]["nodes"][position - 1]["node_id"].clone();
    package["semantic_graph"]["nodes"][position]["body"]["members"][0]["value"]["target"] =
        other.clone();
    package["semantic_graph"]["nodes"][position]["dependencies"] = json!([other]);
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("wrong key path must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidDerivedShape)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{position}"))
    );
}

#[trace("TC-048", "FR-038-AC-490")]
#[test]
fn nonscalar_key_refuses_at_map_node() {
    let (mut package, position) = map_package();
    let integer = package["semantic_graph"]["nodes"][position - 1]["node_id"].clone();
    let sequence = json!({"package": package["name"], "path": [
        "composite_type", "sequence", integer
    ], "ordinal": 0});
    let sequence_position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": sequence, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "composite_type", "semantic_form": "sequence",
            "semantic_type": sequence, "dependencies": [integer],
            "occurrences": [{"role": "type", "ordinal": 0}],
            "body": {"term": "aggregate", "members": [{"term": "reference", "target": integer}]}
        }));
    index_fixture_node_ids(&mut package);
    let sequence = package["semantic_graph"]["nodes"][sequence_position]["node_id"].clone();
    package["semantic_graph"]["nodes"][position]["node_id"]["path"][2] =
        json!({"node": sequence_position});
    let map = package["semantic_graph"]["nodes"][position]["node_id"].clone();
    package["semantic_graph"]["nodes"][position]["semantic_type"] = map;
    package["semantic_graph"]["nodes"][position]["body"]["members"][0]["value"]["target"] =
        sequence.clone();
    package["semantic_graph"]["nodes"][position]["dependencies"] = json!([sequence, integer]);
    settle(&mut package);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("Map<Sequence<Integer>,Text> shape must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidDerivedShape)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{position}"))
    );
}

#[trace("TC-048", "TC-468", "FR-038-AC-489", "FR-359-AC-2")]
#[test]
fn collection_bounds_remain_a_separate_node() {
    let (mut package, map_position) = map_package();
    let map = package["semantic_graph"]["nodes"][map_position]["node_id"].clone();
    let integer = node_id(&integer_key());
    let bound = json!({"package": package["name"], "path": [
        "bounded_domain", "collection_bounds", "min", integer, "1", "max", integer, "3", map
    ], "ordinal": 0});
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": bound, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "bounded_domain", "semantic_form": "collection_bounds",
            "semantic_type": map, "dependencies": [map],
            "occurrences": [{"role": "type", "ordinal": 0}], "body": bounds_body("1", "3")
        }));
    settle(&mut package);
    index_fixture_node_ids(&mut package);
    let admitted = match read(&package) {
        CheckedPackageV2ReadResult::Admitted(value) => value,
        other => panic!("bounded Map must admit: {other:?}"),
    };
    let id: CheckedNodeId =
        serde_json::from_value(package["semantic_graph"]["nodes"][position]["node_id"].clone())
            .expect("bound id");
    let mut ample = filament_contract_model::NativeJoinBudget::new(100, u64::MAX);
    let mut ample_account =
        filament_contract_model::test_support::read_account_with_work(ample.work_limit());
    let projection = admitted
        .project_exact_type(
            &id,
            &filament_contract_model::SelectedExactIdentities::empty(),
            &mut ample,
            &mut ample_account.cursor(),
        )
        .expect("bounded Map exact projection");
    let filament_exact::ValueType::Map(map) = projection.value_type() else {
        panic!("bounded Map");
    };
    assert_eq!(map.values(), &filament_exact::ValueType::Integer);
    let required = crate::native_join_budget::projection_charge(&ample, &mut ample_account);
    let mut exact = filament_contract_model::NativeJoinBudget::new(required.work, required.storage);
    let mut exact_account =
        filament_contract_model::test_support::read_account_with_work(exact.work_limit());
    assert_eq!(
        admitted.project_exact_type(
            &id,
            &SelectedExactIdentities::empty(),
            &mut exact,
            &mut exact_account.cursor()
        ),
        Ok(projection.clone())
    );
    assert_eq!(
        crate::native_join_budget::projection_delta(&exact, &mut exact_account, 0),
        required
    );
    let mut short =
        filament_contract_model::NativeJoinBudget::new(required.work, required.storage - 1);
    let mut short_account =
        filament_contract_model::test_support::read_account_with_work(short.work_limit());
    let refusal = admitted
        .project_exact_type(
            &id,
            &SelectedExactIdentities::empty(),
            &mut short,
            &mut short_account.cursor(),
        )
        .unwrap_err();
    assert_eq!(refusal.code, ExactTypeProjectionErrorCode::ExhaustedStorage);
    assert_eq!(refusal.at, None);
    assert_eq!(
        short.first_unpaid().unwrap().kind,
        filament_contract_model::NativeJoinChargeKind::Storage
    );
    assert_eq!(
        admitted
            .graph()
            .node(map_position)
            .expect("graph position exists")
            .dependencies
            .len(),
        2
    );
    let CheckedTerm::Aggregate { members, .. } = admitted
        .term(
            &serde_json::from_value(
                package["semantic_graph"]["nodes"][map_position]["node_id"].clone(),
            )
            .expect("map id"),
        )
        .expect("map term")
    else {
        panic!("map body");
    };
    assert_eq!(members.len(), 2);
}

#[trace("TC-048", "FR-038-AC-489")]
#[test]
fn changing_either_operand_changes_the_admitted_map_identity() {
    let (original, position) = map_package();
    let original_id = original["semantic_graph"]["nodes"][position]["node_id"].clone();
    let boolean = original["semantic_graph"]["nodes"][0]["node_id"].clone();
    for operand in [0_usize, 1] {
        let mut package = original.clone();
        package["semantic_graph"]["nodes"][position]["node_id"]["path"][operand + 2] =
            json!({"node": 0});
        let changed = package["semantic_graph"]["nodes"][position]["node_id"].clone();
        package["semantic_graph"]["nodes"][position]["semantic_type"] = changed.clone();
        package["semantic_graph"]["nodes"][position]["body"]["members"][operand]["value"]
            ["target"] = boolean.clone();
        let other = package["semantic_graph"]["nodes"][position - 1 - operand]["node_id"].clone();
        package["semantic_graph"]["nodes"][position]["dependencies"] = json!([boolean, other]);
        settle(&mut package);
        assert_ne!(changed, original_id);
        let admitted = match read(&package) {
            CheckedPackageV2ReadResult::Admitted(value) => value,
            other => panic!("changed Map operand must admit: {other:?}"),
        };
        let id: CheckedNodeId = serde_json::from_value(changed).expect("changed map id");
        assert_eq!(
            admitted.node_kind(&id),
            Some(CheckedNodeKind::CompositeType(CompositeTypeForm::Map))
        );
    }
}

/// Every scalar key form of a package map and the Exact key it projects as.
fn scalar_key_forms() -> [(&'static str, filament_exact::ValueType); 6] {
    use filament_exact::ValueType;
    [
        ("text", ValueType::String),
        ("string", ValueType::String),
        ("boolean", ValueType::Boolean),
        ("integer", ValueType::Integer),
        ("uuid", ValueType::Uuid),
        ("timestamp", ValueType::Timestamp),
    ]
}

fn keyed_map(key: &str) -> (CheckedPackageV2, CheckedNodeId) {
    let value = if key == "integer" {
        "boolean"
    } else {
        "integer"
    };
    let (wire, position) = keyed_map_package(key, value);
    let CheckedPackageV2ReadResult::Admitted(package) = read(&wire) else {
        panic!("Map<{key},{value}> must admit");
    };
    let id: CheckedNodeId =
        serde_json::from_value(wire["semantic_graph"]["nodes"][position]["node_id"].clone())
            .expect("map id");
    (*package, id)
}

#[trace("TC-473", "FR-357-AC-24")]
#[test]
fn scalar_key_projects_its_own_exact_key_type() {
    for (form, key) in scalar_key_forms() {
        let (package, id) = keyed_map(form);
        let projection = package
            .project_exact_type(
                &id,
                &SelectedExactIdentities::empty(),
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
            )
            .unwrap_or_else(|why| panic!("{form} key has an Exact projection: {why:?}"));
        let filament_exact::ValueType::Map(projected) = projection.value_type() else {
            panic!("exact Map type");
        };
        assert_eq!(projected.key(), &key, "{form}");
        assert_eq!(projected.bound(), None, "{form}");
    }
}

/// A source map row joins only when its Exact map key is the Exact type of
/// its emitted key node.
#[trace("TC-473", "FR-357-AC-24")]
#[test]
fn source_map_row_joins_a_scalar_key_only_with_its_own_exact_key() {
    for (form, key) in scalar_key_forms() {
        let (package, id) = keyed_map(form);
        let value = package.project_exact_type(
            &id,
            &SelectedExactIdentities::empty(),
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        );
        let element = value.expect("projects").value_type().clone();
        let filament_exact::ValueType::Map(map) = &element else {
            panic!("exact Map type");
        };
        let row = filament_contract_model::SelectedSourceCollectionRow {
            value_type: filament_exact::ValueType::map(
                filament_exact::MapType::new(key.clone(), map.values().clone(), None)
                    .expect("a scalar key is a leaf"),
            ),
            ..source_map_row(&package, &id, map.values().clone())
        };
        let mut budget = filament_contract_model::NativeJoinBudget::new(1_000_000, 1_000_000);
        let mut budget_account =
            filament_contract_model::test_support::read_account_with_work(budget.work_limit());
        let joined = SelectedExactIdentities::empty()
            .with_source_collection_rows(
                &package,
                [row.clone()],
                &mut budget,
                &mut budget_account.cursor(),
            )
            .unwrap_or_else(|why| panic!("{form}: matching row joins: {why:?}"));
        let projected = package
            .project_exact_type(&id, &joined, &mut budget, &mut budget_account.cursor())
            .expect("joined map projects");
        assert_eq!(projected.value_type(), &row.value_type, "{form}");
        // A row whose Exact key is another scalar type does not join.
        let other = if key == filament_exact::ValueType::Integer {
            filament_exact::ValueType::Boolean
        } else {
            filament_exact::ValueType::Integer
        };
        let wrong = filament_contract_model::SelectedSourceCollectionRow {
            value_type: filament_exact::ValueType::map(
                filament_exact::MapType::new(other, map.values().clone(), None).expect("a leaf"),
            ),
            ..row
        };
        let refusal = SelectedExactIdentities::empty()
            .with_source_collection_rows(
                &package,
                [wrong],
                &mut filament_contract_model::NativeJoinBudget::new(1_000_000, 1_000_000),
                &mut filament_contract_model::test_support::read_account_with_work(1_000_000)
                    .cursor(),
            )
            .expect_err("a row with another key does not join");
        assert_eq!(
            refusal.code,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
            "{form}"
        );
    }
}

fn sort_map_fixture_dependencies(wire: &mut Value) {
    for node in wire["semantic_graph"]["nodes"].as_array_mut().unwrap() {
        node["dependencies"]
            .as_array_mut()
            .unwrap()
            .sort_by(|left, right| {
                let left: CheckedNodeId = serde_json::from_value(left.clone()).unwrap();
                let right: CheckedNodeId = serde_json::from_value(right.clone()).unwrap();
                left.cmp(&right)
            });
    }
}

fn source_map_fixture() -> (
    CheckedPackageV2,
    filament_contract_model::SelectedSourceCollectionRow,
) {
    let (wire, position) = map_package();
    let CheckedPackageV2ReadResult::Admitted(package) = read(&wire) else {
        panic!("strict admitted map fixture");
    };
    let id: CheckedNodeId =
        serde_json::from_value(wire["semantic_graph"]["nodes"][position]["node_id"].clone())
            .expect("map id");
    let row = source_map_row(&package, &id, filament_exact::ValueType::Integer);
    (*package, row)
}

fn source_map_row(
    package: &CheckedPackageV2,
    id: &CheckedNodeId,
    value: filament_exact::ValueType,
) -> filament_contract_model::SelectedSourceCollectionRow {
    let CheckedTerm::Aggregate { members, .. } = package.term(id).expect("map term") else {
        panic!("map operands");
    };
    let target = |ordinal: usize| {
        let CheckedTerm::Binding { value, .. } = &members[ordinal] else {
            panic!("map binding")
        };
        let CheckedTerm::Reference { target } = value.as_ref() else {
            panic!("map target")
        };
        target.clone()
    };
    filament_contract_model::SelectedSourceCollectionRow {
        structural_node: id.clone(),
        base_node: id.clone(),
        key_node: Some(target(0)),
        element_node: target(1),
        value_type: filament_exact::ValueType::map(
            filament_exact::MapType::new(filament_exact::ValueType::String, value, None)
                .expect("a string map key is a leaf"),
        ),
    }
}

/// Trace: FR-357-AC-19.
#[trace("TC-473", "FR-357-AC-19")]
#[test]
fn source_map_row_joins_and_projects_its_complete_value() {
    let (package, row) = source_map_fixture();
    let mut budget = filament_contract_model::NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let joined = SelectedExactIdentities::empty()
        .with_source_collection_rows(
            &package,
            [row.clone()],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .expect("authentic map row joins");
    let projected = package
        .project_exact_type(
            &row.structural_node,
            &joined,
            &mut budget,
            &mut budget_account.cursor(),
        )
        .expect("joined map projects");
    assert_eq!(projected.value_type(), &row.value_type);
    assert_eq!(joined.source_collection_rows().next(), Some(&row));
}

/// Trace: FR-357-AC-19.
#[trace("TC-473", "FR-357-AC-19")]
#[test]
fn source_map_rows_preserve_key_and_non_collection_refusals() {
    use filament_contract_model::NativeJoinBudget;
    let (package, original) = source_map_fixture();
    for row in [
        filament_contract_model::SelectedSourceCollectionRow {
            key_node: None,
            ..original.clone()
        },
        filament_contract_model::SelectedSourceCollectionRow {
            key_node: Some(original.element_node.clone()),
            ..original.clone()
        },
        filament_contract_model::SelectedSourceCollectionRow {
            value_type: filament_exact::ValueType::Boolean,
            ..original.clone()
        },
        filament_contract_model::SelectedSourceCollectionRow {
            value_type: filament_exact::ValueType::map(
                filament_exact::MapType::new(
                    filament_exact::ValueType::String,
                    filament_exact::ValueType::Integer,
                    Some(filament_exact::CardinalityBound::new(0, 3).expect("bound")),
                )
                .expect("a string map key is a leaf"),
            ),
            ..original.clone()
        },
    ] {
        let mut budget = NativeJoinBudget::new(1_000_000, 1_000_000);
        let mut budget_account =
            filament_contract_model::test_support::read_account_with_work(budget.work_limit());
        let refusal = SelectedExactIdentities::empty()
            .with_source_collection_rows(&package, [row], &mut budget, &mut budget_account.cursor())
            .expect_err("a mismatched native row refuses");
        assert_eq!(
            refusal.code,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness
        );
        assert_eq!(refusal.at.as_deref(), Some(&original.structural_node));
        assert!(
            crate::native_join_budget::projection_charge(&budget, &mut budget_account).work > 0
        );
        assert_eq!(budget.last_success_delta(), None);
    }
}

/// Trace: FR-357-AC-20.
#[trace("TC-473", "FR-357-AC-20")]
#[test]
fn source_map_rows_compose_at_exact_budget_and_preserve_first_denial() {
    use filament_contract_model::{NativeJoinBudget, NativeJoinChargeKind};
    let (package, row) = source_map_fixture();
    let initial = SelectedExactIdentities::empty();
    let run = |budget: &mut NativeJoinBudget,
               cursor: &mut filament_exact::accounting_v2::Cursor<'_>| {
        let joined =
            initial.with_source_collection_rows(&package, [row.clone()], budget, cursor)?;
        package.project_exact_type(&row.structural_node, &joined, budget, cursor)
    };
    let mut ample = NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut ample_account =
        filament_contract_model::test_support::read_account_with_work(ample.work_limit());
    let expected = run(&mut ample, &mut ample_account.cursor()).expect("ample map read");
    let used = crate::native_join_budget::projection_charge(&ample, &mut ample_account);
    let mut exact = NativeJoinBudget::new(used.work, used.storage);
    let mut exact_account =
        filament_contract_model::test_support::read_account_with_work(exact.work_limit());
    assert_eq!(
        run(&mut exact, &mut exact_account.cursor()).expect("exact cumulative map allowance"),
        expected
    );
    assert_eq!(
        crate::native_join_budget::projection_charge(&exact, &mut exact_account),
        used
    );
    let caller_locus = filament_contract_model::NativeJoinLocus {
        source: filament_contract_model::NativeJoinLocusSource::MonitorSeed(7),
        form: "caller_map_preparation",
    };
    let mut prefixed = NativeJoinBudget::new(used.work + 3, used.storage + 2);
    let mut prefixed_account =
        filament_contract_model::test_support::read_account_with_work(prefixed.work_limit());
    prefixed.resume();
    assert!(matches!(
        crate::native_join_budget::grant_prefix(&mut prefixed_account.cursor(), 3),
        filament_exact::accounting_v2::AdmissionResult::Granted(_)
    ));
    prefixed
        .accounted_charge(NativeJoinChargeKind::Storage, 2, caller_locus)
        .unwrap();
    assert_eq!(
        run(&mut prefixed, &mut prefixed_account.cursor()).unwrap(),
        expected
    );
    assert_eq!(
        crate::native_join_budget::projection_charge(&prefixed, &mut prefixed_account).work,
        used.work + 3
    );
    assert_eq!(prefixed.consumed().storage, used.storage + 2);
    let mut caller_short = NativeJoinBudget::new(used.work + 3, 0);
    let mut caller_short_account =
        filament_contract_model::test_support::read_account_with_work(used.work + 3);
    caller_short.resume();
    assert!(matches!(
        crate::native_join_budget::grant_prefix(&mut caller_short_account.cursor(), 3),
        filament_exact::accounting_v2::AdmissionResult::Granted(_)
    ));
    let denied = caller_short
        .accounted_charge(NativeJoinChargeKind::Storage, 2, caller_locus)
        .unwrap_err();
    assert_eq!(
        denied,
        filament_contract_model::NativeJoinDeniedCharge {
            kind: NativeJoinChargeKind::Storage,
            amount: 2,
        }
    );
    assert_eq!(caller_short.first_unpaid_locus(), Some(caller_locus));
    assert_eq!(
        crate::native_join_budget::projection_charge(&caller_short, &mut caller_short_account).work,
        3
    );
    assert_eq!(caller_short.consumed().storage, 0);
    assert_eq!(caller_short.last_success_delta(), None);
    assert_eq!(caller_short.storage_limit(), 0);
    for kind in [NativeJoinChargeKind::Work, NativeJoinChargeKind::Storage] {
        let limits = match kind {
            NativeJoinChargeKind::Work => (used.work - 1, used.storage),
            NativeJoinChargeKind::Storage => (used.work, used.storage - 1),
        };
        let mut short = NativeJoinBudget::new(limits.0, limits.1);
        let mut short_account =
            filament_contract_model::test_support::read_account_with_work(short.work_limit());
        let error = run(&mut short, &mut short_account.cursor())
            .expect_err("one under refuses the first unpaid operation");
        let denied = error.denied.expect("first unpaid charge");
        assert_eq!(denied.kind, kind);
        assert!(denied.amount > 0);
        assert_eq!(error.denied, Some(denied));
        assert_eq!(
            error.configured_bound,
            Some(match kind {
                NativeJoinChargeKind::Work => limits.0,
                NativeJoinChargeKind::Storage => limits.1,
            })
        );
        assert_eq!(short.work_limit(), limits.0);
        assert_eq!(short.storage_limit(), limits.1);
        assert_eq!(short.last_success_delta(), None);
        let consumed = crate::native_join_budget::projection_charge(&short, &mut short_account);
        assert!(
            consumed.work > 0 && consumed.storage > 0,
            "paid prefix remains spent"
        );
        match kind {
            NativeJoinChargeKind::Work => {
                assert!(error.accounting.is_some());
                let pending = short_account.cursor().pending().clone();
                let result = crate::native_join_budget::grant_prefix(
                    &mut short_account.cursor(),
                    u64::try_from(denied.amount).unwrap(),
                );
                assert!(matches!(
                    result,
                    filament_exact::accounting_v2::AdmissionResult::Denied(_)
                ));
                assert_eq!(short_account.cursor().pending(), &pending);
            }
            NativeJoinChargeKind::Storage => {
                let locus = short.first_unpaid_locus().expect("native locus");
                let later = short
                    .accounted_charge(kind, 99, locus)
                    .expect_err("first storage denial sticks");
                assert_eq!(later, denied);
                assert_eq!(short.first_unpaid_locus(), Some(locus));
            }
        }
        assert_eq!(
            crate::native_join_budget::projection_charge(&short, &mut short_account),
            consumed
        );
    }
}

/// Trace: FR-357-AC-20.
#[trace("TC-473", "FR-357-AC-20")]
#[test]
fn source_map_zero_storage_refuses_without_allocating_rows_or_diagnostics() {
    use filament_contract_model::{NativeJoinBudget, NativeJoinChargeKind};
    let (package, row) = source_map_fixture();
    let initial = SelectedExactIdentities::empty();
    let mut budget = NativeJoinBudget::new(1_000_000, 0);
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let mut result = None;
    let measured = allocation_counter::measure(|| {
        result = Some(initial.with_source_collection_rows(
            &package,
            [row],
            &mut budget,
            &mut budget_account.cursor(),
        ));
    });
    let refusal = result.expect("attempted join").expect_err("zero storage");
    assert_eq!(
        measured.count_total, 0,
        "no allocation before the first storage admission"
    );
    assert_eq!(refusal.code, ExactTypeProjectionErrorCode::ExhaustedStorage);
    crate::native_join_budget::assert_projection_stop(
        &budget,
        refusal.denied,
        refusal.accounting.is_some(),
    );
    assert_eq!(
        refusal.denied.expect("storage charge").kind,
        NativeJoinChargeKind::Storage
    );
    assert_eq!(refusal.configured_bound, Some(0));
    assert_eq!(refusal.at, None);
    assert_eq!(refusal.requested, None);
    assert_eq!(refusal.form, None);
    assert_eq!(budget.consumed().storage, 0);
    assert_eq!(budget.last_success_delta(), None);
}

/// Trace: FR-357-AC-19.
#[trace("TC-473", "FR-357-AC-19")]
#[trace("TC-473", "FR-357-AC-20")]
#[test]
fn nested_and_bounded_source_maps_preserve_all_value_rows_and_bounds() {
    use filament_contract_model::{NativeJoinBudget, SelectedSourceCollectionRow};
    use filament_exact::{CardinalityBound, MapType, ValueType};
    let (mut wire, inner_position) = map_package();
    let inner = wire["semantic_graph"]["nodes"][inner_position]["node_id"].clone();
    let text = wire["semantic_graph"]["nodes"][inner_position - 2]["node_id"].clone();
    let outer =
        json!({"package":wire["name"], "path":["composite_type","map",text,inner],"ordinal":0});
    let outer_position = wire["semantic_graph"]["nodes"].as_array().unwrap().len();
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({
        "schema_version":"filament.checked-semantic-graph/v2", "node_id":outer,
        "node_tag":"composite_type", "semantic_form":"map", "semantic_type":outer,
        "dependencies":[text,inner], "occurrences":[{"role":"type","ordinal":0}],
        "body":{"term":"aggregate", "members":[
            {"term":"binding","name":"key","value":{"term":"reference","target":text}},
            {"term":"binding","name":"value","value":{"term":"reference","target":inner}}
        ]}}));
    let integer = node_id(&integer_key());
    let bounded = json!({"package":wire["name"], "path":["bounded_domain","collection_bounds",
        "min",integer,"1","max",integer,"3",outer], "ordinal":0});
    let bounded_position = wire["semantic_graph"]["nodes"].as_array().unwrap().len();
    wire["semantic_graph"]["nodes"].as_array_mut().unwrap().push(json!({
        "schema_version":"filament.checked-semantic-graph/v2", "node_id":bounded,
        "node_tag":"bounded_domain", "semantic_form":"collection_bounds", "semantic_type":outer,
        "dependencies":[outer], "occurrences":[{"role":"type","ordinal":0}], "body":bounds_body("1","3")
    }));
    sort_map_fixture_dependencies(&mut wire);
    settle(&mut wire);
    index_fixture_node_ids(&mut wire);
    let CheckedPackageV2ReadResult::Admitted(package) = read(&wire) else {
        panic!("nested bounded map strictly admits");
    };
    let id = |position: usize| {
        serde_json::from_value::<CheckedNodeId>(
            wire["semantic_graph"]["nodes"][position]["node_id"].clone(),
        )
        .unwrap()
    };
    let inner = source_map_row(&package, &id(inner_position), ValueType::Integer);
    let outer = source_map_row(&package, &id(outer_position), inner.value_type.clone());
    let bounded = SelectedSourceCollectionRow {
        structural_node: id(bounded_position),
        value_type: ValueType::map(
            MapType::new(
                ValueType::String,
                inner.value_type.clone(),
                Some(CardinalityBound::new(1, 3).unwrap()),
            )
            .expect("a string map key is a leaf"),
        ),
        ..outer.clone()
    };
    let mut budget = NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let joined = SelectedExactIdentities::empty()
        .with_source_collection_rows(
            &package,
            [inner.clone(), outer.clone(), bounded.clone()],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .expect("nested rows join");
    let join_work = crate::native_join_budget::projection_charge(&budget, &mut budget_account).work;
    for allowance in 0..join_work {
        let mut short = NativeJoinBudget::new(u64::MAX, 1_000_000);
        let mut short_account =
            filament_contract_model::test_support::read_account_with_work(allowance);
        let error = SelectedExactIdentities::empty()
            .with_source_collection_rows(
                &package,
                [inner.clone(), outer.clone(), bounded.clone()],
                &mut short,
                &mut short_account.cursor(),
            )
            .expect_err("work below complete native acquisition");
        assert!(error.accounting.is_some());
        assert_eq!(error.configured_bound, Some(allowance));
        let spent = crate::native_join_budget::projection_charge(&short, &mut short_account);
        assert_eq!(error.work, spent.work);
        assert!(spent.work <= allowance);
        assert_eq!(short.last_success_delta(), None);
        let expected_charge = error.denied.unwrap();
        assert_eq!(
            expected_charge.kind,
            filament_contract_model::NativeJoinChargeKind::Work
        );
        let pending = short_account.cursor().pending().clone();
        let repeated = crate::native_join_budget::grant_prefix(
            &mut short_account.cursor(),
            u64::try_from(expected_charge.amount).unwrap(),
        );
        assert!(matches!(
            repeated,
            filament_exact::accounting_v2::AdmissionResult::Denied(_)
        ));
        assert_eq!(short_account.cursor().pending(), &pending);
        assert_eq!(
            crate::native_join_budget::projection_charge(&short, &mut short_account),
            spent
        );
    }
    let mut projection_budget = NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut projection_budget_account =
        filament_contract_model::test_support::read_account_with_work(
            projection_budget.work_limit(),
        );
    package
        .project_exact_type(
            &inner.structural_node,
            &joined,
            &mut projection_budget,
            &mut projection_budget_account.cursor(),
        )
        .unwrap();
    let required = crate::native_join_budget::projection_charge(
        &projection_budget,
        &mut projection_budget_account,
    )
    .work;
    for allowance in 0..required {
        let mut short = NativeJoinBudget::new(u64::MAX, 1_000_000);
        let mut short_account =
            filament_contract_model::test_support::read_account_with_work(allowance);
        let error = package
            .project_exact_type(
                &inner.structural_node,
                &joined,
                &mut short,
                &mut short_account.cursor(),
            )
            .expect_err("below complete projection work");
        assert!(error.accounting.is_some());
        assert_eq!(error.configured_bound, Some(allowance));
        assert_eq!(error.at, None);
        assert_eq!(short.last_success_delta(), None);
        let paid = short_account.cursor().snapshot();
        let pending = short_account.cursor().pending().clone();
        let mut replay = NativeJoinBudget::new(u64::MAX, 1_000_000);
        let mut replay_account =
            filament_contract_model::test_support::read_account_with_work(allowance);
        assert_eq!(
            package.project_exact_type(
                &inner.structural_node,
                &joined,
                &mut replay,
                &mut replay_account.cursor()
            ),
            Err(error)
        );
        assert_eq!(replay_account.cursor().snapshot(), paid);
        assert_eq!(replay_account.cursor().pending(), &pending);
    }
    for row in [&inner, &outer, &bounded] {
        let projection = package
            .project_exact_type(
                &row.structural_node,
                &joined,
                &mut budget,
                &mut budget_account.cursor(),
            )
            .expect("nested map projection");
        assert_eq!(projection.value_type(), &row.value_type);
        assert_eq!(projection.type_node(), &row.base_node);
    }
    let missing_inner = SelectedExactIdentities::empty()
        .with_source_collection_rows(
            &package,
            [outer.clone()],
            &mut NativeJoinBudget::new(1_000_000, 1_000_000),
            &mut filament_contract_model::test_support::read_account_with_work(1_000_000).cursor(),
        )
        .unwrap();
    let error = package
        .project_exact_type(
            &outer.structural_node,
            &missing_inner,
            &mut NativeJoinBudget::new(1_000_000, 1_000_000),
            &mut filament_contract_model::test_support::read_account_with_work(1_000_000).cursor(),
        )
        .expect_err("nested map row is required");
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    assert_eq!(error.at.as_deref(), Some(&inner.structural_node));
}

/// Trace: FR-357-AC-20.
#[trace("TC-473", "FR-357-AC-20")]
#[test]
fn source_map_copy_allocation_follows_its_storage_charge_after_a_paid_prefix() {
    use filament_contract_model::{NativeJoinBudget, NativeJoinChargeKind, NativeJoinLocusSource};
    let (package, row) = source_map_fixture();
    let initial = SelectedExactIdentities::empty();
    let acquire = |budget: &mut NativeJoinBudget,
                   cursor: &mut filament_exact::accounting_v2::Cursor<'_>| {
        initial.with_source_collection_rows(&package, [row.clone()], budget, cursor)
    };
    let mut ample = NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut ample_account =
        filament_contract_model::test_support::read_account_with_work(ample.work_limit());
    acquire(&mut ample, &mut ample_account.cursor()).expect("complete acquisition");
    let at_row = |limit: &u64| {
        let mut budget = NativeJoinBudget::new(1_000_000, *limit);
        let mut budget_account =
            filament_contract_model::test_support::read_account_with_work(budget.work_limit());
        acquire(&mut budget, &mut budget_account.cursor()).is_err()
            && budget
                .first_unpaid_locus()
                .is_some_and(|locus| locus.form == "source_collection_row")
    };
    let prefix_storage = (0..ample.consumed().storage).find(at_row).unwrap();
    let copy_boundary = (0..ample.consumed().storage).rfind(at_row).unwrap();
    let mut short = NativeJoinBudget::new(1_000_000, copy_boundary);
    let mut short_account =
        filament_contract_model::test_support::read_account_with_work(short.work_limit());
    let refusal = acquire(&mut short, &mut short_account.cursor())
        .expect_err("one below complete row acquisition");
    let denied = short.first_unpaid().unwrap();
    assert_eq!(denied.kind, NativeJoinChargeKind::Storage);
    assert_eq!(refusal.denied, Some(denied));
    assert_eq!(refusal.configured_bound, Some(copy_boundary));
    let expected_locus = filament_contract_model::NativeJoinLocus {
        source: NativeJoinLocusSource::ReachedRow(0),
        form: "source_collection_row",
    };
    assert_eq!(short.first_unpaid_locus(), Some(expected_locus));
    assert!(short.consumed().storage >= prefix_storage);
    assert_eq!(short.last_success_delta(), None);
    // One-under may pay for an owned error after the row refusal. Measure the
    // same row operation at the start of its storage reservation instead: no
    // diagnostic fits there, so these two scopes differ by actual acquisition.
    let unpaid_row = row.clone();
    let mut unpaid = NativeJoinBudget::new(1_000_000, prefix_storage);
    let mut unpaid_account =
        filament_contract_model::test_support::read_account_with_work(unpaid.work_limit());
    let mut result = None;
    let before = allocation_counter::measure(|| {
        result = Some(initial.with_source_collection_rows(
            &package,
            [unpaid_row],
            &mut unpaid,
            &mut unpaid_account.cursor(),
        ));
    });
    let error = result.unwrap().expect_err("no row storage remains");
    assert_eq!(error.denied, Some(denied));
    assert_eq!(unpaid.first_unpaid_locus(), Some(expected_locus));
    assert_eq!(error.requested, None);
    assert_eq!(error.at, None);
    assert_eq!(error.form, None);
    assert_eq!(unpaid.consumed().storage, prefix_storage);
    assert!(
        before.count_total > 0,
        "previously admitted node copies really allocate"
    );
    let paid_row = row.clone();
    let mut paid = NativeJoinBudget::new(1_000_000, copy_boundary + 1);
    let mut paid_account =
        filament_contract_model::test_support::read_account_with_work(paid.work_limit());
    let mut result = None;
    let after = allocation_counter::measure(|| {
        result = Some(initial.with_source_collection_rows(
            &package,
            [paid_row],
            &mut paid,
            &mut paid_account.cursor(),
        ));
    });
    let error = result
        .unwrap()
        .expect_err("later owner map copy remains unpaid");
    assert_eq!(
        paid.first_unpaid_locus().unwrap().form,
        "source_collection_prior_map_copy"
    );
    assert_eq!(error.requested, None);
    assert_eq!(error.at, None);
    assert_eq!(error.form, None);
    assert_eq!(
        paid.consumed().storage - unpaid.consumed().storage,
        u64::try_from(denied.amount).unwrap()
    );
    assert!(
        after.count_total > before.count_total,
        "the retained row and native map entry allocate only after their storage admission"
    );
    assert_eq!(paid.last_success_delta(), None);
}

/// Trace: FR-357-AC-19, FR-357-AC-20.
#[trace("TC-473", "FR-357-AC-19")]
#[trace("TC-473", "FR-357-AC-20")]
#[test]
fn cold_integer_map_rows_inspect_and_compare_before_only_admitted_allocations() {
    use crate::support::checked_package::{integer_range_key, reassign_node_id};
    use filament_contract_model::{NativeJoinBudget, NativeJoinChargeKind, NativeJoinLocusSource};
    use filament_exact::{Integer, IntegerInterval, MapType, ValueType};
    let lower = "170141183460469231731687303715884105728";
    let upper = "680564733841876926926749214863536422913";
    let (mut wire, map_position) = map_package();
    let range = node_id(&integer_range_key(lower, upper));
    let integer = node_id(&integer_key());
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "schema_version":"filament.checked-semantic-graph/v2", "node_id":range,
            "node_tag":"bounded_domain", "semantic_form":"integer_range", "semantic_type":integer,
            "dependencies":[integer], "occurrences":[{"role":"type","ordinal":0}],
            "body":bounds_body(lower,upper)
        }));
    let old = wire["semantic_graph"]["nodes"][map_position]["node_id"].clone();
    let mut fresh = old.clone();
    fresh["path"][3] = range.clone();
    reassign_node_id(&mut wire, &old, &fresh);
    wire["semantic_graph"]["nodes"][map_position]["body"]["members"][1]["value"]["target"] =
        range.clone();
    let text = wire["semantic_graph"]["nodes"][map_position - 2]["node_id"].clone();
    wire["semantic_graph"]["nodes"][map_position]["dependencies"] = json!([text, range]);
    sort_map_fixture_dependencies(&mut wire);
    settle(&mut wire);
    index_fixture_node_ids(&mut wire);
    let CheckedPackageV2ReadResult::Admitted(package) = read(&wire) else {
        panic!("Map<Text,Int[large,larger]> strictly admits");
    };
    let id = serde_json::from_value::<CheckedNodeId>(
        wire["semantic_graph"]["nodes"][map_position]["node_id"].clone(),
    )
    .unwrap();
    let low: Integer = lower.parse().unwrap();
    let high: Integer = upper.parse().unwrap();
    let interval =
        IntegerInterval::new(low.try_clone().unwrap(), high.try_clone().unwrap()).unwrap();
    let row = || source_map_row(&package, &id, ValueType::Int(interval.clone()));
    let initial = SelectedExactIdentities::empty();
    let mut ample = NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut ample_account =
        filament_contract_model::test_support::read_account_with_work(ample.work_limit());
    let joined = initial
        .with_source_collection_rows(&package, [row()], &mut ample, &mut ample_account.cursor())
        .unwrap();
    let join_storage = ample.consumed().storage;
    let projection = package
        .project_exact_type(&id, &joined, &mut ample, &mut ample_account.cursor())
        .expect("cold numeric map projects");
    assert_eq!(
        projection.value_type(),
        &ValueType::map(
            MapType::new(ValueType::String, ValueType::Int(interval.clone()), None)
                .expect("a string map key is a leaf")
        )
    );
    let boundary = (0..join_storage)
        .rfind(|limit| {
            let mut budget = NativeJoinBudget::new(1_000_000, *limit);
            let mut budget_account =
                filament_contract_model::test_support::read_account_with_work(budget.work_limit());
            initial
                .with_source_collection_rows(
                    &package,
                    [row()],
                    &mut budget,
                    &mut budget_account.cursor(),
                )
                .is_err()
                && budget
                    .first_unpaid_locus()
                    .is_some_and(|locus| locus.form == "source_collection_row")
        })
        .expect("native row retention boundary");
    for limit in [0, boundary] {
        let cold_row = row();
        let mut budget = NativeJoinBudget::new(1_000_000, limit);
        let mut budget_account =
            filament_contract_model::test_support::read_account_with_work(budget.work_limit());
        let mut result = None;
        let allocations = allocation_counter::measure(|| {
            result = Some(initial.with_source_collection_rows(
                &package,
                [cold_row],
                &mut budget,
                &mut budget_account.cursor(),
            ));
        });
        let error = result.unwrap().expect_err("unpaid cold map row");
        if limit == 0 {
            assert_eq!(
                allocations.count_total, 0,
                "zero storage admits no allocation"
            );
        } else {
            let ordinary_interval = IntegerInterval::new(
                lower.parse::<Integer>().unwrap(),
                upper.parse::<Integer>().unwrap(),
            )
            .unwrap();
            let ordinary_row = source_map_row(&package, &id, ValueType::Int(ordinary_interval));
            let mut ordinary_budget = NativeJoinBudget::new(1_000_000, limit);
            let mut ordinary_budget_account =
                filament_contract_model::test_support::read_account_with_work(
                    ordinary_budget.work_limit(),
                );
            let mut ordinary_result = None;
            let ordinary = allocation_counter::measure(|| {
                ordinary_result = Some(initial.with_source_collection_rows(
                    &package,
                    [ordinary_row],
                    &mut ordinary_budget,
                    &mut ordinary_budget_account.cursor(),
                ));
            });
            let ordinary_error = ordinary_result
                .unwrap()
                .expect_err("same late row reservation");
            assert_eq!(ordinary_error.denied, error.denied);
            assert_eq!(
                crate::native_join_budget::projection_charge(
                    &ordinary_budget,
                    &mut ordinary_budget_account
                ),
                crate::native_join_budget::projection_charge(&budget, &mut budget_account)
            );
            assert_eq!(
                allocations.count_total, ordinary.count_total,
                "a fresh cold copied domain adds no cache allocation to the identical native prefix"
            );
            assert_eq!(allocations.bytes_total, ordinary.bytes_total);
        }
        crate::native_join_budget::assert_projection_stop(
            &budget,
            error.denied,
            error.accounting.is_some(),
        );
        assert_eq!(error.configured_bound, Some(limit));
        assert_eq!(budget.last_success_delta(), None);
        if limit != 0 {
            assert!(budget.consumed().storage > 0);
            assert_eq!(
                budget.first_unpaid_locus().unwrap().source,
                NativeJoinLocusSource::ReachedRow(0)
            );
            assert_eq!(
                budget.first_unpaid_locus().unwrap().form,
                "source_collection_row"
            );
        }
    }
    // A fresh joined payload keeps the integer images cold until the real
    // bounded owner comparison; locate its logical handle admission directly.
    let joined = initial
        .with_source_collection_rows(
            &package,
            [row()],
            &mut NativeJoinBudget::new(1_000_000, 1_000_000),
            &mut filament_contract_model::test_support::read_account_with_work(1_000_000).cursor(),
        )
        .unwrap();
    let mut measured = NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut measured_account =
        filament_contract_model::test_support::read_account_with_work(measured.work_limit());
    package
        .project_exact_type(&id, &joined, &mut measured, &mut measured_account.cursor())
        .unwrap();
    let handle_boundary = (0..measured.consumed().storage)
        .find(|limit| {
            let mut budget = NativeJoinBudget::new(1_000_000, *limit);
            let mut budget_account =
                filament_contract_model::test_support::read_account_with_work(budget.work_limit());
            package
                .project_exact_type(&id, &joined, &mut budget, &mut budget_account.cursor())
                .is_err()
                && budget
                    .first_unpaid_locus()
                    .is_some_and(|locus| locus.form == "source_collection_comparison_handle")
        })
        .expect("bounded numeric comparison handle charge");
    let fresh_joined = initial
        .with_source_collection_rows(
            &package,
            [row()],
            &mut NativeJoinBudget::new(1_000_000, 1_000_000),
            &mut filament_contract_model::test_support::read_account_with_work(1_000_000).cursor(),
        )
        .unwrap();
    let mut short = NativeJoinBudget::new(1_000_000, handle_boundary);
    let mut short_account =
        filament_contract_model::test_support::read_account_with_work(short.work_limit());
    let mut result = None;
    let before = allocation_counter::measure(|| {
        result = Some(package.project_exact_type(
            &id,
            &fresh_joined,
            &mut short,
            &mut short_account.cursor(),
        ));
    });
    let error = result
        .unwrap()
        .expect_err("logical comparison handle is unpaid");
    let denied = short.first_unpaid().unwrap();
    assert_eq!(denied.kind, NativeJoinChargeKind::Storage);
    assert_eq!(
        denied.amount, 1,
        "one shared Arc handle in FR-358 logical units"
    );
    assert_eq!(error.denied, Some(denied));
    assert_eq!(error.configured_bound, Some(handle_boundary));
    assert_eq!(
        short.first_unpaid_locus(),
        Some(filament_contract_model::NativeJoinLocus {
            source: NativeJoinLocusSource::GraphNode(map_position),
            form: "source_collection_comparison_handle",
        })
    );
    assert_eq!(
        short.first_unpaid_locus().unwrap().form,
        "source_collection_comparison_handle"
    );
    let fresh_joined = initial
        .with_source_collection_rows(
            &package,
            [row()],
            &mut NativeJoinBudget::new(1_000_000, 1_000_000),
            &mut filament_contract_model::test_support::read_account_with_work(1_000_000).cursor(),
        )
        .unwrap();
    let mut paid = NativeJoinBudget::new(1_000_000, handle_boundary + 1);
    let mut paid_account =
        filament_contract_model::test_support::read_account_with_work(paid.work_limit());
    let mut result = None;
    let after = allocation_counter::measure(|| {
        result = Some(package.project_exact_type(
            &id,
            &fresh_joined,
            &mut paid,
            &mut paid_account.cursor(),
        ));
    });
    result.unwrap().expect_err("later result remains unpaid");
    assert_eq!(
        after.count_total,
        before.count_total + 1,
        "only the admitted cancellation Arc allocates; cold comparison adds no cache allocation"
    );
    assert_eq!(paid.consumed().storage, short.consumed().storage + 1);
    assert_eq!(short.last_success_delta(), None);
}

fn append_refusal_map(wire: &mut Value, text: &Value, value: &Value) -> (usize, Value) {
    let id =
        json!({"package":wire["name"], "path":["composite_type","map",text,value], "ordinal":0});
    let position = wire["semantic_graph"]["nodes"].as_array().unwrap().len();
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "schema_version":"filament.checked-semantic-graph/v2", "node_id":id,
            "node_tag":"composite_type", "semantic_form":"map", "semantic_type":id,
            "dependencies":[text,value], "occurrences":[{"role":"type","ordinal":0}],
            "body":{"term":"aggregate","members":[
                {"term":"binding","name":"key","value":{"term":"reference","target":text}},
                {"term":"binding","name":"value","value":{"term":"reference","target":value}}
            ]}
        }));
    (position, id)
}

pub fn nested_bounded_quantity_wire() -> (Value, usize, usize, usize) {
    let (wire, maps, bounded_position) = map_chain_wire(2);
    (wire, maps[1], maps[0], bounded_position)
}

/// The bounded-quantity fixture under `depth` nested maps, innermost first:
/// the wire, each map's position and the bounded quantity's position. Each
/// map's id holds the one before it, so the structural keys nest `depth`
/// levels.
pub fn map_chain_wire(depth: usize) -> (Value, Vec<usize>, usize) {
    use crate::support::checked_package::{nominal_fixture_members, nominal_package};
    let members = nominal_fixture_members();
    let unit = node_id(
        &members
            .iter()
            .find(|(body, _)| body["version"] == "filament.unit-node/v1")
            .expect("existing declared unit")
            .1,
    );
    let mut wire = nominal_package(&members);
    let mut scalar = |form: &str| {
        let id = json!({"package":wire["name"], "path":["scalar_type",form], "ordinal":0});
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "schema_version":"filament.checked-semantic-graph/v2", "node_id":id,
                "node_tag":"scalar_type", "semantic_form":form, "semantic_type":id,
                "dependencies":[], "occurrences":[{"role":"type","ordinal":0}],
                "body":{"term":"aggregate","members":[]}
            }));
        id
    };
    let text = scalar("text");
    let rational = scalar("rational");
    let minimum = "170141183460469231731687303715884105728";
    let maximum = "680564733841876926926749214863536422913";
    // The same admitted bounded-quantity shape used by carried_quantity's
    // Package::bounded fixture, with ordinary rational bound literals.
    let bounded = json!({"package":wire["name"], "path":["scalar_type","bounded_quantity",
        unit,"min",rational,minimum,"max",rational,maximum], "ordinal":0});
    let bounded_position = wire["semantic_graph"]["nodes"].as_array().unwrap().len();
    wire["semantic_graph"]["nodes"].as_array_mut().unwrap().push(json!({
        "schema_version":"filament.checked-semantic-graph/v2", "node_id":bounded,
        "node_tag":"scalar_type", "semantic_form":"bounded_quantity", "semantic_type":bounded,
        "dependencies":[unit,rational], "occurrences":[{"role":"type","ordinal":0}],
        "body":{"term":"aggregate","members":[
            {"term":"binding","name":"unit","value":{"term":"reference","target":unit}},
            {"term":"binding","name":"min","value":{"term":"literal","type":rational,"value_kind":"rational","value":minimum}},
            {"term":"binding","name":"max","value":{"term":"literal","type":rational,"value_kind":"rational","value":maximum}}
        ]}
    }));
    let mut maps = Vec::with_capacity(depth);
    let mut held = bounded;
    for _ in 0..depth {
        let (position, id) = append_refusal_map(&mut wire, &text, &held);
        maps.push(position);
        held = id;
    }
    settle(&mut wire);
    index_fixture_node_ids(&mut wire);
    sort_map_fixture_dependencies(&mut wire);
    settle(&mut wire);
    crate::support::checked_package::rebuild_complete_source_map(&mut wire);
    (wire, maps, bounded_position)
}

fn nested_bounded_quantity_maps() -> (
    CheckedPackageV2,
    CheckedNodeId,
    CheckedNodeId,
    CheckedNodeId,
) {
    let (wire, outer_position, inner_position, bounded_position) = nested_bounded_quantity_wire();
    let admitted = read(&wire);
    let CheckedPackageV2ReadResult::Admitted(package) = admitted else {
        panic!("genuine nested bounded quantity maps must strictly admit: {admitted:?}");
    };
    let id = |position: usize| {
        serde_json::from_value::<CheckedNodeId>(
            wire["semantic_graph"]["nodes"][position]["node_id"].clone(),
        )
        .unwrap()
    };
    (
        *package,
        id(outer_position),
        id(inner_position),
        id(bounded_position),
    )
}

/// Trace: FR-357-AC-20.
#[trace("TC-473", "FR-357-AC-20")]
#[test]
fn unsupported_nested_bounded_quantities_refuse_without_comparing_cold_payloads() {
    use filament_contract_model::{NativeJoinBudget, NativeJoinLocusSource};
    use filament_exact::{
        BoundedQuantityType, Integer, MapType, NodeKey, PathSegment, Quantity, Rational, UnitId,
        ValueType,
    };
    let (package, outer, inner, bounded) = nested_bounded_quantity_maps();
    assert_eq!(
        package.node_kinds()[package
            .resolved_graph()
            .nodes
            .iter()
            .position(|node| node.node_id == bounded)
            .unwrap()],
        CheckedNodeKind::ScalarType(filament_contract_model::ScalarTypeForm::BoundedQuantity)
    );
    let unit = UnitId::declared(
        NodeKey::new(
            package.name(),
            vec![
                PathSegment::Text("Example".into()),
                PathSegment::Text("Metre".into()),
            ],
            0,
        )
        .unwrap(),
    );
    let leaf = |cold: bool| {
        let quantity = |decimal: &str| {
            let parsed: Integer = decimal.parse().unwrap();
            let magnitude = if cold {
                parsed.try_clone().unwrap()
            } else {
                parsed
            };
            Quantity::new(Rational::from_integer(magnitude), unit.clone())
        };
        ValueType::bounded_quantity(
            BoundedQuantityType::new(
                unit.clone(),
                Some(quantity("170141183460469231731687303715884105728")),
                Some(quantity("680564733841876926926749214863536422913")),
            )
            .unwrap(),
        )
    };
    let rows = |cold: bool| {
        let inner_payload = leaf(cold);
        let outer_payload = leaf(cold);
        let (ValueType::BoundedQuantity(left), ValueType::BoundedQuantity(right)) =
            (&inner_payload, &outer_payload)
        else {
            panic!("bounded payloads")
        };
        assert!(
            !std::sync::Arc::ptr_eq(left, right),
            "the equality operands must be independently owned"
        );
        assert!(
            left.min()
                .unwrap()
                .magnitude()
                .numerator()
                .copy_footprint()
                .bytes
                > 0
        );
        let inner_row = source_map_row(&package, &inner, inner_payload);
        let outer_row = source_map_row(
            &package,
            &outer,
            ValueType::map(
                MapType::new(ValueType::String, outer_payload, None)
                    .expect("a string map key is a leaf"),
            ),
        );
        [inner_row, outer_row]
    };
    let acquire = |cold: bool| {
        SelectedExactIdentities::empty()
            .with_source_collection_rows(
                &package,
                rows(cold),
                &mut NativeJoinBudget::new(1_000_000, 1_000_000),
                &mut filament_contract_model::test_support::read_account_with_work(1_000_000)
                    .cursor(),
            )
            .unwrap()
    };
    let mut leaf_budget = NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut leaf_budget_account =
        filament_contract_model::test_support::read_account_with_work(leaf_budget.work_limit());
    let leaf_error = package
        .project_exact_type(
            &bounded,
            &SelectedExactIdentities::empty(),
            &mut leaf_budget,
            &mut leaf_budget_account.cursor(),
        )
        .expect_err("bounded quantity Exact leaves remain unsupported");
    assert_eq!(
        leaf_error.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    let cold = acquire(true);
    let ordinary = acquire(false);
    let mut cold_budget = NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut cold_budget_account =
        filament_contract_model::test_support::read_account_with_work(cold_budget.work_limit());
    let mut ordinary_budget = NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut ordinary_budget_account =
        filament_contract_model::test_support::read_account_with_work(ordinary_budget.work_limit());
    let (mut cold_result, mut ordinary_result) = (None, None);
    let cold_allocations = allocation_counter::measure(|| {
        cold_result = Some(package.project_exact_type(
            &outer,
            &cold,
            &mut cold_budget,
            &mut cold_budget_account.cursor(),
        ));
    });
    let ordinary_allocations = allocation_counter::measure(|| {
        ordinary_result = Some(package.project_exact_type(
            &outer,
            &ordinary,
            &mut ordinary_budget,
            &mut ordinary_budget_account.cursor(),
        ));
    });
    let cold_error = cold_result.unwrap().expect_err("unsupported nested leaf");
    let ordinary_error = ordinary_result
        .unwrap()
        .expect_err("unsupported nested leaf");
    assert_eq!(
        cold_error.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    assert_eq!(ordinary_error.code, cold_error.code);
    assert_eq!(
        crate::native_join_budget::projection_charge(&cold_budget, &mut cold_budget_account),
        crate::native_join_budget::projection_charge(
            &ordinary_budget,
            &mut ordinary_budget_account
        )
    );
    assert_eq!(
        cold_allocations.count_total, ordinary_allocations.count_total,
        "unsupported leaf refusal must not initialize independently owned cold BQ equality caches"
    );
    assert_eq!(
        cold_allocations.bytes_total,
        ordinary_allocations.bytes_total
    );
    assert_eq!(cold_budget.last_success_delta(), None);
    let storage = cold_budget.consumed().storage;
    for limit in [0, storage.saturating_sub(1)] {
        let cold = acquire(true);
        let ordinary = acquire(false);
        let mut cold_budget = NativeJoinBudget::new(1_000_000, limit);
        let mut cold_budget_account =
            filament_contract_model::test_support::read_account_with_work(cold_budget.work_limit());
        let mut ordinary_budget = NativeJoinBudget::new(1_000_000, limit);
        let mut ordinary_budget_account =
            filament_contract_model::test_support::read_account_with_work(
                ordinary_budget.work_limit(),
            );
        let (mut cold_result, mut ordinary_result) = (None, None);
        let cold_allocations = allocation_counter::measure(|| {
            cold_result = Some(package.project_exact_type(
                &outer,
                &cold,
                &mut cold_budget,
                &mut cold_budget_account.cursor(),
            ));
        });
        let ordinary_allocations = allocation_counter::measure(|| {
            ordinary_result = Some(package.project_exact_type(
                &outer,
                &ordinary,
                &mut ordinary_budget,
                &mut ordinary_budget_account.cursor(),
            ));
        });
        let error = cold_result
            .unwrap()
            .expect_err("resource or unsupported refusal");
        let control = ordinary_result.unwrap().expect_err("same refusal");
        assert_eq!(error.code, control.code);
        assert_eq!(
            cold_allocations.count_total,
            ordinary_allocations.count_total
        );
        assert_eq!(
            cold_allocations.bytes_total,
            ordinary_allocations.bytes_total
        );
        assert_eq!(cold_budget.first_unpaid(), ordinary_budget.first_unpaid());
        assert_eq!(
            cold_budget.first_unpaid_locus(),
            ordinary_budget.first_unpaid_locus()
        );
        if let Some(denied) = cold_budget.first_unpaid() {
            assert_eq!(error.denied, Some(denied));
            assert_eq!(error.configured_bound, Some(limit));
            let locus = cold_budget.first_unpaid_locus().unwrap();
            assert_eq!(
                locus.source,
                NativeJoinLocusSource::GraphNode(
                    package
                        .resolved_graph()
                        .nodes
                        .iter()
                        .position(|node| node.node_id == outer)
                        .unwrap()
                )
            );
        }
        assert_eq!(cold_budget.storage_limit(), limit);
        assert_eq!(cold_budget.last_success_delta(), None);
    }
}

/// Trace: FR-357-AC-20.
#[trace("TC-473", "FR-357-AC-20")]
#[test]
fn unsupported_nested_compound_quantities_refuse_without_comparing_cold_exponents() {
    use crate::checked_package_v2_parameters;
    use crate::support::checked_package::reassign_node_id;
    use filament_contract_model::{NativeJoinBudget, NativeJoinLocusSource};
    use filament_exact::{Integer, MapType, NodeKey, PathSegment, UnitId, ValueType};
    let mut wire = checked_package_v2_parameters::parameters_package();
    let exponent = "170141183460469231731687303715884105728";
    let graph = wire["semantic_graph"]["nodes"].as_array().unwrap();
    let compound_position = graph
        .iter()
        .position(|node| node["semantic_form"] == "compound_unit")
        .unwrap();
    let old = graph[compound_position]["node_id"].clone();
    let mut fresh = old.clone();
    *fresh["path"].as_array_mut().unwrap().last_mut().unwrap() = json!(exponent);
    reassign_node_id(&mut wire, &old, &fresh);
    wire["semantic_graph"]["nodes"][compound_position]["body"]["members"][0]["members"][1]
        ["value"]["value"] = json!(exponent);
    let text = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["semantic_form"] == "text")
        .unwrap()["node_id"]
        .clone();
    let (inner_position, inner_wire) = append_refusal_map(&mut wire, &text, &fresh);
    let (outer_position, _) = append_refusal_map(&mut wire, &text, &inner_wire);
    settle(&mut wire);
    index_fixture_node_ids(&mut wire);
    sort_map_fixture_dependencies(&mut wire);
    settle(&mut wire);
    crate::support::checked_package::rebuild_complete_source_map(&mut wire);
    let admitted = checked_package_v2_parameters::read(&wire);
    let CheckedPackageV2ReadResult::Admitted(package) = admitted else {
        panic!("existing compound-unit fixture with nested maps must strictly admit: {admitted:?}");
    };
    let outer = package.resolved_graph().nodes[outer_position]
        .node_id
        .clone();
    let inner = package.resolved_graph().nodes[inner_position]
        .node_id
        .clone();
    let compound = package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| node.semantic_form.as_ref() == "compound_unit")
        .unwrap()
        .node_id
        .clone();
    let mut native_budget = NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut native_budget_account =
        filament_contract_model::test_support::read_account_with_work(native_budget.work_limit());
    let native = package
        .project_exact_type(
            &compound,
            &SelectedExactIdentities::empty(),
            &mut native_budget,
            &mut native_budget_account.cursor(),
        )
        .expect_err("compound-unit projection remains unsupported");
    assert_eq!(
        native.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    assert_eq!(native.at.as_deref(), Some(&compound));
    let root = NodeKey::new(package.name(), vec![PathSegment::Text("Metre".into())], 0).unwrap();
    let leaf = |cold: bool| {
        let parsed: Integer = exponent.parse().unwrap();
        let exponent = if cold {
            parsed.try_clone().unwrap()
        } else {
            parsed
        };
        ValueType::Quantity(UnitId::compound(vec![(root.clone(), exponent)]))
    };
    let acquire = |cold: bool| {
        let left = leaf(cold);
        let right = leaf(cold);
        let (
            ValueType::Quantity(UnitId::Compound(left_terms)),
            ValueType::Quantity(UnitId::Compound(right_terms)),
        ) = (&left, &right)
        else {
            panic!("independently owned compound payloads")
        };
        assert_ne!(left_terms.as_ptr(), right_terms.as_ptr());
        assert!(left_terms[0].1.copy_footprint().bytes > 0);
        SelectedExactIdentities::empty()
            .with_source_collection_rows(
                &package,
                [
                    source_map_row(&package, &inner, left),
                    source_map_row(
                        &package,
                        &outer,
                        ValueType::map(
                            MapType::new(ValueType::String, right, None)
                                .expect("a string map key is a leaf"),
                        ),
                    ),
                ],
                &mut NativeJoinBudget::new(1_000_000, 1_000_000),
                &mut filament_contract_model::test_support::read_account_with_work(1_000_000)
                    .cursor(),
            )
            .unwrap()
    };
    let cold = acquire(true);
    let ordinary = acquire(false);
    let mut cold_budget = NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut cold_budget_account =
        filament_contract_model::test_support::read_account_with_work(cold_budget.work_limit());
    let mut ordinary_budget = NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut ordinary_budget_account =
        filament_contract_model::test_support::read_account_with_work(ordinary_budget.work_limit());
    let (mut cold_result, mut ordinary_result) = (None, None);
    let cold_allocations = allocation_counter::measure(|| {
        cold_result = Some(package.project_exact_type(
            &outer,
            &cold,
            &mut cold_budget,
            &mut cold_budget_account.cursor(),
        ));
    });
    let ordinary_allocations = allocation_counter::measure(|| {
        ordinary_result = Some(package.project_exact_type(
            &outer,
            &ordinary,
            &mut ordinary_budget,
            &mut ordinary_budget_account.cursor(),
        ));
    });
    let error = cold_result
        .unwrap()
        .expect_err("unsupported compound quantity leaf");
    let control = ordinary_result.unwrap().expect_err("same unsupported leaf");
    assert_eq!(error.code, native.code);
    assert_eq!(control.code, error.code);
    assert_eq!(
        crate::native_join_budget::projection_charge(&cold_budget, &mut cold_budget_account),
        crate::native_join_budget::projection_charge(
            &ordinary_budget,
            &mut ordinary_budget_account
        )
    );
    assert_eq!(
        cold_allocations.count_total, ordinary_allocations.count_total,
        "the unsupported compound path must not materialize cold exponent caches"
    );
    assert_eq!(
        cold_allocations.bytes_total,
        ordinary_allocations.bytes_total
    );
    for limit in [0, cold_budget.consumed().storage.saturating_sub(1)] {
        let cold = acquire(true);
        let ordinary = acquire(false);
        let mut short = NativeJoinBudget::new(1_000_000, limit);
        let mut short_account =
            filament_contract_model::test_support::read_account_with_work(short.work_limit());
        let mut ordinary_budget = NativeJoinBudget::new(1_000_000, limit);
        let mut ordinary_budget_account =
            filament_contract_model::test_support::read_account_with_work(
                ordinary_budget.work_limit(),
            );
        let (mut result, mut control) = (None, None);
        let cold_allocations = allocation_counter::measure(|| {
            result = Some(package.project_exact_type(
                &outer,
                &cold,
                &mut short,
                &mut short_account.cursor(),
            ));
        });
        let ordinary_allocations = allocation_counter::measure(|| {
            control = Some(package.project_exact_type(
                &outer,
                &ordinary,
                &mut ordinary_budget,
                &mut ordinary_budget_account.cursor(),
            ));
        });
        let error = result.unwrap().expect_err("bounded refusal");
        assert_eq!(error.code, control.unwrap().unwrap_err().code);
        assert_eq!(
            cold_allocations.count_total,
            ordinary_allocations.count_total
        );
        assert_eq!(
            cold_allocations.bytes_total,
            ordinary_allocations.bytes_total
        );
        assert_eq!(short.first_unpaid(), ordinary_budget.first_unpaid());
        assert_eq!(
            short.first_unpaid_locus(),
            ordinary_budget.first_unpaid_locus()
        );
        if let Some(denied) = short.first_unpaid() {
            assert_eq!(error.denied, Some(denied));
            assert_eq!(error.configured_bound, Some(limit));
            assert_eq!(
                short.first_unpaid_locus().unwrap().source,
                NativeJoinLocusSource::GraphNode(outer_position)
            );
        }
        assert_eq!(short.storage_limit(), limit);
        assert_eq!(short.last_success_delta(), None);
    }
    // A supplied compound identity is a different, existing typed boundary:
    // it cannot masquerade as the real fixture's declared source unit.
    let fixture = crate::checked_package_v2_owners::complete_witness_fixture();
    let mut malformed = fixture.units[0].clone();
    let node = malformed.structural_node.clone();
    let key = malformed.unit_id.declared_key().unwrap().clone();
    malformed.unit_id = UnitId::compound(vec![(
        key,
        exponent.parse::<Integer>().unwrap().try_clone().unwrap(),
    )]);
    let mut budget = NativeJoinBudget::new(1_000_000, 1_000_000);
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let error = fixture
        .identities
        .with_admitted_type_rows(
            &fixture.package,
            &[],
            &[malformed],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .expect_err("a declared-unit claim cannot carry a compound identity");
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    assert_eq!(error.at.as_deref(), Some(&node));
}

/// A bounded quantity whose bounds exceed 128 bits is parsed, compared and
/// reduced by the exact-number library on the caller's budget, each limb block
/// charged before it is requested at the node's own locus (FR-038-AC-504).
#[trace("TC-472", "FR-038-AC-504")]
#[test]
fn bounded_quantity_bound_arithmetic_is_charged_to_the_read_budget() {
    use crate::checked_package_v2_graph_read_storage::{
        assert_exact_and_one_short, stage_requests,
    };
    use filament_contract_model::{NativeJoinBudget, PackageReadStage};
    let (wire, _, _, bounded) = nested_bounded_quantity_wire();
    let bytes = canonical(&wire);
    let evidence = evidence_for(&wire);
    let read = |budget: &mut NativeJoinBudget| {
        crate::fspec_read_proof::with_designated_read_provider(
            "checked_package_v2_map_type::bounded_quantity_bound_arithmetic_is_charged_to_the_read_budget",
            &["exact_reservation"],
            || {
                crate::fspec_read_proof::read_budget_and_account(
                    &bytes,
                    CheckedPackageReadLimits::bounded(),
                    &evidence,
                    budget,
                )
            },
        )
    };
    let requests = stage_requests(&read, PackageReadStage::Graph);
    let exact: Vec<_> = requests
        .iter()
        .filter(|request| request.index == bounded && request.form == "exact_number")
        .collect();
    assert!(
        exact.len() >= 4,
        "two parses, two gcds and two products are charged at the node: {exact:?}"
    );
    assert_exact_and_one_short(&read, &requests);
}

/// A map value authored with graph-local indices, before operand-row encoding.
fn map_value_package(operands: &[(bool, bool)]) -> (Value, usize) {
    let (mut package, map_position) = map_package();
    let map_type = package["semantic_graph"]["nodes"][map_position]["node_id"].clone();
    let text_type = package["semantic_graph"]["nodes"][map_position - 2]["node_id"].clone();
    let integer_type = package["semantic_graph"]["nodes"][map_position - 1]["node_id"].clone();
    let name = package["name"].clone();
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let mut entries = Vec::new();
    let mut path = vec![
        json!("value"),
        json!("map_value"),
        json!({"node":map_position}),
    ];
    let mut dependencies = Vec::new();
    for (entry, &(key_ref, value_ref)) in operands.iter().enumerate() {
        let mut pair = Vec::new();
        for (slot, (referenced, ty, kind, value)) in [
            (key_ref, &text_type, "text", json!(format!("key{entry}"))),
            (
                value_ref,
                &integer_type,
                "integer",
                json!(entry.to_string()),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let literal = json!({"term":"literal", "type":ty, "value_kind":kind, "value":value});
            if referenced {
                let target = json!({"package":name, "path":["value","literal",format!("map-entry-{}-{slot}", operands.len() - entry)], "ordinal":0});
                let position = nodes.len();
                nodes.push(json!({
                    "node_id":target, "schema_version":"filament.checked-semantic-graph/v2",
                    "node_tag":"value", "semantic_form":"literal", "semantic_type":ty,
                    "dependencies":[], "occurrences":[{"role":"expression","ordinal":0}], "body":literal
                }));
                path.push(json!({"node":position}));
                dependencies.push(target.clone());
                pair.push(json!({"term":"reference","target":target}));
            } else {
                pair.push(literal);
            }
        }
        entries.push(json!({"term":"aggregate","members":pair}));
    }
    dependencies.sort_by_key(|id| serde_json::from_value::<CheckedNodeId>(id.clone()).expect("id"));
    let position = nodes.len();
    nodes.push(json!({
        "node_id":{"package":name,"path":path,"ordinal":0},
        "schema_version":"filament.checked-semantic-graph/v2", "node_tag":"value",
        "semantic_form":"map_value", "semantic_type":map_type, "dependencies":dependencies,
        "occurrences":[{"role":"expression","ordinal":0}],
        "body":{"term":"aggregate","members":entries}
    }));
    settle(&mut package);
    (package, position)
}

fn encode_map_value_package(package: &Value) -> Result<Vec<u8>, filament_canonical::Error> {
    use filament_contract_model::{
        encode_checked_package_v2, CheckedCapability, CheckedDiagnosticsV2, CheckedPackageLockV2,
        CheckedPackageSidecarsRef, CheckedPackageSourceCorrespondenceRef, CheckedSemanticGraphV2,
        CheckedSourceMapEntry,
    };
    let wire = crate::support::checked_package::wire_form(package);
    let lock: CheckedPackageLockV2 = serde_json::from_value(wire["lock"].clone()).expect("lock");
    let graph: CheckedSemanticGraphV2<Value> =
        serde_json::from_value(wire["semantic_graph"].clone()).expect("graph");
    let sources: Vec<CheckedSourceMapEntry> =
        serde_json::from_value(wire["source_map"].clone()).expect("sources");
    let capabilities: Vec<CheckedCapability> =
        serde_json::from_value(wire["capability_report"].clone()).expect("capabilities");
    let diagnostics: CheckedDiagnosticsV2 =
        serde_json::from_value(wire["diagnostics"].clone()).expect("diagnostics");
    let temporal_bindings: Option<Vec<filament_contract_model::TemporalBinding>> = wire
        .get("temporal_bindings")
        .map(|rows| serde_json::from_value(rows.clone()).expect("temporal bindings"));
    let checked_term_data: Option<filament_contract_model::CheckedTermDataV2> = wire
        .get("checked_term_data")
        .map(|rows| serde_json::from_value(rows.clone()).expect("checked terms"));
    let temporal_clause_names: Option<Vec<filament_contract_model::TemporalClauseName>> = wire
        .get("temporal_clause_names")
        .map(|rows| serde_json::from_value(rows.clone()).expect("temporal clause names"));
    let claim_names: Option<Vec<filament_contract_model::ClaimNameRow>> = wire
        .get("claim_names")
        .map(|rows| serde_json::from_value(rows.clone()).expect("claim names"));
    encode_checked_package_v2(
        wire["name"].as_str().expect("name"),
        &lock,
        &graph,
        CheckedPackageSourceCorrespondenceRef {
            source_map: &sources,
            refinement_step_rows: None,
        },
        CheckedPackageSidecarsRef {
            temporal_clause_names: temporal_clause_names.as_deref(),
            claim_names: claim_names.as_deref(),
            operation_effects: None,
            operation_bodies: None,
            checked_term_data: checked_term_data.as_ref(),
            temporal_bindings: temporal_bindings.as_deref(),
            schedulability_claims: None,
        },
        &capabilities,
        &diagnostics,
        filament_canonical::Limits::new(u64::MAX),
    )
}

#[trace("TC-048", "FR-038-AC-675")]
#[test]
fn map_value_writer_reader_preserves_graph_local_targets_in_source_order() {
    for operands in [
        vec![],
        vec![(false, false)],
        vec![(true, true)],
        vec![(true, false), (false, true), (true, true)],
    ] {
        let (package, position) = map_value_package(&operands);
        let expected: CheckedNodeId =
            serde_json::from_value(package["semantic_graph"]["nodes"][position]["node_id"].clone())
                .expect("map value id");
        assert!(matches!(
            expected.path[2],
            filament_contract_model::CheckedNodePathSegment::Index(_)
        ));
        let bytes =
            encode_map_value_package(&package).expect("typed writer accepts graph-local operands");
        let wire: Value = serde_json::from_slice(&bytes).expect("wire");
        assert_eq!(
            wire["semantic_graph"]["nodes"][position]["node_id"]["path"][2],
            json!({"operand":0})
        );
        let admitted = match crate::read_and_account(
            &bytes,
            CheckedPackageReadLimits::bounded(),
            &evidence_for(&package),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("map {operands:?} must admit: {other:?}"),
        };
        assert_eq!(admitted.resolved_graph().nodes[position].node_id, expected);
        let key = admitted
            .structural_key_at(position)
            .expect("structural key");
        if operands.len() > 1 {
            assert!(
                key.path[3] > *key.path.last().expect("last referenced target"),
                "source order differs from ascending target identity order"
            );
        }
        for (segment, expected_segment) in key.path.iter().skip(2).zip(expected.path.iter().skip(2))
        {
            let filament_contract_model::CheckedNodePathSegment::Index(target) = expected_segment
            else {
                panic!("graph index")
            };
            let filament_contract_model::CheckedNodePathSegment::Node(actual) = segment else {
                panic!("derived node key")
            };
            assert_eq!(
                actual.as_ref(),
                admitted
                    .structural_key_at(usize::try_from(*target).expect("target"))
                    .expect("target key")
            );
        }
        assert_eq!(
            serde_json::to_value(admitted.term(&expected).expect("map body")).expect("body JSON"),
            package["semantic_graph"]["nodes"][position]["body"]
        );
        let second = filament_contract_model::encode_checked_package_v2(
            admitted.name(),
            admitted.lock(),
            &admitted.graph().to_owned_wire(),
            filament_contract_model::CheckedPackageSourceCorrespondenceRef {
                source_map: admitted.source_map(),
                refinement_step_rows: admitted.refinement_step_rows(),
            },
            filament_contract_model::CheckedPackageSidecarsRef {
                temporal_clause_names: admitted.temporal_clause_names(),
                claim_names: admitted.claim_names(),
                operation_effects: None,
                operation_bodies: None,
                checked_term_data: admitted.checked_term_data(),
                temporal_bindings: admitted.temporal_bindings(),
                schedulability_claims: None,
            },
            admitted.capability_report(),
            admitted.diagnostics(),
            filament_canonical::Limits::new(u64::MAX),
        )
        .expect("write admitted package again");
        assert_eq!(second, bytes);
        assert!(matches!(
            crate::read_and_account(
                &second,
                CheckedPackageReadLimits::bounded(),
                &evidence_for(&package)
            ),
            CheckedPackageV2ReadResult::Admitted(_)
        ));
    }
}

#[trace("TC-048", "FR-038-AC-675")]
#[test]
fn map_value_writer_reader_refuses_wrong_target_order_type_and_nested_wire_ids() {
    let (package, position) = map_value_package(&[(true, true), (true, true)]);
    for mutation in 0..4 {
        let mut wrong = package.clone();
        let node = &mut wrong["semantic_graph"]["nodes"][position];
        match mutation {
            0 => node["node_id"]["path"]
                .as_array_mut()
                .expect("path")
                .swap(3, 5),
            1 => node["node_id"]["path"][3] = node["node_id"]["path"][4].clone(),
            2 => node["node_id"]["path"][2] = node["node_id"]["path"][3].clone(),
            3 => {
                node["body"]["members"][0]["members"][1] =
                    node["body"]["members"][0]["members"][0].clone()
            }
            _ => unreachable!(),
        }
        settle(&mut wrong);
        let bytes = encode_map_value_package(&wrong).expect("schema-valid mutation writes");
        let CheckedPackageV2ReadResult::Refused(refusal) = crate::read_and_account(
            &bytes,
            CheckedPackageReadLimits::bounded(),
            &evidence_for(&wrong),
        ) else {
            panic!("mutation {mutation} admitted")
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidSemanticGraph,
            "mutation {mutation}: {refusal:?}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(ToString::to_string),
            Some(format!("/semantic_graph/nodes/{position}/body")),
            "mutation {mutation}"
        );
    }
    let mut nested = package.clone();
    nested["semantic_graph"]["nodes"][position]["node_id"]["path"][2] =
        package["semantic_graph"]["nodes"][position]["semantic_type"].clone();
    let nested_wire = crate::support::checked_package::wire_form(&nested);
    let CheckedPackageV2ReadResult::Refused(refusal) = crate::read_and_account(
        &serde_json::to_vec(&nested_wire).expect("malformed wire bytes"),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(&package),
    ) else {
        panic!("strict reader must refuse nested node IDs");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
}
