// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Owner-wire admission and refusal cases built from this crate's public wire vocabulary.

use crate::support::checked_package::{
    boolean_key, bounds_body, canonical, evidence_for, evidence_with_document, integer_key,
    node_id, nominal_fixture_members, nominal_package, reassign_node_id, refresh_identity,
    refresh_identity_projection, resolve_operands, resolved_fixture_id, select_model, settle,
    v2_all_families, v2_nominal,
};
use filament_contract_model::{
    CheckedCollectionKind, CheckedMemberType, CheckedPackageEvidence, CheckedPackageReadLimits,
    CheckedPackageRefusalCause, CheckedPackageRefusalCode, CheckedPackageV2,
    CheckedPackageV2ReadResult, ExactTypeProjectionErrorCode, SelectedExactIdentities,
    SelectedSourceRecordMemberRow, SelectedSourceRecordRow, SelectedSourceTupleRow,
    SelectedTuplePositionRow,
};
use filament_exact::{
    EffectiveId, NodeKey, OriginalDeclarationKey, PathSegment, Presence, ValueType,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};

fn source_package_form(tag: &str, form: &str, name: &str) -> Value {
    let mut package = v2_nominal();
    let source = package["lock"]["sources"][0].clone();
    let owner = json!({
        "kind": "source", "authority": source["authority"], "identity": source["identity"],
    });
    let id = node_id(&format!("qualified:Example/{name}"));
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push({
            let mut node = json!({
                "node_id": id,
                "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": tag, "semantic_form": form,
                "semantic_type": id, "dependencies": [],
                "occurrences": [{"role": "declaration", "ordinal": 0}],
                "declaration": {"qualified_name": ["Example", name]},
                "owner": owner,
                "body": {"term": "aggregate", "members": []},
            });
            crate::support::checked_package::carry_check_mode(&mut node);
            node
        });
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(json!({
            "node_id": id, "role": "declaration", "ordinal": 0,
            "regions": [{"source": source, "start": 9, "end": 10}],
        }));
    refresh_identity(&mut package);
    package
}

fn source_package() -> Value {
    source_package_form("composite_type", "record", "Point")
}

fn source_record_with_members() -> Value {
    let mut package = source_package();
    for (name, form) in [(boolean_key(), "boolean"), (integer_key(), "integer")] {
        let id = node_id(&name);
        let nodes = package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes");
        nodes.insert(
            nodes.len() - 1,
            json!({
                "node_id": id, "schema_version": "filament.checked-semantic-graph/v2",
                "node_tag": "scalar_type", "semantic_form": form,
                "semantic_type": id, "dependencies": [],
                "occurrences": [{"role":"type","ordinal":0}],
                "body": {"term":"aggregate","members":[]},
            }),
        );
    }
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let boolean = nodes
        .iter()
        .find(|node| node["semantic_form"] == "boolean")
        .expect("boolean type")["node_id"]
        .clone();
    let integer = nodes
        .iter()
        .find(|node| node["semantic_form"] == "integer")
        .expect("integer type")["node_id"]
        .clone();
    let option = node_id("option-integer");
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    nodes.insert(
        nodes.len() - 1,
        json!({
            "node_id": option, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "composite_type", "semantic_form": "option",
            "semantic_type": option, "dependencies": [integer],
            "occurrences": [{"role":"type","ordinal":0}],
            "body": {"term":"aggregate","members":[{"term":"reference","target":integer}]},
        }),
    );
    let record = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap();
    record["body"] = json!({"term":"aggregate","members":[
        {"term":"binding","name":"active","value":{"term":"reference","target":boolean}},
        {"term":"binding","name":"count","value":{"term":"aggregate","members":[
            {"term":"binding","name":"optional","value":{"term":"reference","target":option}}
        ]}},
    ]});
    record["dependencies"] = json!([boolean, option]);
    settle(&mut package);
    package
}

