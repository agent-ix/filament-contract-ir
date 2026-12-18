use super::super::CheckedSemanticNodeV2;
use super::super::model_members::tests::{
    BYTES, ORDERS, RECORDED, differential_document, differential_documents, document, field,
    multiplicity, object_type, read,
};
use super::super::model_members::{
    Budget, DeclarationForm, MemberKind, ModelFailure, ModelOwners, declaration_id, probe,
    read_semantic_ir, view_of,
};
use super::*;
use crate::checked_package::shared::CheckedPackageLimit;
use crate::checked_package::v2::{CheckedNodeKind, CheckedTraversalCharge, ScalarTypeForm};
use filament_exact::{
    EffectiveId, MemberId, MemberOwner, NodeKey, OriginalDeclarationKey, PathSegment,
};
use ix_trace_rs::trace;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Default)]
struct TupleReadBudget {
    deny_at: Option<usize>,
    charges: Vec<CheckedTraversalCharge>,
}

impl crate::checked_package::v2::CheckedTraversalBudget for TupleReadBudget {
    type Error = &'static str;

    fn charge(&mut self, event: CheckedTraversalCharge) -> Result<(), Self::Error> {
        let call = self.charges.len();
        self.charges.push(event);
        if self.deny_at == Some(call) {
            Err("tuple budget denied")
        } else {
            Ok(())
        }
    }
}

fn tuple_read_fixture(
    positions: Value,
    mut types: Vec<Value>,
) -> (CheckedPackageV2, CheckedNodeId, CheckedNodeId) {
    types.insert(
        0,
        json!({
            "identity": format!("{ORDERS}Pair"),
            "displayName": "Pair",
            "kind": {"module": "acme/orders", "name": "tuple"},
            "positions": positions
        }),
    );
    let mut selected = document(types);
    selected["constructs"].as_array_mut().unwrap().push(json!({
        "kind": {"module": "acme/orders", "name": "tuple"},
        "construct": {"meaning": "filament.meaning.model.tuple-value-type/v1"}
    }));
    let fixture = build_fixture(&selected, &[("Pair", DeclarationForm::TupleValueType)]);
    let id = id_at(&fixture, 0);
    let non_tuple = id_at(&fixture, 1);
    (fixture.package, id, non_tuple)
}

#[trace("FR-038-AC-686")]
#[test]
fn funded_model_tuple_positions_retain_empty_and_unmapped_slots_and_typed_stops() {
    const LOCUS: NativeJoinLocus = NativeJoinLocus {
        source: super::super::NativeJoinLocusSource::Package,
        form: "tuple_positions_test",
    };

    let positions = json!([
        {"identity": format!("{ORDERS}Pair/p0"), "typeRef": "ix://filament/native/Boolean"},
        {"identity": format!("{ORDERS}Pair/p1"), "typeRef": "ix://filament/native/Integer"},
        {"identity": format!("{ORDERS}Pair/p2"), "typeRef": "ix://filament/native/Integer"}
    ]);
    let (package, node, non_tuple) = tuple_read_fixture(positions, vec![]);
    let mut budget = TupleReadBudget::default();
    let positions = package
        .model_tuple_positions_with_budget(&node, &mut budget, LOCUS)
        .expect("complete selected tuple positions");
    assert_eq!(positions.positions().len(), 3);
    for (position, expected) in [
        CheckedMemberType::Boolean,
        CheckedMemberType::Integer,
        CheckedMemberType::Integer,
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(positions.positions()[position].position(), position);
        assert_eq!(
            positions.positions()[position].member_type(),
            Some(expected)
        );
    }

    let option = format!("{ORDERS}MaybeFlag");
    let (one, one_node, _) = tuple_read_fixture(
        json!([{"identity": format!("{ORDERS}Pair/p0"), "typeRef": option}]),
        vec![
            json!({"identity": option, "kind": "option", "inner": "ix://filament/native/Boolean"}),
        ],
    );
    let mut budget = TupleReadBudget::default();
    let one_position = one
        .model_tuple_positions_with_budget(&one_node, &mut budget, LOCUS)
        .expect("one selected tuple position");
    assert_eq!(one_position.positions().len(), 1);
    assert_eq!(one_position.positions()[0].position(), 0);
    assert_eq!(
        one_position.positions()[0].member_type(),
        Some(&CheckedMemberType::Option(Box::new(
            CheckedMemberType::Boolean
        )))
    );

    let reservations: Vec<_> = budget
        .charges
        .iter()
        .enumerate()
        .filter_map(|(index, event)| match event {
            CheckedTraversalCharge::AllocationReservation { bytes, .. } => Some((index, *bytes)),
            _ => None,
        })
        .collect();
    let [
        (_, output),
        (resolve_at, _),
        (_, _),
        (_, wrapper),
        (copy_at, copy),
    ] = reservations.as_slice()
    else {
        panic!("expected output, alias and layer vectors, member wrapper, and public wrapper");
    };
    assert_eq!(*output, size_of::<CheckedModelTuplePosition>());
    assert_eq!(*wrapper, size_of::<MemberType>());
    assert_eq!(*copy, size_of::<CheckedMemberType>());
    for deny_at in [0, *resolve_at, *copy_at] {
        let mut denied = TupleReadBudget {
            deny_at: Some(deny_at),
            ..Default::default()
        };
        assert!(matches!(
            one.model_tuple_positions_with_budget(&one_node, &mut denied, LOCUS),
            Err(CheckedModelTupleReadError::Budget("tuple budget denied"))
        ));
        assert_eq!(denied.charges, budget.charges[..=deny_at]);
    }

    // Public admission rejects native Text in a tuple. Change only the middle
    // type in the admitted retained table to exercise the unmapped branch.
    let mut unmapped = package.clone();
    let tuple_key = format!("{ORDERS}Pair");
    std::sync::Arc::make_mut(&mut unmapped.models).models[0]
        .tuple_types
        .get_mut(tuple_key.as_str())
        .expect("selected tuple table")[1] = SelectedTypeRef::Native(NativeTypeRef::Text);
    let mut budget = TupleReadBudget::default();
    let positions = unmapped
        .model_tuple_positions_with_budget(&node, &mut budget, LOCUS)
        .expect("unmapped member remains a position");
    assert_eq!(positions.positions().len(), 3);
    for (position, expected) in [
        Some(&CheckedMemberType::Boolean),
        None,
        Some(&CheckedMemberType::Integer),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(positions.positions()[position].position(), position);
        assert_eq!(positions.positions()[position].member_type(), expected);
    }

    // Selected-model admission rejects authored empty tuples. Exercise the
    // defensive reader branch by clearing an already-admitted retained vector.
    let mut empty = package.clone();
    std::sync::Arc::make_mut(&mut empty.models).models[0]
        .tuple_types
        .get_mut(tuple_key.as_str())
        .expect("selected tuple table")
        .clear();
    assert!(
        empty
            .model_tuple_positions_with_budget(&node, &mut TupleReadBudget::default(), LOCUS)
            .expect("empty retained tuple")
            .positions()
            .is_empty()
    );

    let unknown = MemberType::Uuid
        .node_id("checked")
        .expect("unknown node id");
    assert_eq!(
        package
            .model_tuple_positions_with_budget(&unknown, &mut TupleReadBudget::default(), LOCUS)
            .unwrap_err()
            .code(),
        CheckedModelTupleReadErrorCode::UnknownNode
    );
    assert_eq!(
        package
            .model_tuple_positions_with_budget(&non_tuple, &mut TupleReadBudget::default(), LOCUS)
            .unwrap_err()
            .code(),
        CheckedModelTupleReadErrorCode::NotModelTupleType
    );
}

/// Trace: FR-038-AC-475.
#[trace("FR-038-AC-475")]
#[test]
fn population_catalog_defensively_refuses_a_retained_unresolved_member() {
    use crate::checked_package::v2::{
        CheckedModelPopulationCatalogError, CheckedModelPopulationCatalogLimits,
        CheckedModelPopulationMemberUnresolved,
    };

    let mut fixture = build_fixture(&ledger(), &[("Ledger", DeclarationForm::ObjectType)]);
    let model = &mut std::sync::Arc::make_mut(&mut fixture.package.models).models[0];
    model
        .populations
        .insert_unmetered("ix://acme/orders/population/Unresolved".into());
    let mut unresolved = crate::checked_package::v2::model_members::SortedSet::new();
    unresolved.insert_unmetered("ix://acme/orders/Missing".into());
    model
        .population_members
        .insert_unmetered("ix://acme/orders/population/Unresolved".into(), unresolved);
    let result =
        fixture
            .package
            .selected_model_population_catalog(CheckedModelPopulationCatalogLimits {
                work: 1_000_000,
                entries: 100,
            });
    assert!(matches!(
        result,
        Err(CheckedModelPopulationCatalogError::UnresolvedMember {
            locus,
            reason: CheckedModelPopulationMemberUnresolved::MissingType,
        }) if locus.model_identity == "acme/orders"
            && locus.population == Some("ix://acme/orders/population/Unresolved")
            && locus.member == Some("ix://acme/orders/Missing")
    ));
}

