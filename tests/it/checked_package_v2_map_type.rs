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

fn bounded_project(
    package: &CheckedPackageV2,
    node: &CheckedNodeId,
    identities: &SelectedExactIdentities,
) -> Result<
    filament_contract_model::ExactTypeProjection,
    filament_contract_model::ExactTypeProjectionError,
> {
    match package.project_exact_type_bounded(
        node,
        identities,
        &filament_contract_model::exact_fixture::bounds(),
        &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
    ) {
        Ok(projected) => Ok(projected),
        Err(filament_contract_model::ExactTypeProjectionBoundedError::Refused(error)) => Err(error),
        Err(filament_contract_model::ExactTypeProjectionBoundedError::Stopped(stop)) => {
            panic!("ample type projection unexpectedly stopped: {stop:?}")
        }
    }
}

fn bounded_collection_rows(
    package: &CheckedPackageV2,
    rows: impl IntoIterator<Item = filament_contract_model::SelectedSourceCollectionRow>,
) -> Result<SelectedExactIdentities, filament_contract_model::ExactTypeProjectionError> {
    match bounded_collection_rows_with(
        package,
        rows,
        &filament_contract_model::exact_fixture::bounds(),
        &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
    ) {
        Ok(identities) => Ok(identities),
        Err(filament_contract_model::ExactTypeProjectionBoundedError::Refused(error)) => Err(error),
        Err(filament_contract_model::ExactTypeProjectionBoundedError::Stopped(stop)) => {
            panic!("ample collection join unexpectedly stopped: {stop:?}")
        }
    }
}

fn bounded_collection_rows_with(
    package: &CheckedPackageV2,
    rows: impl IntoIterator<Item = filament_contract_model::SelectedSourceCollectionRow>,
    bounds: &filament_exact::Bounds,
    storage: &filament_exact::StorageBudget,
) -> Result<SelectedExactIdentities, filament_contract_model::ExactTypeProjectionBoundedError> {
    SelectedExactIdentities::empty()
        .with_source_collection_rows_bounded(package, rows, bounds, storage)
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
    let projection = bounded_project(
        &admitted,
        &id,
        &filament_contract_model::SelectedExactIdentities::empty(),
    )
    .expect("Map<Text,Integer> has an exact value projection");
    let filament_exact::ValueType::Map(map) = projection.value_type() else {
        panic!("exact Map type");
    };
    assert_eq!(map.values(), &filament_exact::ValueType::Integer);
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
    let projection = admitted
        .project_exact_type_bounded(
            &id,
            &filament_contract_model::SelectedExactIdentities::empty(),
            &filament_contract_model::exact_fixture::bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("bounded Map exact projection");
    let filament_exact::ValueType::Map(map) = projection.value_type() else {
        panic!("bounded Map");
    };
    assert_eq!(map.values(), &filament_exact::ValueType::Integer);
    let short_storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
    let refusal = admitted
        .project_exact_type_bounded(
            &id,
            &SelectedExactIdentities::empty(),
            &filament_contract_model::exact_fixture::bounds(),
            &short_storage,
        )
        .unwrap_err();
    assert!(matches!(
        refusal,
        filament_contract_model::ExactTypeProjectionBoundedError::Stopped(
            filament_exact::Stop::Physical(filament_exact::PhysicalStop::WorkspaceLimit { .. })
        )
    ));
    assert_eq!(short_storage.live(), 0);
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
        let projection = bounded_project(&package, &id, &SelectedExactIdentities::empty())
            .unwrap_or_else(|why| panic!("{form} key has an Exact projection: {why:?}"));
        let filament_exact::ValueType::Map(projected) = projection.value_type() else {
            panic!("exact Map type");
        };
        assert_eq!(projected.key(), &key, "{form}");
        assert_eq!(projected.bound(), None, "{form}");
    }
}

