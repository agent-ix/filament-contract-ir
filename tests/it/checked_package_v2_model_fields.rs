// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! IR-628: `CheckedPackageV2::model_object_fields` over packages the reader
//! admits, each built here node by node with structural identities and a real
//! Semantic IR 2.0.0 domain package document selected by the lock.

use crate::support::checked_package::{
    canonical, evidence_for, evidence_with_document, fixture_source, index_fixture_node_ids,
    node_id as fixture_node_id, nominal_package, owned_structural_node, rebuild_source_map,
    select_model, settle, source_owner, structural_fixture_id, structural_id,
};
use filament_contract_model::{
    CheckedCollectionKind, CheckedMemberType, CheckedModelFieldsError, CheckedModelObjectFields,
    CheckedModelPopulationCatalogError, CheckedModelPopulationCatalogLimitKind,
    CheckedModelPopulationCatalogLimits, CheckedModelPopulationMemberUnresolved,
    CheckedModelRecordFieldsError, CheckedNodeId, CheckedNodePathSegment, CheckedOccurrence,
    CheckedOccurrenceRole, CheckedPackageEvidence, CheckedPackageLimit, CheckedPackageReadLimits,
    CheckedPackageRefusalCause, CheckedPackageRefusalCode, CheckedPackageV2,
    CheckedPackageV2ReadResult, ExactTypeProjectionErrorCode, NativeJoinBudget,
    NativeJoinChargeKind, SelectedEqualityApplicationRow, SelectedExactDeclarationForm,
    SelectedExactDeclarationRow, SelectedExactFieldRow, SelectedExactIdentities,
    SelectedExactIdentity, SelectedFactEqualityId, SelectedFactFieldId, SelectedFactIds,
    SelectedFactRows, SelectedFactsErrorCode, SelectedSourceCollectionRow,
    SelectedTupleDeclarationRow,
};
use filament_exact::{
    record, CardinalityBound, CollectionKind, CollectionType, ConstructionCause, EffectiveId,
    FieldValue, Integer, MemberId, MemberOwner, NodeKey, OriginalDeclarationKey, PathSegment,
    Presence, UnitId, Value as ExactValue, ValueType,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const IDENTITY: &str = "acme/orders";
const EMPTY_MODEL: &str = "aaa/other";
const OBJECT: &str = "object_type";
const INTERFACE: &str = "systems_interface";

/// Trace: FR-038-AC-474, FR-038-AC-475, FR-038-AC-476, FR-038-AC-477.
#[trace("FR-038-AC-474", "FR-038-AC-475", "FR-038-AC-476", "FR-038-AC-477")]
#[test]
fn selected_population_catalog_keeps_unused_origins_and_full_effective_type_ids() {
    let mut selected = document(vec![
        object("Gadget", &[], &[]),
        object("Widget", &[], &[]),
        json!({"identity": orders("WidgetAlias"), "kind": "alias", "target": orders("Widget")}),
    ]);
    selected["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": IDENTITY, "name": "population"},
            "construct": {"meaning": "filament.meaning.model.population/v1"},
        }));
    selected["populations"] = json!([
        {"identity": orders("Active"), "displayName": "Active",
         "kind": {"module": IDENTITY, "name": "population"},
         "members": [orders("WidgetAlias"), orders("Gadget")], "extent": "closed",
         "origin": {"source": {"sourceIdentity": "ix://acme/orders/spec",
             "path": "spec/populations.md", "startLine": 1, "startColumn": 1}}},
        {"identity": orders("Reserve"), "displayName": "Reserve",
         "kind": {"module": IDENTITY, "name": "population"},
         "members": [orders("Widget")], "extent": "closed",
         "origin": {"source": {"sourceIdentity": "ix://acme/orders/spec",
             "path": "spec/populations.md", "startLine": 2, "startColumn": 1}}},
    ]);
    let (mut wire, _, _) = self::package(&selected, &[("Gadget", OBJECT), ("Widget", OBJECT)], &[]);
    select_model(&mut wire, EMPTY_MODEL);
    settle(&mut wire);
    // The second graph root sorts first by selected identity. Compare the
    // catalog with the indexed wire's actual node IDs, not just package names.
    let mut indexed = wire.clone();
    index_fixture_node_ids(&mut indexed);
    let graph_roots = indexed["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .iter()
        .filter(|node| node["semantic_form"] == "model_root")
        .map(|node| {
            (
                node["owner"]["identity"]
                    .as_str()
                    .expect("root identity")
                    .to_owned(),
                serde_json::from_value::<CheckedNodeId>(node["node_id"].clone())
                    .expect("indexed root ID"),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(graph_roots[0].0, IDENTITY);
    assert_eq!(graph_roots[1].0, EMPTY_MODEL);
    let evidence = evidence_with_document(&wire, IDENTITY, &selected);
    let admitted = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("expected admitted selected populations, got {other:?}"),
    };
    let generous = CheckedModelPopulationCatalogLimits {
        work: 1_000_000,
        entries: 100,
    };
    let catalog = admitted
        .selected_model_population_catalog(generous)
        .expect("complete selected catalog");
    assert_eq!(catalog.roots().len(), 2);
    assert_eq!(catalog.roots()[0].model_identity(), EMPTY_MODEL);
    assert_eq!(catalog.roots()[0].root(), &graph_roots[1].1);
    assert!(catalog.roots()[0].populations().is_empty());
    assert_eq!(catalog.roots()[1].model_identity(), IDENTITY);
    assert_eq!(catalog.roots()[1].root(), &graph_roots[0].1);
    let populations = catalog.roots()[1].populations();
    assert_eq!(populations.len(), 2);
    assert_eq!(populations[0].original_identity(), orders("Active"));
    assert_eq!(populations[1].original_identity(), orders("Reserve"));
    assert_eq!(populations[0].members().len(), 2);
    assert_eq!(
        populations[0].members()[0].original_identity(),
        orders("Gadget")
    );
    let gadget = EffectiveId::new(
        None,
        OriginalDeclarationKey::new(IDENTITY, orders("Gadget")),
    );
    assert_eq!(
        populations[0].members()[0].normalized_type_identity(),
        &gadget
    );
    let active = &populations[0].members()[1];
    assert_eq!(active.original_identity(), orders("WidgetAlias"));
    let expected = EffectiveId::new(
        None,
        OriginalDeclarationKey::new(IDENTITY, orders("Widget")),
    );
    assert_eq!(active.normalized_type_identity(), &expected);
    assert_eq!(
        populations[1].members()[0].normalized_type_identity(),
        &expected
    );
    assert_eq!(
        populations[1].members()[0].original_identity(),
        orders("Widget")
    );
    // Independently count 2 roots, 2 populations, 3 members, 4 alias lookups
    // and three owned FR-150 type identities (Gadget, Widget, Widget).
    let expected_work = 11
        + 3 * IDENTITY.len()
        + orders("Gadget").len()
        + 2 * orders("Widget").len()
        + 3 * std::mem::size_of::<OriginalDeclarationKey>();
    let expected_work = u64::try_from(expected_work).expect("fixture work fits u64");
    assert_eq!(catalog.work(), expected_work);
    assert_eq!(catalog.entries(), 7);
    let exact = CheckedModelPopulationCatalogLimits {
        work: expected_work,
        entries: 7,
    };
    assert_eq!(
        admitted.selected_model_population_catalog(exact),
        Ok(catalog.clone())
    );
    let cloned = admitted.clone();
    assert_eq!(
        cloned.selected_model_population_catalog(exact),
        Ok(catalog.clone())
    );
    let one_less_work = CheckedModelPopulationCatalogLimits {
        work: exact.work - 1,
        ..exact
    };
    assert!(matches!(
        admitted.selected_model_population_catalog(one_less_work),
        Err(CheckedModelPopulationCatalogError::Limit {
            kind: CheckedModelPopulationCatalogLimitKind::Work,
            limit,
            consumed,
            locus,
        }) if limit == exact.work - 1 && consumed == exact.work
            && locus.model_identity == IDENTITY
            && locus.root == &graph_roots[0].1
            && locus.population == Some(orders("Reserve").as_str())
            && locus.member == Some(orders("Widget").as_str())
    ));
    let one_less_entry = CheckedModelPopulationCatalogLimits {
        entries: exact.entries - 1,
        ..exact
    };
    assert!(matches!(
        admitted.selected_model_population_catalog(one_less_entry),
        Err(CheckedModelPopulationCatalogError::Limit {
            kind: CheckedModelPopulationCatalogLimitKind::Entries,
            limit,
            consumed,
            locus,
        }) if limit == exact.entries - 1 && consumed == exact.entries
            && locus.model_identity == IDENTITY
            && locus.root == &graph_roots[0].1
            && locus.population == Some(orders("Reserve").as_str())
            && locus.member == Some(orders("Widget").as_str())
    ));
}

/// Trace: FR-038-AC-475.
#[trace("FR-038-AC-475")]
#[test]
fn selected_population_catalog_refuses_wrong_kind_without_partial_result() {
    let mut selected = document(vec![value_type("Thousand", "integer", Some(("0", "1000")))]);
    selected["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": IDENTITY, "name": "population"},
            "construct": {"meaning": "filament.meaning.model.population/v1"},
        }));
    selected["populations"] = json!([{
        "identity": orders("Numbers"), "displayName": "Numbers",
        "kind": {"module": IDENTITY, "name": "population"},
        "members": [orders("Thousand")], "extent": "closed",
        "origin": {"source": {"sourceIdentity": "ix://acme/orders/spec",
            "path": "spec/populations.md", "startLine": 1, "startColumn": 1}},
    }]);
    let admitted = admit(&selected, &[], &[]);
    let limits = CheckedModelPopulationCatalogLimits {
        work: 1_000_000,
        entries: 100,
    };
    assert!(matches!(
        admitted.selected_model_population_catalog(limits),
        Err(CheckedModelPopulationCatalogError::UnresolvedMember {
            locus,
            reason: CheckedModelPopulationMemberUnresolved::WrongKind,
        }) if locus.model_identity == IDENTITY
            && locus.root.package.as_ref() == IDENTITY
            && locus.population == Some(orders("Numbers").as_str())
            && locus.member == Some(orders("Thousand").as_str())
    ));
}

/// Trace: FR-038-AC-475.
#[trace("FR-038-AC-475")]
#[test]
fn selected_population_catalog_classifies_retained_namespace_as_wrong_kind() {
    let mut namespace = typed_object("Area", "namespace", &[], &[]);
    namespace
        .as_object_mut()
        .expect("namespace")
        .remove("fields");
    namespace
        .as_object_mut()
        .expect("namespace")
        .remove("operations");
    namespace["members"] = json!([]);
    namespace["vocabulary"] = json!([]);
    let mut selected = document(vec![namespace]);
    selected["constructs"]
        .as_array_mut()
        .expect("constructs")
        .extend([
            json!({"kind": {"module": IDENTITY, "name": "namespace"},
                "construct": {"meaning": "filament.meaning.model.namespace/v1"}}),
            json!({"kind": {"module": IDENTITY, "name": "population"},
                "construct": {"meaning": "filament.meaning.model.population/v1"}}),
        ]);
    selected["populations"] = json!([{
        "identity": orders("Areas"), "displayName": "Areas",
        "kind": {"module": IDENTITY, "name": "population"},
        "members": [orders("Area")], "extent": "closed",
        "origin": {"source": {"sourceIdentity": "ix://acme/orders/spec",
            "path": "spec/populations.md", "startLine": 1, "startColumn": 1}},
    }]);
    let admitted = admit(&selected, &[], &[]);
    assert!(matches!(
        admitted.selected_model_population_catalog(CheckedModelPopulationCatalogLimits {
            work: 1_000_000,
            entries: 100,
        }),
        Err(CheckedModelPopulationCatalogError::UnresolvedMember {
            locus,
            reason: CheckedModelPopulationMemberUnresolved::WrongKind,
        }) if locus.model_identity == IDENTITY
            && locus.population == Some(orders("Areas").as_str())
            && locus.member == Some(orders("Area").as_str())
    ));
}

/// Trace: FR-038-AC-467, FR-038-AC-468.
#[trace("FR-038-AC-467", "FR-038-AC-468", "FR-358-AC-2")]
#[test]
fn selected_record_fields_expose_presence_and_shape_without_exact_member_projection() {
    let mut selected = document(vec![
        json!({"identity": orders("OptInt"), "kind": "option", "inner": "ix://filament/native/Integer"}),
        typed_object(
            "Receipt",
            "record",
            &[],
            &[
                field("link", &orders("Other")),
                field("note", "ix://filament/native/String").optional(),
                field("maybe_count", &orders("OptInt")),
                field("nested", &orders("OptInt")).many((0, Some(3), true, false)),
                field("text", "ix://filament/native/Text"),
            ],
        ),
        object("Other", &[], &[]),
    ]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind": {"module": IDENTITY, "name": "record"},
        "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
    }));
    let admitted = admit(&selected, &[("Receipt", "record_value_type")], &[]);
    let receipt: CheckedNodeId =
        serde_json::from_value(node_id(&declaration_key("Receipt", "record_value_type")))
            .expect("record node id");
    let fields = admitted
        .model_record_fields(&receipt)
        .expect("selected record fields");
    assert_eq!(
        fields
            .fields()
            .iter()
            .map(|field| field.name())
            .collect::<Vec<_>>(),
        ["link", "note", "maybe_count", "nested", "text"]
    );
    let link = fields.field("link").expect("link field");
    assert_eq!(link.identity(), format!("{}/link", orders("Receipt")));
    assert!(!link.optional());
    assert_eq!(
        link.member_type(),
        Some(&CheckedMemberType::Reference(declaration_id("Other")))
    );
    let note = fields.field("note").expect("optional note");
    assert!(note.optional());
    assert_eq!(
        note.member_type(),
        Some(&CheckedMemberType::Option(Box::new(
            CheckedMemberType::String
        )))
    );
    let maybe_count = fields.field("maybe_count").expect("required option");
    assert!(!maybe_count.optional());
    assert_eq!(
        maybe_count.member_type(),
        Some(&CheckedMemberType::Option(Box::new(
            CheckedMemberType::Integer
        )))
    );
    let nested = fields.field("nested").expect("nested collection");
    assert!(!nested.optional());
    assert_eq!(
        nested.member_type(),
        Some(&CheckedMemberType::Collection {
            kind: CheckedCollectionKind::Sequence,
            element: Box::new(CheckedMemberType::Option(Box::new(
                CheckedMemberType::Integer
            ))),
            bounds: Some((0, 3)),
        })
    );
    assert_eq!(fields.field("absent"), None);
    assert_eq!(
        fields
            .field("text")
            .expect("unmapped text field")
            .member_type(),
        None
    );
    assert_eq!(admitted.clone().model_record_fields(&receipt), Ok(fields));

    let key = NodeKey::new("checked", vec![PathSegment::Text("Receipt".into())], 0).unwrap();
    let names = ["link", "note", "maybe_count", "nested", "text"];
    let declaration = SelectedExactDeclarationRow::new(
        receipt.clone(),
        IDENTITY,
        SelectedExactDeclarationForm::RecordValueType,
        orders("Receipt"),
        SelectedExactIdentity::Record(key.clone()),
    );
    let field_rows = names.map(|name| {
        SelectedExactFieldRow::new(
            receipt.clone(),
            IDENTITY,
            orders("Receipt"),
            format!("{}/{name}", orders("Receipt")),
            MemberId::new(MemberOwner::Node(key.clone()), name).unwrap(),
        )
    });
    let (budgeted, _) = crate::native_join_budget::assert_exact_join(&receipt, |budget, cursor| {
        SelectedExactIdentities::from_stage_rows(
            &admitted,
            [declaration.clone()],
            field_rows.clone(),
            budget,
            cursor,
        )
    });
    let identities = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [declaration],
        field_rows,
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("record identity rows");
    assert_eq!(identities, budgeted);
    let refusal = admitted
        .project_exact_type(
            &receipt,
            &identities,
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .expect_err("unselected object member cannot complete Exact projection");
    assert_eq!(
        refusal.code,
        ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration
    );
}

/// Trace: FR-038-AC-469.
#[trace("FR-038-AC-469")]
#[test]
fn selected_record_fields_distinguish_missing_wrong_kind_and_ambiguous_declarations() {
    let mut selected = document(vec![
        typed_object(
            "Receipt",
            "record",
            &[],
            &[field("id", "ix://filament/native/Integer")],
        ),
        object("Other", &[], &[]),
        typed_object(
            "Base",
            "record",
            &[],
            &[field("a", "ix://filament/native/Integer")],
        ),
        typed_object(
            "Ambiguous",
            "record",
            &["Base"],
            &[field("a", "ix://filament/native/Integer")],
        ),
    ]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind": {"module": IDENTITY, "name": "record"},
        "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
    }));
    let admitted = admit(
        &selected,
        &[
            ("Receipt", "record_value_type"),
            ("Other", OBJECT),
            ("Ambiguous", "record_value_type"),
        ],
        &[],
    );
    let record_id = |short: &str| -> CheckedNodeId {
        serde_json::from_value(node_id(&declaration_key(short, "record_value_type")))
            .expect("record node id")
    };
    assert_eq!(
        admitted.model_record_fields(&record_id("Missing")),
        Err(CheckedModelRecordFieldsError::UnknownNode)
    );
    assert_eq!(
        admitted.model_record_fields(&declaration_id("Other")),
        Err(CheckedModelRecordFieldsError::NotModelRecordType)
    );
    let expected = Err(CheckedModelRecordFieldsError::AmbiguousField("a".into()));
    assert_eq!(
        admitted.model_record_fields(&record_id("Ambiguous")),
        expected
    );
}

#[trace("FR-352-AC-12", "FR-352-AC-13", "FR-352-AC-15")]
#[test]
fn selected_record_projects_nested_collection_and_option_members_with_bounded_work() {
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            let mut selected = document(vec![
                json!({"identity": orders("OptInt"), "kind": "option", "inner": "ix://filament/native/Integer"}),
                typed_object("Wrapped", "record", &[], &[
                    field("sequence", "ix://filament/native/Integer").many((0, None, true, false)),
                    field("set", "ix://filament/native/Integer").many((0, None, false, true)),
                    field("bag", "ix://filament/native/Integer").many((0, None, false, false)),
                    field("ordered", "ix://filament/native/Integer").many((0, Some(3), true, true)),
                    field("nested", &orders("OptInt")).many((0, Some(3), true, false)),
                    field("option", &orders("OptInt")),
                    field("optional_collection", "ix://filament/native/Integer").optional().many((0, Some(3), false, true)),
                    field("optional_string", "ix://filament/native/String").optional(),
                ]),
            ]);
            selected["constructs"].as_array_mut().unwrap().push(json!({
                "kind": {"module": IDENTITY, "name": "record"},
                "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
            }));
            let mut item = "ix://filament/native/Integer".to_owned();
            for depth in 0..64 {
                let identity = orders(&format!("Deep{depth}"));
                selected["types"].as_array_mut().unwrap().push(if depth % 2 == 0 {
                    json!({"identity": identity, "kind": "sequence", "items": item})
                } else {
                    json!({"identity": identity, "kind": "option", "inner": item})
                });
                item = identity;
            }
            selected["types"][1]["fields"].as_array_mut().unwrap().push(json!({
                "identity": format!("{}/deep", orders("Wrapped")), "name": "deep",
                "typeRef": item, "presence": "required", "nullable": false,
                "defaultKind": "none", "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true},
            }));
            let admitted = admit(&selected, &[("Wrapped", "record_value_type")], &[]);
            let structural: CheckedNodeId = serde_json::from_value(node_id(&declaration_key("Wrapped", "record_value_type"))).unwrap();
            let key = NodeKey::new("checked", vec![PathSegment::Text("Wrapped".into())], 0).unwrap();
            let names = ["sequence", "set", "bag", "ordered", "nested", "option", "optional_collection", "optional_string", "deep"];
            let declaration = SelectedExactDeclarationRow::new(
                structural.clone(), IDENTITY, SelectedExactDeclarationForm::RecordValueType,
                orders("Wrapped"), SelectedExactIdentity::Record(key.clone()),
            );
            let fields = names.map(|name| SelectedExactFieldRow::new(
                structural.clone(), IDENTITY, orders("Wrapped"),
                format!("{}/{name}", orders("Wrapped")),
                MemberId::new(MemberOwner::Node(key.clone()), name).unwrap(),
            ));
            let identities = SelectedExactIdentities::from_stage_rows(&admitted, [declaration], fields, &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor()).unwrap();
            let clone = admitted.clone();
            let projection = admitted.project_exact_type(&structural, &identities, &mut filament_contract_model::NativeJoinBudget::new(200, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(200).cursor()).unwrap();
            let work = projection.work();
            assert_eq!(admitted.project_exact_type(&structural, &identities, &mut filament_contract_model::NativeJoinBudget::new(work, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(work).cursor()), Ok(projection.clone()));
            assert_eq!(clone.project_exact_type(&structural, &identities, &mut filament_contract_model::NativeJoinBudget::new(work, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(work).cursor()), Ok(projection.clone()));
            let view = projection.record_view().unwrap();
            assert_eq!(view.record_key(), &key);
            let bounded = Some(CardinalityBound::new(0, 3).unwrap());
            let collection = |kind, element, bound| ValueType::collection(CollectionType::new(kind, element, bound));
            let mut expected = vec![
                collection(CollectionKind::Sequence, ValueType::Integer, None),
                collection(CollectionKind::Set, ValueType::Integer, None),
                collection(CollectionKind::Bag, ValueType::Integer, None),
                collection(CollectionKind::OrderedSet, ValueType::Integer, bounded),
                collection(CollectionKind::Sequence, ValueType::option(ValueType::Integer), bounded),
                ValueType::option(ValueType::Integer),
                collection(CollectionKind::Set, ValueType::Integer, bounded),
                ValueType::String,
            ];
            let mut deep = ValueType::Integer;
            for depth in 0..64 {
                deep = if depth % 2 == 0 {
                    collection(CollectionKind::Sequence, deep, None)
                } else {
                    ValueType::option(deep)
                };
            }
            expected.push(deep);
            assert_eq!(view.fields().len(), names.len());
            for (index, field) in view.fields().iter().enumerate() {
                let name = names[index];
                assert_eq!(field.ir_identity(), format!("{}/{name}", orders("Wrapped")));
                assert_eq!(field.name(), name);
                assert_eq!(field.member_id(), &MemberId::new(MemberOwner::Node(key.clone()), name).unwrap());
                assert_eq!(field.value_type(), &expected[index]);
                assert_eq!(field.presence(), if (6..8).contains(&index) { Presence::Optional } else { Presence::Required });
            }
            let mut exhausted_budget =
                filament_contract_model::NativeJoinBudget::new(work - 1, u64::MAX);
            let mut exhausted_budget_account = filament_contract_model::test_support::read_account_with_work(exhausted_budget.work_limit());
            let exhausted = admitted
                .project_exact_type(&structural, &identities, &mut exhausted_budget, &mut exhausted_budget_account.cursor())
                .unwrap_err();
            assert_eq!(clone.project_exact_type(&structural, &identities, &mut filament_contract_model::NativeJoinBudget::new(work - 1, u64::MAX), &mut filament_contract_model::test_support::read_account_with_work(work - 1).cursor()), Err(exhausted.clone()));
            assert_eq!(exhausted.code, ExactTypeProjectionErrorCode::ExhaustedWork);
            assert_eq!(exhausted.requested, None);
            assert_eq!(exhausted.at, None);
            assert_eq!(exhausted.form, None);
            crate::native_join_budget::assert_projection_stop(&exhausted_budget, exhausted.denied, exhausted.accounting.is_some());
            assert_eq!(
                exhausted.denied.unwrap().kind,
                filament_contract_model::NativeJoinChargeKind::Work
            );
            assert_eq!(exhausted.work, work - 1);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[trace("FR-352-AC-14", "FR-358-AC-5")]
#[test]
fn nested_collection_of_nominal_record_keeps_target_identity_and_refuses_missing_witness() {
    let mut selected = document(vec![
        typed_object(
            "A",
            "record",
            &[],
            &[field("next", &orders("B")).many((0, None, true, false))],
        ),
        typed_object("B", "record", &[], &[field("next", &orders("A"))]),
        typed_object(
            "Bad",
            "record",
            &[],
            &[field("float", "ix://filament/native/Clock").many((0, None, false, true))],
        ),
    ]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind": {"module": IDENTITY, "name": "record"},
        "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
    }));
    let admitted = admit(
        &selected,
        &[
            ("A", "record_value_type"),
            ("B", "record_value_type"),
            ("Bad", "record_value_type"),
        ],
        &[],
    );
    let structural = |name| -> CheckedNodeId {
        serde_json::from_value(node_id(&declaration_key(name, "record_value_type"))).unwrap()
    };
    let key =
        |name: &str| NodeKey::new("checked", vec![PathSegment::Text(name.into())], 0).unwrap();
    let rows = ["A", "B", "Bad"].map(|name| {
        SelectedExactDeclarationRow::new(
            structural(name),
            IDENTITY,
            SelectedExactDeclarationForm::RecordValueType,
            orders(name),
            SelectedExactIdentity::Record(key(name)),
        )
    });
    let fields = [("A", "next"), ("B", "next"), ("Bad", "float")].map(|(owner, name)| {
        SelectedExactFieldRow::new(
            structural(owner),
            IDENTITY,
            orders(owner),
            format!("{}/{name}", orders(owner)),
            MemberId::new(MemberOwner::Node(key(owner)), name).unwrap(),
        )
    });
    let witnesses = SelectedExactIdentities::from_stage_rows(
        &admitted,
        rows.clone(),
        fields.clone(),
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .unwrap();
    let projection = admitted
        .project_exact_type(
            &structural("A"),
            &witnesses,
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .unwrap();
    assert_eq!(
        projection.record_view().unwrap().fields()[0].value_type(),
        &ValueType::collection(CollectionType::new(
            CollectionKind::Sequence,
            ValueType::Composite(key("B")),
            None
        ))
    );
    let missing = SelectedExactIdentities::from_stage_rows(
        &admitted,
        rows.clone()
            .into_iter()
            .filter(|row| row.structural_node != structural("B")),
        fields
            .clone()
            .into_iter()
            .filter(|row| row.record_node != structural("B")),
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .unwrap();
    let refused = admitted
        .project_exact_type(
            &structural("A"),
            &missing,
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        refused.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    assert_eq!(refused.at.as_deref(), Some(&structural("B")));
    assert_eq!(refused.requested.as_deref(), Some(&structural("A")));
    assert_eq!(refused.form.as_deref(), Some("model/record_value_type"));

    let assert_stage_refusal = |declarations: Vec<SelectedExactDeclarationRow>,
                                expected_code,
                                expected_node: &CheckedNodeId| {
        let mut budget = filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX);
        let mut budget_account =
            filament_contract_model::test_support::read_account_with_work(budget.work_limit());
        let error = SelectedExactIdentities::from_stage_rows(
            &admitted,
            declarations,
            Vec::<SelectedExactFieldRow>::new(),
            &mut budget,
            &mut budget_account.cursor(),
        )
        .expect_err("invalid target identity cannot produce projection witnesses");
        assert_eq!(error.code, expected_code);
        assert_eq!(error.requested.as_deref(), Some(expected_node));
        assert_eq!(error.at.as_deref(), Some(expected_node));
        assert_eq!(error.form.as_deref(), Some("selected_identity"));
        assert_eq!(
            error.work,
            crate::native_join_budget::projection_charge(&budget, &mut budget_account).work
        );
        assert!(error.work > 0);
    };
    let mut foreign = rows[1].clone();
    foreign.structural_node.package = "foreign/package".into();
    let foreign_node = foreign.structural_node.clone();
    assert_stage_refusal(
        vec![rows[0].clone(), foreign],
        ExactTypeProjectionErrorCode::ForeignNode,
        &foreign_node,
    );
    assert_stage_refusal(
        vec![rows[0].clone(), rows[1].clone(), rows[1].clone()],
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
        &structural("B"),
    );
    let mut wrong_form = rows[1].clone();
    wrong_form.form = SelectedExactDeclarationForm::ObjectType;
    assert_stage_refusal(
        vec![rows[0].clone(), wrong_form],
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
        &structural("B"),
    );
    let unsupported = admitted
        .project_exact_type(
            &structural("Bad"),
            &witnesses,
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        unsupported.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    assert_eq!(unsupported.requested.as_deref(), Some(&structural("Bad")));
}

fn orders(short: &str) -> String {
    format!("ix://acme/orders/{short}")
}

fn node_id(key: &str) -> Value {
    if let Some(parts) = key.strip_prefix("carried_quantity:") {
        let (unit, carrier) = parts.split_once(';').expect("carried Rational operands");
        return structural_id(
            "test/families",
            vec![
                json!("scalar_type"),
                json!("carried_quantity"),
                node_id(unit),
                node_id(carrier),
                json!("rounding"),
                node_id("scalar_type/text"),
                json!("exact"),
            ],
            0,
        );
    }
    if let Some(model) = key.strip_prefix("model:") {
        let mut parts = model.splitn(3, ':');
        let tag = parts.next().expect("model tag");
        let form = parts.next().expect("model form");
        let declaration = parts.next().expect("model declaration");
        return structural_id(
            IDENTITY,
            vec![json!(tag), json!(form), json!(declaration)],
            0,
        );
    }
    if let Some(form) = key.strip_prefix("scalar_type/") {
        return structural_id("test/families", vec![json!("scalar_type"), json!(form)], 0);
    }
    for form in [
        "reference",
        "option",
        "set",
        "bag",
        "sequence",
        "ordered_set",
    ] {
        if let Some(operand) = key.strip_prefix(&format!("composite_type/{form}/")) {
            return structural_id(
                "test/families",
                vec![json!("composite_type"), json!(form), node_id(operand)],
                0,
            );
        }
    }
    if let Some(bounds) = key.strip_prefix("bounded_domain/integer_range/") {
        let (lower, upper) = bounds.split_once('/').expect("integer range bounds");
        return structural_id(
            "test/families",
            vec![
                json!("bounded_domain"),
                json!("integer_range"),
                json!("min"),
                node_id("scalar_type/integer"),
                json!(lower),
                json!("max"),
                json!(upper),
            ],
            0,
        );
    }
    if let Some(bounds) = key.strip_prefix("bounded_domain/rational_range/") {
        let parts = bounds.split('/').collect::<Vec<_>>();
        let [nmin, nmax, dmin, dmax] = parts.as_slice() else {
            panic!("rational range bounds");
        };
        return structural_id(
            "test/families",
            vec![
                json!("bounded_domain"),
                json!("rational_range"),
                json!("numerator_min"),
                node_id("scalar_type/integer"),
                json!(nmin),
                json!("numerator_max"),
                json!(nmax),
                json!("denominator_min"),
                json!(dmin),
                json!("denominator_max"),
                json!(dmax),
            ],
            0,
        );
    }
    if let Some(bounds) = key.strip_prefix("bounded_domain/text_bounds/") {
        let (lower, rest) = bounds.split_once('/').expect("text lower");
        let (upper, profile) = rest.split_once('/').expect("text upper and profile");
        return structural_id(
            "test/families",
            vec![
                json!("bounded_domain"),
                json!("text_bounds"),
                json!("min"),
                node_id("scalar_type/integer"),
                json!(lower),
                json!("max"),
                json!(upper),
                json!("text_profile"),
                node_id("scalar_type/text"),
                json!(profile),
            ],
            0,
        );
    }
    if let Some(bounds) = key.strip_prefix("bounded_domain/collection_bounds/") {
        let (collection_and_lower, upper) = bounds.rsplit_once('/').expect("collection upper");
        let (collection, lower) = collection_and_lower
            .rsplit_once('/')
            .expect("collection lower");
        return structural_id(
            "test/families",
            vec![
                json!("bounded_domain"),
                json!("collection_bounds"),
                json!("min"),
                node_id("scalar_type/integer"),
                json!(lower),
                json!("max"),
                json!(upper),
                node_id(collection),
            ],
            0,
        );
    }
    fixture_node_id(key)
}

fn path_label(id: &CheckedNodeId) -> String {
    match id.path.as_slice() {
        [CheckedNodePathSegment::Name(name)] => name.to_string(),
        [CheckedNodePathSegment::Name(tag), CheckedNodePathSegment::Name(form), CheckedNodePathSegment::Name(declaration)]
            if id.package.as_ref() == IDENTITY =>
        {
            format!("model:{tag}:{form}:{declaration}")
        }
        [CheckedNodePathSegment::Name(first), CheckedNodePathSegment::Name(second)] => {
            format!("qualified:{first}/{second}")
        }
        other => panic!("unexpected fixture identity path {other:?}"),
    }
}

fn empty() -> Value {
    json!({"term": "aggregate", "members": []})
}

fn reference(key: &str) -> Value {
    json!({"term": "reference", "target": node_id(key)})
}

fn wire_node(
    key: &str,
    tag: &str,
    form: &str,
    semantic_type: &str,
    dependencies: &[&str],
    body: Value,
) -> Value {
    {
        let mut node = json!({
            "node_id": node_id(key),
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": tag,
            "semantic_form": form,
            "semantic_type": node_id(semantic_type),
            "dependencies": dependencies.iter().map(|key| node_id(key)).collect::<Vec<_>>(),
            "occurrences": [{"role": "type", "ordinal": 0}],
            "body": body,
        });
        crate::support::checked_package::carry_check_mode(&mut node);
        node
    }
}

/// The model declaration node key of `short`, a declaration of the selected
/// domain package, in `form`.
fn declaration_key(short: &str, form: &str) -> String {
    let tag = if form == "relationship" {
        "relation"
    } else {
        "model"
    };
    format!("model:{tag}:{form}:{}", orders(short))
}

/// A member type, as a test states it: a node key is derived from it here.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Ty {
    Boolean,
    Integer,
    Float32,
    Float64,
    String,
    Uuid,
    Timestamp,
    Bytes,
    JsonObject,
    Clock,
    ClockReference,
    Range(i128, i128),
    RationalRange(i128, i128, i128, i128),
    TextBounds(u64, u64, String),
    /// `Reference<O>`, by the key of `O`'s model declaration node.
    Reference(String),
    Record(String),
    Tuple(String),
    Variant(String),
    Quantity(String),
    CarriedRational(String, Box<Ty>),
    Option(Box<Ty>),
    Collection(Kind, Box<Ty>, Option<(u64, u64)>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Set,
    Bag,
    Sequence,
    OrderedSet,
}

impl Kind {
    fn form(self) -> &'static str {
        match self {
            Self::Set => "set",
            Self::Bag => "bag",
            Self::Sequence => "sequence",
            Self::OrderedSet => "ordered_set",
        }
    }
}

fn ty_of(member: &CheckedMemberType) -> Ty {
    match member {
        CheckedMemberType::Boolean => Ty::Boolean,
        CheckedMemberType::Integer => Ty::Integer,
        CheckedMemberType::Float32 => Ty::Float32,
        CheckedMemberType::Float64 => Ty::Float64,
        CheckedMemberType::String => Ty::String,
        CheckedMemberType::Uuid => Ty::Uuid,
        CheckedMemberType::Timestamp => Ty::Timestamp,
        CheckedMemberType::Bytes => Ty::Bytes,
        CheckedMemberType::JsonObject => Ty::JsonObject,
        CheckedMemberType::Clock => Ty::Clock,
        CheckedMemberType::ClockReference => Ty::ClockReference,
        CheckedMemberType::IntRange { lower, upper } => Ty::Range(*lower, *upper),
        CheckedMemberType::RationalRange {
            numerator_min,
            numerator_max,
            denominator_min,
            denominator_max,
        } => Ty::RationalRange(
            *numerator_min,
            *numerator_max,
            *denominator_min,
            *denominator_max,
        ),
        CheckedMemberType::TextBounds {
            lower,
            upper,
            profile,
        } => Ty::TextBounds(*lower, *upper, profile.to_string()),
        CheckedMemberType::DecimalRange { .. } => {
            unreachable!("this fixture declares no decimal member types")
        }
        CheckedMemberType::Reference(target) => Ty::Reference(path_label(target)),
        CheckedMemberType::Record(target) => Ty::Record(path_label(target)),
        CheckedMemberType::Tuple(target) => Ty::Tuple(path_label(target)),
        CheckedMemberType::Variant(target) => Ty::Variant(path_label(target)),
        CheckedMemberType::Quantity(target) => Ty::Quantity(path_label(target)),
        CheckedMemberType::CarriedRational { unit, carrier } => {
            Ty::CarriedRational(path_label(unit), Box::new(ty_of(carrier)))
        }
        CheckedMemberType::Option(element) => Ty::Option(Box::new(ty_of(element))),
        CheckedMemberType::Collection {
            kind,
            element,
            bounds,
        } => Ty::Collection(
            match kind {
                CheckedCollectionKind::Set => Kind::Set,
                CheckedCollectionKind::Bag => Kind::Bag,
                CheckedCollectionKind::Sequence => Kind::Sequence,
                CheckedCollectionKind::OrderedSet => Kind::OrderedSet,
            },
            Box::new(ty_of(element)),
            *bounds,
        ),
    }
}

fn bounds_body(integer: &str, lower: &str, upper: &str) -> Value {
    let binding = |name: &str, value: &str| {
        json!({"term": "binding", "name": name, "value": {
            "term": "literal", "type": node_id(integer), "value_kind": "integer", "value": value,
        }})
    };
    json!({"term": "aggregate", "members": [binding("min", lower), binding("max", upper)]})
}

/// Adds the nodes of `ty` under assigned structural paths and returns its path.
fn type_nodes(ty: &Ty, nodes: &mut BTreeMap<String, Value>) -> String {
    let mut add = |key: String, node: Value| {
        nodes.entry(key.clone()).or_insert(node);
        key
    };
    match ty {
        Ty::Boolean
        | Ty::Integer
        | Ty::Float32
        | Ty::Float64
        | Ty::String
        | Ty::Uuid
        | Ty::Timestamp
        | Ty::Bytes
        | Ty::JsonObject
        | Ty::Clock
        | Ty::ClockReference => {
            let form = match ty {
                Ty::Boolean => "boolean",
                Ty::Integer => "integer",
                Ty::Float32 => "float32",
                Ty::Float64 => "float64",
                Ty::String => "string",
                Ty::Uuid => "uuid",
                Ty::Timestamp => "timestamp",
                Ty::Bytes => "bytes",
                Ty::JsonObject => "json_object",
                Ty::Clock => "clock",
                Ty::ClockReference => "clock_reference",
                _ => unreachable!("matched scalar types"),
            };
            let key = format!("scalar_type/{form}");
            let node = wire_node(&key, "scalar_type", form, &key, &[], empty());
            add(key, node)
        }
        Ty::Range(lower, upper) => {
            let integer = type_nodes(&Ty::Integer, nodes);
            let body = bounds_body(&integer, &lower.to_string(), &upper.to_string());
            let key = format!("bounded_domain/integer_range/{lower}/{upper}");
            let node = wire_node(
                &key,
                "bounded_domain",
                "integer_range",
                &integer,
                &[&integer],
                body,
            );
            nodes.entry(key.clone()).or_insert(node);
            key
        }
        Ty::RationalRange(numerator_min, numerator_max, denominator_min, denominator_max) => {
            let integer = type_nodes(&Ty::Integer, nodes);
            let rational = "scalar_type/rational".to_owned();
            nodes.entry(rational.clone()).or_insert_with(|| {
                wire_node(
                    &rational,
                    "scalar_type",
                    "rational",
                    &rational,
                    &[],
                    empty(),
                )
            });
            let binding = |name: &str, value: i128| {
                json!({"term":"binding","name":name,
                "value":{"term":"literal","type":node_id(&integer),
                "value":value.to_string(),"value_kind":"integer"}})
            };
            let body = json!({"term":"aggregate","members":[
                binding("numerator_min", *numerator_min),
                binding("numerator_max", *numerator_max),
                binding("denominator_min", *denominator_min),
                binding("denominator_max", *denominator_max)]});
            let key = format!(
                "bounded_domain/rational_range/{numerator_min}/{numerator_max}/{denominator_min}/{denominator_max}"
            );
            nodes.entry(key.clone()).or_insert_with(|| {
                wire_node(
                    &key,
                    "bounded_domain",
                    "rational_range",
                    &rational,
                    &[],
                    body,
                )
            });
            key
        }
        Ty::CarriedRational(unit, carrier) => {
            let carrier = type_nodes(carrier, nodes);
            let text = "scalar_type/text".to_owned();
            nodes
                .entry(text.clone())
                .or_insert_with(|| wire_node(&text, "scalar_type", "text", &text, &[], empty()));
            let key = format!("carried_quantity:{unit};{carrier}");
            let body = json!({"term":"aggregate","members":[
                {"term":"binding","name":"unit","value":{"term":"reference","target":node_id(unit)}},
                {"term":"binding","name":"carrier","value":{"term":"reference","target":node_id(&carrier)}},
                {"term":"binding","name":"rounding","value":{"term":"literal","type":node_id(&text),"value":"exact","value_kind":"text"}}
            ]});
            nodes.entry(key.clone()).or_insert_with(|| {
                wire_node(
                    &key,
                    "scalar_type",
                    "carried_quantity",
                    &key,
                    &[unit, &carrier],
                    body,
                )
            });
            key
        }
        Ty::TextBounds(lower, upper, profile) => {
            let integer = type_nodes(&Ty::Integer, nodes);
            let text = "scalar_type/text".to_owned();
            nodes
                .entry(text.clone())
                .or_insert_with(|| wire_node(&text, "scalar_type", "text", &text, &[], empty()));
            let binding = |name: &str, ty: &str, value: String, value_kind: &str| {
                json!({
                    "term":"binding", "name":name, "value":{
                        "term":"literal", "type":node_id(ty), "value":value,
                        "value_kind":value_kind
                    }
                })
            };
            let body = json!({"term":"aggregate", "members":[
                binding("min", &integer, lower.to_string(), "integer"),
                binding("max", &integer, upper.to_string(), "integer"),
                binding("text_profile", &text, profile.clone(), "text")
            ]});
            let key = format!("bounded_domain/text_bounds/{lower}/{upper}/{profile}");
            nodes.entry(key.clone()).or_insert_with(|| {
                wire_node(&key, "bounded_domain", "text_bounds", &text, &[&text], body)
            });
            key
        }
        Ty::Reference(target) => {
            let body = json!({"term": "aggregate", "members": [reference(target)]});
            let key = format!("composite_type/reference/{target}");
            let node = wire_node(&key, "composite_type", "reference", &key, &[target], body);
            add(key, node)
        }
        Ty::Record(target) | Ty::Tuple(target) | Ty::Variant(target) | Ty::Quantity(target) => {
            target.clone()
        }
        Ty::Option(element) => {
            let element = type_nodes(element, nodes);
            let body = json!({"term": "aggregate", "members": [reference(&element)]});
            let key = format!("composite_type/option/{element}");
            let node = wire_node(&key, "composite_type", "option", &key, &[&element], body);
            nodes.entry(key.clone()).or_insert(node);
            key
        }
        Ty::Collection(kind, element, bounds) => {
            let element = type_nodes(element, nodes);
            let body = json!({"term": "aggregate", "members": [reference(&element)]});
            let collection = format!("composite_type/{}/{element}", kind.form());
            let node = wire_node(
                &collection,
                "composite_type",
                kind.form(),
                &collection,
                &[&element],
                body,
            );
            nodes.entry(collection.clone()).or_insert(node);
            let Some((lower, upper)) = bounds else {
                return collection;
            };
            let integer = type_nodes(&Ty::Integer, nodes);
            let body = bounds_body(&integer, &lower.to_string(), &upper.to_string());
            let key = format!("bounded_domain/collection_bounds/{collection}/{lower}/{upper}");
            let node = wire_node(
                &key,
                "bounded_domain",
                "collection_bounds",
                &collection,
                &[&collection],
                body,
            );
            nodes.entry(key.clone()).or_insert(node);
            key
        }
    }
}

// --- the domain package document -------------------------------------------------

/// `(lower, upper, ordered, unique)` of a declared multiplicity; `upper`
/// `None` is unbounded.
type Multiplicity = (u64, Option<u64>, bool, bool);

const ONE: Multiplicity = (1, Some(1), false, true);

struct Field {
    name: &'static str,
    type_ref: String,
    optional: bool,
    multiplicity: Multiplicity,
    redefines: Option<String>,
}

fn field(name: &'static str, type_ref: &str) -> Field {
    Field {
        name,
        type_ref: type_ref.to_owned(),
        optional: false,
        multiplicity: ONE,
        redefines: None,
    }
}

impl Field {
    fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    fn many(mut self, multiplicity: Multiplicity) -> Self {
        self.multiplicity = multiplicity;
        self
    }

    fn redefining(mut self, member: &str) -> Self {
        self.redefines = Some(member.to_owned());
        self
    }
}

const NATIVE: &str = "ix://filament/native/";

fn object(short: &str, supertypes: &[&str], fields: &[Field]) -> Value {
    typed_object(short, "entity", supertypes, fields)
}

fn typed_object(short: &str, kind: &str, supertypes: &[&str], fields: &[Field]) -> Value {
    let node = orders(short);
    let fields: Vec<Value> = fields
        .iter()
        .map(|field| {
            let (lower, upper, ordered, unique) = field.multiplicity;
            let mut multiplicity = json!({"lower": lower, "ordered": ordered, "unique": unique});
            if let Some(upper) = upper {
                multiplicity["upper"] = json!(upper);
            }
            let mut declared = json!({
                "identity": format!("{node}/{}", field.name), "name": field.name,
                "typeRef": field.type_ref,
                "presence": if field.optional { "optional" } else { "required" },
                "nullable": false, "defaultKind": "none", "multiplicity": multiplicity,
            });
            if let Some(target) = &field.redefines {
                declared["redefines"] = json!(target);
            }
            declared
        })
        .collect();
    json!({
        "identity": node, "displayName": short,
        "kind": {"module": "acme/orders", "name": kind},
        "roles": [], "constraints": [], "extensions": [], "unknownPolicy": "reject",
        "supertypes": supertypes.iter().map(|short| orders(short)).collect::<Vec<_>>(),
        "fields": fields, "operations": [],
    })
}

fn process(short: &str, supertypes: &[&str], fields: &[Field]) -> Value {
    let identity = if fields.is_empty() {
        "run"
    } else {
        fields[0].name
    };
    let default_fields = [field("run", "ix://filament/native/UUID")];
    let mut declared = typed_object(
        short,
        "process",
        supertypes,
        if fields.is_empty() {
            &default_fields
        } else {
            fields
        },
    );
    declared["identityFields"] = json!([format!("{}/{identity}", orders(short))]);
    declared["steps"] = json!([{
        "identity":format!("{}/advance", orders(short)),
        "name":"advance", "stepKind":"command", "consumes":[], "emits":[]
    }]);
    declared
}

/// A value type of `scalar` with `min` and `max` constraints, written as the
/// decimal text a bound past 2^53 needs.
fn value_type(short: &str, scalar: &str, bounds: Option<(&str, &str)>) -> Value {
    let constraints: Vec<Value> = bounds
        .into_iter()
        .flat_map(|(min, max)| {
            [
                json!({"keyword": "min", "operands": {"value": min}}),
                json!({"keyword": "max", "operands": {"value": max}}),
            ]
        })
        .collect();
    json!({
        "identity": orders(short), "displayName": short,
        "kind": {"module": "acme/orders", "name": "digit"}, "roles": [], "extensions": [],
        "unknownPolicy": "reject", "scalar": scalar, "constraints": constraints,
    })
}

fn document(types: Vec<Value>) -> Value {
    json!({
        "contractVersion": "2.0.0",
        "package": {"identity": IDENTITY, "version": "1.0.0"},
        "constructs": [
            {"kind": {"module": "acme/orders", "name": "entity"},
             "construct": {"meaning": "filament.meaning.model.object-type/v1"}},
            {"kind": {"module": "acme/orders", "name": "digit"},
             "construct": {"meaning": "filament.meaning.model.value-type/v1"}},
            {"kind": {"module": "acme/orders", "name": "interface"},
             "construct": {"meaning": "filament.meaning.systems.interface/v1"}},
            {"kind": {"module": "acme/orders", "name": "event"},
             "construct": {"meaning": "filament.meaning.model.event-type/v1"}},
        ],
        "types": types,
    })
}

fn thousand() -> Value {
    value_type("Thousand", "integer", Some(("0", "1000")))
}

// --- the package ------------------------------------------------------------------

/// A read of `field` on `owner`, typed `ty`: an `expression`/`query`
/// application of `filament.op.record.project` over the owner's declaration node.
struct Read {
    owner: &'static str,
    field: &'static str,
    ty: Ty,
}

/// A package selecting `document`, with a model declaration node for each of
/// `declared` (`(short name, form)`) and one read node per entry of `reads`;
/// returns the package, its evidence and the position of each read.
fn package(
    document: &Value,
    declared: &[(&str, &str)],
    reads: &[Read],
) -> (Value, CheckedPackageEvidence, Vec<usize>) {
    let mut package = nominal_package(&[]);
    let mut nodes: BTreeMap<String, Value> = BTreeMap::new();
    let mut ordered: Vec<Value> = Vec::new();
    for (short, form) in declared {
        let key = declaration_key(short, form);
        let tag = if *form == "relationship" {
            "relation"
        } else {
            "model"
        };
        let mut node = wire_node(&key, tag, form, &key, &[], empty());
        if matches!(
            *form,
            OBJECT
                | INTERFACE
                | "relationship"
                | "record_value_type"
                | "event_type"
                | "tuple_value_type"
                | "variant_type"
                | "process"
                | "state_machine"
                | "persistence_interface"
        ) {
            node["owner"] = json!({
                "kind": "model", "identity": IDENTITY, "node": orders(short),
            });
        }
        ordered.push(node);
    }
    let mut read_nodes = Vec::new();
    let mut read_offsets = Vec::new();
    for (read_index, read) in reads.iter().enumerate() {
        let ty = type_nodes(&read.ty, &mut nodes);
        let form = declared
            .iter()
            .find_map(|(short, form)| (*short == read.owner).then_some(*form))
            .expect("the read owner has a declaration");
        let owner = declaration_key(read.owner, form);
        let (argument, dependencies, member) = if form == "record_value_type" {
            (
                reference(&owner),
                vec![owner.clone()],
                json!({"kind": "field", "declaration": node_id(&owner), "name": read.field}),
            )
        } else {
            let reference_type = type_nodes(&Ty::Reference(owner.clone()), &mut nodes);
            let deref_key = format!("expression/deref/{}/{read_index}", read.owner);
            let deref_body = json!({
                "term": "application", "operator": "deref",
                "operation": {"identity": "filament.op.model.deref", "laws": [],
                    "mode": null, "member": null, "leaves": []},
                "result_type": node_id(&owner),
                "arguments": [reference(&reference_type)]
            });
            read_nodes.push(wire_node(
                &deref_key,
                "expression",
                "deref",
                &owner,
                &[&reference_type],
                deref_body,
            ));
            (
                reference(&deref_key),
                vec![owner.clone(), deref_key],
                json!({"kind": "field", "declaration": node_id(&owner),
                    "name": read.field, "read_form": "bare"}),
            )
        };
        let body = json!({
            "term": "application",
            "operator": "query",
            "operation": {
                "identity": "filament.op.record.project", "laws": [], "mode": null,
                "member": member,
                "leaves": [],
            },
            "result_type": node_id(&ty),
            "arguments": [argument],
        });
        let key = format!(
            "expression/query/{}/{}/{}",
            read.owner, read.field, read_index
        );
        read_offsets.push(read_nodes.len());
        let dependencies = dependencies.iter().map(String::as_str).collect::<Vec<_>>();
        read_nodes.push(wire_node(
            &key,
            "expression",
            "query",
            &ty,
            &dependencies,
            body,
        ));
    }
    let mut graph: Vec<Value> = nodes.into_values().collect();
    graph.extend(ordered);
    let first_read = graph.len();
    graph.extend(read_nodes);
    let base = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("base nodes")
        .len();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend(graph);
    select_model(&mut package, IDENTITY);
    settle(&mut package);
    let evidence = evidence_with_document(&package, IDENTITY, document);
    let positions = read_offsets
        .into_iter()
        .map(|offset| base + first_read + offset)
        .collect();
    (package, evidence, positions)
}

/// The pointer of the owner of the `model_root` selecting `identity`, where the
/// reader locates a fault of the selected document.
fn root_owner(package: &Value, identity: &str) -> String {
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| {
            node["semantic_form"] == "model_root" && node["owner"]["identity"] == identity
        })
        .expect("selected root");
    format!("/semantic_graph/nodes/{position}/owner")
}

fn read_with(
    package: &Value,
    evidence: &CheckedPackageEvidence,
    limits: CheckedPackageReadLimits,
) -> CheckedPackageV2ReadResult {
    let mut wire = package.clone();
    index_fixture_node_ids(&mut wire);
    crate::read_and_account(&canonical(&wire), limits, evidence)
}

fn admit(document: &Value, declared: &[(&str, &str)], reads: &[Read]) -> CheckedPackageV2 {
    let (package, evidence, _) = self::package(document, declared, reads);
    match read_with(&package, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("expected admission, got {other:?}"),
    }
}

/// Trace: FR-038-AC-420, FSpec FR-322-AC-68, TC-281 EV-01/EV-02.
#[trace("TC-048", "TC-281", "FR-038-AC-420")]
#[test]
fn tc_281_event_type_model_owner_joins_only_selected_event_declarations() {
    let mut event = typed_object(
        "OrderPlaced",
        "event",
        &[],
        &[field("occurred_at", "ix://filament/native/Timestamp")],
    );
    event["occurrenceField"] = json!(format!("{}/occurred_at", orders("OrderPlaced")));
    let mut selected = document(vec![
        event,
        typed_object("Money", "record", &[], &[]),
        object("Order", &[], &[]),
    ]);
    selected["constructs"]
        .as_array_mut()
        .expect("construct catalog")
        .push(json!({
            "kind": {"module": IDENTITY, "name": "record"},
            "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
        }));
    let (base, evidence, _) = package(&selected, &[("OrderPlaced", "event_type")], &[]);
    let position = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["semantic_form"] == "event_type")
        .expect("event node");
    assert_eq!(
        base["semantic_graph"]["nodes"][position]["owner"]["kind"],
        "model"
    );
    assert!(matches!(
        read_with(&base, &evidence, CheckedPackageReadLimits::bounded()),
        CheckedPackageV2ReadResult::Admitted(_)
    ));

    for wrong in ["Money", "Order", "Absent"] {
        let mut package = base.clone();
        package["semantic_graph"]["nodes"][position]["owner"]["node"] = json!(orders(wrong));
        settle(&mut package);
        let CheckedPackageV2ReadResult::Refused(refusal) =
            read_with(&package, &evidence, CheckedPackageReadLimits::bounded())
        else {
            panic!("EV-02 owner naming {wrong} must refuse");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::MissingDeclaration,
            "{wrong}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MissingSelection),
            "{wrong}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("/semantic_graph/nodes/{position}/node_id").as_str()),
            "{wrong}"
        );
    }

    let pointer = format!("/semantic_graph/nodes/{position}");
    let mut absent = base.clone();
    absent["semantic_graph"]["nodes"][position]
        .as_object_mut()
        .expect("event node")
        .remove("owner");
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with(&absent, &evidence, CheckedPackageReadLimits::bounded())
    else {
        panic!("ownerless event must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(pointer.as_str())
    );

    let mut source = base.clone();
    let selected_source = &base["lock"]["sources"][0];
    source["semantic_graph"]["nodes"][position]["owner"] = json!({
        "kind": "source", "authority": selected_source["authority"],
        "identity": selected_source["identity"],
    });
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with(&source, &evidence, CheckedPackageReadLimits::bounded())
    else {
        panic!("source-owned undeclared event must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("{pointer}/owner").as_str())
    );
}

/// The public runtime projection returns selected record and object facts.
#[test]
fn selected_runtime_types_keep_record_and_object_fields_and_parents() {
    let mut selected = document(vec![
        typed_object(
            "Receipt",
            "record",
            &[],
            &[field("total", "ix://filament/native/Integer")],
        ),
        object(
            "Base",
            &[],
            &[field("enabled", "ix://filament/native/Boolean")],
        ),
        object(
            "Child",
            &["Base"],
            &[field("count", "ix://filament/native/Integer")],
        ),
    ]);
    selected["constructs"]
        .as_array_mut()
        .expect("construct catalog")
        .push(json!({
            "kind": {"module": IDENTITY, "name": "record"},
            "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
        }));
    let admitted = admit(
        &selected,
        &[
            ("Receipt", "record_value_type"),
            ("Base", OBJECT),
            ("Child", OBJECT),
        ],
        &[],
    );
    let structural = |short, form| -> CheckedNodeId {
        serde_json::from_value(node_id(&declaration_key(short, form)))
            .expect("structural declaration")
    };
    let record = structural("Receipt", "record_value_type");
    let base = structural("Base", OBJECT);
    let child = structural("Child", OBJECT);
    let record_key =
        NodeKey::new("checked", vec![PathSegment::Text("Receipt".into())], 0).expect("record key");
    let base_key = EffectiveId::new(None, OriginalDeclarationKey::new(IDENTITY, orders("Base")));
    let child_key = EffectiveId::new(None, OriginalDeclarationKey::new(IDENTITY, orders("Child")));
    let record_row = SelectedExactDeclarationRow::new(
        record.clone(),
        IDENTITY,
        SelectedExactDeclarationForm::RecordValueType,
        orders("Receipt"),
        SelectedExactIdentity::Record(record_key.clone()),
    );
    let base_row = SelectedExactDeclarationRow::new(
        base.clone(),
        IDENTITY,
        SelectedExactDeclarationForm::ObjectType,
        orders("Base"),
        SelectedExactIdentity::Object(base_key.clone()),
    );
    let child_row = SelectedExactDeclarationRow::new(
        child.clone(),
        IDENTITY,
        SelectedExactDeclarationForm::ObjectType,
        orders("Child"),
        SelectedExactIdentity::Object(child_key.clone()),
    );
    let record_field = SelectedExactFieldRow::new(
        record.clone(),
        IDENTITY,
        orders("Receipt"),
        format!("{}/total", orders("Receipt")),
        MemberId::new(MemberOwner::Node(record_key.clone()), "total").expect("member id"),
    );
    let witnessed = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [record_row.clone(), base_row.clone(), child_row.clone()],
        [record_field.clone()],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("selected rows join");
    let complete = admitted
        .project_selected_type_declarations(
            &witnessed,
            &[],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor(),
        )
        .expect("selected record/object view");
    assert_eq!(complete.records().len(), 1);
    assert_eq!(complete.records()[0].view().record_key(), &record_key);
    assert_eq!(complete.records()[0].view().fields()[0].name(), "total");
    assert_eq!(
        complete.records()[0].view().fields()[0].value_type(),
        &ValueType::Integer
    );
    assert_eq!(complete.objects().len(), 2);
    let projected_child = complete
        .objects()
        .iter()
        .find(|object| object.effective_id() == &child_key)
        .expect("selected child");
    assert_eq!(projected_child.supertypes(), &[base_key]);
    assert_eq!(
        projected_child
            .declared_fields()
            .iter()
            .map(|field| field.name())
            .collect::<Vec<_>>(),
        ["count"]
    );
    assert_eq!(
        projected_child
            .fields()
            .iter()
            .map(|field| (field.name(), field.value_type()))
            .collect::<Vec<_>>(),
        [
            ("enabled", &ValueType::Boolean),
            ("count", &ValueType::Integer)
        ]
    );
    assert_eq!(
        admitted.clone().project_selected_type_declarations(
            &witnessed,
            &[],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor()
        ),
        Ok(complete.clone())
    );
    assert!(complete.work() > 0);

    let mut extra_selected = selected.clone();
    extra_selected["types"]
        .as_array_mut()
        .expect("selected types")
        .push(object("Unrepresented", &[], &[]));
    let incomplete_graph = admit(
        &extra_selected,
        &[
            ("Receipt", "record_value_type"),
            ("Base", OBJECT),
            ("Child", OBJECT),
        ],
        &[],
    );
    let same_rows = SelectedExactIdentities::from_stage_rows(
        &incomplete_graph,
        [record_row.clone(), base_row.clone(), child_row.clone()],
        [record_field.clone()],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("represented rows still join");
    let unrepresented = incomplete_graph
        .project_selected_type_declarations(
            &same_rows,
            &[],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor(),
        )
        .expect_err("an unrepresented selected object refuses the whole view");
    assert_eq!(
        unrepresented.code,
        ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration
    );

    let missing_child = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [record_row, base_row],
        [record_field],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("other selected rows join");
    let refusal = admitted
        .project_selected_type_declarations(
            &missing_child,
            &[],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor(),
        )
        .expect_err("missing object witness refuses the whole view");
    assert_eq!(
        refusal.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    assert_eq!(refusal.at.as_deref(), Some(&child));
    let exhausted = admitted
        .project_selected_type_declarations(
            &witnessed,
            &[],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1).cursor(),
        )
        .expect_err("finite work limit is charged before a view exists");
    assert_eq!(exhausted.code, ExactTypeProjectionErrorCode::ExhaustedWork);
    assert_eq!(exhausted.work, 1);
}

/// Trace: FR-357-AC-5, FR-357-AC-6, FR-357-AC-7.
#[test]
fn selected_facts_join_only_explicit_model_field_and_charge_full_emission_rows() {
    let mut selected = document(vec![typed_object(
        "Receipt",
        "record",
        &[],
        &[
            field("total", "ix://filament/native/Integer"),
            field("note", "ix://filament/native/String").optional(),
            field("raw", "ix://filament/native/Clock"),
        ],
    )]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind": {"module": IDENTITY, "name": "record"},
        "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
    }));
    let (mut wire, evidence, _) =
        self::package(&selected, &[("Receipt", "record_value_type")], &[]);
    let boolean = "scalar_type/boolean";
    let equality = "selected/equality";
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(wire_node(
            boolean,
            "scalar_type",
            "boolean",
            boolean,
            &[],
            empty(),
        ));
    let mut equality_node = wire_node(
        equality,
        "expression",
        "binary",
        boolean,
        &[boolean],
        json!({"term":"application", "operator":"binary",
            "operation":{"identity":"filament.op.boolean.eq", "laws":[], "mode":null,
                "member":null, "leaves":[]},
            "result_type":node_id(boolean),
            "arguments":[reference(boolean), reference(boolean)]}),
    );
    equality_node["occurrences"] = json!([{"role":"expression", "ordinal":0}]);
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(equality_node);
    wire["checked_term_data"] = json!({
        "equality_decisions":[{
            "application":node_id(equality),
            "occurrence":{"role":"expression","ordinal":0},
            "term_path":[], "operator":"equal", "schedule":"plan",
            "left":{"operand":0,"source_type":node_id(boolean),"conversion_target":null},
            "right":{"operand":1,"source_type":node_id(boolean),"conversion_target":null},
            "units":[],"enum_members":[]
        }],
        "protocol_locations":[],"dispatch_tables":[],"clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims":[]
    });
    settle(&mut wire);
    let admitted = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("selected model and equality fixture must admit: {other:?}"),
    };
    let record: CheckedNodeId =
        serde_json::from_value(node_id(&declaration_key("Receipt", "record_value_type"))).unwrap();
    let record_key = NodeKey::new("checked", vec![PathSegment::Text("Receipt".into())], 0).unwrap();
    let declaration = SelectedExactDeclarationRow::new(
        record.clone(),
        IDENTITY,
        SelectedExactDeclarationForm::RecordValueType,
        orders("Receipt"),
        SelectedExactIdentity::Record(record_key.clone()),
    );
    let field_row = SelectedExactFieldRow::new(
        record.clone(),
        IDENTITY,
        orders("Receipt"),
        format!("{}/total", orders("Receipt")),
        MemberId::new(MemberOwner::Node(record_key.clone()), "total").unwrap(),
    );
    let optional_row = SelectedExactFieldRow::new(
        record.clone(),
        IDENTITY,
        orders("Receipt"),
        format!("{}/note", orders("Receipt")),
        MemberId::new(MemberOwner::Node(record_key.clone()), "note").unwrap(),
    );
    let raw_row = SelectedExactFieldRow::new(
        record.clone(),
        IDENTITY,
        orders("Receipt"),
        format!("{}/raw", orders("Receipt")),
        MemberId::new(MemberOwner::Node(record_key), "raw").unwrap(),
    );
    let selected_field = SelectedFactFieldId {
        record: record.clone(),
        original_identity: format!("{}/total", orders("Receipt")).into(),
    };
    let optional_field = SelectedFactFieldId {
        record: record.clone(),
        original_identity: format!("{}/note", orders("Receipt")).into(),
    };
    let raw_field = SelectedFactFieldId {
        record: record.clone(),
        original_identity: format!("{}/raw", orders("Receipt")).into(),
    };
    let ids = SelectedFactIds {
        declarations: std::slice::from_ref(&record),
        fields: std::slice::from_ref(&selected_field),
        equalities: &[],
    };
    let extra = SelectedExactDeclarationRow::new(
        serde_json::from_value(node_id("scalar_type/integer")).unwrap(),
        "unrelated/document",
        SelectedExactDeclarationForm::RecordValueType,
        "unrelated/declaration",
        SelectedExactIdentity::Record(
            NodeKey::new("other", vec![PathSegment::Text("unrelated".into())], 0).unwrap(),
        ),
    );
    let declarations = [declaration.clone()];
    let fields = [field_row.clone(), optional_row.clone(), raw_row];
    let rows = SelectedFactRows {
        declarations: &declarations,
        fields: &fields,
        source_units: &[],
        equality_applications: &[],
        equality_facts: &[],
    };
    let complete = admitted
        .project_selected_facts(
            ids,
            rows,
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
        )
        .unwrap();
    assert_eq!(complete.declarations, vec![declaration.clone()]);
    assert_eq!(complete.fields.len(), 1);
    assert_eq!(complete.fields[0].row, field_row);
    assert_eq!(complete.fields[0].name.as_ref(), "total");
    assert_eq!(complete.fields[0].order, 0);
    assert_eq!(complete.fields[0].presence, Presence::Required);
    assert_eq!(complete.fields[0].value_type, ValueType::Integer);
    assert!(complete.equalities.is_empty());
    let application: CheckedNodeId = serde_json::from_value(node_id(equality)).unwrap();
    let occurrence = CheckedOccurrence {
        role: CheckedOccurrenceRole::Expression,
        ordinal: 0,
    };
    let original_application = NodeKey::new(
        "selected",
        vec![PathSegment::Text("boolean-equality".into())],
        0,
    )
    .unwrap();
    let source_map_entry = admitted
        .source_map()
        .iter()
        .find(|row| row.node_id == application && row.role == CheckedOccurrenceRole::Expression)
        .expect("admitted equality source map")
        .clone();
    let application_row = SelectedEqualityApplicationRow::new(
        application.clone(),
        occurrence.clone(),
        source_map_entry,
        original_application.clone(),
        filament_exact::Location::new(
            original_application.clone(),
            filament_exact::Origin::new(filament_exact::Role::from("expression"), 0),
        ),
    );
    let selected_equality = SelectedFactEqualityId {
        application: application.clone(),
        occurrence: occurrence.clone(),
    };
    let application_rows = [application_row];
    let combined_fields = [selected_field.clone(), optional_field.clone()];
    let combined_ids = || SelectedFactIds {
        declarations: std::slice::from_ref(&record),
        fields: &combined_fields,
        equalities: std::slice::from_ref(&selected_equality),
    };
    let combined_rows = || SelectedFactRows {
        declarations: &declarations,
        fields: &fields,
        source_units: &[],
        equality_applications: &application_rows,
        equality_facts: &[],
    };
    let combined = admitted
        .project_selected_facts(
            combined_ids(),
            combined_rows(),
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
        )
        .expect("one admitted read retains model, field and equality facts");
    assert_eq!(combined.declarations, complete.declarations);
    assert_eq!(combined.fields.len(), 2);
    assert_eq!(combined.fields[0], complete.fields[0]);
    assert_eq!(combined.fields[1].row, optional_row);
    assert_eq!(combined.fields[1].order, 1);
    assert_eq!(combined.fields[1].presence, Presence::Optional);
    assert_eq!(combined.fields[1].value_type, ValueType::String);
    assert_eq!(combined.equalities.len(), 1);
    assert_eq!(combined.equalities[0].id, selected_equality);
    assert_eq!(
        combined.equalities[0].decision.application(),
        &original_application
    );
    assert_eq!(
        admitted.clone().project_selected_facts(
            combined_ids(),
            combined_rows(),
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(combined.work)
                .cursor(),
        ),
        Ok(combined.clone()),
    );
    let combined_short = admitted
        .project_selected_facts(
            combined_ids(),
            combined_rows(),
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(combined.work - 1)
                .cursor(),
        )
        .expect_err("one less than complete selected-fact work refuses");
    assert_eq!(combined_short.code, SelectedFactsErrorCode::ExhaustedWork);
    assert_eq!(combined_short.at.as_ref(), &application);
    assert!(combined_short.accounting.is_some());
    assert!(combined_short.attempted_work > 0);
    assert_eq!(
        combined_short.work + combined_short.attempted_work,
        combined.work
    );
    let exact = admitted
        .project_selected_facts(
            SelectedFactIds {
                declarations: &[record.clone(), record.clone()],
                fields: &[selected_field.clone(), selected_field.clone()],
                equalities: &[],
            },
            SelectedFactRows {
                declarations: &declarations,
                fields: &fields,
                source_units: &[],
                equality_applications: &[],
                equality_facts: &[],
            },
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
        )
        .unwrap();
    assert_eq!(exact.declarations.len(), 1);
    assert_eq!(exact.fields.len(), 1);
    let replay = admitted
        .clone()
        .project_selected_facts(
            SelectedFactIds {
                declarations: std::slice::from_ref(&record),
                fields: std::slice::from_ref(&selected_field),
                equalities: &[],
            },
            SelectedFactRows {
                declarations: &declarations,
                fields: &fields,
                source_units: &[],
                equality_applications: &[],
                equality_facts: &[],
            },
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(complete.work)
                .cursor(),
        )
        .unwrap();
    assert_eq!(replay, complete);
    let exhausted = admitted
        .project_selected_facts(
            SelectedFactIds {
                declarations: std::slice::from_ref(&record),
                fields: std::slice::from_ref(&selected_field),
                equalities: &[],
            },
            SelectedFactRows {
                declarations: &declarations,
                fields: &fields,
                source_units: &[],
                equality_applications: &[],
                equality_facts: &[],
            },
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(complete.work - 1)
                .cursor(),
        )
        .unwrap_err();
    assert_eq!(exhausted.code, SelectedFactsErrorCode::ExhaustedWork);
    assert!(exhausted.work < complete.work);
    assert_eq!(exhausted.work + exhausted.attempted_work, complete.work);
    assert_eq!(exhausted.at.as_ref(), &record);
    assert!(exhausted.attempted_work > 0);
    let longer_rows = [extra, declaration];
    let longer = admitted.project_selected_facts(
        SelectedFactIds {
            declarations: std::slice::from_ref(&record),
            fields: std::slice::from_ref(&selected_field),
            equalities: &[],
        },
        SelectedFactRows {
            declarations: &longer_rows,
            fields: &fields,
            source_units: &[],
            equality_applications: &[],
            equality_facts: &[],
        },
        &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
    );
    let longer = longer.unwrap();
    assert_eq!(longer.declarations, complete.declarations);
    assert_eq!(longer.fields, complete.fields);
    assert!(longer.work > complete.work);

    let selected_once = || SelectedFactIds {
        declarations: std::slice::from_ref(&record),
        fields: std::slice::from_ref(&selected_field),
        equalities: &[],
    };
    let with_rows = |declarations, fields| SelectedFactRows {
        declarations,
        fields,
        source_units: &[],
        equality_applications: &[],
        equality_facts: &[],
    };
    assert_eq!(
        admitted
            .project_selected_facts(
                selected_once(),
                with_rows(&[], &fields),
                &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100_000)
                    .cursor(),
            )
            .unwrap_err()
            .code,
        SelectedFactsErrorCode::MissingRow,
    );
    assert_eq!(
        admitted
            .project_selected_facts(
                selected_once(),
                with_rows(&declarations, &[]),
                &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100_000)
                    .cursor(),
            )
            .unwrap_err()
            .code,
        SelectedFactsErrorCode::MissingRow,
    );
    let duplicate_declarations = [declarations[0].clone(), declarations[0].clone()];
    assert_eq!(
        admitted
            .project_selected_facts(
                selected_once(),
                with_rows(&duplicate_declarations, &fields),
                &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100_000)
                    .cursor(),
            )
            .unwrap_err()
            .code,
        SelectedFactsErrorCode::DuplicateRow,
    );
    let mut wrong_document = declarations[0].clone();
    wrong_document.selected_document = "wrong/document".into();
    let wrong_document_rows = [wrong_document];
    let wrong = admitted
        .project_selected_facts(
            selected_once(),
            with_rows(&wrong_document_rows, &fields),
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
        )
        .unwrap_err();
    assert_eq!(wrong.code, SelectedFactsErrorCode::Exact);
    assert_eq!(
        wrong.exact.as_ref().unwrap().code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    assert_eq!(wrong.at.as_ref(), &record);
    let mut stale = declarations[0].clone();
    stale.structural_node.package = "foreign/document".into();
    let stale_rows = [stale];
    let stale_error = admitted
        .project_selected_facts(
            selected_once(),
            with_rows(&stale_rows, &fields),
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
        )
        .unwrap_err();
    assert_eq!(stale_error.code, SelectedFactsErrorCode::Exact);
    assert_eq!(
        stale_error.exact.as_ref().unwrap().code,
        ExactTypeProjectionErrorCode::ForeignNode
    );
    let mut wrong_field = fields[0].clone();
    wrong_field.member_id = MemberId::new(
        MemberOwner::Node(
            NodeKey::new("other", vec![PathSegment::Text("owner".into())], 0).unwrap(),
        ),
        "total",
    )
    .unwrap();
    let wrong_field_rows = [wrong_field];
    let wrong_field_error = admitted
        .project_selected_facts(
            selected_once(),
            with_rows(&declarations, &wrong_field_rows),
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
        )
        .unwrap_err();
    assert_eq!(wrong_field_error.code, SelectedFactsErrorCode::Exact);
    assert_eq!(
        wrong_field_error.exact.as_ref().unwrap().code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    let foreign: CheckedNodeId = serde_json::from_value(structural_id(
        "foreign/document",
        vec![json!("model"), json!("record_value_type"), json!("Receipt")],
        0,
    ))
    .unwrap();
    let foreign_result = admitted
        .project_selected_facts(
            SelectedFactIds {
                declarations: std::slice::from_ref(&foreign),
                fields: &[],
                equalities: &[],
            },
            with_rows(&declarations, &fields),
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
        )
        .unwrap_err();
    assert_eq!(foreign_result.code, SelectedFactsErrorCode::ForeignNode);
    assert_eq!(foreign_result.at.as_ref(), &foreign);

    let mixed_declarations = [declarations[0].clone(), stale_rows[0].clone()];
    let mixed_declaration = admitted
        .project_selected_facts(
            selected_once(),
            with_rows(&mixed_declarations, &fields),
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
        )
        .unwrap_err();
    assert_eq!(mixed_declaration.code, SelectedFactsErrorCode::DuplicateRow);
    assert_eq!(
        mixed_declaration.at.as_ref(),
        &stale_rows[0].structural_node
    );
    let mut stale_field = fields[0].clone();
    stale_field.record_node.package = "foreign/document".into();
    let mixed_fields = [fields[0].clone(), stale_field.clone()];
    let mixed_field = admitted
        .project_selected_facts(
            selected_once(),
            with_rows(&declarations, &mixed_fields),
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
        )
        .unwrap_err();
    assert_eq!(mixed_field.code, SelectedFactsErrorCode::DuplicateRow);
    assert_eq!(mixed_field.at.as_ref(), &stale_field.record_node);
    assert_eq!(
        mixed_field.field.as_deref(),
        Some(selected_field.original_identity.as_ref())
    );

    let mut oversized = declarations[0].clone();
    oversized.original_identity = "x".repeat(1_000_000).into();
    let oversized_rows = [oversized];
    let denied = admitted
        .project_selected_facts(
            selected_once(),
            with_rows(&oversized_rows, &fields),
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(10).cursor(),
        )
        .unwrap_err();
    assert_eq!(denied.code, SelectedFactsErrorCode::ExhaustedWork);
    assert_eq!(denied.at.as_ref(), &record);
    assert!(denied.attempted_work > 0);

    let unsupported: CheckedNodeId = serde_json::from_value(node_id(boolean)).unwrap();
    let unsupported_error = admitted
        .project_selected_facts(
            SelectedFactIds {
                declarations: std::slice::from_ref(&unsupported),
                fields: &[],
                equalities: &[],
            },
            with_rows(&declarations, &fields),
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        unsupported_error.code,
        SelectedFactsErrorCode::UnsupportedForm
    );
    assert_eq!(unsupported_error.at.as_ref(), &unsupported);
    let unrepresentable = admitted
        .project_selected_facts(
            SelectedFactIds {
                declarations: std::slice::from_ref(&record),
                fields: std::slice::from_ref(&raw_field),
                equalities: &[],
            },
            with_rows(&declarations, &fields),
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
        )
        .unwrap_err();
    assert_eq!(unrepresentable.code, SelectedFactsErrorCode::Exact);
    assert_eq!(
        unrepresentable.exact_code,
        Some(ExactTypeProjectionErrorCode::UnsupportedExactType)
    );
    assert_eq!(unrepresentable.at.as_ref(), &record);
    assert_eq!(
        unrepresentable.field.as_deref(),
        Some(raw_field.original_identity.as_ref())
    );
    assert_eq!(
        admitted.project_selected_facts(
            selected_once(),
            with_rows(&declarations, &fields),
            &mut filament_contract_model::NativeJoinBudget::new(0, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(complete.work)
                .cursor(),
        ),
        Ok(complete),
        "unselected unsupported forms and fields must not change the selected result",
    );
}

/// FR-322: the strict reader admits Float schedules only for direct operands;
/// even an explicit conversion to the same float type invalidates the witness.
#[trace("FSpec-FR-322-AC-288")]
#[test]
fn strict_reader_rejects_float_equality_conversion_targets() {
    let selected = document(vec![]);
    let (mut wire, evidence, _) = self::package(&selected, &[], &[]);
    let float = "native/float32";
    let boolean = "native/boolean";
    let equality = "selected/float-equality";
    let ieee_profile = json!({
        "authority":"agent-ix",
        "identity":"filament.value.ieee754-2019-default/v1"
    });
    wire["lock"]["definition_selections"] = json!([ieee_profile.clone()]);
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend([
            wire_node(float, "scalar_type", "float32", float, &[], empty()),
            wire_node(boolean, "scalar_type", "boolean", boolean, &[], empty()),
            wire_node(
                "native/text",
                "scalar_type",
                "text",
                "native/text",
                &[],
                empty(),
            ),
        ]);
    let rounded_float = "native/float32-rounded";
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(wire_node(
            rounded_float,
            "bounded_domain",
            "float_rounding",
            float,
            &[float, "native/text"],
            json!({"term":"aggregate", "members":[{
                "term":"binding", "name":"rounding", "value":{
                    "term":"literal", "type":node_id("native/text"),
                    "value_kind":"text", "value":"nearest-even"
                }
            }]}),
        ));
    let mut equality_node = wire_node(
        equality,
        "expression",
        "call",
        boolean,
        &[float],
        json!({"term":"application", "operator":"call",
        "operation":{"identity":"filament.op.ieee.numeric_equal",
            "laws":[{"role":"ieee_profile", "definition":ieee_profile}], "mode":null,
            "member":null, "leaves":[]},
        "result_type":node_id(boolean),
        "arguments":[
            {"term":"literal", "type":node_id(float),
                "value_kind":"float32_bits", "value":"3f800000"},
            {"term":"literal", "type":node_id(float),
                "value_kind":"float32_bits", "value":"40000000"}
        ]}),
    );
    equality_node["occurrences"] = json!([{"role":"expression", "ordinal":0}]);
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(equality_node);
    wire["checked_term_data"] = json!({
        "equality_decisions":[{
            "application":node_id(equality),
            "occurrence":{"role":"expression", "ordinal":0},
            "term_path":[], "operator":"equal", "schedule":"float",
            "left":{"operand":0, "source_type":node_id(float), "conversion_target":null},
            "right":{"operand":1, "source_type":node_id(float), "conversion_target":null},
            "units":[], "enum_members":[]
        }],
        "protocol_locations":[], "dispatch_tables":[], "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims":[]
    });
    settle(&mut wire);
    let direct = read_with(&wire, &evidence, CheckedPackageReadLimits::bounded());
    assert!(
        matches!(direct, CheckedPackageV2ReadResult::Admitted(_)),
        "direct Float operands should admit before adding a conversion target: {direct:?}"
    );
    let mut rounded = wire.clone();
    let rounded_application = rounded["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .iter_mut()
        .find(|node| node["node_id"] == node_id(equality))
        .expect("float equality node");
    for operand in rounded_application["body"]["arguments"]
        .as_array_mut()
        .expect("arguments")
    {
        operand["type"] = node_id(rounded_float);
    }
    rounded["checked_term_data"]["equality_decisions"][0]["left"]["source_type"] =
        node_id(rounded_float);
    rounded["checked_term_data"]["equality_decisions"][0]["right"]["source_type"] =
        node_id(rounded_float);
    settle(&mut rounded);
    let rounded_result = read_with(&rounded, &evidence, CheckedPackageReadLimits::bounded());
    assert!(
        matches!(rounded_result, CheckedPackageV2ReadResult::Admitted(_)),
        "producer FloatRounding operands must be admitted: {rounded_result:?}"
    );
    let CheckedPackageV2ReadResult::Admitted(package) = direct else {
        unreachable!("checked above")
    };
    let application_id: CheckedNodeId =
        serde_json::from_value(node_id(equality)).expect("application id");
    let occurrence = CheckedOccurrence {
        role: CheckedOccurrenceRole::Expression,
        ordinal: 0,
    };
    let source_map_entry: filament_contract_model::CheckedSourceMapEntry = wire["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .find(|entry| entry["node_id"] == node_id(equality))
        .cloned()
        .map(serde_json::from_value)
        .expect("equality source row")
        .expect("source row decodes");
    let original = NodeKey::new(
        "float-equality-reader",
        vec![PathSegment::Text("float-equality".into())],
        0,
    )
    .expect("original key");
    let application_row = SelectedEqualityApplicationRow::new(
        application_id.clone(),
        occurrence.clone(),
        source_map_entry,
        original.clone(),
        filament_exact::Location::new(
            original.clone(),
            filament_exact::Origin::new(filament_exact::Role::from("expression"), 0),
        ),
    );
    let float_node: CheckedNodeId = serde_json::from_value(node_id(float)).expect("float id");
    let float_value = ValueType::Float(filament_exact::FloatType::exact(
        filament_exact::IeeeWidth::Binary32,
    ));
    let source_fact = |position| filament_contract_model::SelectedEqualityFactRow {
        application: original.clone(),
        checked_application: application_id.clone(),
        occurrence: occurrence.clone(),
        source_map_entry: application_row.source_map_entry.clone(),
        structural_key: original.clone(),
        structural_node: float_node.clone(),
        owner: None,
        value_type: Some(float_value.clone()),
        fact: filament_contract_model::EqualityFactWitness::OperandType {
            position,
            role: filament_contract_model::EqualityOperandTypeRole::Source,
        },
    };
    let facts = [source_fact(0), source_fact(1)];
    let mut budget = filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX);
    let admitted = package
        .admitted_equality(
            &application_id,
            &occurrence,
            std::slice::from_ref(&application_row),
            &facts,
            &[],
            &mut budget,
            &mut filament_contract_model::test_support::read_account().cursor(),
        )
        .expect("public admitted reader accepts a direct Float call equality");
    assert_eq!(admitted.left().source(), &float_value);

    let mut wrong_form = wire.clone();
    let wrong_node = wrong_form["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .iter_mut()
        .find(|node| node["node_id"] == node_id(equality))
        .expect("float equality node");
    wrong_node["semantic_form"] = json!("binary");
    wrong_node["body"]["operator"] = json!("binary");
    settle(&mut wrong_form);
    assert!(
        matches!(
            read_with(&wrong_form, &evidence, CheckedPackageReadLimits::bounded()),
            CheckedPackageV2ReadResult::Refused(_)
        ),
        "Float equality encoded as a binary form must refuse"
    );

    let mut wrong_schedule = wire.clone();
    wrong_schedule["checked_term_data"]["equality_decisions"][0]["schedule"] = json!("plan");
    settle(&mut wrong_schedule);
    let CheckedPackageV2ReadResult::Refused(refusal) = read_with(
        &wrong_schedule,
        &evidence,
        CheckedPackageReadLimits::bounded(),
    ) else {
        panic!("a Float pair cannot be admitted under the Plan schedule");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(
        refusal.loci[0]
            .path
            .as_ref()
            .map(ToString::to_string)
            .as_deref(),
        Some("/checked_term_data/equality_decisions/0/schedule")
    );

    let mut irrelevant_units = wire.clone();
    irrelevant_units["checked_term_data"]["equality_decisions"][0]["units"] = json!([{
        "quantity_type":node_id(float), "unit":node_id(float),
        "form":{"kind":"compound", "dimension_terms":[], "terms":[]}
    }]);
    settle(&mut irrelevant_units);
    let CheckedPackageV2ReadResult::Refused(refusal) = read_with(
        &irrelevant_units,
        &evidence,
        CheckedPackageReadLimits::bounded(),
    ) else {
        panic!("Float equality must not carry unit rows");
    };
    assert_eq!(
        refusal.loci[0]
            .path
            .as_ref()
            .map(ToString::to_string)
            .as_deref(),
        Some("/checked_term_data/equality_decisions/0/units/0")
    );

    let mut irrelevant_enums = wire.clone();
    irrelevant_enums["checked_term_data"]["equality_decisions"][0]["enum_members"] = json!([{
        "enum_type":node_id(float), "member":node_id(float),
        "case":"unexpected", "ordinal":0, "ordered":false
    }]);
    settle(&mut irrelevant_enums);
    let CheckedPackageV2ReadResult::Refused(refusal) = read_with(
        &irrelevant_enums,
        &evidence,
        CheckedPackageReadLimits::bounded(),
    ) else {
        panic!("Float equality must not carry enum rows");
    };
    assert_eq!(
        refusal.loci[0]
            .path
            .as_ref()
            .map(ToString::to_string)
            .as_deref(),
        Some("/checked_term_data/equality_decisions/0/enum_members/0")
    );

    wire["checked_term_data"]["equality_decisions"][0]["left"]["conversion_target"] =
        node_id(float);
    settle(&mut wire);
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with(&wire, &evidence, CheckedPackageReadLimits::bounded())
    else {
        panic!("Float equality must refuse a conversion target");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(
        refusal.loci[0].path.clone(),
        Some(crate::support::checked_package::pointer(
            "/checked_term_data/equality_decisions/0/left/conversion_target"
        ))
    );
}

/// The two source type references remain distinct when both resolve to one
/// exact Float64 type and the producer selects the float equality schedule.
#[trace("FR-353-AC-1", "FR-353-AC-2", "FSpec-FR-322-AC-288")]
#[test]
fn float_equality_accepts_distinct_exact_source_type_nodes() {
    let (wire, evidence) = float_equality_fixture("float64", "exact");
    let result = read_with(&wire, &evidence, CheckedPackageReadLimits::bounded());
    let CheckedPackageV2ReadResult::Admitted(package) = result else {
        panic!("same-width, same-rounding float source types admit: {result:?}");
    };
    let decision = &package
        .checked_term_data()
        .expect("admitted equality decisions")
        .equality_decisions[0];
    let left: CheckedNodeId =
        serde_json::from_value(node_id("native/float64")).expect("left source type ID");
    let right: CheckedNodeId =
        serde_json::from_value(node_id("native/float64-exact")).expect("right source type ID");
    assert_eq!(decision.left.source_type, left);
    assert_eq!(decision.right.source_type, right);
    assert_ne!(decision.left.source_type, decision.right.source_type);
}

fn float_equality_fixture(
    right_width: &str,
    right_rounding: &str,
) -> (Value, CheckedPackageEvidence) {
    let selected = document(vec![]);
    let (mut wire, evidence, _) = self::package(&selected, &[], &[]);
    let float = "native/float64";
    let exact = "native/float64-exact";
    let right_base = if right_width == "float32" {
        "native/float32"
    } else {
        float
    };
    let boolean = "native/boolean";
    let text = "native/text";
    let equality = "selected/mixed-float-equality";
    let ieee_profile = json!({
        "authority":"agent-ix",
        "identity":"filament.value.ieee754-2019-default/v1"
    });
    wire["lock"]["definition_selections"] = json!([ieee_profile.clone()]);
    let nodes = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    if right_base != float {
        nodes.push(wire_node(
            right_base,
            "scalar_type",
            right_width,
            right_base,
            &[],
            empty(),
        ));
    }
    if right_base != "native/float32" {
        nodes.push(wire_node(
            "native/float32",
            "scalar_type",
            "float32",
            "native/float32",
            &[],
            empty(),
        ));
    }
    nodes.extend([
        wire_node(float, "scalar_type", "float64", float, &[], empty()),
        wire_node(text, "scalar_type", "text", text, &[], empty()),
        wire_node(boolean, "scalar_type", "boolean", boolean, &[], empty()),
        wire_node(
            exact,
            "bounded_domain",
            "float_rounding",
            right_base,
            &[right_base, text],
            json!({"term":"aggregate", "members":[{
                "term":"binding", "name":"rounding", "value":{
                    "term":"literal", "type":node_id(text),
                    "value_kind":"text", "value":right_rounding
                }
            }]}),
        ),
    ]);
    let mut equality_node = wire_node(
        equality,
        "expression",
        "call",
        boolean,
        &[float, exact],
        json!({"term":"application", "operator":"call",
        "operation":{"identity":"filament.op.ieee.numeric_equal",
            "laws":[{"role":"ieee_profile", "definition":ieee_profile}], "mode":null,
            "member":null, "leaves":[]},
        "result_type":node_id(boolean),
        "arguments":[
            {"term":"literal", "type":node_id(float),
                "value_kind":"float64_bits", "value":"3ff0000000000000"},
            {"term":"literal", "type":node_id(exact),
                "value_kind":if right_width == "float32" { "float32_bits" } else { "float64_bits" },
                "value":if right_width == "float32" { "40000000" } else { "4000000000000000" }}
        ]}),
    );
    equality_node["occurrences"] = json!([{"role":"expression", "ordinal":0}]);
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(equality_node);
    wire["checked_term_data"] = json!({
        "equality_decisions":[{
            "application":node_id(equality),
            "occurrence":{"role":"expression", "ordinal":0},
            "term_path":[], "operator":"equal", "schedule":"float",
            "left":{"operand":0, "source_type":node_id(float), "conversion_target":null},
            "right":{"operand":1, "source_type":node_id(exact), "conversion_target":null},
            "units":[], "enum_members":[]
        }],
        "protocol_locations":[], "dispatch_tables":[], "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [],
        "probabilistic_claims":[]
    });
    settle(&mut wire);
    (wire, evidence)
}

#[trace("FR-353-AC-2", "FSpec-FR-322-AC-288")]
#[test]
fn float_equality_refuses_wrong_width_source_type_reference() {
    let (wire, evidence) = float_equality_fixture("float64", "exact");
    let mut wrong = wire;
    wrong["checked_term_data"]["equality_decisions"][0]["right"]["source_type"] =
        node_id("native/float32");
    settle(&mut wrong);
    let result = read_with(&wrong, &evidence, CheckedPackageReadLimits::bounded());
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("different float widths refuse: {result:?}");
    };
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some("/checked_term_data/equality_decisions/0/right/source_type")
    );
}

#[trace("FR-353-AC-2", "FSpec-FR-322-AC-288")]
#[test]
fn float_equality_refuses_distinct_width_operands_at_the_argument() {
    let (wire, evidence) = float_equality_fixture("float32", "exact");
    let result = read_with(&wire, &evidence, CheckedPackageReadLimits::bounded());
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("different-width actual operands refuse: {result:?}");
    };
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some("/semantic_graph/nodes/6/body/arguments/1")
    );
}

#[trace("FR-353-AC-2", "FSpec-FR-322-AC-288")]
#[test]
fn float_equality_refuses_distinct_rounding_modes() {
    let (wire, evidence) = float_equality_fixture("float64", "nearest-even");
    let result = read_with(&wire, &evidence, CheckedPackageReadLimits::bounded());
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("different float rounding modes refuse: {result:?}");
    };
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some("/checked_term_data/equality_decisions/0/right/source_type")
    );
}

#[trace("FR-353-AC-2")]
#[test]
fn float_equality_refuses_wrong_right_source_type_reference() {
    let (wire, evidence) = float_equality_fixture("float64", "exact");
    let mut wrong = wire;
    wrong["checked_term_data"]["equality_decisions"][0]["right"]["source_type"] =
        node_id("native/float64");
    settle(&mut wrong);
    let result = read_with(&wrong, &evidence, CheckedPackageReadLimits::bounded());
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("a right source NodeRef that differs from its actual argument refuses: {result:?}");
    };
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some("/checked_term_data/equality_decisions/0/right/source_type")
    );
}

#[trace("FR-353-AC-4")]
#[test]
fn float_equality_mixed_type_resolution_obeys_exact_work_limit() {
    let (wire, evidence) = float_equality_fixture("float64", "exact");
    let admits_under = |work| {
        let mut limits = CheckedPackageReadLimits::bounded();
        limits.work = work;
        matches!(
            read_with(&wire, &evidence, limits),
            CheckedPackageV2ReadResult::Admitted(_)
        )
    };
    let (mut low, mut high) = (0, CheckedPackageReadLimits::bounded().work);
    assert!(
        admits_under(high),
        "bounded work admits this focused fixture"
    );
    while low < high {
        let middle = low + (high - low) / 2;
        if admits_under(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    let exact = high;
    assert!(admits_under(exact), "the exact measured limit admits");
    let mut limits = CheckedPackageReadLimits::bounded();
    limits.work = exact - 1;
    let CheckedPackageV2ReadResult::Incomplete(incomplete) = read_with(&wire, &evidence, limits)
    else {
        panic!("one less than the exact measured limit is incomplete");
    };
    assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
    assert_eq!(incomplete.limit, exact - 1);
    assert_eq!(incomplete.consumed, exact - 1);
    assert_eq!(
        incomplete.path.as_ref().map(|path| path.as_str()),
        Some("/checked_term_data/equality_decisions/0/right")
    );
}

/// A flattened field set cannot stand in for an authored redefinition link.
#[test]
fn selected_runtime_types_refuse_unprojected_object_redefinition() {
    let selected = document(vec![
        object(
            "Base",
            &[],
            &[field("enabled", "ix://filament/native/Boolean")],
        ),
        object(
            "Child",
            &["Base"],
            &[field("active", "ix://filament/native/Boolean")
                .redefining(&format!("{}/enabled", orders("Base")))],
        ),
    ]);
    let admitted = admit(&selected, &[("Base", OBJECT), ("Child", OBJECT)], &[]);
    let rows = ["Base", "Child"].map(|short| {
        SelectedExactDeclarationRow::new(
            serde_json::from_value(node_id(&declaration_key(short, OBJECT)))
                .expect("structural declaration"),
            IDENTITY,
            SelectedExactDeclarationForm::ObjectType,
            orders(short),
            SelectedExactIdentity::Object(EffectiveId::new(
                None,
                OriginalDeclarationKey::new(IDENTITY, orders(short)),
            )),
        )
    });
    let witnessed = SelectedExactIdentities::from_stage_rows(
        &admitted,
        rows,
        [],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("selected object rows join");
    let error = admitted
        .project_selected_type_declarations(
            &witnessed,
            &[],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor(),
        )
        .expect_err("redefinition needs its own admitted join");
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    assert_eq!(error.form.as_deref(), Some("object_field_redefinition"));
}

/// An object's own operations need admitted effect facts before a type view can succeed.
#[test]
fn selected_runtime_types_refuse_object_operations_without_callable_facts() {
    let mut operated = object("Runner", &[], &[]);
    operated["operations"] = json!([{
        "identity": format!("{}/run", orders("Runner")),
        "name": "run",
        "params": []
    }]);
    let admitted = admit(&document(vec![operated]), &[("Runner", OBJECT)], &[]);
    let witnessed = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [SelectedExactDeclarationRow::new(
            serde_json::from_value(node_id(&declaration_key("Runner", OBJECT)))
                .expect("structural declaration"),
            IDENTITY,
            SelectedExactDeclarationForm::ObjectType,
            orders("Runner"),
            SelectedExactIdentity::Object(EffectiveId::new(
                None,
                OriginalDeclarationKey::new(IDENTITY, orders("Runner")),
            )),
        )],
        [],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("selected object row joins");
    let error = admitted
        .project_selected_type_declarations(
            &witnessed,
            &[],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor(),
        )
        .expect_err("operation-bearing object cannot yield a partial type view");
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    assert_eq!(error.form.as_deref(), Some("object_operation_effect"));
}

/// A selected tuple needs its producer's tuple identity row.
#[test]
fn selected_runtime_types_refuse_tuple_without_stage_identity() {
    let tuple = orders("Pair");
    let mut selected = document(vec![json!({
        "identity": tuple,
        "displayName": "Pair",
        "kind": {"module": IDENTITY, "name": "tuple"},
        "positions": [{
            "identity": format!("{tuple}/p0"),
            "typeRef": "ix://filament/native/Boolean"
        }]
    })]);
    selected["constructs"]
        .as_array_mut()
        .expect("construct catalog")
        .push(json!({
            "kind": {"module": IDENTITY, "name": "tuple"},
            "construct": {"meaning": "filament.meaning.model.tuple-value-type/v1"}
        }));
    let admitted = admit(&selected, &[("Pair", "tuple_value_type")], &[]);
    let witnessed = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [],
        [],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("no supplied row can witness a tuple yet");
    let error = admitted
        .project_selected_type_declarations(
            &witnessed,
            &[],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor(),
        )
        .expect_err("a tuple cannot produce a partial environment view");
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
}

/// A tuple row joins the retained declaration and exposes every admitted position.
#[test]
#[trace(
    "FR-354-AC-1",
    "FR-354-AC-2",
    "TC-470",
    "FR-360-AC-1",
    "FR-360-AC-2",
    "FR-360-AC-3",
    "FR-360-AC-4",
    "FR-360-AC-5"
)]
fn selected_tuple_positions_require_matching_unique_stage_rows() {
    let tuple = orders("Pair");
    let mut selected = document(vec![json!({
        "identity": tuple, "displayName": "Pair",
        "kind": {"module": IDENTITY, "name": "tuple"},
        "positions": [
            {"identity": format!("{tuple}/p0"), "typeRef": "ix://filament/native/Boolean"},
            {"identity": format!("{tuple}/p1"), "typeRef": "ix://filament/native/Integer"}
        ]
    })]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind": {"module": IDENTITY, "name": "tuple"},
        "construct": {"meaning": "filament.meaning.model.tuple-value-type/v1"}
    }));
    let admitted = admit(&selected, &[("Pair", "tuple_value_type")], &[]);
    let node: CheckedNodeId =
        serde_json::from_value(node_id(&declaration_key("Pair", "tuple_value_type"))).unwrap();
    let key = NodeKey::new("tuple-stage", vec![PathSegment::Text("Pair".into())], 0).unwrap();
    let row = SelectedTupleDeclarationRow::new(node.clone(), IDENTITY, tuple.clone(), key.clone());
    let identities = SelectedExactIdentities::empty();
    let mut measured_budget = filament_contract_model::NativeJoinBudget::new(1000, u64::MAX);
    let mut measured_budget_account =
        filament_contract_model::test_support::read_account_with_work(measured_budget.work_limit());
    let view = admitted
        .project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&row),
            &[],
            &mut measured_budget,
            &mut measured_budget_account.cursor(),
        )
        .unwrap();
    let measured = crate::native_join_budget::projection_delta(
        &measured_budget,
        &mut measured_budget_account,
        0,
    );
    let mut exact = filament_contract_model::NativeJoinBudget::new(measured.work, measured.storage);
    let mut exact_account =
        filament_contract_model::test_support::read_account_with_work(exact.work_limit());
    assert_eq!(
        admitted.clone().project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&row),
            &[],
            &mut exact,
            &mut exact_account.cursor(),
        ),
        Ok(view.clone()),
    );
    assert_eq!(
        crate::native_join_budget::projection_delta(&exact, &mut exact_account, 0),
        measured
    );
    for work in 0..measured.work {
        let mut limited = filament_contract_model::NativeJoinBudget::new(work, measured.storage);
        let mut limited_account =
            filament_contract_model::test_support::read_account_with_work(limited.work_limit());
        let error = admitted
            .project_selected_type_declarations(
                &identities,
                std::slice::from_ref(&row),
                &[],
                &mut limited,
                &mut limited_account.cursor(),
            )
            .unwrap_err();
        assert_eq!(error.code, ExactTypeProjectionErrorCode::ExhaustedWork);
        crate::native_join_budget::assert_projection_stop(
            &limited,
            error.denied,
            error.accounting.is_some(),
        );
        assert!(error.accounting.is_some());
        assert_eq!(error.denied_locus, None);
        assert!(
            crate::native_join_budget::projection_charge(&limited, &mut limited_account).work
                <= work
        );
        assert_eq!(limited.last_success_delta(), None);
        let mut repeated =
            filament_contract_model::NativeJoinBudget::new(u64::MAX, measured.storage);
        let mut repeated_account =
            filament_contract_model::test_support::read_account_with_work(work);
        assert_eq!(
            admitted.project_selected_type_declarations(
                &identities,
                std::slice::from_ref(&row),
                &[],
                &mut repeated,
                &mut repeated_account.cursor(),
            ),
            Err(error)
        );
        assert_eq!(
            limited_account.cursor().pending(),
            repeated_account.cursor().pending()
        );
        assert_eq!(
            limited_account.cursor().snapshot(),
            repeated_account.cursor().snapshot()
        );
    }
    let mut shared =
        filament_contract_model::NativeJoinBudget::new(measured.work * 2, measured.storage * 2);
    let mut shared_account =
        filament_contract_model::test_support::read_account_with_work(shared.work_limit());
    for _ in 0..2 {
        assert_eq!(
            admitted.project_selected_type_declarations(
                &identities,
                std::slice::from_ref(&row),
                &[],
                &mut shared,
                &mut shared_account.cursor()
            ),
            Ok(view.clone())
        );
        assert_eq!(
            shared.last_success_delta().unwrap().storage,
            measured.storage
        );
    }
    assert_eq!(
        crate::native_join_budget::projection_charge(&shared, &mut shared_account).work,
        measured.work * 2
    );
    assert_eq!(shared.consumed().storage, measured.storage * 2);
    for storage in 0..measured.storage {
        let mut limited = filament_contract_model::NativeJoinBudget::new(measured.work, storage);
        let mut limited_account =
            filament_contract_model::test_support::read_account_with_work(limited.work_limit());
        let error = admitted
            .project_selected_type_declarations(
                &identities,
                std::slice::from_ref(&row),
                &[],
                &mut limited,
                &mut limited_account.cursor(),
            )
            .unwrap_err();
        assert_eq!(error.code, ExactTypeProjectionErrorCode::ExhaustedStorage);
        crate::native_join_budget::assert_projection_stop(
            &limited,
            error.denied,
            error.accounting.is_some(),
        );
        assert_eq!(error.denied_locus, limited.first_unpaid_locus());
        assert!(error.denied_locus.is_some());
        assert_eq!(error.at, None);
        assert_eq!(error.form, None);
        assert!(limited.consumed().storage <= storage);
        assert_eq!(limited.last_success_delta(), None);
    }
    let mut one_below_storage =
        filament_contract_model::NativeJoinBudget::new(measured.work, measured.storage - 1);
    let mut one_below_storage_account =
        filament_contract_model::test_support::read_account_with_work(
            one_below_storage.work_limit(),
        );
    let denied = admitted
        .clone()
        .project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&row),
            &[],
            &mut one_below_storage,
            &mut one_below_storage_account.cursor(),
        )
        .unwrap_err();
    assert_eq!(denied.code, ExactTypeProjectionErrorCode::ExhaustedStorage);
    crate::native_join_budget::assert_projection_stop(
        &one_below_storage,
        denied.denied,
        denied.accounting.is_some(),
    );
    assert_eq!(one_below_storage.last_success_delta(), None);
    let mut wrong_row = row.clone();
    wrong_row.selected_document = "another-document".into();
    let mut semantic_budget = filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut semantic_budget_account =
        filament_contract_model::test_support::read_account_with_work(semantic_budget.work_limit());
    let semantic = admitted
        .project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&wrong_row),
            &[],
            &mut semantic_budget,
            &mut semantic_budget_account.cursor(),
        )
        .unwrap_err();
    assert_eq!(
        semantic.code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    assert_eq!(semantic.at.as_deref(), Some(&node));
    assert_eq!(semantic.form.as_deref(), Some("selected_identity"));
    assert_eq!(semantic.denied, None);
    assert_eq!(semantic_budget.last_success_delta(), None);
    let diagnostic = crate::native_join_budget::projection_charge(
        &semantic_budget,
        &mut semantic_budget_account,
    );
    let mut diagnostic_short =
        filament_contract_model::NativeJoinBudget::new(diagnostic.work, diagnostic.storage - 1);
    let mut diagnostic_short_account =
        filament_contract_model::test_support::read_account_with_work(
            diagnostic_short.work_limit(),
        );
    let compact = admitted
        .project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&wrong_row),
            &[],
            &mut diagnostic_short,
            &mut diagnostic_short_account.cursor(),
        )
        .unwrap_err();
    assert_eq!(compact.code, ExactTypeProjectionErrorCode::ExhaustedStorage);
    crate::native_join_budget::assert_projection_stop(
        &diagnostic_short,
        compact.denied,
        compact.accounting.is_some(),
    );
    assert_eq!(compact.at, None);
    assert_eq!(compact.form, None);
    assert_eq!(diagnostic_short.last_success_delta(), None);
    // Reusing the caller budget after a semantic refusal still admits healthy data.
    assert_eq!(
        admitted.project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&row),
            &[],
            &mut semantic_budget,
            &mut semantic_budget_account.cursor()
        ),
        Ok(view.clone())
    );
    let mut plain = filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut plain_account =
        filament_contract_model::test_support::read_account_with_work(plain.work_limit());
    let plain_error = identities
        .with_admitted_type_rows(
            &admitted,
            std::slice::from_ref(&wrong_row),
            &[],
            &mut plain,
            &mut plain_account.cursor(),
        )
        .unwrap_err();
    let before_plain = crate::native_join_budget::projection_charge(
        &semantic_budget,
        &mut semantic_budget_account,
    );
    let after_runtime = identities
        .with_admitted_type_rows(
            &admitted,
            std::slice::from_ref(&wrong_row),
            &[],
            &mut semantic_budget,
            &mut semantic_budget_account.cursor(),
        )
        .unwrap_err();
    assert_eq!(after_runtime.code, plain_error.code);
    assert_eq!(after_runtime.at, plain_error.at);
    assert_eq!(after_runtime.denied, plain_error.denied);
    assert_eq!(
        semantic_budget.consumed().storage - before_plain.storage,
        plain.consumed().storage
    );
    // A compact refusal must restore the default join mode on its error path too.
    let default_error = identities
        .with_admitted_type_rows(
            &admitted,
            std::slice::from_ref(&wrong_row),
            &[],
            &mut diagnostic_short,
            &mut diagnostic_short_account.cursor(),
        )
        .unwrap_err();
    crate::native_join_budget::assert_projection_stop(
        &diagnostic_short,
        default_error.denied,
        default_error.accounting.is_some(),
    );
    assert_eq!(default_error.requested, None);
    assert_eq!(default_error.at, None);
    assert_eq!(default_error.form, None);

    assert_eq!(view.tuples().len(), 1);
    assert_eq!(view.tuples()[0].node_key(), &key);
    assert_eq!(
        view.tuples()[0].positions(),
        &[ValueType::Boolean, ValueType::Integer]
    );
    assert_eq!(view.tuples()[0].original_identity(), tuple);
    assert_eq!(
        admitted.clone().project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&row),
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor()
        ),
        Ok(view.clone())
    );
    let missing = admitted
        .project_selected_type_declarations(
            &identities,
            &[],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        missing.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    let conflicting = admitted
        .project_selected_type_declarations(
            &identities,
            &[row.clone(), row.clone()],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        conflicting.code,
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness
    );
    let foreign =
        SelectedTupleDeclarationRow::new(node.clone(), "foreign", tuple.clone(), key.clone());
    let mismatch = admitted
        .project_selected_type_declarations(
            &identities,
            &[foreign],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        mismatch.code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    let mut foreign_node = node;
    foreign_node.package = "different-package".into();
    let foreign = SelectedTupleDeclarationRow::new(foreign_node, IDENTITY, tuple, key);
    let refusal = admitted
        .project_selected_type_declarations(
            &identities,
            &[foreign],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor(),
        )
        .unwrap_err();
    assert_eq!(refusal.code, ExactTypeProjectionErrorCode::ForeignNode);
    let exhausted = admitted
        .project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&row),
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(view.work() - 1, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(view.work() - 1)
                .cursor(),
        )
        .unwrap_err();
    assert_eq!(exhausted.code, ExactTypeProjectionErrorCode::ExhaustedWork);

    let long_key =
        NodeKey::new("tuple-stage", vec![PathSegment::Text("x".repeat(4096))], 0).unwrap();
    let long_row = SelectedTupleDeclarationRow::new(
        serde_json::from_value(node_id(&declaration_key("Pair", "tuple_value_type"))).unwrap(),
        IDENTITY,
        orders("Pair"),
        long_key,
    );
    let long_view = admitted
        .project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&long_row),
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(20_000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(20_000).cursor(),
        )
        .unwrap();
    assert!(long_view.work() > view.work() + 4000);
    assert!(admitted
        .project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&long_row),
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(long_view.work(), u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(long_view.work())
                .cursor()
        )
        .is_ok());
    let one_less = admitted
        .project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&long_row),
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(long_view.work() - 1, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(
                long_view.work() - 1,
            )
            .cursor(),
        )
        .unwrap_err();
    assert_eq!(one_less.code, ExactTypeProjectionErrorCode::ExhaustedWork);
    let tight = admitted
        .project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&long_row),
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(view.work() + 100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(view.work() + 100)
                .cursor(),
        )
        .unwrap_err();
    assert_eq!(tight.code, ExactTypeProjectionErrorCode::ExhaustedWork);
    assert_eq!(tight.at, None);
    assert_eq!(tight.form, None);
    assert_eq!(
        tight.denied.unwrap().kind,
        filament_contract_model::NativeJoinChargeKind::Work
    );
    use filament_contract_model::{NativeJoinLocus, NativeJoinLocusSource};
    assert!(tight.accounting.is_some());
    assert_eq!(tight.denied_locus, None);
    let two_rows = [row.clone(), long_row.clone()];
    let mut row_budget =
        filament_contract_model::NativeJoinBudget::new(view.work() + 500, u64::MAX);
    let mut row_budget_account =
        filament_contract_model::test_support::read_account_with_work(row_budget.work_limit());
    let second_row = admitted
        .project_selected_type_declarations(
            &identities,
            &two_rows,
            &[],
            &mut row_budget,
            &mut row_budget_account.cursor(),
        )
        .unwrap_err();
    assert!(second_row.accounting.is_some());
    assert_eq!(second_row.denied_locus, None);
    crate::native_join_budget::assert_projection_stop(
        &row_budget,
        second_row.denied,
        second_row.accounting.is_some(),
    );
    assert_eq!(second_row.denied_locus, row_budget.first_unpaid_locus());
    let mut zero_storage = filament_contract_model::NativeJoinBudget::new(u64::MAX, 0);
    let mut zero_storage_account =
        filament_contract_model::test_support::read_account_with_work(zero_storage.work_limit());
    let zero = admitted
        .project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&row),
            &[],
            &mut zero_storage,
            &mut zero_storage_account.cursor(),
        )
        .unwrap_err();
    assert_eq!(
        zero.denied_locus,
        Some(NativeJoinLocus {
            source: NativeJoinLocusSource::Package,
            form: "runtime_projection"
        })
    );
    assert_eq!(zero.at, None);
    assert_eq!(zero.form, None);
    assert_eq!(zero_storage.consumed().storage, 0);
    assert_eq!(zero.denied_locus, zero_storage.first_unpaid_locus());
    let mut zero_work = filament_contract_model::NativeJoinBudget::new(0, u64::MAX);
    let mut zero_work_account =
        filament_contract_model::test_support::read_account_with_work(zero_work.work_limit());
    let zero = admitted
        .project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&row),
            &[],
            &mut zero_work,
            &mut zero_work_account.cursor(),
        )
        .unwrap_err();
    assert!(zero.accounting.is_some());
    assert_eq!(zero.denied_locus, None);
    assert_eq!(zero.work, 0);
    assert_eq!(zero_work_account.cursor().pending().stream_ordinal, 0);
    // Runtime context must not leak into the caller's ordinary native joins.
    let _ = identities.with_admitted_type_rows(
        &admitted,
        std::slice::from_ref(&row),
        &[],
        &mut zero_work,
        &mut zero_work_account.cursor(),
    );
    assert_eq!(zero_work.first_unpaid_locus(), None);
}

#[test]
#[trace("FR-354-AC-1", "FR-354-AC-2")]
fn selected_record_field_uses_witnessed_tuple_key() {
    let tuple = orders("Pair");
    let record = orders("Receipt");
    let mut selected = document(vec![
        json!({
            "identity": tuple, "displayName": "Pair",
            "kind": {"module": IDENTITY, "name": "tuple"},
            "positions": [{"identity": format!("{tuple}/p0"), "typeRef": "ix://filament/native/Boolean"}]
        }),
        typed_object("Receipt", "record", &[], &[field("pair", &tuple)]),
    ]);
    for (kind, meaning) in [
        ("tuple", "filament.meaning.model.tuple-value-type/v1"),
        ("record", "filament.meaning.model.record-value-type/v1"),
    ] {
        selected["constructs"].as_array_mut().unwrap().push(json!({
            "kind": {"module": IDENTITY, "name": kind},
            "construct": {"meaning": meaning}
        }));
    }
    let admitted = admit(
        &selected,
        &[
            ("Pair", "tuple_value_type"),
            ("Receipt", "record_value_type"),
        ],
        &[],
    );
    let tuple_node: CheckedNodeId =
        serde_json::from_value(node_id(&declaration_key("Pair", "tuple_value_type"))).unwrap();
    let record_node: CheckedNodeId =
        serde_json::from_value(node_id(&declaration_key("Receipt", "record_value_type"))).unwrap();
    let tuple_key = NodeKey::new("tuple-stage", vec![PathSegment::Text("Pair".into())], 0).unwrap();
    let record_key =
        NodeKey::new("record-stage", vec![PathSegment::Text("Receipt".into())], 0).unwrap();
    let identities = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [SelectedExactDeclarationRow::new(
            record_node.clone(),
            IDENTITY,
            SelectedExactDeclarationForm::RecordValueType,
            record.clone(),
            SelectedExactIdentity::Record(record_key.clone()),
        )],
        [SelectedExactFieldRow::new(
            record_node.clone(),
            IDENTITY,
            record.clone(),
            format!("{record}/pair"),
            MemberId::new(MemberOwner::Node(record_key.clone()), "pair").unwrap(),
        )],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .unwrap();
    let tuple_row =
        SelectedTupleDeclarationRow::new(tuple_node, IDENTITY, tuple, tuple_key.clone());
    let view = admitted
        .project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&tuple_row),
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor(),
        )
        .unwrap();
    assert_eq!(view.tuples()[0].positions(), &[ValueType::Boolean]);
    assert_eq!(
        view.records()[0].view().fields()[0].value_type(),
        &ValueType::Composite(tuple_key)
    );
    let competing = SelectedTupleDeclarationRow::new(
        tuple_row.structural_node.clone(),
        IDENTITY,
        tuple_row.original_identity.clone(),
        record_key,
    );
    let refusal = admitted
        .project_selected_type_declarations(
            &identities,
            &[competing],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        refusal.code,
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness
    );
}

#[test]
#[trace("FR-354-AC-7")]
fn selected_record_many_fields_respects_exact_work_boundary() {
    let record = orders("Receipt");
    let mut selected = document(vec![typed_object("Receipt", "record", &[], &[])]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind": {"module": IDENTITY, "name": "record"},
        "construct": {"meaning": "filament.meaning.model.record-value-type/v1"}
    }));
    let names = (0..128)
        .map(|index| format!("field{index:03}{}", "x".repeat(96)))
        .collect::<Vec<_>>();
    for name in &names {
        selected["types"][0]["fields"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "identity": format!("{record}/{name}"), "name": name,
                "typeRef": "ix://filament/native/Boolean", "presence": "required",
                "nullable": false, "defaultKind": "none",
                "multiplicity": {"lower": 1, "upper": 1, "ordered": false, "unique": true}
            }));
    }
    let admitted = admit(&selected, &[("Receipt", "record_value_type")], &[]);
    let record_node: CheckedNodeId =
        serde_json::from_value(node_id(&declaration_key("Receipt", "record_value_type"))).unwrap();
    let record_key =
        NodeKey::new("record-stage", vec![PathSegment::Text("r".repeat(4096))], 0).unwrap();
    let declaration = SelectedExactDeclarationRow::new(
        record_node.clone(),
        IDENTITY,
        SelectedExactDeclarationForm::RecordValueType,
        record.clone(),
        SelectedExactIdentity::Record(record_key.clone()),
    );
    let fields = names
        .iter()
        .map(|name| {
            SelectedExactFieldRow::new(
                record_node.clone(),
                IDENTITY,
                record.clone(),
                format!("{record}/{name}"),
                MemberId::new(MemberOwner::Node(record_key.clone()), name.as_str()).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let identities = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [declaration],
        fields,
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .unwrap();
    assert_eq!(identities.field_rows().len(), names.len());
    let view = admitted
        .project_selected_type_declarations(
            &identities,
            &[],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(30_000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(30_000).cursor(),
        )
        .unwrap();
    assert_eq!(view.records()[0].view().fields().len(), names.len());
    assert_eq!(view.records()[0].view().fields()[0].name(), names[0]);
    assert_eq!(view.records()[0].view().fields()[127].name(), names[127]);
    assert!(view.work() < 30_000);
    assert!(admitted
        .project_selected_type_declarations(
            &identities,
            &[],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(view.work(), u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(view.work())
                .cursor()
        )
        .is_ok());
    let one_less = admitted
        .project_selected_type_declarations(
            &identities,
            &[],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(view.work() - 1, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(view.work() - 1)
                .cursor(),
        )
        .unwrap_err();
    assert_eq!(one_less.code, ExactTypeProjectionErrorCode::ExhaustedWork);
}

#[trace("FR-352-AC-5", "FR-358-AC-3")]
#[test]
fn admitted_selected_declared_unit_projects_only_with_matching_witness() {
    let mut selected = document(vec![typed_object(
        "Receipt",
        "record",
        &[],
        &[field("duration", "ix://filament/unit/acme/orders/second")],
    )]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind": {"module": IDENTITY, "name": "record"},
        "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
    }));
    selected["dimensions"] = json!([{
        "identity": "ix://acme/orders/dimension/Time", "name": "Time", "base": true, "terms": []
    }]);
    selected["units"] = json!([{
        "identity": "ix://acme/orders/unit/second", "name": "second",
        "dimension": "ix://acme/orders/dimension/Time", "scale": "1", "offset": "0"
    }]);
    let (mut wire, _, _) = package(&selected, &[("Receipt", "record_value_type")], &[]);
    let dimension = structural_id(
        IDENTITY,
        vec![
            json!("scalar_type"),
            json!("dimension"),
            json!("ix://acme/orders/dimension/Time"),
        ],
        0,
    );
    let unit = structural_id(
        IDENTITY,
        vec![
            json!("scalar_type"),
            json!("unit"),
            json!("ix://acme/orders/unit/second"),
        ],
        0,
    );
    let nodes = wire["semantic_graph"]["nodes"].as_array_mut().unwrap();
    nodes.push(json!({
        "node_id": dimension, "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "scalar_type", "semantic_form": "dimension", "semantic_type": dimension,
        "dependencies": [], "occurrences": [{"role": "generated", "ordinal": 0}],
        "owner": {"kind": "model", "identity": IDENTITY, "node": "ix://acme/orders/dimension/Time"},
        "body": {"term": "aggregate", "members": []}
    }));
    nodes.push(json!({
        "node_id": unit, "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "scalar_type", "semantic_form": "unit", "semantic_type": dimension,
        "dependencies": [dimension], "occurrences": [{"role": "generated", "ordinal": 0}],
        "owner": {"kind": "model", "identity": IDENTITY, "node": "ix://acme/orders/unit/second"},
        "body": {"term": "aggregate", "members": []}
    }));
    let text_type = node_id("scalar_type/text");
    let integer_type = node_id("scalar_type/integer");
    nodes.push(wire_node(
        "scalar_type/text",
        "scalar_type",
        "text",
        "scalar_type/text",
        &[],
        empty(),
    ));
    nodes.push(wire_node(
        "scalar_type/integer",
        "scalar_type",
        "integer",
        "scalar_type/integer",
        &[],
        empty(),
    ));
    let parameter = structural_id(
        "test/families",
        vec![
            json!("value"),
            json!("parameter"),
            json!("duration"),
            json!("0"),
        ],
        0,
    );
    nodes.push(json!({
        "node_id": parameter, "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": "value", "semantic_form": "parameter", "semantic_type": unit,
        "dependencies": [], "occurrences": [{"role": "expression", "ordinal": 0}],
        "body": {"term": "aggregate", "members": [
            {"term": "binding", "name": "name", "value": {"term": "literal", "type": text_type, "value_kind": "text", "value": "duration"}},
            {"term": "binding", "name": "level", "value": {"term": "literal", "type": integer_type, "value_kind": "integer", "value": "0"}}
        ]}
    }));
    let long_model_identity = format!("aaa/{}", "x".repeat(4096));
    select_model(&mut wire, &long_model_identity);
    let model_root = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .pop()
        .expect("new selected model root");
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .insert(0, model_root);
    settle(&mut wire);
    let evidence = evidence_with_document(&wire, IDENTITY, &selected);
    let admitted = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(admitted) => admitted,
        other => panic!("selected declared unit fixture must admit: {other:?}"),
    };
    let runtime_refusal = admitted
        .project_selected_type_declarations(
            &SelectedExactIdentities::empty(),
            &[],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(1000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(1000).cursor(),
        )
        .expect_err("a unit-bearing package cannot claim a complete runtime type view yet");
    assert_eq!(
        runtime_refusal.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    let unit: CheckedNodeId = serde_json::from_value(unit).unwrap();
    let parameter: CheckedNodeId = serde_json::from_value(parameter).unwrap();
    let record: CheckedNodeId =
        serde_json::from_value(node_id(&declaration_key("Receipt", "record_value_type"))).unwrap();
    let record_key = NodeKey::new("checked", vec![PathSegment::Text("Receipt".into())], 0).unwrap();
    let unit_id = UnitId::declared(
        NodeKey::new("checked", vec![PathSegment::Text("second".into())], 0).unwrap(),
    );
    let record_row = SelectedExactDeclarationRow::new(
        record.clone(),
        IDENTITY,
        SelectedExactDeclarationForm::RecordValueType,
        orders("Receipt"),
        SelectedExactIdentity::Record(record_key.clone()),
    );
    let unit_row = SelectedExactDeclarationRow::new(
        unit.clone(),
        IDENTITY,
        SelectedExactDeclarationForm::DeclaredUnit,
        "ix://acme/orders/unit/second",
        SelectedExactIdentity::DeclaredUnit(unit_id.clone()),
    );
    let mut short_lookup = filament_contract_model::NativeJoinBudget::new(128, u64::MAX);
    let mut short_lookup_account =
        filament_contract_model::test_support::read_account_with_work(short_lookup.work_limit());
    let lookup_error = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [unit_row.clone()],
        [],
        &mut short_lookup,
        &mut short_lookup_account.cursor(),
    )
    .expect_err("the selected unit row exceeds the short allowance");
    assert_eq!(
        lookup_error.code,
        ExactTypeProjectionErrorCode::ExhaustedWork
    );
    assert!(lookup_error.accounting.is_some());
    assert_eq!(
        lookup_error.denied.unwrap().amount,
        2 * unit_row.original_identity.len() as u128
    );
    let field_row = SelectedExactFieldRow::new(
        record.clone(),
        IDENTITY,
        orders("Receipt"),
        format!("{}/duration", orders("Receipt")),
        MemberId::new(MemberOwner::Node(record_key.clone()), "duration").unwrap(),
    );

    let missing = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [record_row.clone()],
        [field_row.clone()],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .unwrap();
    let missing_error = admitted
        .project_exact_type(
            &record,
            &missing,
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        missing_error.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    assert_eq!(missing_error.at.as_deref(), Some(&unit));

    let mut wrong_original = unit_row.clone();
    wrong_original.original_identity = "ix://acme/orders/unit/other".into();
    assert_eq!(
        SelectedExactIdentities::from_stage_rows(
            &admitted,
            [record_row.clone(), wrong_original],
            [field_row.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor()
        )
        .unwrap_err()
        .code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    let mut wrong_document = unit_row.clone();
    wrong_document.selected_document = "another/document".into();
    assert_eq!(
        SelectedExactIdentities::from_stage_rows(
            &admitted,
            [record_row.clone(), wrong_document],
            [field_row.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor()
        )
        .unwrap_err()
        .code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    let mut wrong_form = unit_row.clone();
    wrong_form.form = SelectedExactDeclarationForm::RecordValueType;
    assert_eq!(
        SelectedExactIdentities::from_stage_rows(
            &admitted,
            [record_row.clone(), wrong_form],
            [field_row.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor()
        )
        .unwrap_err()
        .code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    let mut foreign = unit_row.clone();
    foreign.structural_node.package = "foreign".into();
    assert_eq!(
        SelectedExactIdentities::from_stage_rows(
            &admitted,
            [record_row.clone(), foreign],
            [field_row.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor()
        )
        .unwrap_err()
        .code,
        ExactTypeProjectionErrorCode::ForeignNode
    );

    let mut shared_key = unit_row.clone();
    shared_key.exact_identity = SelectedExactIdentity::DeclaredUnit(UnitId::declared(record_key));
    let collision = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [record_row.clone(), shared_key],
        [field_row.clone()],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .unwrap_err();
    assert_eq!(
        collision.code,
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness
    );
    assert_eq!(collision.at.as_deref(), Some(&unit));

    let witnessed = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [record_row, unit_row],
        [field_row],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .unwrap();
    let projected = admitted
        .project_exact_type(
            &record,
            &witnessed,
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .unwrap();
    assert_eq!(
        admitted
            .project_exact_type(
                &parameter,
                &witnessed,
                &mut filament_contract_model::NativeJoinBudget::new(10, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(10).cursor()
            )
            .unwrap()
            .value_type(),
        &ValueType::Quantity(unit_id.clone())
    );
    let view = projected.record_view().unwrap();
    assert_eq!(view.fields().len(), 1);
    assert_eq!(view.fields()[0].value_type(), &ValueType::Quantity(unit_id));
    let mut exhausted_budget = filament_contract_model::NativeJoinBudget::new(4, u64::MAX);
    let mut exhausted_budget_account =
        filament_contract_model::test_support::read_account_with_work(
            exhausted_budget.work_limit(),
        );
    let exhausted = admitted
        .project_exact_type(
            &record,
            &witnessed,
            &mut exhausted_budget,
            &mut exhausted_budget_account.cursor(),
        )
        .unwrap_err();
    assert_eq!(exhausted.code, ExactTypeProjectionErrorCode::ExhaustedWork);
    assert_eq!(exhausted.requested, None);
    assert_eq!(exhausted.at, None);
    assert_eq!(exhausted.form, None);
    crate::native_join_budget::assert_projection_stop(
        &exhausted_budget,
        exhausted.denied,
        exhausted.accounting.is_some(),
    );
    assert_eq!(
        exhausted.denied.unwrap().kind,
        filament_contract_model::NativeJoinChargeKind::Work
    );
    assert_eq!(exhausted.work, 4);
}

/// Complete record projections read every retained effective field, including
/// inherited fields and members with no expression read.
#[trace("FR-352-AC-2")]
#[test]
fn admitted_selected_records_project_complete_exact_views() {
    let mut selected = document(vec![
        value_type("Digit", "integer", Some(("0", "9"))),
        typed_object(
            "Receipt",
            "record",
            &[],
            &[field("total", "ix://filament/native/Integer")],
        ),
        typed_object(
            "Attempt",
            "record",
            &["Receipt"],
            &[field("note", "ix://filament/native/String").optional()],
        ),
        typed_object(
            "Flag",
            "record",
            &["Receipt"],
            &[
                field("total", "ix://filament/native/Boolean")
                    .redefining(&format!("{}/total", orders("Receipt"))),
                field("set", "ix://filament/native/Boolean"),
            ],
        ),
        typed_object("Tick", "record", &[], &[field("count", &orders("Digit"))]),
    ]);
    selected["constructs"]
        .as_array_mut()
        .expect("construct catalog")
        .push(json!({
            "kind": {"module": IDENTITY, "name": "record"},
            "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
        }));
    let declared = [
        ("Receipt", "record_value_type"),
        ("Attempt", "record_value_type"),
        ("Flag", "record_value_type"),
        ("Tick", "record_value_type"),
    ];
    let admitted = admit(&selected, &declared, &[]);
    let mut declaration_rows = Vec::new();
    let mut field_rows = Vec::new();
    let mut records = Vec::new();
    for (short, fields) in [
        ("Receipt", vec![("Receipt", "total")]),
        ("Attempt", vec![("Receipt", "total"), ("Attempt", "note")]),
        ("Flag", vec![("Flag", "total"), ("Flag", "set")]),
        ("Tick", vec![("Tick", "count")]),
    ] {
        let structural: CheckedNodeId =
            serde_json::from_value(node_id(&declaration_key(short, "record_value_type")))
                .expect("structural record ID");
        let key = NodeKey::new("checked", vec![PathSegment::Text(short.into())], 0)
            .expect("Exact record key");
        declaration_rows.push(SelectedExactDeclarationRow::new(
            structural.clone(),
            IDENTITY,
            SelectedExactDeclarationForm::RecordValueType,
            orders(short),
            SelectedExactIdentity::Record(key.clone()),
        ));
        for (owner, name) in fields {
            field_rows.push(SelectedExactFieldRow::new(
                structural.clone(),
                IDENTITY,
                orders(short),
                format!("{}/{name}", orders(owner)),
                MemberId::new(MemberOwner::Node(key.clone()), format!("{owner}/{name}"))
                    .expect("Exact member ID"),
            ));
        }
        records.push((short, structural, key));
    }
    let missing_tick = SelectedExactIdentities::from_stage_rows(
        &admitted,
        declaration_rows.clone(),
        field_rows
            .iter()
            .filter(|row| {
                row.field_original_identity.as_ref() != format!("{}/count", orders("Tick"))
            })
            .cloned(),
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("the other rows join");
    let tick_node = &records[3].1;
    let missing = admitted
        .project_exact_type(
            tick_node,
            &missing_tick,
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .expect_err("unwitnessed count refuses the whole view");
    assert_eq!(
        missing.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    assert_eq!(missing.requested.as_deref(), Some(tick_node));
    assert_eq!(missing.at.as_deref(), Some(tick_node));
    assert_eq!(missing.form.as_deref(), Some("model/record_value_type"));
    let mut conflicting_fields = field_rows.clone();
    let duplicate_member_id = conflicting_fields[1].member_id.clone();
    conflicting_fields[2].member_id = duplicate_member_id;
    assert_eq!(
        SelectedExactIdentities::from_stage_rows(
            &admitted,
            declaration_rows.clone(),
            conflicting_fields,
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor()
        )
        .expect_err("distinct effective fields cannot share one Exact member")
        .code,
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
    );

    let witnesses = SelectedExactIdentities::from_stage_rows(
        &admitted,
        declaration_rows,
        field_rows,
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("all selected rows join the admitted package");
    let projections = records
        .iter()
        .map(|(_, structural, key)| {
            let projection = admitted
                .project_exact_type(
                    structural,
                    &witnesses,
                    &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                    &mut filament_contract_model::test_support::read_account_with_work(100)
                        .cursor(),
                )
                .expect("complete selected record");
            assert_eq!(projection.value_type(), &ValueType::Composite(key.clone()));
            assert_eq!(
                projection.record_view().expect("record view").record_key(),
                key
            );
            projection
        })
        .collect::<Vec<_>>();
    let digit = ValueType::Int(
        filament_exact::IntegerInterval::new(Integer::from(0_i64), Integer::from(9_i64)).unwrap(),
    );
    for (index, expected_fields) in [
        vec![("Receipt", "total", ValueType::Integer, Presence::Required)],
        vec![
            ("Receipt", "total", ValueType::Integer, Presence::Required),
            ("Attempt", "note", ValueType::String, Presence::Optional),
        ],
        vec![
            ("Flag", "total", ValueType::Boolean, Presence::Required),
            ("Flag", "set", ValueType::Boolean, Presence::Required),
        ],
        vec![("Tick", "count", digit, Presence::Required)],
    ]
    .into_iter()
    .enumerate()
    {
        let expected = expected_fields
            .into_iter()
            .map(|(owner, name, ty, presence)| {
                (
                    format!("{}/{name}", orders(owner)),
                    name.to_owned(),
                    MemberId::new(
                        MemberOwner::Node(records[index].2.clone()),
                        format!("{owner}/{name}"),
                    )
                    .unwrap(),
                    ty,
                    presence,
                )
            })
            .collect::<Vec<_>>();
        let actual = projections[index]
            .record_view()
            .unwrap()
            .fields()
            .iter()
            .map(|field| {
                (
                    field.ir_identity().to_owned(),
                    field.name().to_owned(),
                    field.member_id().clone(),
                    field.value_type().clone(),
                    field.presence(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            actual, expected,
            "complete ordered {} fields",
            records[index].0
        );
        for other in index + 1..records.len() {
            assert_ne!(
                projections[index].value_type(),
                projections[other].value_type()
            );
        }
    }
    assert_eq!(
        projections[0].record_view().expect("Receipt").fields()[0].value_type(),
        &ValueType::Integer,
    );
    assert_eq!(
        projections[2].record_view().expect("Flag").fields()[0].value_type(),
        &ValueType::Boolean,
    );
    assert_eq!(
        projections[2]
            .record_view()
            .expect("Flag")
            .fields()
            .iter()
            .map(|field| field.ir_identity().to_owned())
            .collect::<Vec<_>>(),
        vec![
            format!("{}/total", orders("Flag")),
            format!("{}/set", orders("Flag")),
        ],
    );
    let mut exhausted_budget = filament_contract_model::NativeJoinBudget::new(
        witnesses.field_rows().len() as u64 + 2,
        u64::MAX,
    );
    let mut exhausted_budget_account =
        filament_contract_model::test_support::read_account_with_work(
            exhausted_budget.work_limit(),
        );
    let exhausted = admitted
        .project_exact_type(
            tick_node,
            &witnesses,
            &mut exhausted_budget,
            &mut exhausted_budget_account.cursor(),
        )
        .expect_err("the field itself must be charged");
    assert_eq!(exhausted.code, ExactTypeProjectionErrorCode::ExhaustedWork);
    assert_eq!(exhausted.requested, None);
    assert_eq!(exhausted.at, None);
    assert_eq!(exhausted.form, None);
    crate::native_join_budget::assert_projection_stop(
        &exhausted_budget,
        exhausted.denied,
        exhausted.accounting.is_some(),
    );
    assert_eq!(
        exhausted.denied.unwrap().kind,
        filament_contract_model::NativeJoinChargeKind::Work
    );
    assert_eq!(
        projections[1]
            .record_view()
            .expect("Attempt fields")
            .fields()
            .iter()
            .map(|field| (
                field.ir_identity().to_owned(),
                field.name().to_owned(),
                field.presence()
            ))
            .collect::<Vec<_>>(),
        vec![
            (
                format!("{}/total", orders("Receipt")),
                "total".into(),
                Presence::Required
            ),
            (
                format!("{}/note", orders("Attempt")),
                "note".into(),
                Presence::Optional
            ),
        ],
    );
    let tick = projections[3].record_view().expect("Tick fields");
    let count = &tick.fields()[0];
    assert_eq!(count.ir_identity(), format!("{}/count", orders("Tick")));
    assert_eq!(count.name(), "count");
    assert_eq!(
        count.member_id().owner(),
        &MemberOwner::Node(records[3].2.clone())
    );
    assert_eq!(count.presence(), Presence::Required);
    assert_eq!(
        count.value_type(),
        &ValueType::Int(
            filament_exact::IntegerInterval::new(
                "0".parse().expect("lower"),
                "9".parse().expect("upper"),
            )
            .expect("inclusive interval")
        ),
    );
    let shape = tick.field_declarations();
    let missing =
        record(&shape, tick.record_key().clone(), vec![]).expect_err("required count is missing");
    assert_eq!(missing.cause, ConstructionCause::MissingField);
    let ten: Integer = "10".parse().expect("integer");
    let out_of_range = record(
        &shape,
        tick.record_key().clone(),
        vec![(
            count.member_id().clone(),
            FieldValue::Present(ExactValue::Integer(ten)),
        )],
    )
    .expect_err("count exceeds the selected range");
    assert_eq!(out_of_range.cause, ConstructionCause::TypeMismatch);

    let mut foreign = records[0].1.clone();
    foreign.package = "other/package".into();
    assert_eq!(
        admitted
            .project_exact_type(
                &foreign,
                &witnesses,
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor()
            )
            .expect_err("a similarly named foreign record is not selected")
            .code,
        ExactTypeProjectionErrorCode::ForeignNode,
    );
}

fn clock_place_object_witnesses(
    admitted: &CheckedPackageV2,
    objects: &[&str],
) -> SelectedExactIdentities {
    let rows = objects.iter().map(|name| {
        SelectedExactDeclarationRow::new(
            serde_json::from_value(node_id(&declaration_key(name, OBJECT)))
                .expect("structural object node"),
            IDENTITY,
            SelectedExactDeclarationForm::ObjectType,
            orders(name),
            SelectedExactIdentity::Object(EffectiveId::new(
                None,
                OriginalDeclarationKey::new(IDENTITY, orders(name)),
            )),
        )
    });
    SelectedExactIdentities::from_stage_rows(
        admitted,
        rows,
        [],
        &mut NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("selected object witnesses")
}

#[trace("FR-354-AC-17", "FR-354-AC-19", "FR-360-AC-2", "FR-360-AC-3")]
#[test]
fn clock_place_projection_preserves_declarations_and_charges_the_shared_budget() {
    const CLOCK: &str = "ix://filament/native/Clock";
    let selected = document(vec![
        object(
            "Machine",
            &[],
            &[
                field("active", "ix://filament/native/Boolean"),
                field("elapsed", CLOCK),
                field("clock", "ix://filament/native/Integer"),
                field("last", CLOCK).optional(),
                field("laps", CLOCK).many((0, Some(3), true, false)),
                field("refs", &orders("ClockRef")),
                field("timers", &orders("ClockMap")),
            ],
        ),
        object("Child", &["Machine"], &[]),
        json!({"identity":orders("ClockRef"),"kind":"reference","target":CLOCK}),
        json!({"identity":orders("ClockMap"),"kind":"map","keys":"ix://filament/native/Text",
            "values":CLOCK,"bound":{"lower":0}}),
    ]);
    let admitted = admit(&selected, &[("Machine", OBJECT), ("Child", OBJECT)], &[]);
    let witnesses = clock_place_object_witnesses(&admitted, &["Machine", "Child"]);
    let mut ample = NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut ample_account =
        filament_contract_model::test_support::read_account_with_work(ample.work_limit());
    let complete = admitted
        .project_selected_type_declarations(
            &witnesses,
            &[],
            &[],
            &mut ample,
            &mut ample_account.cursor(),
        )
        .expect("selected objects with native clock places");
    let machine = complete
        .objects()
        .iter()
        .find(|object| object.original_identity() == orders("Machine"))
        .expect("Machine projection");
    let child = complete
        .objects()
        .iter()
        .find(|object| object.original_identity() == orders("Child"))
        .expect("Child projection");
    assert_eq!(
        machine
            .declared_fields()
            .iter()
            .map(|field| (field.name(), field.value_type()))
            .collect::<Vec<_>>(),
        [
            ("active", &ValueType::Boolean),
            ("clock", &ValueType::Integer),
            ("refs", &ValueType::ClockReference),
        ]
    );
    assert_eq!(machine.fields(), machine.declared_fields());
    assert_eq!(child.fields(), machine.fields());
    assert_eq!(
        child.supertypes(),
        std::slice::from_ref(machine.effective_id())
    );
    assert!(child.declared_fields().is_empty());
    assert!(child.declared_clock_fields().is_empty());
    let owner: CheckedNodeId =
        serde_json::from_value(node_id(&declaration_key("Machine", OBJECT))).unwrap();
    let clocks = machine.declared_clock_fields();
    assert_eq!(clocks.len(), 4);
    for (clock, (name, presence, position)) in clocks.iter().zip([
        ("elapsed", Presence::Required, 1),
        ("last", Presence::Optional, 3),
        ("laps", Presence::Required, 4),
        ("timers", Presence::Required, 6),
    ]) {
        let original = format!("{}/{name}", orders("Machine"));
        assert_eq!(clock.name(), name);
        assert_eq!(clock.original_identity(), original);
        assert_eq!(clock.clock_place(), (&owner, original.as_str()));
        assert_eq!(clock.presence(), presence);
        assert_eq!(clock.authored_position(), position);
    }
    let paid = crate::native_join_budget::projection_delta(&ample, &mut ample_account, 0);
    assert_eq!(
        paid,
        crate::native_join_budget::projection_charge(&ample, &mut ample_account)
    );
    let mut exact = NativeJoinBudget::new(paid.work, paid.storage);
    let mut exact_account =
        filament_contract_model::test_support::read_account_with_work(exact.work_limit());
    assert_eq!(
        admitted.clone().project_selected_type_declarations(
            &witnesses,
            &[],
            &[],
            &mut exact,
            &mut exact_account.cursor()
        ),
        Ok(complete)
    );
    assert_eq!(
        crate::native_join_budget::projection_delta(&exact, &mut exact_account, 0),
        paid
    );
    for (work, storage, code, kind) in [
        (
            paid.work - 1,
            paid.storage,
            ExactTypeProjectionErrorCode::ExhaustedWork,
            NativeJoinChargeKind::Work,
        ),
        (
            paid.work,
            paid.storage - 1,
            ExactTypeProjectionErrorCode::ExhaustedStorage,
            NativeJoinChargeKind::Storage,
        ),
    ] {
        let mut short = NativeJoinBudget::new(work, storage);
        let mut short_account =
            filament_contract_model::test_support::read_account_with_work(short.work_limit());
        let error = admitted
            .project_selected_type_declarations(
                &witnesses,
                &[],
                &[],
                &mut short,
                &mut short_account.cursor(),
            )
            .expect_err("one missing unit refuses the whole object projection");
        assert_eq!(error.code, code);
        assert_eq!(error.denied.expect("unpaid charge").kind, kind);
        match kind {
            NativeJoinChargeKind::Work => assert!(error.accounting.is_some()),
            NativeJoinChargeKind::Storage => assert!(error.denied_locus.is_some()),
        }
        assert_eq!(short.last_success_delta(), None);
    }
}

#[trace("FR-354-AC-18")]
#[test]
fn clock_place_projection_preserves_an_unsupported_data_field_refusal() {
    // A bare Decimal has no range policy and therefore has no Exact field type.
    let project = |first: &Field, second: &Field| {
        let selected = document(vec![object(
            "Machine",
            &[],
            &[
                field(first.name, &first.type_ref),
                field(second.name, &second.type_ref),
            ],
        )]);
        let admitted = admit(&selected, &[("Machine", OBJECT)], &[]);
        let witnesses = clock_place_object_witnesses(&admitted, &["Machine"]);
        let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
        let mut budget_account =
            filament_contract_model::test_support::read_account_with_work(budget.work_limit());
        let refusal = admitted
            .project_selected_type_declarations(
                &witnesses,
                &[],
                &[],
                &mut budget,
                &mut budget_account.cursor(),
            )
            .expect_err("unsupported data field refuses the whole projection");
        assert_eq!(
            refusal.code,
            ExactTypeProjectionErrorCode::UnsupportedExactType
        );
        assert_eq!(refusal.form.as_deref(), Some("object_field_type"));
        let owner: CheckedNodeId =
            serde_json::from_value(node_id(&declaration_key("Machine", OBJECT))).unwrap();
        assert_eq!(refusal.at.as_deref(), Some(&owner));
        assert_eq!(
            refusal.work,
            crate::native_join_budget::projection_charge(&budget, &mut budget_account).work
        );
        assert_eq!(budget.last_success_delta(), None);
        crate::native_join_budget::projection_charge(&budget, &mut budget_account)
    };
    let unsupported = field("policyless", "ix://filament/native/Decimal");
    let clock = field("elapsed", "ix://filament/native/Clock");
    let data = field("active", "ix://filament/native/Boolean");
    let _ = project(&clock, &unsupported);
    assert_eq!(project(&unsupported, &clock), project(&unsupported, &data));
}

/// An admitted field with no complete Exact representation refuses the whole
/// record before a selected view is returned.
#[trace("FR-354-AC-18")]
#[test]
fn admitted_record_with_unsupported_field_refuses_without_view() {
    let mut selected = document(vec![typed_object(
        "Unsupported",
        "record",
        &[],
        &[field("value", "ix://filament/native/Clock")],
    )]);
    selected["constructs"]
        .as_array_mut()
        .expect("construct catalog")
        .push(json!({
            "kind": {"module": IDENTITY, "name": "record"},
            "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
        }));
    let admitted = admit(&selected, &[("Unsupported", "record_value_type")], &[]);
    let structural: CheckedNodeId = serde_json::from_value(node_id(&declaration_key(
        "Unsupported",
        "record_value_type",
    )))
    .expect("structural record ID");
    let key = NodeKey::new("checked", vec![PathSegment::Text("Unsupported".into())], 0)
        .expect("Exact record key");
    let witnesses = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [SelectedExactDeclarationRow::new(
            structural.clone(),
            IDENTITY,
            SelectedExactDeclarationForm::RecordValueType,
            orders("Unsupported"),
            SelectedExactIdentity::Record(key.clone()),
        )],
        [SelectedExactFieldRow::new(
            structural.clone(),
            IDENTITY,
            orders("Unsupported"),
            format!("{}/value", orders("Unsupported")),
            MemberId::new(MemberOwner::Node(key), "value").expect("Exact member ID"),
        )],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("selected rows");
    let refusal = admitted
        .project_exact_type(
            &structural,
            &witnesses,
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .expect_err("a Clock field is not represented by this field projection");
    assert_eq!(
        refusal.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    assert_eq!(refusal.at.as_deref(), Some(&structural));
}

/// Trusted native rows exercise a late unsupported member and bounded whole-record reads.
#[test]
fn admitted_native_record_late_unsupported_field_respects_exact_work_boundary() {
    // Independently counted: requested node + semantic type + two witness rows + two fields.
    const COMPLETE_WORK: u64 = 6;
    const BEFORE_SECOND_FIELD: u64 = 5;
    for (name, second_type) in [
        ("LateUnsupported", "ix://filament/native/Clock"),
        ("CompleteInteger", "ix://filament/native/Integer"),
    ] {
        let mut selected = document(vec![typed_object(
            name,
            "record",
            &[],
            &[
                field("first", "ix://filament/native/Integer"),
                field("second", second_type),
            ],
        )]);
        selected["constructs"]
            .as_array_mut()
            .expect("construct catalog")
            .push(json!({
                "kind": {"module": IDENTITY, "name": "record"},
                "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
            }));
        let admitted = admit(&selected, &[(name, "record_value_type")], &[]);
        let structural: CheckedNodeId =
            serde_json::from_value(node_id(&declaration_key(name, "record_value_type")))
                .expect("structural record ID");
        let key = NodeKey::new("checked", vec![PathSegment::Text(name.into())], 0)
            .expect("Exact record key");
        let members = ["first", "second"].map(|field_name| {
            MemberId::new(MemberOwner::Node(key.clone()), field_name).expect("Exact field member")
        });
        let field_rows =
            ["first", "second"]
                .into_iter()
                .zip(&members)
                .map(|(field_name, member)| {
                    SelectedExactFieldRow::new(
                        structural.clone(),
                        IDENTITY,
                        orders(name),
                        format!("{}/{field_name}", orders(name)),
                        member.clone(),
                    )
                });
        let witnesses = SelectedExactIdentities::from_stage_rows(
            &admitted,
            [SelectedExactDeclarationRow::new(
                structural.clone(),
                IDENTITY,
                SelectedExactDeclarationForm::RecordValueType,
                orders(name),
                SelectedExactIdentity::Record(key.clone()),
            )],
            field_rows,
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .expect("both native field witnesses join this independently admitted record");
        let cloned = admitted.clone();
        drop(selected);
        let exhausted = filament_contract_model::ExactTypeProjectionError {
            code: ExactTypeProjectionErrorCode::ExhaustedWork,
            requested: None,
            at: None,
            form: None,
            work: BEFORE_SECOND_FIELD,
            configured_bound: Some(BEFORE_SECOND_FIELD),
            denied: Some(filament_contract_model::NativeJoinDeniedCharge {
                kind: filament_contract_model::NativeJoinChargeKind::Work,
                amount: 1,
            }),
            accounting: None,
            order_stop: None,
        };
        for package in [&admitted, &cloned] {
            for _ in 0..2 {
                let actual = package
                    .project_exact_type(
                        &structural,
                        &witnesses,
                        &mut filament_contract_model::NativeJoinBudget::new(
                            BEFORE_SECOND_FIELD,
                            u64::MAX,
                        ),
                        &mut filament_contract_model::test_support::read_account_with_work(
                            BEFORE_SECOND_FIELD,
                        )
                        .cursor(),
                    )
                    .expect_err("the second field must consume work before its leaf is inspected");
                assert!(actual.accounting.is_some());
                assert_eq!(actual.code, exhausted.code);
                assert_eq!(actual.work, exhausted.work);
                assert_eq!(actual.denied, exhausted.denied);
                assert_eq!(actual.configured_bound, exhausted.configured_bound);
            }
        }
        if name == "LateUnsupported" {
            let unsupported = filament_contract_model::ExactTypeProjectionError {
                code: ExactTypeProjectionErrorCode::UnsupportedExactType,
                requested: Some(Box::new(structural.clone())),
                at: Some(Box::new(structural.clone())),
                form: Some("model/record_value_type".into()),
                work: COMPLETE_WORK,
                denied: None,
                configured_bound: None,
                accounting: None,
                order_stop: None,
            };
            for limit in [COMPLETE_WORK, 100] {
                assert_eq!(
                    admitted.project_exact_type(
                        &structural,
                        &witnesses,
                        &mut filament_contract_model::NativeJoinBudget::new(limit, u64::MAX),
                        &mut filament_contract_model::test_support::read_account_with_work(limit)
                            .cursor()
                    ),
                    Err(unsupported.clone()),
                );
            }
            drop(admitted);
            for limit in [COMPLETE_WORK, 100] {
                for _ in 0..2 {
                    assert_eq!(
                        cloned.project_exact_type(
                            &structural,
                            &witnesses,
                            &mut filament_contract_model::NativeJoinBudget::new(limit, u64::MAX),
                            &mut filament_contract_model::test_support::read_account_with_work(
                                limit
                            )
                            .cursor()
                        ),
                        Err(unsupported.clone()),
                        "a late unsupported field refuses the entire result",
                    );
                }
            }
        } else {
            let projected = admitted
                .project_exact_type(
                    &structural,
                    &witnesses,
                    &mut filament_contract_model::NativeJoinBudget::new(COMPLETE_WORK, u64::MAX),
                    &mut filament_contract_model::test_support::read_account_with_work(
                        COMPLETE_WORK,
                    )
                    .cursor(),
                )
                .expect("both Integer fields fit the independently counted allowance");
            assert_eq!(projected.node(), &structural);
            assert_eq!(projected.type_node(), &structural);
            assert_eq!(projected.work(), COMPLETE_WORK);
            assert_eq!(projected.value_type(), &ValueType::Composite(key.clone()));
            let view = projected.record_view().expect("complete record view");
            assert_eq!(view.record_key(), &key);
            let actual = view
                .fields()
                .iter()
                .map(|field| {
                    (
                        field.ir_identity().to_owned(),
                        field.name().to_owned(),
                        field.member_id().clone(),
                        field.presence(),
                        field.value_type().clone(),
                    )
                })
                .collect::<Vec<_>>();
            let expected = ["first", "second"]
                .into_iter()
                .zip(members)
                .map(|(field_name, member)| {
                    (
                        format!("{}/{field_name}", orders(name)),
                        field_name.to_owned(),
                        member,
                        Presence::Required,
                        ValueType::Integer,
                    )
                })
                .collect::<Vec<_>>();
            assert_eq!(actual, expected);
            assert_eq!(
                admitted.project_exact_type(
                    &structural,
                    &witnesses,
                    &mut filament_contract_model::NativeJoinBudget::new(COMPLETE_WORK, u64::MAX),
                    &mut filament_contract_model::test_support::read_account_with_work(
                        COMPLETE_WORK
                    )
                    .cursor()
                ),
                Ok(projected.clone())
            );
            drop(admitted);
            for _ in 0..2 {
                assert_eq!(
                    cloned.project_exact_type(
                        &structural,
                        &witnesses,
                        &mut filament_contract_model::NativeJoinBudget::new(
                            COMPLETE_WORK,
                            u64::MAX
                        ),
                        &mut filament_contract_model::test_support::read_account_with_work(
                            COMPLETE_WORK
                        )
                        .cursor()
                    ),
                    Ok(projected.clone())
                );
            }
        }
    }
}

/// A selected record's nested record and object-reference fields resolve by
/// admitted target declaration and consume work at each target.
#[test]
fn admitted_nested_record_and_reference_fields_require_target_witnesses_and_work() {
    let mut selected = document(vec![
        typed_object("Address", "record", &[], &[]),
        object("Person", &[], &[]),
        typed_object(
            "Envelope",
            "record",
            &[],
            &[
                field("address", &orders("Address")),
                field("person", &orders("Person")),
            ],
        ),
    ]);
    selected["constructs"]
        .as_array_mut()
        .expect("construct catalog")
        .push(json!({
            "kind": {"module": IDENTITY, "name": "record"},
            "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
        }));
    let admitted = admit(
        &selected,
        &[
            ("Address", "record_value_type"),
            ("Person", OBJECT),
            ("Envelope", "record_value_type"),
        ],
        &[],
    );
    let structural = |short, form| -> CheckedNodeId {
        serde_json::from_value(node_id(&declaration_key(short, form)))
            .expect("admitted structural declaration")
    };
    let address = structural("Address", "record_value_type");
    let person = structural("Person", OBJECT);
    let envelope = structural("Envelope", "record_value_type");
    let key = |short: &str| {
        NodeKey::new("checked", vec![PathSegment::Text(short.into())], 0)
            .expect("Exact declaration key")
    };
    let address_key = key("Address");
    let envelope_key = key("Envelope");
    let person_id = EffectiveId::new(
        None,
        OriginalDeclarationKey::new(IDENTITY, orders("Person")),
    );
    let address_row = SelectedExactDeclarationRow::new(
        address.clone(),
        IDENTITY,
        SelectedExactDeclarationForm::RecordValueType,
        orders("Address"),
        SelectedExactIdentity::Record(address_key.clone()),
    );
    let person_row = SelectedExactDeclarationRow::new(
        person.clone(),
        IDENTITY,
        SelectedExactDeclarationForm::ObjectType,
        orders("Person"),
        SelectedExactIdentity::Object(person_id.clone()),
    );
    let envelope_row = SelectedExactDeclarationRow::new(
        envelope.clone(),
        IDENTITY,
        SelectedExactDeclarationForm::RecordValueType,
        orders("Envelope"),
        SelectedExactIdentity::Record(envelope_key.clone()),
    );
    let field_rows = ["address", "person"].map(|name| {
        SelectedExactFieldRow::new(
            envelope.clone(),
            IDENTITY,
            orders("Envelope"),
            format!("{}/{name}", orders("Envelope")),
            MemberId::new(MemberOwner::Node(envelope_key.clone()), name)
                .expect("Exact field member"),
        )
    });
    let complete = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [
            address_row.clone(),
            person_row.clone(),
            envelope_row.clone(),
        ],
        field_rows.clone(),
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("selected target and field rows");
    let projection = admitted
        .project_exact_type(
            &envelope,
            &complete,
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .expect("complete nested field types");
    let fields = projection.record_view().expect("record view").fields();
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0].value_type(), &ValueType::Composite(address_key));
    assert_eq!(fields[1].value_type(), &ValueType::Reference(person_id));

    for (declarations, failed_target) in [
        (vec![person_row.clone(), envelope_row.clone()], &address),
        (vec![address_row, envelope_row], &person),
    ] {
        let missing = SelectedExactIdentities::from_stage_rows(
            &admitted,
            declarations,
            field_rows.clone(),
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .expect("incomplete target rows retain valid field joins");
        let refusal = admitted
            .project_exact_type(
                &envelope,
                &missing,
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
            )
            .expect_err("missing target witness refuses the complete view");
        assert_eq!(
            refusal.code,
            ExactTypeProjectionErrorCode::UnavailableIdentityWitness
        );
        assert_eq!(refusal.at.as_deref(), Some(failed_target));
    }
    for limit in [5, 7] {
        let mut refusal_budget = filament_contract_model::NativeJoinBudget::new(limit, u64::MAX);
        let mut refusal_budget_account =
            filament_contract_model::test_support::read_account_with_work(
                refusal_budget.work_limit(),
            );
        let refusal = admitted
            .project_exact_type(
                &envelope,
                &complete,
                &mut refusal_budget,
                &mut refusal_budget_account.cursor(),
            )
            .expect_err("nested target read must consume the remaining work");
        assert_eq!(refusal.code, ExactTypeProjectionErrorCode::ExhaustedWork);
        assert_eq!(refusal.requested, None);
        assert_eq!(refusal.at, None);
        assert_eq!(refusal.form, None);
        crate::native_join_budget::assert_projection_stop(
            &refusal_budget,
            refusal.denied,
            refusal.accounting.is_some(),
        );
        assert_eq!(
            refusal.denied.unwrap().kind,
            filament_contract_model::NativeJoinChargeKind::Work
        );
        assert_eq!(refusal.work, limit);
    }
}

pub(crate) fn record_project_control() -> (Value, CheckedPackageEvidence) {
    let document = document(vec![object(
        ORDER,
        &[],
        &[field("string", "ix://filament/native/String")],
    )]);
    let read = Read {
        owner: ORDER,
        field: "string",
        ty: Ty::String,
    };
    let (package, evidence, _) = self::package(&document, &[(ORDER, OBJECT)], &[read]);
    (package, evidence)
}

/// Trace: FR-349-AC-8, FSpec FR-322-AC-34.
#[trace("FR-349-AC-8", "FR-322-AC-34")]
#[test]
fn model_field_reference_without_deref_refuses_by_read_form() {
    let (mut wire, evidence) = record_project_control();
    let projection = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .iter_mut()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.record.project")
        .expect("model projection");
    let declaration = projection["body"]["operation"]["member"]["declaration"].clone();
    projection["body"]["arguments"][0]["target"] = declaration;
    settle(&mut wire);
    let result = read_with(&wire, &evidence, CheckedPackageReadLimits::bounded());
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Refused(refusal)
        if refusal.code == CheckedPackageRefusalCode::MalformedWire)
    );

    let projection = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .iter_mut()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.record.project")
        .expect("model projection");
    projection["body"]["operation"]["member"]
        .as_object_mut()
        .expect("field member")
        .remove("read_form");
    settle(&mut wire);
    let result = read_with(&wire, &evidence, CheckedPackageReadLimits::bounded());
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Refused(refusal)
        if refusal.code == CheckedPackageRefusalCode::IllTyped
            && refusal.cause == Some(CheckedPackageRefusalCause::OperatorIneligible))
    );
}

/// An admitted package holding an `integer.add` application and a
/// `value`/`literal` node, for refusals that need neither a model member
/// nor a relationship.
pub(crate) fn integer_add_control() -> CheckedPackageV2 {
    let argument = |placeholder: char| json!({"term": "reference", "target": node_id(&format!("placeholder/{placeholder}"))});
    scalar_operand_package(vec![argument('a'), argument('c')]).0
}

fn declaration_id(short: &str) -> CheckedNodeId {
    serde_json::from_value(node_id(&declaration_key(short, OBJECT))).expect("a node id")
}

fn fields_of(package: &CheckedPackageV2, short: &str) -> CheckedModelObjectFields {
    package
        .model_object_fields(&declaration_id(short))
        .expect("the object's fields")
}

/// Repeated public reads over reader-admitted packages preserve the exact
/// field result and structural package name as the graph grows.
#[trace("TC-227", "FR-038-AC-139", "FR-038-AC-144")]
#[test]
fn admitted_model_field_queries_preserve_results_across_graph_sizes() {
    for models in [4, 8, 16] {
        let names: Vec<String> = (0..models).map(|number| format!("R{number}")).collect();
        let types = names.iter().map(|name| object(name, &[], &[])).collect();
        let declarations: Vec<_> = names.iter().map(|name| (name.as_str(), OBJECT)).collect();
        let admitted = admit(&document(types), &declarations, &[]);
        let selected = names.last().expect("selected model");
        let expected = fields_of(&admitted, selected);
        let identity = admitted.name().to_owned();
        let sources = admitted.source_map().to_vec();
        for requests in [2, 4, 8] {
            for _ in 0..requests {
                assert_eq!(fields_of(&admitted, selected), expected);
            }
        }
        assert_eq!(admitted.name(), identity);
        assert_eq!(admitted.source_map(), sources);
    }
}

const ORDER: &str = "Order";

fn range(lower: i128, upper: i128) -> CheckedMemberType {
    CheckedMemberType::IntRange { lower, upper }
}

/// A small admitted graph for the public scalar operand API. The integer
/// bounds and application key use the same independently built preimages as
/// this module's model-field cases.
fn scalar_operand_package(arguments: Vec<Value>) -> (CheckedPackageV2, CheckedNodeId) {
    scalar_operand_package_for("filament.op.integer.add", "binary", arguments)
}

fn scalar_operand_package_for(
    operation: &str,
    operator: &str,
    arguments: Vec<Value>,
) -> (CheckedPackageV2, CheckedNodeId) {
    scalar_operand_package_with_bounds(operation, operator, arguments, Some(("0", "1000")))
}

fn scalar_operand_package_with_bounds(
    operation: &str,
    operator: &str,
    arguments: Vec<Value>,
    bounds: Option<(&str, &str)>,
) -> (CheckedPackageV2, CheckedNodeId) {
    scalar_operand_package_with_literal(operation, operator, arguments, bounds, "7")
}

fn scalar_operand_package_with_literal(
    operation: &str,
    operator: &str,
    arguments: Vec<Value>,
    bounds: Option<(&str, &str)>,
    literal_value: &str,
) -> (CheckedPackageV2, CheckedNodeId) {
    scalar_operand_package_named(
        operation,
        operator,
        arguments,
        bounds,
        literal_value,
        ["left", "right"],
    )
}

/// As [`scalar_operand_package_with_literal`], naming the two parameters
/// that the `a` and `b` argument placeholders reference.
fn scalar_operand_package_named(
    operation: &str,
    operator: &str,
    mut arguments: Vec<Value>,
    bounds: Option<(&str, &str)>,
    literal_value: &str,
    names: [&str; 2],
) -> (CheckedPackageV2, CheckedNodeId) {
    let mut nodes = BTreeMap::new();
    let integer = type_nodes(&Ty::Integer, &mut nodes);
    let bounded = if let Some((lower, upper)) = bounds {
        let body = bounds_body(&integer, lower, upper);
        let key = format!("bounded_domain/integer_range/{lower}/{upper}");
        nodes.insert(
            key.clone(),
            wire_node(
                &key,
                "bounded_domain",
                "integer_range",
                &integer,
                &[&integer],
                body,
            ),
        );
        key
    } else {
        integer.clone()
    };
    let text = "scalar_type/text".to_owned();
    nodes.insert(
        text.clone(),
        wire_node(&text, "scalar_type", "text", &text, &[], empty()),
    );
    let mut parameter_keys = Vec::new();
    for name in names {
        let body = json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "name", "value":
                {"term": "literal", "type": node_id(&text), "value_kind": "text", "value": name}},
            {"term": "binding", "name": "level", "value":
                {"term": "literal", "type": node_id(&integer), "value_kind": "integer", "value": "0"}},
        ]});
        let key = format!("value/parameter/{name}/{bounded}");
        let mut node = wire_node(&key, "value", "parameter", &bounded, &[], body);
        node["occurrences"] = json!([{"role": "expression", "ordinal": 0}]);
        nodes.insert(key.clone(), node);
        parameter_keys.push(key);
    }
    let literal_body = json!({"term": "literal", "type": node_id(&integer),
        "value_kind": "integer", "value": literal_value});
    let literal_key = format!("value/literal/{literal_value}/{bounded}");
    let mut literal_node = wire_node(
        &literal_key,
        "value",
        "literal",
        &bounded,
        &[],
        literal_body,
    );
    literal_node["occurrences"] = json!([{"role": "expression", "ordinal": 0}]);
    nodes.insert(literal_key.clone(), literal_node);
    for argument in &mut arguments {
        let Some(target) = argument.pointer_mut("/target/path/0") else {
            continue;
        };
        let replacement = match target.as_str() {
            Some("placeholder/a") => Some(&parameter_keys[0]),
            Some("placeholder/b") => Some(&parameter_keys[1]),
            Some("placeholder/c") => Some(&literal_key),
            _ => None,
        };
        if let Some(replacement) = replacement {
            *target = json!(replacement);
        }
    }
    if let Some(position) = arguments.iter().position(|argument| argument == "nested") {
        let inline = json!({"term": "literal", "type": node_id(&integer),
            "value_kind": "integer", "value": "7"});
        let nested_body = json!({
            "term": "application", "operator": "binary",
            "operation": {"identity": "filament.op.integer.add", "laws": [],
                "mode": null, "member": null, "leaves": []},
            "result_type": node_id(&bounded), "arguments": [inline.clone(), inline],
        });
        let nested_key = "expression/binary/nested".to_owned();
        let mut nested = wire_node(
            &nested_key,
            "expression",
            "binary",
            &bounded,
            &[],
            nested_body,
        );
        nested["occurrences"] = json!([{"role": "expression", "ordinal": 0}]);
        nodes.insert(nested_key.clone(), nested);
        arguments[position] = reference(&nested_key);
    }
    let body = json!({
        "term": "application", "operator": operator,
        "operation": {"identity": operation, "laws": [], "mode": null,
            "member": null, "leaves": []},
        "result_type": node_id(&bounded), "arguments": arguments,
    });
    let key = format!("expression/{operator}/root");
    let mut application = wire_node(&key, "expression", operator, &bounded, &[], body);
    application["occurrences"] = json!([{"role": "expression", "ordinal": 0}]);
    let mut package = nominal_package(&[]);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend(nodes.into_values());
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(application);
    crate::support::checked_package::settle(&mut package);
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .last_mut()
        .expect("application")["occurrences"]
        .as_array_mut()
        .expect("occurrences")
        .push(json!({"role": "expression", "ordinal": 1}));
    let mut second_source = package["source_map"]
        .as_array()
        .expect("source map")
        .last()
        .expect("application source")
        .clone();
    second_source["ordinal"] = json!(1);
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .push(second_source);
    let application_id: CheckedNodeId = serde_json::from_value(
        package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .last()
            .expect("application")["node_id"]
            .clone(),
    )
    .expect("node id");
    let evidence = evidence_for(&package);
    let admitted = match read_with(&package, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("expected scalar fixture admission, got {other:?}"),
    };
    (admitted, application_id)
}

#[trace("TC-048", "FR-038-AC-261")]
#[test]
fn tc_048_parameter_declarations_follow_scalar_operand_order() {
    use filament_contract_model::{
        CheckedOccurrence, CheckedOccurrenceRole, CheckedParameterDeclarationError,
        CheckedScalarOperandChild,
    };
    let occurrence = CheckedOccurrence {
        role: CheckedOccurrenceRole::Expression,
        ordinal: 0,
    };
    let argument = |placeholder: char| json!({"term": "reference", "target": node_id(&format!("placeholder/{placeholder}"))});
    let declared = |arguments: Vec<Value>| {
        let (package, application) = scalar_operand_package_named(
            "filament.op.integer.add",
            "binary",
            arguments,
            Some(("0", "9")),
            "7",
            ["a", "b"],
        );
        package
            .scalar_application_operands(&application, &occurrence)
            .expect("Int[0, 9] operands are finite")
            .into_iter()
            .map(|operand| {
                assert_eq!((operand.range.lower, operand.range.upper), (0, 9));
                let CheckedScalarOperandChild::GraphChild(id) = operand.child else {
                    panic!("a parameter operand is a graph child");
                };
                let declaration = package.parameter_declaration(&id).expect("declaration");
                assert_eq!(declaration.node, id);
                assert_eq!(declaration.level.as_ref(), "0");
                declaration.name.to_string()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(declared(vec![argument('a'), argument('b')]), ["a", "b"]);
    assert_eq!(declared(vec![argument('b'), argument('a')]), ["b", "a"]);

    // An inline literal operand carries no operand node id: its only id is the
    // containing application's, which is not a parameter.
    let (package, application) = scalar_operand_package_named(
        "filament.op.integer.add",
        "binary",
        vec![
            argument('a'),
            json!({"term": "literal", "type": node_id("scalar_type/integer"),
                "value_kind": "integer", "value": "7"}),
        ],
        Some(("0", "9")),
        "7",
        ["a", "b"],
    );
    let operands = package
        .scalar_application_operands(&application, &occurrence)
        .expect("operands");
    let CheckedScalarOperandChild::InlineLiteral {
        application: carried,
        occurrence: at,
        ordinal,
    } = &operands[1].child
    else {
        panic!("the literal operand is inline");
    };
    assert_eq!((carried, at, *ordinal), (&application, &occurrence, 1));
    assert_eq!(
        package.parameter_declaration(carried),
        Err(CheckedParameterDeclarationError::NotParameter)
    );
}

/// The child's independently assigned structural path: the public accessor
/// test does not inspect the admitted graph body to find its identity.
fn scalar_fixture_child_id(form: &str, value: &str) -> Value {
    assert!(matches!(form, "parameter" | "literal"));
    node_id(&format!(
        "value/{form}/{value}/bounded_domain/integer_range/0/1000"
    ))
}

#[trace(
    "TC-048",
    "FR-038-AC-159",
    "FR-038-AC-160",
    "FR-038-AC-161",
    "FR-038-AC-164"
)]
#[test]
fn tc_048_scalar_operands_keep_argument_identity_and_exact_range() {
    use filament_contract_model::{
        CheckedOccurrence, CheckedOccurrenceRole, CheckedScalarOperand, CheckedScalarOperandChild,
        CheckedScalarOperandError,
    };
    fn consume_child(entry: &CheckedScalarOperand) -> (u64, i128, i128, CheckedNodeId) {
        let node = match &entry.child {
            CheckedScalarOperandChild::GraphChild(node) => node.clone(),
            CheckedScalarOperandChild::InlineLiteral {
                application,
                occurrence,
                ordinal,
            } => {
                assert_eq!(*ordinal, entry.ordinal);
                assert_eq!(occurrence.role, CheckedOccurrenceRole::Expression);
                application.clone()
            }
        };
        (entry.ordinal, entry.range.lower, entry.range.upper, node)
    }
    fn consume_error(error: CheckedScalarOperandError) -> &'static str {
        match error {
            CheckedScalarOperandError::UnknownNode => "unknown node",
            CheckedScalarOperandError::NotApplication => "not application",
            CheckedScalarOperandError::MissingOccurrence => "missing occurrence",
            CheckedScalarOperandError::UnknownOperator => "unknown operator",
            CheckedScalarOperandError::IneligibleOperator => "ineligible operator",
            CheckedScalarOperandError::MissingChild => "missing child",
            CheckedScalarOperandError::MissingRange => "missing range",
            CheckedScalarOperandError::UnboundedRange => "unbounded range",
            CheckedScalarOperandError::RangeOutOfI128 => "out of i128",
        }
    }
    let first = node_id("placeholder/a");
    let integer = "scalar_type/integer".to_owned();
    let inline = json!({"term": "literal", "type": node_id(&integer),
        "value_kind": "integer", "value": "7"});
    let (package, application) =
        scalar_operand_package(vec![json!({"term": "reference", "target": first}), inline]);
    let first = scalar_fixture_child_id("parameter", "left");
    let second = scalar_fixture_child_id("parameter", "right");
    let occurrence = CheckedOccurrence {
        role: CheckedOccurrenceRole::Expression,
        ordinal: 0,
    };
    let before = package.clone();
    let entries = package
        .scalar_application_operands(&application, &occurrence)
        .expect("typed operands");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].ordinal, 0);
    assert_eq!(entries[0].range.lower, 0);
    assert_eq!(entries[0].range.upper, 1000);
    assert_eq!(entries[1].ordinal, 1);
    assert_eq!(consume_child(&entries[1]).0, 1);
    assert_eq!((entries[1].range.lower, entries[1].range.upper), (7, 7));
    assert!(matches!(
        &entries[0].child,
        CheckedScalarOperandChild::GraphChild(id) if *id == serde_json::from_value(first).expect("id")
    ));
    assert!(matches!(
        &entries[1].child,
        CheckedScalarOperandChild::InlineLiteral { application: id, occurrence: at, ordinal: 1 }
            if id == &application && at == &occurrence
    ));
    assert_eq!(
        entries,
        package
            .clone()
            .scalar_application_operands(&application, &occurrence)
            .expect("repeat")
    );
    for requests in [2, 4, 8] {
        for _ in 0..requests {
            assert_eq!(
                package.scalar_application_operands(&application, &occurrence),
                Ok(entries.clone())
            );
        }
    }
    assert_eq!(package, before);
    assert_eq!(
        consume_error(
            package
                .scalar_application_operands(
                    &application,
                    &CheckedOccurrence {
                        role: CheckedOccurrenceRole::Expression,
                        ordinal: 2,
                    },
                )
                .expect_err("no third occurrence"),
        ),
        "missing occurrence"
    );

    let second_occurrence = CheckedOccurrence {
        role: CheckedOccurrenceRole::Expression,
        ordinal: 1,
    };
    let second_entries = package
        .scalar_application_operands(&application, &second_occurrence)
        .expect("second occurrence");
    assert!(matches!(&second_entries[1].child,
        CheckedScalarOperandChild::InlineLiteral { application: id, occurrence: at, ordinal: 1 }
        if id == &application && at == &second_occurrence));
    assert_ne!(second_entries[1].child, entries[1].child);

    let (swapped, swapped_id) = scalar_operand_package(vec![
        json!({"term": "reference", "target": second}),
        json!({"term": "reference", "target": node_id("placeholder/a")}),
    ]);
    let result = swapped
        .scalar_application_operands(&swapped_id, &occurrence)
        .expect("swapped");
    assert_eq!(result.len(), 2);
    assert!(
        matches!(&result[0].child, CheckedScalarOperandChild::GraphChild(id)
        if *id == serde_json::from_value(second).expect("id"))
    );
    assert_ne!(result[0].child, result[1].child);
    let (forward, forward_id) = scalar_operand_package(vec![
        json!({"term": "reference", "target": node_id("placeholder/a")}),
        json!({"term": "reference", "target": node_id("placeholder/b")}),
    ]);
    let forward = forward
        .scalar_application_operands(&forward_id, &occurrence)
        .expect("forward");
    assert_eq!(forward[0].child, result[1].child);
    assert_eq!(forward[1].child, result[0].child);

    let graph_literal = node_id("placeholder/c");
    let (package, id) = scalar_operand_package(vec![
        json!({"term": "reference", "target": graph_literal.clone()}),
        json!({"term": "reference", "target": node_id("placeholder/a")}),
    ]);
    let graph_literal = scalar_fixture_child_id("literal", "7");
    let entries = package
        .scalar_application_operands(&id, &occurrence)
        .expect("literal child");
    assert_eq!((entries[0].range.lower, entries[0].range.upper), (7, 7));
    assert!(
        matches!(&entries[0].child, CheckedScalarOperandChild::GraphChild(child)
        if *child == serde_json::from_value(graph_literal).expect("id"))
    );

    let (package, outer) = scalar_operand_package(vec![
        json!("nested"),
        json!({"term": "literal", "type": node_id(&integer),
            "value_kind": "integer", "value": "7"}),
    ]);
    let inner = package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| node.semantic_form.as_ref() == "binary" && node.node_id != outer)
        .expect("inner application");
    let entries = package
        .scalar_application_operands(&outer, &occurrence)
        .expect("nested child");
    assert!(
        matches!(&entries[0].child, CheckedScalarOperandChild::GraphChild(id)
        if *id == inner.node_id)
    );
    assert_eq!((entries[0].range.lower, entries[0].range.upper), (0, 1000));
}

#[trace("TC-048", "FR-038-AC-161", "FR-038-AC-162")]
#[test]
fn tc_048_scalar_operands_refuse_unknown_node_nonapplication_and_missing_occurrence() {
    use filament_contract_model::{
        CheckedOccurrence, CheckedOccurrenceRole, CheckedScalarOperandError,
    };
    let integer = "scalar_type/integer".to_owned();
    let inline = json!({"term": "literal", "type": node_id(&integer),
        "value_kind": "integer", "value": "7"});
    let (package, application) = scalar_operand_package(vec![inline.clone(), inline]);
    let occurrence = CheckedOccurrence {
        role: CheckedOccurrenceRole::Expression,
        ordinal: 0,
    };
    let missing = CheckedOccurrence {
        role: CheckedOccurrenceRole::Expression,
        ordinal: 2,
    };
    let operands = package
        .scalar_application_operands(&application, &occurrence)
        .expect("two inline terms");
    assert_ne!(operands[0].child, operands[1].child);
    assert_eq!(
        package.scalar_application_operands(&application, &missing),
        Err(CheckedScalarOperandError::MissingOccurrence)
    );
    assert_eq!(
        package.scalar_application_operands(
            &serde_json::from_value(node_id(&integer)).expect("id"),
            &occurrence
        ),
        Err(CheckedScalarOperandError::NotApplication)
    );
    assert_eq!(
        package.scalar_application_operands(
            &serde_json::from_value(node_id(&"f".repeat(64))).expect("id"),
            &occurrence
        ),
        Err(CheckedScalarOperandError::UnknownNode)
    );
}

#[trace("TC-048", "FR-038-AC-159", "FR-038-AC-163")]
#[test]
fn tc_048_scalar_operand_eligibility_uses_catalogued_integer_operations() {
    use filament_contract_model::{
        CheckedOccurrence, CheckedOccurrenceRole, CheckedScalarOperandError,
    };
    let occurrence = CheckedOccurrence {
        role: CheckedOccurrenceRole::Expression,
        ordinal: 0,
    };
    let integer = "scalar_type/integer".to_owned();
    let literal = json!({"term": "literal", "type": node_id(&integer),
        "value_kind": "integer", "value": "7"});
    for (identity, operator, count) in [
        ("filament.op.integer.add", "binary", 2),
        ("filament.op.integer.sub", "binary", 2),
        ("filament.op.integer.mul", "binary", 2),
        ("filament.op.integer.negate", "unary", 1),
    ] {
        let (package, node) =
            scalar_operand_package_for(identity, operator, vec![literal.clone(); count]);
        let entries = package
            .scalar_application_operands(&node, &occurrence)
            .expect(identity);
        assert_eq!(entries.len(), count, "{identity}");
        assert!(entries.iter().enumerate().all(|(position, entry)| {
            entry.ordinal == u64::try_from(position).expect("small fixture")
                && entry.range.lower == 7
                && entry.range.upper == 7
        }));
    }
    let (package, node) = scalar_operand_package_for(
        "filament.op.integer.mod",
        "binary",
        vec![literal.clone(), literal],
    );
    assert_eq!(
        package.scalar_application_operands(&node, &occurrence),
        Err(CheckedScalarOperandError::IneligibleOperator)
    );
}

#[trace("TC-048", "FR-038-AC-162")]
#[test]
fn tc_048_scalar_operands_refuse_unbounded_and_out_of_i128_ranges() {
    use filament_contract_model::{
        CheckedOccurrence, CheckedOccurrenceRole, CheckedScalarOperandError,
    };
    let occurrence = CheckedOccurrence {
        role: CheckedOccurrenceRole::Expression,
        ordinal: 0,
    };
    let first = json!({"term": "reference", "target": node_id("placeholder/a")});
    let integer = "scalar_type/integer".to_owned();
    let inline = json!({"term": "literal", "type": node_id(&integer),
        "value_kind": "integer", "value": "7"});
    let (unbounded, node) = scalar_operand_package_with_bounds(
        "filament.op.integer.add",
        "binary",
        vec![first.clone(), inline.clone()],
        None,
    );
    assert_eq!(
        unbounded.scalar_application_operands(&node, &occurrence),
        Err(CheckedScalarOperandError::UnboundedRange)
    );

    for (lower, upper) in [
        ("0", "170141183460469231731687303715884105728"),
        ("-170141183460469231731687303715884105729", "0"),
    ] {
        let (package, node) = scalar_operand_package_with_bounds(
            "filament.op.integer.add",
            "binary",
            vec![first.clone(), inline.clone()],
            Some((lower, upper)),
        );
        assert_eq!(
            package.scalar_application_operands(&node, &occurrence),
            Err(CheckedScalarOperandError::RangeOutOfI128),
            "{lower}..={upper}"
        );
    }

    let beyond = "170141183460469231731687303715884105728";
    let large_inline = json!({"term": "literal", "type": node_id(&integer),
        "value_kind": "integer", "value": beyond});
    let (package, node) = scalar_operand_package(vec![large_inline, inline]);
    assert_eq!(
        package.scalar_application_operands(&node, &occurrence),
        Err(CheckedScalarOperandError::RangeOutOfI128)
    );

    let (package, node) = scalar_operand_package_with_literal(
        "filament.op.integer.add",
        "binary",
        vec![
            json!({"term": "reference", "target": node_id("placeholder/c")}),
            json!({"term": "literal", "type": node_id(&integer),
                "value_kind": "integer", "value": "7"}),
        ],
        None,
        beyond,
    );
    assert_eq!(
        package.scalar_application_operands(&node, &occurrence),
        Err(CheckedScalarOperandError::RangeOutOfI128)
    );

    let minimum = i128::MIN.to_string();
    let maximum = i128::MAX.to_string();
    let (package, node) = scalar_operand_package_with_bounds(
        "filament.op.integer.add",
        "binary",
        vec![
            first,
            json!({"term": "literal", "type": node_id(&integer),
            "value_kind": "integer", "value": "7"}),
        ],
        Some((&minimum, &maximum)),
    );
    let entries = package
        .scalar_application_operands(&node, &occurrence)
        .expect("i128 edges");
    assert_eq!(
        (entries[0].range.lower, entries[0].range.upper),
        (i128::MIN, i128::MAX)
    );
}

fn names(fields: &CheckedModelObjectFields) -> Vec<&str> {
    fields.fields().iter().map(|field| field.name()).collect()
}

#[trace("TC-048", "FR-038-AC-242")]
#[test]
fn selected_native_fields_keep_distinct_member_types() {
    let document = document(vec![object(
        ORDER,
        &[],
        &[
            field("string", "ix://filament/native/String"),
            field("uuid", "ix://filament/native/UUID"),
            field("timestamp", "ix://filament/native/Timestamp"),
            field("bytes", "ix://filament/native/Bytes"),
            field("json", "ix://filament/native/JsonObject"),
        ],
    )]);
    let reads = [
        Read {
            owner: ORDER,
            field: "string",
            ty: Ty::String,
        },
        Read {
            owner: ORDER,
            field: "uuid",
            ty: Ty::Uuid,
        },
        Read {
            owner: ORDER,
            field: "timestamp",
            ty: Ty::Timestamp,
        },
        Read {
            owner: ORDER,
            field: "bytes",
            ty: Ty::Bytes,
        },
        Read {
            owner: ORDER,
            field: "json",
            ty: Ty::JsonObject,
        },
    ];
    let admitted = admit(&document, &[(ORDER, OBJECT)], &reads);
    let fields = fields_of(&admitted, ORDER);
    for (name, expected, form) in [
        ("string", CheckedMemberType::String, "string"),
        ("uuid", CheckedMemberType::Uuid, "uuid"),
        ("timestamp", CheckedMemberType::Timestamp, "timestamp"),
        ("bytes", CheckedMemberType::Bytes, "bytes"),
        ("json", CheckedMemberType::JsonObject, "json_object"),
    ] {
        assert_eq!(
            fields.field(name).and_then(|field| field.member_type()),
            Some(&expected)
        );
        let scalar = admitted
            .resolved_graph()
            .nodes
            .iter()
            .find(|node| {
                node.node_tag.as_ref() == "scalar_type" && node.semantic_form.as_ref() == form
            })
            .expect("native scalar node");
        assert_eq!(scalar.node_id, scalar.semantic_type);
    }
}

// --- AC-136 -----------------------------------------------------------------------

/// A domain document declaring `balance` and `audit`, each `Int[0, 1000]`,
/// and a read of `balance` only: both fields come back, ascending by name,
/// with `i128` bounds, although no read names `audit`; an absent field is
/// `None`, not an error.
#[trace("TC-227", "FR-038-AC-136")]
#[test]
fn tc_227_the_fields_of_a_model_object_come_back_as_values() {
    let thousand = orders("Thousand");
    let document = document(vec![
        thousand_type(),
        object(
            ORDER,
            &[],
            &[field("balance", &thousand), field("audit", &thousand)],
        ),
    ]);
    let read = Read {
        owner: ORDER,
        field: "balance",
        ty: Ty::Range(0, 1000),
    };
    let package = admit(&document, &[(ORDER, OBJECT)], &[read]);
    let fields = fields_of(&package, ORDER);
    assert_eq!(names(&fields), ["balance", "audit"]);
    for field in fields.fields() {
        assert_eq!(field.member_type(), Some(&range(0, 1000)));
    }
    let audit = fields
        .field("audit")
        .expect("audit is a field no read names");
    assert_eq!(audit.name(), "audit");
    assert!(fields.field("missing").is_none());
    // Authored declaration order is retained: `zeta` is declared first.
    let document = self::document(vec![
        thousand_type(),
        object(
            ORDER,
            &[],
            &[field("zeta", &thousand), field("alpha", &thousand)],
        ),
    ]);
    let package = admit(&document, &[(ORDER, OBJECT)], &[]);
    assert_eq!(names(&fields_of(&package, ORDER)), ["zeta", "alpha"]);
}

fn thousand_type() -> Value {
    thousand()
}

// --- AC-137 and AC-141 -----------------------------------------------------------

/// The package of `document` with `Order`'s field `name` read at `ty`:
/// whether it admits, and when refused the refusal's code, cause and path.
fn read_of(
    document: &Value,
    declared: &[(&str, &str)],
    owner: &'static str,
    name: &'static str,
    ty: Ty,
) -> Result<
    (),
    (
        CheckedPackageRefusalCode,
        Option<CheckedPackageRefusalCause>,
        String,
    ),
> {
    let read = Read {
        owner,
        field: name,
        ty,
    };
    let (package, evidence, positions) = package(document, declared, &[read]);
    match read_with(&package, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(_) => Ok(()),
        CheckedPackageV2ReadResult::Refused(refusal) => {
            let at = positions.first().copied().expect("a read position");
            let result_type = format!("/semantic_graph/nodes/{at}/body/result_type");
            let path = refusal.loci[0].path.as_ref().map(ToString::to_string);
            assert_eq!(path.as_deref(), Some(result_type.as_str()), "{refusal:?}");
            Err((refusal.code, refusal.cause, result_type))
        }
        other => panic!("expected admission or a refusal, got {other:?}"),
    }
}

const INELIGIBLE: (
    CheckedPackageRefusalCode,
    Option<CheckedPackageRefusalCause>,
) = (
    CheckedPackageRefusalCode::IllTyped,
    Some(CheckedPackageRefusalCause::OperatorIneligible),
);

/// An unknown field on a selected model record retains record.project's
/// expression refusal, separate from frame name resolution.
#[trace("TC-056", "FR-040-AC-14")]
#[test]
fn tc_056_record_projection_unknown_field_remains_ineligible() {
    let thousand = orders("Thousand");
    let mut document = document(vec![
        thousand_type(),
        typed_object("Address", "record", &[], &[field("number", &thousand)]),
    ]);
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": IDENTITY, "name": "record"},
            "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
        }));
    let declared = [("Address", "record_value_type")];
    let (package, evidence, positions) = package(
        &document,
        &declared,
        &[Read {
            owner: "Address",
            field: "ghost",
            ty: Ty::Range(0, 1000),
        }],
    );
    match read_with(&package, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Refused(refusal) => assert_eq!(
            (
                refusal.code,
                refusal.cause,
                refusal.loci[0].path.as_ref().map(|path| path.as_str())
            ),
            (
                CheckedPackageRefusalCode::IllTyped,
                Some(CheckedPackageRefusalCause::OperatorIneligible),
                Some(
                    format!(
                        "/semantic_graph/nodes/{}/body/operation/member/name",
                        positions[0]
                    )
                    .as_str()
                )
            )
        ),
        other => panic!("an unknown record projection must be ineligible: {other:?}"),
    }
}

/// Trace: FR-068-AC-2, FR-068-AC-4, FSpec FR-322-AC-63, FR-322-AC-65
#[trace("TC-463")]
#[test]
fn selected_record_address_street_has_profiled_text_and_account_keeps_record_type() {
    let mut code = value_type("Code", "string", None);
    code["constraints"] = json!([
        {"keyword":"minLength", "operands":{"value":0}},
        {"keyword":"maxLength", "operands":{"value":64}},
        {"keyword":"format", "operands":{"name":"text-profile:nfc"}}
    ]);
    let mut document = document(vec![
        code,
        typed_object(
            "Address",
            "record",
            &[],
            &[field("street", &orders("Code"))],
        ),
        object("Account", &[], &[field("address", &orders("Address"))]),
    ]);
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind":{"module":IDENTITY,"name":"record"},
            "construct":{"meaning":"filament.meaning.model.record-value-type/v1"}
        }));
    let address = declaration_key("Address", "record_value_type");
    let reads = [Read {
        owner: "Address",
        field: "street",
        ty: Ty::TextBounds(0, 64, "nfc".into()),
    }];
    let admitted = admit(
        &document,
        &[("Address", "record_value_type"), ("Account", OBJECT)],
        &reads,
    );
    let fields = fields_of(&admitted, "Account");
    assert_eq!(
        fields
            .field("address")
            .and_then(|field| field.member_type()),
        Some(&CheckedMemberType::Record(
            serde_json::from_value(node_id(&address)).expect("id")
        ))
    );
    let (unknown, evidence, positions) = package(
        &document,
        &[("Address", "record_value_type")],
        &[Read {
            owner: "Address",
            field: "missing",
            ty: Ty::TextBounds(0, 64, "nfc".into()),
        }],
    );
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with(&unknown, &evidence, CheckedPackageReadLimits::bounded())
    else {
        panic!("unknown record field must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(
            format!(
                "/semantic_graph/nodes/{}/body/operation/member/name",
                positions[0]
            )
            .as_str()
        )
    );
}

/// Trace: FR-068-AC-2, FSpec FR-322-AC-72
#[trace("TC-463")]
#[test]
fn selected_process_field_n_resolves_through_the_model_member_step() {
    let mut document = document(vec![process(
        "Flow",
        &[],
        &[field("n", "ix://filament/native/Integer")],
    )]);
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind":{"module":IDENTITY,"name":"process"},
            "construct":{"meaning":"filament.meaning.model.process/v1"}
        }));
    let (wire, evidence, positions) = package(
        &document,
        &[("Flow", "process")],
        &[Read {
            owner: "Flow",
            field: "n",
            ty: Ty::Integer,
        }],
    );
    let CheckedPackageV2ReadResult::Admitted(admitted) =
        read_with(&wire, &evidence, CheckedPackageReadLimits::bounded())
    else {
        panic!("Flow.n projection must admit");
    };
    assert_eq!(
        admitted.resolved_graph().nodes[positions[0]]
            .semantic_form
            .as_ref(),
        "query"
    );
}

/// Trace: FR-068-AC-2, FSpec FR-322-AC-72
#[trace("TC-463")]
#[test]
fn selected_subprocess_inherits_only_process_members() {
    let mut document = document(vec![
        process("Flow", &[], &[field("n", "ix://filament/native/Integer")]),
        process("SubFlow", &["Flow"], &[]),
    ]);
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind":{"module":IDENTITY,"name":"process"},
            "construct":{"meaning":"filament.meaning.model.process/v1"}
        }));
    let reads = [Read {
        owner: "SubFlow",
        field: "n",
        ty: Ty::Integer,
    }];
    admit(
        &document,
        &[("Flow", "process"), ("SubFlow", "process")],
        &reads,
    );
    document["types"][0]["kind"]["name"] = json!("entity");
    let (wire, evidence, _) = package(&document, &[("SubFlow", "process")], &[]);
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with(&wire, &evidence, CheckedPackageReadLimits::bounded())
    else {
        panic!("process inheriting an object type must refuse at selected intake");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
}

/// Trace: FR-068-AC-4, FSpec FR-322-AC-65
#[trace("TC-463")]
#[test]
fn selected_record_field_refuses_each_non_value_object_meaning_at_intake() {
    for (kind, meaning) in [
        ("event", "filament.meaning.model.event-type/v1"),
        ("process", "filament.meaning.model.process/v1"),
        ("machine", "filament.meaning.model.state-machine/v1"),
        (
            "persistence",
            "filament.meaning.model.persistence-interface/v1",
        ),
        ("namespace", "filament.meaning.model.namespace/v1"),
    ] {
        let mut other = match kind {
            "process" => process("Other", &[], &[]),
            "event" => typed_object(
                "Other",
                kind,
                &[],
                &[field("at", "ix://filament/native/Timestamp")],
            ),
            _ => typed_object("Other", kind, &[], &[]),
        };
        match kind {
            "event" => other["occurrenceField"] = json!(format!("{}/at", orders("Other"))),
            "machine" => {
                other["operations"] = json!([{"identity":format!("{}/toggle", orders("Other")),
                    "name":"toggle", "params":[]}]);
                other["states"] = json!([{"identity":format!("{}/open", orders("Other")),
                    "name":"open"}]);
                other["transitions"] = json!([{
                    "identity":format!("{}/transition", orders("Other")),
                    "from":format!("{}/open", orders("Other")),
                    "to":format!("{}/open", orders("Other")),
                    "trigger":format!("{}/toggle", orders("Other")), "emits":[]
                }]);
            }
            "persistence" => {
                other["operations"] = json!([{"identity":format!("{}/save", orders("Other")),
                    "name":"save", "params":[]}]);
                other["persists"] = json!([orders("Account")]);
            }
            "namespace" => {
                other.as_object_mut().expect("namespace").remove("fields");
                other
                    .as_object_mut()
                    .expect("namespace")
                    .remove("operations");
                other["members"] = json!([orders("Account")]);
                other["vocabulary"] = json!([{"term":"Account", "doc":"Account"}]);
            }
            _ => {}
        }
        let mut account = object("Account", &[], &[field("id", "ix://filament/native/UUID")]);
        account["identityFields"] = json!([format!("{}/id", orders("Account"))]);
        let mut document = document(vec![
            typed_object(
                "Address",
                "record",
                &[],
                &[field("street", &orders("Other"))],
            ),
            other,
            account,
        ]);
        document["constructs"]
            .as_array_mut()
            .expect("constructs")
            .extend([
                json!({"kind":{"module":IDENTITY,"name":"record"},
                "construct":{"meaning":"filament.meaning.model.record-value-type/v1"}}),
                json!({"kind":{"module":IDENTITY,"name":kind},"construct":{"meaning":meaning}}),
            ]);
        let (wire, evidence, _) = package(&document, &[("Address", "record_value_type")], &[]);
        let CheckedPackageV2ReadResult::Refused(refusal) =
            read_with(&wire, &evidence, CheckedPackageReadLimits::bounded())
        else {
            panic!("record field of {kind} must refuse at selected intake");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::InvalidModelBinding,
            "{kind}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MalformedDeclaration),
            "{kind}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(root_owner(&wire, IDENTITY).as_str()),
            "{kind}"
        );
    }
}

/// Trace: FR-068-AC-4, FSpec FR-322-AC-65
#[trace("TC-463")]
#[test]
fn selected_record_node_cannot_be_an_object_reference_target() {
    let mut document = document(vec![typed_object("Address", "record", &[], &[])]);
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind":{"module":IDENTITY,"name":"record"},
            "construct":{"meaning":"filament.meaning.model.record-value-type/v1"}
        }));
    let (mut wire, evidence, _) = package(&document, &[("Address", "record_value_type")], &[]);
    let target = declaration_key("Address", "record_value_type");
    let mut nodes = BTreeMap::new();
    type_nodes(&Ty::Reference(target), &mut nodes);
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend(nodes.into_values());
    rebuild_source_map(&mut wire);
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with(&wire, &evidence, CheckedPackageReadLimits::bounded())
    else {
        panic!("Reference<Address> must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidDerivedShape)
    );
}

/// A chain with an inherited field, a field redefined by a subtype with a
/// narrower range, a most-derived redefiner two owners deep and an own field:
/// each exposed name comes back once, with the most-derived redefiner's type
/// and no hidden field; a read keyed from the returned type admits and the
/// same read keyed from the hidden base field's type refuses.
#[trace("TC-227", "FR-038-AC-137")]
#[test]
fn tc_227_the_effective_set_is_the_one_admission_resolves() {
    let (hundred, ten) = (orders("Hundred"), orders("Ten"));
    let thousand = orders("Thousand");
    let document = document(vec![
        thousand_type(),
        value_type("Hundred", "integer", Some(("0", "100"))),
        value_type("Ten", "integer", Some(("0", "10"))),
        object(
            "Base",
            &[],
            &[field("limit", &thousand), field("inherited", &thousand)],
        ),
        object(
            "Mid",
            &["Base"],
            &[field("limit", &hundred).redefining(&format!("{}/limit", orders("Base")))],
        ),
        object(
            ORDER,
            &["Mid"],
            &[
                field("limit", &ten).redefining(&format!("{}/limit", orders("Mid"))),
                field("own", &thousand),
            ],
        ),
    ]);
    let declared = [(ORDER, OBJECT), ("Base", OBJECT), ("Mid", OBJECT)];
    let package = admit(&document, &declared, &[]);
    let fields = fields_of(&package, ORDER);
    assert_eq!(names(&fields), ["limit", "inherited", "own"]);
    assert_eq!(
        fields.field("limit").and_then(|f| f.member_type()),
        Some(&range(0, 10))
    );
    assert_eq!(
        fields.field("limit").expect("limit").declaring_node_id(),
        &declaration_id(ORDER)
    );
    assert_eq!(
        fields
            .field("inherited")
            .expect("inherited")
            .declaring_node_id(),
        &declaration_id("Base")
    );
    assert_eq!(
        fields.field("inherited").and_then(|f| f.member_type()),
        Some(&range(0, 1000))
    );
    for field in fields.fields() {
        let name = match field.name() {
            "inherited" => "inherited",
            "limit" => "limit",
            _ => "own",
        };
        let returned = ty_of(field.member_type().expect("a typed field"));
        assert_eq!(
            read_of(&document, &declared, ORDER, name, returned),
            Ok(()),
            "a read of {name} keyed from the returned type admits"
        );
    }
    // The hidden base field's type is not the field's type.
    for hidden in [Ty::Range(0, 1000), Ty::Range(0, 100)] {
        let refused = read_of(&document, &declared, ORDER, "limit", hidden)
            .expect_err("a read keyed from a hidden field's type refuses");
        assert_eq!((refused.0, refused.1), INELIGIBLE);
    }
    // The less derived owners expose their own redefinition.
    assert_eq!(
        fields_of(&package, "Mid")
            .field("limit")
            .and_then(|f| f.member_type()),
        Some(&range(0, 100))
    );
    assert_eq!(
        fields_of(&package, "Base")
            .field("limit")
            .and_then(|f| f.member_type()),
        Some(&range(0, 1000))
    );
}

// --- AC-138 and AC-141 -----------------------------------------------------------

const MAX: &str = "170141183460469231731687303715884105727";
const MIN: &str = "-170141183460469231731687303715884105728";
const PAST_MAX: &str = "170141183460469231731687303715884105728";
const PAST_MIN: &str = "-170141183460469231731687303715884105729";

/// The document of AC-138: a field of every member kind the tables derive and
/// of every kind they do not.
fn every_kind() -> Value {
    let thousand = orders("Thousand");
    let many = |ordered, unique| (0, None, ordered, unique);
    document(vec![
        thousand_type(),
        value_type("Zero", "integer", Some(("0", "0"))),
        value_type("Signed", "integer", Some(("-5", "5"))),
        value_type("Wide", "integer", Some((MIN, MAX))),
        // 2^53 + 1: a bound an `f64` cannot hold.
        value_type("Odd", "integer", Some(("0", "9007199254740993"))),
        value_type("PastMax", "integer", Some(("0", PAST_MAX))),
        value_type("PastMin", "integer", Some((PAST_MIN, "0"))),
        value_type("Label", "text", None),
        typed_object("Pump", "interface", &[], &[]),
        typed_object("Alarm", "event", &[], &[]),
        object("Other", &[], &[]),
        object(
            ORDER,
            &[],
            &[
                field("flag", &format!("{NATIVE}Boolean")),
                field("number", &format!("{NATIVE}Integer")),
                field("zero", &orders("Zero")),
                field("signed", &orders("Signed")),
                field("wide", &orders("Wide")),
                field("odd", &orders("Odd")),
                field("link", &orders("Other")),
                field("maybe", &thousand).optional(),
                field("set", &thousand).many(many(false, true)),
                field("bag", &thousand).many(many(false, false)),
                field("sequence", &thousand).many(many(true, false)),
                field("ordered", &thousand).many(many(true, true)),
                field("window", &thousand).many((1, Some(4), false, true)),
                field("maybe_set", &thousand)
                    .optional()
                    .many(many(false, true)),
                field("text", &format!("{NATIVE}Text")),
                field("rational", &format!("{NATIVE}Rational")),
                field("decimal", &format!("{NATIVE}Decimal")),
                field("float", &format!("{NATIVE}Float32")),
                field("pump", &orders("Pump")),
                field("alarm", &orders("Alarm")),
                field("label", &orders("Label")),
                field("past_max", &orders("PastMax")),
                field("past_min", &orders("PastMin")),
                field("at_least_one", &thousand).many((1, None, false, true)),
            ],
        ),
    ])
}

/// What AC-138 says each field returns.
fn expected_kinds() -> Vec<(&'static str, Option<Ty>)> {
    let thousand = || Ty::Range(0, 1000);
    let collection = |kind, bounds| Some(Ty::Collection(kind, Box::new(thousand()), bounds));
    let other = declaration_key("Other", OBJECT);
    vec![
        ("flag", Some(Ty::Boolean)),
        ("number", Some(Ty::Integer)),
        ("zero", Some(Ty::Range(0, 0))),
        ("signed", Some(Ty::Range(-5, 5))),
        ("wide", Some(Ty::Range(i128::MIN, i128::MAX))),
        ("odd", Some(Ty::Range(0, 9_007_199_254_740_993))),
        ("link", Some(Ty::Reference(other))),
        ("maybe", Some(Ty::Option(Box::new(thousand())))),
        ("set", collection(Kind::Set, None)),
        ("bag", collection(Kind::Bag, None)),
        ("sequence", collection(Kind::Sequence, None)),
        ("ordered", collection(Kind::OrderedSet, None)),
        ("window", collection(Kind::Set, Some((1, 4)))),
        (
            "maybe_set",
            Some(Ty::Option(Box::new(
                collection(Kind::Set, None).expect("a collection"),
            ))),
        ),
        ("text", None),
        ("rational", None),
        ("decimal", None),
        ("float", Some(Ty::Float32)),
        ("pump", None),
        ("alarm", None),
        ("label", None),
        ("past_max", None),
        ("past_min", None),
        ("at_least_one", None),
    ]
}

fn kinds_package() -> CheckedPackageV2 {
    admit(
        &every_kind(),
        &[(ORDER, OBJECT), ("Other", OBJECT), ("Pump", INTERFACE)],
        &[],
    )
}

/// Each member kind returns the exact value the tables derive, the `i128`
/// extremes without loss and one past each as `None`, and a field with no type
/// is present beside the others and never refuses the call.
#[trace("TC-227", "FR-038-AC-138")]
#[test]
fn tc_227_every_member_kind_returns_its_derived_type_or_none() {
    let package = kinds_package();
    let fields = fields_of(&package, ORDER);
    let expected = expected_kinds();
    assert_eq!(fields.fields().len(), expected.len());
    for ((name, ty), field) in expected.iter().zip(fields.fields()) {
        assert_eq!(field.name(), *name);
        assert_eq!(
            field.member_type().map(ty_of),
            *ty,
            "the member type of {name}"
        );
    }
    // The extremes are values, not floats or 64-bit integers.
    assert_eq!(
        fields.field("wide").and_then(|f| f.member_type()),
        Some(&range(i128::MIN, i128::MAX))
    );
    assert!(matches!(
        fields.field("link").and_then(|f| f.member_type()),
        Some(CheckedMemberType::Reference(target)) if *target == declaration_id("Other")
    ));
}

/// The perturbation of AC-141: a type that stays well formed and is not the
/// field's.
fn perturbed(ty: &Ty, other: &str) -> Ty {
    match ty {
        Ty::Boolean => Ty::Integer,
        Ty::Integer => Ty::Boolean,
        Ty::Float32
        | Ty::Float64
        | Ty::String
        | Ty::Uuid
        | Ty::Timestamp
        | Ty::Bytes
        | Ty::JsonObject
        | Ty::Clock
        | Ty::ClockReference => Ty::Boolean,
        Ty::Range(lower, upper) if upper > lower => Ty::Range(*lower, upper - 1),
        Ty::Range(lower, upper) if *lower < i128::MAX => Ty::Range(*lower, upper + 1),
        Ty::Range(lower, upper) => Ty::Range(lower - 1, *upper),
        Ty::RationalRange(..) => Ty::Boolean,
        Ty::TextBounds(lower, upper, profile) if upper > lower => {
            Ty::TextBounds(*lower, upper - 1, profile.clone())
        }
        Ty::TextBounds(lower, upper, profile) if *upper < u64::MAX => {
            Ty::TextBounds(*lower, upper + 1, profile.clone())
        }
        Ty::TextBounds(lower, upper, profile) => Ty::TextBounds(lower - 1, *upper, profile.clone()),
        Ty::Reference(_) => Ty::Reference(other.to_owned()),
        Ty::Record(_) => Ty::Record(other.to_owned()),
        Ty::Tuple(_) => Ty::Tuple(other.to_owned()),
        Ty::Variant(_) => Ty::Variant(other.to_owned()),
        Ty::Quantity(_) => Ty::Quantity(other.to_owned()),
        Ty::CarriedRational(..) => Ty::Boolean,
        Ty::Option(element) => Ty::Option(Box::new(perturbed(element, other))),
        Ty::Collection(kind, element, Some((lower, upper))) => {
            let bounds = if upper > lower {
                (*lower, upper - 1)
            } else if *lower < u64::MAX {
                (*lower, upper + 1)
            } else {
                (lower - 1, *upper)
            };
            Ty::Collection(*kind, element.clone(), Some(bounds))
        }
        Ty::Collection(kind, element, None) => {
            Ty::Collection(*kind, Box::new(perturbed(element, other)), None)
        }
    }
}

/// For each field with a derived type, a read keyed by the key recomputed here
/// from the returned type admits, and the same read keyed from the perturbed
/// type refuses `ill_typed`/`operator-ineligible` at the read: the accessor
/// reports the type admission compares.
#[trace("TC-227", "FR-038-AC-141")]
#[test]
fn tc_227_the_returned_type_is_the_type_admission_compares() {
    let package = kinds_package();
    let fields = fields_of(&package, ORDER);
    let document = every_kind();
    let declared = [(ORDER, OBJECT), ("Other", OBJECT), ("Pump", INTERFACE)];
    let other = declaration_key(ORDER, OBJECT);
    let mut checked = 0;
    for (name, _) in expected_kinds() {
        let Some(returned) = fields
            .field(name)
            .and_then(|field| field.member_type())
            .map(ty_of)
        else {
            continue;
        };
        let name = expected_kinds()
            .iter()
            .map(|(candidate, _)| *candidate)
            .find(|candidate| *candidate == name)
            .expect("a declared field");
        assert_eq!(
            read_of(&document, &declared, ORDER, name, returned.clone()),
            Ok(()),
            "a read of {name} keyed from {returned:?}"
        );
        let perturbed = perturbed(&returned, &other);
        assert_ne!(perturbed, returned);
        let refused = read_of(&document, &declared, ORDER, name, perturbed.clone())
            .expect_err("a read keyed from the perturbed type refuses");
        assert_eq!((refused.0, refused.1), INELIGIBLE, "{name}: {perturbed:?}");
        checked += 1;
    }
    assert_eq!(checked, 15, "every field with a derived type was exercised");
}

// --- AC-139 ----------------------------------------------------------------------

/// The package of AC-139: `Order` and `Holder` (an object type with an
/// unread declaration node), a systems interface, and the scalar node a read
/// would name.
fn refusal_document() -> Value {
    let thousand = orders("Thousand");
    document(vec![
        thousand_type(),
        typed_object("Pump", "interface", &[], &[]),
        object(ORDER, &[], &[field("balance", &thousand)]),
    ])
}

/// `UnknownNode` and `NotModelObjectType` are two errors: an id no node has,
/// a scalar node and a systems interface's declaration node each name what is
/// wrong, and the call is `Ok` for an absent field name. An unselected model
/// owner is checked separately at admission.
#[trace("TC-227", "FR-038-AC-139", "FR-038-AC-155")]
#[test]
fn tc_227_the_accessor_tells_an_unknown_node_from_a_node_that_is_no_object_type() {
    let read = Read {
        owner: ORDER,
        field: "balance",
        ty: Ty::Range(0, 1000),
    };
    let package = admit(
        &refusal_document(),
        &[(ORDER, OBJECT), ("Pump", INTERFACE)],
        &[read],
    );
    let id = |path: &str| -> CheckedNodeId { structural_fixture_id(&node_id(path)) };
    assert_eq!(
        package.model_object_fields(&id("placeholder/9")),
        Err(CheckedModelFieldsError::UnknownNode)
    );
    // The scalar node of the read's type.
    let mut scalar = BTreeMap::new();
    let integer = type_nodes(&Ty::Integer, &mut scalar);
    let thousand = type_nodes(&Ty::Range(0, 1000), &mut scalar);
    for key in [&integer, &thousand] {
        let structural = id(key);
        let wire = package
            .resolved_graph()
            .nodes
            .iter()
            .enumerate()
            .find(|(position, _)| package.structural_key_at(*position) == Some(&structural))
            .map(|(_, node)| &node.node_id)
            .expect("authored type node");
        assert_eq!(
            package.model_object_fields(wire),
            Err(CheckedModelFieldsError::NotModelObjectType),
            "a type node is no model object"
        );
    }
    assert_eq!(
        package.model_object_fields(&id(&declaration_key("Pump", INTERFACE))),
        Err(CheckedModelFieldsError::NotModelObjectType),
        "a systems interface is no object type"
    );
    let fields = fields_of(&package, ORDER);
    assert!(fields.field("absent").is_none());
    assert_eq!(names(&fields), ["balance"]);
}

/// A model declaration's closed body is authenticated before the accessor is
/// available; an unselected model owner still refuses during owner joining.
#[trace("TC-227", "FR-038-AC-139", "FR-038-AC-150")]
#[test]
fn tc_227_a_changed_model_declaration_refuses_before_field_access() {
    let declared = [(ORDER, OBJECT), ("Pump", INTERFACE)];
    let (package, evidence, _) = package(&refusal_document(), &declared, &[]);
    let order = declaration_key(ORDER, OBJECT);
    let admitted = |package: &Value| match read_with(
        package,
        &evidence,
        CheckedPackageReadLimits::bounded(),
    ) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("expected admission, got {other:?}"),
    };
    let intact = admitted(&package);
    assert!(intact.model_object_fields(&declaration_id(ORDER)).is_ok());
    // The same package, with the declaration node's body not empty.
    let mut tampered = package.clone();
    for node in tampered["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
    {
        if node["node_id"] == node_id(&order) {
            node["body"] = json!({"term": "aggregate", "members": [
                reference(&declaration_key("Pump", INTERFACE)),
            ]});
            node["dependencies"] = json!([node_id(&declaration_key("Pump", INTERFACE))]);
        }
    }
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with(&tampered, &evidence, CheckedPackageReadLimits::bounded())
    else {
        panic!("a changed model declaration must refuse admission");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidDerivedShape)
    );
    let order_position = tampered["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == node_id(&order))
        .expect("Order declaration");
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{order_position}/node_id").as_str())
    );
    assert_eq!(refusal.locus.as_ref(), Some(&declaration_id(ORDER)));
    // A node keyed as no selected declaration.
    let mut unselected = package;
    let stranger = "model:model:object_type:ix://acme/other/Stranger";
    let mut stranger_node = wire_node(stranger, "model", OBJECT, stranger, &[], empty());
    let stranger_id = structural_id(
        "acme/other",
        vec![
            json!("model"),
            json!(OBJECT),
            json!("ix://acme/other/Stranger"),
        ],
        0,
    );
    stranger_node["node_id"] = stranger_id.clone();
    stranger_node["semantic_type"] = stranger_id;
    stranger_node["owner"] = json!({
        "kind": "model", "identity": "acme/other", "node": orders("Stranger"),
    });
    unselected["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(stranger_node);
    rebuild_source_map(&mut unselected);
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with(&unselected, &evidence, CheckedPackageReadLimits::bounded())
    else {
        panic!("an unselected model owner must refuse admission");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingDeclaration);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MissingSelection)
    );
}

/// An object type whose document gives two unhidden effective fields of one
/// name admits when no read names it and returns the error naming the name,
/// for the whole call although the object also declares a valid field; the
/// same document with a read of the name is refused at admission.
#[trace("TC-227", "FR-038-AC-139")]
#[test]
fn tc_227_an_ambiguous_name_refuses_the_call_not_the_admission() {
    let thousand = orders("Thousand");
    let document = document(vec![
        thousand_type(),
        object("Left", &[], &[field("x", &thousand)]),
        object(
            ORDER,
            &["Left"],
            &[field("x", &thousand), field("y", &thousand)],
        ),
    ]);
    let declared = [(ORDER, OBJECT), ("Left", OBJECT)];
    let package = admit(&document, &declared, &[]);
    assert_eq!(
        package.model_object_fields(&declaration_id(ORDER)),
        Err(CheckedModelFieldsError::AmbiguousField("x".into()))
    );
    // The supertype alone is not ambiguous.
    assert_eq!(names(&fields_of(&package, "Left")), ["x"]);
    // Package B: the same document with a read of `x` is refused.
    let read = Read {
        owner: ORDER,
        field: "x",
        ty: Ty::Range(0, 1000),
    };
    let (package_b, evidence, _) = self::package(&document, &declared, &[read]);
    match read_with(&package_b, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Refused(refusal) => {
            assert_eq!(
                refusal.code,
                CheckedPackageRefusalCode::AmbiguousDeclaration
            );
            assert_eq!(
                refusal.cause,
                Some(CheckedPackageRefusalCause::AmbiguousName)
            );
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

// --- AC-142 ----------------------------------------------------------------------

/// The accessor takes `&self` and one node id and no evidence; the three
/// enums match exhaustively with no wildcard arm from outside the crate,
/// which compiles only while they are closed.
#[trace("TC-227", "FR-038-AC-142")]
#[test]
fn tc_227_the_public_shape_is_closed_and_takes_one_node_id() {
    let accessor: fn(
        &CheckedPackageV2,
        &CheckedNodeId,
    ) -> Result<CheckedModelObjectFields, CheckedModelFieldsError> =
        CheckedPackageV2::model_object_fields;
    let _ = accessor;
    fn member(ty: &CheckedMemberType) -> u8 {
        match ty {
            CheckedMemberType::Boolean => 0,
            CheckedMemberType::Integer => 1,
            CheckedMemberType::Float32 => 15,
            CheckedMemberType::Float64 => 16,
            CheckedMemberType::String => 8,
            CheckedMemberType::Uuid => 9,
            CheckedMemberType::Timestamp => 10,
            CheckedMemberType::Bytes => 17,
            CheckedMemberType::JsonObject => 18,
            CheckedMemberType::Clock => 12,
            CheckedMemberType::ClockReference => 21,
            CheckedMemberType::IntRange { .. } => 2,
            CheckedMemberType::RationalRange { .. } => 19,
            CheckedMemberType::DecimalRange { .. } => 22,
            CheckedMemberType::TextBounds { .. } => 13,
            CheckedMemberType::Reference(_) => 3,
            CheckedMemberType::Record(_) => 6,
            CheckedMemberType::Tuple(_) => 14,
            CheckedMemberType::Variant(_) => 7,
            CheckedMemberType::Quantity(_) => 11,
            CheckedMemberType::CarriedRational { .. } => 20,
            CheckedMemberType::Option(_) => 4,
            CheckedMemberType::Collection { .. } => 5,
        }
    }
    fn collection(kind: CheckedCollectionKind) -> u8 {
        match kind {
            CheckedCollectionKind::Set => 0,
            CheckedCollectionKind::Bag => 1,
            CheckedCollectionKind::Sequence => 2,
            CheckedCollectionKind::OrderedSet => 3,
        }
    }
    fn error(error: &CheckedModelFieldsError) -> u8 {
        match error {
            CheckedModelFieldsError::UnknownNode => 0,
            CheckedModelFieldsError::NotModelObjectType => 1,
            CheckedModelFieldsError::AmbiguousField(_) => 2,
            CheckedModelFieldsError::MissingDeclaringNode { .. } => 3,
            CheckedModelFieldsError::AmbiguousDeclaringNode { .. } => 4,
        }
    }
    assert_eq!(member(&CheckedMemberType::Boolean), 0);
    assert_eq!(member(&CheckedMemberType::Float32), 15);
    assert_eq!(member(&CheckedMemberType::Float64), 16);
    assert_eq!(member(&CheckedMemberType::Bytes), 17);
    assert_eq!(member(&CheckedMemberType::JsonObject), 18);
    assert_eq!(collection(CheckedCollectionKind::OrderedSet), 3);
    assert_eq!(error(&CheckedModelFieldsError::UnknownNode), 0);
}

// --- AC-143 ----------------------------------------------------------------------

/// Two calls, a clone and two admissions of one package under different byte
/// limits agree, and the retained tables take no part in the package's
/// equality; a chain of 200 object types and 100 redefinitions of one field
/// is read without panic or stack overflow.
#[trace("TC-227", "FR-038-AC-143", "FR-038-AC-373")]
#[test]
fn tc_227_the_accessor_is_pure_and_total() {
    let thousand = orders("Thousand");
    let document = document(vec![
        thousand_type(),
        object(ORDER, &[], &[field("balance", &thousand)]),
    ]);
    let (package, evidence, _) = package(&document, &[(ORDER, OBJECT)], &[]);
    let admit_under = |bytes: u64| {
        let mut limits = CheckedPackageReadLimits::bounded();
        limits.bytes = bytes;
        match read_with(&package, &evidence, limits) {
            CheckedPackageV2ReadResult::Admitted(package) => *package,
            other => panic!("expected admission under {bytes} bytes, got {other:?}"),
        }
    };
    let roomy = CheckedPackageReadLimits::bounded().bytes;
    let (a, b) = (admit_under(roomy), admit_under(roomy / 2));
    assert_eq!(a, b, "packages admitted from one set of bytes are equal");
    let first = fields_of(&a, ORDER);
    assert_eq!(first, fields_of(&a, ORDER), "two calls agree");
    assert_eq!(first, fields_of(&a.clone(), ORDER), "a clone agrees");
    assert_eq!(
        first,
        fields_of(&b, ORDER),
        "a package read under other limits agrees"
    );

    // 200 types: `R1` declares `f`, `R2` to `R101` redefine their predecessor's
    // (100 redefinitions), `R102` to `R200` each declare a field of their own.
    let names: Vec<String> = (1..=200).map(|k| format!("R{k}")).collect();
    let own: Vec<String> = (102..=200).map(|k| format!("g{k}")).collect();
    let types: Vec<Value> = std::iter::once(thousand_type())
        .chain((1..=200).map(|k| {
            let supertypes: Vec<&str> = if k == 1 {
                vec![]
            } else {
                vec![names[k - 2].as_str()]
            };
            let declared = if k <= 101 {
                let mut declared = field("f", &thousand);
                if k > 1 {
                    declared = declared.redefining(&format!("{}/f", orders(&names[k - 2])));
                }
                declared
            } else {
                field(leak(&own[k - 102]), &thousand)
            };
            object(&names[k - 1], &supertypes, &[declared])
        }))
        .collect();
    let declarations: Vec<_> = names.iter().map(|name| (name.as_str(), OBJECT)).collect();
    let deep = admit(&document_of(types), &declarations, &[]);
    let fields = deep
        .model_object_fields(&declaration_id("R200"))
        .expect("the chain's fields");
    assert_eq!(fields.fields().len(), 100);
    assert_eq!(
        fields.field("f").and_then(|f| f.member_type()),
        Some(&range(0, 1000))
    );
}

fn document_of(types: Vec<Value>) -> Value {
    document(types)
}

/// A field name the document builder keeps for the program's life.
fn leak(text: &str) -> &'static str {
    Box::leak(text.to_owned().into_boxed_str())
}

// --- AC-144 ----------------------------------------------------------------------

fn chain(count: usize) -> Value {
    let thousand = orders("Thousand");
    let names: Vec<String> = (1..=count).map(|k| format!("C{k}")).collect();
    let fields: Vec<String> = (1..=count).map(|k| format!("f{k}")).collect();
    let types: Vec<Value> = std::iter::once(thousand_type())
        .chain((1..=count).map(|k| {
            let supertypes: Vec<&str> = if k == 1 {
                vec![]
            } else {
                vec![names[k - 2].as_str()]
            };
            object(
                &names[k - 1],
                &supertypes,
                &[field(leak(&fields[k - 1]), &thousand)],
            )
        }))
        .collect();
    document(types)
}

fn last(count: usize) -> String {
    format!("C{count}")
}

fn chain_package(count: usize) -> (Value, CheckedPackageEvidence) {
    let declared = last(count);
    let (package, evidence, _) = package(&chain(count), &[(declared.as_str(), OBJECT)], &[]);
    (package, evidence)
}

fn admits_under(package: &Value, evidence: &CheckedPackageEvidence, work: u64) -> bool {
    let mut limits = CheckedPackageReadLimits::bounded();
    limits.work = work;
    match read_with(package, evidence, limits) {
        CheckedPackageV2ReadResult::Admitted(_) => true,
        CheckedPackageV2ReadResult::Incomplete(incomplete) => {
            assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
            false
        }
        other => panic!("expected admission or `incomplete`, got {other:?}"),
    }
}

/// The smallest `work` limit under which `package` admits.
fn smallest_admitting_work(package: &Value, evidence: &CheckedPackageEvidence) -> u64 {
    let (mut low, mut high) = (0, CheckedPackageReadLimits::bounded().work);
    assert!(admits_under(package, evidence, high));
    while low < high {
        let middle = low + (high - low) / 2;
        if admits_under(package, evidence, middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}

/// The last table charge precedes the graph stage. The selected-owner charge
/// follows graph validation, so one below the whole-read minimum stops there.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_a_chain_admits_at_its_smallest_limit_and_is_incomplete_one_below() {
    for count in [4, 8] {
        let (package, evidence) = chain_package(count);
        let smallest = smallest_admitting_work(&package, &evidence);
        assert!(smallest > 0);
        assert!(admits_under(&package, &evidence, smallest));
        let mut limits = CheckedPackageReadLimits::bounded();
        limits.work = smallest - 1;
        match read_with(&package, &evidence, limits) {
            CheckedPackageV2ReadResult::Incomplete(incomplete) => {
                assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
                assert_eq!(
                    incomplete.path.as_ref().map(ToString::to_string).as_deref(),
                    Some(root_owner(&package, IDENTITY).as_str()),
                    "count={count}, smallest={smallest}, refusal={incomplete:?}"
                );
            }
            other => panic!("expected one-below incomplete, got {other:?}"),
        }
    }
}

/// Under `CheckedPackageReadLimits::bounded()` a chain of 1000 types admits
/// and a chain of 1500 is `incomplete` at the selection's row: the owner
/// decision's numbers.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_the_long_chains_are_decided_by_the_bounded_work_limit() {
    let bounded = CheckedPackageReadLimits::bounded().work;
    assert_eq!(bounded, 1_000_000);
    let (package, evidence) = chain_package(1000);
    assert!(admits_under(&package, &evidence, bounded));
    let (package, evidence) = chain_package(1500);
    assert!(!admits_under(&package, &evidence, bounded));
    match read_with(&package, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Incomplete(incomplete) => {
            assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
            assert_eq!(
                incomplete.path.as_ref().map(ToString::to_string).as_deref(),
                Some(root_owner(&package, IDENTITY).as_str())
            );
        }
        other => panic!("expected table-charge incomplete, got {other:?}"),
    }
}

/// The package of a chain of 8 types with a duplicate node id: a graph-stage
/// `invalid_semantic_graph` refusal.
fn duplicate_chain_package() -> (Value, Value, CheckedPackageEvidence, usize) {
    let read = || Read {
        owner: "C8",
        field: "f8",
        ty: Ty::Range(0, 1000),
    };
    let declared = [("C8", OBJECT)];
    let (valid, _, _) = package(&chain(8), &declared, &[read()]);
    let (mut duplicate, evidence, positions) = package(&chain(8), &declared, &[read()]);
    let at = positions.first().copied().expect("the read");
    let package_name = duplicate["name"].clone();
    let copied = duplicate["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .take(at)
        .find(|node| node["node_id"]["package"] == package_name && node.get("owner").is_none())
        .expect("earlier local node")["node_id"]
        .clone();
    duplicate["semantic_graph"]["nodes"][at]["node_id"] = copied;
    rebuild_source_map(&mut duplicate);
    (valid, duplicate, evidence, at)
}

/// Tables are built after every row's step 1 and before the graph stage: a
/// table charge that exhausts the limit together with a graph-stage refusal
/// (a duplicate node id) is `incomplete`, and a step 1 refusal at row 1 together
/// with a table charge that exhausts the limit at row 0 is the step 1 refusal.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_the_tables_follow_every_step_one_and_precede_the_graph_stage() {
    let (valid, duplicate, evidence, duplicate_at) = duplicate_chain_package();
    // The smallest limit under which the tables are built: one below it, the
    // build is what exhausts the limit.
    let exhausts_tables = |package: &Value, work: u64| {
        let mut limits = CheckedPackageReadLimits::bounded();
        limits.work = work;
        matches!(
            read_with(package, &evidence, limits),
            CheckedPackageV2ReadResult::Incomplete(incomplete)
                if incomplete.path.as_ref().map(ToString::to_string).as_deref()
                    == Some(root_owner(package, IDENTITY).as_str())
        )
    };
    let (mut low, mut high) = (0, CheckedPackageReadLimits::bounded().work);
    assert!(!exhausts_tables(&duplicate, high));
    while low < high {
        let middle = low + (high - low) / 2;
        if exhausts_tables(&duplicate, middle) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    let smallest = low;
    assert!(smallest > 43, "the tables of 8 types are charged 43");
    // With room, the duplicate id is the refusal the graph stage draws.
    match read_with(&duplicate, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Refused(refusal) => {
            assert_eq!(
                refusal.code,
                CheckedPackageRefusalCode::InvalidSemanticGraph
            );
            assert_eq!(refusal.cause, None);
        }
        other => panic!("expected the duplicate-id refusal, got {other:?}"),
    }
    // One under, the same package is `incomplete` at the tables' row, not the
    // graph stage's duplicate id.
    assert!(exhausts_tables(&duplicate, smallest - 1));

    // The duplicate read node supplies a separate graph-charge boundary. The
    // first sufficient budget reaches its refusal; one below stops at its id.
    let duplicate_path = format!("/semantic_graph/nodes/{duplicate_at}/node_id");
    let graph_refuses = |work: u64| {
        let mut limits = CheckedPackageReadLimits::bounded();
        limits.work = work;
        matches!(
            read_with(&duplicate, &evidence, limits),
            CheckedPackageV2ReadResult::Refused(refusal)
                if refusal.code == CheckedPackageRefusalCode::InvalidSemanticGraph
                    && refusal.cause.is_none()
                    && refusal.loci[0].path.as_ref().map(ToString::to_string).as_deref()
                        == Some(duplicate_path.as_str())
        )
    };
    let (mut low, mut high) = (smallest, CheckedPackageReadLimits::bounded().work);
    assert!(graph_refuses(high));
    while low < high {
        let middle = low + (high - low) / 2;
        if graph_refuses(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    let mut limits = CheckedPackageReadLimits::bounded();
    limits.work = low - 1;
    match read_with(&duplicate, &evidence, limits) {
        CheckedPackageV2ReadResult::Incomplete(incomplete) => {
            assert_eq!(incomplete.limit_kind, CheckedPackageLimit::Work);
            assert_eq!(
                incomplete.path.as_ref().map(ToString::to_string).as_deref(),
                Some(duplicate_path.as_str())
            );
        }
        other => panic!("expected duplicate-id graph charge denial, got {other:?}"),
    }

    // Root 0 is the chain, root 1 a selection no evidence supplies.
    let mut two = valid;
    select_model(&mut two, "acme/other");
    let mut limits = CheckedPackageReadLimits::bounded();
    limits.work = smallest - 1;
    match read_with(&two, &evidence, limits) {
        CheckedPackageV2ReadResult::Refused(refusal) => {
            assert_eq!(refusal.code, CheckedPackageRefusalCode::MissingImport);
            assert_eq!(
                refusal.loci[0]
                    .path
                    .clone()
                    .map(|path| path.to_string())
                    .as_deref(),
                Some(format!("{}/identity", root_owner(&two, "acme/other")).as_str())
            );
        }
        other => panic!("expected the row 1 step 1 refusal, got {other:?}"),
    }
}

/// Inherited authored slots precede own slots even when name order differs.
/// Name lookup selects the same entries without assuming sorted names.
#[trace("TC-227", "FR-038-AC-136")]
#[test]
fn tc_227_the_order_is_authored_where_name_order_differs() {
    let thousand = orders("Thousand");
    let document = document(vec![
        thousand_type(),
        object(
            "Base",
            &[],
            &[field("zeta", &thousand), field("mu", &thousand)],
        ),
        object(ORDER, &["Base"], &[field("alpha", &thousand)]),
    ]);
    let package = admit(&document, &[(ORDER, OBJECT), ("Base", OBJECT)], &[]);
    let fields = fields_of(&package, ORDER);
    assert_eq!(names(&fields), ["zeta", "mu", "alpha"]);
    for name in ["alpha", "mu", "zeta"] {
        assert_eq!(fields.field(name).map(|field| field.name()), Some(name));
    }
}

/// With two ambiguous names, the error names the smallest, so the answer does
/// not depend on the order of the declarations.
#[trace("TC-227", "FR-038-AC-139")]
#[test]
fn tc_227_the_ambiguous_name_the_error_carries_is_the_smallest() {
    let thousand = orders("Thousand");
    let document = document(vec![
        thousand_type(),
        object("Left", &[], &[field("b", &thousand), field("a", &thousand)]),
        object(
            ORDER,
            &["Left"],
            &[field("b", &thousand), field("a", &thousand)],
        ),
    ]);
    let package = admit(&document, &[(ORDER, OBJECT)], &[]);
    assert_eq!(
        package.model_object_fields(&declaration_id(ORDER)),
        Err(CheckedModelFieldsError::AmbiguousField("a".into()))
    );
}

/// The members of the returned structs are reached through their accessors
/// alone: `name()` and `member_type()` of a field, `fields()` and `field()` of
/// the list. That no member is public is decided by the `compile_fail`
/// doctests of `CheckedModelField` and `CheckedModelObjectFields`, one probe
/// per member, which `make test` runs in its `--doc` lane.
#[trace("TC-227", "FR-038-AC-142")]
#[test]
fn tc_227_the_struct_members_are_reached_through_accessors() {
    let thousand = orders("Thousand");
    let document = document(vec![
        thousand_type(),
        object(ORDER, &[], &[field("balance", &thousand)]),
    ]);
    let package = admit(&document, &[(ORDER, OBJECT)], &[]);
    let fields = fields_of(&package, ORDER);
    let [balance] = fields.fields() else {
        panic!("one field");
    };
    assert_eq!(balance.name(), "balance");
    assert_eq!(balance.member_type(), Some(&range(0, 1000)));
    assert_eq!(fields.field("balance"), Some(balance));
}

/// The model object fields, authored source map and exact admitting work boundary.
#[trace("TC-227", "FR-038-AC-139", "FR-038-AC-144")]
#[test]
fn model_fields_source_map_and_work_boundary_hold() {
    let (wire, evidence) = record_project_control();
    let mut indexed_wire = wire.clone();
    index_fixture_node_ids(&mut indexed_wire);
    let bytes = canonical(&indexed_wire);
    let admitted = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("baseline admission: {other:?}"),
    };
    let result = admitted
        .model_object_fields(&declaration_id(ORDER))
        .expect("model fields");
    let [string] = result.fields() else {
        panic!("one model field")
    };
    assert_eq!(string.name(), "string");
    assert_eq!(string.member_type(), Some(&CheckedMemberType::String));
    let missing = admitted.model_object_fields(&declaration_id("Absent"));
    assert_eq!(missing, Err(CheckedModelFieldsError::UnknownNode));
    let authored_sources: Vec<filament_contract_model::CheckedSourceMapEntry> =
        serde_json::from_value(indexed_wire["source_map"].clone()).expect("authored sources");
    assert_eq!(admitted.source_map(), authored_sources);
    let mut low = 0;
    let mut high = CheckedPackageReadLimits::bounded().work;
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        let mut limits = CheckedPackageReadLimits::bounded();
        limits.work = middle;
        match crate::read_and_account(&bytes, limits, &evidence) {
            CheckedPackageV2ReadResult::Admitted(_) => high = middle,
            CheckedPackageV2ReadResult::Incomplete(_) => low = middle,
            other => panic!("baseline work: {other:?}"),
        }
    }
    let mut limits = CheckedPackageReadLimits::bounded();
    limits.work = high - 1;
    let CheckedPackageV2ReadResult::Incomplete(incomplete) =
        crate::read_and_account(&bytes, limits, &evidence)
    else {
        panic!("work boundary");
    };
    assert_eq!(incomplete.consumed, high - 1);
}

#[trace("TC-227", "FR-038-AC-370")]
#[test]
fn tc_227_fields_keep_authored_order_through_the_public_reader() {
    let ty = orders("Thousand");
    let document = document(vec![
        thousand_type(),
        object(ORDER, &[], &[field("zeta", &ty), field("alpha", &ty)]),
    ]);
    let package = admit(&document, &[(ORDER, OBJECT)], &[]);
    let fields = fields_of(&package, ORDER);
    assert_eq!(names(&fields), ["zeta", "alpha"]);
    assert_eq!(fields.field("alpha"), Some(&fields.fields()[1]));
    assert!(fields.field("absent").is_none());
}

#[trace("TC-227", "FR-038-AC-370", "FR-038-AC-373")]
#[test]
fn tc_227_inherited_fields_retain_actual_declaring_nodes() {
    let ty = orders("Thousand");
    let document = document(vec![
        thousand_type(),
        object("Base", &[], &[field("b", &ty)]),
        object("Mid", &["Base"], &[field("m", &ty)]),
        object("Leaf", &["Mid"], &[field("l", &ty)]),
    ]);
    let package = admit(
        &document,
        &[("Leaf", OBJECT), ("Base", OBJECT), ("Mid", OBJECT)],
        &[],
    );
    let fields = fields_of(&package, "Leaf");
    assert_eq!(names(&fields), ["b", "m", "l"]);
    for (field, owner) in fields.fields().iter().zip(["Base", "Mid", "Leaf"]) {
        assert_eq!(field.declaring_node_id(), &declaration_id(owner));
        assert_eq!(field.member_type(), Some(&range(0, 1000)));
    }
    assert_eq!(fields, fields_of(&package.clone(), "Leaf"));
}

#[trace("TC-227", "FR-038-AC-371")]
#[test]
fn tc_227_diamond_and_redefinition_keep_first_inherited_slot_and_real_owner() {
    let ty = orders("Thousand");
    for redefine in [false, true] {
        for (supers, expected) in [
            (["Left", "Right"], ["z", "left", "right", "own"]),
            (["Right", "Left"], ["z", "right", "left", "own"]),
        ] {
            let document = document(vec![
                thousand_type(),
                value_type("Ten", "integer", Some(("0", "10"))),
                object("Base", &[], &[field("z", &ty)]),
                object("Left", &["Base"], &[field("left", &ty)]),
                object("Right", &["Base"], &[field("right", &ty)]),
                object(
                    "Leaf",
                    &supers,
                    &if redefine {
                        vec![
                            field("z", &orders("Ten")).redefining(&format!("{}/z", orders("Base"))),
                            field("own", &ty),
                        ]
                    } else {
                        vec![field("own", &ty)]
                    },
                ),
            ]);
            let declared = [
                ("Base", OBJECT),
                ("Left", OBJECT),
                ("Right", OBJECT),
                ("Leaf", OBJECT),
            ];
            let package = admit(&document, &declared, &[]);
            let base = fields_of(&package, "Left");
            assert_eq!(
                base.fields()[0].declaring_node_id(),
                &declaration_id("Base")
            );
            let fields = fields_of(&package, "Leaf");
            assert_eq!(names(&fields), expected);
            for (name, owner) in [
                ("z", if redefine { "Leaf" } else { "Base" }),
                ("left", "Left"),
                ("right", "Right"),
                ("own", "Leaf"),
            ] {
                assert_eq!(
                    fields
                        .field(name)
                        .expect("effective field")
                        .declaring_node_id(),
                    &declaration_id(owner)
                );
            }
            assert_eq!(
                fields.field("z").and_then(|field| field.member_type()),
                Some(&range(0, if redefine { 10 } else { 1000 }))
            );
        }
    }
}

#[trace("TC-227", "FR-038-AC-372")]
#[test]
fn tc_227_missing_and_ambiguous_declaring_nodes_refuse_without_partial_fields() {
    let ty = orders("Thousand");
    let document = document(vec![
        thousand_type(),
        object("Base", &[], &[field("z", &ty)]),
        object("Other", &[], &[field("a", &ty)]),
        object("Leaf", &["Base", "Other"], &[]),
    ]);
    let only_leaf = admit(&document, &[("Leaf", OBJECT)], &[]);
    assert_eq!(
        only_leaf.model_object_fields(&declaration_id("Leaf")),
        Err(CheckedModelFieldsError::MissingDeclaringNode {
            field_identity: format!("{}/z", orders("Base")).into()
        })
    );
    let all = [("Leaf", OBJECT), ("Base", OBJECT), ("Other", OBJECT)];
    let complete = admit(&document, &all, &[]);
    assert_eq!(
        fields_of(&complete, "Leaf").fields()[0].declaring_node_id(),
        &declaration_id("Base")
    );
    let (mut wire, evidence, _) = package(&document, &all, &[]);
    let nodes = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let mut duplicate = nodes
        .iter()
        .find(|node| node["owner"]["node"] == orders("Base"))
        .expect("Base")
        .clone();
    duplicate["node_id"]["ordinal"] = json!(1);
    duplicate["semantic_type"] = duplicate["node_id"].clone();
    nodes.push(duplicate);
    settle(&mut wire);
    let ambiguous = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("distinct structural ordinals admit: {other:?}"),
    };
    assert_eq!(
        ambiguous.model_object_fields(&declaration_id("Leaf")),
        Err(CheckedModelFieldsError::AmbiguousDeclaringNode {
            field_identity: format!("{}/z", orders("Base")).into()
        })
    );
}

#[trace("TC-227", "FR-038-AC-372")]
#[test]
fn tc_227_declaring_node_errors_follow_field_order_before_name_order() {
    let ty = orders("Thousand");
    for supers in [["Base", "Other"], ["Other", "Base"]] {
        let document = document(vec![
            thousand_type(),
            object("Base", &[], &[field("z", &ty)]),
            object("Other", &[], &[field("a", &ty)]),
            object("Leaf", &supers, &[]),
        ]);
        let (mut wire, evidence, _) =
            package(&document, &[("Leaf", OBJECT), ("Base", OBJECT)], &[]);
        let nodes = wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes");
        let mut duplicate = nodes
            .iter()
            .find(|node| node["owner"]["node"] == orders("Base"))
            .expect("Base")
            .clone();
        duplicate["node_id"]["ordinal"] = json!(1);
        duplicate["semantic_type"] = duplicate["node_id"].clone();
        nodes.push(duplicate);
        settle(&mut wire);
        let package = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("mixed absent and repeated owners admit: {other:?}"),
        };
        let expected = if supers[0] == "Base" {
            CheckedModelFieldsError::AmbiguousDeclaringNode {
                field_identity: format!("{}/z", orders("Base")).into(),
            }
        } else {
            CheckedModelFieldsError::MissingDeclaringNode {
                field_identity: format!("{}/a", orders("Other")).into(),
            }
        };
        assert_eq!(
            package.model_object_fields(&declaration_id("Leaf")),
            Err(expected)
        );
        assert_eq!(
            package.model_object_fields(&declaration_id("Unknown")),
            Err(CheckedModelFieldsError::UnknownNode)
        );
    }
}

#[path = "checked_package_v2_model_fields/operation_census.rs"]
mod operation_census;

#[path = "checked_package_v2_model_fields/option_types.rs"]
mod option_types;

/// Selected identity rows must join the complete admitted declaration key.
#[trace("FR-352-AC-4", "FR-358-AC-3", "FR-358-AC-5")]
#[test]
fn exact_projection_identity_joins_refuse_changed_and_competing_owners() {
    let mut selected = document(vec![
        typed_object("Receipt", "record", &[], &[]),
        typed_object("OtherReceipt", "record", &[], &[]),
    ]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind": {"module": IDENTITY, "name": "record"},
        "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
    }));
    selected["types"][1]["displayName"] = json!("Receipt");
    let (mut wire, evidence, _) = package(
        &selected,
        &[
            ("Receipt", "record_value_type"),
            ("OtherReceipt", "record_value_type"),
        ],
        &[],
    );
    let original = node_id(&declaration_key("Receipt", "record_value_type"));
    let mut alias = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["node_id"] == original)
        .unwrap()
        .clone();
    alias["node_id"]["ordinal"] = json!(7);
    alias["semantic_type"] = alias["node_id"].clone();
    let alias_id: CheckedNodeId = serde_json::from_value(alias["node_id"].clone()).unwrap();
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(alias);
    settle(&mut wire);
    let admitted = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(admitted) => admitted,
        other => panic!("independently keyed selected declarations must admit: {other:?}"),
    };
    let row = |name: &str| {
        SelectedExactDeclarationRow::new(
            serde_json::from_value(node_id(&declaration_key(name, "record_value_type"))).unwrap(),
            IDENTITY,
            SelectedExactDeclarationForm::RecordValueType,
            orders(name),
            SelectedExactIdentity::Record(
                NodeKey::new("selected", vec![PathSegment::Text(name.into())], 0).unwrap(),
            ),
        )
    };
    let receipt = row("Receipt");
    let other = row("OtherReceipt");
    let mut long_original = receipt.clone();
    long_original.original_identity = "x".repeat(4096).into();
    let mut short = filament_contract_model::NativeJoinBudget::new(128, u64::MAX);
    let mut short_account =
        filament_contract_model::test_support::read_account_with_work(short.work_limit());
    let error = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [long_original],
        [],
        &mut short,
        &mut short_account.cursor(),
    )
    .expect_err("stage text must be charged before comparison");
    assert_eq!(error.code, ExactTypeProjectionErrorCode::ExhaustedWork);
    assert!(error.accounting.is_some());
    assert_eq!(
        error.denied.unwrap().kind,
        filament_contract_model::NativeJoinChargeKind::Work
    );
    assert!(error.denied.unwrap().amount >= 4096);
    let identities = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [receipt.clone(), other.clone()],
        [],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .unwrap();
    for expected in [&receipt, &other] {
        let SelectedExactIdentity::Record(key) = &expected.exact_identity else {
            panic!("record row")
        };
        assert_eq!(
            admitted
                .project_exact_type(
                    &expected.structural_node,
                    &identities,
                    &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                    &mut filament_contract_model::test_support::read_account_with_work(100)
                        .cursor()
                )
                .unwrap()
                .value_type(),
            &ValueType::Composite(key.clone())
        );
    }
    let check = |rows: Vec<SelectedExactDeclarationRow>, locus: &CheckedNodeId, code| {
        let mut budget = filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX);
        let mut budget_account =
            filament_contract_model::test_support::read_account_with_work(budget.work_limit());
        let error = SelectedExactIdentities::from_stage_rows(
            &admitted,
            rows,
            [],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .expect_err("invalid identity join");
        assert_eq!(error.code, code);
        assert_eq!(error.requested.as_deref(), Some(locus));
        assert_eq!(error.at.as_deref(), Some(locus));
        assert_eq!(error.form.as_deref(), Some("selected_identity"));
        assert_eq!(
            error.work,
            crate::native_join_budget::projection_charge(&budget, &mut budget_account).work
        );
        assert!(error.work > 0);
    };
    for changed in [
        {
            let mut row = receipt.clone();
            row.structural_node.path[2] =
                CheckedNodePathSegment::Name("different-declaration".into());
            row
        },
        {
            let mut row = receipt.clone();
            row.structural_node.ordinal += 1;
            row
        },
        {
            let mut row = receipt.clone();
            row.structural_node.package = "foreign/package".into();
            row
        },
    ] {
        check(
            vec![changed.clone()],
            &changed.structural_node,
            ExactTypeProjectionErrorCode::ForeignNode,
        );
        let error = admitted
            .project_exact_type(
                &changed.structural_node,
                &identities,
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
            )
            .expect_err("structural key must resolve exactly");
        assert_eq!(error.code, ExactTypeProjectionErrorCode::ForeignNode);
        assert_eq!(error.requested.as_deref(), Some(&changed.structural_node));
        assert_eq!(error.at, None);
        assert_eq!(error.form.as_deref(), Some("unknown_node"));
        assert_eq!(error.work, 1);
    }
    for changed in [
        {
            let mut row = receipt.clone();
            row.selected_document = "alias/orders".into();
            row
        },
        {
            let mut row = receipt.clone();
            row.original_identity = "ix://another/orders/Receipt".into();
            row
        },
        {
            let mut row = receipt.clone();
            row.form = SelectedExactDeclarationForm::ObjectType;
            row
        },
        {
            let mut row = other.clone();
            row.original_identity = receipt.original_identity.clone();
            row
        },
    ] {
        check(
            vec![changed.clone()],
            &changed.structural_node,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
        );
    }
    check(
        vec![receipt.clone(), receipt.clone()],
        &receipt.structural_node,
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
    );
    let mut conflicting = receipt.clone();
    conflicting.exact_identity = other.exact_identity.clone();
    check(
        vec![receipt.clone(), conflicting],
        &receipt.structural_node,
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
    );
    let mut ambiguous = receipt.clone();
    ambiguous.structural_node = alias_id.clone();
    ambiguous.exact_identity = SelectedExactIdentity::Record(
        NodeKey::new("selected", vec![PathSegment::Text("alias".into())], 0).unwrap(),
    );
    check(
        vec![receipt.clone(), ambiguous],
        &alias_id,
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
    );
    let mut shared_key = other.clone();
    shared_key.exact_identity = receipt.exact_identity.clone();
    check(
        vec![receipt, shared_key],
        &other.structural_node,
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness,
    );
}

/// A reference exposes only its selected object's witnessed EffectiveId.
#[trace("FR-352-AC-3")]
#[test]
fn exact_reference_projection_preserves_each_selected_object_identity() {
    let selected = document(vec![
        object("Node", &[], &[]),
        object("OtherNode", &[], &[]),
    ]);
    let (mut wire, evidence, _) =
        package(&selected, &[("Node", OBJECT), ("OtherNode", OBJECT)], &[]);
    for name in ["Node", "OtherNode"] {
        let target = declaration_key(name, OBJECT);
        let key = format!("composite_type/reference/{target}");
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(wire_node(
                &key,
                "composite_type",
                "reference",
                &key,
                &[&target],
                json!({"term": "aggregate", "members": [reference(&target)]}),
            ));
    }
    settle(&mut wire);
    index_fixture_node_ids(&mut wire);
    let admitted = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(admitted) => admitted,
        other => panic!("reference package must admit: {other:?}"),
    };
    let rows = ["Node", "OtherNode"].map(|name| {
        SelectedExactDeclarationRow::new(
            serde_json::from_value(node_id(&declaration_key(name, OBJECT))).unwrap(),
            IDENTITY,
            SelectedExactDeclarationForm::ObjectType,
            orders(name),
            SelectedExactIdentity::Object(EffectiveId::new(
                None,
                OriginalDeclarationKey::new(IDENTITY, orders(name)),
            )),
        )
    });
    let identities = SelectedExactIdentities::from_stage_rows(
        &admitted,
        rows.clone(),
        [],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .unwrap();
    let references = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["semantic_form"] == "reference")
        .map(|node| serde_json::from_value::<CheckedNodeId>(node["node_id"].clone()).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(references.len(), 2);
    for (index, row) in rows.iter().enumerate() {
        let SelectedExactIdentity::Object(identity) = &row.exact_identity else {
            panic!("object row")
        };
        let projected = admitted
            .project_exact_type(
                &references[index],
                &identities,
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
            )
            .unwrap();
        assert_eq!(
            projected.value_type(),
            &ValueType::Reference(identity.clone())
        );
        assert_eq!(projected.node(), &references[index]);
        let own = admitted
            .project_exact_type(
                &row.structural_node,
                &identities,
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
            )
            .expect_err("an object is not a standalone Exact ValueType");
        assert_eq!(own.code, ExactTypeProjectionErrorCode::UnsupportedExactType);
        assert_eq!(own.at.as_deref(), Some(&row.structural_node));
        assert_eq!(own.form.as_deref(), Some("model/object_type"));
        assert_eq!(own.requested.as_deref(), Some(&row.structural_node));
        assert_eq!(own.work, 2);
        let missing = SelectedExactIdentities::from_stage_rows(
            &admitted,
            [rows[1 - index].clone()],
            [],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap();
        let error = admitted
            .project_exact_type(
                &references[index],
                &missing,
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
            )
            .expect_err("another object cannot witness this reference");
        assert_eq!(
            error.code,
            ExactTypeProjectionErrorCode::UnavailableIdentityWitness
        );
        assert_eq!(error.at.as_deref(), Some(&row.structural_node));
        assert_eq!(error.requested.as_deref(), Some(&references[index]));
        assert_eq!(error.form.as_deref(), Some("model/object_type"));
        assert_eq!(error.work, 3);
    }
    assert_ne!(
        admitted
            .project_exact_type(
                &references[0],
                &identities,
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor()
            )
            .unwrap()
            .value_type(),
        admitted
            .project_exact_type(
                &references[1],
                &identities,
                &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(100).cursor()
            )
            .unwrap()
            .value_type()
    );
    let mut foreign = references[0].clone();
    foreign.package = "foreign/package".into();
    let error = admitted
        .project_exact_type(
            &foreign,
            &identities,
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .expect_err("foreign reference");
    assert_eq!(error.code, ExactTypeProjectionErrorCode::ForeignNode);
    assert_eq!(error.requested.as_deref(), Some(&foreign));
    assert_eq!(error.at, None);
    assert_eq!(error.form.as_deref(), Some("unknown_node"));
    assert_eq!(error.work, 1);

    // Foreign and dangling targets never reach the admitted projection boundary.
    let position = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|node| node["semantic_form"] == "reference")
        .unwrap();
    let mut foreign_target = node_id(&declaration_key("Node", OBJECT));
    foreign_target["package"] = json!("foreign/package");
    for target in [node_id("missing-object"), foreign_target] {
        let mut adverse = wire.clone();
        adverse["semantic_graph"]["nodes"][position]["body"]["members"][0]["target"] = target;
        settle(&mut adverse);
        match read_with(&adverse, &evidence, CheckedPackageReadLimits::bounded()) {
            CheckedPackageV2ReadResult::Refused(error) => {
                assert_eq!(error.code, CheckedPackageRefusalCode::InvalidPackage);
                assert_eq!(
                    error.cause,
                    Some(CheckedPackageRefusalCause::InvalidDerivedShape)
                );
                assert_eq!(error.locus.as_ref(), Some(&references[0]));
                assert_eq!(error.loci.len(), 1);
                assert_eq!(
                    error.loci[0].path,
                    Some(crate::support::checked_package::pointer(&format!(
                        "/semantic_graph/nodes/{position}/node_id"
                    )))
                );
            }
            other => panic!("invalid reference target must refuse before projection: {other:?}"),
        }
    }
}

fn source_collection_fixture() -> (
    CheckedPackageV2,
    Vec<(SelectedSourceCollectionRow, CheckedNodeId)>,
) {
    let shapes = [
        ("sequence", Kind::Sequence, None, true, false),
        ("set", Kind::Set, None, false, true),
        ("bag", Kind::Bag, None, false, false),
        ("ordered", Kind::OrderedSet, None, true, true),
        ("bounded", Kind::Sequence, Some((0, 3)), true, false),
    ];
    let mut fields = shapes
        .map(|(name, _, bound, ordered, unique)| {
            field(name, "ix://filament/native/Integer").many((
                0,
                bound.map(|(_, upper)| upper),
                ordered,
                unique,
            ))
        })
        .into_iter()
        .collect::<Vec<_>>();
    fields.push(field("unrelated", "ix://filament/native/Float32"));
    let selected = document(vec![object("Collect", &[], &fields)]);
    let mut reads = shapes
        .map(|(name, kind, bound, _, _)| Read {
            owner: "Collect",
            field: name,
            ty: Ty::Collection(kind, Box::new(Ty::Integer), bound),
        })
        .into_iter()
        .collect::<Vec<_>>();
    reads.push(Read {
        owner: "Collect",
        field: "unrelated",
        ty: Ty::Float32,
    });
    let package = admit(&selected, &[("Collect", OBJECT)], &reads);
    let graph = &package.resolved_graph().nodes;
    let element_node = graph
        .iter()
        .find(|node| {
            node.node_tag.as_ref() == "scalar_type" && node.semantic_form.as_ref() == "integer"
        })
        .expect("final emitted Integer node")
        .node_id
        .clone();
    let rows: Vec<_> = shapes
        .into_iter()
        .map(|(_, kind, bound, _, _)| {
            let base_node = graph
                .iter()
                .find(|node| {
                    node.node_tag.as_ref() == "composite_type"
                        && node.semantic_form.as_ref() == kind.form()
                })
                .expect("final emitted collection base")
                .node_id
                .clone();
            let structural_node = if bound.is_some() {
                graph
                    .iter()
                    .find(|node| {
                        node.semantic_form.as_ref() == "collection_bounds"
                            && node.semantic_type == base_node
                    })
                    .expect("final emitted collection bound")
                    .node_id
                    .clone()
            } else {
                base_node.clone()
            };
            let value_type = ValueType::collection(CollectionType::new(
                match kind {
                    Kind::Sequence => CollectionKind::Sequence,
                    Kind::Set => CollectionKind::Set,
                    Kind::Bag => CollectionKind::Bag,
                    Kind::OrderedSet => CollectionKind::OrderedSet,
                },
                ValueType::Integer,
                bound.map(|(lower, upper)| CardinalityBound::new(lower, upper).unwrap()),
            ));
            let row = SelectedSourceCollectionRow {
                structural_node: structural_node.clone(),
                base_node,
                key_node: None,
                element_node: element_node.clone(),
                value_type,
            };
            let requested = graph
                .iter()
                .find(|node| {
                    node.node_tag.as_ref() == "expression"
                        && node.semantic_form.as_ref() == "query"
                        && node.semantic_type == structural_node
                })
                .expect("final emitted collection read")
                .node_id
                .clone();
            (row, requested)
        })
        .collect();
    (package, rows)
}

/// Trace: FR-352-AC-20.
#[trace("FR-352-AC-20", "FR-358-AC-2", "FR-358-AC-21")]
#[test]
fn source_collection_rows_project_all_kinds_and_bounds() {
    let (package, rows) = source_collection_fixture();
    let first_row = rows[0].0.clone();
    let (budgeted, _) = crate::native_join_budget::assert_exact_join(
        &first_row.structural_node,
        |budget, cursor| {
            SelectedExactIdentities::empty().with_source_collection_rows(
                &package,
                [first_row.clone()],
                budget,
                cursor,
            )
        },
    );
    assert_eq!(budgeted.source_collection_rows().next(), Some(&first_row));
    let join_exact = (1..=500)
        .find(|&limit| {
            SelectedExactIdentities::empty()
                .with_source_collection_rows(
                    &package,
                    [first_row.clone()],
                    &mut filament_contract_model::NativeJoinBudget::new(limit, u64::MAX),
                    &mut filament_contract_model::test_support::read_account_with_work(limit)
                        .cursor(),
                )
                .is_ok()
        })
        .expect("finite exact join allowance");
    let mut join_budget = filament_contract_model::NativeJoinBudget::new(join_exact - 1, u64::MAX);
    let mut join_budget_account =
        filament_contract_model::test_support::read_account_with_work(join_budget.work_limit());
    let join_exhausted = SelectedExactIdentities::empty()
        .with_source_collection_rows(
            &package,
            [first_row],
            &mut join_budget,
            &mut join_budget_account.cursor(),
        )
        .expect_err("one below join allowance");
    assert_eq!(
        join_exhausted.code,
        ExactTypeProjectionErrorCode::ExhaustedWork
    );
    assert_eq!(
        join_exhausted.work,
        crate::native_join_budget::projection_charge(&join_budget, &mut join_budget_account).work
    );
    assert!(join_exhausted.work < join_exact);
    assert!(join_exhausted.accounting.is_some());
    assert_eq!(
        join_exhausted.denied.unwrap().kind,
        filament_contract_model::NativeJoinChargeKind::Work
    );
    let selected = SelectedExactIdentities::empty()
        .with_source_collection_rows(
            &package,
            rows.iter().map(|(row, _)| row.clone()),
            &mut filament_contract_model::NativeJoinBudget::new(500, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(500).cursor(),
        )
        .expect("complete collection rows join");
    assert_eq!(selected.source_collection_rows().count(), rows.len());
    for (row, requested) in &rows {
        let projection = package
            .project_exact_type(
                requested,
                &selected,
                &mut filament_contract_model::NativeJoinBudget::new(500, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(500).cursor(),
            )
            .expect("collection projection");
        assert_eq!(projection.type_node(), &row.structural_node);
        assert_eq!(projection.value_type(), &row.value_type);
        let exact = projection.work();
        assert_eq!(
            package.project_exact_type(
                requested,
                &selected,
                &mut filament_contract_model::NativeJoinBudget::new(exact, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(exact).cursor()
            ),
            Ok(projection.clone())
        );
        let exhausted = package
            .project_exact_type(
                requested,
                &selected,
                &mut filament_contract_model::NativeJoinBudget::new(exact - 1, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(exact - 1)
                    .cursor(),
            )
            .expect_err("one below exact allowance");
        assert_eq!(exhausted.code, ExactTypeProjectionErrorCode::ExhaustedWork);
        assert!(exhausted.work < exact);
        assert_eq!(exhausted.at, None);
        assert_eq!(
            exhausted.denied.as_ref().unwrap().kind,
            filament_contract_model::NativeJoinChargeKind::Work
        );
        assert_eq!(
            package.clone().project_exact_type(
                requested,
                &selected,
                &mut filament_contract_model::NativeJoinBudget::new(exact - 1, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(exact - 1)
                    .cursor()
            ),
            Err(exhausted)
        );
        assert_eq!(
            package.clone().project_exact_type(
                requested,
                &selected,
                &mut filament_contract_model::NativeJoinBudget::new(exact, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(exact).cursor()
            ),
            Ok(projection)
        );
    }
    let bounded = &rows[4].0;
    assert_ne!(bounded.structural_node, bounded.base_node);
    let unrelated = package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| node.semantic_form.as_ref() == "float32")
        .expect("unrelated admitted float type");
    assert_eq!(
        package
            .project_exact_type(
                &unrelated.node_id,
                &selected,
                &mut filament_contract_model::NativeJoinBudget::new(500, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(500).cursor()
            )
            .unwrap_err()
            .code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
}

#[trace("FR-358-AC-1", "FR-358-AC-3", "FR-358-AC-4")]
#[test]
fn native_collection_joins_share_budget_and_precharge_nonempty_prior_map_copy() {
    use filament_contract_model::{NativeJoinBudget, NativeJoinCharge, NativeJoinChargeKind};

    let (package, rows) = source_collection_fixture();
    let first = rows[0].0.clone();
    let second = rows[1].0.clone();
    let mut ample = NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut ample_account =
        filament_contract_model::test_support::read_account_with_work(ample.work_limit());
    let selected = SelectedExactIdentities::empty()
        .with_source_collection_rows(
            &package,
            [first.clone()],
            &mut ample,
            &mut ample_account.cursor(),
        )
        .unwrap();
    let first_delta = crate::native_join_budget::projection_delta(&ample, &mut ample_account, 0);
    assert_eq!(
        crate::native_join_budget::projection_charge(&ample, &mut ample_account),
        first_delta
    );
    let complete = selected
        .with_source_collection_rows(
            &package,
            [second.clone()],
            &mut ample,
            &mut ample_account.cursor(),
        )
        .unwrap();
    let second_delta =
        crate::native_join_budget::projection_delta(&ample, &mut ample_account, first_delta.work);
    let total = NativeJoinCharge {
        work: first_delta.work + second_delta.work,
        storage: first_delta.storage + second_delta.storage,
    };
    assert_eq!(
        crate::native_join_budget::projection_charge(&ample, &mut ample_account),
        total
    );
    assert_eq!(complete.source_collection_rows().count(), 2);
    assert_eq!(selected.source_collection_rows().next(), Some(&first));
    assert_eq!(selected.source_collection_rows().count(), 1);
    assert_eq!(complete.source_collection_rows().next(), Some(&first));
    assert_eq!(
        crate::native_join_budget::projection_charge(&ample, &mut ample_account),
        total,
        "borrowed reads do not consume storage"
    );

    let cloned_package = package.clone();
    let mut replay = NativeJoinBudget::new(total.work, total.storage);
    let mut replay_account =
        filament_contract_model::test_support::read_account_with_work(replay.work_limit());
    let replay_first = SelectedExactIdentities::empty()
        .with_source_collection_rows(
            &cloned_package,
            [first.clone()],
            &mut replay,
            &mut replay_account.cursor(),
        )
        .unwrap();
    assert_eq!(
        crate::native_join_budget::projection_delta(&replay, &mut replay_account, 0),
        first_delta
    );
    let replay_complete = replay_first
        .with_source_collection_rows(
            &cloned_package,
            [second.clone()],
            &mut replay,
            &mut replay_account.cursor(),
        )
        .unwrap();
    assert_eq!(replay_complete, complete);
    assert_eq!(
        crate::native_join_budget::projection_delta(&replay, &mut replay_account, first_delta.work),
        second_delta
    );
    assert_eq!(
        crate::native_join_budget::projection_charge(&replay, &mut replay_account),
        total
    );

    for kind in [NativeJoinChargeKind::Work, NativeJoinChargeKind::Storage] {
        let (work, storage) = match kind {
            NativeJoinChargeKind::Work => (total.work - 1, u64::MAX),
            NativeJoinChargeKind::Storage => (u64::MAX, total.storage - 1),
        };
        let mut short = NativeJoinBudget::new(work, storage);
        let mut short_account =
            filament_contract_model::test_support::read_account_with_work(short.work_limit());
        let prior = SelectedExactIdentities::empty()
            .with_source_collection_rows(
                &package,
                [first.clone()],
                &mut short,
                &mut short_account.cursor(),
            )
            .expect("first operation is individually affordable");
        assert_eq!(
            crate::native_join_budget::projection_delta(&short, &mut short_account, 0),
            first_delta
        );
        let denied = prior
            .with_source_collection_rows(
                &package,
                [second.clone()],
                &mut short,
                &mut short_account.cursor(),
            )
            .expect_err("combined allowance stops in second operation");
        match kind {
            NativeJoinChargeKind::Work => {
                assert!(denied.accounting.is_some());
            }
            NativeJoinChargeKind::Storage => {
                assert_eq!(denied.requested, None);
                assert_eq!(denied.at, None);
                assert_eq!(denied.form, None);
            }
        }
        assert_eq!(
            denied.code,
            match kind {
                NativeJoinChargeKind::Work => ExactTypeProjectionErrorCode::ExhaustedWork,
                NativeJoinChargeKind::Storage => ExactTypeProjectionErrorCode::ExhaustedStorage,
            }
        );
        assert_eq!(denied.denied.unwrap().kind, kind);
        assert!(denied.denied.unwrap().amount > 0);
        assert_eq!(short.last_success_delta(), None);
        assert!(
            crate::native_join_budget::projection_charge(&short, &mut short_account).work
                >= first_delta.work
        );
        assert!(short.consumed().storage >= first_delta.storage);
        assert_eq!(prior.source_collection_rows().count(), 1);
        assert_eq!(prior.source_collection_rows().next(), Some(&first));
        if kind == NativeJoinChargeKind::Storage {
            assert!(short.first_unpaid().unwrap().amount > 1);
            assert!(short.consumed().storage < storage);
            assert_eq!(
                u128::from(short.consumed().storage) + short.first_unpaid().unwrap().amount,
                u128::from(total.storage),
                "the denied final charge is the nonempty prior map copy"
            );
        }
    }
}

#[trace("FR-358-AC-4")]
#[test]
fn native_budget_counts_stage_and_each_join_on_one_admitted_package() {
    use filament_contract_model::{
        NativeJoinBudget, NativeJoinCharge, SelectedSourceEnumRow, SelectedSourceRecordRow,
        SelectedSourceTupleRow, SelectedSourceUnionRow,
    };

    let (package, rows) = source_collection_fixture();
    let collection = rows[0].0.clone();
    let mut budget = NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let mut deltas = Vec::new();
    let stage = SelectedExactIdentities::from_stage_rows(
        &package,
        [],
        [],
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
    let union = stage
        .with_source_union_rows(
            &package,
            Vec::<SelectedSourceUnionRow>::new(),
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
    let record = union
        .with_source_record_rows(
            &package,
            Vec::<SelectedSourceRecordRow>::new(),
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
    let tuple = record
        .with_source_tuple_rows(
            &package,
            Vec::<SelectedSourceTupleRow>::new(),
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
    let source_enum = tuple
        .with_source_enum_rows(
            &package,
            Vec::<SelectedSourceEnumRow>::new(),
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
    let completed = source_enum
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
    assert_eq!(completed.source_collection_rows().next(), Some(&collection));
    assert_eq!(deltas.len(), 6);
    assert!(deltas[0].storage > 0);
    assert!(deltas[1..5].iter().all(|delta| delta.storage > 0));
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
}

/// Trace: FR-352-AC-20, FR-352-AC-21.
#[trace("FR-352-AC-20", "FR-352-AC-21")]
#[test]
fn source_collection_incremental_join_charges_prior_rows_before_copy() {
    let (package, rows) = source_collection_fixture();
    let prior = rows[..2].iter().map(|(row, _)| row.clone());
    let populated = SelectedExactIdentities::empty()
        .with_source_collection_rows(
            &package,
            prior,
            &mut filament_contract_model::NativeJoinBudget::new(500, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(500).cursor(),
        )
        .expect("two prior collection rows");
    let next = rows[2].0.clone();
    let empty_exact = (1..=500)
        .find(|&limit| {
            SelectedExactIdentities::empty()
                .with_source_collection_rows(
                    &package,
                    [next.clone()],
                    &mut filament_contract_model::NativeJoinBudget::new(limit, u64::MAX),
                    &mut filament_contract_model::test_support::read_account_with_work(limit)
                        .cursor(),
                )
                .is_ok()
        })
        .expect("empty-table exact allowance");
    let populated_exact = (1..=500)
        .find(|&limit| {
            populated
                .with_source_collection_rows(
                    &package,
                    [next.clone()],
                    &mut filament_contract_model::NativeJoinBudget::new(limit, u64::MAX),
                    &mut filament_contract_model::test_support::read_account_with_work(limit)
                        .cursor(),
                )
                .is_ok()
        })
        .expect("populated-table exact allowance");
    assert_eq!(populated_exact, empty_exact + 2);
    let joined = populated
        .with_source_collection_rows(
            &package,
            [next.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(populated_exact, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(populated_exact)
                .cursor(),
        )
        .expect("exact allowance charges both prior entries");
    assert_eq!(joined.source_collection_rows().count(), 3);
    let refusal = populated
        .with_source_collection_rows(
            &package,
            [next.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(populated_exact - 1, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(populated_exact - 1)
                .cursor(),
        )
        .expect_err("one below the populated-table allowance");
    assert_eq!(refusal.code, ExactTypeProjectionErrorCode::ExhaustedWork);
    assert_eq!(refusal.work, populated_exact - 1);
    assert!(refusal.accounting.is_some());
    assert_eq!(
        populated.clone().with_source_collection_rows(
            &package,
            [next],
            &mut filament_contract_model::NativeJoinBudget::new(populated_exact - 1, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(populated_exact - 1)
                .cursor()
        ),
        Err(refusal)
    );
}

/// Trace: FR-352-AC-21.
#[trace("FR-352-AC-21")]
#[test]
fn source_collection_rows_refuse_missing_and_changed_structural_facts() {
    let (package, rows) = source_collection_fixture();
    let (row, requested) = &rows[4];
    assert_eq!(
        package
            .project_exact_type(
                requested,
                &SelectedExactIdentities::empty(),
                &mut filament_contract_model::NativeJoinBudget::new(500, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(500).cursor()
            )
            .unwrap_err()
            .code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    let join = |candidate: SelectedSourceCollectionRow| {
        SelectedExactIdentities::empty()
            .with_source_collection_rows(
                &package,
                [candidate],
                &mut filament_contract_model::NativeJoinBudget::new(500, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(500).cursor(),
            )
            .expect_err("changed collection row")
    };
    let mut foreign = row.clone();
    foreign.structural_node.package = "foreign".into();
    assert_eq!(
        join(foreign).code,
        ExactTypeProjectionErrorCode::ForeignNode
    );
    let mut wrong_form = row.clone();
    wrong_form.structural_node = row.element_node.clone();
    assert_eq!(
        join(wrong_form).code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    let mut changed_base = row.clone();
    changed_base.base_node = rows[1].0.base_node.clone();
    assert_eq!(
        join(changed_base).code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    let mut changed_element = row.clone();
    changed_element.element_node = row.base_node.clone();
    assert_eq!(
        join(changed_element).code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    let mut changed_kind = row.clone();
    changed_kind.value_type = ValueType::collection(CollectionType::new(
        CollectionKind::Set,
        ValueType::Integer,
        Some(CardinalityBound::new(0, 3).unwrap()),
    ));
    assert_eq!(
        join(changed_kind).code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    let mut changed_bound = row.clone();
    changed_bound.value_type = ValueType::collection(CollectionType::new(
        CollectionKind::Sequence,
        ValueType::Integer,
        Some(CardinalityBound::new(1, 3).unwrap()),
    ));
    assert_eq!(
        join(changed_bound).code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    assert_eq!(
        SelectedExactIdentities::empty()
            .with_source_collection_rows(
                &package,
                [row.clone(), row.clone()],
                &mut filament_contract_model::NativeJoinBudget::new(500, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(500).cursor()
            )
            .unwrap_err()
            .code,
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness
    );
    let mut changed_opaque_element = row.clone();
    changed_opaque_element.value_type = ValueType::collection(CollectionType::new(
        CollectionKind::Sequence,
        ValueType::Boolean,
        Some(CardinalityBound::new(0, 3).unwrap()),
    ));
    let selected = SelectedExactIdentities::empty()
        .with_source_collection_rows(
            &package,
            [changed_opaque_element],
            &mut filament_contract_model::NativeJoinBudget::new(500, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(500).cursor(),
        )
        .expect("structural row joins before element projection");
    let refusal = package
        .project_exact_type(
            requested,
            &selected,
            &mut filament_contract_model::NativeJoinBudget::new(500, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(500).cursor(),
        )
        .expect_err("opaque element mismatch");
    assert_eq!(
        refusal.code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    assert_eq!(refusal.at.as_deref(), Some(&row.element_node));
}

/// Trace: FR-352-AC-21.
#[trace("FR-352-AC-21", "FR-352-AC-48", "TC-468", "FR-359-AC-4")]
#[test]
fn source_collection_with_unprojectable_option_element_keeps_native_refusal() {
    let selected = document(vec![
        json!({"identity": orders("OptFloat32"), "kind": "option", "inner": "ix://filament/native/Float32"}),
        object(
            "Collect",
            &[],
            &[field("xs", &orders("OptFloat32")).many((0, None, true, false))],
        ),
    ]);
    let package = admit(
        &selected,
        &[("Collect", OBJECT)],
        &[Read {
            owner: "Collect",
            field: "xs",
            ty: Ty::Collection(
                Kind::Sequence,
                Box::new(Ty::Option(Box::new(Ty::Float32))),
                None,
            ),
        }],
    );
    let graph = &package.resolved_graph().nodes;
    let option = graph
        .iter()
        .find(|node| node.semantic_form.as_ref() == "option")
        .expect("emitted option element")
        .node_id
        .clone();
    let leaf = graph
        .iter()
        .find(|node| node.semantic_form.as_ref() == "float32")
        .expect("unprojectable native Float32 leaf")
        .node_id
        .clone();
    let base = graph
        .iter()
        .find(|node| node.semantic_form.as_ref() == "sequence")
        .expect("emitted sequence base")
        .node_id
        .clone();
    let requested = graph
        .iter()
        .find(|node| {
            node.node_tag.as_ref() == "expression"
                && node.semantic_form.as_ref() == "query"
                && node.semantic_type == base
        })
        .expect("emitted query")
        .node_id
        .clone();
    let row = SelectedSourceCollectionRow {
        structural_node: base.clone(),
        base_node: base,
        key_node: None,
        element_node: option.clone(),
        value_type: ValueType::collection(CollectionType::new(
            CollectionKind::Sequence,
            ValueType::option(ValueType::Float(filament_exact::FloatType::exact(
                filament_exact::IeeeWidth::Binary32,
            ))),
            None,
        )),
    };
    let selected = SelectedExactIdentities::empty()
        .with_source_collection_rows(
            &package,
            [row],
            &mut filament_contract_model::NativeJoinBudget::new(500, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(500).cursor(),
        )
        .expect("structural collection row joins");
    let mut ample = filament_contract_model::NativeJoinBudget::new(500, u64::MAX);
    let mut ample_account =
        filament_contract_model::test_support::read_account_with_work(ample.work_limit());
    let refusal = package
        .project_exact_type(
            &requested,
            &selected,
            &mut ample,
            &mut ample_account.cursor(),
        )
        .expect_err("unsupported child retains its native refusal through Option");
    assert_eq!(
        refusal.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    assert_eq!(refusal.at.as_deref(), Some(&leaf));
    let cloned = package.clone();
    let mut repeated_budget = filament_contract_model::NativeJoinBudget::new(500, u64::MAX);
    let mut repeated_budget_account =
        filament_contract_model::test_support::read_account_with_work(repeated_budget.work_limit());
    assert_eq!(
        cloned.project_exact_type(
            &requested,
            &selected,
            &mut repeated_budget,
            &mut repeated_budget_account.cursor()
        ),
        Err(refusal.clone())
    );
    assert_eq!(
        crate::native_join_budget::projection_charge(
            &repeated_budget,
            &mut repeated_budget_account
        ),
        crate::native_join_budget::projection_charge(&ample, &mut ample_account)
    );
    let exact_storage = ample.consumed().storage;
    let mut exact = filament_contract_model::NativeJoinBudget::new(500, exact_storage);
    let mut exact_account =
        filament_contract_model::test_support::read_account_with_work(exact.work_limit());
    assert_eq!(
        package.project_exact_type(
            &requested,
            &selected,
            &mut exact,
            &mut exact_account.cursor()
        ),
        Err(refusal.clone())
    );
    let mut short = filament_contract_model::NativeJoinBudget::new(500, exact_storage - 1);
    let mut short_account =
        filament_contract_model::test_support::read_account_with_work(short.work_limit());
    let unpaid = package
        .project_exact_type(
            &requested,
            &selected,
            &mut short,
            &mut short_account.cursor(),
        )
        .unwrap_err();
    assert_eq!(unpaid.code, ExactTypeProjectionErrorCode::ExhaustedStorage);
    assert_eq!(unpaid.requested, None);
    assert_eq!(unpaid.at, None);
    assert_eq!(unpaid.form, None);
    assert_eq!(short.last_success_delta(), None);
    let mut repeated_short = filament_contract_model::NativeJoinBudget::new(500, exact_storage - 1);
    let mut repeated_short_account =
        filament_contract_model::test_support::read_account_with_work(repeated_short.work_limit());
    assert_eq!(
        cloned.project_exact_type(
            &requested,
            &selected,
            &mut repeated_short,
            &mut repeated_short_account.cursor()
        ),
        Err(unpaid)
    );
    assert_eq!(
        crate::native_join_budget::projection_charge(&repeated_short, &mut repeated_short_account),
        crate::native_join_budget::projection_charge(&short, &mut short_account)
    );
    assert_eq!(repeated_short.first_unpaid(), short.first_unpaid());
}

/// Trace: FR-352-AC-20, FR-352-AC-21.
#[trace("FR-352-AC-20", "FR-352-AC-21")]
#[test]
fn nested_collection_rows_follow_final_element_nodes_without_recursion() {
    let selected = document(vec![object("Collect", &[], &[])]);
    let (mut wire, evidence, _) = package(&selected, &[("Collect", OBJECT)], &[]);
    let mut nodes = BTreeMap::new();
    type_nodes(
        &Ty::Collection(
            Kind::Sequence,
            Box::new(Ty::Collection(Kind::Set, Box::new(Ty::Integer), None)),
            None,
        ),
        &mut nodes,
    );
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("graph")
        .extend(nodes.into_values());
    settle(&mut wire);
    let admitted = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("nested collection fixture must admit: {other:?}"),
    };
    let graph = &admitted.resolved_graph().nodes;
    let integer = graph
        .iter()
        .find(|node| {
            node.node_tag.as_ref() == "scalar_type" && node.semantic_form.as_ref() == "integer"
        })
        .expect("element")
        .node_id
        .clone();
    let inner = graph
        .iter()
        .find(|node| node.semantic_form.as_ref() == "set" && node.dependencies.contains(&integer))
        .expect("inner set")
        .node_id
        .clone();
    let outer = graph
        .iter()
        .find(|node| {
            node.semantic_form.as_ref() == "sequence" && node.dependencies.contains(&inner)
        })
        .expect("outer sequence")
        .node_id
        .clone();
    let inner_type = ValueType::collection(CollectionType::new(
        CollectionKind::Set,
        ValueType::Integer,
        None,
    ));
    let outer_type = ValueType::collection(CollectionType::new(
        CollectionKind::Sequence,
        inner_type.clone(),
        None,
    ));
    let inner_row = SelectedSourceCollectionRow {
        structural_node: inner.clone(),
        base_node: inner.clone(),
        key_node: None,
        element_node: integer,
        value_type: inner_type,
    };
    let outer_row = SelectedSourceCollectionRow {
        structural_node: outer.clone(),
        base_node: outer.clone(),
        key_node: None,
        element_node: inner.clone(),
        value_type: outer_type.clone(),
    };
    let identities = SelectedExactIdentities::empty()
        .with_source_collection_rows(
            &admitted,
            [outer_row, inner_row],
            &mut filament_contract_model::NativeJoinBudget::new(500, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(500).cursor(),
        )
        .expect("both nested rows join");
    let projected = admitted
        .project_exact_type(
            &outer,
            &identities,
            &mut filament_contract_model::NativeJoinBudget::new(500, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(500).cursor(),
        )
        .expect("iterative nested projection");
    assert_eq!(projected.value_type(), &outer_type);
    let without_inner = SelectedExactIdentities::empty()
        .with_source_collection_rows(
            &admitted,
            [SelectedSourceCollectionRow {
                structural_node: outer.clone(),
                base_node: outer.clone(),
                key_node: None,
                element_node: inner.clone(),
                value_type: outer_type,
            }],
            &mut filament_contract_model::NativeJoinBudget::new(500, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(500).cursor(),
        )
        .expect("outer structural row joins alone");
    let refusal = admitted
        .project_exact_type(
            &outer,
            &without_inner,
            &mut filament_contract_model::NativeJoinBudget::new(500, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(500).cursor(),
        )
        .expect_err("reached inner row required");
    assert_eq!(
        refusal.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    assert_eq!(refusal.at.as_deref(), Some(&inner));
}

/// A selected record with an unread field, object, and tuple for complete joins.
pub(crate) fn complete_witness_model_wire() -> (Value, Value) {
    let tuple = orders("Pair");
    let mut selected = document(vec![
        typed_object(
            "Receipt",
            "record",
            &[],
            &[
                field("count", "ix://filament/native/Boolean"),
                field("pair", &orders("Pair")),
                field("distance", "ix://filament/unit/Example/Metre"),
            ],
        ),
        object("Node", &[], &[]),
        json!({"identity":tuple,"displayName":"Pair", "kind":{"module":IDENTITY,"name":"tuple"},
            "positions":[{"identity":format!("{tuple}/p0"),"typeRef":"ix://filament/native/Boolean"}]}),
    ]);
    for (name, meaning) in [
        ("record", "filament.meaning.model.record-value-type/v1"),
        ("tuple", "filament.meaning.model.tuple-value-type/v1"),
    ] {
        selected["constructs"].as_array_mut().unwrap().push(json!({
            "kind":{"module":IDENTITY,"name":name},"construct":{"meaning":meaning}
        }));
    }
    let (wire, _, _) = package(
        &selected,
        &[
            ("Receipt", "record_value_type"),
            ("Node", OBJECT),
            ("Pair", "tuple_value_type"),
        ],
        &[],
    );
    (wire, selected)
}

pub(crate) fn complete_witness_model_rows(
    package: &CheckedPackageV2,
) -> (
    Vec<SelectedExactDeclarationRow>,
    Vec<SelectedExactFieldRow>,
    Vec<SelectedTupleDeclarationRow>,
) {
    let id = |original: &str| {
        package.resolved_graph().nodes.iter().find(|node| matches!(&node.owner, Some(filament_contract_model::CheckedNodeOwner::Model { identity, node }) if identity.as_ref() == IDENTITY && node.as_ref() == original)).unwrap().node_id.clone()
    };
    let record_key = NodeKey::new(
        "complete-stage",
        vec![PathSegment::Text("Receipt".into())],
        0,
    )
    .unwrap();
    let record_id = id(&orders("Receipt"));
    let declarations = vec![
        SelectedExactDeclarationRow::new(
            record_id.clone(),
            IDENTITY,
            SelectedExactDeclarationForm::RecordValueType,
            orders("Receipt"),
            SelectedExactIdentity::Record(record_key.clone()),
        ),
        SelectedExactDeclarationRow::new(
            id(&orders("Node")),
            IDENTITY,
            SelectedExactDeclarationForm::ObjectType,
            orders("Node"),
            SelectedExactIdentity::Object(EffectiveId::new(
                None,
                OriginalDeclarationKey::new(IDENTITY, orders("Node")),
            )),
        ),
    ];
    let fields = ["count", "pair", "distance"]
        .into_iter()
        .map(|name| {
            SelectedExactFieldRow::new(
                record_id.clone(),
                IDENTITY,
                orders("Receipt"),
                format!("{}/{name}", orders("Receipt")),
                MemberId::new(MemberOwner::Node(record_key.clone()), name).unwrap(),
            )
        })
        .collect();
    let tuples = vec![SelectedTupleDeclarationRow::new(
        id(&orders("Pair")),
        IDENTITY,
        orders("Pair"),
        NodeKey::new("complete-stage", vec![PathSegment::Text("Pair".into())], 0).unwrap(),
    )];
    (declarations, fields, tuples)
}

#[trace("TC-467", "FR-352-AC-22", "FR-352-AC-28", "FR-352-AC-29")]
#[test]
fn complete_identity_witness_reuses_checked_private_channels_for_runtime_projection() {
    use filament_contract_model::{CheckedNodeOwner, SelectedSourceUnitRow};
    let (mut wire, document) = complete_witness_model_wire();
    let unit_wire = nominal_package(
        &crate::support::checked_package::nominal_fixture_members()
            .into_iter()
            .skip(2)
            .collect::<Vec<_>>(),
    );
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .unwrap()
        .extend(
            unit_wire["semantic_graph"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .cloned(),
        );
    settle(&mut wire);
    let evidence = evidence_with_document(&wire, IDENTITY, &document);
    let package = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("complete private-channel fixture admits: {other:?}"),
    };
    let (declarations, fields, tuples) = complete_witness_model_rows(&package);
    let units: Vec<_> = package
        .resolved_graph()
        .nodes
        .iter()
        .filter(|node| node.semantic_form.as_ref() == "unit")
        .map(|node| {
            let CheckedNodeOwner::Source {
                authority,
                identity,
            } = node.owner.as_ref().unwrap()
            else {
                panic!("source unit");
            };
            SelectedSourceUnitRow::new(
                node.node_id.clone(),
                authority.clone(),
                identity.clone(),
                node.declaration.as_ref().unwrap().qualified_name.clone(),
                UnitId::Declared(
                    NodeKey::new("complete-stage", vec![PathSegment::Text("Metre".into())], 0)
                        .unwrap(),
                ),
            )
        })
        .collect();
    let mut budget = filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let witness = SelectedExactIdentities::from_stage_rows(
        &package,
        declarations,
        fields,
        &mut budget,
        &mut budget_account.cursor(),
    )
    .unwrap()
    .with_admitted_type_rows(
        &package,
        &tuples,
        &units,
        &mut budget,
        &mut budget_account.cursor(),
    )
    .unwrap()
    .validate_and_rebind(&package, &mut budget, &mut budget_account.cursor())
    .unwrap();
    let view = package
        .project_selected_type_declarations(
            &witness,
            &tuples,
            &units,
            &mut budget,
            &mut budget_account.cursor(),
        )
        .unwrap();
    assert_eq!(view.records().len(), 1);
    assert_eq!(view.tuples().len(), 1);
    assert_eq!(view.objects().len(), 1);
    assert_eq!(view.units().len(), 1);
    assert_eq!(view.tuples()[0].node_key(), &tuples[0].node_key);
    assert_eq!(view.units()[0].unit_id, units[0].unit_id);
    assert_eq!(
        witness.validate_and_rebind(&package.clone(), &mut budget, &mut budget_account.cursor()),
        Ok(witness.clone())
    );
}

#[trace("TC-467", "FR-352-AC-23", "FR-352-AC-26")]
#[test]
fn complete_identity_witness_collection_helper_base_is_not_an_independent_obligation() {
    let build = |independent: bool, metadata_only: bool| {
        let mut fields =
            vec![field("bounded", "ix://filament/native/Integer").many((0, Some(3), true, false))];
        let mut reads = vec![Read {
            owner: "Collect",
            field: "bounded",
            ty: Ty::Collection(Kind::Sequence, Box::new(Ty::Integer), Some((0, 3))),
        }];
        if independent {
            fields
                .push(field("plain", "ix://filament/native/Integer").many((0, None, true, false)));
            reads.push(Read {
                owner: "Collect",
                field: "plain",
                ty: Ty::Collection(Kind::Sequence, Box::new(Ty::Integer), None),
            });
        }
        let selected = document(vec![object("Collect", &[], &fields)]);
        let (mut wire, evidence, _) = package(&selected, &[("Collect", OBJECT)], &reads);
        if metadata_only {
            let base = wire["semantic_graph"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|node| node["semantic_form"] == "sequence")
                .unwrap()["node_id"]
                .clone();
            let object = wire["semantic_graph"]["nodes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|node| node["semantic_form"] == "object_type")
                .unwrap();
            object["dependencies"].as_array_mut().unwrap().push(base);
            settle(&mut wire);
        }
        let admitted = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
            CheckedPackageV2ReadResult::Admitted(package) => *package,
            other => panic!("helper-base control admits: {other:?}"),
        };
        let base = admitted
            .resolved_graph()
            .nodes
            .iter()
            .find(|node| node.semantic_form.as_ref() == "sequence")
            .unwrap()
            .node_id
            .clone();
        let bounded = admitted
            .resolved_graph()
            .nodes
            .iter()
            .find(|node| node.semantic_form.as_ref() == "collection_bounds")
            .unwrap()
            .node_id
            .clone();
        let element = admitted
            .resolved_graph()
            .nodes
            .iter()
            .find(|node| node.semantic_form.as_ref() == "integer")
            .unwrap()
            .node_id
            .clone();
        let row = SelectedSourceCollectionRow {
            structural_node: bounded,
            base_node: base,
            key_node: None,
            element_node: element,
            value_type: ValueType::collection(CollectionType::new(
                CollectionKind::Sequence,
                ValueType::Integer,
                Some(CardinalityBound::new(0, 3).unwrap()),
            )),
        };
        let declaration = SelectedExactDeclarationRow::new(
            admitted
                .resolved_graph()
                .nodes
                .iter()
                .find(|node| node.semantic_form.as_ref() == "object_type")
                .unwrap()
                .node_id
                .clone(),
            IDENTITY,
            SelectedExactDeclarationForm::ObjectType,
            orders("Collect"),
            SelectedExactIdentity::Object(EffectiveId::new(
                None,
                OriginalDeclarationKey::new(IDENTITY, orders("Collect")),
            )),
        );
        let mut budget = filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX);
        let mut budget_account =
            filament_contract_model::test_support::read_account_with_work(budget.work_limit());
        let witness = SelectedExactIdentities::from_stage_rows(
            &admitted,
            [declaration],
            [],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .unwrap()
        .with_source_collection_rows(
            &admitted,
            [row.clone()],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .unwrap();
        (admitted, witness, row)
    };
    for metadata_only in [false, true] {
        let (package, witness, _) = build(false, metadata_only);
        assert_eq!(
            witness.validate_and_rebind(
                &package,
                &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor()
            ),
            Ok(witness.clone()),
            "a helper or dependency-only edge is not an independent type use"
        );
    }
    let (package, witness, bounded) = build(true, false);
    let refusal = witness
        .validate_and_rebind(
            &package,
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        refusal.code,
        ExactTypeProjectionErrorCode::IncompleteIdentityWitness
    );
    assert_eq!(refusal.at.as_deref(), Some(&bounded.base_node));
    let plain = SelectedSourceCollectionRow {
        structural_node: bounded.base_node.clone(),
        base_node: bounded.base_node,
        key_node: None,
        element_node: bounded.element_node,
        value_type: ValueType::collection(CollectionType::new(
            CollectionKind::Sequence,
            ValueType::Integer,
            None,
        )),
    };
    let complete = witness
        .with_source_collection_rows(
            &package,
            [plain],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap();
    assert_eq!(
        complete.validate_and_rebind(
            &package,
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor()
        ),
        Ok(complete.clone())
    );
}

#[trace("TC-467", "FR-352-AC-23", "FR-352-AC-28")]
#[test]
fn complete_identity_witness_refuses_unemitted_and_unsupported_selected_identity_types() {
    let selected = document(vec![
        object("Present", &[], &[]),
        object("Unread", &[], &[]),
    ]);
    let package = admit(&selected, &[("Present", OBJECT)], &[]);
    let row = SelectedExactDeclarationRow::new(
        declaration_id("Present"),
        IDENTITY,
        SelectedExactDeclarationForm::ObjectType,
        orders("Present"),
        SelectedExactIdentity::Object(EffectiveId::new(
            None,
            OriginalDeclarationKey::new(IDENTITY, orders("Present")),
        )),
    );
    let witness = SelectedExactIdentities::from_stage_rows(
        &package,
        [row],
        [],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .unwrap();
    let error = witness
        .validate_and_rebind(
            &package,
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::UnresolvedSelectedDeclaration
    );
    let root = &package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| node.semantic_form.as_ref() == "model_root")
        .unwrap()
        .node_id;
    assert_eq!(error.at.as_deref(), Some(root));
    let mut selected = document(vec![process(
        "Flow",
        &[],
        &[field("n", "ix://filament/native/Integer")],
    )]);
    selected["constructs"].as_array_mut().unwrap().push(json!({"kind":{"module":IDENTITY,"name":"process"},"construct":{"meaning":"filament.meaning.model.process/v1"}}));
    let package = admit(&selected, &[("Flow", "process")], &[]);
    let id = &package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| node.semantic_form.as_ref() == "process")
        .unwrap()
        .node_id;
    let empty = SelectedExactIdentities::empty();
    assert_eq!(
        package
            .project_exact_type(
                id,
                &empty,
                &mut filament_contract_model::NativeJoinBudget::new(10_000, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(10_000).cursor(),
            )
            .unwrap_err()
            .code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    let error = empty
        .validate_and_rebind(
            &package,
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    assert_eq!(error.at.as_deref(), Some(id));
}

/// A strict reader-admitted record with an unread field and a model unit.
fn complete_review_model_unit(original: &str, extra_nodes: usize) -> CheckedPackageV2 {
    let mut selected = document(vec![typed_object(
        "Receipt",
        "record",
        &[],
        &[field("count", "ix://filament/native/Boolean")],
    )]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind":{"module":IDENTITY,"name":"record"},
        "construct":{"meaning":"filament.meaning.model.record-value-type/v1"}
    }));
    let dimension_original = "ix://acme/orders/dimension/Time";
    selected["dimensions"] =
        json!([{"identity":dimension_original,"name":"Time","base":true,"terms":[]}]);
    selected["units"] = json!([{"identity":original,"name":"second","dimension":dimension_original,"scale":"1","offset":"0"}]);
    let (mut wire, _, _) = package(&selected, &[("Receipt", "record_value_type")], &[]);
    let dimension = structural_id(
        IDENTITY,
        vec![
            json!("scalar_type"),
            json!("dimension"),
            json!(dimension_original),
        ],
        0,
    );
    let unit = structural_id(
        IDENTITY,
        vec![json!("scalar_type"), json!("unit"), json!(original)],
        0,
    );
    let nodes = wire["semantic_graph"]["nodes"].as_array_mut().unwrap();
    for (id, form, original, ty) in [
        (&dimension, "dimension", dimension_original, &dimension),
        (&unit, "unit", original, &dimension),
    ] {
        nodes.push(
            json!({"node_id":id,"schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"scalar_type","semantic_form":form,"semantic_type":ty,"dependencies":if form == "unit" { vec![dimension.clone()] } else { vec![] },
            "occurrences":[{"role":"generated","ordinal":0}],
            "owner":{"kind":"model","identity":IDENTITY,"node":original},"body":empty()}),
        );
    }
    for i in 0..extra_nodes {
        let id = format!("review-unrelated-{i}");
        nodes.push(wire_node(&id, "scalar_type", "boolean", &id, &[], empty()));
    }
    settle(&mut wire);
    let evidence = evidence_with_document(&wire, IDENTITY, &selected);
    match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("complete review model unit fixture must admit: {other:?}"),
    }
}

#[trace("TC-467", "FR-352-AC-26")]
#[test]
fn complete_identity_witness_missing_model_unit_precedes_unread_field() {
    let unit_original = "ix://acme/orders/unit/second";
    let package = complete_review_model_unit(unit_original, 0);
    let record = package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| node.semantic_form.as_ref() == "record_value_type")
        .unwrap()
        .node_id
        .clone();
    let unit = package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| node.semantic_form.as_ref() == "unit")
        .unwrap()
        .node_id
        .clone();
    let witness = SelectedExactIdentities::from_stage_rows(
        &package,
        [SelectedExactDeclarationRow::new(
            record,
            IDENTITY,
            SelectedExactDeclarationForm::RecordValueType,
            orders("Receipt"),
            SelectedExactIdentity::Record(
                NodeKey::new(
                    "complete-review",
                    vec![PathSegment::Text("Receipt".into())],
                    0,
                )
                .unwrap(),
            ),
        )],
        [],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .unwrap();
    let error = witness
        .validate_and_rebind(
            &package,
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::IncompleteIdentityWitness
    );
    assert_eq!(error.form.as_deref(), Some("selected_model_unit"));
    assert_eq!(error.at.as_deref(), Some(&unit));
}

#[trace("TC-467", "FR-352-AC-25")]
#[test]
fn complete_identity_witness_precharges_long_model_unit_owner_text() {
    let original = format!("ix://acme/orders/unit/{}", "x".repeat(4096));
    let package = complete_review_model_unit(&original, 0);
    let record_original = orders("Receipt");
    // One selected model; record and unit document obligations; the sole
    // selected declaration is inspected once for each obligation. This is a
    // fixed logical ledger, independent of an ample implementation run.
    let mut prefix = 16 + 5 + 3 * record_original.len() + original.len();
    let mut nodes: Vec<_> = package.resolved_graph().nodes.iter().collect();
    nodes.sort_by(|a, b| a.node_id.cmp(&b.node_id));
    let mut expected_amount = None;
    for node in nodes {
        prefix += 1;
        if let Some(filament_contract_model::CheckedNodeOwner::Model {
            identity,
            node: owner,
        }) = &node.owner
        {
            prefix += identity.len() + IDENTITY.len();
            expected_amount = Some(owner.len() + original.len());
            break;
        }
    }
    let mut budget = filament_contract_model::NativeJoinBudget::new(prefix as u64, u64::MAX);
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let error = SelectedExactIdentities::empty()
        .validate_and_rebind(&package, &mut budget, &mut budget_account.cursor())
        .unwrap_err();
    assert_eq!(error.code, ExactTypeProjectionErrorCode::ExhaustedWork);
    assert!(error.accounting.is_some());
    assert_eq!(
        crate::native_join_budget::projection_charge(&budget, &mut budget_account).work,
        prefix as u64
    );
    assert_eq!(
        error.denied.unwrap().amount,
        expected_amount.unwrap() as u128
    );
}

#[trace("TC-467", "FR-352-AC-25")]
#[test]
fn complete_identity_witness_precharges_every_unrelated_census_candidate() {
    for extra in [0, 64, 256] {
        let selected = document(Vec::new());
        let (mut wire, _, _) = package(&selected, &[], &[]);
        for i in 0..extra {
            let id = format!("unrelated-census-{i}");
            wire["semantic_graph"]["nodes"]
                .as_array_mut()
                .unwrap()
                .push(wire_node(&id, "scalar_type", "boolean", &id, &[], empty()));
        }
        settle(&mut wire);
        let evidence = evidence_with_document(&wire, IDENTITY, &selected);
        let package = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
            CheckedPackageV2ReadResult::Admitted(package) => *package,
            other => panic!("unrelated census fixture admits: {other:?}"),
        };
        // Outer binding and content-stage binding each consume eight;
        // even an empty selected model costs one.
        let mut empty_model = filament_contract_model::NativeJoinBudget::new(16, u64::MAX);
        let mut empty_model_account =
            filament_contract_model::test_support::read_account_with_work(empty_model.work_limit());
        let error = SelectedExactIdentities::empty()
            .validate_and_rebind(
                &package,
                &mut empty_model,
                &mut empty_model_account.cursor(),
            )
            .unwrap_err();
        assert!(error.accounting.is_some());
        assert_eq!(error.denied.unwrap().amount, 1);
        // The next unit-declaration candidate must be paid before node_kind,
        // even when all candidates happen to be unrelated non-units.
        let mut candidate = filament_contract_model::NativeJoinBudget::new(17, u64::MAX);
        let mut candidate_account =
            filament_contract_model::test_support::read_account_with_work(candidate.work_limit());
        let error = SelectedExactIdentities::empty()
            .validate_and_rebind(&package, &mut candidate, &mut candidate_account.cursor())
            .unwrap_err();
        assert_eq!(error.code, ExactTypeProjectionErrorCode::ExhaustedWork);
        assert!(error.accounting.is_some());
        assert_eq!(
            crate::native_join_budget::projection_charge(&candidate, &mut candidate_account).work,
            17
        );
        assert_eq!(error.denied.unwrap().amount, 1);
    }
}

#[trace("TC-467", "FR-352-AC-28", "FR-352-AC-29")]
#[test]
fn complete_identity_witness_tuple_validation_matches_projection() {
    let package = integer_add_control();
    let primitive = package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| node.node_tag.as_ref() == "scalar_type")
        .unwrap()
        .node_id
        .clone();
    let row = SelectedTupleDeclarationRow::new(
        primitive.clone(),
        "nonexistent-document",
        "nonexistent-tuple",
        NodeKey::new("review", vec![PathSegment::Text("Tuple".into())], 0).unwrap(),
    );
    let empty = SelectedExactIdentities::empty();
    let direct = empty
        .with_admitted_type_rows(
            &package,
            std::slice::from_ref(&row),
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap_err();
    let projection = package
        .project_selected_type_declarations(
            &empty,
            &[row],
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        direct.code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
    assert_eq!(projection.code, direct.code);
    assert_eq!(projection.at.as_deref(), Some(&primitive));
}

#[test]
#[trace("TC-470", "FR-360-AC-2", "FR-360-AC-3", "FR-360-AC-5")]
fn runtime_two_tuple_indices_activate_the_first_row_after_witness_join() {
    use filament_contract_model::{NativeJoinBudget, NativeJoinLocus, NativeJoinLocusSource};
    let tuple = |name: &str| {
        json!({"identity":orders(name),"displayName":name,
        "kind":{"module":IDENTITY,"name":"tuple"},
        "positions":[{"identity":format!("{}/p0",orders(name)),"typeRef":"ix://filament/native/Boolean"}]})
    };
    let mut selected = document(vec![tuple("First"), tuple("Second")]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind":{"module":IDENTITY,"name":"tuple"},
        "construct":{"meaning":"filament.meaning.model.tuple-value-type/v1"}
    }));
    let package = admit(
        &selected,
        &[
            ("First", "tuple_value_type"),
            ("Second", "tuple_value_type"),
        ],
        &[],
    );
    let rows: Vec<_> = ["First", "Second"]
        .into_iter()
        .map(|name| {
            SelectedTupleDeclarationRow::new(
                serde_json::from_value(node_id(&declaration_key(name, "tuple_value_type")))
                    .unwrap(),
                IDENTITY,
                orders(name),
                NodeKey::new("stage", vec![PathSegment::Text(name.into())], 0).unwrap(),
            )
        })
        .collect();
    let identities = SelectedExactIdentities::empty();
    let mut ample = NativeJoinBudget::new(10_000, u64::MAX);
    let mut ample_account =
        filament_contract_model::test_support::read_account_with_work(ample.work_limit());
    let view = package
        .project_selected_type_declarations(
            &identities,
            &rows,
            &[],
            &mut ample,
            &mut ample_account.cursor(),
        )
        .unwrap();
    assert_eq!(view.tuples().len(), 2);
    assert_eq!(view.tuples()[0].positions(), &[ValueType::Boolean]);
    let measured = crate::native_join_budget::projection_charge(&ample, &mut ample_account);
    let mut saw_first_insertion = false;
    for storage in 0..measured.storage {
        let mut short = NativeJoinBudget::new(measured.work, storage);
        let mut short_account =
            filament_contract_model::test_support::read_account_with_work(short.work_limit());
        let error = package
            .project_selected_type_declarations(
                &identities,
                &rows,
                &[],
                &mut short,
                &mut short_account.cursor(),
            )
            .unwrap_err();
        if error.denied_locus
            == Some(NativeJoinLocus {
                source: NativeJoinLocusSource::TupleRow(0),
                form: "selected_tuple_index",
            })
        {
            assert_eq!(
                error.denied_node(&package, &rows, &[]),
                Some(&rows[0].structural_node)
            );
            assert_eq!(error.denied_locus, short.first_unpaid_locus());
            crate::native_join_budget::assert_projection_stop(
                &short,
                error.denied,
                error.accounting.is_some(),
            );
            assert_eq!(error.code, ExactTypeProjectionErrorCode::ExhaustedStorage);
            saw_first_insertion = true;
            break;
        }
    }
    assert!(
        saw_first_insertion,
        "row zero insertion must follow a successful multirow witness join"
    );
    // Before resolving any declaration identity, its real request ordinal is sufficient.
    let work = u64::try_from(package.resolved_graph().nodes.len()).unwrap();
    let mut before_declaration = NativeJoinBudget::new(work, u64::MAX);
    let mut before_declaration_account =
        filament_contract_model::test_support::read_account_with_work(
            before_declaration.work_limit(),
        );
    let error = package
        .project_selected_type_declarations(
            &identities,
            &rows,
            &[],
            &mut before_declaration,
            &mut before_declaration_account.cursor(),
        )
        .unwrap_err();
    assert_eq!(
        error.denied_locus,
        Some(NativeJoinLocus {
            source: NativeJoinLocusSource::SelectedDeclaration(0),
            form: "selected_declaration_index"
        })
    );
    assert_eq!(error.denied_node(&package, &rows, &[]), None);
    assert_eq!(error.at, None);
    assert_eq!(error.form, None);
    assert_eq!(
        crate::native_join_budget::projection_charge(
            &before_declaration,
            &mut before_declaration_account
        )
        .work,
        work
    );
}

// --- a selected model union reached through every field form ----------------------

/// A selected package declaring the union `Choice { Num(Integer), Nothing }`,
/// a record field, an object field and a tuple position typed by it, plus the
/// Integer read the union's payload node needs in the graph.
/// The payload of the union case `Num`: its type reference, the document types it
/// needs, and (when it is not the Integer scalar) the record field and read that
/// put its nodes in the graph.
struct PayloadForm {
    types: Vec<Value>,
    type_ref: String,
    read: Option<Ty>,
    /// The model unit (its short name) a carried quantity or Duration payload
    /// needs declared, with its Time dimension, in the document and graph.
    unit: Option<&'static str>,
}

impl PayloadForm {
    fn integer() -> Self {
        Self {
            types: Vec::new(),
            type_ref: "ix://filament/native/Integer".into(),
            read: None,
            unit: None,
        }
    }
}

fn integer_node() -> CheckedNodeId {
    serde_json::from_value(node_id("scalar_type/integer")).expect("Integer node")
}

fn union_environment_wire(form: &PayloadForm) -> (Value, Value) {
    let tuple = orders("Pair");
    let choice = orders("Choice");
    let mut receipt_fields = vec![
        field("total", "ix://filament/native/Integer"),
        field("choice", &choice),
    ];
    if form.read.is_some() {
        receipt_fields.push(field("payload", &form.type_ref));
    }
    let mut selected = document(vec![
        json!({"identity":choice,"displayName":"Choice",
        "kind":{"module":IDENTITY,"name":"variant"},
        "variants":[
            {"identity":format!("{choice}/variant/Num"),"name":"Num","payloadType":form.type_ref},
            {"identity":format!("{choice}/variant/Nothing"),"name":"Nothing"}
        ]}),
        typed_object("Receipt", "record", &[], &receipt_fields),
        object("Node", &[], &[field("held", &choice)]),
        json!({"identity":tuple,"displayName":"Pair", "kind":{"module":IDENTITY,"name":"tuple"},
            "positions":[{"identity":format!("{tuple}/p0"),"typeRef":choice}]}),
    ]);
    selected["types"]
        .as_array_mut()
        .unwrap()
        .extend(form.types.iter().cloned());
    for (name, meaning) in [
        ("record", "filament.meaning.model.record-value-type/v1"),
        ("tuple", "filament.meaning.model.tuple-value-type/v1"),
        ("variant", "filament.meaning.model.variant-type/v1"),
    ] {
        selected["constructs"].as_array_mut().unwrap().push(json!({
            "kind":{"module":IDENTITY,"name":name},"construct":{"meaning":meaning}
        }));
    }
    let mut reads = vec![Read {
        owner: "Receipt",
        field: "total",
        ty: Ty::Integer,
    }];
    if let Some(ty) = &form.read {
        reads.push(Read {
            owner: "Receipt",
            field: "payload",
            ty: ty.clone(),
        });
    }
    let (mut wire, _, _) = package(
        &selected,
        &[
            ("Choice", "variant_type"),
            ("Receipt", "record_value_type"),
            ("Node", OBJECT),
            ("Pair", "tuple_value_type"),
        ],
        &reads,
    );
    if let Some(name) = form.unit {
        declare_model_unit(&mut selected, &mut wire, name);
    }
    (wire, selected)
}

/// Declares the model unit `name` (and its Time dimension) in `selected` and as
/// model-owned nodes of `wire`.
fn declare_model_unit(selected: &mut Value, wire: &mut Value, name: &str) {
    let dimension = "ix://acme/orders/dimension/Time";
    let original = orders_unit(name);
    selected["dimensions"] = json!([{"identity":dimension,"name":"Time","base":true,"terms":[]}]);
    selected["units"] = json!([{
        "identity":original,"name":name,"dimension":dimension,"scale":"1","offset":"0"
    }]);
    let dimension_id = structural_id(
        IDENTITY,
        vec![json!("scalar_type"), json!("dimension"), json!(dimension)],
        0,
    );
    let unit_id = structural_id(
        IDENTITY,
        vec![json!("scalar_type"), json!("unit"), json!(original)],
        0,
    );
    let nodes = wire["semantic_graph"]["nodes"].as_array_mut().unwrap();
    for (id, semantic, owner, dependencies) in [
        (&dimension_id, "dimension", dimension, vec![]),
        (
            &unit_id,
            "unit",
            original.as_str(),
            vec![dimension_id.clone()],
        ),
    ] {
        nodes.push(json!({
            "node_id":id,"schema_version":"filament.checked-semantic-graph/v2",
            "node_tag":"scalar_type","semantic_form":semantic,
            "semantic_type":dimension_id,"dependencies":dependencies,
            "occurrences":[{"role":"generated","ordinal":0}],
            "owner":{"kind":"model","identity":IDENTITY,"node":owner},"body":empty()
        }));
    }
    settle(wire);
}

/// A bounded Rational value type (numerator -3..7, denominator 1..12), declared
/// with `unit` when it is a carried quantity.
fn rational_value_type(short: &str, unit: Option<String>) -> Value {
    let mut declared = value_type(short, "rational", None);
    let identity = orders(short);
    declared["constraints"] = json!([
        ("minNumerator", -3),
        ("maxNumerator", 7),
        ("minDenominator", 1),
        ("maxDenominator", 12)
    ]
    .map(|(keyword, value)| json!({
        "identity": format!("{identity}/constraint/{keyword}"),
        "appliesTo": identity,
        "diagnosticCode": format!("acme.orders.RATIO_{}", keyword.to_ascii_uppercase()),
        "keyword": keyword,
        "operands": {"value": value}
    })));
    if let Some(unit) = unit {
        declared["unit"] = json!(unit);
    }
    declared
}

/// The model-owned declaration identity of the unit `name`.
fn orders_unit(name: &str) -> String {
    format!("ix://acme/orders/unit/{name}")
}

/// The public unit reference a document type or field names `name` by.
fn public_unit(name: &str) -> String {
    format!("ix://filament/unit/acme/orders/{name}")
}

/// The structural node key of the model unit `name`, as a read names it.
fn unit_key(name: &str) -> String {
    format!("model:scalar_type:unit:{}", orders_unit(name))
}

fn read_union_environment(form: &PayloadForm) -> CheckedPackageV2ReadResult {
    let (wire, selected) = union_environment_wire(form);
    let evidence = evidence_with_document(&wire, IDENTITY, &selected);
    read_with(&wire, &evidence, CheckedPackageReadLimits::bounded())
}

fn admit_union_environment(form: &PayloadForm) -> CheckedPackageV2 {
    match read_union_environment(form) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("the union environment admits: {other:?}"),
    }
}

struct UnionEnvironmentRows {
    declarations: Vec<SelectedExactDeclarationRow>,
    fields: Vec<SelectedExactFieldRow>,
    tuples: Vec<SelectedTupleDeclarationRow>,
    unions: Vec<filament_contract_model::SelectedModelUnionRow>,
    handle: NodeKey,
}

fn union_environment_rows(
    package: &CheckedPackageV2,
    payload_node: CheckedNodeId,
    num_original: ValueType,
    extra_field: bool,
) -> UnionEnvironmentRows {
    use filament_contract_model::{
        SelectedModelUnionCaseRow, SelectedModelUnionPayload, SelectedModelUnionRow,
    };
    let id = |original: &str| {
        package
            .resolved_graph()
            .nodes
            .iter()
            .find(|node| matches!(&node.owner, Some(filament_contract_model::CheckedNodeOwner::Model { identity, node }) if identity.as_ref() == IDENTITY && node.as_ref() == original))
            .expect("a selected declaration")
            .node_id
            .clone()
    };
    let key = |name: &str| {
        NodeKey::new("complete-stage", vec![PathSegment::Text(name.into())], 0).unwrap()
    };
    let record_id = id(&orders("Receipt"));
    let declarations = vec![
        SelectedExactDeclarationRow::new(
            record_id.clone(),
            IDENTITY,
            SelectedExactDeclarationForm::RecordValueType,
            orders("Receipt"),
            SelectedExactIdentity::Record(key("Receipt")),
        ),
        SelectedExactDeclarationRow::new(
            id(&orders("Node")),
            IDENTITY,
            SelectedExactDeclarationForm::ObjectType,
            orders("Node"),
            SelectedExactIdentity::Object(EffectiveId::new(
                None,
                OriginalDeclarationKey::new(IDENTITY, orders("Node")),
            )),
        ),
    ];
    let names: &[&str] = if extra_field {
        &["total", "choice", "payload"]
    } else {
        &["total", "choice"]
    };
    let fields = names
        .iter()
        .copied()
        .map(|name| {
            SelectedExactFieldRow::new(
                record_id.clone(),
                IDENTITY,
                orders("Receipt"),
                format!("{}/{name}", orders("Receipt")),
                MemberId::new(MemberOwner::Node(key("Receipt")), name).unwrap(),
            )
        })
        .collect();
    let tuples = vec![SelectedTupleDeclarationRow::new(
        id(&orders("Pair")),
        IDENTITY,
        orders("Pair"),
        key("Pair"),
    )];
    let choice = orders("Choice");
    let settled = key("Choice");
    let handle = NodeKey::new(
        "complete-stage",
        vec![PathSegment::Text("Choice-handle".into())],
        0,
    )
    .unwrap();
    let member = |name: &str| {
        filament_exact::UnionMember::from_admitted(settled.clone(), name).expect("a sealed member")
    };
    let unions = vec![SelectedModelUnionRow {
        structural_node: id(&choice),
        selected_document: IDENTITY.into(),
        type_handle: handle.clone(),
        settled_key: settled.clone(),
        cases: vec![
            SelectedModelUnionCaseRow {
                rank: 0,
                position: 1,
                name: "Nothing".into(),
                original_case: OriginalDeclarationKey::new(
                    IDENTITY,
                    format!("{choice}/variant/Nothing"),
                ),
                member: member("Nothing"),
                payload: SelectedModelUnionPayload::None,
            },
            SelectedModelUnionCaseRow {
                rank: 1,
                position: 0,
                name: "Num".into(),
                original_case: OriginalDeclarationKey::new(
                    IDENTITY,
                    format!("{choice}/variant/Num"),
                ),
                member: member("Num"),
                payload: SelectedModelUnionPayload::Data {
                    node: payload_node,
                    original_type: num_original,
                },
            },
        ],
    }];
    UnionEnvironmentRows {
        declarations,
        fields,
        tuples,
        unions,
        handle,
    }
}

fn union_witness_before_union_rows(
    package: &CheckedPackageV2,
    rows: &UnionEnvironmentRows,
    budget: &mut filament_contract_model::NativeJoinBudget,
    cursor: &mut filament_exact::accounting_v2::Cursor<'_>,
) -> SelectedExactIdentities {
    SelectedExactIdentities::from_stage_rows(
        package,
        rows.declarations.clone(),
        rows.fields.clone(),
        budget,
        cursor,
    )
    .expect("declaration and field rows join")
    .with_admitted_type_rows(package, &rows.tuples, &[], budget, cursor)
    .expect("the tuple row joins")
}

/// A model union typed record field, object field and tuple position project
/// to the union's type handle through the full join, and the complete witness
/// of that environment rebinds.
#[trace("FR-352-AC-35", "FR-352-AC-37")]
#[test]
fn a_model_union_in_a_record_field_an_object_field_and_a_tuple_position_projects_its_handle() {
    use filament_contract_model::ModelUnionScope;
    let package = admit_union_environment(&PayloadForm::integer());
    let rows = union_environment_rows(&package, integer_node(), ValueType::Integer, false);
    let mut budget = filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let witness =
        union_witness_before_union_rows(&package, &rows, &mut budget, &mut budget_account.cursor())
            .with_model_union_rows(
                &package,
                &rows.tuples,
                &rows.unions,
                ModelUnionScope::Full,
                &mut budget,
                &mut budget_account.cursor(),
            )
            .expect("the union row joins in the complete environment");
    let handle = ValueType::Composite(rows.handle.clone());
    let view = package
        .project_selected_type_declarations(
            &witness,
            &rows.tuples,
            &[],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .expect("the complete environment projects");
    assert_eq!(view.unions().len(), 1);
    assert_eq!(view.unions()[0].type_handle, rows.handle);
    // The record field.
    let record_fields = view.records()[0].view().fields();
    let choice = record_fields
        .iter()
        .find(|field| field.name() == "choice")
        .expect("the record's union field");
    assert_eq!(choice.value_type(), &handle);
    let total = record_fields
        .iter()
        .find(|field| field.name() == "total")
        .expect("the record's Integer field");
    assert_eq!(total.value_type(), &ValueType::Integer);
    // The object field retains its admitted field identity and presence.
    let object = view
        .objects()
        .iter()
        .find(|object| object.original_identity() == orders("Node"))
        .expect("the selected object");
    let held = object
        .fields()
        .iter()
        .find(|field| field.name() == "held")
        .expect("the object's union field");
    assert_eq!(held.original_identity(), format!("{}/held", orders("Node")));
    assert_eq!(held.value_type(), &handle);
    assert_eq!(held.presence(), Presence::Required);
    // The tuple position, by its author order.
    let pair = view
        .tuples()
        .iter()
        .find(|tuple| tuple.original_identity() == orders("Pair"))
        .expect("the selected tuple");
    assert_eq!(pair.positions(), std::slice::from_ref(&handle));
    // Without the union row none of the three can be projected.
    let missing = package
        .project_selected_type_declarations(
            &union_witness_before_union_rows(
                &package,
                &rows,
                &mut budget,
                &mut budget_account.cursor(),
            ),
            &rows.tuples,
            &[],
            &mut budget,
            &mut budget_account.cursor(),
        )
        .expect_err("a union-typed field needs the union row");
    assert_eq!(
        missing.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    // Positive full rebind of the complete witness: nothing is missing.
    let rebound = witness
        .validate_and_rebind(&package, &mut budget, &mut budget_account.cursor())
        .expect("the complete witness rebinds");
    assert_eq!(rebound.model_union_rows().count(), 1);
    assert_eq!(rebound.model_tuple_rows().count(), 1);
    assert_eq!(rebound, witness);
}

/// Every other family complete, only the union row missing: the rebind refuses
/// at the union completeness stage, at the union's own node, and leaves the
/// receiver as it was; the same environment with the union row rebinds.
#[trace("FR-352-AC-37")]
#[test]
fn a_witness_missing_only_the_union_row_is_refused_at_the_union_completeness_stage() {
    use filament_contract_model::ModelUnionScope;
    let package = admit_union_environment(&PayloadForm::integer());
    let rows = union_environment_rows(&package, integer_node(), ValueType::Integer, false);
    let mut budget = filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX);
    let mut budget_account =
        filament_contract_model::test_support::read_account_with_work(budget.work_limit());
    let without_union =
        union_witness_before_union_rows(&package, &rows, &mut budget, &mut budget_account.cursor());
    let before = without_union.clone();
    let refusal = without_union
        .validate_and_rebind(&package, &mut budget, &mut budget_account.cursor())
        .expect_err("a witness without the union row is incomplete");
    let choice: CheckedNodeId =
        serde_json::from_value(node_id(&declaration_key("Choice", "variant_type")))
            .expect("the union node");
    assert_eq!(
        refusal.code,
        ExactTypeProjectionErrorCode::IncompleteIdentityWitness
    );
    assert_eq!(refusal.at.as_deref(), Some(&choice));
    assert_eq!(refusal.requested.as_deref(), Some(&choice));
    assert_eq!(refusal.form.as_deref(), Some("selected_model_union"));
    assert_eq!(without_union, before, "the receiver is unchanged");
    assert_eq!(without_union.model_union_rows().count(), 0);
    // The same stage with the union row joined is complete.
    let complete = without_union
        .with_model_union_rows(
            &package,
            &rows.tuples,
            &rows.unions,
            ModelUnionScope::Full,
            &mut budget,
            &mut budget_account.cursor(),
        )
        .expect("the union row joins");
    assert!(complete
        .validate_and_rebind(&package, &mut budget, &mut budget_account.cursor())
        .is_ok());
}

/// Each payload form listed here is admitted by the strict reader as a union
/// payload through a real document, graph and production union join: integer
/// range, profiled text, rational range, option, Float32, Float64, Bytes,
/// JsonObject, carried quantity (a Rational with a model unit) and Duration (the
/// model's `s` unit). The retained payload carries the form's Exact type, the same
/// type the record field of that declared type projects, and a witness naming a
/// wrong type (another bound, profile, width, unit or kind) is refused at the
/// payload's original type. A collection declaration is refused at intake;
/// A clock-place reference payload joins with no identity row and is Exact
/// `ClockReference`; an object-reference payload is `Reference(EffectiveId)`;
/// each refuses the other's type as its witness. Clock and map payloads are
/// outside this test.
#[trace(
    "FR-352-AC-32",
    "FR-352-AC-34",
    "FR-352-AC-38",
    "FR-352-AC-39",
    "FR-352-AC-40",
    "FR-352-AC-41",
    "FR-352-AC-42",
    "FR-352-AC-43",
    "FR-352-AC-44",
    "FR-352-AC-45",
    "FR-352-AC-46",
    "TC-494"
)]
#[test]
fn every_strict_admitted_non_scalar_payload_form_joins_and_each_wrong_witness_is_refused() {
    use filament_contract_model::{ModelUnionScope, SelectedModelUnionPayload};
    use filament_exact::{
        CarriedQuantityType, FloatType, IeeeWidth, IntegerInterval, QuantityCarrier,
        RationalDomain, TextProfile, TextType,
    };
    use std::sync::Arc;
    let interval = |lower: i64, upper: i64| {
        IntegerInterval::new(Integer::from(lower), Integer::from(upper)).expect("an interval")
    };
    let mut code = value_type("Code", "string", None);
    code["constraints"] = json!([
        {"keyword":"minLength", "operands":{"value":0}},
        {"keyword":"maxLength", "operands":{"value":64}},
        {"keyword":"format", "operands":{"name":"text-profile:nfc"}}
    ]);
    let mut ratio = value_type("Ratio", "rational", None);
    let ratio_identity = orders("Ratio");
    ratio["constraints"] = json!([
        ("minNumerator", -3),
        ("maxNumerator", 7),
        ("minDenominator", 1),
        ("maxDenominator", 12)
    ]
    .map(|(keyword, value)| json!({
        "identity": format!("{ratio_identity}/constraint/{keyword}"),
        "appliesTo": ratio_identity,
        "diagnosticCode": format!("acme.orders.RATIO_{}", keyword.to_ascii_uppercase()),
        "keyword": keyword,
        "operands": {"value": value}
    })));
    let integer = "ix://filament/native/Integer";
    let forms = [
        (
            "integer_range",
            vec![thousand_type()],
            orders("Thousand"),
            Ty::Range(0, 1000),
            ValueType::Int(interval(0, 1000)),
        ),
        (
            "text_bounds",
            vec![code],
            orders("Code"),
            Ty::TextBounds(0, 64, "nfc".into()),
            ValueType::Text(
                TextType::new(0, 64, TextProfile::from_code("nfc").expect("a profile"))
                    .expect("a text type"),
            ),
        ),
        (
            "rational_range",
            vec![ratio],
            orders("Ratio"),
            Ty::RationalRange(-3, 7, 1, 12),
            ValueType::Rational(
                RationalDomain::new(interval(-3, 7), interval(1, 12)).expect("a rational domain"),
            ),
        ),
        (
            "option",
            vec![json!({"identity": orders("Opt"), "kind": "option", "inner": integer})],
            orders("Opt"),
            Ty::Option(Box::new(Ty::Integer)),
            ValueType::option(ValueType::Integer),
        ),
        (
            "sequence",
            vec![json!({"identity": orders("Seq"), "kind": "sequence", "items": integer})],
            orders("Seq"),
            Ty::Collection(Kind::Sequence, Box::new(Ty::Integer), None),
            ValueType::collection(CollectionType::new(
                CollectionKind::Sequence,
                ValueType::Integer,
                None,
            )),
        ),
    ];
    let rational_decl = rational_value_type;
    let domain = |numerator_max: i64| {
        RationalDomain::new(interval(-3, numerator_max), interval(1, 12))
            .expect("a rational domain")
    };
    // The declared unit's own Exact identity, stated here and not derived from
    // the projection under test.
    let unit_exact = |name: &str| {
        UnitId::declared(
            NodeKey::new("checked", vec![PathSegment::Text(name.into())], 0).expect("a unit key"),
        )
    };
    let float = |width: IeeeWidth| ValueType::Float(FloatType::exact(width));
    let extra = [
        (
            "float32",
            vec![],
            format!("{NATIVE}Float32"),
            Ty::Float32,
            None,
            float(IeeeWidth::Binary32),
            float(IeeeWidth::Binary64),
        ),
        (
            "float64",
            vec![],
            format!("{NATIVE}Float64"),
            Ty::Float64,
            None,
            float(IeeeWidth::Binary64),
            float(IeeeWidth::Binary32),
        ),
        (
            "bytes",
            vec![],
            format!("{NATIVE}Bytes"),
            Ty::Bytes,
            None,
            ValueType::Bytes,
            ValueType::JsonObject,
        ),
        (
            "json_object",
            vec![],
            format!("{NATIVE}JsonObject"),
            Ty::JsonObject,
            None,
            ValueType::JsonObject,
            ValueType::Bytes,
        ),
        (
            "carried_quantity",
            vec![rational_decl("Dist", Some(public_unit("second")))],
            orders("Dist"),
            Ty::CarriedRational(
                unit_key("second"),
                Box::new(Ty::RationalRange(-3, 7, 1, 12)),
            ),
            Some("second"),
            ValueType::CarriedQuantity(Arc::new(CarriedQuantityType::new(
                unit_exact("second"),
                QuantityCarrier::Rational(domain(7)),
            ))),
            // The same unit with a wider carrier domain is another type.
            ValueType::CarriedQuantity(Arc::new(CarriedQuantityType::new(
                unit_exact("second"),
                QuantityCarrier::Rational(domain(8)),
            ))),
        ),
        (
            "clock_reference",
            vec![json!({
                "identity": orders("ClockRef"),
                "kind": "reference",
                "target": format!("{NATIVE}Clock")
            })],
            orders("ClockRef"),
            Ty::ClockReference,
            None,
            ValueType::ClockReference,
            // An object reference is another type, never a clock-place reference.
            ValueType::Reference(EffectiveId::new(
                None,
                OriginalDeclarationKey::new(IDENTITY, orders("Node")),
            )),
        ),
        (
            "object_type",
            vec![],
            orders("Node"),
            Ty::Reference(declaration_key("Node", OBJECT)),
            None,
            ValueType::Reference(EffectiveId::new(
                None,
                OriginalDeclarationKey::new(IDENTITY, orders("Node")),
            )),
            // The clock-reference type is wrong for an object-reference payload.
            ValueType::ClockReference,
        ),
        (
            "unit",
            vec![],
            format!("{NATIVE}Duration"),
            Ty::Quantity(unit_key("s")),
            Some("s"),
            ValueType::Quantity(unit_exact("s")),
            ValueType::Quantity(unit_exact("other")),
        ),
    ];
    // A wrong witness of the same kind: another bound or profile, never a
    // different kind, so a bounds or profile defect is what it can expose.
    let text = |upper: u64, profile: &str| {
        ValueType::Text(
            TextType::new(
                0,
                upper,
                TextProfile::from_code(profile).expect("a profile"),
            )
            .expect("a text type"),
        )
    };
    let forms = forms
        .into_iter()
        .map(|(node_form, types, type_ref, read, expected)| {
            let wrong = match node_form {
                "integer_range" => ValueType::Int(interval(0, 999)),
                "text_bounds" => text(65, "nfc"),
                "rational_range" => ValueType::Rational(domain(8)),
                _ => ValueType::option(ValueType::Boolean),
            };
            (node_form, types, type_ref, read, None, expected, wrong)
        })
        .chain(extra);
    let mut refused = 0;
    for (node_form, types, type_ref, read, unit, expected, wrong) in forms {
        let form = PayloadForm {
            types,
            type_ref,
            read: Some(read),
            unit,
        };
        let package = match read_union_environment(&form) {
            CheckedPackageV2ReadResult::Admitted(package) => *package,
            CheckedPackageV2ReadResult::Refused(refusal) => {
                // A collection declaration is not an admitted union payload.
                assert_eq!(node_form, "sequence", "{refusal:?}");
                assert_eq!(
                    refusal.code,
                    CheckedPackageRefusalCode::UnsupportedConstruct
                );
                assert_eq!(
                    refusal.cause,
                    Some(CheckedPackageRefusalCause::DeclarationForm)
                );
                assert_eq!(
                    refusal
                        .document_pointer
                        .as_ref()
                        .map(|pointer| pointer.as_str()),
                    Some("/types/0/variants/0/payloadType")
                );
                refused += 1;
                continue;
            }
            other => panic!("{node_form}: {other:?}"),
        };
        let position = package
            .resolved_graph()
            .nodes
            .iter()
            .position(|node| node.semantic_form.as_ref() == node_form)
            .unwrap_or_else(|| panic!("{node_form}: the package holds the payload node"));
        let payload_node = package
            .document_held_id(position)
            .expect("the node's document-held id")
            .clone();
        let join = |original: ValueType, with_unit_row: bool| {
            let mut rows = union_environment_rows(&package, payload_node.clone(), original, true);
            if let (Some(name), true) = (unit, with_unit_row) {
                // The unit's declaration row is the witness of its Exact identity.
                let node = package
                    .resolved_graph()
                    .nodes
                    .iter()
                    .find(|node| node.semantic_form.as_ref() == "unit")
                    .expect("the package declares the unit");
                rows.declarations.push(SelectedExactDeclarationRow::new(
                    node.node_id.clone(),
                    IDENTITY,
                    SelectedExactDeclarationForm::DeclaredUnit,
                    orders_unit(name),
                    SelectedExactIdentity::DeclaredUnit(unit_exact(name)),
                ));
            }
            let mut budget = filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX);
            let mut budget_account =
                filament_contract_model::test_support::read_account_with_work(budget.work_limit());
            let result = union_witness_before_union_rows(
                &package,
                &rows,
                &mut budget,
                &mut budget_account.cursor(),
            )
            .with_model_union_rows(
                &package,
                &rows.tuples,
                &rows.unions,
                ModelUnionScope::Full,
                &mut budget,
                &mut budget_account.cursor(),
            );
            (rows, result, budget, budget_account)
        };
        let (rows, joined, mut budget, mut budget_account) = join(expected.clone(), true);
        let witness = joined.unwrap_or_else(|error| panic!("{node_form}: {error:?}"));
        let row = witness.model_union_rows().next().expect("the union row");
        let SelectedModelUnionPayload::Data {
            node,
            original_type,
        } = &row.cases[1].payload
        else {
            panic!("{node_form}: Num carries data");
        };
        assert_eq!(
            (node, original_type),
            (&payload_node, &expected),
            "{node_form}"
        );
        // The record field of the same declared type projects the same Exact type.
        let record = rows
            .declarations
            .iter()
            .find(|row| &*row.original_identity == orders("Receipt").as_str())
            .expect("the record declaration row")
            .structural_node
            .clone();
        let projected = package
            .project_exact_type(&record, &witness, &mut budget, &mut budget_account.cursor())
            .unwrap_or_else(|error| panic!("{node_form}: {error:?}"));
        let field = projected
            .record_view()
            .expect("the record view")
            .fields()
            .iter()
            .find(|field| field.name() == "payload")
            .expect("the payload-typed record field");
        assert_eq!(field.value_type(), &expected, "{node_form}: one projection");
        // Another Exact type for the same node is a wrong witness.
        // The same kind with another bound, profile or unit is wrong too.
        let also_wrong = match node_form {
            "text_bounds" => vec![text(64, "nfd")],
            "rational_range" => vec![ValueType::Rational(
                RationalDomain::new(interval(-4, 7), interval(1, 12)).expect("a domain"),
            )],
            "carried_quantity" => vec![ValueType::CarriedQuantity(Arc::new(
                CarriedQuantityType::new(
                    unit_exact("minute"),
                    QuantityCarrier::Rational(domain(7)),
                ),
            ))],
            _ => vec![],
        };
        for wrong in std::iter::once(wrong).chain(also_wrong) {
            let (_, refused_join, _, _) = join(wrong.clone(), true);
            let error = refused_join.expect_err("a wrong original type refuses");
            assert_eq!(
                error.code,
                ExactTypeProjectionErrorCode::MismatchedIdentityWitness,
                "{node_form}: {wrong:?}"
            );
            assert_eq!(
                error.at.as_deref(),
                Some(&payload_node),
                "{node_form}: {wrong:?}"
            );
            assert_eq!(
                error.form.as_deref(),
                Some("/model_unions/0/cases/1/payload/original_type"),
                "{node_form}: {wrong:?}"
            );
        }
        if unit.is_some() {
            // Without the declared unit's identity row the unit type has no
            // witness, so the same correct payload is refused at the unit node.
            let unit_node = package
                .resolved_graph()
                .nodes
                .iter()
                .find(|node| node.semantic_form.as_ref() == "unit")
                .expect("the package declares the unit")
                .node_id
                .clone();
            let (_, unwitnessed, _, _) = join(expected.clone(), false);
            let error = unwitnessed.expect_err("a unit without its identity row refuses");
            assert_eq!(
                error.code,
                ExactTypeProjectionErrorCode::UnavailableIdentityWitness,
                "{node_form}"
            );
            assert_eq!(error.at.as_deref(), Some(&unit_node), "{node_form}");
        }
    }
    assert_eq!(
        refused, 1,
        "only the collection form is not an admitted payload"
    );
}

/// A record whose only field is a carried quantity projects through the record
/// field path with its declared unit's identity row, and without that row alone
/// (the record and field rows present, no union stage involved) the same
/// projection is refused as an unavailable witness at the unit node.
#[trace("FR-352-AC-44")]
#[test]
fn a_carried_quantity_record_field_needs_the_declared_unit_identity_row() {
    use filament_exact::{CarriedQuantityType, QuantityCarrier, RationalDomain};
    use std::sync::Arc;
    let interval = |lower: i64, upper: i64| {
        filament_exact::IntegerInterval::new(Integer::from(lower), Integer::from(upper))
            .expect("an interval")
    };
    let mut selected = document(vec![
        rational_value_type("Dist", Some(public_unit("second"))),
        typed_object(
            "Receipt",
            "record",
            &[],
            &[field("payload", &orders("Dist"))],
        ),
    ]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind":{"module":IDENTITY,"name":"record"},
        "construct":{"meaning":"filament.meaning.model.record-value-type/v1"}
    }));
    let read = Read {
        owner: "Receipt",
        field: "payload",
        ty: Ty::CarriedRational(
            unit_key("second"),
            Box::new(Ty::RationalRange(-3, 7, 1, 12)),
        ),
    };
    let (mut wire, _, _) = package(&selected, &[("Receipt", "record_value_type")], &[read]);
    declare_model_unit(&mut selected, &mut wire, "second");
    let evidence = evidence_with_document(&wire, IDENTITY, &selected);
    let package = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("the carried-quantity record admits: {other:?}"),
    };
    let node = |form: &str| {
        package
            .resolved_graph()
            .nodes
            .iter()
            .find(|node| node.semantic_form.as_ref() == form)
            .unwrap_or_else(|| panic!("the package holds a {form} node"))
            .node_id
            .clone()
    };
    let (record, unit) = (node("record_value_type"), node("unit"));
    let record_key = NodeKey::new("checked", vec![PathSegment::Text("Receipt".into())], 0).unwrap();
    let rows = |with_unit: bool| {
        let mut declarations = vec![SelectedExactDeclarationRow::new(
            record.clone(),
            IDENTITY,
            SelectedExactDeclarationForm::RecordValueType,
            orders("Receipt"),
            SelectedExactIdentity::Record(record_key.clone()),
        )];
        if with_unit {
            declarations.push(SelectedExactDeclarationRow::new(
                unit.clone(),
                IDENTITY,
                SelectedExactDeclarationForm::DeclaredUnit,
                orders_unit("second"),
                SelectedExactIdentity::DeclaredUnit(UnitId::declared(
                    NodeKey::new("checked", vec![PathSegment::Text("second".into())], 0).unwrap(),
                )),
            ));
        }
        let fields = vec![SelectedExactFieldRow::new(
            record.clone(),
            IDENTITY,
            orders("Receipt"),
            format!("{}/payload", orders("Receipt")),
            MemberId::new(MemberOwner::Node(record_key.clone()), "payload").unwrap(),
        )];
        SelectedExactIdentities::from_stage_rows(
            &package,
            declarations,
            fields,
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .expect("the stage rows join")
    };
    let project = |witness: &SelectedExactIdentities| {
        package.project_exact_type(
            &record,
            witness,
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
    };
    let expected = ValueType::CarriedQuantity(Arc::new(CarriedQuantityType::new(
        UnitId::declared(
            NodeKey::new("checked", vec![PathSegment::Text("second".into())], 0).unwrap(),
        ),
        QuantityCarrier::Rational(
            RationalDomain::new(interval(-3, 7), interval(1, 12)).expect("a domain"),
        ),
    )));
    let projected = project(&rows(true)).expect("the witnessed record projects");
    assert_eq!(
        projected.record_view().expect("a record view").fields()[0].value_type(),
        &expected
    );
    let error = project(&rows(false)).expect_err("the unit has no identity row");
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    assert_eq!(error.at.as_deref(), Some(&unit));
}

/// FR-352-AC-45 / TC-494 steps 1 and 2: a record whose fields are typed by a
/// `reference` type over `Clock` projects through the record-field path with
/// no identity row for the clock reference. `r` is Exact `ClockReference`,
/// `maybe` is `ClockReference` with optional presence and `refs` is
/// `Sequence<ClockReference>[0, 3]`; a package clone gives an equal view.
#[trace("FR-352-AC-45", "TC-494")]
#[test]
fn clock_reference_record_fields_project_to_exact_clock_reference_without_a_witness_row() {
    let clock_ref = json!({
        "identity": orders("ClockRef"),
        "kind": "reference",
        "target": format!("{NATIVE}Clock")
    });
    let alias = json!({
        "identity": orders("A"), "kind": "alias", "target": format!("{NATIVE}Clock")
    });
    let alias_ref = json!({
        "identity": orders("AliasRef"), "kind": "reference", "target": orders("A")
    });
    let fields = [
        field("r", &orders("ClockRef")),
        field("ra", &orders("AliasRef")),
        field("maybe", &orders("ClockRef")).optional(),
        field("refs", &orders("ClockRef")).many((0, Some(3), true, false)),
    ];
    let mut selected = document(vec![
        clock_ref,
        alias,
        alias_ref,
        typed_object("Receipt", "record", &[], &fields),
    ]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind":{"module":IDENTITY,"name":"record"},
        "construct":{"meaning":"filament.meaning.model.record-value-type/v1"}
    }));
    let reads = [
        Read {
            owner: "Receipt",
            field: "r",
            ty: Ty::ClockReference,
        },
        Read {
            owner: "Receipt",
            field: "ra",
            ty: Ty::ClockReference,
        },
        Read {
            owner: "Receipt",
            field: "maybe",
            ty: Ty::Option(Box::new(Ty::ClockReference)),
        },
        Read {
            owner: "Receipt",
            field: "refs",
            ty: Ty::Collection(Kind::Sequence, Box::new(Ty::ClockReference), Some((0, 3))),
        },
    ];
    let (wire, _, _) = package(&selected, &[("Receipt", "record_value_type")], &reads);
    let evidence = evidence_with_document(&wire, IDENTITY, &selected);
    let package = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("the clock-reference record admits: {other:?}"),
    };
    let record = package
        .resolved_graph()
        .nodes
        .iter()
        .find(|node| node.semantic_form.as_ref() == "record_value_type")
        .expect("the record node")
        .node_id
        .clone();
    let record_key = NodeKey::new("checked", vec![PathSegment::Text("Receipt".into())], 0).unwrap();
    let declarations = vec![SelectedExactDeclarationRow::new(
        record.clone(),
        IDENTITY,
        SelectedExactDeclarationForm::RecordValueType,
        orders("Receipt"),
        SelectedExactIdentity::Record(record_key.clone()),
    )];
    let field_rows = ["r", "ra", "maybe", "refs"]
        .map(|name| {
            SelectedExactFieldRow::new(
                record.clone(),
                IDENTITY,
                orders("Receipt"),
                format!("{}/{name}", orders("Receipt")),
                MemberId::new(MemberOwner::Node(record_key.clone()), name).unwrap(),
            )
        })
        .to_vec();
    let witness = SelectedExactIdentities::from_stage_rows(
        &package,
        declarations,
        field_rows,
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("the stage rows join with no row for the clock reference");
    let project = |package: &CheckedPackageV2| {
        package.project_exact_type(
            &record,
            &witness,
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
    };
    let projected = project(&package).expect("the clock-reference record projects");
    let types: Vec<_> = projected
        .record_view()
        .expect("a record view")
        .fields()
        .iter()
        .map(|field| {
            (
                field.name().to_owned(),
                field.presence(),
                field.value_type().clone(),
            )
        })
        .collect();
    assert_eq!(
        types,
        vec![
            (
                "r".to_owned(),
                Presence::Required,
                ValueType::ClockReference
            ),
            (
                "ra".to_owned(),
                Presence::Required,
                ValueType::ClockReference
            ),
            (
                "maybe".to_owned(),
                Presence::Optional,
                ValueType::ClockReference
            ),
            (
                "refs".to_owned(),
                Presence::Required,
                ValueType::collection(CollectionType::new(
                    CollectionKind::Sequence,
                    ValueType::ClockReference,
                    Some(CardinalityBound::new(0, 3).unwrap())
                ))
            ),
        ]
    );
    assert_eq!(
        project(&package.clone()).expect("the clone projects"),
        projected
    );
    // The measured exact work allowance succeeds; one unit less refuses with
    // typed work exhaustion at the first uncharged locus.
    let at = |work: u64| {
        let mut budget = filament_contract_model::NativeJoinBudget::new(work, u64::MAX);
        let mut budget_account =
            filament_contract_model::test_support::read_account_with_work(budget.work_limit());
        let result = package.project_exact_type(
            &record,
            &witness,
            &mut budget,
            &mut budget_account.cursor(),
        );
        (result, budget, budget_account)
    };
    let allowance = (1..10_000)
        .find(|work| at(*work).0.is_ok())
        .expect("a finite work allowance projects the record");
    assert_eq!(at(allowance).0.expect("the allowance projects"), projected);
    let (short, budget, mut budget_account) = at(allowance - 1);
    let error = short.expect_err("one unit less refuses");
    assert_eq!(error.code, ExactTypeProjectionErrorCode::ExhaustedWork);
    assert_eq!(
        error.work,
        crate::native_join_budget::projection_charge(&budget, &mut budget_account).work
    );
    assert!(error.work < allowance);
    assert_eq!(error.configured_bound, Some(allowance - 1));
    assert!(error.denied.is_some());
    assert!(error.accounting.is_some());
    assert_eq!(budget.first_unpaid_locus(), None);
}

/// FR-352-AC-45 / TC-494: a tuple position typed by a `reference` type over
/// `Clock` projects to Exact `ClockReference` with no identity row for it.
#[trace("FR-352-AC-45", "TC-494")]
#[test]
fn a_clock_reference_tuple_position_projects_to_exact_clock_reference() {
    let tuple = orders("Pair");
    let mut selected = document(vec![
        json!({
            "identity": orders("ClockRef"), "kind": "reference",
            "target": format!("{NATIVE}Clock")
        }),
        json!({
            "identity": tuple, "displayName": "Pair",
            "kind": {"module": IDENTITY, "name": "tuple"},
            "positions": [
                {"identity": format!("{tuple}/p0"), "typeRef": "ix://filament/native/Boolean"},
                {"identity": format!("{tuple}/p1"), "typeRef": orders("ClockRef")}
            ]
        }),
    ]);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind": {"module": IDENTITY, "name": "tuple"},
        "construct": {"meaning": "filament.meaning.model.tuple-value-type/v1"}
    }));
    let admitted = admit(&selected, &[("Pair", "tuple_value_type")], &[]);
    let tuple_node: CheckedNodeId =
        serde_json::from_value(node_id(&declaration_key("Pair", "tuple_value_type"))).unwrap();
    let tuple_key = NodeKey::new("tuple-stage", vec![PathSegment::Text("Pair".into())], 0).unwrap();
    let identities = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [],
        [],
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .unwrap();
    let row = SelectedTupleDeclarationRow::new(tuple_node, IDENTITY, tuple, tuple_key);
    let view = admitted
        .project_selected_type_declarations(
            &identities,
            std::slice::from_ref(&row),
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(10_000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(10_000).cursor(),
        )
        .expect("the tuple projects with no row for the clock reference");
    assert_eq!(
        view.tuples()[0].positions(),
        &[ValueType::Boolean, ValueType::ClockReference]
    );
}

/// Reads `types` (with tuple and variant constructs) and returns the intake
/// refusal, or panics when the document admits.
fn intake_refusal(
    types: Vec<Value>,
    declared: &[(&str, &str)],
) -> filament_contract_model::CheckedPackageRefusal {
    let mut selected = document(types);
    for (name, meaning) in [
        ("tuple", "filament.meaning.model.tuple-value-type/v1"),
        ("variant", "filament.meaning.model.variant-type/v1"),
    ] {
        selected["constructs"].as_array_mut().unwrap().push(json!({
            "kind": {"module": IDENTITY, "name": name},
            "construct": {"meaning": meaning}
        }));
    }
    let (wire, evidence, _) = package(&selected, declared, &[]);
    match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Refused(refusal) => refusal,
        other => panic!("the document must refuse at intake: {other:?}"),
    }
}

/// FR-352-AC-45 intake: only a `reference` type over `Clock` is admitted as a
/// tuple position or union payload, whichever order the declarations sort in.
/// A `reference` type over an object keeps its refusal in both positions.
#[trace("FR-352-AC-45", "TC-494")]
#[test]
fn only_a_reference_type_over_clock_is_admitted_as_a_tuple_position_and_a_union_payload() {
    let tuple = orders("Pair");
    let choice = orders("Choice");
    let pair = |type_ref: &str| {
        json!({
            "identity": tuple, "displayName": "Pair",
            "kind": {"module": IDENTITY, "name": "tuple"},
            "positions": [{"identity": format!("{tuple}/p0"), "typeRef": type_ref}]
        })
    };
    let one_of = |type_ref: &str| {
        json!({
            "identity": choice, "displayName": "Choice",
            "kind": {"module": IDENTITY, "name": "variant"},
            "variants": [{
                "identity": format!("{choice}/variant/Num"), "name": "Num",
                "payloadType": type_ref
            }]
        })
    };
    let reference = |short: &str, target: &str| json!({"identity": orders(short), "kind": "reference", "target": target});
    // A reference over an object is refused as a tuple position and as a payload.
    let over_object = |user: Value, declared: (&str, &str)| {
        intake_refusal(
            vec![
                object("Node", &[], &[]),
                reference("NodeRef", &orders("Node")),
                user,
            ],
            &[("Node", OBJECT), declared],
        )
    };
    let refused = over_object(pair(&orders("NodeRef")), ("Pair", "tuple_value_type"));
    assert_eq!(refused.code, CheckedPackageRefusalCode::InvalidModelBinding);
    assert_eq!(
        refused.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration)
    );
    assert_eq!(
        refused.document_pointer.as_ref().map(|p| p.as_str()),
        Some("/types/2/positions/0")
    );
    let refused = over_object(one_of(&orders("NodeRef")), ("Choice", "variant_type"));
    assert_eq!(
        refused.code,
        CheckedPackageRefusalCode::UnsupportedConstruct
    );
    assert_eq!(
        refused.cause,
        Some(CheckedPackageRefusalCause::DeclarationForm)
    );
    assert_eq!(
        refused.document_pointer.as_ref().map(|p| p.as_str()),
        Some("/types/2/variants/0/payloadType")
    );
    // A reference over Clock, declared after the tuple and the variant that
    // use it and named to sort after them, admits in both positions, also
    // through an alias of Clock.
    for target in [format!("{NATIVE}Clock"), orders("A")] {
        let mut selected = document(vec![
            pair(&orders("ZClockRef")),
            one_of(&orders("ZClockRef")),
            reference("ZClockRef", &target),
            json!({"identity": orders("A"), "kind": "alias", "target": format!("{NATIVE}Clock")}),
        ]);
        for (name, meaning) in [
            ("tuple", "filament.meaning.model.tuple-value-type/v1"),
            ("variant", "filament.meaning.model.variant-type/v1"),
        ] {
            selected["constructs"].as_array_mut().unwrap().push(json!({
                "kind": {"module": IDENTITY, "name": name},
                "construct": {"meaning": meaning}
            }));
        }
        admit(
            &selected,
            &[("Pair", "tuple_value_type"), ("Choice", "variant_type")],
            &[],
        );
    }
}

/// FR-352-AC-45 / AC-46 / TC-494: a tuple projects whole or not at all, so a
/// `(Clock, Reference<Clock>)` tuple refuses `UnsupportedExactType` at the tuple
/// node, form `tuple_position`; a record field typed `Clock` refuses
/// `UnsupportedExactType` at the record node even beside a clock-reference field.
#[trace("FR-352-AC-45", "FR-352-AC-46", "TC-494")]
#[test]
fn a_plain_clock_position_or_field_refuses_beside_a_clock_reference() {
    let tuple = orders("Mixed");
    let clock_ref = json!({
        "identity": orders("ClockRef"), "kind": "reference",
        "target": format!("{NATIVE}Clock")
    });
    let mixed = json!({
        "identity": tuple, "displayName": "Mixed",
        "kind": {"module": IDENTITY, "name": "tuple"},
        "positions": [
            {"identity": format!("{tuple}/p0"), "typeRef": format!("{NATIVE}Clock")},
            {"identity": format!("{tuple}/p1"), "typeRef": orders("ClockRef")}
        ]
    });
    let receipt = typed_object(
        "Receipt",
        "record",
        &[],
        &[
            field("r", &orders("ClockRef")),
            field("x", &format!("{NATIVE}Clock")),
        ],
    );
    let admit_with = |types: Vec<Value>, declared: &[(&str, &str)]| {
        let mut selected = document(types);
        for (name, meaning) in [
            ("tuple", "filament.meaning.model.tuple-value-type/v1"),
            ("record", "filament.meaning.model.record-value-type/v1"),
        ] {
            selected["constructs"].as_array_mut().unwrap().push(json!({
                "kind": {"module": IDENTITY, "name": name},
                "construct": {"meaning": meaning}
            }));
        }
        admit(&selected, declared, &[])
    };
    let node = |short: &str, form: &str| -> CheckedNodeId {
        serde_json::from_value(node_id(&declaration_key(short, form))).unwrap()
    };
    let no_rows = |package: &CheckedPackageV2| {
        SelectedExactIdentities::from_stage_rows(
            package,
            [],
            [],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap()
    };
    // The tuple.
    let admitted = admit_with(
        vec![clock_ref.clone(), mixed],
        &[("Mixed", "tuple_value_type")],
    );
    let tuple_node = node("Mixed", "tuple_value_type");
    let row = SelectedTupleDeclarationRow::new(
        tuple_node.clone(),
        IDENTITY,
        tuple,
        NodeKey::new("tuple-stage", vec![PathSegment::Text("Mixed".into())], 0).unwrap(),
    );
    let error = admitted
        .project_selected_type_declarations(
            &no_rows(&admitted),
            std::slice::from_ref(&row),
            &[],
            &mut filament_contract_model::NativeJoinBudget::new(10_000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(10_000).cursor(),
        )
        .expect_err("a plain Clock position refuses the whole tuple");
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    assert_eq!(error.at.as_deref(), Some(&tuple_node));
    assert_eq!(error.form.as_deref(), Some("tuple_position"));
    // The record.
    let admitted = admit_with(
        vec![clock_ref, receipt],
        &[("Receipt", "record_value_type")],
    );
    let record_node = node("Receipt", "record_value_type");
    let record_key = NodeKey::new("checked", vec![PathSegment::Text("Receipt".into())], 0).unwrap();
    let identities = SelectedExactIdentities::from_stage_rows(
        &admitted,
        [SelectedExactDeclarationRow::new(
            record_node.clone(),
            IDENTITY,
            SelectedExactDeclarationForm::RecordValueType,
            orders("Receipt"),
            SelectedExactIdentity::Record(record_key.clone()),
        )],
        ["r", "x"].map(|name| {
            SelectedExactFieldRow::new(
                record_node.clone(),
                IDENTITY,
                orders("Receipt"),
                format!("{}/{name}", orders("Receipt")),
                MemberId::new(MemberOwner::Node(record_key.clone()), name).unwrap(),
            )
        }),
        &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
    )
    .unwrap();
    let error = admitted
        .project_exact_type(
            &record_node,
            &identities,
            &mut filament_contract_model::NativeJoinBudget::new(10_000, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(10_000).cursor(),
        )
        .expect_err("a Clock field refuses the record");
    assert_eq!(
        error.code,
        ExactTypeProjectionErrorCode::UnsupportedExactType
    );
    assert_eq!(error.at.as_deref(), Some(&record_node));
    assert_eq!(error.form.as_deref(), Some("model/record_value_type"));
}

/// One application over the nodes before it: its expression form, operation
/// identity, field member (a declaration key and a field name), result type
/// and operands, each a position among the parameters and then the earlier
/// applications.
struct Applied {
    operator: &'static str,
    identity: &'static str,
    member: Option<(String, &'static str)>,
    result: Ty,
    operands: Vec<usize>,
}

/// A package selecting `OrderPlaced` (an event type), `Money` (a record value
/// type) and `Order` (an object type), with their declaration nodes, one
/// `value`/`parameter` node per `(name, type)` of `parameters` and one
/// `expression` node per application; returns the package and its evidence.
fn event_package(
    parameters: &[(&str, Ty)],
    applications: &[Applied],
) -> (Value, CheckedPackageEvidence) {
    event_package_edited(parameters, applications, |_| {})
}

/// [`event_package`], with `edit` applied to its graph nodes before the
/// package settles.
fn event_package_edited(
    parameters: &[(&str, Ty)],
    applications: &[Applied],
    edit: impl FnOnce(&mut Vec<Value>),
) -> (Value, CheckedPackageEvidence) {
    event_package_selecting(Vec::new(), &[], parameters, applications, edit)
}

/// [`event_package_edited`], whose domain package also declares the types
/// `added`, with a model declaration node for each of `declared`
/// (`(short name, form)`).
fn event_package_selecting(
    added: Vec<Value>,
    declared: &[(&str, &str)],
    parameters: &[(&str, Ty)],
    applications: &[Applied],
    edit: impl FnOnce(&mut Vec<Value>),
) -> (Value, CheckedPackageEvidence) {
    let mut event = typed_object(
        "OrderPlaced",
        "event",
        &[],
        &[field("occurred_at", "ix://filament/native/Timestamp")],
    );
    event["occurrenceField"] = json!(format!("{}/occurred_at", orders("OrderPlaced")));
    let mut selected = document(vec![
        event,
        typed_object("Money", "record", &[], &[]),
        object("Order", &[], &[]),
    ]);
    for (name, meaning) in [
        ("record", "filament.meaning.model.record-value-type/v1"),
        ("tuple", "filament.meaning.model.tuple-value-type/v1"),
        ("variant", "filament.meaning.model.variant-type/v1"),
    ] {
        selected["constructs"]
            .as_array_mut()
            .expect("construct catalog")
            .push(json!({
                "kind": {"module": IDENTITY, "name": name},
                "construct": {"meaning": meaning},
            }));
    }
    selected["types"]
        .as_array_mut()
        .expect("declared types")
        .extend(added);

    let mut nodes = BTreeMap::new();
    let integer = type_nodes(&Ty::Integer, &mut nodes);
    let text = "scalar_type/text".to_owned();
    nodes.insert(
        text.clone(),
        wire_node(&text, "scalar_type", "text", &text, &[], empty()),
    );
    let mut keys = Vec::new();
    for (name, ty) in parameters {
        let ty = type_nodes(ty, &mut nodes);
        let body = json!({"term": "aggregate", "members": [
            {"term": "binding", "name": "name", "value":
                {"term": "literal", "type": node_id(&text), "value_kind": "text", "value": name}},
            {"term": "binding", "name": "level", "value":
                {"term": "literal", "type": node_id(&integer), "value_kind": "integer", "value": "0"}},
        ]});
        let key = format!("value/parameter/{name}");
        let mut node = wire_node(&key, "value", "parameter", &ty, &[], body);
        node["occurrences"] = json!([{"role": "expression", "ordinal": 0}]);
        nodes.insert(key.clone(), node);
        keys.push(key);
    }
    let mut applied = Vec::new();
    for (index, application) in applications.iter().enumerate() {
        let result = type_nodes(&application.result, &mut nodes);
        let arguments = application
            .operands
            .iter()
            .map(|at| reference(&keys[*at]))
            .collect::<Vec<_>>();
        let member = application.member.as_ref().map(|(declaration, name)| {
            json!({"kind": "field", "declaration": node_id(declaration), "name": name})
        });
        let body = json!({"term": "application", "operator": application.operator,
            "operation": {"identity": application.identity, "laws": [], "mode": null,
                "member": member, "leaves": []},
            "result_type": node_id(&result), "arguments": arguments});
        // The `value` operator's expression form is `value_read`; each other
        // operator used here names its own form.
        let form = match application.operator {
            "value" => "value_read",
            operator => operator,
        };
        let key = format!("expression/{form}/{index}");
        let mut node = wire_node(&key, "expression", form, &result, &[], body);
        node["occurrences"] = json!([{"role": "expression", "ordinal": 0}]);
        keys.push(key);
        applied.push(node);
    }
    let mut declarations = Vec::new();
    for (short, form) in [
        ("OrderPlaced", "event_type"),
        ("Money", "record_value_type"),
        ("Order", OBJECT),
    ]
    .into_iter()
    .chain(declared.iter().copied())
    {
        let key = declaration_key(short, form);
        let mut node = wire_node(&key, "model", form, &key, &[], empty());
        node["owner"] = json!({"kind": "model", "identity": IDENTITY, "node": orders(short)});
        declarations.push(node);
    }

    let mut package = nominal_package(&[]);
    let graph = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    graph.extend(nodes.into_values());
    graph.extend(declarations);
    graph.extend(applied);
    edit(graph);
    select_model(&mut package, IDENTITY);
    settle(&mut package);
    let evidence = evidence_with_document(&package, IDENTITY, &selected);
    (package, evidence)
}

fn event_type() -> Ty {
    Ty::Record(declaration_key("OrderPlaced", "event_type"))
}

#[trace("TC-048", "FR-038-AC-632")]
#[test]
fn tc_048_an_event_typed_parameter_is_admitted_only_over_a_selected_event() {
    let (base, evidence) = event_package(&[("placed", event_type())], &[]);
    match read_with(&base, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(_) => {}
        other => panic!("an event-typed parameter must admit: {other:?}"),
    }
    let position = base["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["semantic_form"] == "event_type")
        .expect("event node");

    for wrong in ["Money", "Order", "Absent"] {
        let mut package = base.clone();
        package["semantic_graph"]["nodes"][position]["owner"]["node"] = json!(orders(wrong));
        settle(&mut package);
        let CheckedPackageV2ReadResult::Refused(refusal) =
            read_with(&package, &evidence, CheckedPackageReadLimits::bounded())
        else {
            panic!("an event node owned by {wrong} must refuse");
        };
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::MissingDeclaration,
            "{wrong}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::MissingSelection),
            "{wrong}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("/semantic_graph/nodes/{position}/node_id").as_str()),
            "{wrong}"
        );
    }
}

#[trace("TC-048", "FR-038-AC-633")]
#[test]
fn tc_048_an_operation_over_an_event_typed_parameter_is_ineligible() {
    let events = Ty::Collection(Kind::Set, Box::new(event_type()), None);
    let placed = || vec![("placed", event_type())];
    let cases = [
        (
            "structural.eq",
            vec![("placed", event_type()), ("repeated", event_type())],
            Applied {
                operator: "binary",
                identity: "filament.op.structural.eq",
                member: None,
                result: Ty::Boolean,
                operands: vec![0, 1],
            },
            0,
        ),
        (
            "boolean.not",
            placed(),
            Applied {
                operator: "unary",
                identity: "filament.op.boolean.not",
                member: None,
                result: Ty::Boolean,
                operands: vec![0],
            },
            0,
        ),
        (
            "collection.contains",
            vec![("all", events), ("placed", event_type())],
            Applied {
                operator: "collection",
                identity: "filament.op.collection.contains",
                member: None,
                result: Ty::Boolean,
                operands: vec![0, 1],
            },
            0,
        ),
        (
            "model.deref",
            placed(),
            Applied {
                operator: "deref",
                identity: "filament.op.model.deref",
                member: None,
                result: Ty::Boolean,
                operands: vec![0],
            },
            0,
        ),
    ];
    for (case, parameters, application, argument) in cases {
        let (package, evidence) = event_package(&parameters, &[application]);
        let position = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["node_tag"] == "expression")
            .expect("application node");
        let CheckedPackageV2ReadResult::Refused(refusal) =
            read_with(&package, &evidence, CheckedPackageReadLimits::bounded())
        else {
            panic!("{case} over an event-typed parameter must refuse");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped, "{case}");
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            "{case}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("/semantic_graph/nodes/{position}/body/arguments/{argument}").as_str()),
            "{case}"
        );
    }
}

/// `{"term": "binding", "name": name, "value": value}`.
fn bound_as(name: &str, value: Value) -> Value {
    json!({"term": "binding", "name": name, "value": value})
}

#[trace("TC-048", "FR-038-AC-633")]
#[test]
fn tc_048_a_binder_operand_holding_an_event_typed_parameter_is_ineligible() {
    const UNION: &str = "qualified:Shape";
    let flags = Ty::Collection(Kind::Set, Box::new(Ty::Boolean), None);
    let applied = |operator: &'static str, identity: &'static str, operands: Vec<usize>| Applied {
        operator,
        identity,
        member: None,
        result: Ty::Boolean,
        operands,
    };
    // Each case wraps the application's argument 1, or for `let` argument 0,
    // so that the event-typed parameter is read only inside a binder.
    let cases = [
        (
            "control.let bound value",
            vec![
                ("placed", event_type()),
                ("kept", event_type()),
                ("flag", Ty::Boolean),
            ],
            applied("let", "filament.op.control.let", vec![0, 2]),
            0,
        ),
        (
            "collection.forall body",
            vec![("all", flags.clone()), ("each", event_type())],
            applied("quantify", "filament.op.collection.forall", vec![0, 1]),
            1,
        ),
        (
            "collection.fold step",
            vec![
                ("all", flags),
                ("each", event_type()),
                ("seed", Ty::Boolean),
            ],
            applied("collection", "filament.op.collection.fold", vec![0, 1, 2]),
            1,
        ),
        (
            "control.case arm body",
            vec![
                ("choice", Ty::Record(UNION.to_owned())),
                ("placed", event_type()),
            ],
            applied("case", "filament.op.control.case", vec![0, 1]),
            1,
        ),
    ];
    for (case, parameters, application, argument) in cases {
        let argument: usize = argument;
        let (package, evidence) = event_package_edited(&parameters, &[application], |nodes| {
            if case == "control.case arm body" {
                let mut union = wire_node(
                    UNION,
                    "composite_type",
                    "union",
                    UNION,
                    &[],
                    json!({"term": "aggregate", "members": [bound_as("Only", empty())]}),
                );
                union["occurrences"] = json!([{"role": "declaration", "ordinal": 0}]);
                union["declaration"] = json!({"qualified_name": ["Shape"]});
                nodes.push(owned_structural_node(
                    union,
                    source_owner(&fixture_source()),
                ));
            }
            let node = nodes
                .iter_mut()
                .find(|node| node["node_tag"] == "expression")
                .expect("application node");
            let read = node["body"]["arguments"][argument].take();
            let wrapped = match case {
                "control.let bound value" => {
                    let mut binding = bound_as("kept", read);
                    binding["binder"] = node_id("value/parameter/kept");
                    binding
                }
                "collection.forall body" => bound_as("each", read),
                "collection.fold step" => {
                    node["body"]["operation"]["member"] = json!({
                        "kind": "type_argument",
                        "declaration": node["body"]["result_type"].clone(),
                    });
                    bound_as(
                        "acc",
                        json!({"term": "aggregate", "members": [bound_as("each", read)]}),
                    )
                }
                _ => bound_as(
                    "Only",
                    json!({"term": "aggregate", "members": [empty(), read]}),
                ),
            };
            node["body"]["arguments"][argument] = wrapped;
        });
        let position = package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["node_tag"] == "expression")
            .expect("application node");
        let CheckedPackageV2ReadResult::Refused(refusal) =
            read_with(&package, &evidence, CheckedPackageReadLimits::bounded())
        else {
            panic!("{case} holding an event-typed parameter must refuse");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped, "{case}");
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            "{case}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(format!("/semantic_graph/nodes/{position}/body/arguments/{argument}").as_str()),
            "{case}"
        );
    }
}

/// The application of `identity`, a binary comparison of the parameters at
/// `operands`.
fn comparing(identity: &'static str, operands: [usize; 2]) -> Applied {
    Applied {
        operator: "binary",
        identity,
        member: None,
        result: Ty::Boolean,
        operands: operands.to_vec(),
    }
}

/// Asserts the read refuses `ill_typed`/`operator-ineligible` at argument
/// `argument` of the package's application node number `application`.
fn assert_ineligible_operand(
    case: &str,
    (package, evidence): &(Value, CheckedPackageEvidence),
    application: usize,
    argument: usize,
) {
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .enumerate()
        .filter(|(_, node)| node["node_tag"] == "expression")
        .map(|(position, _)| position)
        .nth(application)
        .expect("application node");
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with(package, evidence, CheckedPackageReadLimits::bounded())
    else {
        panic!("{case} must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::IllTyped, "{case}");
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible),
        "{case}"
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/arguments/{argument}").as_str()),
        "{case}"
    );
}

#[trace("TC-048", "FR-038-AC-634")]
#[test]
fn tc_048_an_operand_whose_type_holds_event_elements_is_ineligible() {
    let optional = || Ty::Option(Box::new(event_type()));
    let collected = |kind, bounds| Ty::Collection(kind, Box::new(event_type()), bounds);
    let types = [
        ("Option", optional()),
        ("Set", collected(Kind::Set, None)),
        ("Sequence", collected(Kind::Sequence, None)),
        ("Bag", collected(Kind::Bag, None)),
        ("OrderedSet", collected(Kind::OrderedSet, None)),
        ("bounded Sequence", collected(Kind::Sequence, Some((0, 4)))),
        (
            "Option<Set>",
            Ty::Option(Box::new(collected(Kind::Set, None))),
        ),
    ];
    for (shape, ty) in types {
        for identity in ["filament.op.structural.eq", "filament.op.structural.ne"] {
            let built = event_package(
                &[("left", ty.clone()), ("right", ty.clone())],
                &[comparing(identity, [0, 1])],
            );
            let case = format!("{identity} over {shape} of OrderPlaced");
            assert_ineligible_operand(&case, &built, 0, 0);
        }
    }

    let second = event_package(
        &[
            ("flag", Ty::Option(Box::new(Ty::Boolean))),
            ("held", optional()),
        ],
        &[comparing("filament.op.structural.eq", [0, 1])],
    );
    assert_ineligible_operand("an event type in the second operand only", &second, 0, 1);

    let unwrapping = |result| Applied {
        operator: "value",
        identity: "filament.op.option.value",
        member: None,
        result,
        operands: vec![0],
    };
    // The same application over an `Option<Boolean>` is admitted.
    let (flag, evidence) = event_package(
        &[("flag", Ty::Option(Box::new(Ty::Boolean)))],
        &[unwrapping(Ty::Boolean)],
    );
    match read_with(&flag, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(_) => {}
        other => panic!("option.value of Option<Boolean> must admit: {other:?}"),
    }
    let unwrapped = event_package(&[("held", optional())], &[unwrapping(event_type())]);
    assert_ineligible_operand("option.value of Option<OrderPlaced>", &unwrapped, 0, 0);

    // The clean first application is walked first or last; only the second
    // application holds an event.
    let beside = event_package(
        &[
            (
                "paid",
                Ty::Record(declaration_key("Money", "record_value_type")),
            ),
            ("held", optional()),
        ],
        &[
            comparing("filament.op.structural.eq", [0, 0]),
            comparing("filament.op.structural.eq", [1, 1]),
        ],
    );
    assert_ineligible_operand("an eligible application beside", &beside, 1, 0);
}

#[trace("TC-048", "FR-038-AC-634")]
#[test]
fn tc_048_an_operand_composite_holding_an_event_type_is_ineligible() {
    const HOLDER: &str = "qualified:Holder";
    let event = declaration_key("OrderPlaced", "event_type");
    let optional = || Ty::Option(Box::new(event_type()));
    let option_key = type_nodes(&optional(), &mut BTreeMap::new());
    let equal = || comparing("filament.op.structural.eq", [0, 0]);
    let projected = Applied {
        operator: "query",
        identity: "filament.op.record.project",
        member: Some((HOLDER.to_owned(), "placed")),
        result: event_type(),
        operands: vec![0],
    };
    let record = || {
        (
            "record",
            event.clone(),
            json!({"term": "aggregate", "members": [bound_as("placed", reference(&event))]}),
        )
    };
    let cases = [
        ("structural.eq over a record field", record(), equal()),
        ("record.project of a record field", record(), projected),
        (
            "structural.eq over a tuple position",
            (
                "tuple",
                option_key.clone(),
                json!({"term": "aggregate", "members": [reference(&option_key)]}),
            ),
            equal(),
        ),
        (
            "structural.eq over a union payload",
            (
                "union",
                option_key.clone(),
                json!({"term": "aggregate", "members": [bound_as(
                    "Only",
                    json!({"term": "aggregate", "members": [reference(&option_key)]}),
                )]}),
            ),
            equal(),
        ),
    ];
    for (case, (form, held, body), application) in cases {
        // The unused parameter puts the `Option<OrderPlaced>` node in the graph.
        let built = event_package_edited(
            &[
                ("holder", Ty::Record(HOLDER.to_owned())),
                ("unused", optional()),
            ],
            &[application],
            |nodes| {
                let mut node = wire_node(HOLDER, "composite_type", form, HOLDER, &[&held], body);
                node["occurrences"] = json!([{"role": "declaration", "ordinal": 0}]);
                node["declaration"] = json!({"qualified_name": ["Holder"]});
                nodes.push(owned_structural_node(node, source_owner(&fixture_source())));
            },
        );
        assert_ineligible_operand(case, &built, 0, 0);
    }

    let alias = "composite_type/alias/held";
    let built = event_package_edited(
        &[
            ("aliased", Ty::Record(alias.to_owned())),
            ("unused", optional()),
        ],
        &[equal()],
        |nodes| {
            nodes.push(wire_node(
                alias,
                "composite_type",
                "alias",
                &option_key,
                &[&option_key],
                empty(),
            ));
        },
    );
    assert_ineligible_operand("structural.eq over an alias", &built, 0, 0);
}

#[trace("TC-048", "FR-038-AC-681")]
#[test]
fn tc_048_a_model_record_holding_an_event_sequence_refuses_at_intake() {
    let ledger = || Ty::Record(declaration_key("Ledger", "record_value_type"));
    for (case, ty) in [
        ("a model record", ledger()),
        ("an optional model record", Ty::Option(Box::new(ledger()))),
    ] {
        let built = event_package_selecting(
            vec![
                json!({"identity": orders("EventSeq"), "kind": "sequence",
                    "items": orders("OrderPlaced")}),
                typed_object(
                    "Ledger",
                    "record",
                    &[],
                    &[field("entries", &orders("EventSeq"))],
                ),
            ],
            &[("Ledger", "record_value_type")],
            &[("ledger", ty)],
            &[comparing("filament.op.structural.eq", [0, 0])],
            |_| {},
        );
        assert_model_intake_malformed(case, &built);
    }
}

#[trace("TC-048", "FR-038-AC-634")]
#[test]
fn tc_048_a_literal_or_declaration_operand_reaching_an_event_type_is_ineligible() {
    let optional = || Ty::Option(Box::new(event_type()));
    let option_key = type_nodes(&optional(), &mut BTreeMap::new());
    let none = json!({"term": "literal", "type": node_id(&option_key),
        "value_kind": "none", "value": null});
    let declared = reference(&declaration_key("OrderPlaced", "event_type"));
    for (case, operand) in [
        ("a none literal of Option<OrderPlaced>", none),
        ("the event declaration", declared),
    ] {
        let built = event_package_edited(
            &[("held", optional())],
            &[comparing("filament.op.structural.eq", [0, 0])],
            |nodes| {
                let application = nodes
                    .iter_mut()
                    .find(|node| node["node_tag"] == "expression")
                    .expect("application node");
                application["body"]["arguments"] = json!([operand.clone(), operand]);
            },
        );
        assert_ineligible_operand(case, &built, 0, 0);
    }
}

#[trace("TC-048", "FR-038-AC-634")]
#[test]
fn tc_048_a_binder_operand_reading_a_composite_of_events_is_ineligible() {
    let built = event_package_edited(
        &[
            (
                "all",
                Ty::Collection(Kind::Set, Box::new(Ty::Boolean), None),
            ),
            ("held", Ty::Option(Box::new(event_type()))),
        ],
        &[Applied {
            operator: "quantify",
            identity: "filament.op.collection.forall",
            member: None,
            result: Ty::Boolean,
            operands: vec![0, 1],
        }],
        |nodes| {
            let application = nodes
                .iter_mut()
                .find(|node| node["node_tag"] == "expression")
                .expect("application node");
            let read = application["body"]["arguments"][1].take();
            application["body"]["arguments"][1] = bound_as("each", read);
        },
    );
    assert_ineligible_operand("a forall body reading Option<OrderPlaced>", &built, 0, 1);
}

#[trace("TC-048", "TC-281", "FR-038-AC-635")]
#[test]
fn tc_281_equality_over_a_type_reaching_no_event_type_stays_admitted() {
    let money = || Ty::Record(declaration_key("Money", "record_value_type"));
    let types = [
        ("Money", money()),
        ("Option<Money>", Ty::Option(Box::new(money()))),
        ("Option<Boolean>", Ty::Option(Box::new(Ty::Boolean))),
        (
            "Set<Integer>",
            Ty::Collection(Kind::Set, Box::new(Ty::Integer), None),
        ),
    ];
    for (shape, ty) in types {
        for identity in ["filament.op.structural.eq", "filament.op.structural.ne"] {
            let (package, evidence) = event_package(
                &[("left", ty.clone()), ("right", ty.clone())],
                &[comparing(identity, [0, 1])],
            );
            match read_with(&package, &evidence, CheckedPackageReadLimits::bounded()) {
                CheckedPackageV2ReadResult::Admitted(_) => {}
                other => panic!("{identity} over {shape} must admit: {other:?}"),
            }
        }
    }
}

#[trace("TC-048", "FR-038-AC-681", "FR-038-AC-682")]
#[test]
fn tc_048_an_event_reached_through_domain_fields_refuses_at_intake() {
    let events = || {
        json!({"identity": orders("EventSeq"), "kind": "sequence",
            "items": orders("OrderPlaced")})
    };
    let entries = || {
        typed_object(
            "Entries",
            "record",
            &[],
            &[field("entries", &orders("EventSeq"))],
        )
    };
    let ledger = |type_ref: &str| typed_object("Ledger", "record", &[], &[field("held", type_ref)]);
    let pair = orders("Pair");
    let choice = orders("Choice");
    let cases = [
        (
            "an inherited field",
            vec![
                events(),
                entries(),
                typed_object("Ledger", "record", &["Entries"], &[]),
            ],
        ),
        (
            "a tuple position",
            vec![
                events(),
                entries(),
                json!({"identity": pair, "displayName": "Pair",
                    "kind": {"module": IDENTITY, "name": "tuple"},
                    "positions": [{"identity": format!("{pair}/p0"),
                        "typeRef": orders("Entries")}]}),
                ledger(&pair),
            ],
        ),
        (
            "a variant payload",
            vec![
                events(),
                entries(),
                json!({"identity": choice, "displayName": "Choice",
                    "kind": {"module": IDENTITY, "name": "variant"},
                    "variants": [{"identity": format!("{choice}/variant/Held"),
                        "name": "Held", "payloadType": orders("Entries")}]}),
                ledger(&choice),
            ],
        ),
        (
            "an option definition",
            vec![
                events(),
                json!({"identity": orders("MaybeEvents"), "kind": "option",
                    "inner": orders("EventSeq")}),
                ledger(&orders("MaybeEvents")),
            ],
        ),
        (
            "a map value",
            vec![
                json!({"identity": orders("EventMap"), "kind": "map",
                    "keys": "ix://filament/native/String", "values": orders("OrderPlaced"),
                    "bound": {"lower": 0}}),
                ledger(&orders("EventMap")),
            ],
        ),
        (
            "an inline map value",
            vec![ledger(&format!("Map<Text, {}>", orders("OrderPlaced")))],
        ),
    ];
    for (case, types) in cases {
        let built = event_package_selecting(
            types,
            &[("Ledger", "record_value_type")],
            &[(
                "ledger",
                Ty::Record(declaration_key("Ledger", "record_value_type")),
            )],
            &[comparing("filament.op.structural.eq", [0, 0])],
            |_| {},
        );
        assert_model_intake_malformed(case, &built);
    }
}

#[trace("TC-048", "TC-281", "FR-038-AC-635")]
#[test]
fn tc_281_equality_over_a_record_of_identities_and_scalars_stays_admitted() {
    let (package, evidence) = event_package_selecting(
        vec![
            value_type("Digit", "integer", Some(("0", "9"))),
            json!({"identity": orders("OrderRef"), "kind": "reference",
                "target": orders("Order")}),
            typed_object(
                "Holder",
                "record",
                &[],
                &[
                    field("link", &orders("OrderRef")),
                    field("digit", &orders("Digit")),
                    field("total", "ix://filament/native/Integer"),
                ],
            ),
        ],
        &[("Holder", "record_value_type")],
        &[(
            "holder",
            Ty::Record(declaration_key("Holder", "record_value_type")),
        )],
        &[comparing("filament.op.structural.eq", [0, 0])],
        |_| {},
    );
    match read_with(&package, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(_) => {}
        other => panic!("equality over a record of identities and scalars must admit: {other:?}"),
    }
}

#[trace("TC-048", "FR-038-AC-635")]
#[test]
fn tc_048_equality_over_a_record_with_named_maps_of_scalars_stays_admitted() {
    let (package, evidence) = event_package_selecting(
        vec![
            json!({"identity": orders("Flag"), "kind": "alias",
                "target": "ix://filament/native/Boolean"}),
            json!({"identity": orders("Flags"), "kind": "map",
                "keys": "ix://filament/native/Text", "values": "ix://filament/native/Boolean", "bound": {"lower": 0}}),
            json!({"identity": orders("AliasedFlags"), "kind": "map",
                "keys": "ix://filament/native/Text", "values": orders("Flag"), "bound": {"lower": 0}}),
            typed_object(
                "Holder",
                "record",
                &[],
                &[
                    field("flags", &orders("Flags")),
                    field("aliased", &orders("AliasedFlags")),
                ],
            ),
        ],
        &[("Holder", "record_value_type")],
        &[(
            "holder",
            Ty::Record(declaration_key("Holder", "record_value_type")),
        )],
        &[comparing("filament.op.structural.eq", [0, 0])],
        |_| {},
    );
    match read_with(&package, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(_) => {}
        other => panic!("equality over a record with named maps of scalars must admit: {other:?}"),
    }
}

#[trace("TC-048", "FR-038-AC-681")]
#[test]
fn tc_048_fields_holding_event_values_refuse_at_model_intake() {
    for kind in ["entity", "record"] {
        for inherited in [false, true] {
            for holds_event in [false, true] {
                let leaf = if holds_event {
                    orders("OrderPlaced")
                } else {
                    "ix://filament/native/Integer".to_owned()
                };
                let cases = [
                    ("direct", leaf.clone(), vec![]),
                    (
                        "alias",
                        orders("Held"),
                        vec![json!({"identity": orders("Held"), "kind": "alias", "target": leaf})],
                    ),
                    (
                        "sequence",
                        orders("Held"),
                        vec![
                            json!({"identity": orders("Held"), "kind": "sequence", "items": leaf}),
                        ],
                    ),
                    (
                        "map",
                        orders("Held"),
                        vec![
                            json!({"identity": orders("Held"), "kind": "map", "keys": "ix://filament/native/Text", "values": leaf, "bound": {"lower": 0}}),
                        ],
                    ),
                    (
                        "option of sequence",
                        orders("Maybe"),
                        vec![
                            json!({"identity": orders("Held"), "kind": "sequence", "items": leaf}),
                            json!({"identity": orders("Maybe"), "kind": "option", "inner": orders("Held")}),
                        ],
                    ),
                    (
                        "alias of sequence",
                        orders("Alias"),
                        vec![
                            json!({"identity": orders("Held"), "kind": "sequence", "items": leaf}),
                            json!({"identity": orders("Alias"), "kind": "alias", "target": orders("Held")}),
                        ],
                    ),
                ];
                for (case, type_ref, mut types) in cases {
                    let supertypes = if inherited { &["Base"][..] } else { &[] };
                    if inherited {
                        types.push(typed_object("Base", kind, &[], &[]));
                    }
                    types.push(typed_object(
                        "Holder",
                        kind,
                        supertypes,
                        &[field("held", &type_ref)],
                    ));
                    let built = event_package_selecting(types, &[], &[], &[], |_| {});
                    if holds_event {
                        assert_model_intake_malformed(case, &built);
                    } else {
                        assert_admits(case, &built);
                    }
                }
            }
        }
    }
}

#[trace("TC-048", "FR-038-AC-682")]
#[test]
fn tc_048_rendered_collection_field_type_refs_refuse_at_model_intake() {
    for kind in ["entity", "record"] {
        for type_ref in [
            "Map<Text, ix://filament/native/Integer>",
            "Map<Text, ix://acme/orders/OrderPlaced>",
            "Sequence<ix://filament/native/Integer>",
        ] {
            let built = event_package_selecting(
                vec![typed_object(
                    "Holder",
                    kind,
                    &[],
                    &[field("held", type_ref)],
                )],
                &[],
                &[],
                &[],
                |_| {},
            );
            assert_model_intake_malformed(type_ref, &built);
        }
        let built = event_package_selecting(
            vec![
                json!({"identity": orders("ClockMap"), "kind": "map", "keys": "ix://filament/native/Text", "values": "ix://filament/native/Clock", "bound": {"lower": 0}}),
                typed_object("Holder", kind, &[], &[field("held", &orders("ClockMap"))]),
            ],
            &[],
            &[],
            &[],
            |_| {},
        );
        assert_admits("a named map definition", &built);
    }
}

fn assert_model_intake_malformed(
    case: &str,
    (package, evidence): &(Value, CheckedPackageEvidence),
) {
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with(package, evidence, CheckedPackageReadLimits::bounded())
    else {
        panic!("{case} must refuse at model intake");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidModelBinding,
        "{case}"
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::MalformedDeclaration),
        "{case}"
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(root_owner(package, IDENTITY).as_str()),
        "{case}"
    );
}

// --- event field projection --------------------------------------------------

/// `Base { source: Integer }` and `Tick: Base { amount: Integer,
/// armed: Boolean, note?: Integer }`, both event types.
fn tick_events() -> Vec<Value> {
    let integer = "ix://filament/native/Integer";
    vec![
        typed_object("Base", "event", &[], &[field("source", integer)]),
        typed_object(
            "Tick",
            "event",
            &["Base"],
            &[
                field("amount", integer),
                field("armed", "ix://filament/native/Boolean"),
                field("note", integer).optional(),
            ],
        ),
    ]
}

/// The model declaration nodes of [`tick_events`].
const TICK_NODES: [(&str, &str); 2] = [("Tick", "event_type"), ("Base", "event_type")];

fn tick() -> Ty {
    Ty::Record(declaration_key("Tick", "event_type"))
}

/// `filament.op.record.project` of the field `name` of the declaration
/// `declaring` (`(short name, form)`), typed `result`, over operand `operand`.
fn projected(declaring: (&str, &str), name: &'static str, result: Ty, operand: usize) -> Applied {
    Applied {
        operator: "query",
        identity: "filament.op.record.project",
        member: Some((declaration_key(declaring.0, declaring.1), name)),
        result,
        operands: vec![operand],
    }
}

/// The projection of the field `name` that `Tick` exposes, over operand 0.
fn tick_field(name: &'static str, result: Ty) -> Applied {
    projected(("Tick", "event_type"), name, result, 0)
}

/// [`event_package_selecting`] over [`tick_events`] and `added`, with the
/// declaration nodes of both and of `declared`.
fn tick_package(
    added: Vec<Value>,
    declared: &[(&str, &str)],
    parameters: &[(&str, Ty)],
    applications: &[Applied],
    edit: impl FnOnce(&mut Vec<Value>),
) -> (Value, CheckedPackageEvidence) {
    let mut types = tick_events();
    types.extend(added);
    let declared: Vec<(&str, &str)> = TICK_NODES
        .into_iter()
        .chain(declared.iter().copied())
        .collect();
    event_package_selecting(types, &declared, parameters, applications, edit)
}

fn assert_admits(case: &str, (package, evidence): &(Value, CheckedPackageEvidence)) {
    match read_with(package, evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(_) => {}
        other => panic!("{case} must admit: {other:?}"),
    }
}

/// Asserts the read refuses `code`/`cause` at `member` of the body of the
/// package's application node number `application`.
fn assert_application_refusal(
    case: &str,
    (package, evidence): &(Value, CheckedPackageEvidence),
    application: usize,
    code: CheckedPackageRefusalCode,
    cause: CheckedPackageRefusalCause,
    member: &str,
) {
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .enumerate()
        .filter(|(_, node)| node["node_tag"] == "expression")
        .map(|(position, _)| position)
        .nth(application)
        .expect("application node");
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with(package, evidence, CheckedPackageReadLimits::bounded())
    else {
        panic!("{case} must refuse");
    };
    assert_eq!(refusal.code, code, "{case}");
    assert_eq!(refusal.cause, Some(cause), "{case}");
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/{member}").as_str()),
        "{case}"
    );
}

#[trace("TC-048", "TC-281", "FR-038-AC-640")]
#[test]
fn tc_048_a_field_of_an_event_typed_parameter_is_projected() {
    let note = Ty::Option(Box::new(Ty::Integer));
    for (name, result) in [
        ("amount", Ty::Integer),
        ("armed", Ty::Boolean),
        ("note", note),
        ("source", Ty::Integer),
    ] {
        let built = tick_package(
            Vec::new(),
            &[],
            &[("e", tick())],
            &[tick_field(name, result)],
            |_| {},
        );
        assert_admits(name, &built);
    }
}

#[trace("TC-048", "FR-038-AC-641")]
#[test]
fn tc_048_an_event_field_projection_refuses_a_wrong_name_result_or_read_form() {
    let read = |application: Applied| {
        tick_package(Vec::new(), &[], &[("e", tick())], &[application], |_| {})
    };
    assert_application_refusal(
        "an unknown field",
        &read(tick_field("missing", Ty::Integer)),
        0,
        CheckedPackageRefusalCode::IllTyped,
        CheckedPackageRefusalCause::OperatorIneligible,
        "operation/member/name",
    );
    assert_application_refusal(
        "amount typed Boolean",
        &read(tick_field("amount", Ty::Boolean)),
        0,
        CheckedPackageRefusalCode::IllTyped,
        CheckedPackageRefusalCause::OperatorIneligible,
        "result_type",
    );

    let (package, evidence) = tick_package(
        Vec::new(),
        &[],
        &[("e", tick())],
        &[tick_field("amount", Ty::Integer)],
        |nodes| {
            let node = nodes
                .iter_mut()
                .find(|node| node["node_tag"] == "expression")
                .expect("application node");
            node["body"]["operation"]["member"]["read_form"] = json!("bare");
        },
    );
    let position = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_tag"] == "expression")
        .expect("application node");
    let CheckedPackageV2ReadResult::Refused(refusal) =
        read_with(&package, &evidence, CheckedPackageReadLimits::bounded())
    else {
        panic!("a read_form on an event field projection must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/body/operation/member/read_form").as_str())
    );
}

#[trace("TC-048", "FR-038-AC-641")]
#[test]
fn tc_048_a_projection_other_than_of_the_operands_event_type_refuses_at_the_operand() {
    let optional = Ty::Option(Box::new(tick()));
    let cases = [
        (
            "source declared by the supertype",
            tick(),
            projected(("Base", "event_type"), "source", Ty::Integer, 0),
        ),
        (
            "amount declared by another event type",
            tick(),
            projected(("OrderPlaced", "event_type"), "amount", Ty::Integer, 0),
        ),
        (
            "amount declared by a record value type",
            tick(),
            projected(("Money", "record_value_type"), "amount", Ty::Integer, 0),
        ),
        (
            "a parameter typed Option<Tick>",
            optional,
            tick_field("amount", Ty::Integer),
        ),
    ];
    for (case, parameter, application) in cases {
        let built = tick_package(Vec::new(), &[], &[("e", parameter)], &[application], |_| {});
        assert_ineligible_operand(case, &built, 0, 0);
    }
}

#[trace("TC-048", "FR-038-AC-641")]
#[test]
fn tc_048_only_the_event_field_projection_recovers_an_event_type() {
    let money = Ty::Record(declaration_key("Money", "record_value_type"));
    let record = tick_package(
        Vec::new(),
        &[],
        &[("held", money)],
        &[tick_field("amount", Ty::Integer)],
        |_| {},
    );
    assert_application_refusal(
        "a record parameter projected under the Tick declaration",
        &record,
        0,
        CheckedPackageRefusalCode::MissingDeclaration,
        CheckedPackageRefusalCause::MissingSelection,
        "operation/member/declaration",
    );

    let order = Ty::Reference(declaration_key("Order", OBJECT));
    let dispatched = tick_package(
        Vec::new(),
        &[],
        &[("receiver", order)],
        &[Applied {
            operator: "call",
            identity: "filament.op.model.dispatch_call",
            member: Some((declaration_key("Tick", "event_type"), "amount")),
            result: Ty::Integer,
            operands: vec![0],
        }],
        |nodes| {
            let node = nodes
                .iter_mut()
                .find(|node| node["node_tag"] == "expression")
                .expect("application node");
            node["body"]["operation"]["member"]["kind"] = json!("operation");
        },
    );
    assert_application_refusal(
        "an operation member naming Tick",
        &dispatched,
        0,
        CheckedPackageRefusalCode::MissingDeclaration,
        CheckedPackageRefusalCause::MissingSelection,
        "operation/member/declaration",
    );
}

#[trace("TC-048", "FR-038-AC-681")]
#[test]
fn tc_048_an_event_holding_field_refuses_before_any_projection() {
    let holder = || Ty::Record(declaration_key("Holder", "record_value_type"));
    let read = |name: &'static str, result: Ty| {
        tick_package(
            vec![
                json!({"identity": orders("EventSeq"), "kind": "sequence",
                    "items": orders("OrderPlaced")}),
                typed_object(
                    "Holder",
                    "record",
                    &[],
                    &[field("entries", &orders("EventSeq"))],
                ),
                typed_object(
                    "Logged",
                    "event",
                    &[],
                    &[
                        field("held", &orders("Holder")),
                        field("count", "ix://filament/native/Integer"),
                    ],
                ),
            ],
            &[("Holder", "record_value_type"), ("Logged", "event_type")],
            &[("e", Ty::Record(declaration_key("Logged", "event_type")))],
            &[projected(("Logged", "event_type"), name, result, 0)],
            |_| {},
        )
    };
    assert_model_intake_malformed(
        "held typed as its event-holding record",
        &read("held", holder()),
    );
    assert_model_intake_malformed("held typed Integer", &read("held", Ty::Integer));
    assert_model_intake_malformed("the sibling field count", &read("count", Ty::Integer));
}

/// A position that reads a projection node: the parameters after `e`, the
/// field of `Tick` projected and its type, the application that reads it and
/// which of its arguments holds the read.
struct Position {
    case: &'static str,
    parameters: Vec<(&'static str, Ty)>,
    field: (&'static str, Ty),
    reader: Applied,
    argument: usize,
}

#[trace("TC-048", "FR-038-AC-642", "FR-038-AC-633")]
#[test]
fn tc_048_a_binder_operand_reads_an_event_field_projection_node() {
    const UNION: &str = "qualified:Shape";
    let integers = Ty::Collection(Kind::Set, Box::new(Ty::Integer), None);
    let flags = Ty::Collection(Kind::Set, Box::new(Ty::Boolean), None);
    let reader = |operator: &'static str, identity: &'static str, result: Ty, operands| Applied {
        operator,
        identity,
        member: None,
        result,
        operands,
    };
    // Operand 0 is `e`; the projection node follows the parameters.
    let positions = [
        Position {
            case: "control.let bound value",
            parameters: vec![("kept", Ty::Integer)],
            field: ("amount", Ty::Integer),
            reader: reader("let", "filament.op.control.let", Ty::Integer, vec![2, 1]),
            argument: 0,
        },
        Position {
            case: "collection.forall body",
            parameters: vec![("all", integers), ("each", Ty::Integer)],
            field: ("armed", Ty::Boolean),
            reader: reader(
                "quantify",
                "filament.op.collection.forall",
                Ty::Boolean,
                vec![1, 3],
            ),
            argument: 1,
        },
        Position {
            case: "collection.fold step",
            parameters: vec![("all", flags), ("each", Ty::Boolean), ("seed", Ty::Boolean)],
            field: ("armed", Ty::Boolean),
            reader: reader(
                "collection",
                "filament.op.collection.fold",
                Ty::Boolean,
                vec![1, 4, 3],
            ),
            argument: 1,
        },
        Position {
            case: "control.case arm body",
            parameters: vec![("choice", Ty::Record(UNION.to_owned()))],
            field: ("armed", Ty::Boolean),
            reader: reader("case", "filament.op.control.case", Ty::Boolean, vec![1, 2]),
            argument: 1,
        },
    ];
    for position in positions {
        let Position {
            case,
            parameters,
            field,
            reader,
            argument,
        } = position;
        let mut bound = vec![("e", tick())];
        bound.extend(parameters);
        // `reads_event` replaces the reference to the projection node with one
        // to `e` itself.
        for reads_event in [false, true] {
            let built = tick_package(
                Vec::new(),
                &[],
                &bound,
                &[
                    tick_field(field.0, field.1.clone()),
                    Applied {
                        operator: reader.operator,
                        identity: reader.identity,
                        member: None,
                        result: reader.result.clone(),
                        operands: reader.operands.clone(),
                    },
                ],
                |nodes| {
                    if case == "control.case arm body" {
                        let mut union = wire_node(
                            UNION,
                            "composite_type",
                            "union",
                            UNION,
                            &[],
                            json!({"term": "aggregate",
                                "members": [bound_as("Only", empty())]}),
                        );
                        union["occurrences"] = json!([{"role": "declaration", "ordinal": 0}]);
                        union["declaration"] = json!({"qualified_name": ["Shape"]});
                        nodes.push(owned_structural_node(
                            union,
                            source_owner(&fixture_source()),
                        ));
                    }
                    let node = nodes
                        .iter_mut()
                        .rfind(|node| node["node_tag"] == "expression")
                        .expect("reading node");
                    let mut read = node["body"]["arguments"][argument].take();
                    if reads_event {
                        read = reference("value/parameter/e");
                    }
                    node["body"]["arguments"][argument] = match case {
                        "control.let bound value" => {
                            let mut binding = bound_as("kept", read);
                            binding["binder"] = node_id("value/parameter/kept");
                            binding
                        }
                        "collection.forall body" => bound_as("each", read),
                        "collection.fold step" => {
                            node["body"]["operation"]["member"] = json!({
                                "kind": "type_argument",
                                "declaration": node["body"]["result_type"].clone(),
                            });
                            bound_as(
                                "acc",
                                json!({"term": "aggregate",
                                    "members": [bound_as("each", read)]}),
                            )
                        }
                        _ => bound_as(
                            "Only",
                            json!({"term": "aggregate", "members": [empty(), read]}),
                        ),
                    };
                },
            );
            if reads_event {
                assert_ineligible_operand(case, &built, 1, argument);
            } else {
                assert_admits(case, &built);
            }
        }
    }
}

#[trace("TC-048", "FR-038-AC-642")]
#[test]
fn tc_048_a_forall_over_events_refuses_whatever_its_body_projects() {
    let events = Ty::Collection(Kind::Set, Box::new(tick()), None);
    let built = tick_package(
        Vec::new(),
        &[],
        &[("e", tick()), ("ticks", events), ("each", Ty::Boolean)],
        &[
            tick_field("armed", Ty::Boolean),
            Applied {
                operator: "quantify",
                identity: "filament.op.collection.forall",
                member: None,
                result: Ty::Boolean,
                operands: vec![1, 3],
            },
        ],
        |nodes| {
            let node = nodes
                .iter_mut()
                .rfind(|node| node["node_tag"] == "expression")
                .expect("quantifier node");
            let read = node["body"]["arguments"][1].take();
            node["body"]["arguments"][1] = bound_as("each", read);
        },
    );
    assert_ineligible_operand("a forall over a set of Tick", &built, 1, 0);
}

#[trace("TC-048", "FR-038-AC-643")]
#[test]
fn tc_048_a_malformed_event_declaration_refuses_at_the_model_root_owner() {
    let integer = "ix://filament/native/Integer";
    let zeta = || {
        json!({"identity": orders("Zeta"), "kind": "sequence",
            "items": integer})
    };
    // `Tick` with one more field of the record `Money`, which holds no event,
    // edited by `supertypes` and `next`.
    let read = |supertypes: &[&str], next: Option<&str>, projects: bool| {
        let mut fields = vec![
            field("amount", integer),
            field("armed", "ix://filament/native/Boolean"),
            field("price", &orders("Money")),
        ];
        if let Some(next) = next {
            fields.push(field("next", &orders(next)));
        }
        let types = vec![
            typed_object("Base", "event", &[], &[field("source", integer)]),
            typed_object("Tick", "event", supertypes, &fields),
            zeta(),
        ];
        let applications = if projects {
            vec![tick_field("armed", Ty::Boolean)]
        } else {
            Vec::new()
        };
        event_package_selecting(types, &TICK_NODES, &[("e", tick())], &applications, |_| {})
    };
    let malformed = (
        CheckedPackageRefusalCode::InvalidModelBinding,
        CheckedPackageRefusalCause::MalformedDeclaration,
    );
    let missing = (
        CheckedPackageRefusalCode::MissingDeclaration,
        CheckedPackageRefusalCause::MissingName,
    );
    let cases: [(&str, &[&str], Option<&str>, _); 4] = [
        (
            "a field naming an event type",
            &["Base"],
            Some("Base"),
            malformed,
        ),
        ("a record supertype", &["Money"], None, malformed),
        ("a sequence supertype", &["Zeta"], None, malformed),
        ("an absent supertype", &["Absent"], None, missing),
    ];
    for projects in [false, true] {
        assert_admits(
            "an event supertype and a record-typed field",
            &read(&["Base"], None, projects),
        );
        for (case, supertypes, next, (code, cause)) in cases {
            let (package, evidence) = read(supertypes, next, projects);
            let CheckedPackageV2ReadResult::Refused(refusal) =
                read_with(&package, &evidence, CheckedPackageReadLimits::bounded())
            else {
                panic!("{case} must refuse, projects {projects}");
            };
            assert_eq!(refusal.code, code, "{case}, projects {projects}");
            assert_eq!(refusal.cause, Some(cause), "{case}, projects {projects}");
            assert_eq!(
                refusal.loci[0].path.as_ref().map(|path| path.as_str()),
                Some(root_owner(&package, IDENTITY).as_str()),
                "{case}, projects {projects}"
            );
        }
    }
}

#[trace("TC-048", "FR-038-AC-680")]
#[test]
fn tc_048_event_operations_and_relationships_refuse_at_the_model_root_owner() {
    for projects in [false, true] {
        for member in ["operations", "relationships"] {
            for state in ["absent", "empty", "populated"] {
                let mut event = typed_object(
                    "Tick",
                    "event",
                    &[],
                    &[field("armed", "ix://filament/native/Boolean")],
                );
                match state {
                    "absent" => {
                        event.as_object_mut().expect("event").remove(member);
                    }
                    "empty" => event[member] = json!([]),
                    _ => {
                        event[member] = if member == "operations" {
                            json!([{"identity": format!("{}/act", orders("Tick")), "name": "act", "params": []}])
                        } else {
                            json!([{
                                "identity": format!("{}/link", orders("Tick")),
                                "category": "structural", "composite": false, "direction": "bidirectional",
                                "sourceEnd": {"role": "from", "type": orders("Order"), "multiplicity": {"lower": 0, "upper": 1, "ordered": false, "unique": true}},
                                "targetEnd": {"role": "to", "type": orders("Order"), "multiplicity": {"lower": 0, "upper": 1, "ordered": false, "unique": true}}
                            }])
                        }
                    }
                }
                let applications = if projects {
                    vec![tick_field("armed", Ty::Boolean)]
                } else {
                    Vec::new()
                };
                let built = event_package_selecting(
                    vec![typed_object("Base", "event", &[], &[]), event],
                    &TICK_NODES,
                    &[("e", tick())],
                    &applications,
                    |_| {},
                );
                if state != "populated" {
                    assert_admits(member, &built);
                    continue;
                }
                let (package, evidence) = built;
                let CheckedPackageV2ReadResult::Refused(refusal) =
                    read_with(&package, &evidence, CheckedPackageReadLimits::bounded())
                else {
                    panic!("event {member} must refuse, projects {projects}");
                };
                assert_eq!(
                    refusal.code,
                    CheckedPackageRefusalCode::InvalidModelBinding,
                    "{member}"
                );
                assert_eq!(
                    refusal.cause,
                    Some(CheckedPackageRefusalCause::MalformedDeclaration),
                    "{member}"
                );
                assert_eq!(
                    refusal.loci[0].path.as_ref().map(|path| path.as_str()),
                    Some(root_owner(&package, IDENTITY).as_str()),
                    "{member}"
                );
            }
        }
    }
}

/// IR-level read of the supertype rule: a record specializing a value
/// definition refuses the same way wherever the definition sorts.
#[trace("TC-048", "FR-208-AC-12")]
#[test]
fn tc_048_a_record_supertype_naming_a_value_definition_refuses_wherever_it_sorts() {
    for name in ["Alpha", "Zeta"] {
        let (package, evidence) = event_package_selecting(
            vec![
                typed_object("Holder", "record", &[name], &[]),
                json!({"identity": orders(name), "kind": "sequence",
                    "items": "ix://filament/native/Integer"}),
            ],
            &[],
            &[],
            &[],
            |_| {},
        );
        let CheckedPackageV2ReadResult::Refused(refusal) =
            read_with(&package, &evidence, CheckedPackageReadLimits::bounded())
        else {
            panic!("a record specializing the sequence {name} must refuse");
        };
        assert_eq!(
            (refusal.code, refusal.cause),
            (
                CheckedPackageRefusalCode::InvalidModelBinding,
                Some(CheckedPackageRefusalCause::MalformedDeclaration)
            ),
            "{name}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|path| path.as_str()),
            Some(root_owner(&package, IDENTITY).as_str()),
            "{name}"
        );
    }
}

#[trace("TC-048", "FR-038-AC-640")]
#[test]
fn tc_048_a_field_of_an_event_supertype_cycle_is_projected() {
    let integer = "ix://filament/native/Integer";
    let (package, evidence) = event_package_selecting(
        vec![
            typed_object("Left", "event", &["Right"], &[field("left", integer)]),
            typed_object("Right", "event", &["Left"], &[field("right", integer)]),
        ],
        &[("Left", "event_type")],
        &[("e", Ty::Record(declaration_key("Left", "event_type")))],
        &[projected(("Left", "event_type"), "right", Ty::Integer, 0)],
        |_| {},
    );
    assert_admits(
        "a field of the other member of the cycle",
        &(package, evidence),
    );
}

#[path = "checked_package_v2_funded_fields.rs"]
mod funded_fields;

#[path = "checked_package_v2_type_invariants.rs"]
mod type_invariants;

#[trace("FR-352-AC-48", "FR-352-AC-3")]
#[test]
fn nested_option_reference_projection_keeps_each_target_and_missing_child_authority() {
    use filament_contract_model::NativeJoinBudget;
    let selected = document(vec![
        object("Node", &[], &[]),
        object("OtherNode", &[], &[]),
    ]);
    let (mut wire, evidence, _) =
        package(&selected, &[("Node", OBJECT), ("OtherNode", OBJECT)], &[]);
    let mut optional_positions = Vec::new();
    for name in ["Node", "OtherNode"] {
        let target = declaration_key(name, OBJECT);
        let reference_key = format!("composite_type/reference/{target}");
        wire["semantic_graph"]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(wire_node(
                &reference_key,
                "composite_type",
                "reference",
                &reference_key,
                &[&target],
                json!({"term":"aggregate","members":[reference(&target)]}),
            ));
        let mut inner = reference_key;
        for _ in 0..2 {
            let key = format!("composite_type/option/{inner}");
            wire["semantic_graph"]["nodes"]
                .as_array_mut()
                .unwrap()
                .push(wire_node(
                    &key,
                    "composite_type",
                    "option",
                    &key,
                    &[&inner],
                    json!({"term":"aggregate","members":[reference(&inner)]}),
                ));
            inner = key;
        }
        optional_positions.push(wire["semantic_graph"]["nodes"].as_array().unwrap().len() - 1);
    }
    settle(&mut wire);
    index_fixture_node_ids(&mut wire);
    let admitted = match read_with(&wire, &evidence, CheckedPackageReadLimits::bounded()) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("nested reference fixture must admit: {other:?}"),
    };
    let rows = ["Node", "OtherNode"].map(|name| {
        SelectedExactDeclarationRow::new(
            serde_json::from_value(node_id(&declaration_key(name, OBJECT))).unwrap(),
            IDENTITY,
            SelectedExactDeclarationForm::ObjectType,
            orders(name),
            SelectedExactIdentity::Object(EffectiveId::new(
                None,
                OriginalDeclarationKey::new(IDENTITY, orders(name)),
            )),
        )
    });
    let identities = SelectedExactIdentities::from_stage_rows(
        &admitted,
        rows.clone(),
        [],
        &mut NativeJoinBudget::new(100_000, 100_000),
        &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
    )
    .unwrap();
    for (index, position) in optional_positions.into_iter().enumerate() {
        let requested: CheckedNodeId =
            serde_json::from_value(wire["semantic_graph"]["nodes"][position]["node_id"].clone())
                .unwrap();
        let SelectedExactIdentity::Object(effective) = &rows[index].exact_identity else {
            panic!("object identity")
        };
        let mut ample = NativeJoinBudget::new(100_000, 100_000);
        let mut ample_account =
            filament_contract_model::test_support::read_account_with_work(ample.work_limit());
        let projected = admitted
            .project_exact_type(
                &requested,
                &identities,
                &mut ample,
                &mut ample_account.cursor(),
            )
            .unwrap();
        assert_eq!(
            projected.value_type(),
            &ValueType::option(ValueType::option(ValueType::Reference(effective.clone())))
        );
        assert_eq!(projected.node(), &requested);
        assert_eq!(projected.type_node(), &requested);
        let required = crate::native_join_budget::projection_charge(&ample, &mut ample_account);
        let mut exact = NativeJoinBudget::new(required.work, required.storage);
        let mut exact_account =
            filament_contract_model::test_support::read_account_with_work(exact.work_limit());
        assert_eq!(
            admitted.clone().project_exact_type(
                &requested,
                &identities,
                &mut exact,
                &mut exact_account.cursor()
            ),
            Ok(projected)
        );
        let missing = SelectedExactIdentities::from_stage_rows(
            &admitted,
            [rows[1 - index].clone()],
            [],
            &mut NativeJoinBudget::new(100_000, 100_000),
            &mut filament_contract_model::test_support::read_account_with_work(100_000).cursor(),
        )
        .unwrap();
        let error = admitted
            .project_exact_type(
                &requested,
                &missing,
                &mut NativeJoinBudget::new(100_000, 100_000),
                &mut filament_contract_model::test_support::read_account_with_work(100_000)
                    .cursor(),
            )
            .unwrap_err();
        assert_eq!(
            error.code,
            ExactTypeProjectionErrorCode::UnavailableIdentityWitness
        );
        assert_eq!(error.requested.as_deref(), Some(&requested));
        assert_eq!(error.at.as_deref(), Some(&rows[index].structural_node));
        assert_eq!(error.form.as_deref(), Some("model/object_type"));
    }
}