#[test]
fn exact_stage_rows_join_selected_original_declaration() {
    use crate::checked_package::v2::{
        ExactTypeProjectionErrorCode as Code, SelectedExactDeclarationForm as Form,
        SelectedExactDeclarationRow as Row, SelectedExactIdentities, SelectedExactIdentity,
    };

    let fixture = build_fixture(
        &ledger(),
        &[
            ("Ledger", DeclarationForm::ObjectType),
            ("Base", DeclarationForm::ObjectType),
        ],
    );
    let structural = id_at(&fixture, 0);
    let (document, original, form) = fixture
        .package
        .models
        .selected_declaration(&structural)
        .expect("selected declaration");
    assert_eq!(form, DeclarationForm::ObjectType);
    assert_eq!(original, format!("{ORDERS}Ledger"));
    let row = Row::new(
        structural.clone(),
        document,
        Form::ObjectType,
        original,
        SelectedExactIdentity::Object(EffectiveId::new(
            None,
            OriginalDeclarationKey::new(document, original),
        )),
    );
    let selected = SelectedExactIdentities::from_stage_rows(
        &fixture.package,
        [row.clone()],
        [],
        &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("matching selected row");
    assert_eq!(selected.declaration_rows().count(), 1);

    let mut wrong_document = row.clone();
    wrong_document.selected_document = "another/document".into();
    assert_eq!(
        SelectedExactIdentities::from_stage_rows(
            &fixture.package,
            [wrong_document],
            [],
            &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
        )
        .expect_err("foreign selected document")
        .code,
        Code::MismatchedIdentityWitness,
    );
    let mut wrong_form = row.clone();
    wrong_form.form = Form::RecordValueType;
    assert_eq!(
        SelectedExactIdentities::from_stage_rows(
            &fixture.package,
            [wrong_form],
            [],
            &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
        )
        .expect_err("wrong form")
        .code,
        Code::MismatchedIdentityWitness,
    );
    assert_eq!(
        SelectedExactIdentities::from_stage_rows(
            &fixture.package,
            [row.clone(), row],
            [],
            &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
        )
        .expect_err("competing rows")
        .code,
        Code::ConflictingIdentityWitness,
    );
    let mut foreign = selected.declaration_rows().next().expect("row").clone();
    foreign.structural_node.package = "foreign/package".into();
    assert_eq!(
        SelectedExactIdentities::from_stage_rows(
            &fixture.package,
            [foreign],
            [],
            &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
        )
        .expect_err("foreign structural node")
        .code,
        Code::ForeignNode,
    );
}

#[test]
fn distinct_selected_objects_cannot_claim_one_exact_identity() {
    use crate::checked_package::v2::{
        ExactTypeProjectionErrorCode as Code, SelectedExactDeclarationForm as Form,
        SelectedExactDeclarationRow as Row, SelectedExactIdentities, SelectedExactIdentity,
    };

    let first = format!("{ORDERS}First");
    let second = format!("{ORDERS}Second");
    let selected = document(vec![
        object_type(&first, &[], vec![]),
        object_type(&second, &[], vec![]),
    ]);
    let fixture = build_fixture(
        &selected,
        &[
            ("First", DeclarationForm::ObjectType),
            ("Second", DeclarationForm::ObjectType),
        ],
    );
    let first_node = id_at(&fixture, 0);
    let second_node = id_at(&fixture, 1);
    let (document, _, _) = fixture
        .package
        .models
        .selected_declaration(&first_node)
        .expect("first");
    let first_exact = EffectiveId::new(None, OriginalDeclarationKey::new(document, &first));
    let first_row = Row::new(
        first_node,
        document,
        Form::ObjectType,
        &*first,
        SelectedExactIdentity::Object(first_exact.clone()),
    );
    let duplicate = Row::new(
        second_node.clone(),
        document,
        Form::ObjectType,
        &*second,
        SelectedExactIdentity::Object(first_exact),
    );
    let refusal = SelectedExactIdentities::from_stage_rows(
        &fixture.package,
        [first_row.clone(), duplicate],
        [],
        &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
    )
    .expect_err("one Exact object cannot name two selected declarations");
    assert_eq!(refusal.code, Code::ConflictingIdentityWitness);
    assert_eq!(refusal.at.as_deref(), Some(&second_node));

    let second_exact = EffectiveId::new(None, OriginalDeclarationKey::new(document, &second));
    let distinct = Row::new(
        second_node,
        document,
        Form::ObjectType,
        &*second,
        SelectedExactIdentity::Object(second_exact),
    );
    assert_eq!(
        SelectedExactIdentities::from_stage_rows(
            &fixture.package,
            [first_row, distinct],
            [],
            &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
        )
        .expect("distinct Exact identities")
        .declaration_rows()
        .count(),
        2,
    );
}

#[test]
fn exact_reference_uses_the_selected_object_row() {
    use crate::checked_package::v2::{
        CompositeTypeForm, ExactTypeProjectionErrorCode as Code, ModelForm,
        SelectedExactDeclarationForm as Form, SelectedExactDeclarationRow as Row,
        SelectedExactIdentities, SelectedExactIdentity,
    };
    use filament_exact::ValueType;

    let mut fixture = build_fixture(
        &ledger(),
        &[
            ("Ledger", DeclarationForm::ObjectType),
            ("Base", DeclarationForm::ObjectType),
        ],
    );
    let object = id_at(&fixture, 0);
    let (document, original, _) = fixture
        .package
        .models
        .selected_declaration(&object)
        .expect("selected object");
    let effective = EffectiveId::new(None, OriginalDeclarationKey::new(document, original));
    let row = Row::new(
        object.clone(),
        document,
        Form::ObjectType,
        original,
        SelectedExactIdentity::Object(effective.clone()),
    );
    let rows = SelectedExactIdentities::from_stage_rows(
        &fixture.package,
        [row],
        [],
        &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("matching object row");

    let reference: CheckedNodeId = serde_json::from_value(json!({
        "package": "checked", "path": ["reference-to-ledger"], "ordinal": 0,
    }))
    .expect("reference ID");
    let mut reference_node = fixture.package.wire.semantic_graph.nodes[0].clone();
    reference_node.node_id = reference.clone();
    reference_node.semantic_type = reference.clone();
    reference_node.node_tag = "composite_type".into();
    reference_node.semantic_form = "reference".into();
    reference_node.declaration = None;
    reference_node.owner = None;
    reference_node.body = super::super::CheckedTerm::Aggregate {
        members: vec![super::super::CheckedTerm::Reference {
            target: object.clone(),
        }],
        temporal_profile: None,
    };
    std::sync::Arc::make_mut(&mut fixture.package.wire)
        .semantic_graph
        .nodes
        .push(reference_node.clone());
    std::sync::Arc::make_mut(&mut fixture.package.kinds)[0] =
        CheckedNodeKind::Model(ModelForm::ObjectType);
    std::sync::Arc::make_mut(&mut fixture.package.kinds)
        .push(CheckedNodeKind::CompositeType(CompositeTypeForm::Reference));
    fixture.package.node_index = super::super::retained_node_index(&fixture.package.wire).into();

    let projected = fixture
        .package
        .project_exact_type(
            &reference,
            &rows,
            &mut crate::checked_package::v2::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut crate::reader_test_account::read_account_with_work(39).cursor(),
        )
        .expect("witnessed reference");
    assert_eq!(projected.value_type(), &ValueType::Reference(effective));

    std::sync::Arc::make_mut(&mut fixture.package.models)
        .index
        .0
        .get_mut(&object)
        .expect("selected row")
        .node = "ix://acme/orders/Other".into();
    let refusal = fixture
        .package
        .project_exact_type(
            &reference,
            &rows,
            &mut crate::checked_package::v2::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut crate::reader_test_account::read_account_with_work(39).cursor(),
        )
        .expect_err("witness for old selected declaration");
    assert_eq!(refusal.code, Code::MismatchedIdentityWitness);
    assert_eq!(refusal.at.as_deref(), Some(&object));
}

#[test]
fn exact_field_rows_require_selected_record_and_original_field() {
    use crate::checked_package::v2::{
        ExactTypeProjectionErrorCode as Code, SelectedExactDeclarationForm as Form,
        SelectedExactDeclarationRow as Row, SelectedExactFieldRow as FieldRow,
        SelectedExactIdentities, SelectedExactIdentity,
    };

    let original = format!("{ORDERS}Receipt");
    let field_identity = format!("{original}/total");
    let mut record = object_type(
        original.as_str(),
        &[],
        vec![field(&original, "total", "ix://filament/native/Integer")],
    );
    record["kind"]["name"] = json!("record");
    let mut selected_document = document(vec![record]);
    selected_document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": "acme/orders", "name": "record"},
            "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
        }));
    let fixture = build_fixture(
        &selected_document,
        &[("Receipt", DeclarationForm::RecordValueType)],
    );
    let record_node = id_at(&fixture, 0);
    let (document, retained_original, _) = fixture
        .package
        .models
        .selected_declaration(&record_node)
        .expect("record");
    assert_eq!(retained_original, original);
    let key = NodeKey::new("checked", vec![PathSegment::Text("Receipt".into())], 0)
        .expect("Exact record key");
    let declaration = Row::new(
        record_node.clone(),
        document,
        Form::RecordValueType,
        original.as_str(),
        SelectedExactIdentity::Record(key.clone()),
    );
    let member = MemberId::new(MemberOwner::Node(key), "total").expect("field identity");
    let field = FieldRow::new(
        record_node,
        document,
        original.as_str(),
        field_identity.as_str(),
        member,
    );
    let rows = SelectedExactIdentities::from_stage_rows(
        &fixture.package,
        [declaration.clone()],
        [field.clone()],
        &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
        &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
    )
    .expect("matching field row");
    assert_eq!(rows.field_rows().len(), 1);

    let mut wrong_field = field.clone();
    wrong_field.field_original_identity = format!("{original}/other").into();
    assert_eq!(
        SelectedExactIdentities::from_stage_rows(
            &fixture.package,
            [declaration.clone()],
            [wrong_field],
            &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
        )
        .expect_err("wrong original field")
        .code,
        Code::MismatchedIdentityWitness,
    );
    assert_eq!(
        SelectedExactIdentities::from_stage_rows(
            &fixture.package,
            [],
            [field.clone()],
            &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
        )
        .expect_err("field has no declaration row")
        .code,
        Code::UnavailableIdentityWitness,
    );
    assert_eq!(
        SelectedExactIdentities::from_stage_rows(
            &fixture.package,
            [declaration],
            [field.clone(), field],
            &mut crate::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut crate::reader_test_account::read_account_with_work(u64::MAX).cursor(),
        )
        .expect_err("competing field rows")
        .code,
        Code::ConflictingIdentityWitness,
    );
}

/// [`read_semantic_ir`] without the field tables, which the lock stage builds.
fn unbuilt(document: &Value) -> DomainModel {
    let mut meter = WorkMeter::new(u64::MAX);
    match read_semantic_ir(
        view_of(document),
        "checked",
        &mut Budget::new(&mut meter, 0, BYTES),
        &crate::checked_package::v2::model_members::UnitRefs::default(),
    ) {
        Ok(model) => model,
        Err(_) => panic!("the document reads"),
    }
}

/// The work [`build_field_tables`] charges for `document` under no limit, and
/// the model it built the tables of.
fn built(document: &Value) -> (u64, DomainModel) {
    let mut models = [unbuilt(document)];
    let mut meter = WorkMeter::new(u64::MAX);
    build_field_tables(&mut models, &mut meter).expect("no limit is reached");
    let [model] = models;
    (meter.consumed(), model)
}

/// `count` object types `C1 .. Cn`, each declaring one field `f<k>` and
/// extending its predecessor.
fn chain_document(count: usize) -> Value {
    let node = |k: usize| format!("{ORDERS}C{k}");
    document(
        (1..=count)
            .map(|k| {
                let supertypes = if k == 1 { vec![] } else { vec![node(k - 1)] };
                let supertypes: Vec<&str> = supertypes.iter().map(String::as_str).collect();
                object_type(
                    &node(k),
                    &supertypes,
                    vec![field(
                        &node(k),
                        &format!("f{k}"),
                        "ix://filament/native/Integer",
                    )],
                )
            })
            .collect(),
    )
}