#[trace("FR-038-AC-488", "FR-357-AC-24")]
#[test]
fn bounded_scalar_map_keys_preserve_the_selected_type_and_bounds() {
    use crate::checked_package_v2_protocol_body::protocol_bounded_domain;
    use crate::support::checked_package::family_key;
    use filament_contract_model::{exact_fixture, SelectedSourceCollectionRow};
    use filament_exact::{
        CardinalityBound, Integer, MapType, RoundingMode, TextProfile, TextType, ValueType,
    };

    let interval = |lower: i64, upper: i64| {
        exact_fixture::interval(Integer::from(lower), Integer::from(upper)).unwrap()
    };
    let rational = |upper| {
        ValueType::Rational(
            exact_fixture::rational_domain(interval(-10, upper), interval(1, 10)).unwrap(),
        )
    };
    let decimal = |mode| {
        ValueType::Decimal(
            exact_fixture::decimal_type(
                Integer::from(-100_i64),
                Integer::from(100_i64),
                0,
                0,
                mode,
            )
            .unwrap(),
        )
    };
    let text = |profile| ValueType::Text(TextType::new(0, 8, profile).unwrap());
    for (form, key_type, changed) in [
        (
            "integer_range",
            ValueType::Int(interval(0, 99)),
            ValueType::Int(interval(0, 98)),
        ),
        ("rational_range", rational(10), rational(9)),
        (
            "decimal_range",
            decimal(RoundingMode::NearestEven),
            decimal(RoundingMode::Exact),
        ),
        (
            "text_bounds",
            text(TextProfile::Nfc),
            text(TextProfile::Nfd),
        ),
    ] {
        let mut wire = v2_all_families();
        let key = protocol_bounded_domain(&mut wire, form);
        let value = node_id(&family_key("aaaa"));
        let (map_position, base) = append_refusal_map(&mut wire, &key, &value);
        let integer = node_id(&integer_key());
        let bounded = json!({"package":wire["name"], "path":[
            "bounded_domain", "collection_bounds", "min", integer, "0",
            "max", integer, "2", base
        ], "ordinal":0});
        let nodes = wire["semantic_graph"]["nodes"].as_array_mut().unwrap();
        let bounded_position = nodes.len();
        nodes.push(json!({
            "schema_version":"filament.checked-semantic-graph/v2", "node_id":bounded,
            "node_tag":"bounded_domain", "semantic_form":"collection_bounds", "semantic_type":base,
            "dependencies":[base], "occurrences":[{"role":"type","ordinal":0}],
            "body":bounds_body("0","2")
        }));
        sort_map_fixture_dependencies(&mut wire);
        settle(&mut wire);
        index_fixture_node_ids(&mut wire);
        let result = read(&wire);
        let CheckedPackageV2ReadResult::Admitted(package) = result else {
            panic!("{form} is a supported scalar map key: {result:?}");
        };
        let graph = package.resolved_graph();
        let bounded = &graph.nodes[bounded_position].node_id;
        let map = &graph.nodes[map_position].node_id;
        let bound = Some(CardinalityBound::new(0, 2).unwrap());
        let map_type =
            |key| exact_fixture::map(MapType::new(key, ValueType::Boolean, bound).unwrap());
        let expected = map_type(key_type);
        let projected = bounded_project(&package, bounded, &SelectedExactIdentities::empty())
            .expect("read the original key from the checked graph");
        assert_eq!(projected.type_node(), bounded);
        assert_eq!(projected.value_type(), &expected);

        let row = SelectedSourceCollectionRow {
            structural_node: bounded.clone(),
            value_type: exact_fixture::copy_value(&expected).into(),
            ..source_map_row(&package, map, ValueType::Boolean)
        };
        let selected = bounded_collection_rows(&package, [row.clone()]).unwrap();
        let projected = bounded_project(&package, bounded, &selected).unwrap();
        assert_eq!(projected.value_type(), &expected);
        let altered = SelectedSourceCollectionRow {
            value_type: map_type(changed).into(),
            ..row
        };
        let refusal = bounded_collection_rows(&package, [altered]).unwrap_err();
        assert_eq!(
            refusal.code,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness
        );
        assert_eq!(refusal.at.as_deref(), Some(bounded));
    }
}

