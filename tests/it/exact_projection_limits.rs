// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Public admitted type reads under kernel bounds, including deep and cyclic type graphs.

use crate::support::checked_package::{
    canonical, evidence_for, evidence_with_document, node_id, nominal_package, select_model,
    settle, structural_id,
};
use filament_contract_model::{
    CheckedNodeId, CheckedPackageReadLimits, CheckedPackageRefusalCause, CheckedPackageRefusalCode,
    CheckedPackageV2, CheckedPackageV2ReadResult, ExactTypeProjectionBoundedError,
    ExactTypeProjectionErrorCode, SelectedExactDeclarationForm, SelectedExactDeclarationRow,
    SelectedExactFieldRow, SelectedExactIdentities, SelectedExactIdentity,
};
use filament_exact::{Integer, MemberOwner, PathSegment, Presence, ValueType};
use ix_trace_rs::trace;
use serde_json::{json, Value};

use crate::support::fspec_text_inputs;

fn node(name: &str, tag: &str, form: &str, ty: &str, dependencies: &[&str], body: Value) -> Value {
    {
        let mut node = json!({"node_id": node_id(name), "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": tag, "semantic_form": form, "semantic_type": node_id(ty),
        "dependencies": dependencies.iter().map(|name| node_id(name)).collect::<Vec<_>>(),
        "occurrences": [{"role": "type", "ordinal": 0}], "body": body});
        crate::support::checked_package::carry_check_mode(&mut node);
        node
    }
}

fn package(nodes: Vec<Value>) -> Value {
    let mut wire = nominal_package(&[]);
    wire["semantic_graph"]["nodes"] = Value::Array(nodes);
    settle(&mut wire);
    wire
}

fn read(wire: &Value) -> CheckedPackageV2ReadResult {
    let bytes = canonical(wire);
    CheckedPackageV2::read(
        &bytes,
        CheckedPackageReadLimits {
            bytes: u64::try_from(bytes.len()).expect("fixture length fits the reader budget"),
            ..CheckedPackageReadLimits::bounded()
        },
        &evidence_for(wire),
    )
}

fn admitted(wire: &Value) -> Box<CheckedPackageV2> {
    match read(wire) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("independent type graph must admit: {other:?}"),
    }
}

#[trace("FR-352-AC-49")]
#[test]
fn bounded_exact_scalar_projection_preserves_native_leaves_without_witnesses() {
    use filament_exact::{FloatType, IeeeWidth};

    let leaves = [
        (
            "float32",
            ValueType::Float(FloatType::exact(IeeeWidth::Binary32)),
        ),
        (
            "float64",
            ValueType::Float(FloatType::exact(IeeeWidth::Binary64)),
        ),
        ("bytes", ValueType::Bytes),
        ("json_object", ValueType::JsonObject),
        ("clock_reference", ValueType::ClockReference),
    ];
    let mut wire = package(
        leaves
            .iter()
            .map(|(name, _)| {
                node(
                    name,
                    "scalar_type",
                    name,
                    name,
                    &[],
                    json!({"term":"aggregate","members":[]}),
                )
            })
            .collect(),
    );
    wire["lock"]["definition_selections"] = json!([{
        "authority": "agent-ix", "identity": "filament.value.ieee754-2019-default/v1"
    }]);
    settle(&mut wire);
    let package = admitted(&wire);
    let selected = SelectedExactIdentities::empty();
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = filament_contract_model::exact_fixture::storage();
    for (name, expected) in leaves {
        let requested = serde_json::from_value(node_id(name)).unwrap();
        let projection = package
            .project_exact_type_bounded(&requested, &selected, &bounds, &storage)
            .unwrap();
        assert_eq!(projection.type_node(), &requested);
        assert_eq!(projection.value_type(), &expected, "{name}");
    }
}

#[trace("TC-467", "FR-358-AC-8")]
#[test]
fn bounded_stage_and_projection_preserve_storage_stops_and_release_leases() {
    let wire = package(vec![node(
        "integer",
        "scalar_type",
        "integer",
        "integer",
        &[],
        json!({"term":"aggregate","members":[]}),
    )]);
    let package = admitted(&wire);
    let integer: CheckedNodeId = serde_json::from_value(node_id("integer")).unwrap();
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 1_000_000);
    let identities =
        SelectedExactIdentities::from_stage_rows_bounded(&package, [], [], &bounds, &storage)
            .expect("genuine empty stage joins this admitted package");
    let projected = package
        .project_exact_type_bounded(&integer, &identities, &bounds, &storage)
        .expect("scalar projection");
    let live = storage.live();
    assert!(live > 0);
    let pressure = storage.reserve(storage.bound() - live).unwrap();
    let stopped = package
        .project_exact_type_bounded(&integer, &identities, &bounds, &storage)
        .expect_err("unaffordable retained projection stops");
    assert!(matches!(
        stopped,
        ExactTypeProjectionBoundedError::Stopped(_)
    ));
    drop(pressure);
    assert_eq!(storage.live(), live);
    drop(projected);
    drop(identities);
    assert_eq!(storage.live(), 0);
}