fn document_of(label: &str) -> Value {
    let (_, types) = differential_documents()
        .into_iter()
        .find(|(candidate, _)| *candidate == label)
        .expect("a recorded document");
    differential_document(&types)
}

fn exposed_identities(table: &FieldTable) -> Vec<&str> {
    table.exposed.iter().map(|entry| &*entry.identity).collect()
}

fn ordered_identities(table: &FieldTable) -> Vec<&str> {
    table
        .ordered_exposed
        .iter()
        .map(|slot| &*slot.entry.identity)
        .collect()
}

fn hidden_identities(table: &FieldTable) -> Vec<&str> {
    table.hidden.iter().map(AsRef::as_ref).collect()
}

fn table_for<'m>(model: &'m DomainModel, short: &str) -> &'m FieldTable {
    model
        .fields
        .of(&format!("{ORDERS}{short}"))
        .expect("a table for the type")
}

fn record_document(types: Vec<Value>) -> Value {
    let mut document = document(types);
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": "acme/orders", "name": "record"},
            "construct": {"meaning": "filament.meaning.model.record-value-type/v1"},
        }));
    document
}

fn record_type(short: &str, supertypes: &[&str], fields: Vec<Value>) -> Value {
    let mut record = object_type(&format!("{ORDERS}{short}"), supertypes, fields);
    record["kind"]["name"] = json!("record");
    record
}

/// Record fields retain the source order that an activation binder reads,
/// including reversed declarations and reversed supertype edges.
#[trace("TC-048", "FR-038-AC-325")]
#[test]
fn tc_048_record_field_table_preserves_source_order() {
    let base = format!("{ORDERS}Base");
    let mid = format!("{ORDERS}Mid");
    let leaf = format!("{ORDERS}Leaf");
    let p = format!("{ORDERS}P");
    let q = format!("{ORDERS}Q");
    let both = format!("{ORDERS}Both");
    let types = |base_fields: &[&str], supertypes: &[&str]| {
        record_document(vec![
            record_type(
                "Base",
                &[],
                base_fields
                    .iter()
                    .map(|name| field(&base, name, "ix://filament/native/Boolean"))
                    .collect(),
            ),
            record_type(
                "Mid",
                &[&base],
                vec![field(&mid, "c", "ix://filament/native/Integer")],
            ),
            record_type(
                "Leaf",
                &[&mid],
                vec![field(&leaf, "d", "ix://filament/native/Boolean")],
            ),
            record_type(
                "P",
                &[],
                vec![field(&p, "p", "ix://filament/native/Boolean")],
            ),
            record_type(
                "Q",
                &[],
                vec![field(&q, "q", "ix://filament/native/Integer")],
            ),
            record_type(
                "Both",
                supertypes,
                vec![field(&both, "r", "ix://filament/native/Boolean")],
            ),
        ])
    };
    let (_, model) = built(&types(&["b", "a"], &[&q, &p]));
    assert_eq!(
        ordered_identities(table_for(&model, "Leaf")),
        [
            format!("{base}/b"),
            format!("{base}/a"),
            format!("{mid}/c"),
            format!("{leaf}/d"),
        ]
    );
    assert_eq!(
        ordered_identities(table_for(&model, "Both")),
        [format!("{q}/q"), format!("{p}/p"), format!("{both}/r")]
    );
    assert_eq!(
        exposed_identities(table_for(&model, "Leaf")),
        [
            format!("{base}/a"),
            format!("{base}/b"),
            format!("{leaf}/d"),
            format!("{mid}/c"),
        ],
        "the existing identity-sorted lookup remains intact"
    );

    let (_, reversed) = built(&types(&["a", "b"], &[&p, &q]));
    assert_eq!(
        ordered_identities(table_for(&reversed, "Leaf")),
        [
            format!("{base}/a"),
            format!("{base}/b"),
            format!("{mid}/c"),
            format!("{leaf}/d"),
        ]
    );
    assert_eq!(
        ordered_identities(table_for(&reversed, "Both")),
        [format!("{p}/p"), format!("{q}/q"), format!("{both}/r")]
    );
}

/// A diamond contributes the shared field once, and a redefiner takes the
/// inherited position even when another branch reaches the hidden field.
#[trace("TC-048", "FR-038-AC-325")]
#[test]
fn tc_048_record_field_table_deduplicates_diamond_and_positions_redefinition() {
    let top = format!("{ORDERS}Top");
    let left = format!("{ORDERS}Left");
    let right = format!("{ORDERS}Right");
    let bottom = format!("{ORDERS}Bottom");
    let mut replacement = field(&left, "t", "ix://filament/native/Integer");
    replacement["redefines"] = json!(format!("{top}/t"));
    let document = record_document(vec![
        record_type(
            "Top",
            &[],
            vec![field(&top, "t", "ix://filament/native/Boolean")],
        ),
        record_type(
            "Left",
            &[&top],
            vec![
                replacement,
                field(&left, "l", "ix://filament/native/Boolean"),
            ],
        ),
        record_type(
            "Right",
            &[&top],
            vec![field(&right, "r", "ix://filament/native/Integer")],
        ),
        record_type(
            "Bottom",
            &[&left, &right],
            vec![field(&bottom, "z", "ix://filament/native/Boolean")],
        ),
    ]);
    let (_, model) = built(&document);
    let table = table_for(&model, "Bottom");
    assert_eq!(
        ordered_identities(table),
        [
            format!("{left}/t"),
            format!("{left}/l"),
            format!("{right}/r"),
            format!("{bottom}/z"),
        ]
    );
    assert_eq!(
        table.ordered_exposed[0].entry.member_type,
        Some(MemberType::Integer),
        "the replacement supplies the binder type at Top's inherited position"
    );
    assert_eq!(table.ambiguous, None);

    let mut reverse = document.clone();
    reverse["types"][3]["supertypes"] = json!([right, left]);
    let (_, reverse_model) = built(&reverse);
    assert_eq!(
        ordered_identities(table_for(&reverse_model, "Bottom")),
        [
            format!("{left}/t"),
            format!("{right}/r"),
            format!("{left}/l"),
            format!("{bottom}/z"),
        ],
        "the later supertype's redefiner takes Top's earlier position"
    );

    let base = format!("{ORDERS}Base");
    let child = format!("{ORDERS}Child");
    let mut replacement = field(&child, "a", "ix://filament/native/Integer");
    replacement["redefines"] = json!(format!("{base}/a"));
    let (_, direct) = built(&record_document(vec![
        record_type(
            "Base",
            &[],
            vec![
                field(&base, "b", "ix://filament/native/Boolean"),
                field(&base, "a", "ix://filament/native/Boolean"),
            ],
        ),
        record_type(
            "Child",
            &[&base],
            vec![
                replacement,
                field(&child, "c", "ix://filament/native/Boolean"),
            ],
        ),
    ]));
    assert_eq!(
        ordered_identities(table_for(&direct, "Child")),
        [
            format!("{base}/b"),
            format!("{child}/a"),
            format!("{child}/c")
        ],
        "a direct redefinition takes the hidden field's slot"
    );
}

/// Selected records use the effective field table, with redefinitions and
/// ambiguous exposed names decided the same way as object fields.
#[trace("TC-056", "FR-040-AC-15")]
#[test]
fn tc_056_record_fields_keep_value_types_and_effective_names() {
    let address = format!("{ORDERS}Address");
    let sub = format!("{ORDERS}SubAddress");
    let profile = format!("{ORDERS}Profile");
    let mut home = field(&profile, "home", &address);
    home["presence"] = json!("optional");
    let mut routes = field(&profile, "routes", &address);
    routes["multiplicity"] = multiplicity(0, Some(3));
    routes["multiplicity"]["ordered"] = json!(true);
    routes["multiplicity"]["unique"] = json!(false);
    let mut parent = field(&profile, "parent", &profile);
    parent["presence"] = json!("optional");
    let mut renamed = field(&sub, "street", "ix://filament/native/Integer");
    renamed["redefines"] = json!(format!("{address}/street"));
    let document = record_document(vec![
        record_type(
            "Address",
            &[],
            vec![field(&address, "street", "ix://filament/native/Integer")],
        ),
        record_type("SubAddress", &[&address], vec![renamed]),
        record_type("Profile", &[], vec![home, routes, parent]),
        record_type("SubProfile", &[&profile], vec![]),
    ]);
    let (_, model) = built(&document);
    let record_key = declaration_id(&model.identity, DeclarationForm::RecordValueType, &address);
    let profile_key = declaration_id(&model.identity, DeclarationForm::RecordValueType, &profile);
    assert_eq!(
        exposed_identities(table_for(&model, "SubAddress")),
        [format!("{sub}/street")]
    );
    assert!(matches!(
        table_for(&model, "Profile").select("home"),
        Selected::One(_)
    ));
    let inherited = match table_for(&model, "SubProfile").select("home") {
        Selected::One(field) => field,
        _ => panic!("the record subtype inherits home"),
    };
    assert_eq!(
        model.field_type(&inherited.decl),
        Some(MemberType::Option(Box::new(MemberType::Record(
            record_key.clone(),
        ))))
    );
    assert_eq!(
        model.field_type(&model.record_types[&*profile].fields[0]),
        Some(MemberType::Option(Box::new(MemberType::Record(
            record_key.clone()
        ))))
    );
    assert_eq!(
        model.field_type(&model.record_types[&*profile].fields[1]),
        Some(MemberType::Collection {
            kind: super::super::model_members::CollectionKind::Sequence,
            element: Box::new(MemberType::Record(record_key)),
            bounds: Some((0, 3)),
        })
    );
    assert_eq!(
        model.field_type(&model.record_types[&*profile].fields[2]),
        Some(MemberType::Option(Box::new(MemberType::Record(
            profile_key
        ))))
    );
}