/// A source map row joins only when its Exact map key is the Exact type of
/// its emitted key node.
#[trace("TC-473", "FR-357-AC-24")]
#[test]
fn source_map_row_joins_a_scalar_key_only_with_its_own_exact_key() {
    for (form, key) in scalar_key_forms() {
        let (package, id) = keyed_map(form);
        let value = bounded_project(&package, &id, &SelectedExactIdentities::empty());
        let element = filament_contract_model::exact_fixture::copy_value(
            value.expect("projects").value_type(),
        );
        let filament_exact::ValueType::Map(map) = &element else {
            panic!("exact Map type");
        };
        let row = filament_contract_model::SelectedSourceCollectionRow {
            value_type: filament_contract_model::exact_fixture::map(
                filament_exact::MapType::new(
                    filament_contract_model::exact_fixture::copy_value(&key),
                    filament_contract_model::exact_fixture::copy_value(map.values()),
                    None,
                )
                .expect("a scalar key is a leaf"),
            )
            .into(),
            ..source_map_row(
                &package,
                &id,
                filament_contract_model::exact_fixture::copy_value(map.values()),
            )
        };
        let joined = bounded_collection_rows(&package, [row.clone()])
            .unwrap_or_else(|why| panic!("{form}: matching row joins: {why:?}"));
        let projected = bounded_project(&package, &id, &joined).expect("joined map projects");
        assert_eq!(projected.value_type(), row.value_type.as_ref(), "{form}");
        // A row whose Exact key is another scalar type does not join.
        let other = if key == filament_exact::ValueType::Integer {
            filament_exact::ValueType::Boolean
        } else {
            filament_exact::ValueType::Integer
        };
        let wrong = filament_contract_model::SelectedSourceCollectionRow {
            value_type: filament_contract_model::exact_fixture::map(
                filament_exact::MapType::new(
                    other,
                    filament_contract_model::exact_fixture::copy_value(map.values()),
                    None,
                )
                .expect("a leaf"),
            )
            .into(),
            ..row
        };
        let refusal = bounded_collection_rows(&package, [wrong])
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
        value_type: filament_contract_model::exact_fixture::map(
            filament_exact::MapType::new(filament_exact::ValueType::String, value, None)
                .expect("a string map key is a leaf"),
        )
        .into(),
    }
}

/// Trace: FR-357-AC-19.
#[trace("TC-473", "FR-357-AC-19")]
#[test]
fn source_map_row_joins_and_projects_its_complete_value() {
    let (package, row) = source_map_fixture();
    let joined = bounded_collection_rows(&package, [row.clone()]).expect("authentic map row joins");
    let projected =
        bounded_project(&package, &row.structural_node, &joined).expect("joined map projects");
    assert_eq!(projected.value_type(), row.value_type.as_ref());
    assert_eq!(joined.source_collection_rows().next(), Some(&row));
}

/// Trace: FR-357-AC-19.
#[trace("TC-473", "FR-357-AC-19")]
#[test]
fn source_map_rows_preserve_key_and_non_collection_refusals() {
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
            value_type: filament_exact::ValueType::Boolean.into(),
            ..original.clone()
        },
        filament_contract_model::SelectedSourceCollectionRow {
            value_type: filament_contract_model::exact_fixture::map(
                filament_exact::MapType::new(
                    filament_exact::ValueType::String,
                    filament_exact::ValueType::Integer,
                    Some(filament_exact::CardinalityBound::new(0, 3).expect("bound")),
                )
                .expect("a string map key is a leaf"),
            )
            .into(),
            ..original.clone()
        },
    ] {
        let refusal =
            bounded_collection_rows(&package, [row]).expect_err("a mismatched native row refuses");
        assert_eq!(
            refusal.code,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness
        );
        assert_eq!(refusal.at.as_deref(), Some(&original.structural_node));
    }
}

#[trace("TC-473", "FR-357-AC-20")]
#[test]
fn source_map_rows_join_and_project_nested_rows() {
    let (package, row) = source_map_fixture();
    let joined = bounded_collection_rows(&package, [row.clone()]).unwrap();
    let projected = bounded_project(&package, &row.structural_node, &joined).unwrap();
    assert_eq!(projected.value_type(), row.value_type.as_ref());
    assert_eq!(joined.source_collection_rows().next(), Some(&row));
}