#[trace("TC-467", "FR-358-AC-9", "FR-357-AC-15")]
#[test]
fn caller_owned_storage_covers_bounded_stage_and_projection_lifetimes() {
    let wire = package(vec![node(
        "integer",
        "scalar_type",
        "integer",
        "integer",
        &[],
        json!({"term":"aggregate","members":[]}),
    )]);
    let package = admitted(&wire);
    let integer: CheckedNodeId = serde_json::from_value(node_id("integer")).unwrap();
    let bounds = filament_contract_model::exact_fixture::bounds();
    let owner =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 1_000_000);
    let outside = owner.reserve(3).unwrap();
    let selected =
        SelectedExactIdentities::from_stage_rows_bounded(&package, [], [], &bounds, &owner)
            .unwrap();
    let projection = package
        .project_exact_type_bounded(&integer, &selected, &bounds, &owner)
        .unwrap();
    assert!(owner.live() > 3);
    drop(projection);
    drop(selected);
    drop(outside);
    assert_eq!(owner.live(), 0);
}

#[trace("TC-467", "FR-358-AC-8")]
#[test]
fn bounded_empty_stage_admits_and_projection_keeps_refusal_distinct_from_stop() {
    let wire = package(vec![
        node(
            "integer",
            "scalar_type",
            "integer",
            "integer",
            &[],
            json!({"term":"aggregate","members":[]}),
        ),
        node(
            "text",
            "scalar_type",
            "text",
            "text",
            &[],
            json!({"term":"aggregate","members":[]}),
        ),
    ]);
    let package = admitted(&wire);
    let bounds = filament_contract_model::exact_fixture::bounds();
    let zero_storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
    let empty =
        SelectedExactIdentities::from_stage_rows_bounded(&package, [], [], &bounds, &zero_storage)
            .expect("an empty selection needs no storage");
    assert_eq!(zero_storage.live(), 0);
    drop(empty);
    let text: CheckedNodeId = serde_json::from_value(node_id("text")).unwrap();
    let identities = SelectedExactIdentities::empty();
    let ample = filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 20_000);
    let semantic = package
        .project_exact_type_bounded(&text, &identities, &bounds, &ample)
        .expect_err("unsupported native type is a semantic refusal");
    assert!(matches!(
        semantic,
        ExactTypeProjectionBoundedError::Refused(_)
    ));
    let short = filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
    let stopped = package
        .project_exact_type_bounded(&text, &identities, &bounds, &short)
        .expect_err("diagnostic storage is unaffordable");
    assert!(matches!(
        stopped,
        ExactTypeProjectionBoundedError::Stopped(_)
    ));
    assert_eq!(short.live(), 0);
}

#[trace("TC-468", "FR-359-AC-1", "FR-359-AC-2", "FR-359-AC-3", "FR-359-AC-5")]
#[test]
fn bounded_exact_projection_preserves_values_and_semantic_diagnostics() {
    let empty = json!({"term":"aggregate","members":[]});
    let wire = package(vec![
        node("integer", "scalar_type", "integer", "integer", &[], empty),
        node(
            "text",
            "scalar_type",
            "text",
            "text",
            &[],
            json!({"term":"aggregate","members":[]}),
        ),
    ]);
    let admitted = admitted(&wire);
    let cloned = admitted.clone();
    let identities = SelectedExactIdentities::empty();
    let integer: CheckedNodeId = serde_json::from_value(node_id("integer")).unwrap();
    let text: CheckedNodeId = serde_json::from_value(node_id("text")).unwrap();

    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = filament_contract_model::exact_fixture::storage();
    let expected = admitted
        .project_exact_type_bounded(&integer, &identities, &bounds, &storage)
        .expect("scalar projects");
    assert_eq!(
        cloned.project_exact_type_bounded(&integer, &identities, &bounds, &storage),
        Ok(expected.clone())
    );
    let refusal = admitted
        .project_exact_type_bounded(&text, &identities, &bounds, &storage)
        .expect_err("unsupported type is a semantic refusal");
    assert!(matches!(
        refusal,
        ExactTypeProjectionBoundedError::Refused(_)
    ));
    let zero_storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
    let stop = admitted
        .project_exact_type_bounded(&integer, &identities, &bounds, &zero_storage)
        .expect_err("projection needs retained storage");
    assert!(matches!(stop, ExactTypeProjectionBoundedError::Stopped(_)));
    assert_eq!(zero_storage.live(), 0);
}

