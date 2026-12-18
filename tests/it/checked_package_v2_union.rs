// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! FR-038-AC-99, AC-101 and AC-106, at the package: the union type, union
//! value and `case` nodes of FSpec FR-440, `filament.op.structural.eq` over
//! unions, and the lowering of an admitted `expression`/`case` node.
//!
//! Every package is built here, node by node, from this crate's own
//! vocabulary and keyed by `settle`; nothing of FSpec's fixtures is copied in
//! (they are read by `make conformance-fspec`, FR-038-AC-107).

use crate::support::checked_package::{
    canonical, evidence_for, family_key, fixture_source, node_id, nominal_package,
    owned_structural_node, reassign_node_id, rebuild_source_map, refresh_identity, settle,
    source_owner, typed_node_id, v2_all_families, BOOLEAN_KEY, INTEGER_KEY,
};
use filament_contract_model::{
    CheckedNodeTag, CheckedPackageReadLimits, CheckedPackageRefusalCause as Cause,
    CheckedPackageRefusalCode as Code, CheckedPackageV2, CheckedPackageV2ReadResult,
    CompleteLoweringProfileV2, CompleteLoweringRecordV2, ExactTypeProjectionErrorCode,
    SelectedExactIdentities, SelectedSourceRecordMemberRow, SelectedSourceRecordRow,
    SelectedSourceUnionRow, SelectedUnionMemberRow,
};
use filament_exact::{NodeKey, PathSegment, Presence, UnionMember, ValueType};
use ix_trace_rs::trace;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// The key of the node called `name`: the derived key (FR-038-AC-134) for
/// the anonymous `integer` and `boolean` nodes and the `Option<Chain>` node,
/// the authored name otherwise.
fn key(name: &str) -> String {
    match name {
        "integer" => INTEGER_KEY.to_owned(),
        "boolean" => BOOLEAN_KEY.to_owned(),
        "chain_option" => "chain_option".to_owned(),
        _ => name.to_owned(),
    }
}

fn node(
    name: &str,
    tag: &str,
    form: &str,
    semantic_type: &str,
    over: &[&str],
    role: &str,
    body: Value,
) -> Value {
    let dependencies: BTreeSet<String> = over.iter().map(|name| key(name)).collect();
    {
        let mut node = json!({
            "node_id": node_id(&key(name)),
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": tag, "semantic_form": form,
            "semantic_type": node_id(&key(semantic_type)),
            "dependencies": dependencies.iter().map(|label| node_id(label)).collect::<Vec<_>>(),
            "occurrences": [{"role": role, "ordinal": 0}],
            "body": body,
        });
        crate::support::checked_package::carry_check_mode(&mut node);
        node
    }
}

fn literal(ty: &str, value_kind: &str, value: &str) -> Value {
    json!({"term": "literal", "type": node_id(&key(ty)), "value_kind": value_kind, "value": value})
}

fn binding(name: &str, value: Value) -> Value {
    json!({"term": "binding", "name": name, "value": value})
}

fn reference(name: &str) -> Value {
    json!({"term": "reference", "target": node_id(&key(name))})
}

fn aggregate(members: Vec<Value>) -> Value {
    json!({"term": "aggregate", "members": members})
}

fn scalar(name: &str, form: &str) -> Value {
    node(
        name,
        "scalar_type",
        form,
        name,
        &[],
        "type",
        aggregate(vec![]),
    )
}

/// `Text[0, 65535; nfc]`: a bounded `nfc` Text domain.
fn nfc_text() -> Value {
    node(
        "nfc",
        "bounded_domain",
        "text_bounds",
        "text",
        &["text"],
        "type",
        aggregate(vec![
            binding("min", literal("integer", "integer", "0")),
            binding("max", literal("integer", "integer", "65535")),
            binding("text_profile", literal("text", "text", "nfc")),
        ]),
    )
}

/// A parameter named `name`, at binder level `level`, typed at `ty` (FSL FR-092).
fn parameter(name: &str, level: &str, ty: &str) -> Value {
    node(
        name,
        "value",
        "parameter",
        ty,
        &[],
        "expression",
        aggregate(vec![
            binding("name", literal("text", "text", name)),
            binding("level", literal("integer", "integer", level)),
        ]),
    )
}

/// An integer value node.
fn integer_value(name: &str, value: &str) -> Value {
    node(
        name,
        "value",
        "literal",
        "integer",
        &[],
        "expression",
        literal("integer", "integer", value),
    )
}

/// A source-declared union type node: one member per `(name, payload types)`.
fn union_type(name: &str, members: &[(&str, &[&str])]) -> Value {
    let body = aggregate(
        members
            .iter()
            .map(|(member, payload)| {
                binding(
                    member,
                    aggregate(payload.iter().map(|ty| reference(ty)).collect()),
                )
            })
            .collect(),
    );
    let payload: Vec<&str> = members
        .iter()
        .flat_map(|(_, payload)| payload.iter().copied())
        .collect();
    let mut node = node(
        name,
        "composite_type",
        "union",
        name,
        &payload,
        "declaration",
        body,
    );
    node["declaration"] = json!({"qualified_name": [name]});
    owned_structural_node(node, source_owner(&fixture_source()))
}

fn source_record_type(name: &str) -> Value {
    let mut record = node(
        name,
        "composite_type",
        "record",
        name,
        &["integer"],
        "declaration",
        aggregate(vec![binding("n", reference("integer"))]),
    );
    record["declaration"] = json!({"qualified_name": [name]});
    owned_structural_node(record, source_owner(&fixture_source()))
}