#[trace("TC-473", "FR-357-AC-20")]
#[test]
fn source_map_zero_storage_refuses_without_allocating_rows_or_diagnostics() {
    let (package, row) = source_map_fixture();
    let initial = SelectedExactIdentities::empty();
    let storage = filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
    let bounds = filament_contract_model::exact_fixture::bounds();
    let mut result = None;
    let measured = allocation_counter::measure(|| {
        result = Some(initial.with_source_collection_rows_bounded(
            &package,
            [row],
            &bounds,
            &storage,
        ));
    });
    let refusal = result.expect("attempted join").expect_err("zero storage");
    assert_eq!(
        measured.count_total, 0,
        "no allocation before the first storage admission"
    );
    assert!(matches!(
        refusal,
        filament_contract_model::ExactTypeProjectionBoundedError::Stopped(
            filament_exact::Stop::Physical(filament_exact::PhysicalStop::WorkspaceLimit { .. })
        )
    ));
    assert_eq!(storage.live(), 0);
}

/// Trace: FR-357-AC-19.
#[trace("TC-473", "FR-357-AC-19")]
#[trace("TC-473", "FR-357-AC-20")]
#[test]
fn nested_and_bounded_source_maps_preserve_all_value_rows_and_bounds() {
    use filament_contract_model::SelectedSourceCollectionRow;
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
    let outer = source_map_row(
        &package,
        &id(outer_position),
        filament_contract_model::exact_fixture::copy_value(&inner.value_type),
    );
    let bounded = SelectedSourceCollectionRow {
        structural_node: id(bounded_position),
        value_type: filament_contract_model::exact_fixture::map(
            MapType::new(
                ValueType::String,
                filament_contract_model::exact_fixture::copy_value(&inner.value_type),
                Some(CardinalityBound::new(1, 3).unwrap()),
            )
            .expect("a string map key is a leaf"),
        )
        .into(),
        ..outer.clone()
    };
    let joined = bounded_collection_rows(&package, [inner.clone(), outer.clone(), bounded.clone()])
        .expect("nested rows join");
    for row in [&inner, &outer, &bounded] {
        let projection = bounded_project(&package, &row.structural_node, &joined)
            .expect("nested map projection");
        assert_eq!(projection.value_type(), row.value_type.as_ref());
        assert_eq!(projection.type_node(), &row.base_node);
    }
    let missing_inner = bounded_collection_rows(&package, [outer.clone()]).unwrap();
    let error = bounded_project(&package, &outer.structural_node, &missing_inner)
        .expect_err("nested map row is required");
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    assert_eq!(error.at.as_deref(), Some(&inner.structural_node));
}

#[trace("TC-473", "FR-357-AC-20")]
#[test]
fn source_map_copy_allocation_follows_its_storage_charge_after_a_paid_prefix() {
    let (package, row) = source_map_fixture();
    let initial = SelectedExactIdentities::empty();
    let bounds = filament_contract_model::exact_fixture::bounds();
    let ample_storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 1_000_000);
    let mut complete = None;
    let complete_allocations = allocation_counter::measure(|| {
        complete = Some(bounded_collection_rows_with(
            &package,
            [row.clone()],
            &bounds,
            &ample_storage,
        ));
    });
    let joined = complete.unwrap().expect("complete acquisition");
    let need = ample_storage.live();
    assert!(need > 1);
    assert!(complete_allocations.count_total > 0);
    for limit in [1, need / 2, need - 1] {
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, limit);
        let mut result = None;
        let allocations = allocation_counter::measure(|| {
            result = Some(bounded_collection_rows_with(
                &package,
                [row.clone()],
                &bounds,
                &storage,
            ));
        });
        let error = result
            .unwrap()
            .expect_err("storage below the retained rows");
        assert!(matches!(
            error,
            filament_contract_model::ExactTypeProjectionBoundedError::Stopped(
                filament_exact::Stop::Physical(filament_exact::PhysicalStop::WorkspaceLimit { .. })
            )
        ));
        assert!(
            allocations.count_total < complete_allocations.count_total,
            "a refused reservation is never followed by its allocation"
        );
        drop(error);
        assert_eq!(storage.live(), 0);
    }
    drop(joined);
    assert_eq!(ample_storage.live(), 0);
}