#[trace("FR-352-AC-7", "FR-352-AC-48")]
#[test]
fn admitted_projection_repeats_scalar_and_unsupported_outcomes_on_a_small_stack() {
    std::thread::Builder::new().stack_size(256 * 1024).spawn(|| {
        let empty = || json!({"term": "aggregate", "members": []});
        let mut nodes = vec![node("integer", "scalar_type", "integer", "integer", &[], empty()), node("text", "scalar_type", "text", "text", &[], empty())];
        nodes.push(node("digit", "bounded_domain", "integer_range", "integer", &["integer"], json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "min", "value": {"term": "literal", "type": node_id("integer"), "value_kind": "integer", "value": "0"}},
            {"term": "binding", "name": "max", "value": {"term": "literal", "type": node_id("integer"), "value_kind": "integer", "value": "9"}}
        ]})));
        let mut parameter = node("parameter", "value", "parameter", "digit", &[], json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "name", "value": {"term": "literal", "type": node_id("text"), "value_kind": "text", "value": "digit_parameter"}},
            {"term": "binding", "name": "level", "value": {"term": "literal", "type": node_id("integer"), "value_kind": "integer", "value": "0"}}
        ]}));
        parameter["occurrences"][0]["role"] = json!("expression");
        nodes.push(parameter);
        let mut target = "integer".to_owned();
        for index in 0..4096 {
            let name = format!("deep-{index}");
            nodes.push(node(&name, "composite_type", "option", &name, &[&target], json!({"term": "aggregate", "members": [{"term": "reference", "target": node_id(&target)}]})));
            target = name;
        }
        let mut cyclic = node("cyclic", "composite_type", "option", "cyclic", &["cyclic"], json!({"term": "aggregate", "members": [{"term": "reference", "target": node_id("cyclic") }]}));
        cyclic["recursion_group"] = json!("recursive-type");
        nodes.push(cyclic);
        let wire = package(nodes);
        let mut invalid = wire.clone();
        invalid["semantic_graph"]["nodes"][0]["semantic_type"] = node_id("missing-type");
        match read(&invalid) {
            CheckedPackageV2ReadResult::Refused(error) => {
                assert_eq!(error.code, CheckedPackageRefusalCode::InvalidPackage);
                assert_eq!(error.cause, Some(CheckedPackageRefusalCause::InvalidDerivedShape));
                assert_eq!(error.locus, Some(serde_json::from_value(node_id("integer")).unwrap()));
            }
            other => panic!("an invalid type fixture cannot grant admission: {other:?}"),
        }
        let admitted = admitted(&wire);
        drop(invalid);
        drop(wire);
        let clone = admitted.clone();
        let identities = SelectedExactIdentities::empty();
        let nested = (0..4096).fold(ValueType::Integer, |inner, _| filament_contract_model::exact_fixture::option(inner));
        let bounds = filament_contract_model::exact_fixture::bounds();
        for (name, expected) in [
            ("integer", Some(ValueType::Integer)),
            ("parameter", Some(ValueType::Int(filament_contract_model::exact_fixture::interval(Integer::from(0_i64), Integer::from(9_i64)).unwrap()))),
            (target.as_str(), Some(nested)), ("cyclic", None),
        ] {
            let id: CheckedNodeId = serde_json::from_value(node_id(name)).unwrap();
            let storage = filament_contract_model::exact_fixture::storage();
            let result = admitted.project_exact_type_bounded(&id, &identities, &bounds, &storage);
            assert_eq!(result, clone.project_exact_type_bounded(&id, &identities, &bounds, &storage));
            match expected {
                Some(expected) => {
                    let projection = result.expect("complete Exact type under kernel bounds");
                    assert_eq!(projection.value_type(), &expected);
                    assert_eq!(projection.node(), &id);
                    assert_eq!(projection.record_view(), None);
                }
                None => {
                    assert!(matches!(result, Err(ExactTypeProjectionBoundedError::Refused(_))));
                }
            }
        }
    }).expect("spawn small-stack reader").join().expect("bounded public reads must not grow the stack with type depth");
}