/// Two record supertypes exposing the same field name stay ambiguous, and
/// building their tables uses the selected row's exact work budget.
#[trace("TC-056", "FR-040-AC-15", "FR-040-AC-16")]
#[test]
fn tc_056_record_field_ambiguity_and_table_limit() {
    let left = format!("{ORDERS}LeftRecord");
    let right = format!("{ORDERS}RightRecord");
    let document = record_document(vec![
        record_type(
            "LeftRecord",
            &[],
            vec![field(&left, "same", "ix://filament/native/Integer")],
        ),
        record_type(
            "RightRecord",
            &[],
            vec![field(&right, "same", "ix://filament/native/Integer")],
        ),
        record_type("BothRecords", &[&left, &right], vec![]),
    ]);
    let (exact, model) = built(&document);
    assert!(matches!(
        table_for(&model, "BothRecords").select("same"),
        Selected::Ambiguous
    ));
    let mut at_limit = [unbuilt(&document)];
    assert!(build_field_tables(&mut at_limit, &mut WorkMeter::new(exact)).is_ok());
    let mut below = [unbuilt(&document)];
    match build_field_tables(&mut below, &mut WorkMeter::new(exact - 1)) {
        Err(ValidationFailure::Incomplete(record)) => {
            assert_eq!(record.limit_kind, CheckedPackageLimit::Work);
            assert_eq!(
                record.path.as_ref().map(|path| path.as_str()),
                Some("/semantic_graph/nodes/0/owner")
            );
        }
        other => panic!("expected selected row work limit: {other:?}"),
    }
}

/// The table of each type, read for every field name, says what the
/// pre-change `resolve` answered (FR-038 items 4 to 6).
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_tables_hold_the_fields_the_recorded_resolve_answers_expose() {
    let mut actual = Vec::new();
    for (label, types) in differential_documents() {
        let (_, model) = built(&differential_document(&types));
        let names: BTreeSet<&str> = types
            .iter()
            .flat_map(|(_, _, fields)| fields.iter().map(|(name, _)| *name))
            .collect();
        for (short, _, _) in &types {
            let table = table_for(&model, short);
            let answers: Vec<String> = names
                .iter()
                .filter_map(|name| match table.select(name) {
                    Selected::One(field) => Some(format!(
                        "{name}={}",
                        field.identity.trim_start_matches(ORDERS)
                    )),
                    Selected::Ambiguous => Some(format!("{name}=ambiguous")),
                    Selected::Absent => None,
                })
                .collect();
            actual.push(format!("{label}/{short}: {}", answers.join(" ")));
        }
    }
    assert_eq!(actual, RECORDED);
}

/// A table holds the hidden entries too, and a cycle's members share one
/// table: a redefiner of a type that is its own ancestor hides itself and its
/// target, so neither is exposed.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_a_redefiner_in_a_cycle_hides_itself_and_its_target() {
    let (_, model) = built(&document_of("self_cycle_redefinition"));
    let table = table_for(&model, "A");
    assert!(table.exposed.is_empty());
    assert_eq!(
        hidden_identities(table),
        [
            "ix://acme/orders/A/f".to_owned(),
            "ix://acme/orders/A/g".to_owned()
        ]
    );
    let (_, model) = built(&document_of("redefining_chain"));
    let table = table_for(&model, "C3");
    assert_eq!(
        exposed_identities(table),
        ["ix://acme/orders/C0/g", "ix://acme/orders/C2/f"]
    );
    assert_eq!(
        hidden_identities(table),
        ["ix://acme/orders/C0/f", "ix://acme/orders/C1/f"]
    );
    assert_eq!(table.entries(), 4);
}

/// The charge of a chain of N types with one field each is
/// `N (N + 1) / 2 + N - 1`: 13 for four types and 43 for eight; a table is
/// built once per type from its supertype's, with no ancestor walk.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_a_chain_charges_the_sum_of_its_tables() {
    for (count, charge) in [(4_usize, 13_u64), (8, 43)] {
        let walks = probe::ancestor_walks();
        let built_before = super::probe::components_built();
        let (charged, model) = built(&chain_document(count));
        assert_eq!(charged, charge, "a chain of {count}");
        assert_eq!(
            super::probe::components_built() - built_before,
            u64::try_from(count).expect("count"),
            "one table per type"
        );
        assert_eq!(probe::ancestor_walks(), walks, "no ancestor walk");
        // The deepest type's table holds one entry per type of the chain.
        assert_eq!(table_for(&model, &format!("C{count}")).entries(), count);
    }
    // The smallest limit that builds the tables is the charge, and one below
    // it is `incomplete` at the selection's row.
    let mut model = [unbuilt(&chain_document(4))];
    assert!(build_field_tables(&mut model, &mut WorkMeter::new(13)).is_ok());
    let mut model = [unbuilt(&chain_document(4))];
    match build_field_tables(&mut model, &mut WorkMeter::new(12)) {
        Err(ValidationFailure::Incomplete(record)) => {
            assert_eq!(record.limit_kind, CheckedPackageLimit::Work);
            assert_eq!(
                record.path.map(|path| path.to_string()).as_deref(),
                Some("/semantic_graph/nodes/0/owner")
            );
        }
        other => panic!("expected an incomplete read, got {other:?}"),
    }
    // The arithmetic of the larger chains the owner decision names.
    for (count, charge) in [(1000_u64, 501_499_u64), (1500, 1_127_249)] {
        assert_eq!(count * (count + 1) / 2 + count - 1, charge);
    }
}

/// A chain of 1000 and a chain of 1500 types are charged the sums the cost
/// paragraph states, measured over the built tables.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_the_long_chains_charge_what_the_cost_paragraph_states() {
    assert_eq!(built(&chain_document(1000)).0, 501_499);
    assert_eq!(built(&chain_document(1500)).0, 1_127_249);
}

/// A cycle is charged once per component: a type that extends itself with one
/// field charges 2, two types that extend each other with one field each
/// charge 4 and share one table holding both fields, and a type outside the
/// cycle that extends it is charged the entries it copies.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_a_cycle_is_charged_and_built_once_per_component() {
    let before = super::probe::components_built();
    let (charged, model) = built(&document_of("self_cycle"));
    assert_eq!(charged, 2);
    assert_eq!(
        exposed_identities(table_for(&model, "A")),
        ["ix://acme/orders/A/f"]
    );
    assert_eq!(super::probe::components_built() - before, 1);

    let before = super::probe::components_built();
    let (charged, model) = built(&document_of("two_cycle"));
    assert_eq!(charged, 4);
    assert_eq!(
        super::probe::components_built() - before,
        1,
        "per component"
    );
    assert!(
        std::ptr::eq(table_for(&model, "A"), table_for(&model, "B")),
        "one shared table"
    );
    assert_eq!(
        exposed_identities(table_for(&model, "A")),
        ["ix://acme/orders/A/a", "ix://acme/orders/B/b"]
    );

    // `C extends A` declares `c`: one own field, one edge, and the one entry
    // copied from the cycle's table, on top of the cycle's 2.
    let (charged, model) = built(&document_of("extends_cycle"));
    assert_eq!(charged, 2 + 3);
    assert_eq!(
        exposed_identities(table_for(&model, "C")),
        ["ix://acme/orders/A/f", "ix://acme/orders/C/c"]
    );
}

/// `types` as a document that also declares the event construct.
fn event_document(types: Vec<Value>) -> Value {
    let mut document = document(types);
    document["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind": {"module": "acme/orders", "name": "event"},
            "construct": {"meaning": "filament.meaning.model.event-type/v1"},
        }));
    document
}

/// An event type `short` extending `supertypes`, each of whose `fields` is a
/// native Integer.
fn event_type(short: &str, supertypes: &[&str], fields: &[&str]) -> Value {
    let node = format!("{ORDERS}{short}");
    let supertypes: Vec<String> = supertypes
        .iter()
        .map(|supertype| format!("{ORDERS}{supertype}"))
        .collect();
    let supertypes: Vec<&str> = supertypes.iter().map(String::as_str).collect();
    let fields = fields
        .iter()
        .map(|name| field(&node, name, "ix://filament/native/Integer"))
        .collect();
    let mut declared = object_type(&node, &supertypes, fields);
    declared["kind"]["name"] = json!("event");
    declared
}

/// Event types that extend each other share one table, charged once, as object
/// types in a cycle do; so does an event type that extends itself.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_an_event_supertype_cycle_is_charged_and_built_once() {
    let before = super::probe::components_built();
    let (charged, model) = built(&event_document(vec![event_type("A", &["A"], &["f"])]));
    assert_eq!(charged, 2);
    assert_eq!(
        exposed_identities(table_for(&model, "A")),
        ["ix://acme/orders/A/f"]
    );
    assert_eq!(super::probe::components_built() - before, 1);

    let before = super::probe::components_built();
    let (charged, model) = built(&event_document(vec![
        event_type("A", &["B"], &["a"]),
        event_type("B", &["A"], &["b"]),
    ]));
    assert_eq!(charged, 4);
    assert_eq!(super::probe::components_built() - before, 1);
    assert!(
        std::ptr::eq(table_for(&model, "A"), table_for(&model, "B")),
        "one shared table"
    );
    assert_eq!(
        exposed_identities(table_for(&model, "A")),
        ["ix://acme/orders/A/a", "ix://acme/orders/B/b"]
    );
}

/// An ambiguous name is retained in the table, not refused, and is charged
/// as any other table.
#[trace("TC-227", "FR-038-AC-139", "FR-038-AC-144")]
#[test]
fn tc_227_an_ambiguous_table_is_retained_and_charged_like_any_other() {
    let (charged, model) = built(&document_of("ambiguity"));
    // T1 and T2: one field each; T3: one field, two edges, two copied entries.
    assert_eq!(charged, 1 + 1 + (1 + 2 + 2));
    assert_eq!(table_for(&model, "T3").ambiguous.as_deref(), Some("x"));
    assert_eq!(table_for(&model, "T1").ambiguous, None);
}

/// The names a table retains for refinement are ascending, without repeats,
/// even where two exposed fields share one name.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_retained_exposed_names_are_sorted_and_unique() {
    let (_, model) = built(&document_of("ambiguity"));
    let names = |short: &str| -> Vec<String> {
        table_for(&model, short)
            .names
            .iter()
            .map(|name| name.to_string())
            .collect()
    };
    // `x` is exposed twice (two identities) and repeats once in the names.
    assert_eq!(names("T3"), ["x", "y"]);
    assert!(table_for(&model, "T3").exposed.len() > 2);
    for short in ["T1", "T2", "T3"] {
        let all = names(short);
        assert!(all.windows(2).all(|pair| pair[0] < pair[1]), "{short}");
    }
}