#[trace("TC-473", "FR-357-AC-19")]
#[trace("TC-473", "FR-357-AC-20")]
#[test]
fn cold_integer_map_rows_inspect_and_compare_before_only_admitted_allocations() {
    use crate::support::checked_package::{integer_range_key, reassign_node_id};
    use filament_exact::{MapType, ValueType};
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
    let low = filament_contract_model::exact_fixture::integer(lower);
    let high = filament_contract_model::exact_fixture::integer(upper);
    let interval = filament_contract_model::exact_fixture::interval(
        filament_contract_model::exact_fixture::copy_integer(&low),
        filament_contract_model::exact_fixture::copy_integer(&high),
    )
    .unwrap();
    let row = || {
        source_map_row(
            &package,
            &id,
            ValueType::Int(filament_contract_model::exact_fixture::copy_interval(
                &interval,
            )),
        )
    };
    let initial = SelectedExactIdentities::empty();
    let bounds = filament_contract_model::exact_fixture::bounds();
    let ample_storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 1_000_000);
    let joined = initial
        .with_source_collection_rows_bounded(&package, [row()], &bounds, &ample_storage)
        .unwrap();
    let join_storage = ample_storage.live();
    assert!(join_storage > 0);
    let projection = package
        .project_exact_type_bounded(&id, &joined, &bounds, &ample_storage)
        .expect("cold numeric map projects");
    assert_eq!(
        projection.value_type(),
        &filament_contract_model::exact_fixture::map(
            MapType::new(
                ValueType::String,
                ValueType::Int(filament_contract_model::exact_fixture::copy_interval(
                    &interval
                )),
                None
            )
            .expect("a string map key is a leaf")
        )
    );
    let projection_storage = ample_storage.live() - join_storage;
    assert!(projection_storage > 0);
    for limit in [0, join_storage - 1] {
        let cold_row = row();
        let storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, limit);
        let mut result = None;
        let allocations = allocation_counter::measure(|| {
            result = Some(initial.with_source_collection_rows_bounded(
                &package,
                [cold_row],
                &bounds,
                &storage,
            ));
        });
        let error = result.unwrap().expect_err("unpaid cold map row");
        if limit == 0 {
            assert_eq!(
                allocations.count_total, 0,
                "zero storage admits no allocation"
            );
        } else {
            let ordinary_interval = filament_contract_model::exact_fixture::interval(
                filament_contract_model::exact_fixture::integer(lower),
                filament_contract_model::exact_fixture::integer(upper),
            )
            .unwrap();
            let ordinary_row = source_map_row(&package, &id, ValueType::Int(ordinary_interval));
            let ordinary_storage =
                filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, limit);
            let mut ordinary_result = None;
            let ordinary = allocation_counter::measure(|| {
                ordinary_result = Some(initial.with_source_collection_rows_bounded(
                    &package,
                    [ordinary_row],
                    &bounds,
                    &ordinary_storage,
                ));
            });
            let ordinary_error = ordinary_result
                .unwrap()
                .expect_err("same late row reservation");
            assert_eq!(
                matches!(
                    &ordinary_error,
                    filament_contract_model::ExactTypeProjectionBoundedError::Stopped(_)
                ),
                matches!(
                    &error,
                    filament_contract_model::ExactTypeProjectionBoundedError::Stopped(_)
                ),
            );
            assert_eq!(
                allocations.count_total, ordinary.count_total,
                "a fresh cold copied domain adds no cache allocation to the identical native prefix"
            );
            assert_eq!(allocations.bytes_total, ordinary.bytes_total);
        }
        assert!(matches!(
            &error,
            filament_contract_model::ExactTypeProjectionBoundedError::Stopped(
                filament_exact::Stop::Physical(filament_exact::PhysicalStop::WorkspaceLimit { .. })
            )
        ));
        drop(error);
        assert_eq!(storage.live(), 0);
    }
    // A fresh joined payload keeps the integer images cold until the bounded
    // owner comparison; a projection bound below its retained result stops
    // with the typed limit and keeps nothing.
    let fresh_storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 1_000_000);
    let fresh_joined = initial
        .with_source_collection_rows_bounded(&package, [row()], &bounds, &fresh_storage)
        .unwrap();
    for limit in [0, projection_storage - 1] {
        let short =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, limit);
        let error = package
            .project_exact_type_bounded(&id, &fresh_joined, &bounds, &short)
            .expect_err("projection storage below its retained result");
        assert!(matches!(
            error,
            filament_contract_model::ExactTypeProjectionBoundedError::Stopped(
                filament_exact::Stop::Physical(filament_exact::PhysicalStop::WorkspaceLimit { .. })
            )
        ));
        drop(error);
        assert_eq!(short.live(), 0);
    }
    let exact_storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 1_000_000);
    assert_eq!(
        package.project_exact_type_bounded(&id, &fresh_joined, &bounds, &exact_storage),
        Ok(projection)
    );
    assert_eq!(exact_storage.live(), 0);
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