/// Nominal record handles preserve a recursive type without unfolding it.
/// Every read still visits, witnesses and charges its own nested target.
#[trace("FR-352-AC-7", "TC-468", "FR-359-AC-1")]
#[test]
fn admitted_selected_record_cycle_projects_complete_views_and_nested_targets() {
    std::thread::Builder::new().stack_size(256 * 1024).spawn(|| {
        const MODEL: &str = "limits/selected";
        const COUNT: usize = 128;
        let original = |index| format!("ix://limits/selected/Record{index}");
        let id = |index| structural_id(MODEL, vec![json!("model"), json!("record_value_type"), json!(original(index))], 0);
        let key = |index| filament_contract_model::exact_fixture::node_key("selected-stage", vec![PathSegment::Text(format!("Record{index}"))], 0).unwrap();
        let member = |index| filament_contract_model::exact_fixture::member(MemberOwner::Node(key(index)), "next").unwrap();
        let mut declarations = Vec::new();
        let mut nodes = Vec::new();
        for index in 0..COUNT {
            let next = (index + 1) % COUNT;
            declarations.push(json!({
                "identity": original(index), "displayName": format!("Record{index}"),
                "kind": {"module": MODEL, "name": "record"}, "roles": [], "constraints": [],
                "extensions": [], "unknownPolicy": "reject", "supertypes": [], "operations": [],
                "fields": [{"identity": format!("{}/next", original(index)), "name": "next",
                    "typeRef": original(next), "presence": "required", "nullable": false,
                    "defaultKind": "none", "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true}}]
            }));
            nodes.push(json!({"node_id": id(index), "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "model", "semantic_form": "record_value_type", "semantic_type": id(index),
                "dependencies": [], "occurrences": [{"role": "type", "ordinal": 0}],
                "owner": {"kind": "model", "identity": MODEL, "node": original(index)},
                "body": {"term": "aggregate", "members": []}}));
        }
        let document = json!({"contractVersion": "2.0.0", "package": {"identity": MODEL, "version": "1.0.0"},
            "constructs": [{"kind": {"module": MODEL, "name": "record"}, "construct": {"meaning": "filament.meaning.model.record-value-type/v1"}}],
            "types": declarations});
        let mut wire = package(nodes);
        select_model(&mut wire, MODEL);
        settle(&mut wire);
        let evidence = evidence_with_document(&wire, MODEL, &document);
        let bytes = canonical(&wire);
        let admitted = match CheckedPackageV2::read(&bytes, CheckedPackageReadLimits {bytes: u64::try_from(bytes.len()).unwrap(), ..CheckedPackageReadLimits::bounded()}, &evidence) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("selected recursive record declarations must admit: {other:?}"),
        };
        let declaration_rows = (0..COUNT).map(|index| SelectedExactDeclarationRow::new(
            serde_json::from_value(id(index)).unwrap(), MODEL, SelectedExactDeclarationForm::RecordValueType,
            original(index), SelectedExactIdentity::Record(key(index)),
        )).collect::<Vec<_>>();
        let field_rows = (0..COUNT).map(|index| SelectedExactFieldRow::new(
            serde_json::from_value(id(index)).unwrap(), MODEL, original(index), format!("{}/next", original(index)), member(index),
        )).collect::<Vec<_>>();
        let bounds = filament_contract_model::exact_fixture::bounds();
        let storage = filament_contract_model::exact_fixture::storage();
        let identities = SelectedExactIdentities::from_stage_rows_bounded(
            &admitted, declaration_rows.clone(), field_rows.clone(), &bounds, &storage,
        ).expect("stage rows join the admitted selected model");
        drop(bytes);
        drop(evidence);
        drop(wire);
        drop(document);
        let clone = admitted.clone();
        for index in 0..COUNT {
            let requested: CheckedNodeId = serde_json::from_value(id(index)).unwrap();
            let next = (index + 1) % COUNT;
            let projected = admitted.project_exact_type_bounded(&requested, &identities, &bounds, &storage).expect("complete nominal recursive record view");
            assert_eq!(clone.project_exact_type_bounded(&requested, &identities, &bounds, &storage), Ok(projected.clone()));
            assert_eq!(projected.node(), &requested);
            assert_eq!(projected.type_node(), &requested);
            assert_eq!(projected.value_type(), &ValueType::Composite(key(index)));
            let view = projected.record_view().expect("complete selected record fields");
            assert_eq!(view.record_key(), &key(index));
            let fields = view.fields();
            assert_eq!(fields.len(), 1);
            assert_eq!(fields[0].ir_identity(), format!("{}/next", original(index)));
            assert_eq!(fields[0].name(), "next");
            assert_eq!(fields[0].member_id(), &member(index));
            assert_eq!(fields[0].presence(), Presence::Required);
            assert_eq!(fields[0].value_type(), &ValueType::Composite(key(next)));
        }
        let requested: CheckedNodeId = serde_json::from_value(id(0)).unwrap();
        let target: CheckedNodeId = serde_json::from_value(id(1)).unwrap();
        let missing = SelectedExactIdentities::from_stage_rows_bounded(&admitted, declaration_rows.into_iter().filter(|row| row.structural_node != target), field_rows.into_iter().filter(|row| row.record_node != target), &bounds, &storage).unwrap();
        let error = admitted.project_exact_type_bounded(&requested, &missing, &bounds, &storage).expect_err("a nested record cannot borrow another declaration's identity");
        let ExactTypeProjectionBoundedError::Refused(error) = error else { panic!("missing identity is a refusal") };
        assert_eq!(error.code, filament_contract_model::ExactTypeProjectionErrorCode::UnavailableIdentityWitness);
        assert_eq!(error.requested.as_deref(), Some(&requested));
        assert_eq!(error.at.as_deref(), Some(&target));
        assert_eq!(error.form.as_deref(), Some("model/record_value_type"));
    }).expect("spawn supported recursive projection consumer").join().expect("supported nominal targets must remain bounded on a small stack");
}

#[trace("FR-352-AC-47")]
#[test]
fn standalone_text_bounds_preserve_every_profile() {
    for profile in filament_exact::TextProfile::ALL {
        let (wire, position) =
            fspec_text_inputs::bounded_literal(1, 64, profile.as_str(), json!("a"));
        let package = admitted(&wire);
        let requested: CheckedNodeId =
            serde_json::from_value(wire["semantic_graph"]["nodes"][position]["node_id"].clone())
                .unwrap();
        let identities = SelectedExactIdentities::empty();
        let bounds = filament_contract_model::exact_fixture::bounds();
        let storage = filament_contract_model::exact_fixture::storage();
        let expected = package
            .project_exact_type_bounded(&requested, &identities, &bounds, &storage)
            .expect("standalone bounded native Text projects");
        assert_eq!(
            expected.value_type(),
            &ValueType::Text(filament_exact::TextType::new(1, 64, profile).unwrap())
        );
        assert_eq!(expected.node(), &requested);
        for admitted in [&*package, &*package.clone()] {
            assert_eq!(
                admitted.project_exact_type_bounded(&requested, &identities, &bounds, &storage),
                Ok(expected.clone())
            );
        }
        let short_type_storage =
            filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
        let error = package
            .project_exact_type_bounded(&requested, &identities, &bounds, &short_type_storage)
            .unwrap_err();
        assert!(matches!(error, ExactTypeProjectionBoundedError::Stopped(_)));
        assert_eq!(short_type_storage.live(), 0);
    }
}

#[trace("FR-352-AC-47")]
#[test]
fn standalone_text_bounds_keep_maximum_length_and_refuse_larger_without_narrowing() {
    for upper in [u64::MAX.to_string(), "18446744073709551616".into()] {
        let (wire, bounds_position) = fspec_text_inputs::text_bounds_package(
            &[
                json!({"name": "min", "value_kind": "integer", "value": "0"}),
                json!({"name": "max", "value_kind": "integer", "value": upper}),
                json!({"name": "text_profile", "value_kind": "text", "value": "nfc"}),
            ],
            "a",
        );
        let position = bounds_position + 1;
        let package = admitted(&wire);
        let requested: CheckedNodeId =
            serde_json::from_value(wire["semantic_graph"]["nodes"][position]["node_id"].clone())
                .unwrap();
        let bounds = filament_contract_model::exact_fixture::bounds();
        let storage = filament_contract_model::exact_fixture::storage();
        let result = package.project_exact_type_bounded(
            &requested,
            &SelectedExactIdentities::empty(),
            &bounds,
            &storage,
        );
        if upper == u64::MAX.to_string() {
            assert_eq!(
                result.unwrap().value_type(),
                &ValueType::Text(
                    filament_exact::TextType::new(0, u64::MAX, filament_exact::TextProfile::Nfc)
                        .unwrap()
                )
            );
        } else {
            let Err(ExactTypeProjectionBoundedError::Refused(error)) = result else {
                panic!("oversized text bound is refused")
            };
            assert_eq!(
                error.at.as_deref(),
                Some(
                    &serde_json::from_value(
                        wire["semantic_graph"]["nodes"][position]["semantic_type"].clone()
                    )
                    .unwrap()
                )
            );
        }
    }
}

fn option_node(name: &str, inner: &str) -> Value {
    node(
        name,
        "composite_type",
        "option",
        name,
        &[inner],
        json!({"term":"aggregate","members":[{"term":"reference","target":node_id(inner)}]}),
    )
}

#[trace("FR-352-AC-48", "FR-352-AC-7")]
#[test]
fn bounded_options_preserve_nested_shape_and_collection_bounds() {
    use filament_contract_model::SelectedSourceCollectionRow;
    use filament_exact::{CardinalityBound, CollectionKind, CollectionType};
    let mut request = node(
        "request",
        "value",
        "parameter",
        "bounded",
        &[],
        json!({"term":"aggregate","members":[
            {"term":"binding","name":"name","value":{"term":"literal","type":node_id("text"),"value_kind":"text","value":"request"}},
            {"term":"binding","name":"level","value":{"term":"literal","type":node_id("integer"),"value_kind":"integer","value":"0"}}
        ]}),
    );
    request["occurrences"][0]["role"] = json!("expression");
    let wire = package(vec![
        node(
            "boolean",
            "scalar_type",
            "boolean",
            "boolean",
            &[],
            json!({"term":"aggregate","members":[]}),
        ),
        node(
            "integer",
            "scalar_type",
            "integer",
            "integer",
            &[],
            json!({"term":"aggregate","members":[]}),
        ),
        node(
            "text",
            "scalar_type",
            "text",
            "text",
            &[],
            json!({"term":"aggregate","members":[]}),
        ),
        option_node("inner", "boolean"),
        option_node("outer", "inner"),
        node(
            "sequence",
            "composite_type",
            "sequence",
            "sequence",
            &["inner"],
            json!({"term":"aggregate","members":[{"term":"reference","target":node_id("inner")}]}),
        ),
        node(
            "bounded",
            "bounded_domain",
            "collection_bounds",
            "sequence",
            &["sequence"],
            json!({"term":"aggregate","members":[
                {"term":"binding","name":"min","value":{"term":"literal","type":node_id("integer"),"value_kind":"integer","value":"0"}},
                {"term":"binding","name":"max","value":{"term":"literal","type":node_id("integer"),"value_kind":"integer","value":"3"}}
            ]}),
        ),
        option_node("optional_sequence", "bounded"),
        request,
    ]);
    let package = admitted(&wire);
    let id = |name| serde_json::from_value::<CheckedNodeId>(node_id(name)).unwrap();
    let nested = filament_contract_model::exact_fixture::option(
        filament_contract_model::exact_fixture::option(ValueType::Boolean),
    );
    let sequence = filament_contract_model::exact_fixture::collection(CollectionType::new(
        CollectionKind::Sequence,
        filament_contract_model::exact_fixture::option(ValueType::Boolean),
        Some(CardinalityBound::new(0, 3).unwrap()),
    ));
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = filament_contract_model::exact_fixture::storage();
    let identities = SelectedExactIdentities::empty()
        .with_source_collection_rows_bounded(
            &package,
            [SelectedSourceCollectionRow {
                structural_node: id("bounded"),
                base_node: id("sequence"),
                key_node: None,
                element_node: id("inner"),
                value_type: filament_contract_model::exact_fixture::copy_value(&sequence).into(),
            }],
            &bounds,
            &storage,
        )
        .unwrap();
    for (name, type_name, value) in [
        ("outer", "outer", nested),
        (
            "request",
            "bounded",
            filament_contract_model::exact_fixture::copy_value(&sequence),
        ),
        (
            "optional_sequence",
            "optional_sequence",
            filament_contract_model::exact_fixture::option(sequence),
        ),
    ] {
        let requested = id(name);
        let expected = package
            .project_exact_type_bounded(&requested, &identities, &bounds, &storage)
            .unwrap();
        assert_eq!(expected.value_type(), &value);
        assert_eq!(expected.node(), &requested);
        assert_eq!(expected.type_node(), &id(type_name));
        assert_eq!(expected.record_view(), None);
        assert_eq!(
            package.project_exact_type_bounded(&requested, &identities, &bounds, &storage),
            Ok(expected.clone())
        );
    }
}

#[trace("FR-352-AC-48")]
#[test]
fn bounded_options_keep_unsupported_child_refusal_and_wrapper_locus() {
    let wire = package(vec![
        node(
            "text",
            "scalar_type",
            "text",
            "text",
            &[],
            json!({"term":"aggregate","members":[]}),
        ),
        option_node("inner", "text"),
        option_node("outer", "inner"),
    ]);
    let package = admitted(&wire);
    let requested: CheckedNodeId = serde_json::from_value(node_id("outer")).unwrap();
    let text: CheckedNodeId = serde_json::from_value(node_id("text")).unwrap();
    let identities = SelectedExactIdentities::empty();
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = filament_contract_model::exact_fixture::storage();
    let error = package
        .project_exact_type_bounded(&requested, &identities, &bounds, &storage)
        .unwrap_err();
    let ExactTypeProjectionBoundedError::Refused(error) = error else {
        panic!("unsupported child is a refusal")
    };
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    assert_eq!(error.requested.as_deref(), Some(&requested));
    assert_eq!(error.at.as_deref(), Some(&text));
    assert_eq!(error.form.as_deref(), Some("scalar_type/text"));
    let short = filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, 0);
    let stopped = package
        .project_exact_type_bounded(&requested, &identities, &bounds, &short)
        .unwrap_err();
    assert!(matches!(
        stopped,
        ExactTypeProjectionBoundedError::Stopped(_)
    ));
    assert_eq!(short.live(), 0);
}