/// A field resolution charges one unit per exposed or hidden entry of the
/// table it selects from, without the ancestor walk; an operation keeps the
/// walk.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_a_field_read_charges_the_table_and_an_operation_keeps_the_walk() {
    let mut chain = chain_document(4);
    // `total`, an operation of the root type.
    let root = format!("{ORDERS}C1");
    chain["types"][0]["operations"] = json!([{
        "identity": format!("{root}/total"), "name": "total",
        "params": [],
        "returns": {"typeRef": "ix://filament/native/Integer", "multiplicity": multiplicity(1, Some(1))},
    }]);
    let model = read(&chain).expect("reads");
    let charged = |node: &str, kind: MemberKind, name: &str| {
        let walks = probe::ancestor_walks();
        let mut meter = WorkMeter::new(u64::MAX);
        let resolved = model.resolve(
            &format!("{ORDERS}{node}"),
            kind,
            name,
            &mut Budget::new(&mut meter, 0, BYTES),
        );
        assert!(resolved.is_ok(), "{node}.{name} resolves");
        (meter.consumed(), probe::ancestor_walks() - walks)
    };
    // The four entries of the deepest type's table, and no walk.
    assert_eq!(charged("C4", MemberKind::Field, "f4"), (4, 0));
    assert_eq!(charged("C4", MemberKind::Field, "f1"), (4, 0));
    assert_eq!(charged("C1", MemberKind::Field, "f1"), (1, 0));
    // Three ancestor edges, and each of the four owners' members: a field
    // apiece and the root's operation.
    assert_eq!(charged("C4", MemberKind::Operation, "total"), (3 + 5, 1));
    // The first unit is refused under a limit of 3: `incomplete` at the row.
    let mut meter = WorkMeter::new(3);
    let Err(ModelFailure::Limit(_)) = model.resolve(
        &format!("{ORDERS}C4"),
        MemberKind::Field,
        "f4",
        &mut Budget::new(&mut meter, 0, BYTES),
    ) else {
        panic!("a table of four entries is not charged 3");
    };
}

/// A frame entry that names a field and an abstraction relation's field entry
/// resolve through `ModelOwners::resolve_member`, which charges the table of
/// the owner's type: four units on the deepest type of a chain of four, one on
/// the root, and no ancestor walk.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn tc_227_a_field_entry_resolves_through_the_table_and_charges_its_entries() {
    let models = [read(&chain_document(4)).expect("reads")];
    let declaring = |short: &str| -> CheckedSemanticNodeV2 {
        let identity = format!("{ORDERS}{short}");
        serde_json::from_value(node_of(
            declaration_id(&models[0].identity, DeclarationForm::ObjectType, &identity),
            "model",
            "object_type",
            json!({"term":"aggregate","members":[]}),
            Some(json!({"kind":"model","identity":models[0].identity,"node":identity})),
        ))
        .expect("model declaration node")
    };
    let nodes: Vec<_> = ["C1", "C2", "C3", "C4"]
        .into_iter()
        .map(declaring)
        .collect();
    let owners = ModelOwners::new(&models, &nodes, |_| Ok(())).expect("owner index");
    for (short, name, charge) in [("C4", "f2", 4), ("C1", "f1", 1)] {
        let walks = probe::ancestor_walks();
        let mut meter = WorkMeter::new(u64::MAX);
        let resolved = owners
            .resolve_member(&declaring(short), MemberKind::Field, name, &mut meter)
            .expect("no limit is reached");
        assert!(resolved.is_ok(), "{short}.{name} resolves");
        assert_eq!(meter.consumed(), charge, "{short}.{name}");
        assert_eq!(probe::ancestor_walks(), walks, "no walk for a field");
    }
}

/// A hand-built admitted package over `document`: one model declaration node
/// per object type, systems interface and relationship the document declares,
/// and an `Int[0, 1000]` bounded domain a read of a field would name.
struct Fixture {
    package: CheckedPackageV2,
    /// The position of the bounded domain node.
    range: usize,
}

fn node_of(id: CheckedNodeId, tag: &str, form: &str, body: Value, owner: Option<Value>) -> Value {
    let mut node = json!({
        "node_id": id, "schema_version": "filament.checked-semantic-graph/v2",
        "node_tag": tag, "semantic_form": form, "semantic_type": id,
        "dependencies": [], "occurrences": [], "body": body,
    });
    if let Some(owner) = owner {
        node["owner"] = owner;
    }
    node
}

fn build_fixture(document: &Value, declared: &[(&str, DeclarationForm)]) -> Fixture {
    let model = read(document).expect("reads");
    let models = [model];
    let empty = json!({"term": "aggregate", "members": []});
    let mut nodes = Vec::new();
    for (node, form) in declared {
        let identity = format!("{ORDERS}{node}");
        nodes.push(node_of(
            declaration_id(&models[0].identity, *form, &identity),
            form.tag(),
            form.form(),
            empty.clone(),
            Some(json!({"kind":"model","identity":models[0].identity,"node":identity})),
        ));
    }
    let integer_id = MemberType::Integer.node_id("checked").expect("integer ID");
    let range = nodes.len();
    let mut range_id = MemberType::IntRange(super::super::model_members::IntegerBounds {
        lower: 0,
        upper: 1000,
    })
    .node_id("checked")
    .expect("range ID");
    // The Integer operand is the node immediately after this range node.
    // V2 carries its graph index, while the member type still describes the
    // same structural bounded domain.
    let operand = range_id.path.get_mut(3).expect("Integer operand");
    assert!(matches!(
        operand,
        super::super::CheckedNodePathSegment::Node(_)
    ));
    *operand = super::super::CheckedNodePathSegment::Index(
        u64::try_from(range + 1).expect("fixture graph index"),
    );
    let mut bounded = node_of(
        range_id,
        "bounded_domain",
        "integer_range",
        json!({"term":"aggregate","members":[
            {"term":"binding","name":"min","value":{"term":"literal","type":integer_id,"value_kind":"integer","value":"0"}},
            {"term":"binding","name":"max","value":{"term":"literal","type":integer_id,"value_kind":"integer","value":"1000"}},
        ]}),
        None,
    );
    bounded["semantic_type"] = json!(integer_id);
    nodes.push(bounded);
    nodes.push(node_of(integer_id, "scalar_type", "integer", empty, None));
    let artifact = |identity: &str| json!({"authority": "agent-ix", "identity": identity});
    let edition = json!({"role": "edition", "definition": artifact("edition")});
    let wire_value = json!({
        "accounting_policy": "filament.value.accounting/v2", "contract_version": "filament.checked-package/v3",
        "name": "checked",
        "lock": {
            "sources": [],
            "edition": edition,
            "profile_selections": [],
            "definition_selections": [],
            "required_features": [],
            "dependency_selections": [],
        },
        "semantic_graph": {
            "graph_version": "filament.checked-semantic-graph/v2",
            "nodes": nodes,
            "operand_rows": vec![Vec::<u64>::new(); nodes.len()],
        },
        "source_map": [],
        "capability_report": [],
        "diagnostics": {"catalog": artifact("diagnostics"), "entries": []},
    });
    let raw: super::super::RawCheckedPackageWireV2 =
        serde_json::from_value(wire_value).expect("raw wire");
    let graph = super::super::CheckedSemanticGraphV2 {
        graph_version: raw.semantic_graph.graph_version,
        nodes: raw
            .semantic_graph
            .nodes
            .into_iter()
            .map(|node| {
                let body = super::super::CheckedTerm::decode_admitted(&node.body.to_value())
                    .expect("fixture body");
                node.into_typed(body)
            })
            .collect(),
        operand_rows: raw.semantic_graph.operand_rows,
    };
    let wire = super::super::CheckedPackageWireV2 {
        temporal_bindings: None,
        temporal_clause_names: None,
        claim_names: None,
        protocol_correlation_occurrences: None,
        protocol_requirement_occurrences: None,
        schedulability_claims: None,
        requirement_items: None,
        path_condition_frames: None,
        operation_effects: None,
        operation_bodies: None,
        type_invariant_forms: None,
        accounting_policy: raw.accounting_policy,
        contract_version: raw.contract_version,
        name: raw.name,
        lock: raw.lock,
        semantic_graph: graph,
        source_map: raw.source_map,
        refinement_step_rows: raw.refinement_step_rows,
        checked_term_data: None,
        capability_report: raw.capability_report,
        diagnostics: raw.diagnostics,
    };
    let owners =
        ModelOwners::new(&models, &wire.semantic_graph.nodes, |_| Ok(())).expect("owner index");
    let index = owners.index();
    let [model] = models;
    let kinds = vec![CheckedNodeKind::ScalarType(ScalarTypeForm::Boolean); nodes_len(&wire)];
    Fixture {
        package: CheckedPackageV2 {
            use_location_roots: None,
            correlation: Default::default(),
            protocol_requirement_joins: Vec::new(),
            schedulability_claim_index: Vec::new(),
            monitor_plan_index: Vec::new(),
            terminal_rows: std::sync::Arc::new(Vec::new()),
            probabilistic_claims: std::sync::Arc::new(Vec::new()),
            timed_model_roots: Vec::new(),
            node_index: std::sync::Arc::new(super::super::retained_node_index(&wire)),
            structural_keys: Vec::new(),
            slot_view: Default::default(),
            source_index: std::sync::Arc::new(super::super::retained_source_index(&wire)),
            lowering_facts: Vec::new(),
            wire: std::sync::Arc::new(wire),
            kinds: std::sync::Arc::new(kinds),
            bytes: BYTES,
            models: std::sync::Arc::new(RetainedModels::new(index, vec![model])),
            selected_documents: std::sync::Arc::new(vec![std::sync::Arc::new(
                filament_canonical::read(
                    &serde_json::to_vec(document).expect("selected JSON"),
                    BYTES,
                )
                .expect("flat selected document"),
            )]),
            direct_dependencies: Vec::new(),
            closure_index: Default::default(),
            catalog: crate::checked_package::v2::operation_catalog::owned_operation_catalog(),
            admission_binding: Default::default(),
        }
        .retain_original_admission(),
        range,
    }
}

fn nodes_len(wire: &super::super::CheckedPackageWireV2) -> usize {
    wire.semantic_graph.nodes.len()
}

fn id_at(fixture: &Fixture, position: usize) -> CheckedNodeId {
    fixture
        .package
        .wire
        .semantic_graph
        .nodes
        .get(position)
        .expect("a node")
        .node_id
        .clone()
}