/// Trace: FR-357-AC-20, FR-352-AC-50.
#[trace("TC-473", "FR-357-AC-20", "FR-352-AC-50")]
#[test]
fn nested_bounded_quantities_compare_the_selected_type_with_caller_limits() {
    use filament_contract_model::{exact_fixture, CheckedNodeOwner, SelectedSourceUnitRow};
    use filament_exact::{MapType, PathSegment, Quantity, UnitId, ValueType};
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
    let unit = UnitId::Declared(
        filament_contract_model::exact_fixture::node_key(
            package.name(),
            vec![
                PathSegment::Text("Example".into()),
                PathSegment::Text("Metre".into()),
            ],
            0,
        )
        .unwrap(),
    );
    let maximum = "680564733841876926926749214863536422913";
    let leaf = |cold: bool, maximum: &str| {
        let quantity = |decimal: &str| {
            let parsed = filament_contract_model::exact_fixture::integer(decimal);
            let magnitude = if cold {
                filament_contract_model::exact_fixture::copy_integer(&parsed)
            } else {
                parsed
            };
            Quantity::new(
                filament_contract_model::exact_fixture::rational_integer(magnitude),
                unit.clone(),
            )
        };
        filament_contract_model::exact_fixture::bounded_quantity(
            filament_contract_model::exact_fixture::quantity_bounds(
                unit.clone(),
                Some(quantity("170141183460469231731687303715884105728")),
                Some(quantity(maximum)),
            )
            .unwrap(),
        )
    };
    let rows = |outer_maximum| {
        let inner_payload = leaf(true, maximum);
        let outer_payload = leaf(true, outer_maximum);
        let (ValueType::BoundedQuantity(left), ValueType::BoundedQuantity(right)) =
            (&inner_payload, &outer_payload)
        else {
            panic!("bounded payloads")
        };
        assert!(
            !std::ptr::eq(&**left, &**right),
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
            filament_contract_model::exact_fixture::map(
                MapType::new(ValueType::String, outer_payload, None)
                    .expect("a string map key is a leaf"),
            ),
        );
        [inner_row, outer_row]
    };
    let unit_node = package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| node.semantic_form.as_ref() == "unit")
        .unwrap();
    let Some(CheckedNodeOwner::Source {
        authority,
        identity,
    }) = unit_node.owner.as_ref()
    else {
        panic!("the original unit belongs to the selected source");
    };
    let missing = bounded_project(&package, &bounded, &SelectedExactIdentities::empty())
        .expect_err("the unit must have a checked source witness");
    assert_eq!(
        missing.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    assert_eq!(missing.at.as_deref(), Some(&unit_node.node_id));
    let selected = SelectedExactIdentities::empty()
        .with_admitted_type_rows_bounded(
            &package,
            &[],
            &[SelectedSourceUnitRow::new(
                unit_node.node_id.clone(),
                authority.clone(),
                identity.clone(),
                unit_node
                    .declaration
                    .as_ref()
                    .unwrap()
                    .qualified_name
                    .clone(),
                unit.clone(),
            )],
            &exact_fixture::bounds(),
            &exact_fixture::storage(),
        )
        .unwrap();
    let projection = bounded_project(&package, &bounded, &selected).unwrap();
    assert_eq!(projection.type_node(), &bounded);
    assert_eq!(projection.value_type(), &leaf(false, maximum));
    let mut limits = *exact_fixture::bounds().limits();
    limits.integer_bits = 128;
    let bounds = filament_exact::Bounds::new(limits, filament_exact::Cancel::new());
    let storage = exact_fixture::storage();
    let stop = package
        .project_exact_type_bounded(&bounded, &selected, &bounds, &storage)
        .unwrap_err();
    assert!(matches!(
        stop,
        filament_contract_model::ExactTypeProjectionBoundedError::Stopped(
            filament_exact::Stop::ValueLimit {
                limit: filament_exact::LimitKind::IntegerBits,
                bound: 128,
                ..
            }
        )
    ));
    assert_eq!(storage.live(), 0);
    let select_maps = |outer_maximum| {
        selected
            .with_source_collection_rows_bounded(
                &package,
                rows(outer_maximum),
                &exact_fixture::bounds(),
                &exact_fixture::storage(),
            )
            .unwrap()
    };
    let joined = select_maps(maximum);
    let projection = bounded_project(&package, &outer, &joined).unwrap();
    let ValueType::Map(outer_type) = projection.value_type() else {
        panic!("outer map");
    };
    let ValueType::Map(inner_type) = outer_type.values() else {
        panic!("inner map");
    };
    assert_eq!(inner_type.values(), &leaf(false, maximum));
    let stopped = package
        .project_exact_type_bounded(&outer, &joined, &bounds, &storage)
        .unwrap_err();
    assert!(matches!(
        stopped,
        filament_contract_model::ExactTypeProjectionBoundedError::Stopped(
            filament_exact::Stop::ValueLimit {
                limit: filament_exact::LimitKind::IntegerBits,
                bound: 128,
                ..
            }
        )
    ));
    assert_eq!(storage.live(), 0);
    let altered = select_maps("680564733841876926926749214863536422912");
    let error = bounded_project(&package, &outer, &altered)
        .expect_err("a changed nested bound must refuse");
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    assert_eq!(error.at.as_deref(), Some(&inner));
}