#[trace("FR-352-AC-48", "FR-352-AC-7", "FR-352-AC-21")]
#[test]
fn bounded_options_and_collections_refuse_mixed_cycle_without_recursive_expansion() {
    use filament_contract_model::SelectedSourceCollectionRow;
    use filament_exact::{CollectionKind, CollectionType};
    std::thread::Builder::new().stack_size(256 * 1024).spawn(|| {
        let mut collection = node("cycle_collection", "composite_type", "sequence", "cycle_collection", &["cycle_option"],
            json!({"term":"aggregate","members":[{"term":"reference","target":node_id("cycle_option")}]}));
        collection["recursion_group"] = json!("mixed-native-cycle");
        let mut option = option_node("cycle_option", "cycle_collection");
        option["recursion_group"] = json!("mixed-native-cycle");
        let package = admitted(&package(vec![collection, option]));
        let id = |name| serde_json::from_value::<CheckedNodeId>(node_id(name)).unwrap();
        let collection = id("cycle_collection");
        let option = id("cycle_option");
        let row = SelectedSourceCollectionRow {
            structural_node: collection.clone(), base_node: collection.clone(), key_node: None,
            element_node: option.clone(),
            value_type: filament_contract_model::exact_fixture::collection(CollectionType::new(CollectionKind::Sequence, filament_contract_model::exact_fixture::option(ValueType::Boolean), None)).into(),
        };
        let bounds = filament_contract_model::exact_fixture::bounds();
        let storage = filament_contract_model::exact_fixture::storage();
        let identities = SelectedExactIdentities::empty().with_source_collection_rows_bounded(&package, [row], &bounds, &storage).unwrap();
        for requested in [&collection, &option] {
            let result = package.project_exact_type_bounded(requested, &identities, &bounds, &storage).unwrap_err();
            let ExactTypeProjectionBoundedError::Refused(expected) = result else { panic!("mismatched witness is a refusal") };
            assert_eq!(expected.code,ExactTypeProjectionErrorCode::MismatchedIdentityWitness);
            assert_eq!(expected.requested.as_deref(),Some(requested));
            assert_eq!(expected.at.as_deref(),Some(&collection));
            assert_eq!(expected.form.as_deref(),Some("selected_source_collection"));
        }
    }).unwrap().join().expect("mixed native cycle returns a typed refusal on a small stack");
}