/// Trace: FR-352-AC-18.
#[trace("FR-352-AC-18", "FR-358-AC-2")]
#[test]
fn selected_source_tuple_requires_complete_ordered_position_rows() {
    let mut wire = source_record_with_members();
    let tuple = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap();
    tuple["semantic_form"] = json!("tuple");
    let boolean = node_id(&boolean_key());
    let integer = node_id(&integer_key());
    tuple["dependencies"] = json!([boolean, integer]);
    tuple["body"] = json!({"term":"aggregate","members":[
        {"term":"reference","target":boolean},
        {"term":"reference","target":integer}
    ]});
    settle(&mut wire);
    let CheckedPackageV2ReadResult::Admitted(package) = read(&wire) else {
        panic!("source tuple fixture admits")
    };
    let structural_node = package
        .graph()
        .nodes()
        .last()
        .unwrap()
        .node_id()
        .into_owned();
    let source = &package.lock().sources[0];
    let key = NodeKey::new(
        "fsl-tuple-stage",
        vec![PathSegment::Text("Point".into())],
        0,
    )
    .unwrap();
    let row = SelectedSourceTupleRow {
        structural_node: structural_node.clone(),
        source_authority: source.authority.clone(),
        source_identity: source.identity.clone(),
        qualified_declaration: vec!["Example".into(), "Point".into()],
        type_handle: key.clone(),
        positions: vec![
            SelectedTuplePositionRow {
                ordinal: 0,
                type_node: Some(serde_json::from_value(boolean).unwrap()),
                // Opaque producer claims are retained, not rederived from IR.
                value_type: Some(ValueType::Uuid),
                member_type: None,
                collections: Vec::new(),
            },
            SelectedTuplePositionRow {
                ordinal: 1,
                type_node: Some(serde_json::from_value(integer).unwrap()),
                value_type: Some(ValueType::Integer),
                member_type: None,
                collections: Vec::new(),
            },
        ],
    };
    let (budgeted, _) =
        crate::native_join_budget::assert_exact_join(&structural_node, |budget, cursor| {
            SelectedExactIdentities::empty().with_source_tuple_rows(
                &package,
                [row.clone()],
                budget,
                cursor,
            )
        });
    let identities = SelectedExactIdentities::empty()
        .with_source_tuple_rows(
            &package,
            [row.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .unwrap();
    assert_eq!(identities, budgeted);
    let join_exact = (0..=100)
        .find(|&limit| {
            SelectedExactIdentities::empty()
                .with_source_tuple_rows(
                    &package,
                    [row.clone()],
                    &mut filament_contract_model::NativeJoinBudget::new(limit, u64::MAX),
                    &mut filament_contract_model::test_support::read_account_with_work(limit)
                        .cursor(),
                )
                .is_ok()
        })
        .unwrap();
    assert!(join_exact > 0);
    assert_eq!(
        SelectedExactIdentities::empty()
            .with_source_tuple_rows(
                &package,
                [row.clone()],
                &mut filament_contract_model::NativeJoinBudget::new(join_exact - 1, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(join_exact - 1)
                    .cursor()
            )
            .unwrap_err()
            .code,
        ExactTypeProjectionErrorCode::ExhaustedWork
    );
    assert_eq!(identities.source_tuple_rows().next(), Some(&row));
    let projected = package
        .project_exact_type(
            &structural_node,
            &identities,
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .unwrap();
    assert_eq!(projected.value_type(), &ValueType::Composite(key));
    assert_eq!(projected.source_tuple_view(), Some(&row));
    assert_eq!(
        projected.source_tuple_view().unwrap().positions[0].value_type,
        Some(ValueType::Uuid)
    );
    let exact = projected.work();
    assert_eq!(
        package
            .project_exact_type(
                &structural_node,
                &identities,
                &mut filament_contract_model::NativeJoinBudget::new(exact, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(exact).cursor()
            )
            .unwrap(),
        projected
    );
    assert_eq!(
        package
            .project_exact_type(
                &structural_node,
                &identities,
                &mut filament_contract_model::NativeJoinBudget::new(exact - 1, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(exact - 1)
                    .cursor()
            )
            .unwrap_err()
            .code,
        ExactTypeProjectionErrorCode::ExhaustedWork
    );
    assert_eq!(
        package
            .clone()
            .project_exact_type(
                &structural_node,
                &identities,
                &mut filament_contract_model::NativeJoinBudget::new(exact, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(exact).cursor()
            )
            .unwrap(),
        projected
    );
    assert_eq!(
        package
            .project_exact_type(
                &structural_node,
                &SelectedExactIdentities::empty(),
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor()
            )
            .unwrap_err()
            .code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    let mut changed = row.clone();
    changed.positions[1].type_node = changed.positions[0].type_node.clone();
    assert_eq!(
        SelectedExactIdentities::empty()
            .with_source_tuple_rows(
                &package,
                [changed],
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor()
            )
            .unwrap_err()
            .code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    let mut reordered = row.clone();
    reordered.positions.swap(0, 1);
    assert_eq!(
        SelectedExactIdentities::empty()
            .with_source_tuple_rows(
                &package,
                [reordered],
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor()
            )
            .unwrap_err()
            .code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    let mut incomplete = row.clone();
    incomplete.positions.pop();
    assert_eq!(
        SelectedExactIdentities::empty()
            .with_source_tuple_rows(
                &package,
                [incomplete],
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor()
            )
            .unwrap_err()
            .code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    for changed in [
        SelectedSourceTupleRow {
            source_identity: "foreign".into(),
            ..row.clone()
        },
        SelectedSourceTupleRow {
            qualified_declaration: vec!["Other".into(), "Point".into()],
            ..row.clone()
        },
        SelectedSourceTupleRow {
            structural_node: row.positions[0].type_node.clone().unwrap(),
            ..row.clone()
        },
    ] {
        assert_eq!(
            SelectedExactIdentities::empty()
                .with_source_tuple_rows(
                    &package,
                    [changed],
                    &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                    &mut filament_contract_model::test_support::read_account_with_work(100)
                        .cursor()
                )
                .unwrap_err()
                .code,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness
        );
    }
    let mut foreign = row.clone();
    foreign.structural_node.package = "other-package".into();
    let foreign_id = foreign.structural_node.clone();
    let refusal = SelectedExactIdentities::empty()
        .with_source_tuple_rows(
            &package,
            [foreign],
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .unwrap_err();
    assert_eq!(refusal.code, ExactTypeProjectionErrorCode::ForeignNode);
    assert_eq!(refusal.requested.as_deref(), Some(&foreign_id));
    assert_eq!(refusal.at.as_deref(), Some(&foreign_id));
    assert_eq!(
        SelectedExactIdentities::empty()
            .with_source_tuple_rows(
                &package,
                [row.clone(), row],
                &mut filament_contract_model::NativeJoinBudget::new(200, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(200).cursor()
            )
            .unwrap_err()
            .code,
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness
    );
}

/// Trace: FR-357-AC-10, TC-048.
#[trace("TC-048", "FR-357-AC-10", "FR-358-AC-2", "FR-358-AC-3")]
#[test]
fn selected_source_record_requires_complete_ordered_producer_rows() {
    let wire = source_record_with_members();
    let CheckedPackageV2ReadResult::Admitted(package) = read(&wire) else {
        panic!("source record fixture admits")
    };
    let record = package
        .graph()
        .nodes()
        .last()
        .expect("record")
        .node_id()
        .into_owned();
    assert!(package
        .graph()
        .nodes()
        .any(|node| node.semantic_form().as_ref() == "enum"));
    let source = &package.lock().sources[0];
    let key = NodeKey::new(
        "fsl-record-stage",
        vec![PathSegment::Text("Point".into())],
        0,
    )
    .expect("producer key");
    let members = [
        ("active", "boolean", ValueType::Boolean),
        ("count", "option", ValueType::Integer),
    ]
    .into_iter()
    .map(|(name, form, value_type)| {
        let type_node = package
            .graph()
            .nodes()
            .find(|node| node.semantic_form().as_ref() == form)
            .map(|node| node.to_owned_wire())
            .expect("field type")
            .node_id
            .clone();
        SelectedSourceRecordMemberRow {
            original_member_identity: name.into(),
            admitted_name: name.into(),
            presence: if name == "count" {
                Presence::Optional
            } else {
                Presence::Required
            },
            type_node: Some(type_node),
            value_type: Some(value_type),
            member_type: None,
            collections: Vec::new(),
        }
    })
    .collect();
    let row = SelectedSourceRecordRow {
        structural_node: record.clone(),
        source_authority: source.authority.clone(),
        source_identity: source.identity.clone(),
        qualified_declaration: vec!["Example".into(), "Point".into()],
        record_key: key.clone(),
        members,
    };
    let (budgeted, base_charge) =
        crate::native_join_budget::assert_exact_join(&record, |budget, cursor| {
            SelectedExactIdentities::empty().with_source_record_rows(
                &package,
                [row.clone()],
                budget,
                cursor,
            )
        });
    let mut dynamic = row.clone();
    dynamic.members[1].value_type = Some(ValueType::Reference(EffectiveId::new(
        None,
        OriginalDeclarationKey::new("p".repeat(64), "n".repeat(64)),
    )));
    let mut dynamic_budget = filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut dynamic_budget_account =
        filament_contract_model::test_support::read_account_with_work(dynamic_budget.work_limit());
    let retained_dynamic = SelectedExactIdentities::empty()
        .with_source_record_rows(
            &package,
            [dynamic.clone()],
            &mut dynamic_budget,
            &mut dynamic_budget_account.cursor(),
        )
        .expect("opaque dynamic Exact type remains a producer claim");
    assert_eq!(retained_dynamic.source_record_rows().next(), Some(&dynamic));
    assert!(dynamic_budget.consumed().storage >= base_charge.storage + 128);
    assert!(
        crate::native_join_budget::projection_charge(&dynamic_budget, &mut dynamic_budget_account)
            .work
            > base_charge.work
    );
    let identities = SelectedExactIdentities::empty()
        .with_source_record_rows(
            &package,
            [row.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .expect("complete source row");
    assert_eq!(identities, budgeted);
    let join_exact = (0..=100)
        .find(|&limit| {
            SelectedExactIdentities::empty()
                .with_source_record_rows(
                    &package,
                    [row.clone()],
                    &mut filament_contract_model::NativeJoinBudget::new(limit, u64::MAX),
                    &mut filament_contract_model::test_support::read_account_with_work(limit)
                        .cursor(),
                )
                .is_ok()
        })
        .expect("bounded join succeeds");
    assert!(join_exact > 0);
    assert!(SelectedExactIdentities::empty()
        .with_source_record_rows(
            &package,
            [row.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(join_exact - 1, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(join_exact - 1)
                .cursor()
        )
        .is_err_and(|error| error.code == ExactTypeProjectionErrorCode::ExhaustedWork));
    assert_eq!(identities.source_record_rows().next(), Some(&row));
    let projected = package
        .project_exact_type(
            &record,
            &identities,
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .expect("record Exact projection");
    assert_eq!(projected.value_type(), &ValueType::Composite(key));
    assert_eq!(projected.source_record_view(), Some(&row));
    assert_eq!(
        projected.source_record_view().unwrap().members[1].presence,
        Presence::Optional
    );
    assert!(projected.record_view().is_none());
    let exact = projected.work();
    assert_eq!(
        package
            .project_exact_type(
                &record,
                &identities,
                &mut filament_contract_model::NativeJoinBudget::new(exact, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(exact).cursor()
            )
            .unwrap(),
        projected
    );
    let denied = package
        .project_exact_type(
            &record,
            &identities,
            &mut filament_contract_model::NativeJoinBudget::new(exact - 1, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(exact - 1).cursor(),
        )
        .unwrap_err();
    assert_eq!(denied.code, ExactTypeProjectionErrorCode::ExhaustedWork);
    assert!(denied.work < exact);
    assert_eq!(denied.at, None);
    assert_eq!(
        denied.denied.unwrap().kind,
        filament_contract_model::NativeJoinChargeKind::Work
    );
    let cloned = package.clone();
    assert_eq!(
        cloned
            .project_exact_type(
                &record,
                &identities,
                &mut filament_contract_model::NativeJoinBudget::new(exact, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(exact).cursor()
            )
            .unwrap(),
        projected
    );
    assert_eq!(
        cloned
            .project_exact_type(
                &record,
                &identities,
                &mut filament_contract_model::NativeJoinBudget::new(exact - 1, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(exact - 1)
                    .cursor()
            )
            .unwrap_err(),
        denied
    );
    let mut opaque = row.clone();
    opaque.members[0].value_type = Some(ValueType::String);
    let opaque_identities = SelectedExactIdentities::empty()
        .with_source_record_rows(
            &package,
            [opaque.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .expect("opaque producer type remains a producer claim");
    let opaque_projection = package
        .project_exact_type(
            &record,
            &opaque_identities,
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .expect("structural join does not invent a different Exact field type");
    assert_eq!(
        opaque_projection.source_record_view().unwrap().members[0].value_type,
        Some(ValueType::String)
    );
    assert_ne!(
        opaque_projection.source_record_view().unwrap().members[0].value_type,
        Some(ValueType::Boolean)
    );
    let absent = package
        .project_exact_type(
            &record,
            &SelectedExactIdentities::empty(),
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        absent.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );

    let variants = [
        {
            let mut r = row.clone();
            r.members.swap(0, 1);
            r
        },
        {
            let mut r = row.clone();
            r.members.pop();
            r
        },
        {
            let mut r = row.clone();
            r.members[0].admitted_name = "renamed".into();
            r
        },
        {
            let mut r = row.clone();
            r.members[0].type_node = Some(record.clone());
            r
        },
        {
            let mut r = row.clone();
            r.members[1].presence = Presence::Required;
            r
        },
        {
            let mut r = row.clone();
            r.members[1].original_member_identity = r.members[0].original_member_identity.clone();
            r
        },
        {
            let mut r = row.clone();
            r.source_identity = "foreign-source".into();
            r
        },
    ];
    for variant in variants {
        let refusal = SelectedExactIdentities::empty()
            .with_source_record_rows(
                &package,
                [variant],
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
            )
            .unwrap_err();
        assert_eq!(
            refusal.code,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness
        );
        assert_eq!(refusal.at.as_deref(), Some(&record));
    }
    let duplicate = SelectedExactIdentities::empty()
        .with_source_record_rows(
            &package,
            [row.clone(), row.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(200, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(200).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        duplicate.code,
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness
    );
    let mut foreign = row;
    foreign.structural_node.package = "other-package".into();
    assert_eq!(
        SelectedExactIdentities::empty()
            .with_source_record_rows(
                &package,
                [foreign],
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor()
            )
            .unwrap_err()
            .code,
        ExactTypeProjectionErrorCode::ForeignNode
    );
}

fn read(package: &Value) -> CheckedPackageV2ReadResult {
    crate::read_and_account(
        &canonical(package),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(package),
    )
}

fn model_document() -> Value {
    json!({
        "contractVersion": "2.0.0",
        "package": {"identity": "acme/owners", "version": "1.0.0"},
        "constructs": [{
            "kind": {"module": "acme/owners", "name": "entity"},
            "construct": {"meaning": "filament.meaning.model.object-type/v1"},
        }, {
            "kind": {"module": "acme/owners", "name": "population"},
            "construct": {"meaning": "filament.meaning.model.population/v1"},
        }],
        "types": [{
            "identity": "ix://acme/owners/Point", "displayName": "Point",
            "kind": {"module": "acme/owners", "name": "entity"},
            "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
            "supertypes": [], "fields": [], "operations": [],
        }],
    })
}

fn model_package() -> (Value, Value) {
    let document = model_document();
    let owner = json!({
        "kind": "model", "identity": "acme/owners", "node": "ix://acme/owners/Point",
    });
    let id = json!({
        "package": "acme/owners",
        "path": ["model", "object_type", "ix://acme/owners/Point"],
        "ordinal": 0,
    });
    let mut package = v2_nominal();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "node_id": id, "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": "model", "semantic_form": "object_type",
            "semantic_type": id, "dependencies": [],
            "occurrences": [{"role": "type", "ordinal": 0}],
            "owner": owner, "body": {"term": "aggregate", "members": []},
        }));
    let source = package["lock"]["sources"][0].clone();
    package["source_map"]
        .as_array_mut()
        .expect("map")
        .push(json!({
            "node_id": id, "role": "type", "ordinal": 0,
            "regions": [{"source": source, "start": 10, "end": 11}],
        }));
    select_model(&mut package, "acme/owners");
    refresh_identity(&mut package);
    keep_model_declaration_last(&mut package);
    (package, document)
}

/// The pointer of the selected `model_root` owner, where the reader locates a
/// fault of the selected document.
fn root_owner(package: &Value) -> String {
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["semantic_form"] == "model_root")
        .expect("selected model root");
    format!("/semantic_graph/nodes/{position}/owner")
}

fn keep_model_declaration_last(package: &mut Value) {
    let nodes = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let root = nodes
        .iter()
        .position(|node| node["semantic_form"] == "model_root")
        .expect("selected model root");
    let id = nodes[root]["node_id"].clone();
    let root_node = nodes.remove(root);
    nodes.insert(nodes.len().saturating_sub(1), root_node);
    let source_map = package["source_map"].as_array_mut().expect("source map");
    let root = source_map
        .iter()
        .position(|entry| entry["node_id"] == id)
        .expect("root source entry");
    let root_entry = source_map.remove(root);
    source_map.insert(source_map.len().saturating_sub(1), root_entry);
    refresh_identity_projection(package);
}

fn read_with_model(package: &Value, document: &Value) -> CheckedPackageV2ReadResult {
    read_with_selected_model(package, "acme/owners", document)
}

fn read_with_selected_model(
    package: &Value,
    identity: &str,
    document: &Value,
) -> CheckedPackageV2ReadResult {
    let evidence = evidence_with_document(package, identity, document);
    let mut package = package.clone();
    crate::support::checked_package::align_model_declarations(&mut package);
    crate::read_and_account(
        &canonical(&package),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    )
}

fn retarget_fspec_application_argument(package: &mut Value, operation: &str, target: &Value) {
    // The published package holds the wire; this edit works on index segments.
    crate::support::checked_package::resolve_operands(package);
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("FSpec nodes");
    let application = nodes
        .iter()
        .position(|node| node["body"]["operation"]["identity"] == operation)
        .unwrap_or_else(|| panic!("published operation {operation}"));
    let old_target = &nodes[application]["body"]["arguments"][0]["target"];
    let old_position = nodes
        .iter()
        .position(|node| node["node_id"] == *old_target)
        .expect("original FSpec operand");
    let target_position = nodes
        .iter()
        .position(|node| node["node_id"] == *target)
        .expect("replacement population node");
    let stale = nodes[application]["node_id"].clone();
    let mut fresh = stale.clone();
    let mut replaced = 0;
    for segment in fresh["path"].as_array_mut().expect("application path") {
        if *segment == json!({"node": old_position}) {
            *segment = json!({"node": target_position});
            replaced += 1;
        }
    }
    assert_eq!(replaced, 1, "published application operand path");
    package["semantic_graph"]["nodes"][application]["body"]["arguments"][0]["target"] =
        target.clone();
    reassign_node_id(package, &stale, &fresh);
}

fn unit_field_document(type_ref: &str) -> (Value, Value) {
    let (mut package, mut document) = model_package();
    document["types"][0]["fields"] = json!([{
        "identity": "ix://acme/owners/Point/duration", "name": "duration",
        "typeRef": type_ref, "presence": "required", "nullable": false,
        "defaultKind": "none",
        "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true},
    }]);
    refresh_identity(&mut package);
    keep_model_declaration_last(&mut package);
    (package, document)
}

#[trace("TC-230", "FR-038-AC-300")]
#[test]
fn tc_230_selected_model_field_resolves_checked_unit_type_ref() {
    let (package, document) = unit_field_document("ix://filament/unit/Example/Metre");
    let CheckedPackageV2ReadResult::Admitted(admitted) = read_with_model(&package, &document)
    else {
        panic!("selected checked unit must admit");
    };
    let nodes = package["semantic_graph"]["nodes"].as_array().unwrap();
    let unit: filament_contract_model::CheckedNodeId = serde_json::from_value(
        nodes
            .iter()
            .find(|node| node["semantic_form"] == "unit")
            .unwrap()["node_id"]
            .clone(),
    )
    .unwrap();
    let model: filament_contract_model::CheckedNodeId = serde_json::from_value(
        nodes
            .iter()
            .find(|node| node["semantic_form"] == "object_type")
            .unwrap()["node_id"]
            .clone(),
    )
    .unwrap();
    let fields = admitted.model_object_fields(&model).expect("model fields");
    assert_eq!(
        fields
            .field("duration")
            .and_then(|field| field.member_type()),
        Some(&CheckedMemberType::Quantity(unit)),
    );
}

#[trace("TC-230", "FR-038-AC-300")]
#[test]
fn tc_230_selected_model_field_refuses_unknown_unit_type_ref() {
    let (package, document) = unit_field_document("ix://filament/unit/Example/ghost");
    let CheckedPackageV2ReadResult::Refused(refusal) = read_with_model(&package, &document) else {
        panic!("unknown unit must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(refusal.cause, Some(CheckedPackageRefusalCause::MissingName));
    assert_eq!(
        refusal.loci[0]
            .path
            .as_ref()
            .map(ToString::to_string)
            .as_deref(),
        Some(root_owner(&package).as_str()),
    );
    assert!(refusal.locus.is_none());
}

#[trace("TC-230", "FR-038-AC-300")]
#[test]
fn tc_230_checked_unit_field_obeys_collection_multiplicity() {
    let (mut package, mut document) = unit_field_document("ix://filament/unit/Example/Metre");
    document["types"][0]["fields"][0]["multiplicity"] =
        json!({"lower": 0, "ordered": false, "unique": true});
    refresh_identity(&mut package);
    let CheckedPackageV2ReadResult::Admitted(admitted) = read_with_model(&package, &document)
    else {
        panic!("unit collection must admit");
    };
    let nodes = package["semantic_graph"]["nodes"].as_array().unwrap();
    let id = |form| {
        serde_json::from_value::<filament_contract_model::CheckedNodeId>(
            nodes
                .iter()
                .find(|node| node["semantic_form"] == form)
                .unwrap()["node_id"]
                .clone(),
        )
        .unwrap()
    };
    let fields = admitted
        .model_object_fields(&id("object_type"))
        .expect("model fields");
    assert_eq!(
        fields
            .field("duration")
            .and_then(|field| field.member_type()),
        Some(&CheckedMemberType::Collection {
            kind: CheckedCollectionKind::Set,
            element: Box::new(CheckedMemberType::Quantity(id("unit"))),
            bounds: None,
        }),
    );
}

#[trace("TC-230", "FR-038-AC-300")]
#[test]
fn tc_230_checked_unit_field_obeys_optional_presence() {
    let (mut package, mut document) = unit_field_document("ix://filament/unit/Example/Metre");
    document["types"][0]["fields"][0]["presence"] = json!("optional");
    refresh_identity(&mut package);
    let CheckedPackageV2ReadResult::Admitted(admitted) = read_with_model(&package, &document)
    else {
        panic!("optional unit field must admit");
    };
    let nodes = package["semantic_graph"]["nodes"].as_array().unwrap();
    let id = |form| {
        serde_json::from_value::<filament_contract_model::CheckedNodeId>(
            nodes
                .iter()
                .find(|node| node["semantic_form"] == form)
                .unwrap()["node_id"]
                .clone(),
        )
        .unwrap()
    };
    let fields = admitted
        .model_object_fields(&id("object_type"))
        .expect("model fields");
    assert_eq!(
        fields
            .field("duration")
            .and_then(|field| field.member_type()),
        Some(&CheckedMemberType::Option(Box::new(
            CheckedMemberType::Quantity(id("unit")),
        ))),
    );
}

#[trace("TC-230", "FR-038-AC-300")]
#[test]
fn tc_230_selected_model_operation_parameter_and_result_resolve_checked_unit() {
    let (mut package, mut document) = model_package();
    let slot = json!({
        "typeRef": "ix://filament/unit/Example/Metre",
        "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true},
    });
    document["types"][0]["operations"] = json!([{
        "identity": "ix://acme/owners/Point/advance", "name": "advance",
        "params": [{"presence":"required", "typeRef":slot["typeRef"], "multiplicity":slot["multiplicity"]}], "returns": slot,
    }]);
    refresh_identity(&mut package);
    assert!(matches!(
        read_with_model(&package, &document),
        CheckedPackageV2ReadResult::Admitted(_),
    ));
}

fn declared_population_package_for(population: &str) -> (Value, Value) {
    declared_population_package_for_owner(population, "acme/owners")
}

fn raw_population_record(identity: &str, module: &str, member: &str) -> Value {
    json!({
        "identity": identity,
        "displayName": identity.rsplit('/').next().expect("population name"),
        "kind": {"module": module, "name": "population"},
        "members": [member],
        "extent": "closed",
        "origin": {"source": {
            "path": "spec/populations.md",
            "sourceIdentity": format!("ix://{module}/spec"),
            "startColumn": 1,
            "startLine": 1,
        }},
    })
}

fn declared_population_package_for_owner(population: &str, owner_identity: &str) -> (Value, Value) {
    let (mut package, mut document) = model_package();
    document["populations"] = json!([raw_population_record(
        population,
        "acme/owners",
        "ix://acme/owners/Point",
    )]);

    let node = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .last_mut()
        .expect("declaration node");
    node["node_tag"] = json!("relation");
    node["semantic_form"] = json!("population");
    node["owner"]["identity"] = json!(owner_identity);
    node["owner"]["node"] = json!(population);
    let id = node_id(&format!("relation/population/{population}"));
    node["node_id"] = id.clone();
    node["semantic_type"] = id.clone();
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .last_mut()
        .expect("population occurrence")["node_id"] = id;
    refresh_identity(&mut package);
    keep_model_declaration_last(&mut package);
    (package, document)
}

fn declared_population_package() -> (Value, Value) {
    declared_population_package_for("ix://acme/owners/counters")
}

#[trace("TC-229", "FR-038-AC-303", "FR-038-AC-304")]
#[test]
fn tc_229_raw_population_record_joins_by_identity() {
    let (mut package, mut document) = declared_population_package();
    document["populations"] = json!([{
        "identity": "ix://acme/owners/counters",
        "displayName": "counters",
        "kind": {"module": "acme/owners", "name": "population"},
        "members": ["ix://acme/owners/Point"],
        "extent": "closed",
        "origin": {"generated": {
            "generatorIdentity": "ix://acme/owners/spec",
            "generatorVersion": "1.0.0",
            "inputIdentities": ["ix://acme/owners/counters"],
        }},
    }]);
    refresh_identity(&mut package);

    assert!(matches!(
        read_with_model(&package, &document),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

#[trace("TC-229", "FR-038-AC-303", "FR-038-AC-304")]
#[test]
fn tc_229_population_node_without_identity_refuses_at_selection() {
    let (mut package, mut document) = declared_population_package();
    document["populations"] = json!([{"node": "ix://acme/owners/counters"}]);
    refresh_identity(&mut package);

    let CheckedPackageV2ReadResult::Refused(refusal) = read_with_model(&package, &document) else {
        panic!("a raw population without identity must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.clone().expect("path").as_str(),
        root_owner(&package)
    );
}

#[trace("TC-229", "FR-038-AC-304")]
#[test]
fn tc_229_population_with_node_member_refuses_at_selection() {
    let (mut package, mut document) = declared_population_package();
    document["populations"][0]["node"] = document["populations"][0]["identity"].clone();
    refresh_identity(&mut package);

    let CheckedPackageV2ReadResult::Refused(refusal) = read_with_model(&package, &document) else {
        panic!("a raw population must not carry a node member");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refusal.loci[0].path.clone().expect("path").as_str(),
        root_owner(&package)
    );
}

#[trace("TC-229", "FR-038-AC-304")]
#[test]
fn tc_229_population_with_unresolved_construct_refuses() {
    let (mut package, mut document) = declared_population_package();
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .retain(|entry| entry["kind"]["name"] != "population");
    refresh_identity(&mut package);

    let CheckedPackageV2ReadResult::Refused(refusal) = read_with_model(&package, &document) else {
        panic!("a population with an unresolved construct must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
}

#[trace("TC-229", "FR-038-AC-304")]
#[test]
fn tc_229_population_kind_with_wrong_meaning_refuses() {
    let (mut package, mut document) = declared_population_package();
    document["populations"][0]["kind"]["name"] = json!("entity");
    refresh_identity(&mut package);

    let CheckedPackageV2ReadResult::Refused(refusal) = read_with_model(&package, &document) else {
        panic!("a population kind with object-type meaning must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
}

#[trace("TC-229", "FR-038-AC-303", "FR-038-AC-304")]
#[test]
fn tc_229_selected_declared_population_reference_admits() {
    let (package, document) = declared_population_package();
    assert!(matches!(
        read_with_model(&package, &document),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

#[trace("TC-229", "FR-038-AC-303", "FR-038-AC-304")]
#[test]
fn tc_229_distinct_population_declarations_have_distinct_keys() {
    let (counters, counters_document) = declared_population_package();
    let (archive, archive_document) = declared_population_package_for("ix://acme/owners/archive");
    assert_ne!(
        counters["semantic_graph"]["nodes"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["node_id"],
        archive["semantic_graph"]["nodes"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["node_id"]
    );
    for (package, document) in [
        (&counters, &counters_document),
        (&archive, &archive_document),
    ] {
        assert!(matches!(
            read_with_model(package, document),
            CheckedPackageV2ReadResult::Admitted(_)
        ));
    }
}

#[trace("TC-229", "FR-038-AC-303", "FR-038-AC-304")]
#[test]
fn tc_229_population_owner_identity_is_joined_independently_of_node() {
    let (base, _) = declared_population_package();
    let (foreign_owner, document) =
        declared_population_package_for_owner("ix://acme/owners/counters", "acme/elsewhere");
    let base_node = base["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    let changed_node = foreign_owner["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(changed_node["owner"]["node"], base_node["owner"]["node"]);
    assert_ne!(changed_node["node_id"], base_node["node_id"]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read_with_model(&foreign_owner, &document)
    else {
        panic!("unselected owner identity must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MissingSelection)
    );
    assert_eq!(
        refusal.loci[0].path.clone().expect("path").as_str(),
        format!(
            "/semantic_graph/nodes/{}/node_id",
            foreign_owner["semantic_graph"]["nodes"]
                .as_array()
                .unwrap()
                .len()
                - 1
        )
    );
}

#[trace("TC-229", "FR-038-AC-303", "FR-038-AC-304")]
#[test]
fn tc_229_population_reference_requires_owner_and_selected_population() {
    let (base, document) = declared_population_package();
    let position = base["semantic_graph"]["nodes"].as_array().unwrap().len() - 1;
    let mut ownerless = base.clone();
    ownerless["semantic_graph"]["nodes"][position]
        .as_object_mut()
        .unwrap()
        .remove("owner");
    refresh_identity(&mut ownerless);
    let CheckedPackageV2ReadResult::Refused(refusal) = read_with_model(&ownerless, &document)
    else {
        panic!("ownerless population reference must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);

    let mut wrong_shape = base.clone();
    wrong_shape["semantic_graph"]["nodes"][position]["body"] = json!({
        "term":"aggregate","members":[{"term":"binding","name":"max",
            "value":{"term":"literal","type":base["semantic_graph"]["nodes"][0]["node_id"],
                "value_kind":"integer","value":"2"}}]
    });
    refresh_identity(&mut wrong_shape);
    let CheckedPackageV2ReadResult::Refused(refusal) = read_with_model(&wrong_shape, &document)
    else {
        panic!("population reference with a maximum in its body must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidDerivedShape)
    );

    let mut wrong_dependencies = base.clone();
    wrong_dependencies["semantic_graph"]["nodes"][position]["dependencies"] =
        json!([base["semantic_graph"]["nodes"][0]["node_id"]]);
    refresh_identity(&mut wrong_dependencies);
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with_model(&wrong_dependencies, &document)
    else {
        panic!("population reference with a dependency must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidDerivedShape)
    );

    for (name, node_tag, form, declared) in [
        (
            "missing population",
            "relation",
            "population",
            "ix://acme/owners/missing",
        ),
        (
            "object claimed as population",
            "relation",
            "population",
            "ix://acme/owners/Point",
        ),
        (
            "population claimed as object",
            "model",
            "object_type",
            "ix://acme/owners/counters",
        ),
        (
            "population claimed as relationship",
            "relation",
            "relationship",
            "ix://acme/owners/counters",
        ),
    ] {
        let mut changed = base.clone();
        let node = &mut changed["semantic_graph"]["nodes"][position];
        node["node_tag"] = json!(node_tag);
        node["semantic_form"] = json!(form);
        node["owner"]["node"] = json!(declared);
        refresh_identity(&mut changed);
        let CheckedPackageV2ReadResult::Refused(refusal) = read_with_model(&changed, &document)
        else {
            panic!("{name} must refuse");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::MissingDeclaration,
            "{name}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MissingSelection),
            "{name}"
        );
        assert_eq!(
            refusal.loci[0].path.clone().expect("path").as_str(),
            format!("/semantic_graph/nodes/{position}/node_id"),
            "{name}"
        );
    }
}

#[trace("TC-229", "FR-038-AC-305")]
#[test]
fn tc_229_declared_population_is_query_operand() {
    let mut shared_population = None;
    let mut unbounded_application = None;
    for (lookup, bounded) in [(false, false), (false, true), (true, false)] {
        let (mut package, document) = declared_population_package();
        let population = package["semantic_graph"]["nodes"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["node_id"]
            .clone();
        let (object_package, _) = model_package();
        let object_node = object_package["semantic_graph"]["nodes"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(object_node);
        let point = package["semantic_graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["semantic_form"] == "object_type")
            .unwrap()["node_id"]
            .clone();
        let reference_body = json!({"term":"aggregate","members":[
        {"term":"reference","target":point.clone()}]});
        let reference = "query/type/reference".to_owned();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "node_id":node_id(&reference), "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"composite_type", "semantic_form":"reference",
                "semantic_type":node_id(&reference), "dependencies":[],
                "occurrences":[{"role":"type","ordinal":0}], "body":reference_body
            }));
        let set_body = json!({"term":"aggregate","members":[
        {"term":"reference","target":node_id(&reference)}]});
        let set = "query/type/set".to_owned();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "node_id":node_id(&set), "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"composite_type", "semantic_form":"set",
                "semantic_type":node_id(&set), "dependencies":[],
                "occurrences":[{"role":"type","ordinal":0}], "body":set_body
            }));
        let (result, mode, arguments) = if lookup {
            let option_body = json!({"term":"aggregate","members":[
            {"term":"reference","target":node_id(&reference)}]});
            let option = "query/type/option".to_owned();
            package["semantic_graph"]["nodes"]
                .as_array_mut()
                .unwrap()
                .push(json!({
                    "node_id":node_id(&option), "schema_version":"filament.checked-semantic-graph/v2",
                    "node_tag":"composite_type", "semantic_form":"option",
                    "semantic_type":node_id(&option), "dependencies":[],
                    "occurrences":[{"role":"type","ordinal":0}], "body":option_body
                }));
            let identity_body = json!({"term":"reference","target":point.clone()});
            let identity = "query/expression/object".to_owned();
            package["semantic_graph"]["nodes"].as_array_mut().unwrap().push(json!({
            "node_id":node_id(&identity), "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"expression", "semantic_form":"reference",
            "semantic_type":node_id(&reference), "dependencies":[],
            "occurrences":[{"role":"expression","ordinal":0}], "body":identity_body
        }));
            (
                option,
                json!({"kind":"absence","value":"option"}),
                json!([{"term":"reference","target":population},
                {"term":"reference","target":node_id(&identity)}]),
            )
        } else {
            let result = if bounded {
                let integer = integer_key();
                if !package["semantic_graph"]["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|node| node["node_id"] == node_id(&integer))
                {
                    package["semantic_graph"]["nodes"].as_array_mut().unwrap().push(json!({
                            "node_id":node_id(&integer), "schema_version":"filament.checked-semantic-graph/v2",
                            "node_tag":"scalar_type", "semantic_form":"integer",
                            "semantic_type":node_id(&integer), "dependencies":[],
                            "occurrences":[{"role":"type","ordinal":0}],
                            "body":{"term":"aggregate","members":[]}
                        }));
                }
                let body = bounds_body("0", "2");
                let bounded_key = "query/bounds/collection".to_owned();
                package["semantic_graph"]["nodes"].as_array_mut().unwrap().push(json!({
                        "node_id":node_id(&bounded_key), "schema_version":"filament.checked-semantic-graph/v2",
                        "node_tag":"bounded_domain", "semantic_form":"collection_bounds",
                        "semantic_type":node_id(&set), "dependencies":[node_id(&set)],
                        "occurrences":[{"role":"type","ordinal":0}], "body":body
                    }));
                bounded_key
            } else {
                set
            };
            (
                result,
                Value::Null,
                json!([{"term":"reference","target":population}]),
            )
        };
        let body = json!({"term":"application","operator":"query",
        "operation":{"identity":if lookup {"filament.op.model.lookup"} else {"filament.op.model.all_instances"},
            "laws":[],"mode":mode,
            "member":{"kind":"type_argument","declaration":point},"leaves":[]},
        "result_type":node_id(&result),"arguments":arguments});
        let application = if lookup {
            "query/application/lookup"
        } else if bounded {
            "query/application/all_instances/bounded"
        } else {
            "query/application/all_instances"
        };
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "node_id":node_id(application), "schema_version":"filament.checked-semantic-graph/v2",
                "node_tag":"expression", "semantic_form":"query",
                "semantic_type":node_id(&result), "dependencies":[],
                "occurrences":[{"role":"expression","ordinal":0}], "body":body
            }));
        settle(&mut package);
        if let Some(shared) = &shared_population {
            assert_eq!(&population, shared, "one declaration keeps its node key");
        } else {
            shared_population = Some(population.clone());
        }
        let application_id = package["semantic_graph"]["nodes"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["node_id"]
            .clone();
        if bounded {
            assert_ne!(
                Some(&application_id),
                unbounded_application.as_ref(),
                "a unit maximum changes the application, not the population reference"
            );
        } else if !lookup {
            unbounded_application = Some(application_id);
        }
        assert!(
            matches!(
                read_with_model(&package, &document),
                CheckedPackageV2ReadResult::Admitted(_)
            ),
            "lookup={lookup}, bounded={bounded}: {:?}",
            read_with_model(&package, &document)
        );
    }
}

#[trace("TC-229", "FR-038-AC-305", "FR-038-AC-307")]
#[test]
fn tc_229_fspec_published_population_binding_fixture_admits() {
    let root = match std::env::var("FILAMENT_SPECIFICATION_DIR") {
        Ok(root) if !root.is_empty() => root,
        _ if std::env::var_os("FSPEC_CONFORMANCE").is_none() => return,
        _ => panic!("FILAMENT_SPECIFICATION_DIR is required for FSpec conformance"),
    };
    let proposal = std::path::Path::new(&root).join("proposals/checked-package-v2");
    let package: Value = serde_json::from_slice(
        &std::fs::read(proposal.join("fixtures/positive-operation-identities.json"))
            .expect("FSpec positive operation fixture"),
    )
    .expect("FSpec positive operation JSON");
    let document: Value = serde_json::from_slice(
        &std::fs::read(proposal.join("domain-package-acme-orders.json"))
            .expect("FSpec selected domain document"),
    )
    .expect("FSpec selected domain JSON");
    let result = read_with_selected_model(&package, "acme/orders", &document);
    assert!(
        matches!(&result, CheckedPackageV2ReadResult::Admitted(_)),
        "published population binding fixture: {result:?}"
    );
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let population = nodes
        .iter()
        .find(|node| {
            node["node_tag"] == "value"
                && node["semantic_form"] == "parameter"
                && node["body"]["members"][0]["value"]["value"] == "census"
        })
        .expect("published population binding");
    let population_id = &population["node_id"];
    for identity in [
        "filament.op.model.all_instances",
        "filament.op.model.lookup",
    ] {
        let application = nodes
            .iter()
            .find(|node| node["body"]["operation"]["identity"] == identity)
            .expect("published population query");
        assert_eq!(
            application["body"]["arguments"][0]["target"],
            *population_id
        );
        assert!(application["dependencies"]
            .as_array()
            .unwrap()
            .contains(population_id));
    }

    let mut missing = CheckedPackageEvidence::new();
    missing.support_feature(crate::support::checked_package::COMPLETE_VALUE_FEATURE);
    let CheckedPackageV2ReadResult::Refused(refusal) = crate::read_and_account(
        &canonical(&package),
        CheckedPackageReadLimits::bounded(),
        &missing,
    ) else {
        panic!("missing selected domain document must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingImport);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MissingSelection)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("{}/identity", root_owner(&package)))
    );

    let mut foreign = document.clone();
    foreign["package"]["identity"] = json!("acme/other");
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with_selected_model(&package, "acme/orders", &foreign)
    else {
        panic!("foreign domain document must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::WrongModelSelection)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("{}/identity", root_owner(&package)))
    );
}

pub(super) struct PopulationReferenceFixture {
    pub package: Value,
    pub document: Value,
    pub population: Value,
    pub operation: String,
}

/// The actual published population-case construction, shared with the
/// allocation registry; the conformance test retains its original oracles.
pub(super) fn population_reference_fixture(
    case: &Value,
    cases: &Value,
    mut package: Value,
    mut document: Value,
) -> PopulationReferenceFixture {
    let id = case["id"].as_str().expect("case id");
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": "acme/orders", "name": "population"},
            "construct": {"meaning": "filament.meaning.model.population/v1"},
        }));
    document["populations"] = cases["selected_document_populations"].clone();
    match case["document_populations"].as_str() {
        Some("node-only") => {
            document["populations"] = Value::Array(
                cases["selected_document_populations"]
                    .as_array()
                    .expect("FSpec selected populations")
                    .iter()
                    .map(|entry| json!({"node": entry["identity"]}))
                    .collect(),
            );
        }
        Some("with-node-member") => {
            document["populations"][0]["node"] = document["populations"][0]["identity"].clone();
        }
        Some("without-identity") => {
            document["populations"][0]
                .as_object_mut()
                .expect("FSpec population")
                .remove("identity");
        }
        None => {}
        Some(other) => panic!("unknown FSpec population document variant: {other}"),
    }
    let owner = case["owner_node"]
        .as_str()
        .map(|node| json!({"kind":"model","identity":"acme/orders","node":node}));
    let population = if let Some(owner) = &owner {
        json!({
            "package": owner["identity"],
            "path": ["relation", "population", owner["node"]],
            "ordinal": 0,
        })
    } else {
        let mut id = node_id(&format!("relation/population/{id}"));
        id["package"] = package["name"].clone();
        id
    };
    let mut population_node = json!({
        "node_id":population,"schema_version":"filament.checked-semantic-graph/v2",
        "node_tag":"relation","semantic_form":"population",
        "semantic_type":population,"dependencies":[],
        "occurrences":[{"role":"generated","ordinal":0}],
        "body":{"term":"aggregate","members":[]}
    });
    if let Some(owner) = owner {
        population_node["owner"] = owner;
    }
    // The published package holds the wire; the edits below add nodes by
    // index segment and the harness writes the rows back.
    resolve_operands(&mut package);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(population_node);
    let operation = format!(
        "filament.op.{}",
        case["operation"].as_str().expect("operation")
    );
    let application = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|node| node["body"]["operation"]["identity"] == operation)
        .unwrap_or_else(|| panic!("{id}: published operation {operation}"));
    if case["member_declaration"] == true {
        application["body"]["operation"]["member"]["declaration"] = population.clone();
    } else if case["member_population"] == true {
        application["body"]["operation"]["member"]["population"] = population.clone();
    } else {
        retarget_fspec_application_argument(&mut package, &operation, &population);
    }
    if let Some(also) = case["also"].as_str() {
        let also = format!("filament.op.{also}");
        retarget_fspec_application_argument(&mut package, &also, &population);
    }
    settle(&mut package);
    // Model-owned population IDs gain their package during projection.
    // Order dependencies by those final structural IDs.
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .clone();
    for node in package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("graph nodes")
    {
        node["dependencies"]
            .as_array_mut()
            .expect("node dependencies")
            .sort_by_cached_key(|dependency| resolved_fixture_id(dependency, &nodes));
    }
    refresh_identity(&mut package);
    let source = package["lock"]["sources"][0].clone();
    package["source_map"] = Value::Array(
        package["semantic_graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(position, node)| {
                json!({"node_id":node["node_id"],
                "role":node["occurrences"][0]["role"],
                "ordinal":node["occurrences"][0]["ordinal"],
                "regions":[{"source":source,"start":position,"end":position+1}]})
            })
            .collect(),
    );
    crate::support::checked_package::align_model_declarations(&mut package);
    PopulationReferenceFixture {
        package,
        document,
        population,
        operation,
    }
}

#[trace(
    "TC-229",
    "FR-038-AC-304",
    "FR-038-AC-305",
    "FR-038-AC-306",
    "FR-038-AC-307"
)]
#[test]
fn tc_229_fspec_population_reference_cases_match_reader() {
    let root = match std::env::var("FILAMENT_SPECIFICATION_DIR") {
        Ok(root) if !root.is_empty() => root,
        _ if std::env::var_os("FSPEC_CONFORMANCE").is_none() => return,
        _ => panic!("FILAMENT_SPECIFICATION_DIR is required for FSpec conformance"),
    };
    let proposal = std::path::Path::new(&root).join("proposals/checked-package-v2");
    let read = |name: &str| -> Value {
        serde_json::from_slice(&std::fs::read(proposal.join(name)).expect("FSpec fixture"))
            .expect("FSpec JSON")
    };
    let cases = read("fixtures/adverse.json");
    let rows = cases["population_reference_cases"]
        .as_array()
        .expect("population cases");
    assert_eq!(rows.len(), 15, "FSpec population case inventory");
    let mut admitted = std::collections::BTreeMap::new();
    for case in rows {
        let id = case["id"].as_str().expect("case id");
        assert_eq!(case["base"], "positive-operation-identities", "{id}");
        if case["operation"] == "published" {
            assert_eq!(id, "parameter-operand-admitted");
            continue;
        }
        let PopulationReferenceFixture {
            package,
            document,
            population,
            operation,
        } = population_reference_fixture(
            case,
            &cases,
            read("fixtures/positive-operation-identities.json"),
            read("domain-package-acme-orders.json"),
        );
        match read_with_selected_model(&package, "acme/orders", &document) {
            CheckedPackageV2ReadResult::Admitted(_) if case["outcome"] == "admitted" => {
                let nodes = package["semantic_graph"]["nodes"].as_array().unwrap();
                let application = nodes
                    .iter()
                    .find(|node| node["body"]["operation"]["identity"] == operation)
                    .unwrap();
                assert!(
                    application["dependencies"]
                        .as_array()
                        .unwrap()
                        .contains(&population),
                    "{id}"
                );
                if let Some(also) = case["also"].as_str() {
                    let also = format!("filament.op.{also}");
                    let second = nodes
                        .iter()
                        .find(|node| node["body"]["operation"]["identity"] == also)
                        .expect("second population query");
                    assert_eq!(second["body"]["arguments"][0]["target"], population, "{id}");
                    assert_eq!(
                        nodes
                            .iter()
                            .filter(|node| node["semantic_form"] == "population")
                            .count(),
                        1,
                        "{id}"
                    );
                }
                admitted.insert(
                    id.to_owned(),
                    (
                        population.clone(),
                        resolved_fixture_id(&application["node_id"], nodes),
                        canonical(&package),
                    ),
                );
            }
            CheckedPackageV2ReadResult::Refused(refusal) if case["outcome"] != "admitted" => {
                let expected_code = case["expected_code"].as_str().expect("expected code");
                assert_eq!(
                    serde_json::to_value(refusal.code).unwrap(),
                    json!(expected_code),
                    "{id}: {refusal:?}"
                );
                if let Some(cause) = case["expected_cause"].as_str() {
                    assert_eq!(
                        serde_json::to_value(refusal.cause).unwrap(),
                        json!(cause),
                        "{id}"
                    );
                }
                let nodes = package["semantic_graph"]["nodes"].as_array().unwrap();
                let locus = match id {
                    "population-entry-without-an-identity-refused"
                    | "population-entry-with-a-node-member-refused"
                    | "population-entry-lacking-only-an-identity-refused" => root_owner(&package),
                    "population-owned-by-an-object-type"
                    | "population-owned-by-an-undeclared-node"
                    | "population-without-an-owner" => {
                        let position = nodes
                            .iter()
                            .position(|node| node["node_id"] == population)
                            .unwrap_or_else(|| panic!("{id}: population node"));
                        let suffix = if id == "population-without-an-owner" {
                            ""
                        } else {
                            "/node_id"
                        };
                        format!("/semantic_graph/nodes/{position}{suffix}")
                    }
                    other => {
                        let position = nodes
                            .iter()
                            .position(|node| node["body"]["operation"]["identity"] == operation)
                            .unwrap_or_else(|| panic!("{other}: application"));
                        let suffix = match other {
                            "population-as-a-relationship-declaration" => {
                                "/body/operation/member/declaration"
                            }
                            "population-as-a-field-declaration"
                            | "population-as-a-collection-operand" => "/body/arguments/0",
                            "population-as-an-operation-declaration" => {
                                "/body/operation/member/name"
                            }
                            "population-as-a-reaches-population-link" => {
                                "/body/operation/member/population"
                            }
                            _ => panic!("{other}: unexpected refusal case"),
                        };
                        format!("/semantic_graph/nodes/{position}{suffix}")
                    }
                };
                assert_eq!(
                    refusal.loci[0].path.as_ref().map(|path| path.as_str()),
                    Some(locus.as_str()),
                    "{id}"
                );
            }
            outcome => panic!("{id}: unexpected {outcome:?}"),
        }
    }
    let counters = &admitted["counters-all-instances-admitted"];
    let archive = &admitted["archive-all-instances-admitted"];
    assert_ne!(counters.0, archive.0);
    assert_ne!(counters.1, archive.1);
    assert_ne!(counters.2, archive.2);
}

fn owned_clause(mut package: Value, _document: &Value, declared: &str, clause: &str) -> Value {
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    let literal_type = package["semantic_graph"]["nodes"][0]["node_id"].clone();
    let node = &mut package["semantic_graph"]["nodes"][position];
    node["node_tag"] = json!("function");
    node["semantic_form"] = json!("pure_function");
    node["check_mode"] = json!("linked");
    node["owner"]["node"] = json!(declared);
    let body = json!({"term": "aggregate", "members": [{
        "term": "binding", "name": "clause",
        "value": {"term": "literal", "type": literal_type,
                  "value_kind": "text", "value": clause},
    }]});
    node["body"] = body.clone();
    let id = node_id(&format!("function/pure_function/{declared}/{clause}"));
    node["node_id"] = id.clone();
    node["semantic_type"] = id.clone();
    package["source_map"]
        .as_array_mut()
        .expect("map")
        .last_mut()
        .expect("entry")["node_id"] = id;
    refresh_identity(&mut package);
    keep_model_declaration_last(&mut package);
    package
}

/// Trace: FR-068-AC-2, FSpec FR-322-AC-63
#[trace("TC-463")]
#[test]
fn selected_record_invariant_owner_joins_its_real_declaration() {
    let (base, mut document) = model_package();
    let address = "ix://acme/owners/Address";
    document["constructs"][0]["construct"]["meaning"] =
        json!("filament.meaning.model.record-value-type/v1");
    document["types"][0]["identity"] = json!(address);
    document["types"][0]["displayName"] = json!("Address");
    let package = owned_clause(base, &document, address, "invariant");
    assert!(
        matches!(
            read_with_model(&package, &document),
            CheckedPackageV2ReadResult::Admitted(_)
        ),
        "selected Address invariant must pass the owner join"
    );
}

fn event_clause_package() -> (Value, Value) {
    let (base, mut document) = model_package();
    let event = "ix://acme/owners/OrderPlaced";
    let occurrence = format!("{event}/occurred_at");
    document["constructs"][0]["construct"]["meaning"] =
        json!("filament.meaning.model.event-type/v1");
    document["types"][0]["identity"] = json!(event);
    document["types"][0]["displayName"] = json!("OrderPlaced");
    document["types"][0]["fields"] = json!([{
        "identity": occurrence, "name": "occurred_at", "typeRef": "ix://filament/native/Timestamp",
        "presence": "required", "nullable": false, "defaultKind": "none",
        "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true},
    }]);
    document["types"][0]["occurrenceField"] = json!(occurrence);
    let package = owned_clause(base, &document, event, "invariant");
    (package, document)
}

/// Trace: FR-038-AC-420, FSpec FR-322-AC-68.
#[trace("TC-048", "TC-281", "FR-038-AC-420")]
#[test]
fn selected_event_invariant_owner_joins_its_real_declaration() {
    let (package, document) = event_clause_package();
    let event = "ix://acme/owners/OrderPlaced";
    let result = read_with_model(&package, &document);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "selected event invariant must pass the owner join: {result:?}"
    );

    let mut wrong = package;
    let position = wrong["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_tag"] == "function" && node["owner"]["node"] == event)
        .expect("event-owned clause");
    wrong["semantic_graph"]["nodes"][position]["owner"]["node"] = json!("ix://acme/owners/Absent");
    refresh_identity(&mut wrong);
    let CheckedPackageV2ReadResult::Refused(refusal) = read_with_model(&wrong, &document) else {
        panic!("invariant owned by an absent event must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MissingSelection)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/node_id").as_str())
    );
}

#[trace("FR-379-AC-5")]
#[test]
fn selected_event_invalid_clause_languages_refuse_before_absent_or_empty_invariant_tables() {
    let (base, model) = event_clause_package();
    for empty in [false, true] {
        let mut package = base.clone();
        if empty {
            package["type_invariant_forms"] = json!([]);
        } else {
            package
                .as_object_mut()
                .unwrap()
                .remove("type_invariant_forms");
        }
        assert!(matches!(
            read_with_model(&package, &model),
            CheckedPackageV2ReadResult::Admitted(_)
        ));
        for language in [
            "quire", "fsl", "Filament", "QUIRE", "", "unknown", "Acme:tla", "acme:", "a:b:c",
        ] {
            for mixed in [false, true] {
                let mut document = model.clone();
                document["types"][0]["clauses"] = json!([
                    {"identity":"ix://acme/owners/OrderPlaced/Old", "clauseId":"Old", "language":language, "text":"original event body"}
                ]);
                if mixed {
                    document["types"][0]["clauses"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({
                            "identity":"ix://acme/owners/OrderPlaced/New", "clauseId":"New", "language":"filament", "text":"new event body"
                        }));
                }
                let CheckedPackageV2ReadResult::Refused(refused) =
                    read_with_model(&package, &document)
                else {
                    panic!("old event language must refuse, empty={empty}, mixed={mixed}");
                };
                assert_eq!(refused.code, CheckedPackageRefusalCode::InvalidModelBinding);
                assert_eq!(
                    refused.cause,
                    Some(CheckedPackageRefusalCause::MalformedDeclaration)
                );
                assert_eq!(
                    refused.document_pointer.as_ref().map(|path| path.as_str()),
                    Some("/types/0/clauses/0/language")
                );
            }
        }
    }
}

fn refused(package: &Value, code: CheckedPackageRefusalCode, path: &str) {
    let CheckedPackageV2ReadResult::Refused(refusal) = read(package) else {
        panic!("owner mutation must refuse");
    };
    assert_eq!(refusal.code, code);
    assert_eq!(
        refusal.loci[0].path.clone().expect("refusal path").as_str(),
        path
    );
}

#[trace("TC-228", "FR-038-AC-153")]
#[test]
fn tc_228_declared_record_tuple_and_function_carry_their_source_owner() {
    for (tag, form, name) in [
        ("composite_type", "record", "Point"),
        ("composite_type", "tuple", "Pair"),
        ("function", "pure_function", "compute"),
    ] {
        let package = source_package_form(tag, form, name);
        let node = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .last()
            .expect("record");
        assert_eq!(
            node["owner"],
            json!({
                "kind": "source", "authority": package["lock"]["sources"][0]["authority"],
                "identity": package["lock"]["sources"][0]["identity"],
            })
        );
        assert!(matches!(
            read(&package),
            CheckedPackageV2ReadResult::Admitted(_)
        ));
    }
}

/// Trace: FR-038-AC-420, FSpec FR-322-AC-68.
#[trace("TC-048", "FR-038-AC-420")]
#[test]
fn declared_event_keeps_source_owner() {
    let package = source_package_form("model", "event_type", "Deposited");
    let node = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .last()
        .expect("event node");
    assert_eq!(node["owner"]["kind"], "source");
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

#[trace("TC-228", "FR-038-AC-153")]
#[test]
fn tc_228_anonymous_locus_nominal_and_application_nodes_are_owner_free() {
    let package = v2_all_families();
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    for (name, find) in [
        ("anonymous type", ("scalar_type", "boolean")),
        ("source locus", ("correspondence", "source_locus")),
    ] {
        let position = nodes
            .iter()
            .position(|node| node["node_tag"] == find.0 && node["semantic_form"] == find.1)
            .expect(name);
        assert!(nodes[position].get("owner").is_none(), "{name}");
    }
    let nominal_package = v2_nominal();
    let nominal_nodes = nominal_package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nominal nodes");
    let nominal = nominal_nodes
        .iter()
        .position(|node| node["semantic_form"] == "enum")
        .expect("source-declared nominal node");
    assert_eq!(nominal_nodes[nominal]["owner"]["kind"], "source");
    let application = nodes
        .iter()
        .position(|node| node["body"]["term"] == "application")
        .expect("application-keyed node");
    assert!(nodes[application].get("owner").is_none());
    assert!(matches!(
        read(&package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    assert!(matches!(
        read(&nominal_package),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
}

#[trace("TC-228", "FR-038-AC-154")]
#[test]
fn tc_228_required_and_forbidden_owner_shapes_refuse_before_identity() {
    let base = source_package();
    let position = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    let node_path = format!("/semantic_graph/nodes/{position}");

    let mut missing_node = base.clone();
    missing_node["semantic_graph"]["nodes"][position]
        .as_object_mut()
        .expect("record")
        .remove("owner");
    refused(
        &missing_node,
        CheckedPackageRefusalCode::MalformedWire,
        &node_path,
    );

    let mut null_owner = base.clone();
    null_owner["semantic_graph"]["nodes"][position]["owner"] = Value::Null;
    refused(
        &null_owner,
        CheckedPackageRefusalCode::MalformedWire,
        &format!("{node_path}/owner"),
    );

    let mut wrong_kind = base.clone();
    wrong_kind["semantic_graph"]["nodes"][position]["owner"] =
        json!({"kind": "model", "identity": "acme/orders", "node": "Order"});
    refused(
        &wrong_kind,
        CheckedPackageRefusalCode::MalformedWire,
        &format!("{node_path}/owner"),
    );

    let mut forbidden = base.clone();
    forbidden["semantic_graph"]["nodes"][0]["owner"] =
        json!({"kind": "source", "authority": "test", "identity": "test"});
    refused(
        &forbidden,
        CheckedPackageRefusalCode::MalformedWire,
        "/semantic_graph/nodes/0/owner",
    );
}

#[trace("TC-228", "FR-038-AC-310")]
#[test]
fn tc_228_shipped_package_identity_members_refuse_before_owner_join() {
    let base = v2_all_families();
    assert!(matches!(
        read(&base),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    for member in ["identity_preimage", "package_id", "identity_projection"] {
        let mut package = base.clone();
        package[member] = json!({"owner": {"kind": "model", "identity": "unselected"}});
        refused(
            &package,
            CheckedPackageRefusalCode::UnknownMember,
            &format!("/{member}"),
        );
    }
}

#[trace("TC-228", "FR-038-AC-155", "FR-038-AC-367")]
#[test]
fn tc_228_source_owner_joins_selected_source_and_declaration_region() {
    let base = source_package();
    let position = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    let mut unselected = base.clone();
    unselected["semantic_graph"]["nodes"][position]["owner"]["identity"] = json!("other");
    refresh_identity(&mut unselected);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&unselected) else {
        panic!("unselected source must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MissingSelection)
    );
    assert_eq!(
        refusal.loci[0].path.clone().expect("path").as_str(),
        format!("/semantic_graph/nodes/{position}/node_id")
    );

    let mut wrong_region = base;
    let second_source = wrong_region["lock"]["sources"][1].clone();
    wrong_region["source_map"]
        .as_array_mut()
        .expect("map")
        .last_mut()
        .expect("entry")["regions"][0]["source"] = second_source;
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wrong_region) else {
        panic!("a region from another selected source must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    let source_entry = wrong_region["source_map"].as_array().expect("map").len() - 1;
    assert_eq!(
        refusal.loci[0].path.clone().expect("path").as_str(),
        format!("/source_map/{source_entry}")
    );
}

#[trace("TC-228", "FR-038-AC-153", "FR-038-AC-155")]
#[test]
fn tc_228_an_unreachable_model_node_joins_its_declaring_object_type() {
    let (base, document) = model_package();
    assert!(matches!(
        read_with_model(&base, &document),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    let position = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len()
        - 1;
    for (name, identity, node) in [
        ("unselected package", "acme/other", "ix://acme/owners/Point"),
        ("unresolved node", "acme/owners", "ix://acme/owners/Missing"),
    ] {
        let mut changed = base.clone();
        changed["semantic_graph"]["nodes"][position]["owner"]["identity"] = json!(identity);
        changed["semantic_graph"]["nodes"][position]["owner"]["node"] = json!(node);
        refresh_identity(&mut changed);
        let CheckedPackageV2ReadResult::Refused(refusal) = read_with_model(&changed, &document)
        else {
            panic!("{name} must refuse even when nothing reaches the node");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::MissingDeclaration,
            "{name}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MissingSelection),
            "{name}"
        );
        assert_eq!(
            refusal.loci[0].path.clone().expect("path").as_str(),
            format!("/semantic_graph/nodes/{position}/node_id")
        );
    }

    let mut relation_document = document.clone();
    let relationship = "ix://acme/owners/relationship/Point-related-Point";
    relation_document["types"][0]["relationships"] = json!([{
        "identity": relationship,
        "category": "structural", "composite": false, "direction": "source-to-target",
        "sourceEnd": {
            "type": "ix://acme/owners/Point", "role": "related",
            "multiplicity": {"lower": 0, "upper": 1, "ordered": false, "unique": true},
        },
        "targetEnd": {
            "type": "ix://acme/owners/Point",
            "multiplicity": {"lower": 0, "upper": 1, "ordered": false, "unique": true},
        },
        "origin": {"source": {
            "sourceIdentity": "ix://acme/owners/Point", "path": "models/Point.md",
            "startLine": 1, "startColumn": 1,
        }},
    }]);
    let mut wrong_kind = base.clone();
    wrong_kind["semantic_graph"]["nodes"][position]["owner"]["node"] = json!(relationship);
    refresh_identity(&mut wrong_kind);
    keep_model_declaration_last(&mut wrong_kind);
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with_model(&wrong_kind, &relation_document)
    else {
        panic!("a relationship cannot back an object type");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MissingSelection)
    );
    assert_eq!(
        refusal.loci[0].path.clone().expect("path").as_str(),
        format!("/semantic_graph/nodes/{position}/node_id")
    );

    let mut interface_document = document.clone();
    interface_document["constructs"][0]["construct"]["meaning"] =
        json!("filament.meaning.systems.interface/v1");
    interface_document["types"][0]["interfaceFeatures"] = json!({});
    let mut wrong_subtype = base.clone();
    refresh_identity(&mut wrong_subtype);
    keep_model_declaration_last(&mut wrong_subtype);
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with_model(&wrong_subtype, &interface_document)
    else {
        panic!("an interface cannot back model/object_type");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MissingSelection)
    );
    assert_eq!(
        refusal.loci[0].path.clone().expect("path").as_str(),
        format!("/semantic_graph/nodes/{position}/node_id")
    );

    let mut missing_interface = base.clone();
    missing_interface["semantic_graph"]["nodes"][position]["semantic_form"] =
        json!("systems_interface");
    refresh_identity(&mut missing_interface);
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with_model(&missing_interface, &document)
    else {
        panic!("an ordinary object cannot back model/systems_interface");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MissingSelection)
    );
    assert_eq!(
        refusal.loci[0].path.clone().expect("path").as_str(),
        format!("/semantic_graph/nodes/{position}/node_id")
    );
}

#[trace("TC-228", "FR-038-AC-153", "FR-038-AC-155")]
#[test]
fn tc_228_operation_and_invariant_clause_owners_join_only_their_kind() {
    let (base, mut document) = model_package();
    let object = "ix://acme/owners/Point";
    let operation = format!("{object}/op");
    let absent_operation = format!("{object}/absent");
    let field = format!("{object}/field");
    document["types"][0]["operations"] =
        json!([{"identity": operation, "name": "op", "params": []}]);
    document["types"][0]["fields"] = json!([{
        "identity": field, "name": "field", "typeRef": "ix://filament/native/Integer",
        "presence": "required", "nullable": false, "defaultKind": "none",
        "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true},
    }]);
    for (name, declared, clause, expected_admission) in [
        ("operation clause", operation.as_str(), "precondition", true),
        ("body clause", operation.as_str(), "body", true),
        ("invariant clause", object, "invariant", true),
        (
            "absent operation member on an unreachable clause",
            absent_operation.as_str(),
            "precondition",
            false,
        ),
        (
            "field cannot back a clause",
            field.as_str(),
            "precondition",
            false,
        ),
        (
            "object cannot back an operation clause",
            object,
            "precondition",
            false,
        ),
        (
            "operation cannot back an invariant",
            operation.as_str(),
            "invariant",
            false,
        ),
    ] {
        let package = owned_clause(base.clone(), &document, declared, clause);
        let position = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .len()
            - 1;
        match read_with_model(&package, &document) {
            CheckedPackageV2ReadResult::Admitted(_) if expected_admission => {}
            CheckedPackageV2ReadResult::Refused(refusal) if !expected_admission => {
                assert_eq!(
                    refusal.code,
                    CheckedPackageRefusalCode::MissingDeclaration,
                    "{name}"
                );
                assert_eq!(
                    refusal.cause,
                    Some(CheckedPackageRefusalCause::MissingSelection),
                    "{name}"
                );
                assert_eq!(
                    refusal.loci[0].path.clone().expect("path").as_str(),
                    format!("/semantic_graph/nodes/{position}/node_id"),
                    "{name}"
                );
            }
            other => panic!("{name}: unexpected {other:?}"),
        }
    }
}

#[trace("TC-048", "FR-038-AC-559")]
#[test]
fn kernel_is_refused_on_invariant_and_precondition_clause_functions_only() {
    let (base, mut document) = model_package();
    let object = "ix://acme/owners/Point";
    let operation = format!("{object}/op");
    document["types"][0]["operations"] =
        json!([{"identity": operation, "name": "op", "params": []}]);
    for (declared, clause, admitted) in [
        (object, "invariant", false),
        (operation.as_str(), "precondition", false),
        (operation.as_str(), "body", true),
    ] {
        let mut package = owned_clause(base.clone(), &document, declared, clause);
        let linked = read_with_model(&package, &document);
        assert!(
            matches!(linked, CheckedPackageV2ReadResult::Admitted(_)),
            "{clause} linked: {linked:?}"
        );
        let position = package["semantic_graph"]["nodes"].as_array().unwrap().len() - 1;
        package["semantic_graph"]["nodes"][position]["check_mode"] = json!("kernel");
        match read_with_model(&package, &document) {
            CheckedPackageV2ReadResult::Admitted(_) if admitted => {}
            CheckedPackageV2ReadResult::Refused(refusal) if !admitted => {
                assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
                assert_eq!(
                    refusal.cause,
                    Some(CheckedPackageRefusalCause::InvalidValue)
                );
                assert_eq!(
                    refusal.loci[0].path.clone().expect("path").as_str(),
                    format!("/semantic_graph/nodes/{position}/check_mode"),
                    "{clause}"
                );
            }
            other => panic!("{clause}: unexpected {other:?}"),
        }
    }
}

#[trace("TC-228", "FR-038-AC-155")]
#[test]
fn tc_228_one_model_owner_lookup_consumes_one_validation_visit() {
    let (package, document) = model_package();
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_tag"] == "model" && node["owner"]["kind"] == "model")
        .expect("model-owned node");
    let owner_path = format!("/semantic_graph/nodes/{position}/node_id");
    let evidence = evidence_with_document(&package, "acme/owners", &document);
    let bytes = canonical(&package);
    for work in 0..4096 {
        let mut limits = CheckedPackageReadLimits::bounded();
        limits.work = work;
        let outcome = crate::read_and_account(&bytes, limits, &evidence);
        let CheckedPackageV2ReadResult::Incomplete(incomplete) = outcome else {
            continue;
        };
        if incomplete
            .path
            .as_ref()
            .is_some_and(|path| path.as_str() == owner_path)
        {
            assert_eq!(incomplete.consumed, work);
            limits.work = work + 1;
            let next = crate::read_and_account(&bytes, limits, &evidence);
            // The next visit is independent of the selected-document lookup.
            assert!(
                !matches!(next, CheckedPackageV2ReadResult::Incomplete(ref later)
                    if later.path.as_ref().is_some_and(|path| path.as_str() == owner_path)),
                "one additional visit must pass the owner lookup"
            );
            return;
        }
    }
    panic!("the bounded reader did not expose the owner lookup charge");
}

#[trace("TC-228", "FR-038-AC-155")]
#[test]
fn tc_228_two_owner_defects_select_the_least_structural_node_id() {
    let mut package = v2_nominal();
    // Reverse graph order relative to the structural paths to distinguish
    // identity order from source order.
    for name in ["OwnerZ", "OwnerA"] {
        let fixture = source_package_form("composite_type", "record", name);
        let mut node = fixture["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .last()
            .expect("owner node")
            .clone();
        node["owner"]["identity"] = json!("unselected");
        let entry = fixture["source_map"]
            .as_array()
            .expect("map")
            .last()
            .expect("entry")
            .clone();
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(node);
        package["source_map"]
            .as_array_mut()
            .expect("map")
            .push(entry);
    }
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let first = nodes.len() - 1; // OwnerA precedes OwnerZ by structural path.
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("unselected source owner must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MissingSelection)
    );
    assert_eq!(
        refusal.loci[0].path.clone().expect("path").as_str(),
        format!("/semantic_graph/nodes/{first}/node_id")
    );
}

#[trace("TC-228", "FR-038-AC-154")]
#[test]
fn tc_228_model_owner_is_closed_and_required_on_the_graph_node() {
    let (base, _) = model_package();
    let position = base["semantic_graph"]["nodes"].as_array().unwrap().len() - 1;
    let prefix = format!("/semantic_graph/nodes/{position}");
    let mut absent = base.clone();
    absent["semantic_graph"]["nodes"][position]
        .as_object_mut()
        .unwrap()
        .remove("owner");
    refused(&absent, CheckedPackageRefusalCode::MalformedWire, &prefix);
    let mut versioned = base;
    versioned["semantic_graph"]["nodes"][position]["owner"]["version"] = json!("1.0.0");
    refused(
        &versioned,
        CheckedPackageRefusalCode::MalformedWire,
        &format!("{prefix}/owner"),
    );
}

/// A single admitted source supplies every native join family. Each row is
/// populated, so the cumulative budget includes the family's validation and
/// retained map entries rather than only an empty Arc handle.
pub(crate) struct CompleteWitnessFixture {
    pub package: CheckedPackageV2,
    pub identities: SelectedExactIdentities,
    pub paid: filament_contract_model::NativeJoinCharge,
    pub tuples: Vec<filament_contract_model::SelectedTupleDeclarationRow>,
    pub units: Vec<filament_contract_model::SelectedSourceUnitRow>,
}

pub(crate) fn complete_witness_fixture() -> CompleteWitnessFixture {
    native_source_family_fixture(true)
}

pub(crate) fn complete_witness_long_source_fixture() -> CompleteWitnessFixture {
    native_source_family_fixture_with_authority(true, Some(&format!("source/{}", "x".repeat(4096))))
}

#[trace("TC-467", "FR-358-AC-3", "FR-358-AC-4")]
#[test]
fn native_budget_counts_nonempty_source_families_on_one_package() {
    native_source_family_fixture(false);
}

fn native_source_family_fixture(include_model: bool) -> CompleteWitnessFixture {
    native_source_family_fixture_with_authority(include_model, None)
}

fn native_source_family_fixture_with_authority(
    include_model: bool,
    authority: Option<&str>,
) -> CompleteWitnessFixture {
    use filament_contract_model::{
        NativeJoinBudget, NativeJoinCharge, SelectedEnumDeclarationRow, SelectedEnumMemberRow,
        SelectedSourceCollectionRow, SelectedSourceEnumRow, SelectedSourceUnionRow,
        SelectedTuplePositionRow, SelectedUnionMemberRow,
    };
    use filament_exact::{CollectionKind, CollectionType, EnumShape, UnionMember, VariantId};

    let mut members = nominal_fixture_members();
    members[1].0["members"] = json!(["ACTIVE"]);
    if !include_model {
        members.truncate(2);
    } else {
        let mut converted = members[2].0.clone();
        converted["qualified_declaration"] = json!(["Example", "Centimetre"]);
        converted["target_unit_node_id"] = node_id("qualified:Example/Metre");
        converted["scale"] = json!({"numerator":"1","denominator":"100"});
        members.push((converted, "qualified:Example/Centimetre".into()));
    }
    let mut wire = nominal_package(&members);
    if let Some(authority) = authority {
        fn replace(value: &mut Value, original: &str, replacement: &str) {
            match value {
                Value::String(text) if text == original => *text = replacement.to_owned(),
                Value::Array(values) => values
                    .iter_mut()
                    .for_each(|value| replace(value, original, replacement)),
                Value::Object(values) => values
                    .values_mut()
                    .for_each(|value| replace(value, original, replacement)),
                _ => {}
            }
        }
        let original = wire["lock"]["sources"][0]["authority"]
            .as_str()
            .unwrap()
            .to_owned();
        replace(&mut wire, &original, authority);
    }
    let model_document = include_model.then(|| {
        let (model_wire, document) =
            crate::checked_package_v2_model_fields::complete_witness_model_wire();
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .extend(
                model_wire["semantic_graph"]["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .cloned(),
            );
        select_model(&mut wire, "acme/orders");
        document
    });
    let source = wire["lock"]["sources"][0].clone();
    let owner =
        json!({"kind":"source", "authority":source["authority"], "identity":source["identity"]});
    let integer = node_id("native-budget-integer");
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "node_id":integer, "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"scalar_type", "semantic_form":"integer", "semantic_type":integer,
            "dependencies":[], "occurrences":[{"role":"type","ordinal":0}],
            "body":{"term":"aggregate","members":[]}
        }));
    for (name, form, body, role) in [
        (
            "Union",
            "union",
            json!({"term":"aggregate","members":[
                {"term":"binding","name":"One","value":{"term":"aggregate","members":[
                    {"term":"reference","target":integer}
                ]}}
            ]}),
            "declaration",
        ),
        (
            "Record",
            "record",
            json!({"term":"aggregate","members":[
                {"term":"binding","name":"n","value":{"term":"reference","target":integer}}
            ]}),
            "declaration",
        ),
        (
            "Tuple",
            "tuple",
            json!({"term":"aggregate","members":[
                {"term":"reference","target":integer}
            ]}),
            "declaration",
        ),
        (
            "Sequence",
            "sequence",
            json!({"term":"aggregate","members":[
                {"term":"reference","target":integer}
            ]}),
            "type",
        ),
    ] {
        let id = node_id(&format!("native-budget-{name}"));
        let mut node = json!({
            "node_id":id, "schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"composite_type", "semantic_form":form, "semantic_type":id,
            "dependencies":[integer], "occurrences":[{"role":role,"ordinal":0}],
            "body":body
        });
        if role == "declaration" {
            node["owner"] = owner.clone();
            node["declaration"] = json!({"qualified_name":["Example",name]});
        }
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(node);
    }
    settle(&mut wire);
    let evidence = model_document.as_ref().map_or_else(
        || evidence_for(&wire),
        |document| evidence_with_document(&wire, "acme/orders", document),
    );
    let CheckedPackageV2ReadResult::Admitted(package) = crate::read_and_account(
        &canonical(&wire),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    ) else {
        panic!("combined native join fixture admits");
    };
    let named = |form: &str| {
        package
            .graph()
            .nodes()
            .find(|node| node.semantic_form().as_ref() == form)
            .map(|node| node.to_owned_wire())
            .expect("named node")
            .node_id
            .clone()
    };
    let integer = named("integer");
    let union_id = named("union");
    let record_id = named("record");
    let tuple_id = named("tuple");
    let sequence_id = named("sequence");
    let enum_id = named("enum");
    let case_id = named("enum_value");
    let selected_source = &package.lock().sources[0];
    let source_authority = selected_source.authority.clone();
    let source_identity = selected_source.identity.clone();
    let key = |name: &str| {
        NodeKey::new(
            "native-budget-fixture",
            vec![PathSegment::Text(name.into())],
            0,
        )
        .unwrap()
    };
    let settled = key("settled");
    let union = SelectedSourceUnionRow::new(
        union_id.clone(),
        source_authority.clone(),
        source_identity.clone(),
        vec!["Example".into(), "Union".into()],
        key("union"),
        settled.clone(),
        vec![SelectedUnionMemberRow::new(
            UnionMember::from_admitted(settled, "One").unwrap(),
            vec![integer.clone()],
            vec![ValueType::Integer],
        )],
    );
    let mut long_source = union.clone();
    long_source.source_authority = "x".repeat(4096).into();
    let mut short_text = NativeJoinBudget::new(128, u64::MAX);
    let mut short_text_account =
        filament_contract_model::test_support::read_account_with_work(short_text.work_limit());
    let error = SelectedExactIdentities::empty()
        .with_source_union_rows(
            &package,
            [long_source],
            &mut short_text,
            &mut short_text_account.cursor(),
        )
        .expect_err("union source text must be charged before comparison");
    assert_eq!(error.code, ExactTypeProjectionErrorCode::ExhaustedWork);
    assert!(error.accounting.is_some());
    assert_eq!(
        error.denied.unwrap().kind,
        filament_contract_model::NativeJoinChargeKind::Work
    );
    assert!(error.denied.unwrap().amount >= 4096);
    let record = SelectedSourceRecordRow {
        structural_node: record_id.clone(),
        source_authority: source_authority.clone(),
        source_identity: source_identity.clone(),
        qualified_declaration: vec!["Example".into(), "Record".into()],
        record_key: key("record"),
        members: vec![SelectedSourceRecordMemberRow {
            original_member_identity: "n".into(),
            admitted_name: "n".into(),
            presence: Presence::Required,
            type_node: Some(integer.clone()),
            value_type: Some(ValueType::Integer),
            member_type: None,
            collections: Vec::new(),
        }],
    };
    let tuple = SelectedSourceTupleRow {
        structural_node: tuple_id.clone(),
        source_authority: source_authority.clone(),
        source_identity: source_identity.clone(),
        qualified_declaration: vec!["Example".into(), "Tuple".into()],
        type_handle: key("tuple"),
        positions: vec![SelectedTuplePositionRow {
            ordinal: 0,
            type_node: Some(integer.clone()),
            value_type: Some(ValueType::Integer),
            member_type: None,
            collections: Vec::new(),
        }],
    };
    let variant = VariantId::new(key("variant-owner"), "opaque-A").unwrap();
    let source_enum = SelectedSourceEnumRow {
        declaration: SelectedEnumDeclarationRow {
            structural_node: enum_id.clone(),
            source_authority: source_authority.clone(),
            source_identity: source_identity.clone(),
            qualified_declaration: vec!["Example".into(), "Status".into()],
            node_key: key("enum"),
            shape: EnumShape::new(false, vec![variant.clone()]),
        },
        members: vec![SelectedEnumMemberRow {
            structural_node: case_id,
            source_authority,
            source_identity,
            declaration_node: enum_id,
            declaration_qualified_name: vec!["Example".into(), "Status".into()],
            case: "ACTIVE".into(),
            member_key: key("member"),
            variant,
        }],
    };
    let case_node = &source_enum.members[0].structural_node;
    let case_node_storage = 2
        + case_node.package.len() as u128
        + case_node
            .path
            .iter()
            .map(|segment| match segment {
                filament_contract_model::CheckedNodePathSegment::Name(name) => {
                    1 + name.len() as u128
                }
                _ => 1,
            })
            .sum::<u128>();
    let index_key_storage = case_node_storage + 2;
    let mut storage_limit = 0;
    let mut denied_lookup = false;
    for _ in 0..128 {
        let mut trial = NativeJoinBudget::new(u64::MAX, storage_limit);
        let mut trial_account =
            filament_contract_model::test_support::read_account_with_work(trial.work_limit());
        let error = SelectedExactIdentities::empty()
            .with_source_enum_rows(
                &package,
                [source_enum.clone()],
                &mut trial,
                &mut trial_account.cursor(),
            )
            .expect_err("storage bound stops before a complete enum row");
        let denied = trial.first_unpaid().expect("first denied storage charge");
        assert_eq!(
            denied.kind,
            filament_contract_model::NativeJoinChargeKind::Storage
        );
        if denied.amount == index_key_storage {
            assert_eq!(
                error.form, None,
                "diagnostic floor exceeds remaining storage"
            );
            assert_eq!(error.requested, None);
            assert_eq!(error.at, None);
            assert!(trial.last_success_delta().is_none());
            denied_lookup = true;
            break;
        }
        assert_eq!(error.requested, None, "earlier diagnostic is compact");
        storage_limit = trial.consumed().storage + u64::try_from(denied.amount).unwrap();
    }
    assert!(
        denied_lookup,
        "enum source-index key must require a storage charge"
    );
    let collection = SelectedSourceCollectionRow {
        structural_node: sequence_id.clone(),
        base_node: sequence_id,
        key_node: None,
        element_node: integer,
        value_type: ValueType::collection(CollectionType::new(
            CollectionKind::Sequence,
            ValueType::Integer,
            None,
        )),
    };
    let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let mut deltas = Vec::new();
    let (declarations, fields, tuples) = if include_model {
        crate::checked_package_v2_model_fields::complete_witness_model_rows(&package)
    } else {
        (Vec::new(), Vec::new(), Vec::new())
    };
    let units: Vec<_> = if include_model {
        package
            .graph()
            .nodes()
            .filter(|node| node.semantic_form().as_ref() == "unit")
            .map(|node| {
                let filament_contract_model::CheckedNodeOwner::Source {
                    authority,
                    identity,
                } = node.owner().as_ref().unwrap()
                else {
                    panic!("source unit");
                };
                filament_contract_model::SelectedSourceUnitRow::new(
                    node.node_id().into_owned(),
                    authority.clone(),
                    identity.clone(),
                    node.declaration().as_ref().unwrap().qualified_name.clone(),
                    filament_exact::UnitId::Declared(key(&format!(
                        "private-unit-{}",
                        node.declaration()
                            .as_ref()
                            .unwrap()
                            .qualified_name
                            .join("/")
                    ))),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    let stage = SelectedExactIdentities::from_stage_rows(
        &package,
        declarations,
        fields,
        &mut budget,
        &mut budget_account.cursor(),
    )
    .unwrap();
    deltas.push(crate::native_join_budget::projection_delta(
        &budget,
        &mut budget_account,
        deltas
            .iter()
            .map(|delta: &NativeJoinCharge| delta.work)
            .sum(),
    ));
    let stage = if include_model {
        let acquired = stage
            .with_admitted_type_rows(
                &package,
                &tuples,
                &units,
                &mut budget,
                &mut budget_account.cursor(),
            )
            .unwrap();
        deltas.push(crate::native_join_budget::projection_delta(
            &budget,
            &mut budget_account,
            deltas
                .iter()
                .map(|delta: &NativeJoinCharge| delta.work)
                .sum(),
        ));
        acquired
    } else {
        stage
    };
    let union_selected = stage
        .with_source_union_rows(
            &package,
            [union.clone()],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .unwrap();
    deltas.push(crate::native_join_budget::projection_delta(
        &budget,
        &mut budget_account,
        deltas
            .iter()
            .map(|delta: &NativeJoinCharge| delta.work)
            .sum(),
    ));
    let record_selected = union_selected
        .with_source_record_rows(
            &package,
            [record.clone()],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .unwrap();
    deltas.push(crate::native_join_budget::projection_delta(
        &budget,
        &mut budget_account,
        deltas
            .iter()
            .map(|delta: &NativeJoinCharge| delta.work)
            .sum(),
    ));
    let tuple_selected = record_selected
        .with_source_tuple_rows(
            &package,
            [tuple.clone()],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .unwrap();
    deltas.push(crate::native_join_budget::projection_delta(
        &budget,
        &mut budget_account,
        deltas
            .iter()
            .map(|delta: &NativeJoinCharge| delta.work)
            .sum(),
    ));
    let enum_selected = tuple_selected
        .with_source_enum_rows(
            &package,
            [source_enum.clone()],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .unwrap();
    deltas.push(crate::native_join_budget::projection_delta(
        &budget,
        &mut budget_account,
        deltas
            .iter()
            .map(|delta: &NativeJoinCharge| delta.work)
            .sum(),
    ));
    let complete = enum_selected
        .with_source_collection_rows(
            &package,
            [collection.clone()],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .unwrap();
    deltas.push(crate::native_join_budget::projection_delta(
        &budget,
        &mut budget_account,
        deltas
            .iter()
            .map(|delta: &NativeJoinCharge| delta.work)
            .sum(),
    ));
    assert_eq!(complete.source_union_rows().next(), Some(&union));
    assert_eq!(complete.source_record_rows().next(), Some(&record));
    assert_eq!(complete.source_tuple_rows().next(), Some(&tuple));
    assert_eq!(complete.source_enum_rows().next(), Some(&source_enum));
    assert_eq!(complete.source_collection_rows().next(), Some(&collection));
    assert!(deltas[0].storage > 0);
    assert!(deltas[1..]
        .iter()
        .all(|delta| delta.work > 0 && delta.storage > 0));
    let sum = deltas
        .into_iter()
        .fold(NativeJoinCharge::default(), |sum, delta| NativeJoinCharge {
            work: sum.work + delta.work,
            storage: sum.storage + delta.storage,
        });
    assert_eq!(
        crate::native_join_budget::projection_charge(&budget, &mut budget_account),
        sum
    );
    assert_eq!(budget.first_unpaid(), None);
    CompleteWitnessFixture {
        package: *package,
        identities: complete,
        paid: sum,
        tuples,
        units,
    }
}