/// Repeated field reads visit only their selected graph node, even when the
/// admitted package contains other model declarations.
#[trace("TC-227", "FR-038-AC-144")]
#[test]
fn repeated_model_field_reads_do_not_walk_the_whole_graph() {
    let mut measured = Vec::new();
    for models in [4, 8, 16, 64] {
        let names: Vec<String> = (0..models).map(|i| format!("R{i}")).collect();
        let types = names
            .iter()
            .map(|name| object_type(&format!("{ORDERS}{name}"), &[], vec![]))
            .collect();
        let declarations: Vec<_> = names
            .iter()
            .map(|name| (name.as_str(), DeclarationForm::ObjectType))
            .collect();
        let fixture = build_fixture(&document(types), &declarations);
        let selected = id_at(&fixture, models - 1);
        for requests in [2, 4, 8] {
            super::probe::reset_node_visits();
            crate::checked_package::shared::checked_node_comparisons::reset();
            for _ in 0..requests {
                fixture
                    .package
                    .model_object_fields(&selected)
                    .expect("fields");
            }
            let visits = super::probe::node_visits();
            let comparisons = crate::checked_package::shared::checked_node_comparisons::count();
            println!(
                "model_fields K={requests} R={models} graph_candidates={visits} id_comparisons={comparisons}"
            );
            if models == 64 {
                assert!(comparisons < requests * 64, "a full graph scan must fail");
            }
            measured.push((models, requests, visits));
        }
        if models == 64 {
            crate::checked_package::shared::checked_node_comparisons::reset();
            for _ in 0..8 {
                assert!(
                    fixture
                        .package
                        .wire
                        .semantic_graph
                        .nodes
                        .iter()
                        .any(|candidate| candidate.node_id == selected)
                );
            }
            assert!(
                crate::checked_package::shared::checked_node_comparisons::count() >= 8 * 64,
                "the retired full scan exceeds the bound"
            );
        }
    }
    for (models, requests, visits) in measured {
        assert_eq!(visits, requests, "models={models}, requests={requests}");
    }
}

/// Declared types for [`fixture`]'s documents: an object type with an
/// `Int[0, 1000]` field `balance` and an inherited `audit`.
fn ledger() -> Value {
    let digit = json!({
        "identity": format!("{ORDERS}Thousand"), "displayName": "Thousand",
        "kind": {"module": "acme/orders", "name": "digit"}, "roles": [], "extensions": [],
        "unknownPolicy": "reject", "scalar": "integer",
        "constraints": [
            {"keyword": "min", "operands": {"value": 0}},
            {"keyword": "max", "operands": {"value": 1000}},
        ],
    });
    let thousand = format!("{ORDERS}Thousand");
    let base = format!("{ORDERS}Base");
    let ledger = format!("{ORDERS}Ledger");
    let mut base_type = object_type(&base, &[], vec![field(&base, "audit", &thousand)]);
    base_type["relationships"] = json!([{
        "identity": format!("{ORDERS}relationship/Base-owns-Base"),
        "category": "structural", "composite": false, "direction": "source-to-target",
        "sourceEnd": {
            "type": base, "role": "owns",
            "multiplicity": multiplicity(0, Some(1)),
        },
        "targetEnd": {"type": base, "multiplicity": multiplicity(0, Some(1))},
        "origin": {"source": {
            "sourceIdentity": base, "path": "models/Base.md",
            "startLine": 1, "startColumn": 1,
        }},
    }]);
    document(vec![
        digit,
        base_type,
        object_type(
            &ledger,
            &[&base],
            vec![field(&ledger, "balance", &thousand)],
        ),
    ])
}

/// The accessor reads the table and the passed node's own fixed members, and
/// no other node body: replacing the body bounds of the `Int[0, 1000]` node a
/// read would name, after admission, changes nothing, and the accessor
/// depends on no body of any other node.
#[trace("TC-227", "FR-038-AC-140")]
#[test]
fn tc_227_the_accessor_does_not_read_a_node_body_it_was_not_passed() {
    let mut fixture = build_fixture(
        &ledger(),
        &[
            ("Ledger", DeclarationForm::ObjectType),
            ("Base", DeclarationForm::ObjectType),
        ],
    );
    let ledger = id_at(&fixture, 0);
    let expected = |fields: &CheckedModelObjectFields| {
        fields
            .fields()
            .iter()
            .map(|field| (field.name().to_owned(), field.member_type().cloned()))
            .collect::<Vec<_>>()
    };
    let before = fixture
        .package
        .model_object_fields(&ledger)
        .expect("fields");
    let range = Some(CheckedMemberType::IntRange {
        lower: 0,
        upper: 1000,
    });
    assert_eq!(
        expected(&before),
        [
            ("audit".to_owned(), range.clone()),
            ("balance".to_owned(), range)
        ]
    );
    for upper in ["10", "5000"] {
        let position = fixture.range;
        let node = std::sync::Arc::make_mut(&mut fixture.package.wire)
            .semantic_graph
            .nodes
            .get_mut(position)
            .expect("the bounded domain node");
        if let super::super::CheckedTerm::Aggregate { members, .. } = &mut node.body {
            if let super::super::CheckedTerm::Binding { value, .. } = &mut members[1] {
                if let super::super::CheckedTerm::Literal { value, .. } = value.as_mut() {
                    *value = crate::checked_package::CheckedJson::scalar(&json!(upper));
                }
            }
        }
        assert_eq!(
            fixture.package.model_object_fields(&ledger),
            Ok(before.clone()),
            "bounds replaced with 0 and {upper}"
        );
    }
}

/// `UnknownNode` and `NotModelObjectType` are distinct; the passed node's own
/// fixed members decide the second, by the one rule of step 2, so an unread
/// model node whose body is not `aggregate{[]}` returns the error and not the
/// fields.
#[trace("TC-227", "FR-038-AC-139", "FR-038-AC-143")]
#[test]
fn tc_227_the_accessor_names_what_is_wrong_with_the_node() {
    let mut types = vec![
        ("Ledger", DeclarationForm::ObjectType),
        ("Base", DeclarationForm::ObjectType),
    ];
    types.push(("Ledger", DeclarationForm::SystemsInterface));
    types.push(("relationship/Base-owns-Base", DeclarationForm::Relationship));
    let mut fixture = build_fixture(&ledger(), &types);
    // The first node is Ledger's object type declaration node; the second is
    // Base's; the third is a node keyed as Ledger's systems interface, which
    // no selected declaration is; the fourth is Base's relationship.
    let (ledger, base, interface, relationship) = (
        id_at(&fixture, 0),
        id_at(&fixture, 1),
        id_at(&fixture, 2),
        id_at(&fixture, 3),
    );
    let package = &fixture.package;
    assert!(package.model_object_fields(&ledger).is_ok());
    assert_eq!(
        package.model_object_fields(&interface),
        Err(CheckedModelFieldsError::NotModelObjectType),
        "a node keyed as no selected declaration is no object type"
    );
    assert_eq!(
        package.model_object_fields(&relationship),
        Err(CheckedModelFieldsError::NotModelObjectType),
        "a relationship declaration node is no object type"
    );
    let unknown = CheckedNodeId {
        package: "checked".into(),
        path: vec![super::super::CheckedNodePathSegment::Name("absent".into())],
        ordinal: 0,
    };
    assert_eq!(
        package.model_object_fields(&unknown),
        Err(CheckedModelFieldsError::UnknownNode)
    );
    // The bounded domain node and the scalar node are no model node at all.
    for position in [fixture.range, fixture.range + 1] {
        assert_eq!(
            package.model_object_fields(&id_at(&fixture, position)),
            Err(CheckedModelFieldsError::NotModelObjectType)
        );
    }
    // Each fixed member of step 2, broken in turn, makes Base's node no model
    // object type: a non-empty retained term, a `declaration`, a recursion
    // group, a `semantic_type` that is not itself.
    let mut wrong_term = fixture.package.clone();
    std::sync::Arc::make_mut(&mut wrong_term.wire)
        .semantic_graph
        .nodes[1]
        .body = super::super::CheckedTerm::Reference {
        target: base.clone(),
    };
    assert_eq!(
        wrong_term.model_object_fields(&base),
        Err(CheckedModelFieldsError::NotModelObjectType)
    );
    let breaks: [fn(&mut CheckedSemanticNodeV2); 3] = [
        |node| {
            node.declaration = Some(super::super::CheckedDeclaration {
                qualified_name: vec!["Base".into()],
            });
        },
        |node| node.recursion_group = Some("group".into()),
        |node| {
            node.semantic_type = CheckedNodeId {
                package: "checked".into(),
                path: vec![super::super::CheckedNodePathSegment::Name("other".into())],
                ordinal: 0,
            }
        },
    ];
    for broken in breaks {
        let mut package = fixture.package.clone();
        if let Some(node) = std::sync::Arc::make_mut(&mut package.wire)
            .semantic_graph
            .nodes
            .get_mut(1)
        {
            broken(node);
        }
        assert_eq!(
            package.model_object_fields(&base),
            Err(CheckedModelFieldsError::NotModelObjectType)
        );
        // The other object type's node is not affected.
        assert!(package.model_object_fields(&ledger).is_ok());
    }
    std::sync::Arc::make_mut(&mut fixture.package.wire)
        .semantic_graph
        .nodes
        .clear();
    assert_eq!(
        fixture.package.model_object_fields(&ledger),
        Err(CheckedModelFieldsError::UnknownNode)
    );
}

/// An ambiguous object type returns the error naming the smallest ambiguous
/// name for the whole call; a clone and a second call return equal results; a
/// chain of 200 types and 100 redefinitions of one field returns its fields
/// without a panic and without resolving anything.
#[trace("TC-227", "FR-038-AC-139", "FR-038-AC-143")]
#[test]
fn tc_227_the_accessor_is_pure_total_and_does_not_resolve() {
    let ambiguous = document_of("ambiguity");
    let fixture = build_fixture(
        &ambiguous,
        &[
            ("T3", DeclarationForm::ObjectType),
            ("T1", DeclarationForm::ObjectType),
        ],
    );
    let (t3, t1) = (id_at(&fixture, 0), id_at(&fixture, 1));
    assert_eq!(
        fixture.package.model_object_fields(&t3),
        Err(CheckedModelFieldsError::AmbiguousField("x".into()))
    );
    let one = fixture.package.model_object_fields(&t1).expect("fields");
    assert_eq!(one.fields().len(), 1);
    assert_eq!(fixture.package.clone().model_object_fields(&t1), Ok(one));

    // 200 types: `R1` declares `f`, `R2` to `R101` each redefine their
    // predecessor's `f` (100 redefinitions), `R102` to `R200` each declare a
    // field of their own.
    let node = |k: usize| format!("{ORDERS}R{k}");
    let types: Vec<Value> = (1..=200)
        .map(|k| {
            let supertypes = if k == 1 { vec![] } else { vec![node(k - 1)] };
            let supertypes: Vec<&str> = supertypes.iter().map(String::as_str).collect();
            let declared = if k <= 101 {
                let mut declared = field(&node(k), "f", "ix://filament/native/Integer");
                if k > 1 {
                    declared["redefines"] = json!(format!("{}/f", node(k - 1)));
                }
                declared
            } else {
                field(&node(k), &format!("g{k}"), "ix://filament/native/Integer")
            };
            object_type(&node(k), &supertypes, vec![declared])
        })
        .collect();
    let names: Vec<_> = (1..200).map(|k| format!("R{k}")).collect();
    let declarations: Vec<_> = std::iter::once(("R200", DeclarationForm::ObjectType))
        .chain(
            names
                .iter()
                .map(|name| (name.as_str(), DeclarationForm::ObjectType)),
        )
        .collect();
    let deep = build_fixture(&document(types), &declarations);
    let (walks, built_before) = (probe::ancestor_walks(), super::probe::components_built());
    let fields = deep
        .package
        .model_object_fields(&id_at(&deep, 0))
        .expect("the chain's fields");
    assert_eq!(fields.fields().len(), 1 + 99);
    assert!(fields.field("f").is_some() && fields.field("g200").is_some());
    assert!(fields.field("g101").is_none());
    assert_eq!(
        probe::ancestor_walks(),
        walks,
        "the call walks no ancestors"
    );
    assert_eq!(
        super::probe::components_built(),
        built_before,
        "the call builds no table"
    );
}