#[trace("FR-352-AC-48", "FR-352-AC-7", "FR-352-AC-20")]
#[test]
fn bounded_options_and_collections_project_deep_alternating_shared_children_iteratively() {
    use filament_contract_model::SelectedSourceCollectionRow;
    use filament_exact::{CollectionKind, CollectionType};
    std::thread::Builder::new().stack_size(256 * 1024).spawn(|| {
        let id=|name: &str| serde_json::from_value::<CheckedNodeId>(node_id(name)).unwrap();
        let mut nodes=vec![node("boolean","scalar_type","boolean","boolean",&[],json!({"term":"aggregate","members":[]}))];
        let mut child="boolean".to_owned();
        let mut child_type=ValueType::Boolean;
        let mut rows=Vec::new();
        for depth in 0..512 {
            let option=format!("alternating_option_{depth}");
            let collection=format!("alternating_collection_{depth}");
            nodes.push(option_node(&option,&child));
            nodes.push(node(&collection,"composite_type","sequence",&collection,&[&option],json!({"term":"aggregate","members":[{"term":"reference","target":node_id(&option)}]})));
            child_type=filament_contract_model::exact_fixture::collection(CollectionType::new(CollectionKind::Sequence,filament_contract_model::exact_fixture::option(child_type),None));
            rows.push(SelectedSourceCollectionRow {structural_node:id(&collection),base_node:id(&collection),key_node:None,element_node:id(&option),value_type:filament_contract_model::exact_fixture::copy_value(&child_type).into()});
            child=collection;
        }
        nodes.push(option_node("shared_option",&child));
        let mut roots=Vec::new();
        for (name,form,kind) in [("shared_sequence","sequence",CollectionKind::Sequence),("shared_set","set",CollectionKind::Set)] {
            nodes.push(node(name,"composite_type",form,name,&["shared_option"],json!({"term":"aggregate","members":[{"term":"reference","target":node_id("shared_option")}]})));
            let value=filament_contract_model::exact_fixture::collection(CollectionType::new(kind,filament_contract_model::exact_fixture::option(filament_contract_model::exact_fixture::copy_value(&child_type)),None));
            rows.push(SelectedSourceCollectionRow {structural_node:id(name),base_node:id(name),key_node:None,element_node:id("shared_option"),value_type:filament_contract_model::exact_fixture::copy_value(&value).into()});
            roots.push((id(name),value));
        }
        let package=admitted(&package(nodes));
        let bounds=filament_contract_model::exact_fixture::bounds();
        let storage=filament_contract_model::exact_fixture::storage();
        let identities=SelectedExactIdentities::empty().with_source_collection_rows_bounded(&package,rows,&bounds,&storage).unwrap();
        for (requested,value) in roots {
            let expected=package.project_exact_type_bounded(&requested,&identities,&bounds,&storage).unwrap();
            assert_eq!(expected.value_type(),&value);
            assert_eq!(expected.node(),&requested);
            assert_eq!(expected.type_node(),&requested);
            assert_eq!(package.clone().project_exact_type_bounded(&requested,&identities,&bounds,&storage),Ok(expected.clone()));
        }
    }).unwrap().join().expect("deep alternating native types and shared child rows use a fixed host stack");
}