/// Trace: FR-357-AC-20.
#[trace("TC-473", "FR-357-AC-20")]
#[test]
fn unsupported_nested_compound_quantities_keep_unsupported_exact_refusal() {
    use crate::checked_package_v2_parameters;
    use crate::support::checked_package::reassign_node_id;
    use filament_exact::{MapType, PathSegment, UnitId, ValueType};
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
    let native = bounded_project(&package, &compound, &SelectedExactIdentities::empty())
        .expect_err("compound-unit projection remains unsupported");
    assert_eq!(
        native.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    assert_eq!(native.at.as_deref(), Some(&compound));
    let root = filament_contract_model::exact_fixture::node_key(
        package.name(),
        vec![PathSegment::Text("Metre".into())],
        0,
    )
    .unwrap();
    let leaf = |cold: bool| {
        let parsed = filament_contract_model::exact_fixture::integer(exponent);
        let exponent = if cold {
            filament_contract_model::exact_fixture::copy_integer(&parsed)
        } else {
            parsed
        };
        ValueType::Quantity(filament_contract_model::exact_fixture::compound(vec![(
            root.clone(),
            exponent,
        )]))
    };
    let left = leaf(false);
    let right = leaf(false);
    let (
        ValueType::Quantity(UnitId::Compound(left_terms)),
        ValueType::Quantity(UnitId::Compound(right_terms)),
    ) = (&left, &right)
    else {
        panic!("independently owned compound payloads")
    };
    assert_ne!(left_terms.as_ptr(), right_terms.as_ptr());
    let joined = bounded_collection_rows(
        &package,
        [
            source_map_row(&package, &inner, left),
            source_map_row(
                &package,
                &outer,
                filament_contract_model::exact_fixture::map(
                    MapType::new(ValueType::String, right, None)
                        .expect("a string map key is a leaf"),
                ),
            ),
        ],
    )
    .unwrap();
    let error =
        bounded_project(&package, &outer, &joined).expect_err("unsupported compound quantity leaf");
    assert_eq!(error.code, native.code);
    // A supplied compound identity is a different, existing typed boundary:
    // it cannot masquerade as the real fixture's declared source unit.
    let fixture = crate::checked_package_v2_owners::complete_witness_fixture();
    let mut malformed = fixture.units[0].clone();
    let node = malformed.structural_node.clone();
    let key = malformed.unit_id.declared_key().unwrap().clone();
    malformed.unit_id = filament_contract_model::exact_fixture::compound(vec![(
        key,
        filament_contract_model::exact_fixture::integer(exponent),
    )]);
    let error = fixture
        .identities
        .with_admitted_type_rows_bounded(
            &fixture.package,
            &[],
            &[malformed],
            &filament_contract_model::exact_fixture::bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect_err("a declared-unit claim cannot carry a compound identity");
    let filament_contract_model::ExactTypeProjectionBoundedError::Refused(error) = error else {
        panic!("ample bounded operation preserves the semantic refusal");
    };
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    assert_eq!(error.at.as_deref(), Some(&node));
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