/// The retained tables and declaration index take no part in the package's
/// equality: two packages of one admitted content, one with its tables and one
/// without, are equal, though only one returns fields.
#[trace("TC-227", "FR-038-AC-143")]
#[test]
fn tc_227_the_retained_tables_take_no_part_in_equality() {
    let with = build_fixture(
        &ledger(),
        &[
            ("Ledger", DeclarationForm::ObjectType),
            ("Base", DeclarationForm::ObjectType),
        ],
    )
    .package;
    let mut without = with.clone();
    without.models = RetainedModels::default().into();
    let ledger = with
        .wire
        .semantic_graph
        .nodes
        .first()
        .expect("a node")
        .node_id
        .clone();
    assert!(with.model_object_fields(&ledger).is_ok());
    assert_eq!(
        without.model_object_fields(&ledger),
        Err(CheckedModelFieldsError::NotModelObjectType)
    );
    assert_eq!(with, without);
}

/// The component search follows a chain of any length on the heap: a chain of
/// 20,000 object types is searched on a thread of 256 KiB, which a recursion
/// over the chain does not survive.
#[trace("TC-227", "FR-038-AC-143")]
#[test]
fn tc_227_the_component_search_needs_no_call_stack() {
    let model = unbuilt(&chain_document(20_000));
    let found = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let mut meter = WorkMeter::new(u64::MAX);
            let mut budget = Budget::new(&mut meter, 0, BYTES);
            components(&model, &mut budget).map(|found| found.len())
        })
        .expect("a thread")
        .join()
        .expect("the search finishes on a small stack")
        .expect("the search is within its budget");
    assert_eq!(found, 20_000);
}

/// A document whose fields reach collections, optional members and a value
/// type, so the member types are derived through wrappers.
fn typed_document() -> Value {
    let owner = format!("{ORDERS}Holder");
    let mut many = field(&owner, "many", "ix://filament/native/Integer");
    many["multiplicity"] = crate::checked_package::v2::model_members::tests::multiplicity(0, None);
    let mut bounded = field(&owner, "bounded", "ix://filament/native/String");
    bounded["multiplicity"] =
        crate::checked_package::v2::model_members::tests::multiplicity(1, Some(4));
    let mut optional = field(&owner, "maybe", "ix://filament/native/Boolean");
    optional["presence"] = json!("optional");
    document(vec![object_type(
        &owner,
        &[],
        vec![
            field(&owner, "one", "ix://filament/native/Integer"),
            many,
            bounded,
            optional,
        ],
    )])
}

/// What one build of the field tables of `models` did under `allowance`
/// bytes of read storage.
struct Tables {
    built: bool,
    consumed: u64,
    allocated: u64,
    locus: Option<crate::NativeJoinLocus>,
    /// The bytes of the first request the allowance could not pay.
    unpaid: Option<u128>,
}

fn build_under(models: &[DomainModel], allowance: u64) -> Tables {
    let mut models = models.to_vec();
    let mut budget =
        crate::NativeJoinBudget::new(u64::MAX, u64::MAX).with_read_storage_limit(allowance);
    let mut built = false;
    let measured = allocation_counter::measure(|| {
        let mut meter = WorkMeter::over(&mut budget);
        built = build_field_tables(&mut models, &mut meter).is_ok();
    });
    Tables {
        built,
        consumed: budget.read_storage_consumed(),
        allocated: measured.bytes_total,
        locus: budget.first_unpaid_locus(),
        unpaid: budget.first_unpaid_read_storage(),
    }
}

/// The bytes the refusal's own pointer takes to build, which the budgeted
/// outcome charges as the diagnostic.
fn denial_pointer_bytes() -> u64 {
    allocation_counter::measure(|| {
        drop(crate::checked_package::common::node_pointer(0).key("owner"));
    })
    .bytes_total
}

/// The field tables allocate exactly what they request: an exact allowance
/// builds them, one byte short refuses at `PackageRead(Lock, i)` with the
/// `field_tables` form, and no allowance is overdrawn.
#[trace("TC-472", "FR-038-AC-502")]
#[test]
fn tc_472_field_tables_allocate_exactly_what_they_request() {
    use crate::NativeJoinLocusSource;
    use crate::checked_package::v2::PackageReadStage;
    let diamond = {
        let (top, left, right, bottom) = (
            format!("{ORDERS}Top"),
            format!("{ORDERS}Left"),
            format!("{ORDERS}Right"),
            format!("{ORDERS}Bottom"),
        );
        let mut replacement = field(&left, "t", "ix://filament/native/Integer");
        replacement["redefines"] = json!(format!("{top}/t"));
        record_document(vec![
            record_type(
                "Top",
                &[],
                vec![field(&top, "t", "ix://filament/native/Boolean")],
            ),
            record_type(
                "Left",
                &[&top],
                vec![
                    replacement,
                    field(&left, "l", "ix://filament/native/Boolean"),
                ],
            ),
            record_type(
                "Right",
                &[&top],
                vec![field(&right, "r", "ix://filament/native/Integer")],
            ),
            record_type(
                "Bottom",
                &[&left, &right],
                vec![field(&bottom, "z", "ix://filament/native/Boolean")],
            ),
        ])
    };
    for document in [
        diamond,
        typed_document(),
        document_of("self_cycle_redefinition"),
        document_of("redefining_chain"),
        chain_document(12),
        ledger(),
        event_document(vec![
            event_type("Base", &[], &["source"]),
            event_type("Tick", &["Base"], &["amount", "count"]),
        ]),
        event_document(vec![
            event_type("A", &["B"], &["a"]),
            event_type("B", &["A"], &["b"]),
        ]),
    ] {
        let model = unbuilt(&document);
        let mut meter = WorkMeter::new(u64::MAX);
        let mut derive = Budget::new(&mut meter, 0, BYTES);
        for declared in model
            .object_types
            .values()
            .chain(model.record_types.values())
            .chain(model.event_types.values())
        {
            for field in &declared.fields {
                assert_eq!(
                    model
                        .field_type_charged(field, &mut derive, "field_tables")
                        .expect("no limit"),
                    model.field_type(field),
                    "{}",
                    field.identity
                );
            }
        }
        let models = [model.clone(), model];
        let unlimited = build_under(&models, u64::MAX);
        assert!(unlimited.built, "the tables build");
        assert_eq!(
            unlimited.allocated, unlimited.consumed,
            "every byte the build allocates is a byte it requested"
        );
        let exact = build_under(&models, unlimited.consumed);
        assert!(exact.built, "the exact allowance builds them");
        assert_eq!(exact.consumed, unlimited.consumed);
        let short = build_under(&models, unlimited.consumed - 1);
        assert!(!short.built, "one byte short refuses");
        let locus = short.locus.expect("the denial is recorded");
        assert_eq!(locus.form, "field_tables");
        assert!(matches!(
            locus.source,
            NativeJoinLocusSource::PackageRead(PackageReadStage::Lock, 0 | 1)
        ));
        let pointer = denial_pointer_bytes();
        let mut allowance = 0;
        while allowance < unlimited.consumed {
            let outcome = build_under(&models, allowance);
            assert!(!outcome.built, "allowance {allowance} is short");
            assert!(
                outcome.allocated >= outcome.consumed,
                "allowance {allowance}: charged {} but requested {}",
                outcome.consumed,
                outcome.allocated
            );
            assert!(
                outcome.allocated <= allowance + pointer,
                "allowance {allowance}: allocated {}",
                outcome.allocated
            );
            let request = outcome.unpaid.expect("the denial records its request");
            allowance = outcome.consumed + u64::try_from(request).expect("small fixture");
        }
    }
}

/// What one run did under `allowance` bytes of read storage.
struct Run {
    ok: bool,
    consumed: u64,
    allocated: u64,
    locus: Option<crate::NativeJoinLocus>,
}

fn run_under<T>(
    allowance: u64,
    input: T,
    body: impl FnOnce(T, &mut WorkMeter) -> Result<(), ValidationFailure>,
) -> Run {
    let mut budget =
        crate::NativeJoinBudget::new(u64::MAX, u64::MAX).with_read_storage_limit(allowance);
    let mut ok = false;
    let measured = allocation_counter::measure(|| {
        let mut meter = WorkMeter::over(&mut budget);
        ok = body(input, &mut meter).is_ok();
    });
    Run {
        ok,
        consumed: budget.read_storage_consumed(),
        allocated: measured.bytes_total,
        locus: budget.first_unpaid_locus(),
    }
}

/// Every byte `body` allocates is a byte it requested, the exact allowance
/// admits it, and one byte short refuses in the Graph stage without any
/// shorter allowance allocating past what it was granted.
fn assert_graph_exact<T>(
    prepare: impl Fn() -> T,
    body: impl Fn(T, &mut WorkMeter) -> Result<(), ValidationFailure>,
) {
    use crate::NativeJoinLocusSource;
    use crate::checked_package::v2::PackageReadStage;
    let unlimited = run_under(u64::MAX, prepare(), &body);
    assert!(unlimited.ok, "the run succeeds without a limit");
    assert!(unlimited.consumed > 0, "the run requests storage");
    assert_eq!(
        unlimited.allocated, unlimited.consumed,
        "every byte allocated is a byte requested"
    );
    assert!(run_under(unlimited.consumed, prepare(), &body).ok);
    let short = run_under(unlimited.consumed - 1, prepare(), &body);
    assert!(!short.ok, "one byte short refuses");
    assert!(matches!(
        short.locus.map(|locus| locus.source),
        Some(NativeJoinLocusSource::PackageRead(
            PackageReadStage::Graph,
            _
        ))
    ));
    let denial = allocation_counter::measure(|| {
        drop(crate::checked_package::common::node_pointer(99_999).key("body"));
    })
    .bytes_total;
    for allowance in (0..unlimited.consumed).step_by(5) {
        let refused = run_under(allowance, prepare(), &body);
        assert!(!refused.ok, "allowance {allowance} is short");
        assert!(
            refused.allocated <= allowance + denial,
            "allowance {allowance}: allocated {}",
            refused.allocated
        );
    }
}