#[trace("FR-352-AC-48", "FR-352-AC-7")]
#[test]
fn bounded_options_and_unwitnessed_maps_keep_cycles_and_bounded_depth() {
    use filament_exact::{CardinalityBound, MapType};
    std::thread::Builder::new().stack_size(256 * 1024).spawn(|| {
        let map_node=|name: &str,child: &str| {
            let mut dependencies=["integer",child];
            dependencies.sort_unstable();
            let mut map=node(name,"composite_type","map",name,&dependencies,json!({"term":"aggregate","members":[
                {"term":"binding","name":"key","value":{"term":"reference","target":node_id("integer")}},
                {"term":"binding","name":"value","value":{"term":"reference","target":node_id(child)}}
            ]}));
            let id=structural_id("test/families",vec![json!("composite_type"),json!("map"),node_id("integer"),node_id(child)],0);
            map["node_id"]=id.clone(); map["semantic_type"]=id;
            map
        };
        let read_graph=|nodes| {
            let mut wire=package(nodes);
            crate::support::checked_package::index_fixture_node_ids(&mut wire);
            admitted(&wire)
        };
        let integer=|| node("integer","scalar_type","integer","integer",&[],json!({"term":"aggregate","members":[]}));
        let mut map=map_node("cycle_map","cycle_option");
        map["recursion_group"]=json!("generic-map-option-cycle");
        let mut option=option_node("cycle_option","cycle_map");
        option["recursion_group"]=json!("generic-map-option-cycle");
        option["dependencies"]=json!([map["node_id"]]);
        option["body"]["members"][0]["target"]=map["node_id"].clone();
        let cyclic=read_graph(vec![integer(),map,option]);
        assert!(cyclic.resolved_graph().nodes.iter().any(|node|node.semantic_form.as_ref()=="map"));
        let mut nodes=vec![integer(),node("boolean","scalar_type","boolean","boolean",&[],json!({"term":"aggregate","members":[]}))];
        let mut child="boolean".to_owned();
        let mut child_type=ValueType::Boolean;
        for depth in 0..512 {
            let option=format!("generic_option_{depth}");
            let map=format!("generic_map_{depth}");
            let bounds=format!("generic_bounds_{depth}");
            nodes.push(option_node(&option,&child));
            let map_node=map_node(&map,&option);
            let map_id=map_node["node_id"].clone();
            nodes.push(map_node);
            let mut bound_node=node(&bounds,"bounded_domain","collection_bounds",&map,&[&map],json!({"term":"aggregate","members":[
                {"term":"binding","name":"min","value":{"term":"literal","type":node_id("integer"),"value_kind":"integer","value":"0"}},
                {"term":"binding","name":"max","value":{"term":"literal","type":node_id("integer"),"value_kind":"integer","value":"3"}}
            ]}));
            bound_node["semantic_type"]=map_id.clone(); bound_node["dependencies"]=json!([map_id]);
            nodes.push(bound_node);
            child_type=filament_contract_model::exact_fixture::map(MapType::new(ValueType::Integer,filament_contract_model::exact_fixture::option(child_type),Some(CardinalityBound::new(0,3).unwrap())).unwrap());
            child=bounds;
        }
        nodes.push(option_node("generic_root",&child));
        let package=read_graph(nodes);
        let requested: CheckedNodeId=serde_json::from_value(node_id("generic_root")).unwrap();
        let bounds=filament_contract_model::exact_fixture::bounds();
        let storage=filament_contract_model::exact_fixture::storage();
        let identities = SelectedExactIdentities::empty();
        let projection=package.project_exact_type_bounded(&requested,&identities,&bounds,&storage).unwrap();
        assert_eq!(projection.value_type(),&filament_contract_model::exact_fixture::option(child_type));
        assert_eq!(projection.type_node(),&requested);
        assert_eq!(package.clone().project_exact_type_bounded(&requested,&identities,&bounds,&storage),Ok(projection));
    }).unwrap().join().expect("generic maps and options remain iterative under finite visit and storage bounds");
}