/// Trace: FR-357-AC-10, FR-352-AC-16.
#[trace("FR-357-AC-10", "FR-352-AC-16")]
#[test]
fn source_record_and_union_reject_one_opaque_type_handle_in_either_order() {
    let mut nodes = common();
    nodes.push(shape());
    nodes.push(source_record_type("point"));
    let wire = package_of(nodes);
    let (admitted, _, union) = union_witness(&wire);
    let record_id: filament_contract_model::CheckedNodeId = serde_json::from_value(
        wire["semantic_graph"]["nodes"][position_of(&wire, "point")]["node_id"].clone(),
    )
    .expect("record node");
    let source = fixture_source();
    let record = SelectedSourceRecordRow {
        structural_node: record_id,
        source_authority: source["authority"].as_str().unwrap().into(),
        source_identity: source["identity"].as_str().unwrap().into(),
        qualified_declaration: vec!["point".into()],
        record_key: union.type_handle.clone(),
        members: vec![SelectedSourceRecordMemberRow {
            original_member_identity: "n".into(),
            admitted_name: "n".into(),
            presence: Presence::Required,
            type_node: Some(typed_node_id(INTEGER_KEY)),
            value_type: Some(ValueType::Integer),
            member_type: None,
            collections: Vec::new(),
        }],
    };
    let record_first = SelectedExactIdentities::empty()
        .with_source_record_rows(
            &admitted,
            [record.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .expect("record structural join");
    let union_after = record_first
        .with_source_union_rows(
            &admitted,
            [union.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        union_after.code,
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness
    );
    let union_first = SelectedExactIdentities::empty()
        .with_source_union_rows(
            &admitted,
            [union],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .expect("union structural join");
    let record_after = union_first
        .with_source_record_rows(
            &admitted,
            [record],
            &mut filament_contract_model::NativeJoinBudget::new(100, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(100).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        record_after.code,
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness
    );
}

/// A union value of type `ty` constructing `member` over `payload` (value nodes).
fn union_value(name: &str, ty: &str, member: &str, payload: &[&str]) -> Value {
    node(
        name,
        "value",
        "union_value",
        ty,
        payload,
        "expression",
        aggregate(vec![binding(
            member,
            aggregate(payload.iter().map(|value| reference(value)).collect()),
        )]),
    )
}

/// One `case` arm: the member's name, its binder parameters and the arm body.
fn arm(member: &str, binders: &[&str], body: Value) -> Value {
    binding(
        member,
        aggregate(vec![
            aggregate(binders.iter().map(|binder| reference(binder)).collect()),
            body,
        ]),
    )
}

/// The `filament.op.control.case` application over `scrutinee` and `arms`.
fn case_body(scrutinee: &str, arms: Vec<Value>, result_type: &str) -> Value {
    let mut arguments = vec![reference(scrutinee)];
    arguments.extend(arms);
    json!({
        "term": "application", "operator": "case",
        "operation": {"identity": "filament.op.control.case", "laws": [], "mode": null,
                      "member": null, "leaves": []},
        "result_type": node_id(&key(result_type)), "arguments": arguments,
    })
}

fn case_node(body: Value) -> Value {
    node(
        "case",
        "expression",
        "case",
        "integer",
        &[],
        "expression",
        body,
    )
}

/// The three arms of `Shape`, in member declaration order.
fn shape_arms() -> Vec<Value> {
    vec![
        arm("Circle", &["r"], reference("r")),
        arm("Rect", &["w", "h"], reference("w")),
        arm("Empty", &[], reference("zero")),
    ]
}

/// The nodes every package below holds: the scalar types, the integer values
/// and the binder and scrutinee parameters.
fn common() -> Vec<Value> {
    vec![
        scalar("integer", "integer"),
        scalar("text", "text"),
        scalar("boolean", "boolean"),
        nfc_text(),
        integer_value("zero", "0"),
        integer_value("two", "2"),
        integer_value("three", "3"),
        parameter("s", "0", "shape"),
        parameter("r", "1", "integer"),
        parameter("w", "1", "integer"),
        parameter("h", "2", "integer"),
        parameter("t", "1", "text"),
    ]
}

/// `union Shape { Circle(Integer), Rect(Integer, Integer), Empty }`.
fn shape() -> Value {
    union_type(
        "shape",
        &[
            ("Circle", &["integer"]),
            ("Rect", &["integer", "integer"]),
            ("Empty", &[]),
        ],
    )
}

fn package_of(nodes: Vec<Value>) -> Value {
    let mut package = nominal_package(&[]);
    package["semantic_graph"]["nodes"] = Value::Array(nodes);
    let mut group_ordinals = std::collections::BTreeMap::<String, u64>::new();
    let count = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .len();
    for position in 0..count {
        let label = package["semantic_graph"]["nodes"][position]["recursion_group"]
            .as_str()
            .map(str::to_owned);
        if let Some(label) = label {
            let ordinal = group_ordinals.entry(label).or_default();
            let old = package["semantic_graph"]["nodes"][position]["node_id"].clone();
            let mut fresh = old.clone();
            fresh["ordinal"] = json!(*ordinal);
            reassign_node_id(&mut package, &old, &fresh);
            *ordinal += 1;
        }
    }
    settle(&mut package);
    package
}

/// The admitted `Shape` package: the union, `Shape::Rect(2, 3)` and the
/// three-arm `case` with every arm body an Integer.
fn shape_package() -> Value {
    let mut nodes = common();
    nodes.push(shape());
    nodes.push(union_value(
        "shape_rect",
        "shape",
        "Rect",
        &["two", "three"],
    ));
    nodes.push(case_node(case_body("s", shape_arms(), "integer")));
    package_of(nodes)
}

/// `shape_package` with `edit` applied to the node list before it is settled.
fn with_nodes(edit: impl FnOnce(&mut Vec<Value>)) -> Value {
    let mut nodes = common();
    nodes.push(shape());
    nodes.push(union_value(
        "shape_rect",
        "shape",
        "Rect",
        &["two", "three"],
    ));
    nodes.push(case_node(case_body("s", shape_arms(), "integer")));
    edit(&mut nodes);
    package_of(nodes)
}

/// Drops the nodes called `names`, so a defective union does not also
/// defect the nodes that name its members.
fn without(nodes: &mut Vec<Value>, names: &[&str]) {
    nodes.retain(|node| {
        !names
            .iter()
            .any(|name| node["node_id"]["path"][0] == key(name).as_str())
    });
}

fn replace(nodes: &mut [Value], name: &str, with: Value) {
    let position = nodes
        .iter()
        .position(|node| node["node_id"]["path"][0] == key(name).as_str())
        .unwrap_or_else(|| panic!("node {name}"));
    nodes[position] = with;
}

fn read(package: &Value) -> CheckedPackageV2ReadResult {
    crate::read_and_account(
        &canonical(package),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(package),
    )
}

fn admitted(case: &str, package: &Value) -> CheckedPackageV2 {
    match read(package) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("{case}: expected admission, read {other:?}"),
    }
}

fn position_of_form(package: &Value, tag: &str, form: &str) -> usize {
    package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_tag"] == tag && node["semantic_form"] == form)
        .expect("the node")
}

fn position_of(package: &Value, name: &str) -> usize {
    if name == "shape_rect" {
        return position_of_form(package, "value", "union_value");
    }
    if name == "shape" {
        return package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["declaration"]["qualified_name"] == json!(["shape"]))
            .expect("the Shape declaration");
    }
    package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"]["path"][0] == key(name).as_str())
        .unwrap_or_else(|| panic!("node {name}"))
}

fn expect(case: &str, package: &Value, code: Code, cause: Cause, path: &str) {
    match read(package) {
        CheckedPackageV2ReadResult::Refused(refusal) => assert_eq!(
            (
                refusal.code,
                refusal.cause,
                refusal.loci[0].path.as_ref().map(|path| path.as_str())
            ),
            (code, Some(cause), Some(path)),
            "{case}"
        ),
        other => panic!("{case}: expected a refusal, read {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// AC-99
// ---------------------------------------------------------------------------

#[trace("TC-048", "FR-038-AC-99")]
#[test]
fn tc_048_the_union_nodes_and_the_case_over_them_admit() {
    let package = shape_package();
    let reader = admitted("the Shape package", &package);
    let kinds: Vec<(&str, &str)> = reader
        .graph()
        .nodes()
        .map(|node| {
            (
                node.resolved_node().node_tag.as_ref(),
                node.resolved_node().semantic_form.as_ref(),
            )
        })
        .collect();
    for form in [
        ("composite_type", "union"),
        ("value", "union_value"),
        ("expression", "case"),
    ] {
        assert!(kinds.contains(&form), "{form:?}");
    }
}

fn union_witness(
    package: &Value,
) -> (
    CheckedPackageV2,
    filament_contract_model::CheckedNodeId,
    SelectedSourceUnionRow,
) {
    let admitted = admitted("union witness", package);
    let id: filament_contract_model::CheckedNodeId = serde_json::from_value(
        package["semantic_graph"]["nodes"][position_of(package, "shape")]["node_id"].clone(),
    )
    .expect("union node id");
    let source = fixture_source();
    let authority = source["authority"].as_str().expect("source authority");
    let identity = source["identity"].as_str().expect("source identity");
    let key = |name: &str| {
        NodeKey::new("fsl-union-stage", vec![PathSegment::Text(name.into())], 0).expect("stage key")
    };
    let handle = key("shape-type-handle");
    let settled = key("shape-settled");
    let members = [("Circle", 1), ("Rect", 2), ("Empty", 0)]
        .into_iter()
        .map(|(name, arity)| {
            SelectedUnionMemberRow::new(
                UnionMember::from_admitted(settled.clone(), name).expect("sealed member"),
                vec![typed_node_id(INTEGER_KEY); arity],
                vec![ValueType::Integer; arity],
            )
        })
        .collect();
    let row = SelectedSourceUnionRow::new(
        id.clone(),
        authority,
        identity,
        vec!["shape".into()],
        handle,
        settled,
        members,
    );
    (admitted, id, row)
}

#[trace("FR-352-AC-16", "FR-358-AC-2", "FR-358-AC-21")]
#[test]
fn selected_source_union_projects_only_with_complete_member_witness() {
    let package = shape_package();
    let (admitted, id, row) = union_witness(&package);
    let (budgeted, _) = crate::native_join_budget::assert_exact_join(&id, |budget, cursor| {
        SelectedExactIdentities::empty().with_source_union_rows(
            &admitted,
            [row.clone()],
            budget,
            cursor,
        )
    });
    let identities = SelectedExactIdentities::empty()
        .with_source_union_rows(
            &admitted,
            [row.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .expect("complete source union row");
    assert_eq!(identities, budgeted);
    let retained = identities.source_union_rows().next().expect("union row");
    assert_eq!(retained.settled_key, row.settled_key);
    assert_eq!(retained.members, row.members);
    let complete = admitted
        .project_exact_type(
            &id,
            &identities,
            &mut filament_contract_model::NativeJoinBudget::new(8, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(8).cursor(),
        )
        .expect("projection");
    assert_eq!(
        complete.value_type(),
        &ValueType::Composite(row.type_handle)
    );
    assert_eq!(complete.work(), 8);
    assert_eq!(
        admitted.clone().project_exact_type(
            &id,
            &identities,
            &mut filament_contract_model::NativeJoinBudget::new(8, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(8).cursor()
        ),
        Ok(complete)
    );
    let exhausted = admitted
        .project_exact_type(
            &id,
            &identities,
            &mut filament_contract_model::NativeJoinBudget::new(7, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(7).cursor(),
        )
        .unwrap_err();
    assert_eq!(exhausted.code, ExactTypeProjectionErrorCode::ExhaustedWork);
    assert_eq!(exhausted.work, 7);
}

#[trace("FR-352-AC-17")]
#[test]
fn selected_source_union_refuses_missing_and_mismatched_rows() {
    let package = shape_package();
    let (admitted, id, row) = union_witness(&package);
    let missing = admitted
        .project_exact_type(
            &id,
            &SelectedExactIdentities::empty(),
            &mut filament_contract_model::NativeJoinBudget::new(8, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(8).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        missing.code,
        ExactTypeProjectionErrorCode::UnavailableIdentityWitness
    );
    let variants = [
        {
            let mut row = row.clone();
            row.structural_node = typed_node_id(INTEGER_KEY);
            row
        },
        {
            let mut row = row.clone();
            row.source_authority = "other-authority".into();
            row
        },
        {
            let mut row = row.clone();
            row.source_identity = "other-source".into();
            row
        },
        {
            let mut row = row.clone();
            row.qualified_declaration = vec!["other".into()];
            row
        },
        {
            let mut row = row.clone();
            row.members.pop();
            row
        },
        {
            let mut row = row.clone();
            row.members.push(row.members[0].clone());
            row
        },
        {
            let mut row = row.clone();
            row.members.swap(0, 1);
            row
        },
        {
            let mut row = row.clone();
            row.members[0].payload.clear();
            row
        },
        {
            let mut row = row.clone();
            row.members[0].payload_nodes.clear();
            row
        },
        {
            let mut row = row.clone();
            row.members[0].payload_nodes[0] = typed_node_id(BOOLEAN_KEY);
            row
        },
        {
            let mut row = row.clone();
            row.members[0].payload_nodes[0].package = "other-package".into();
            row
        },
        {
            let mut row = row.clone();
            let other = NodeKey::new("other", vec![PathSegment::Text("union".into())], 0).unwrap();
            row.members[0].member = UnionMember::from_admitted(other, "Circle").unwrap();
            row
        },
    ];
    for mismatch in variants {
        let error = SelectedExactIdentities::empty()
            .with_source_union_rows(
                &admitted,
                [mismatch],
                &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
                &mut filament_contract_model::test_support::read_account_with_work(u64::MAX)
                    .cursor(),
            )
            .unwrap_err();
        assert_eq!(
            error.code,
            ExactTypeProjectionErrorCode::MismatchedIdentityWitness
        );
    }
    let duplicate = SelectedExactIdentities::empty()
        .with_source_union_rows(
            &admitted,
            [row.clone(), row.clone()],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        duplicate.code,
        ExactTypeProjectionErrorCode::ConflictingIdentityWitness
    );
    let mut foreign = row;
    foreign.structural_node.package = "other-package".into();
    let error = SelectedExactIdentities::empty()
        .with_source_union_rows(
            &admitted,
            [foreign],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap_err();
    assert_eq!(error.code, ExactTypeProjectionErrorCode::ForeignNode);

    let selected = SelectedExactIdentities::empty()
        .with_source_union_rows(
            &admitted,
            [union_witness(&package).2],
            &mut filament_contract_model::NativeJoinBudget::new(u64::MAX, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(u64::MAX).cursor(),
        )
        .unwrap();
    let mut changed_nodes = common();
    changed_nodes.push(union_type(
        "shape",
        &[
            ("Circle", &["boolean"]),
            ("Rect", &["integer", "integer"]),
            ("Empty", &[]),
        ],
    ));
    let stale_package = self::admitted("changed union body", &package_of(changed_nodes));
    let stale = stale_package
        .project_exact_type(
            &id,
            &selected,
            &mut filament_contract_model::NativeJoinBudget::new(8, u64::MAX),
            &mut filament_contract_model::test_support::read_account_with_work(8).cursor(),
        )
        .unwrap_err();
    assert_eq!(
        stale.code,
        ExactTypeProjectionErrorCode::MismatchedIdentityWitness
    );
}

#[trace("TC-048", "FR-038-AC-99")]
#[test]
fn tc_048_a_case_whose_arms_do_not_follow_the_union_refuses_at_the_case_node() {
    let arms_of = |arms: Vec<Value>| {
        with_nodes(|nodes| replace(nodes, "case", case_node(case_body("s", arms, "integer"))))
    };
    let cases: Vec<(&str, Value)> = vec![
        (
            "arms out of member order",
            arms_of(vec![
                arm("Rect", &["w", "h"], reference("w")),
                arm("Circle", &["r"], reference("r")),
                arm("Empty", &[], reference("zero")),
            ]),
        ),
        (
            "the Empty arm omitted",
            arms_of(vec![
                arm("Circle", &["r"], reference("r")),
                arm("Rect", &["w", "h"], reference("w")),
            ]),
        ),
        (
            "the Circle arm repeated",
            arms_of(vec![
                arm("Circle", &["r"], reference("r")),
                arm("Circle", &["r"], reference("r")),
                arm("Rect", &["w", "h"], reference("w")),
                arm("Empty", &[], reference("zero")),
            ]),
        ),
        (
            "a Rect binder aggregate of one reference",
            arms_of(vec![
                arm("Circle", &["r"], reference("r")),
                arm("Rect", &["w"], reference("w")),
                arm("Empty", &[], reference("zero")),
            ]),
        ),
        (
            "a Circle binder typed Text",
            arms_of(vec![
                arm("Circle", &["t"], reference("r")),
                arm("Rect", &["w", "h"], reference("w")),
                arm("Empty", &[], reference("zero")),
            ]),
        ),
        (
            "one arm body of another type than the result type",
            arms_of(vec![
                arm("Circle", &["r"], reference("t")),
                arm("Rect", &["w", "h"], reference("w")),
                arm("Empty", &[], reference("zero")),
            ]),
        ),
    ];
    for (case, package) in cases {
        let position = position_of_form(&package, "expression", "case");
        expect(
            case,
            &package,
            Code::IllTyped,
            Cause::OperatorIneligible,
            &format!("/semantic_graph/nodes/{position}"),
        );
    }
}

#[trace("TC-048", "FR-038-AC-99")]
#[test]
fn tc_048_a_union_type_refuses_a_repeated_member_and_a_payload_that_is_no_type() {
    let repeated = with_nodes(|nodes| {
        replace(
            nodes,
            "shape",
            union_type(
                "shape",
                &[
                    ("Circle", &["integer"]),
                    ("Circle", &["integer"]),
                    ("Empty", &[]),
                ],
            ),
        );
        without(nodes, &["case", "shape_rect"]);
    });
    let at = position_of(&repeated, "shape");
    expect(
        "Circle twice",
        &repeated,
        Code::InvalidPackage,
        Cause::DuplicateMember,
        &format!("/semantic_graph/nodes/{at}"),
    );
    let not_a_type = with_nodes(|nodes| {
        replace(
            nodes,
            "shape",
            union_type(
                "shape",
                &[
                    ("Circle", &["zero"]),
                    ("Rect", &["integer", "integer"]),
                    ("Empty", &[]),
                ],
            ),
        );
        without(nodes, &["case", "shape_rect"]);
    });
    let at = position_of(&not_a_type, "shape");
    expect(
        "a payload that is a value node",
        &not_a_type,
        Code::IllTyped,
        Cause::OperatorIneligible,
        &format!("/semantic_graph/nodes/{at}"),
    );
}

#[trace("TC-048", "FR-038-AC-99")]
#[test]
fn tc_048_a_union_value_must_construct_a_member_of_its_union() {
    for (case, value) in [
        (
            "a member that is not declared",
            union_value("shape_rect", "shape", "Triangle", &["two"]),
        ),
        (
            "a Rect with one payload term",
            union_value("shape_rect", "shape", "Rect", &["two"]),
        ),
        (
            "a Circle over a Text payload",
            union_value("shape_rect", "shape", "Circle", &["t"]),
        ),
        (
            "a type that is no union",
            union_value("shape_rect", "integer", "Circle", &["two"]),
        ),
    ] {
        let package = with_nodes(|nodes| replace(nodes, "shape_rect", value));
        let at = position_of(&package, "shape_rect");
        expect(
            case,
            &package,
            Code::IllTyped,
            Cause::TypeMismatch,
            &format!("/semantic_graph/nodes/{at}"),
        );
    }
    // The nullary member constructs over no payload.
    let package = with_nodes(|nodes| {
        replace(
            nodes,
            "shape_rect",
            union_value("shape_rect", "shape", "Empty", &[]),
        );
    });
    admitted("Shape::Empty", &package);
}

#[trace("TC-048", "FR-038-AC-227", "FR-038-AC-364")]
#[test]
fn tc_048_a_grouped_union_value_preserves_assigned_ordinals_and_refuses_malformed_ordinal() {
    let package = grouped_union_value_package();
    let nodes = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes");
    let position = position_of(&package, "shape_rect");
    let node = &nodes[position];
    let group = nodes
        .iter()
        .filter(|member| member["recursion_group"] == node["recursion_group"])
        .map(|member| member["node_id"].clone())
        .collect::<Vec<_>>();
    assert_eq!(group.len(), 2);
    let parameter = nodes
        .iter()
        .find(|member| member["body"]["members"][0]["value"]["value"] == "r")
        .expect("group parameter r");
    assert_eq!(group[0], parameter["node_id"]);
    assert_eq!(group[1], node["node_id"]);
    assert_eq!(group[0]["ordinal"], 0);
    assert_eq!(group[1]["ordinal"], 1);
    admitted("grouped union value", &package);
    let mut reassigned = package.clone();
    let old_id = reassigned["semantic_graph"]["nodes"][position]["node_id"].clone();
    let mut assigned_id = old_id.clone();
    assigned_id["ordinal"] = json!(3);
    reassign_node_id(&mut reassigned, &old_id, &assigned_id);
    rebuild_source_map(&mut reassigned);
    refresh_identity(&mut reassigned);
    let admitted_package = admitted("producer-assigned grouped ordinal", &reassigned);
    assert_eq!(
        admitted_package
            .document_held_id(position)
            .expect("graph node")
            .clone()
            .ordinal,
        3
    );
    let mut invalid = package.clone();
    invalid["semantic_graph"]["nodes"][position]["node_id"]["ordinal"] =
        json!(9007199254740992_u64);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&invalid) else {
        panic!("out-of-range grouped ordinal admitted");
    };
    assert_eq!((refusal.code, refusal.cause), (Code::MalformedWire, None));
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{position}/node_id/ordinal").as_str())
    );
}

#[trace("TC-048", "FR-038-AC-227")]
#[test]
fn tc_048_grouped_union_duplicate_structural_id_refuses_before_body_join() {
    let mut package = grouped_union_value_package();
    let value = position_of(&package, "shape_rect");
    let parameter = position_of(&package, "r");
    let duplicate = package["semantic_graph"]["nodes"][parameter]["node_id"].clone();
    package["semantic_graph"]["nodes"][value]["recursion_group"] = json!("other-group");
    package["semantic_graph"]["nodes"][value]["node_id"] = duplicate;
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&package) else {
        panic!("duplicate grouped structural id admitted");
    };
    assert_eq!(
        (refusal.code, refusal.cause),
        (Code::InvalidSemanticGraph, None)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(format!("/semantic_graph/nodes/{value}/node_id").as_str())
    );
}

fn grouped_union_value_package() -> Value {
    with_nodes(|nodes| {
        let mut parameter = parameter("r", "1", "integer");
        parameter["recursion_group"] = json!("g");
        replace(nodes, "r", parameter);
        let mut value = union_value("shape_rect", "shape", "Rect", &["r", "two"]);
        value["recursion_group"] = json!("g");
        replace(nodes, "shape_rect", value);
    })
}

#[trace("TC-048", "FR-038-AC-227", "FR-038-AC-364")]
#[test]
fn tc_048_a_grouped_union_has_public_reader_stage_controls() {
    let base = grouped_union_value_package();
    admitted("grouped precedence baseline", &base);
    let union = position_of(&base, "shape_rect");
    for case in [
        "wire",
        "owner",
        "graph",
        "declaration",
        "frame",
        "operation",
        "edge",
        "ordinal",
    ] {
        let mut control = base.clone();
        let (code, cause, path) = match case {
            "wire" => {
                control["semantic_graph"]["nodes"][union]["unexpected"] = json!(true);
                (
                    Code::UnknownMember,
                    None,
                    format!("/semantic_graph/nodes/{union}/unexpected"),
                )
            }
            "owner" => {
                let at = position_of(&control, "shape");
                control["semantic_graph"]["nodes"][at]["owner"]["identity"] =
                    json!("unselected/shape");
                (
                    Code::MissingDeclaration,
                    Some(Cause::MissingSelection),
                    format!("/semantic_graph/nodes/{at}/node_id"),
                )
            }
            "graph" => {
                control["semantic_graph"]["nodes"][union]["body"]["members"]
                    .as_array_mut()
                    .expect("members")
                    .push(binding("Empty", aggregate(vec![])));
                (
                    Code::InvalidSemanticGraph,
                    None,
                    format!("/semantic_graph/nodes/{union}/body"),
                )
            }
            "declaration" => {
                let mut duplicate = union_type("other", &[("Other", &[])]);
                let old_id = duplicate["node_id"].clone();
                let mut assigned_id = old_id.clone();
                assigned_id["path"] = json!(["shape"]);
                assigned_id["ordinal"] = json!(7);
                reassign_node_id(&mut duplicate, &old_id, &assigned_id);
                duplicate["declaration"]["qualified_name"] = json!(["shape"]);
                let later = control["semantic_graph"]["nodes"]
                    .as_array()
                    .expect("nodes")
                    .len();
                control["semantic_graph"]["nodes"]
                    .as_array_mut()
                    .expect("nodes")
                    .push(duplicate);
                (
                    Code::AmbiguousDeclaration,
                    Some(Cause::AmbiguousName),
                    format!("/semantic_graph/nodes/{later}/declaration/qualified_name"),
                )
            }
            "frame" => {
                let later = control["semantic_graph"]["nodes"]
                    .as_array()
                    .expect("nodes")
                    .len();
                control["semantic_graph"]["nodes"].as_array_mut().expect("nodes").push(node(
                    "bad_frame", "state", "frame", "integer", &[], "generated",
                    json!({"term":"frame","modifies":[],"creates":[],"deletes":[],"deletes_scoped":[]}),
                ));
                (
                    Code::InvalidModelBinding,
                    Some(Cause::MalformedDeclaration),
                    format!("/semantic_graph/nodes/{later}/semantic_type"),
                )
            }
            "operation" => {
                let at = position_of_form(&control, "expression", "case");
                control["semantic_graph"]["nodes"][at]["body"]["operation"]["identity"] =
                    json!("filament.op.unknown");
                (
                    Code::InvalidPackage,
                    Some(Cause::UnknownOperation),
                    format!("/semantic_graph/nodes/{at}/body/operation/identity"),
                )
            }
            "edge" => {
                // A scalar can carry this dangling edge; a literal's empty
                // dependency rule would mask the missing-target assertion.
                let at = position_of_form(&control, "scalar_type", "integer");
                control["semantic_graph"]["nodes"][at]["dependencies"]
                    .as_array_mut()
                    .expect("dependencies")
                    .push(node_id("absent/union-edge"));
                (
                    Code::InvalidSemanticGraph,
                    None,
                    format!("/semantic_graph/nodes/{at}/dependencies/0"),
                )
            }
            "ordinal" => {
                control["semantic_graph"]["nodes"][union]["node_id"]["ordinal"] =
                    json!(9007199254740992_u64);
                (
                    Code::MalformedWire,
                    None,
                    format!("/semantic_graph/nodes/{union}/node_id/ordinal"),
                )
            }
            _ => unreachable!(),
        };
        if !matches!(case, "wire" | "ordinal") {
            rebuild_source_map(&mut control);
            refresh_identity(&mut control);
        }
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&control) else {
            panic!("{case}: control admitted");
        };
        assert_eq!(
            (
                refusal.code,
                refusal.cause,
                refusal.loci[0].path.as_ref().map(|path| path.as_str())
            ),
            (code, cause, Some(path.as_str())),
            "{case}: {refusal:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// AC-106
// ---------------------------------------------------------------------------

fn text_law() -> Value {
    let catalog: Value = serde_json::from_str(
        filament_verification_contracts::operation_catalog::CHECKED_OPERATION_CATALOG_V1,
    )
    .expect("the catalog is JSON");
    catalog["law_roles"]["text_profile"][0].clone()
}

fn text_leaf(path: &[&str]) -> Value {
    json!({
        "path": path,
        "laws": [{"role": "text_profile", "definition": text_law()}],
        "mode": {"kind": "text_profile", "value": "nfc"},
    })
}

/// `filament.op.structural.eq` over `left` and `right`, carrying `leaves`.
fn equality(left: &str, right: &str, leaves: Vec<Value>) -> Value {
    node(
        "equality",
        "expression",
        "binary",
        "boolean",
        &[left, right],
        "expression",
        json!({
            "term": "application", "operator": "binary",
            "operation": {"identity": "filament.op.structural.eq", "laws": [], "mode": null,
                          "member": null, "leaves": leaves},
            "result_type": node_id(&key("boolean")),
            "arguments": [reference(left), reference(right)],
        }),
    )
}

/// `union Label { Named(Text[nfc]), Tagged(Integer, Text[nfc]), Empty }` and a
/// parameter `p` of it, beside `Shape` and its scrutinee, and an equality.
fn label_package(leaves: Vec<Value>) -> Value {
    let mut nodes = common();
    nodes.push(shape());
    nodes.push(union_type(
        "label",
        &[
            ("Named", &["nfc"]),
            ("Tagged", &["integer", "nfc"]),
            ("Empty", &[]),
        ],
    ));
    nodes.push(parameter("p", "3", "label"));
    nodes.push(equality("p", "p", leaves));
    let mut package = nominal_package(&[]);
    package["semantic_graph"]["nodes"] = Value::Array(nodes);
    package["lock"]["definition_selections"]
        .as_array_mut()
        .expect("definition selections")
        .push(text_law());
    settle(&mut package);
    package
}

fn leaves_at(package: &Value, tail: &str) -> String {
    format!(
        "/semantic_graph/nodes/{}/body/operation/leaves{tail}",
        position_of_form(package, "expression", "binary")
    )
}

#[trace("TC-048", "FR-038-AC-106")]
#[test]
fn tc_048_equality_over_values_of_one_union_admits_and_of_two_unions_refuses() {
    // Two `Shape` values: no payload reaches `text`, so `leaves` is empty.
    let with = |nodes: Vec<Value>| package_of(nodes);
    let mut shapes = common();
    shapes.push(shape());
    shapes.push(parameter("p", "3", "shape"));
    shapes.push(equality("s", "p", vec![]));
    admitted("two Shape values", &with(shapes));

    // A `Shape` value against a value of another union.
    let mut mixed = common();
    mixed.push(shape());
    mixed.push(union_type("other", &[("Only", &["integer"])]));
    mixed.push(parameter("p", "3", "other"));
    mixed.push(equality("s", "p", vec![]));
    let package = with(mixed);
    let at = position_of_form(&package, "expression", "binary");
    expect(
        "a Shape and another union",
        &package,
        Code::IllTyped,
        Cause::OperatorIneligible,
        &format!("/semantic_graph/nodes/{at}/body/arguments/1"),
    );
}

#[trace("TC-048", "FR-038-AC-106")]
#[test]
fn tc_048_the_leaves_of_a_union_are_member_and_position_paths_in_member_order() {
    let named = || text_leaf(&["member:Named", "position:0"]);
    let tagged = || text_leaf(&["member:Tagged", "position:1"]);
    admitted("both leaves", &label_package(vec![named(), tagged()]));

    for (case, leaves) in [
        ("only the Named leaf", vec![named()]),
        ("only the Tagged leaf", vec![tagged()]),
        ("no leaf", vec![]),
    ] {
        let package = label_package(leaves);
        expect(
            case,
            &package,
            Code::InvalidPackage,
            Cause::OperationLawMissing,
            &leaves_at(&package, ""),
        );
    }
    for (case, leaves) in [
        ("the Named leaf again", vec![named(), tagged(), named()]),
        (
            "a leaf for Empty",
            vec![named(), tagged(), text_leaf(&["member:Empty"])],
        ),
    ] {
        let package = label_package(leaves);
        expect(
            case,
            &package,
            Code::InvalidPackage,
            Cause::OperationLawMismatch,
            &leaves_at(&package, "/2"),
        );
    }
    // The members are in declaration order, and a leaf names its payload
    // position within the member, even for a single payload.
    for (case, leaves) in [
        ("members out of order", vec![tagged(), named()]),
        (
            "a Named leaf at the wrong position",
            vec![text_leaf(&["member:Named", "position:1"]), tagged()],
        ),
        (
            "a Named leaf without its position",
            vec![text_leaf(&["member:Named"]), tagged()],
        ),
    ] {
        let package = label_package(leaves);
        expect(
            case,
            &package,
            Code::InvalidPackage,
            Cause::OperationLawMismatch,
            &leaves_at(&package, "/0/path"),
        );
    }
}

/// `union <name> { Cons(<payload>, <name>), Nil }`, one recursion group, and a
/// parameter `p` of it under an equality carrying `leaves`.
fn list_package(name: &str, payload: &str, leaves: Vec<Value>) -> Value {
    let mut list = union_type(name, &[("Cons", &[payload, name]), ("Nil", &[])]);
    list["recursion_group"] = json!("g");
    let mut nodes = common();
    // `common` holds `s`, a parameter typed at `shape`.
    nodes.push(shape());
    nodes.push(list);
    nodes.push(parameter("p", "3", name));
    nodes.push(equality("p", "p", leaves));
    let mut package = nominal_package(&[]);
    package["semantic_graph"]["nodes"] = Value::Array(nodes);
    package["lock"]["definition_selections"]
        .as_array_mut()
        .expect("definition selections")
        .push(text_law());
    settle(&mut package);
    package
}

fn recursion_leaf(path: &[&str]) -> Value {
    json!({"path": path, "laws": [], "mode": null})
}

/// A cycle through a union is a recursion leaf, never `ill_typed`: equality over
/// `IntList` admits with no leaf, and over `TextList` with its text leaf and one
/// recursion leaf; a missing recursion leaf, `recursion:1` and a recursion leaf at
/// an `IntList` reentry are refused as for a record.
#[trace("TC-048", "FR-038-AC-106")]
#[test]
fn tc_048_a_cycle_through_a_union_is_a_recursion_leaf() {
    admitted("IntList", &list_package("int_list", "integer", vec![]));

    let text = || text_leaf(&["member:Cons", "position:0"]);
    let recursion = || recursion_leaf(&["member:Cons", "position:1", "recursion:0"]);
    admitted(
        "TextList",
        &list_package("text_list", "nfc", vec![text(), recursion()]),
    );

    let package = list_package("text_list", "nfc", vec![text()]);
    expect(
        "the recursion leaf missing",
        &package,
        Code::InvalidPackage,
        Cause::OperationLawMissing,
        &leaves_at(&package, ""),
    );
    let package = list_package(
        "text_list",
        "nfc",
        vec![
            text(),
            recursion_leaf(&["member:Cons", "position:1", "recursion:1"]),
        ],
    );
    expect(
        "recursion:1",
        &package,
        Code::InvalidPackage,
        Cause::OperationLawMismatch,
        &leaves_at(&package, "/1/path"),
    );
    let package = list_package("int_list", "integer", vec![recursion()]);
    expect(
        "a recursion leaf at an IntList reentry",
        &package,
        Code::InvalidPackage,
        Cause::OperationLawMismatch,
        &leaves_at(&package, "/0/path"),
    );
}

/// `union Chain { Link(Text[nfc], Chain), End }` in one recursion group, the
/// option `Option<Chain>` outside it, and a parameter `p` of the option under an
/// equality carrying `leaves`.
fn option_chain_package(leaves: Vec<Value>) -> Value {
    let mut chain = union_type("chain", &[("Link", &["nfc", "chain"]), ("End", &[])]);
    chain["recursion_group"] = json!("g");
    let option = node(
        "chain_option",
        "composite_type",
        "option",
        "chain_option",
        &["chain"],
        "type",
        aggregate(vec![reference("chain")]),
    );
    let mut nodes = common();
    nodes.push(shape());
    nodes.push(chain);
    nodes.push(option);
    nodes.push(parameter("p", "3", "chain_option"));
    nodes.push(equality("p", "p", leaves));
    let mut package = nominal_package(&[]);
    package["semantic_graph"]["nodes"] = Value::Array(nodes);
    package["lock"]["definition_selections"]
        .as_array_mut()
        .expect("definition selections")
        .push(text_law());
    settle(&mut package);
    package
}

/// Over `Option<Chain>` the union is entered one segment in, so its recursion
/// leaf reads `recursion:1` (FSpec FR-322 "Structural leaf walk"): the leaves
/// `["inner", "member:Link", "position:0"]` and `["inner", "member:Link",
/// "position:1", "recursion:1"]` admit; the recursion leaf missing (the text
/// leaf alone) and one reading `recursion:0` are refused.
#[trace("TC-048", "FR-038-AC-106")]
#[test]
fn tc_048_a_union_cycle_under_an_option_enters_at_recursion_one() {
    let text = || text_leaf(&["inner", "member:Link", "position:0"]);
    let recursion = |depth: &str| recursion_leaf(&["inner", "member:Link", "position:1", depth]);
    admitted(
        "Option<Chain>",
        &option_chain_package(vec![text(), recursion("recursion:1")]),
    );

    let package = option_chain_package(vec![text()]);
    expect(
        "the recursion leaf missing",
        &package,
        Code::InvalidPackage,
        Cause::OperationLawMissing,
        &leaves_at(&package, ""),
    );
    let package = option_chain_package(vec![text(), recursion("recursion:0")]);
    expect(
        "recursion:0",
        &package,
        Code::InvalidPackage,
        Cause::OperationLawMismatch,
        &leaves_at(&package, "/1/path"),
    );
}

/// A union type or union value body that is not its closed shape (an empty
/// union, a union value with two bindings, a binding whose value is no
/// `aggregate`) is `invalid_semantic_graph` at the node's `body`.
#[trace("TC-048", "FR-038-AC-99")]
#[test]
fn tc_048_a_malformed_union_body_refuses_at_the_node_body() {
    let two_bindings = node(
        "shape_rect",
        "value",
        "union_value",
        "shape",
        &["two", "three"],
        "expression",
        aggregate(vec![
            binding(
                "Rect",
                aggregate(vec![reference("two"), reference("three")]),
            ),
            binding("Circle", aggregate(vec![reference("two")])),
        ]),
    );
    let mut not_an_aggregate = node(
        "shape",
        "composite_type",
        "union",
        "shape",
        &["integer"],
        "declaration",
        aggregate(vec![binding("Circle", reference("integer"))]),
    );
    not_an_aggregate["declaration"] = json!({"qualified_name": ["shape"]});
    not_an_aggregate = owned_structural_node(not_an_aggregate, source_owner(&fixture_source()));
    for (name, malformed) in [
        ("shape", union_type("shape", &[])),
        ("shape", not_an_aggregate),
        ("shape_rect", two_bindings),
    ] {
        let package = with_nodes(|nodes| replace(nodes, name, malformed));
        let at = position_of(&package, name);
        match read(&package) {
            CheckedPackageV2ReadResult::Refused(refusal) => assert_eq!(
                (
                    refusal.code,
                    refusal.cause,
                    refusal.loci[0].path.as_ref().map(|path| path.as_str())
                ),
                (
                    Code::InvalidSemanticGraph,
                    None,
                    Some(format!("/semantic_graph/nodes/{at}/body").as_str())
                ),
                "{name}"
            ),
            other => panic!("{name}: expected a refusal, read {other:?}"),
        }
    }
}

/// The package with one diagnostics entry whose `details` is `term`.
fn with_details(mut package: Value, term: Value) -> Value {
    package["diagnostics"]["entries"] = json!([{
        "stage": "type_checking", "code": "ill_typed", "cause_tag": "invalid-value",
        "details": [term], "loci": [],
    }]);
    package
}

/// A `details` term that references a union or union value node is an ordinary
/// reference and admits; one that references an `expression`/`case` node is
/// refused `ill_typed`/`operator-ineligible` at the entry
/// (`/diagnostics/entries/{e}/details/{d}`), with no node key as locus.
#[trace("TC-048", "FR-038-AC-100")]
#[test]
fn tc_048_a_details_reference_to_a_union_node_admits_and_to_a_case_node_refuses() {
    let package = shape_package();
    let union_key = package["semantic_graph"]["nodes"][position_of(&package, "shape")]["node_id"]
        ["path"][0]
        .as_str()
        .expect("union key")
        .to_owned();
    admitted(
        "a union reference",
        &with_details(package.clone(), reference_to_key(&union_key)),
    );
    let union_value_key = package["semantic_graph"]["nodes"][position_of(&package, "shape_rect")]
        ["node_id"]["path"][0]
        .as_str()
        .expect("union value key")
        .to_owned();
    admitted(
        "a union value reference",
        &with_details(package.clone(), reference_to_key(&union_value_key)),
    );
    let case = position_of_form(&package, "expression", "case");
    let case_key = package["semantic_graph"]["nodes"][case]["node_id"]["path"][0]
        .as_str()
        .expect("digest")
        .to_owned();
    let refused = with_details(package, reference_to_key(&case_key));
    match read(&refused) {
        CheckedPackageV2ReadResult::Refused(refusal) => assert_eq!(
            (
                refusal.code,
                refusal.cause,
                refusal.loci[0].path.as_ref().map(|path| path.as_str()),
                refusal.locus
            ),
            (
                Code::IllTyped,
                Some(Cause::OperatorIneligible),
                Some("/diagnostics/entries/0/details/0"),
                None
            )
        ),
        other => panic!("a case node reference: expected a refusal, read {other:?}"),
    }
}

fn reference_to_key(label: &str) -> Value {
    json!({"term": "reference", "target": node_id(label)})
}

// ---------------------------------------------------------------------------
// AC-101
// ---------------------------------------------------------------------------

/// An admitted node lowers, under a profile that supports its tag, as data: its
/// lowered body and structural identity are the admitted ones; a
/// profile lacking the tag returns `unsupported` naming it.
fn lowers_as_data(case: &str, package: &Value, node: &str, tag: CheckedNodeTag) {
    let reader = admitted(case, package);
    let wire = package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|candidate| candidate["node_id"]["path"][0] == node)
        .expect("the node")
        .clone();
    let requested = [typed_node_id(node)];
    let every_tag = [
        CheckedNodeTag::ScalarType,
        CheckedNodeTag::CompositeType,
        CheckedNodeTag::BoundedDomain,
        CheckedNodeTag::Value,
        CheckedNodeTag::Expression,
        CheckedNodeTag::Temporal,
    ];
    let supported = CompleteLoweringProfileV2 {
        reference: filament_contract_model::LoweringProfileRef {
            authority: "filament".into(),
            identity: "complete-v1".into(),
        },
        required_source_selections: Vec::new(),
        supported_tags: every_tag.into_iter().collect(),
        require_bounds: false,
        work_limit: u64::MAX,
    };
    let lowered = reader.lower(&requested, &supported);
    let CompleteLoweringRecordV2::Lowered { node: lowered } = &lowered.records[0] else {
        panic!(
            "{case}: expected a lowered record, got {:?}",
            lowered.records[0]
        );
    };
    assert_eq!(
        serde_json::to_value(&lowered.node).expect("node"),
        wire,
        "{case}"
    );
    assert_eq!(
        serde_json::to_value(&lowered.node.body).expect("typed body"),
        wire["body"],
        "{case}"
    );
    assert_eq!(
        serde_json::to_value(&lowered.node.node_id).expect("lowered structural id"),
        wire["node_id"],
        "{case}"
    );

    let mut without = supported;
    without.supported_tags.remove(&tag);
    let refused = reader.lower(&requested, &without);
    assert!(
        matches!(
            &refused.records[0],
            CompleteLoweringRecordV2::Unsupported { node_tag, .. } if *node_tag == tag
        ),
        "{case}: {:?}",
        refused.records[0]
    );
}

#[trace("TC-048", "FR-038-AC-101")]
#[test]
fn tc_048_an_admitted_case_node_lowers_as_data() {
    let package = shape_package();
    let case = position_of_form(&package, "expression", "case");
    let digest = package["semantic_graph"]["nodes"][case]["node_id"]["path"][0]
        .as_str()
        .expect("digest")
        .to_owned();
    lowers_as_data(
        "the case node",
        &package,
        &digest,
        CheckedNodeTag::Expression,
    );
    // The union value is data too.
    let union_value_key = package["semantic_graph"]["nodes"][position_of(&package, "shape_rect")]
        ["node_id"]["path"][0]
        .as_str()
        .expect("union value key")
        .to_owned();
    lowers_as_data(
        "the union value",
        &package,
        &union_value_key,
        CheckedNodeTag::Value,
    );
}

#[trace("TC-048", "FR-038-AC-101")]
#[test]
fn tc_048_an_admitted_formula_node_lowers_as_data() {
    let package = v2_all_families();
    lowers_as_data(
        "the formula node",
        &package,
        &family_key("a2a2"),
        CheckedNodeTag::Temporal,
    );
}