/// The declaration index of the selected models and the retained tables
/// built over it allocate exactly what they request, at `PackageRead(Graph, i)`.
fn assert_declaration_tables_exact(fixture: &Fixture) {
    let nodes = &fixture.package.wire.semantic_graph.nodes;
    let models = fixture.package.models.selected_models();
    assert_graph_exact(
        || (),
        |(), meter| {
            ModelOwners::build(
                models,
                nodes,
                &mut Budget::node(meter, 0),
                |budget, root| {
                    budget.charge_at(1, "model", || {
                        crate::checked_package::common::node_pointer(root)
                    })
                },
            )
            .map(drop)
        },
    );
    let owners = ModelOwners::new(models, nodes, |_| Ok(())).expect("owners");
    assert_graph_exact(
        || (),
        |(), meter| owners.index_charged(&mut Budget::node(meter, 0)).map(drop),
    );
    let index = owners.index();
    assert_graph_exact(
        || (index.clone(), models.to_vec()),
        |(index, models), meter| {
            RetainedModels::build(index, models, &mut Budget::node(meter, 0)).map(drop)
        },
    );
    assert_eq!(
        owners
            .index()
            .0
            .iter()
            .map(|(key, declared)| (key.clone(), declared.clone()))
            .collect::<Vec<_>>(),
        index
            .0
            .iter()
            .map(|(key, declared)| (key.clone(), declared.clone()))
            .collect::<Vec<_>>()
    );
}

/// With one declaration no node ids are compared, so the owners, the index
/// and the retained tables are exact as they stand.
#[trace("TC-472", "FR-038-AC-502")]
#[test]
fn tc_472_declaration_tables_of_one_declaration_allocate_exactly_what_they_request() {
    let solo = document(vec![object_type(&format!("{ORDERS}Solo"), &[], vec![])]);
    let fixture = build_fixture(&solo, &[("Solo", DeclarationForm::ObjectType)]);
    assert_declaration_tables_exact(&fixture);
}

/// With several declarations the tables are sorted by node id, whose
/// comparison allocates until group D's shared.rs change is folded.
#[trace("TC-472", "FR-038-AC-502")]
#[test]
fn tc_472_declaration_tables_allocate_exactly_what_they_request() {
    let names: Vec<String> = (0..9).map(|i| format!("R{i}")).collect();
    let types = names
        .iter()
        .map(|name| object_type(&format!("{ORDERS}{name}"), &[], vec![]))
        .collect();
    let declarations: Vec<_> = names
        .iter()
        .map(|name| (name.as_str(), DeclarationForm::ObjectType))
        .collect();
    let fixture = build_fixture(&document(types), &declarations);
    assert_declaration_tables_exact(&fixture);
}

/// The operation parameter types and relationships a selected document
/// retains are converted and cloned with each box, id and text requested
/// first, and equal what the unmetered conversion yields. The index is
/// empty, so no node id is compared.
#[trace("TC-472", "FR-038-AC-502")]
#[test]
fn tc_472_retained_operations_and_relationships_allocate_exactly_what_they_request() {
    use crate::checked_package::v2::model_members::tests::{GADGET, WIDGET, relationship};
    let parameter = |name: &str, type_ref: &str, lower: u64, upper: Option<u64>| {
        json!({"identity": format!("{WIDGET}/act/{name}"), "name": name, "presence":"required",
            "typeRef": type_ref, "multiplicity": multiplicity(lower, upper)})
    };
    let mut widget = object_type(WIDGET, &[], vec![]);
    widget["operations"] = json!([
        {"identity": format!("{WIDGET}/act"), "name": "act", "params": [
            parameter("one", "ix://filament/native/Integer", 1, Some(1)),
            parameter("many", "ix://filament/native/String", 0, None),
            parameter("few", "ix://filament/native/Boolean", 1, Some(4)),
            parameter("other", "ix://acme/orders/Gadget", 1, Some(1)),
        ]},
        {"identity": format!("{WIDGET}/rest"), "name": "rest", "params": []},
    ]);
    widget["relationships"] = json!([relationship()]);
    let model = read(&document(vec![widget, object_type(GADGET, &[], vec![])])).expect("reads");
    let models = [model];
    assert_graph_exact(
        || (DeclarationIndex::default(), models.to_vec()),
        |(index, models), meter| {
            RetainedModels::build(index, models, &mut Budget::node(meter, 0)).map(drop)
        },
    );
    let retained = RetainedModels::new(DeclarationIndex::default(), models.to_vec());
    assert_eq!(retained.operation_types.len(), 2);
    assert_eq!(retained.relationships.len(), 1);
    let [model] = &models;
    let parameters = &model.object_types[WIDGET].operations[0].parameters;
    let expected: Vec<_> = parameters
        .iter()
        .map(|slot| model.slot_type(slot).as_ref().map(CheckedMemberType::from))
        .collect();
    assert_eq!(
        retained.operation_types[&(0, Box::from(WIDGET), Box::from("act"))].parameters,
        expected
    );
}

/// The operation resolution of a model type, its candidate and effective
/// names and the family walk each allocate exactly what they request, at
/// `PackageRead(Graph, root)`.
#[trace("TC-472", "FR-038-AC-502")]
#[test]
fn tc_472_operation_resolution_allocates_exactly_what_it_requests() {
    use crate::checked_package::v2::model_members::{MemberKind, Resolved};
    let (base, derived, third) = (
        format!("{ORDERS}Base"),
        format!("{ORDERS}Derived"),
        format!("{ORDERS}Third"),
    );
    let operation = |identity: String, redefines: Option<String>| {
        let name = identity.rsplit('/').next().unwrap_or_default().to_owned();
        let mut operation = json!({"identity": identity, "name": name, "params": []});
        if let Some(target) = redefines {
            operation["redefines"] = json!(target);
        }
        operation
    };
    let mut base_type = object_type(&base, &[], vec![]);
    base_type["operations"] = json!([
        operation(format!("{base}/act"), None),
        operation(format!("{base}/keep"), None)
    ]);
    let mut derived_type = object_type(&derived, &[&base], vec![]);
    derived_type["operations"] = json!([
        operation(format!("{derived}/act"), Some(format!("{base}/act"))),
        operation(format!("{derived}/own"), None)
    ]);
    let mut third_type = object_type(&third, &[&derived], vec![]);
    third_type["operations"] = json!([operation(
        format!("{third}/act"),
        Some(format!("{derived}/act"))
    )]);
    let model = unbuilt(&document(vec![base_type, derived_type, third_type]));
    let run = |meter: &mut WorkMeter| {
        let mut budget = Budget::node(meter, 7);
        let names = model.effective_operation_names(&third, &mut budget)?;
        let family = model.operation_in_family(&third, &base, "keep", &mut budget)?;
        let conforms = model.conforms(&base, &third, &mut budget)?;
        let found = match model.resolve(&third, MemberKind::Operation, "act", &mut budget) {
            Ok(Resolved::Operation(found)) => Some(found.identity.as_ref()),
            Err(ModelFailure::Limit(failure)) => return Err(failure),
            _ => None,
        };
        Ok::<_, ValidationFailure>((names, family, conforms, found))
    };
    let mut meter = WorkMeter::new(u64::MAX);
    let (names, family, conforms, found) = run(&mut meter).expect("no limit");
    assert_eq!(
        names.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
        ["act", "keep", "own"]
    );
    assert!(family && conforms);
    assert_eq!(found, Some(format!("{third}/act").as_str()));
    assert_graph_exact(|| (), |(), meter| run(meter).map(drop));
}

/// The real retained-record lookup pays both the ordered binder vector and
/// the structural ID builder for each declared field.
#[trace("TC-472", "FR-038-AC-504")]
#[test]
fn retained_record_binders_allocate_exactly_what_they_request() {
    let original = format!("{ORDERS}Receipt");
    let mut record = object_type(
        &original,
        &[],
        vec![
            field(&original, "total", "ix://filament/native/Integer"),
            field(&original, "label", "ix://filament/native/String"),
        ],
    );
    record["kind"]["name"] = json!("record");
    let mut selected = document(vec![record]);
    selected["constructs"]
        .as_array_mut()
        .expect("constructs")
        .push(json!({
            "kind":{"module":"acme/orders", "name":"record"},
            "construct":{"meaning":"filament.meaning.model.record-value-type/v1"}
        }));
    let fixture = build_fixture(&selected, &[("Receipt", DeclarationForm::RecordValueType)]);
    let key = id_at(&fixture, 0);
    assert_graph_exact(
        || (),
        |(), meter| {
            let result = fixture.package.models.record_binder_types(&key, meter)?;
            assert!(
                matches!(result, Some(RecordBinderTypes::Known(ref types)) if types.len() == 2)
            );
            Ok(())
        },
    );
}

/// The retained operation-class traversal pays names, IDs, binders and rows.
#[trace("TC-472", "FR-038-AC-504")]
#[test]
fn retained_operation_classes_allocate_exactly_what_they_request() {
    let original = format!("{ORDERS}Widget");
    let mut object = object_type(&original, &[], vec![]);
    object["operations"] = json!([{"identity":format!("{original}/act"), "name": "act", "params":[{
        "identity":format!("{original}/act/value"), "name":"value", "presence":"required", "typeRef":"ix://filament/native/Integer", "multiplicity":multiplicity(1, Some(1))
    }]}]);
    let fixture = build_fixture(
        &document(vec![object]),
        &[("Widget", DeclarationForm::ObjectType)],
    );
    assert_graph_exact(
        || (),
        |(), meter| {
            let classes = fixture
                .package
                .models
                .operation_classes("acme/orders", meter)?;
            assert_eq!(classes.len(), 1);
            assert_eq!(classes[0].object.as_ref(), "Widget");
            assert_eq!(classes[0].operation.as_ref(), "act");
            assert!(
                classes[0]
                    .binder_types
                    .as_ref()
                    .is_some_and(|types| types.len() == 2)
            );
            Ok(())
        },
    );
}
