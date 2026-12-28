// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! TC-481 and TC-482: the source timed-model clock-place join (FR-374) and
//! the operation-body coverage (FR-375) over the package FSL's emit harness
//! writes for FSpec FR-789-AC-1's unit (`record W { c: Clock; }`,
//! `object O { w: W; d: Clock; }`, `time O dense unit ms;`), committed as
//! `tests/fixtures/qsl-2347-emitted/clock-place.json`. The fixtures are the
//! output of FSL's emit test harness; their sources and provenance are in the
//! README beside them.

// The library refusals these helpers return carry the kernel `Stop` inline.
#![allow(clippy::result_large_err)]

use super::*;
use filament_contract_model::{
    SelectedClockCollectionLayer, SelectedSourceClockRows, SelectedSourceObjectError,
    SelectedSourceRecordMemberRow, SelectedSourceRecordRow, SelectedSourceTupleRow,
    SelectedSourceUnionRow, SelectedTuplePositionRow, SelectedUnionClockPayloadRow,
    SelectedUnionMemberRow,
};
use filament_exact::{NodeKey, PathSegment, Presence, ValueType};

type EntryLayerEdit = fn(&mut Vec<SelectedClockCollectionLayer>);
type EntryEdit = fn(&mut SelectedSourceObjectRow, CheckedNodeId);

const CLOCK: &str = "ix://filament/native/Clock";
const I: &str = "test:spine-model";

fn emitted() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/qsl-2347-emitted/clock-place.json");
    serde_json::from_slice(&std::fs::read(path).expect("fixture")).expect("fixture json")
}

fn node_of(package: &Value, name: &str) -> CheckedNodeId {
    let index = nodes(package)
        .iter()
        .position(|node| node["declaration"]["qualified_name"][0] == name)
        .expect("declared node");
    serde_json::from_value(nodes(package)[index]["node_id"].clone()).expect("node id")
}

fn object_row(package: &Value) -> SelectedSourceObjectRow {
    SelectedSourceObjectRow {
        structural_node: node_of(package, "O"),
        source_authority: "agent-ix".into(),
        source_identity: "O".into(),
        is_abstract: false,
        supertypes: vec![],
        identity_fields: vec![],
        members: vec![
            SelectedSourceObjectMember::data("w", node_of(package, "W"), false),
            SelectedSourceObjectMember::clock("d", CLOCK),
        ],
        populations: vec![],
        operations: vec![SelectedSourceObjectOperation {
            identity: "O::step".into(),
            query: false,
            clock_parameters: vec![],
            parameters: vec![],
            result: None,
        }],
    }
}

fn record_row(package: &Value) -> SelectedSourceRecordRow {
    SelectedSourceRecordRow {
        structural_node: node_of(package, "W"),
        source_authority: "agent-ix".into(),
        source_identity: I.into(),
        qualified_declaration: vec!["W".into()],
        record_key: filament_contract_model::exact_fixture::node_key(
            "fsl-record",
            vec![PathSegment::Text("W".into())],
            0,
        )
        .expect("key"),
        members: vec![SelectedSourceRecordMemberRow {
            original_member_identity: "c".into(),
            admitted_name: "c".into(),
            presence: Presence::Required,
            type_node: None,
            value_type: None,
            member_type: Some(CLOCK.into()),
            collections: vec![],
        }],
    }
}

fn selected_rows<'a>(
    package: &'a CheckedPackageV2,
    rows: impl IntoIterator<Item = SelectedSourceObjectRow>,
    clock_rows: SelectedSourceClockRows<'_>,
) -> Result<SelectedSourceObjects<'a>, SelectedSourceObjectError> {
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage = filament_contract_model::exact_fixture::storage();
    SelectedSourceObjects::from_stage_rows_bounded(package, rows, clock_rows, &bounds, &storage)
}

fn joined(
    package: &Value,
    object: SelectedSourceObjectRow,
    record: Option<SelectedSourceRecordRow>,
) -> Result<(), SelectedSourceObjectError> {
    let admitted = admitted(package);
    let records: Vec<_> = record.into_iter().collect();
    selected_rows(
        &admitted,
        vec![object],
        SelectedSourceClockRows {
            records: &records,
            tuples: &[],
            unions: &[],
        },
    )
    .map(|_| ())
}

/// The `resolved_path` rows of the place at node `index`.
fn rows_mut(package: &mut Value, index: usize) -> &mut Vec<Value> {
    package["semantic_graph"]["nodes"][index]["body"]["members"][2]["value"]["members"]
        .as_array_mut()
        .expect("rows")
}

fn set_row(package: &mut Value, index: usize, row: usize, name: &str, value: &str) {
    let members = rows_mut(package, index)[row]["members"]
        .as_array_mut()
        .expect("row members");
    let binding = members
        .iter_mut()
        .find(|member| member["name"] == name)
        .expect("binding");
    binding["value"]["value"] = json!(value);
}

fn place(package: &Value, last: &str) -> usize {
    nodes(package)
        .iter()
        .position(|node| {
            node["semantic_form"] == "clock_place"
                && node["body"]["members"][2]["value"]["members"]
                    .as_array()
                    .and_then(|rows| rows.last())
                    .is_some_and(|row| {
                        row["members"].as_array().is_some_and(|members| {
                            members.iter().any(|member| {
                                member["name"] == "member_identity"
                                    && member["value"]["value"] == format!("ix://{I}/{last}")
                            })
                        })
                    })
        })
        .expect("place")
}

#[trace("TC-481", "FR-374-AC-1")]
#[test]
fn the_emitted_package_is_admitted_and_its_rows_join() {
    let package = emitted();
    joined(&package, object_row(&package), Some(record_row(&package))).expect("joins");
}

#[trace("TC-481", "FR-374-AC-2")]
#[test]
fn the_strict_read_refuses_each_edited_place_row() {
    let package = emitted();
    let (d, c) = (place(&package, "O/d"), place(&package, "W/c"));
    let cases: [(&str, usize, usize, &str, &str); 5] = [
        (
            "member identity",
            d,
            0,
            "member_identity",
            "ix://test:spine-model/O/e",
        ),
        (
            "foreign declaring",
            d,
            0,
            "declaring_type",
            "ix://other:id/O",
        ),
        ("not a clock", d, 0, "member_type", "Integer"),
        (
            "binding mismatch",
            c,
            0,
            "member_type",
            "ix://test:spine-model/V",
        ),
        (
            "selected declaring",
            c,
            1,
            "declaring_type",
            "ix://acme/orders/Order",
        ),
    ];
    for (case, node, row, name, value) in cases {
        let mut broken = package.clone();
        set_row(&mut broken, node, row, name, value);
        let path = format!("/semantic_graph/nodes/{node}/body/members/2/value/members/{row}");
        let refusal = refused(&broken);
        assert_eq!(refusal.code, Code::InvalidPackage, "{case}: {refusal:?}");
        assert_eq!(refusal.cause, Some(Cause::MalformedClockPlace), "{case}");
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|at| at.as_str()),
            Some(path.as_str()),
            "{case}: {refusal:?}"
        );
    }
}

#[trace("TC-481", "FR-374-AC-3")]
#[test]
fn the_identity_row_join_refuses_a_place_the_rows_do_not_show() {
    let package = emitted();
    let (d, c) = (place(&package, "O/d"), place(&package, "W/c"));
    let at = |node: usize, row: usize| {
        format!("/semantic_graph/nodes/{node}/body/members/2/value/members/{row}")
    };
    let mut missing_member = record_row(&package);
    missing_member.members.clear();
    let error =
        joined(&package, object_row(&package), Some(missing_member)).expect_err("no `c` entry");
    assert_eq!(error.code, RowError::MalformedClockPlace);
    assert_eq!(locus_path(&error), at(c, 1));
    let mut no_clock = object_row(&package);
    no_clock.members.retain(|member| &*member.name != "d");
    let error = joined(&package, no_clock, Some(record_row(&package))).expect_err("no `d` entry");
    assert_eq!(error.code, RowError::MalformedClockPlace);
    assert_eq!(locus_path(&error), at(d, 0));
    let mut optional = object_row(&package);
    optional.members[1].member_type = Some(format!("Option<{CLOCK}>").into());
    let error = joined(&package, optional, Some(record_row(&package))).expect_err("optional");
    assert_eq!(error.code, RowError::MalformedClockPlace);
    assert_eq!(locus_path(&error), at(d, 0));
    let error = joined(&package, object_row(&package), None).expect_err("no W row");
    assert_eq!(error.code, RowError::MalformedClockPlace);
    assert_eq!(locus_path(&error), at(c, 1));
    // A place whose coherent rows name a clock `O` declares no entry for
    // (FSpec FR-789-AC-3's `field(e)`): both stages accept the rows, the
    // join refuses.
    let mut undeclared = package.clone();
    *binding_mut(step_mut(&mut undeclared, d, 0), "name") = json!("e");
    set_row(
        &mut undeclared,
        d,
        0,
        "member_identity",
        "ix://test:spine-model/O/e",
    );
    let error = joined(
        &undeclared,
        object_row(&undeclared),
        Some(record_row(&undeclared)),
    )
    .expect_err("undeclared clock");
    assert_eq!(error.code, RowError::MalformedClockPlace);
    assert_eq!(locus_path(&error), at(d, 0));
}

#[trace("TC-481", "FR-374-AC-3")]
#[test]
fn a_missing_identity_row_is_reported_before_a_clock_place_defect() {
    let package = tuple_union();
    let rows = tuple_union_rows(&package);
    let mut object = tuple_union_object(&package, "O");
    object.members.retain(|member| &*member.name != "d");
    let admitted = admitted(&package);
    let error = selected_rows(
        &admitted,
        vec![object],
        SelectedSourceClockRows {
            records: &rows.records,
            tuples: &rows.tuples,
            unions: &rows.unions,
        },
    )
    .expect_err("Q has no row and O no `d` entry");
    assert_eq!(error.code, RowError::MissingIdentityWitness);
}

#[trace("TC-481", "FR-367-AC-7")]
#[test]
fn a_clock_entry_is_a_member_type_and_a_data_entry_a_type_node() {
    let package = emitted();
    let cases: [(&str, EntryEdit); 4] = [
        ("clock entry with a type node", |row, node| {
            row.members[1].type_node = Some(node)
        }),
        ("entry with neither", |row, _| {
            row.members[1].member_type = None
        }),
        ("clock entry named w", |row, _| {
            row.members[1].name = "w".into()
        }),
        ("clock entry typed Integer", |row, _| {
            row.members[1].member_type = Some("Integer".into())
        }),
    ];
    for (case, edit) in cases {
        let mut row = object_row(&package);
        edit(&mut row, node_of(&package, "W"));
        let error = joined(&package, row, Some(record_row(&package))).expect_err(case);
        assert_eq!(
            error.code,
            RowError::UnknownIdentityWitness,
            "{case}: {error:?}"
        );
    }
}

/// FSpec FR-790-AC-1's package: `Order` declares `deposit` and `quote`, `Sub`
/// redefines `deposit` and inherits `quote`.
fn coverage_rows() -> Vec<SelectedSourceObjectRow> {
    let mut order = row("Order", vec![], &["Orders"]);
    order.operations.push(SelectedSourceObjectOperation {
        identity: "Order::quote".into(),
        query: true,
        clock_parameters: vec![],
        parameters: vec![],
        result: None,
    });
    vec![order, row("Sub", vec![id("qualified:Order")], &[])]
}

fn cover(package: &Value) -> Result<(), SelectedSourceObjectError> {
    let admitted = admitted(package);
    selected_rows(&admitted, coverage_rows(), SelectedSourceClockRows::EMPTY).map(|_| ())
}

#[trace("TC-482", "FR-375-AC-1")]
#[test]
fn operation_bodies_cover_exactly_the_declared_operations() {
    cover(&bodies_package())
        .expect("two rows for Order, one for Sub, none for the inherited quote");
    let mut uncovered = bodies_package();
    body_rows_mut(&mut uncovered).retain(|row| row["operation"] != "quote");
    settle(&mut uncovered);
    let error = cover(&uncovered).expect_err("Order.quote has no body row");
    assert_eq!(error.code, RowError::InvalidValue);
    assert_eq!(locus_path(&error), "/operation_bodies");
    let mut ghost = bodies_package();
    let mut extra = row_of(&mut ghost, "qualified:Order", "quote").clone();
    extra["operation"] = json!("ghost");
    let mut all = body_rows_mut(&mut ghost).clone();
    all.push(extra);
    ghost["operation_bodies"] = sorted_body_rows(all);
    settle(&mut ghost);
    let k = body_rows_mut(&mut ghost)
        .iter()
        .position(|row| row["operation"] == "ghost")
        .expect("row");
    let error = cover(&ghost).expect_err("no row lists Order.ghost");
    assert_eq!(error.code, RowError::InvalidValue);
    assert_eq!(
        locus_path(&error),
        format!("/operation_bodies/{k}/operation")
    );
    // `Sub` lists no `quote`: a row for `Sub.quote` is one no row lists.
    let mut inherited = bodies_package();
    let mut extra = row_of(&mut inherited, "qualified:Order", "quote").clone();
    extra["declaring"] = node_id("qualified:Sub");
    let mut all = body_rows_mut(&mut inherited).clone();
    all.push(extra);
    inherited["operation_bodies"] = sorted_body_rows(all);
    settle(&mut inherited);
    let error = cover(&inherited).expect_err("Sub lists no quote");
    assert_eq!(error.code, RowError::InvalidValue);
}

fn locus_path(error: &SelectedSourceObjectError) -> &str {
    error
        .locus
        .as_ref()
        .and_then(|locus| locus.path.as_ref())
        .map(|path| path.as_str())
        .expect("located")
}

fn collections() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/qsl-2347-emitted/clock-collections.json");
    serde_json::from_slice(&std::fs::read(path).expect("fixture")).expect("fixture json")
}

fn layer(kind: &str, minimum: &str, maximum: &str) -> SelectedClockCollectionLayer {
    SelectedClockCollectionLayer {
        kind: kind.into(),
        minimum: minimum.into(),
        maximum: maximum.into(),
    }
}

fn collections_object(package: &Value) -> SelectedSourceObjectRow {
    let bounded = nodes(package)
        .iter()
        .find(|node| node["node_tag"] == "bounded_domain")
        .expect("the collection bound node");
    let mut q = SelectedSourceObjectMember::clock("q", format!("Sequence<{CLOCK}>"));
    q.collections = vec![layer("sequence", "0", "3")];
    let mut row = object_row(package);
    row.members = vec![
        SelectedSourceObjectMember::data(
            "r",
            serde_json::from_value(bounded["node_id"].clone()).expect("bound id"),
            false,
        ),
        SelectedSourceObjectMember::clock("d", CLOCK),
        q,
    ];
    row.operations[0].identity = "O::arm".into();
    row.operations[0].clock_parameters = vec!["x".into()];
    row.operations[0].parameters = vec![SelectedSourceObjectMember::clock("x", CLOCK)];
    row
}

#[trace("TC-481", "FR-374-AC-3")]
#[test]
fn a_collection_place_joins_its_layers_and_refuses_a_mismatch() {
    let package = collections();
    joined(
        &package,
        collections_object(&package),
        Some(record_row(&package)),
    )
    .expect("the emitted collection places join");
    let edits: [(&str, EntryLayerEdit); 4] = [
        ("maximum", |layers| layers[0].maximum = "4".into()),
        ("kind", |layers| layers[0].kind = "set".into()),
        ("minimum", |layers| layers[0].minimum = "1".into()),
        ("no layer", |layers| layers.clear()),
    ];
    for (case, edit) in edits {
        let mut row = collections_object(&package);
        edit(&mut row.members[2].collections);
        let error = joined(&package, row, Some(record_row(&package))).expect_err(case);
        assert_eq!(
            error.code,
            RowError::MalformedClockPlace,
            "{case}: {error:?}"
        );
    }
}

#[trace("TC-481", "FR-374-AC-2")]
#[test]
fn the_strict_read_refuses_a_collection_place_that_disagrees_with_the_binding() {
    let package = collections();
    let r = place(&package, "W/c");
    let cases: [(&str, usize, &str, &str); 5] = [
        ("slot maximum", 0, "maximum", "4"),
        ("slot kind", 0, "collection_kind", "set"),
        ("slot minimum", 0, "minimum", "1"),
        (
            "unknown declaring type",
            0,
            "declaring_type",
            "ix://test:spine-model/Nope",
        ),
        ("malformed member type", 0, "member_type", "Sequence<"),
    ];
    for (case, row, name, value) in cases {
        let mut broken = package.clone();
        set_row(&mut broken, r, row, name, value);
        let refusal = refused(&broken);
        assert_eq!(
            refusal.cause,
            Some(Cause::MalformedClockPlace),
            "{case}: {refusal:?}"
        );
    }
}

/// The package FSL emits for `tuple P (Clock, Integer)`,
/// `union U { armed(Clock), idle }` and an object `O` over them, with the
/// tuple and union member identities respelled as FSpec FR-789 rule 4
/// requires (`P/p0`, `U/armed`): FSL spells them `P/tuple/0` and
/// `U/union/armed`.
fn tuple_union() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/qsl-2347-emitted/clock-tuple-union.json");
    let text = std::fs::read_to_string(path).expect("fixture");
    let respelled = text
        .replace("/P/tuple/", "/P/p")
        .replace("/U/union/", "/U/");
    serde_json::from_str(&respelled).expect("fixture json")
}

fn typed(package: &Value, declaration: &str, field: &str) -> CheckedNodeId {
    let node = &nodes(package)[nodes(package)
        .iter()
        .position(|node| node["declaration"]["qualified_name"][0] == declaration)
        .expect("declared node")];
    let binding = node["body"]["members"]
        .as_array()
        .expect("members")
        .iter()
        .find(|member| member["name"] == field)
        .expect("binding");
    serde_json::from_value(binding["value"]["target"].clone()).expect("type node")
}

fn integer_node(package: &Value) -> CheckedNodeId {
    typed(package, "Q", "x")
}

fn tuple_union_object(package: &Value, name: &str) -> SelectedSourceObjectRow {
    let mut row = object_row(package);
    row.structural_node = node_of(package, name);
    row.source_identity = name.into();
    row.operations.clear();
    row.members = match name {
        "Q" => vec![SelectedSourceObjectMember::data(
            "x",
            integer_node(package),
            false,
        )],
        _ => {
            let mut members: Vec<_> = ["w", "p", "u", "r", "qq", "s", "t"]
                .iter()
                .map(|field| {
                    SelectedSourceObjectMember::data(*field, typed(package, "O", field), false)
                })
                .collect();
            let mut q = SelectedSourceObjectMember::clock("q", format!("Sequence<{CLOCK}>"));
            q.collections = vec![layer("sequence", "0", "3")];
            members.push(SelectedSourceObjectMember::clock("d", CLOCK));
            members.push(q);
            row.operations = vec![SelectedSourceObjectOperation {
                identity: "O::arm".into(),
                query: false,
                clock_parameters: vec!["x".into()],
                parameters: vec![
                    SelectedSourceObjectMember::clock("x", CLOCK),
                    SelectedSourceObjectMember::data("k", integer_node(package), false),
                ],
                result: None,
            }];
            members
        }
    };
    row
}

fn key(name: &str) -> NodeKey {
    filament_contract_model::exact_fixture::node_key(
        "fsl-clock",
        vec![PathSegment::Text(name.into())],
        0,
    )
    .expect("key")
}

fn clock_position(ordinal: u64, member_type: &str) -> SelectedTuplePositionRow {
    SelectedTuplePositionRow {
        ordinal,
        type_node: None,
        value_type: None,
        member_type: Some(member_type.into()),
        collections: vec![],
    }
}

struct Rows {
    records: Vec<SelectedSourceRecordRow>,
    tuples: Vec<SelectedSourceTupleRow>,
    unions: Vec<SelectedSourceUnionRow>,
}

fn tuple_union_rows(package: &Value) -> Rows {
    let mut w = record_row(package);
    w.structural_node = node_of(package, "W");
    w.members.push(SelectedSourceRecordMemberRow {
        original_member_identity: "n".into(),
        admitted_name: "n".into(),
        presence: Presence::Required,
        type_node: Some(typed(package, "W", "n")),
        value_type: Some(ValueType::Integer.into()),
        member_type: None,
        collections: vec![],
    });
    let tuple = SelectedSourceTupleRow {
        structural_node: node_of(package, "P"),
        source_authority: "agent-ix".into(),
        source_identity: I.into(),
        qualified_declaration: vec!["P".into()],
        type_handle: key("p"),
        positions: vec![
            clock_position(0, CLOCK),
            SelectedTuplePositionRow {
                ordinal: 1,
                type_node: Some(integer_node(package)),
                value_type: Some(ValueType::Integer.into()),
                member_type: None,
                collections: vec![],
            },
        ],
    };
    let settled = key("u-settled");
    let mut armed = SelectedUnionMemberRow::new(
        filament_contract_model::exact_fixture::union_member(settled.clone(), "armed")
            .expect("member"),
        vec![],
        vec![],
    );
    armed.clock_payload = vec![SelectedUnionClockPayloadRow {
        ordinal: 0,
        presence: Presence::Required,
        member_type: CLOCK.into(),
        collections: vec![],
    }];
    let idle = SelectedUnionMemberRow::new(
        filament_contract_model::exact_fixture::union_member(settled.clone(), "idle")
            .expect("member"),
        vec![],
        vec![],
    );
    let union = SelectedSourceUnionRow::new(
        node_of(package, "U"),
        "agent-ix",
        I,
        vec!["U".into()],
        key("u-handle"),
        settled,
        vec![armed, idle],
    );
    Rows {
        records: vec![w],
        tuples: vec![tuple],
        unions: vec![union],
    }
}

fn join_rows(package: &Value, rows: &Rows) -> Result<(), SelectedSourceObjectError> {
    let admitted = admitted(package);
    selected_rows(
        &admitted,
        vec![
            tuple_union_object(package, "O"),
            tuple_union_object(package, "Q"),
        ],
        SelectedSourceClockRows {
            records: &rows.records,
            tuples: &rows.tuples,
            unions: &rows.unions,
        },
    )
    .map(|_| ())
}

#[trace("TC-481", "FR-374-AC-3")]
#[test]
fn a_tuple_and_a_union_place_join_their_clock_positions() {
    let package = tuple_union();
    join_rows(&package, &tuple_union_rows(&package)).expect("FR-789-AC-4 joins");
}

/// The value of the binding `name` of an aggregate.
fn binding_mut<'v>(aggregate: &'v mut Value, name: &str) -> &'v mut Value {
    let found = aggregate["members"]
        .as_array_mut()
        .expect("aggregate members")
        .iter_mut()
        .find(|member| member["name"] == name)
        .expect("binding");
    &mut found["value"]["value"]
}

fn step_mut(package: &mut Value, node: usize, step: usize) -> &mut Value {
    &mut package["semantic_graph"]["nodes"][node]["body"]["members"][1]["value"]["members"][step]
}

fn row_mut(package: &mut Value, node: usize, row: usize) -> &mut Value {
    &mut rows_mut(package, node)[row]
}

/// The place whose first path step is the field `name`.
fn place_of(package: &Value, name: &str) -> usize {
    nodes(package)
        .iter()
        .position(|node| {
            node["semantic_form"] == "clock_place"
                && node["body"]["members"][1]["value"]["members"][0]["members"][1]["value"]["value"]
                    == name
        })
        .expect("place")
}

fn refuses_at_row(case: &str, package: &Value, rows: &Rows, node: usize, row: usize) {
    let error = join_rows(package, rows).expect_err(case);
    assert_eq!(
        error.code,
        RowError::MalformedClockPlace,
        "{case}: {error:?}"
    );
    assert_eq!(
        locus_path(&error),
        format!("/semantic_graph/nodes/{node}/body/members/2/value/members/{row}"),
        "{case}"
    );
}

#[trace("TC-481", "FR-374-AC-3")]
#[test]
fn the_join_refuses_a_tuple_or_union_place_the_rows_do_not_show() {
    let package = tuple_union();
    let rows = tuple_union_rows(&package);
    let (p, u) = (place_of(&package, "p"), place_of(&package, "u"));
    // `tuple(1)` is a data position, not a Clock.
    let mut data_position = package.clone();
    *binding_mut(step_mut(&mut data_position, p, 1), "index") = json!(1);
    set_row(
        &mut data_position,
        p,
        1,
        "member_identity",
        "ix://test:spine-model/P/p1",
    );
    refuses_at_row("data position", &data_position, &rows, p, 1);
    // `tuple(2)` is no position of `P`.
    let mut absent = package.clone();
    *binding_mut(step_mut(&mut absent, p, 1), "index") = json!(2);
    set_row(
        &mut absent,
        p,
        1,
        "member_identity",
        "ix://test:spine-model/P/p2",
    );
    refuses_at_row("absent position", &absent, &rows, p, 1);
    // `idle` has no payload.
    let mut nullary = package.clone();
    *binding_mut(step_mut(&mut nullary, u, 1), "case") = json!("idle");
    set_row(
        &mut nullary,
        u,
        1,
        "member_identity",
        "ix://test:spine-model/U/idle",
    );
    refuses_at_row("nullary case", &nullary, &rows, u, 1);
    // `armed` has no such case in the row.
    let mut no_member = package.clone();
    *binding_mut(step_mut(&mut no_member, u, 1), "case") = json!("gone");
    set_row(
        &mut no_member,
        u,
        1,
        "member_identity",
        "ix://test:spine-model/U/gone",
    );
    refuses_at_row("absent case", &no_member, &rows, u, 1);
    // The identity rows list no tuple or union row.
    let mut bare = tuple_union_rows(&package);
    bare.tuples.clear();
    refuses_at_row("no tuple row", &package, &bare, p, 1);
    let mut bare = tuple_union_rows(&package);
    bare.unions.clear();
    refuses_at_row("no union row", &package, &bare, u, 1);
    // A position typed otherwise than the row says.
    let mut forged = tuple_union_rows(&package);
    forged.tuples[0].positions[0].member_type = Some(format!("Option<{CLOCK}>").into());
    refuses_at_row("forged presence", &package, &forged, p, 1);
    let mut forged = tuple_union_rows(&package);
    forged.unions[0].members[0].clock_payload[0].member_type =
        "ix://filament/native/Integer".into();
    refuses_at_row("forged payload", &package, &forged, u, 1);
}

/// A `p`, `tuple(0)`, `slot` place over `tuple P (Sequence<Clock>[0, 2],
/// Integer)`: the slot's bounds are the position's, checked at the join.
fn sequence_position(package: &Value) -> (Value, usize) {
    let mut package = package.clone();
    let (p, q) = (place_of(&package, "p"), place_of(&package, "q"));
    let slot_step = step_mut(&mut package, q, 1).clone();
    let slot_row = row_mut(&mut package, q, 1).clone();
    let sequence = format!("Sequence<{CLOCK}>");
    let tuple_row = row_mut(&mut package, p, 1);
    *binding_mut(tuple_row, "member_type") = json!(sequence);
    *binding_mut(tuple_row, "collection_kind") = json!("sequence");
    *binding_mut(tuple_row, "minimum") = json!("0");
    *binding_mut(tuple_row, "maximum") = json!("2");
    let mut step = slot_step;
    *binding_mut(&mut step, "maximum") = json!(2);
    let mut row = slot_row;
    *binding_mut(&mut row, "path_step") = json!(2);
    package["semantic_graph"]["nodes"][p]["body"]["members"][1]["value"]["members"]
        .as_array_mut()
        .expect("steps")
        .push(step);
    rows_mut(&mut package, p).push(row);
    // The slot step's selector is an `Integer` the place now depends on.
    let integer = package["semantic_graph"]["nodes"][q]["dependencies"][1].clone();
    package["semantic_graph"]["nodes"][p]["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .push(integer);
    (package, p)
}

#[trace("TC-481", "FR-374-AC-3")]
#[test]
fn a_slot_after_a_tuple_position_is_admitted_and_joined_against_the_position() {
    let package = tuple_union();
    let (package, p) = sequence_position(&package);
    let mut rows = tuple_union_rows(&package);
    rows.tuples[0].positions[0].member_type = Some(format!("Sequence<{CLOCK}>").into());
    rows.tuples[0].positions[0].collections = vec![layer("sequence", "0", "2")];
    join_rows(&package, &rows).expect("the strict read admits it and the join accepts");
    let mut wrong = rows;
    wrong.tuples[0].positions[0].collections = vec![layer("sequence", "0", "3")];
    refuses_at_row("slot bounds", &package, &wrong, p, 1);
}

/// `package` with the data field `field` of `owner` retyped to the node at
/// position `to`.
fn retyped(package: &Value, owner: &str, field: &str, to: usize) -> Value {
    let mut package = package.clone();
    let at = nodes(&package)
        .iter()
        .position(|node| node["declaration"]["qualified_name"][0] == owner)
        .expect("owner");
    let new = nodes(&package)[to]["node_id"].clone();
    let body = &mut package["semantic_graph"]["nodes"][at]["body"]["members"];
    let binding = body
        .as_array_mut()
        .expect("members")
        .iter_mut()
        .find(|member| member["name"] == field)
        .expect("binding");
    let old = std::mem::replace(&mut binding["value"]["target"], new.clone());
    for dependency in package["semantic_graph"]["nodes"][at]["dependencies"]
        .as_array_mut()
        .expect("dependencies")
    {
        if *dependency == old {
            *dependency = new.clone();
        }
    }
    package
}

fn position_where(package: &Value, wanted: impl Fn(&Value) -> bool) -> usize {
    nodes(package).iter().position(wanted).expect("node")
}

#[trace("TC-481", "FR-374-AC-2")]
#[test]
fn a_data_field_retyped_to_another_declaration_refuses_at_the_strict_read() {
    let package = emitted();
    let w = place(&package, "W/c");
    for (case, form) in [("source unit", "unit"), ("native integer", "integer")] {
        let to = position_where(&package, |node| node["semantic_form"] == form);
        let forged = retyped(&package, "O", "w", to);
        let refusal = refused(&forged);
        assert_eq!(refusal.code, Code::InvalidPackage, "{case}: {refusal:?}");
        assert_eq!(refusal.cause, Some(Cause::MalformedClockPlace), "{case}");
        assert_eq!(
            refusal.loci[0].path.as_ref().map(|at| at.as_str()),
            Some(format!("/semantic_graph/nodes/{w}/body/members/2/value/members/0").as_str()),
            "{case}"
        );
    }
}

/// A range, a text bound, a quantity and the like can never hold a Clock, so
/// a clock place through a field of one is refused at the strict read.
#[trace("TC-481", "FR-374-AC-2")]
#[test]
fn a_data_field_over_a_type_that_cannot_hold_a_clock_refuses_at_the_strict_read() {
    let package = tuple_union();
    let w = place_of(&package, "w");
    for form in ["integer_range", "text_bounds"] {
        let to = position_where(&package, |node| node["semantic_form"] == form);
        refused_at(form, &retyped(&package, "O", "w", to), w, 0);
    }
}

fn id_of(path: &[&str]) -> Value {
    json!({"ordinal": 0, "package": "pkg", "path": path})
}

fn text_literal(package: &Value, value: &str) -> Value {
    let text = nodes(package)
        .iter()
        .find(|node| node["semantic_form"] == "text")
        .expect("text node")["node_id"]
        .clone();
    json!({"term": "literal", "type": text, "value": value, "value_kind": "text"})
}

fn binding(name: &str, value: Value) -> Value {
    json!({"term": "binding", "name": name, "value": value})
}

fn clause_node(path: &[&str], form: &str, body: Value, dependencies: Vec<Value>) -> Value {
    json!({
        "body": body, "dependencies": dependencies, "node_id": id_of(path),
        "node_tag": "timed_model", "occurrences": [{"ordinal": 0, "role": "expression"}],
        "schema_version": "filament.checked-semantic-graph/v2", "semantic_form": form,
        "semantic_type": id_of(path),
    })
}

/// The package FSL emits for `object O { d: Clock; q: Sequence<Clock>[0, 3];
/// ...; operation arm(x: Clock) modifies self.d; }`, with the two clauses FSL
/// does not emit written by hand: a `parameter` reset of `parameter` on the
/// anchor of `arm`, whose frame writes the field `written`. (A constraint is
/// only reachable through a guard, which needs an expression node; the join
/// reads a reset and a constraint alike.)
fn with_parameter_clauses(parameter: &str, written: &[&str]) -> Value {
    let mut package = collections();
    let o = node_of(&package, "O");
    let o = serde_json::to_value(o).expect("O id");
    let ms = nodes(&package)
        .iter()
        .find(|node| node["semantic_form"] == "unit")
        .expect("unit")["node_id"]
        .clone();
    let frame = json!({
        "body": {"creates": [], "deletes": [], "deletes_scoped": [], "term": "frame",
            "modifies": written.iter().map(|name| json!({"declaration": o, "kind": "field", "name": name, "scope": "receiver"})).collect::<Vec<_>>()},
        "dependencies": [o], "node_id": id_of(&["state", "frame", "arm"]),
        "node_tag": "state", "occurrences": [{"ordinal": 0, "role": "generated"}],
        "schema_version": "filament.checked-semantic-graph/v2", "semantic_form": "frame",
        "semantic_type": o,
    });
    let anchor_id = id_of(&["state", "operation_anchor", "arm"]);
    let anchor = json!({
        "body": {"term": "aggregate", "members": [
            binding("context", json!({"term": "reference", "target": o})),
            binding("operation", text_literal(&package, "arm")),
            binding("frame", json!({"term": "reference", "target": id_of(&["state", "frame", "arm"])})),
        ]},
        "dependencies": [o, id_of(&["state", "frame", "arm"])], "node_id": anchor_id,
        "node_tag": "state", "occurrences": [{"ordinal": 0, "role": "anchor"}],
        "schema_version": "filament.checked-semantic-graph/v2", "semantic_form": "operation_anchor",
        "semantic_type": o,
    });
    let quantity = |value: &str| json!({"term": "literal", "type": ms, "value": value, "value_kind": "quantity"});
    let operation = binding(
        "operation",
        json!({"term": "reference", "target": anchor_id}),
    );
    let reset_path = ["timed_model", "clock_reset", "arm"];
    let reset = clause_node(
        &reset_path,
        "clock_reset",
        json!({"term": "aggregate", "members": [
            binding("kind", text_literal(&package, "parameter")), operation,
            binding("parameter", text_literal(&package, parameter)), binding("value", quantity("0/1")),
        ]}),
        vec![anchor_id.clone()],
    );
    let graph = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    let root = graph.pop().expect("root");
    graph.extend([frame, anchor, reset, root]);
    let root = graph.last_mut().expect("root");
    let reference = |path: &[&str]| json!({"term": "reference", "target": id_of(path)});
    let members = root["body"]["members"].as_array_mut().expect("members");
    let at = members
        .iter_mut()
        .find(|member| member["name"] == "resets")
        .expect("array");
    at["value"]["members"] = json!([reference(&reset_path)]);
    let region = json!([{"end": 332, "start": 311,
        "source": {"authority": "agent-ix", "identity": "test:spine-model"}}]);
    let entry = |path: &[&str], role: &str| json!({"node_id": id_of(path), "ordinal": 0, "regions": region, "role": role});
    let entries = [
        entry(&["state", "frame", "arm"], "generated"),
        entry(&["state", "operation_anchor", "arm"], "anchor"),
        entry(&reset_path, "expression"),
    ];
    package["source_map"]
        .as_array_mut()
        .expect("source map")
        .extend(entries);
    let root = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .last_mut()
        .expect("root");
    let dependencies = root["dependencies"].as_array_mut().expect("dependencies");
    // Dependencies are in node-id order: the reset precedes the time source.
    let last = dependencies.len() - 1;
    dependencies.insert(last, id_of(&reset_path));
    // The operation's declared effect is the frame it anchors.
    package["operation_effects"][0]["effect"]["modifies"] = json!(written
        .iter()
        .map(|name| json!({"declaration": o, "kind": "field", "name": name, "scope": "receiver"}))
        .collect::<Vec<_>>());
    package
}

#[trace("TC-481", "FR-374-AC-4")]
#[test]
fn a_parameter_reset_joins_the_operations_clock_parameters() {
    let package = with_parameter_clauses("x", &["d"]);
    let object = collections_object(&package);
    joined(&package, object.clone(), Some(record_row(&package))).expect("x is a Clock parameter");
    let reset = nodes(&package).len() - 2;
    let at = format!("/semantic_graph/nodes/{reset}/body/members/2");
    // `k` names no Clock parameter of `arm`.
    let other = with_parameter_clauses("k", &["d"]);
    let error = joined(&other, collections_object(&other), Some(record_row(&other)))
        .expect_err("k is no clock parameter");
    assert_eq!(error.code, RowError::TimedNodeReference);
    assert_eq!(locus_path(&error), at);
    // `x` is a parameter whose declared type is no Clock.
    let integer = position_where(&package, |node| node["semantic_form"] == "integer");
    let integer = serde_json::from_value(nodes(&package)[integer]["node_id"].clone()).expect("id");
    let mut data = object;
    data.operations[0].clock_parameters.clear();
    data.operations[0].parameters = vec![SelectedSourceObjectMember::data("x", integer, false)];
    let error = joined(&package, data, Some(record_row(&package))).expect_err("a data x");
    assert_eq!(error.code, RowError::TimedNodeReference);
    assert_eq!(locus_path(&error), at);
}

#[trace("TC-481", "FR-374-AC-4")]
#[test]
fn a_parameter_reset_whose_frame_writes_no_clock_refuses_at_the_strict_read() {
    // `r` is a data field of `O`: the frame writes no clock.
    let data = with_parameter_clauses("x", &["r"]);
    let reset = nodes(&data).len() - 2;
    let refusal = refused(&data);
    assert_eq!(refusal.code, Code::InvalidPackage);
    assert_eq!(refusal.cause, Some(Cause::TimedNodeReference));
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|at| at.as_str()),
        Some(format!("/semantic_graph/nodes/{reset}/body/members/1/value/target").as_str())
    );
    // `d` is a clock member of `O`: no binding names it.
    admitted(&with_parameter_clauses("x", &["d"]));
}

#[trace("TC-481", "FR-374-AC-2")]
#[test]
fn a_declaring_type_of_the_wrong_declaration_kind_refuses_at_the_strict_read() {
    let package = tuple_union();
    let (p, w) = (place_of(&package, "p"), place_of(&package, "w"));
    let cases: [(&str, usize, &str, &str); 3] = [
        (
            "a record under a tuple step",
            p,
            "declaring_type",
            "ix://test:spine-model/W",
        ),
        (
            "a tuple under a field step",
            w,
            "declaring_type",
            "ix://test:spine-model/P",
        ),
        (
            "an object type under a tuple step",
            p,
            "declaring_type",
            "ix://test:spine-model/O",
        ),
    ];
    for (case, node, name, value) in cases {
        let mut broken = package.clone();
        set_row(&mut broken, node, 1, name, value);
        let refusal = refused(&broken);
        assert_eq!(
            refusal.cause,
            Some(Cause::MalformedClockPlace),
            "{case}: {refusal:?}"
        );
    }
}

fn node_id_of(package: &Value, form: &str) -> CheckedNodeId {
    let at = position_where(package, |node| node["semantic_form"] == form);
    serde_json::from_value(nodes(package)[at]["node_id"].clone()).expect("node id")
}

fn data_position(ordinal: u64, node: CheckedNodeId) -> SelectedTuplePositionRow {
    SelectedTuplePositionRow {
        ordinal,
        type_node: Some(node),
        value_type: Some(ValueType::Integer.into()),
        member_type: None,
        collections: vec![],
    }
}

/// A data tuple position is compared by its rendering: a range can never hold
/// a Clock, a time source is no type at all.
#[trace("TC-481", "FR-789-AC-4")]
#[test]
fn a_data_tuple_position_joins_by_its_rendering_where_fr_789_gives_one() {
    let package = tuple_union();
    let p = place_of(&package, "p");
    let mut interim = tuple_union_rows(&package);
    interim.tuples[0].positions[0] = data_position(0, node_id_of(&package, "integer_range"));
    refuses_at_row("a range-typed position", &package, &interim, p, 1);
    let mut unknown = tuple_union_rows(&package);
    unknown.tuples[0].positions[0] = data_position(0, node_id_of(&package, "time_source"));
    refuses_at_row("unrenderable position", &package, &unknown, p, 1);
    let mut known = tuple_union_rows(&package);
    known.tuples[0].positions[0] = data_position(0, integer_node(&package));
    refuses_at_row("a position of another type", &package, &known, p, 1);
}

const INTEGER: &str = "ix://filament/native/Integer";

/// `u`, `union(armed)`, `tuple(0)` over `union U { armed(first, second) }`:
/// the product `(first, second)` is the tuple row's declaring type. With
/// `bounds`, a `slot` step follows the position, which is then a `Sequence`
/// of Clock.
fn product_place(
    package: &Value,
    first: &str,
    second: &str,
    bounds: Option<(&str, &str)>,
) -> (Value, usize) {
    let mut package = package.clone();
    let (u, p, q) = (
        place_of(&package, "u"),
        place_of(&package, "p"),
        place_of(&package, "q"),
    );
    let product = format!("({first}, {second})");
    let (tuple_step, mut tuple_row) = (
        step_mut(&mut package, p, 1).clone(),
        row_mut(&mut package, p, 1).clone(),
    );
    let (slot_step, slot_row) = (
        step_mut(&mut package, q, 1).clone(),
        row_mut(&mut package, q, 1).clone(),
    );
    let integer = package["semantic_graph"]["nodes"][q]["dependencies"][1].clone();
    set_row(&mut package, u, 1, "member_type", &product);
    *binding_mut(&mut tuple_row, "path_step") = json!(2);
    *binding_mut(&mut tuple_row, "declaring_type") = json!(product);
    *binding_mut(&mut tuple_row, "member_identity") = json!(format!("{product}/p0"));
    *binding_mut(&mut tuple_row, "member_type") = json!(first);
    let mut steps = vec![tuple_step];
    let mut rows = vec![tuple_row];
    if let Some((minimum, maximum)) = bounds {
        *binding_mut(&mut rows[0], "collection_kind") = json!("sequence");
        *binding_mut(&mut rows[0], "minimum") = json!(minimum);
        *binding_mut(&mut rows[0], "maximum") = json!(maximum);
        let (mut step, mut row) = (slot_step, slot_row);
        *binding_mut(&mut step, "minimum") = json!(minimum.parse::<u64>().expect("minimum"));
        *binding_mut(&mut step, "maximum") = json!(maximum.parse::<u64>().expect("maximum"));
        *binding_mut(&mut row, "path_step") = json!(3);
        steps.push(step);
        rows.push(row);
        package["semantic_graph"]["nodes"][u]["dependencies"]
            .as_array_mut()
            .expect("dependencies")
            .push(integer);
    }
    package["semantic_graph"]["nodes"][u]["body"]["members"][1]["value"]["members"]
        .as_array_mut()
        .expect("steps")
        .extend(steps);
    rows_mut(&mut package, u).extend(rows);
    (package, u)
}

/// The identity rows for a product `armed(first, <data>)`: the clock position
/// at ordinal 0 and `data` as the position at ordinal 1.
fn product_rows(package: &Value, first: &str, data: CheckedNodeId) -> Rows {
    let mut rows = tuple_union_rows(package);
    let armed = &mut rows.unions[0].members[0];
    armed.payload_nodes = vec![data];
    armed.payload = vec![ValueType::Integer].into();
    armed.clock_payload[0].member_type = first.into();
    if first != CLOCK {
        armed.clock_payload[0].collections = vec![layer("sequence", "0", "2")];
    }
    rows
}

/// A union member with several payload positions is joined as the product
/// of their renderings.
#[trace("TC-481", "FR-789-AC-4")]
#[test]
fn a_union_payload_product_joins_the_renderings_of_its_positions() {
    let package = tuple_union();
    let integer = integer_node(&package);
    let (joined, u) = product_place(&package, CLOCK, INTEGER, None);
    join_rows(&joined, &product_rows(&package, CLOCK, integer.clone()))
        .expect("the product of both positions");
    let (text, _) = product_place(&package, CLOCK, "ix://filament/native/Text", None);
    refuses_at_row(
        "another second position",
        &text,
        &product_rows(&package, CLOCK, integer.clone()),
        u,
        1,
    );
    refuses_at_row(
        "a second position unrenderable",
        &joined,
        &product_rows(&package, CLOCK, node_id_of(&package, "time_source")),
        u,
        1,
    );
    join_rows(
        &joined,
        &product_rows(&package, CLOCK, node_id_of(&package, "integer_range")),
    )
    .expect("a position without a rendering yet is not compared");
    // `idle` carries no payload, whatever product the rows spell for it.
    let (mut nullary, _) = product_place(&package, CLOCK, INTEGER, None);
    *binding_mut(step_mut(&mut nullary, u, 1), "case") = json!("idle");
    set_row(
        &mut nullary,
        u,
        1,
        "member_identity",
        "ix://test:spine-model/U/idle",
    );
    set_row(&mut nullary, u, 1, "member_type", "()");
    set_row(&mut nullary, u, 2, "declaring_type", "()");
    set_row(&mut nullary, u, 2, "member_identity", "()/p0");
    refuses_at_row(
        "nullary case typed as the empty product",
        &nullary,
        &tuple_union_rows(&package),
        u,
        1,
    );
}

/// FR-789 join rule 2 after a union's product: a `slot` step follows the
/// tuple row, whose bounds the identity rows then check.
#[trace("TC-481", "FR-789-AC-4")]
#[test]
fn a_slot_after_a_union_payload_product_is_admitted_and_joined() {
    let package = tuple_union();
    let sequence = format!("Sequence<{CLOCK}>");
    let (joined, u) = product_place(&package, &sequence, INTEGER, Some(("0", "2")));
    let rows = product_rows(&package, &sequence, integer_node(&package));
    join_rows(&joined, &rows).expect("the product position's bounds");
    let mut wrong = product_rows(&package, &sequence, integer_node(&package));
    wrong.unions[0].members[0].clock_payload[0].collections = vec![layer("sequence", "0", "3")];
    refuses_at_row("slot bounds after a product", &joined, &wrong, u, 2);
}

/// The reset's frame is joined against the identity rows: it writes a clock
/// member when any one of its modifications names a member whose entry is
/// exactly `Clock`, and a `Sequence` of Clock is not one.
#[trace("TC-481", "FR-374-AC-4")]
#[test]
fn a_reset_frame_must_write_a_clock_member_the_rows_list() {
    let both = with_parameter_clauses("x", &["d", "r"]);
    joined(&both, collections_object(&both), Some(record_row(&both)))
        .expect("one clock modification among others");
    let sequence = with_parameter_clauses("x", &["q"]);
    let reset = nodes(&sequence).len() - 2;
    let error = joined(
        &sequence,
        collections_object(&sequence),
        Some(record_row(&sequence)),
    )
    .expect_err("a Sequence of Clock is no clock member");
    assert_eq!(error.code, RowError::TimedNodeReference);
    assert_eq!(
        locus_path(&error),
        format!("/semantic_graph/nodes/{reset}/body/members/1/value/target")
    );
}

fn refused_at(case: &str, package: &Value, node: usize, row: usize) {
    let refusal = refused(package);
    assert_eq!(refusal.code, Code::InvalidPackage, "{case}: {refusal:?}");
    assert_eq!(refusal.cause, Some(Cause::MalformedClockPlace), "{case}");
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|at| at.as_str()),
        Some(format!("/semantic_graph/nodes/{node}/body/members/2/value/members/{row}").as_str()),
        "{case}: {refusal:?}"
    );
}

/// The row and the slot step that follows it agree, so that only the binding
/// can refuse: the bounds are the type's own at the strict read.
#[trace("TC-481", "FR-374-AC-3")]
#[test]
fn the_strict_read_checks_a_slot_against_the_bindings_own_bounds() {
    let package = collections();
    let r = place(&package, "W/c");
    admitted(&package);
    let edits: [(&str, &str, Value, &str); 3] = [
        ("maximum", "maximum", json!(4), "4"),
        ("minimum", "minimum", json!(1), "1"),
        ("kind", "collection", json!("set"), "set"),
    ];
    for (case, step_name, step_value, row_value) in edits {
        let mut broken = package.clone();
        *binding_mut(step_mut(&mut broken, r, 1), step_name) = step_value;
        let row_name = if step_name == "collection" {
            "collection_kind"
        } else {
            step_name
        };
        set_row(&mut broken, r, 0, row_name, row_value);
        refused_at(case, &broken, r, 0);
    }
}

/// A data field's binding that has no FR-789 rendering is refused, and a row
/// that names a type the package does not declare is refused, not skipped.
#[trace("TC-481", "FR-374-AC-2")]
#[test]
fn the_strict_read_refuses_a_row_it_cannot_ground_in_the_package() {
    let package = tuple_union();
    let w = place_of(&package, "w");
    // A time source is no type a field has.
    let source = position_where(&package, |node| node["semantic_form"] == "time_source");
    refused_at(
        "unrenderable binding",
        &retyped(&package, "O", "w", source),
        w,
        0,
    );
    // The field is a source unit: its row is as its type spells it, but a
    // field step cannot name a unit as its declaring type.
    let unit = position_where(&package, |node| node["semantic_form"] == "unit");
    let mut ghost = retyped(&package, "O", "w", unit);
    set_row(&mut ghost, w, 0, "member_type", "ix://test:spine-model/ms");
    set_row(
        &mut ghost,
        w,
        1,
        "declaring_type",
        "ix://test:spine-model/ms",
    );
    set_row(
        &mut ghost,
        w,
        1,
        "member_identity",
        "ix://test:spine-model/ms/c",
    );
    refused_at("a unit as the declaring type", &ghost, w, 1);
    // A union row's payload product is not a type spelling.
    let (mut malformed, u) = product_place(&package, CLOCK, INTEGER, None);
    set_row(&mut malformed, u, 1, "member_type", "Sequence<");
    set_row(&mut malformed, u, 2, "declaring_type", "Sequence<");
    refused_at("malformed member type", &malformed, u, 1);
}

/// A tuple row's slot is joined at the identity rows, also after a union's
/// product.
#[trace("TC-481", "FR-789-AC-4")]
#[test]
fn the_strict_read_admits_a_slot_after_a_product_row() {
    let package = tuple_union();
    let sequence = format!("Sequence<{CLOCK}>");
    let (product, _) = product_place(&package, &sequence, INTEGER, Some(("0", "2")));
    admitted(&product);
}

/// The complete witness fixture's identities without the source `family`
/// rows (4 union, 5 record, 6 tuple), which a test then joins itself.
fn identities_without(
    fixture: &crate::checked_package_v2_owners::CompleteWitnessFixture,
    family: usize,
) -> filament_contract_model::SelectedExactIdentities {
    use filament_contract_model::SelectedExactIdentities;
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
    let declarations: Vec<_> = fixture.identities.declaration_rows().cloned().collect();
    let fields = fixture.identities.field_rows().to_vec();
    let mut selected = SelectedExactIdentities::from_stage_rows_bounded(
        &fixture.package,
        declarations,
        fields,
        &bounds,
        &storage,
    )
    .expect("declarations");
    selected = selected
        .with_admitted_type_rows_bounded(
            &fixture.package,
            &fixture.tuples,
            &fixture.units,
            &bounds,
            &storage,
        )
        .expect("admitted types");
    if family != 4 {
        selected = selected
            .with_source_union_rows_bounded(
                &fixture.package,
                fixture.identities.source_union_rows().cloned(),
                &bounds,
                &storage,
            )
            .expect("unions");
    }
    if family != 5 {
        selected = selected
            .with_source_record_rows_bounded(
                &fixture.package,
                fixture.identities.source_record_rows().cloned(),
                &bounds,
                &storage,
            )
            .expect("records");
    }
    if family != 6 {
        selected = selected
            .with_source_tuple_rows_bounded(
                &fixture.package,
                fixture.identities.source_tuple_rows().cloned(),
                &bounds,
                &storage,
            )
            .expect("tuples");
    }
    selected
}

/// FR-367 "Member entries" at the record, tuple and union identity rows: a
/// clock entry is a rendering ending in the native clock type, a record's
/// clock entry shares no name with a binding, and a union member's clock
/// payload entries have unique ordinals within the declared payload.
#[trace("TC-481", "FR-367-AC-7")]
#[test]
fn record_tuple_and_union_clock_entries_follow_the_fr_367_entry_rules() {
    use crate::checked_package_v2_owners::complete_witness_fixture;
    use filament_contract_model::{
        ExactTypeProjectionBoundedError, ExactTypeProjectionErrorCode as Witness,
    };
    let fixture = complete_witness_fixture();
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage =
        || filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
    let records: Vec<SelectedSourceRecordRow> =
        fixture.identities.source_record_rows().cloned().collect();
    let tuples: Vec<SelectedSourceTupleRow> =
        fixture.identities.source_tuple_rows().cloned().collect();
    let unions: Vec<SelectedSourceUnionRow> =
        fixture.identities.source_union_rows().cloned().collect();
    let record_join = |rows: Vec<SelectedSourceRecordRow>| {
        identities_without(&fixture, 5)
            .with_source_record_rows_bounded(&fixture.package, rows, &bounds, &storage())
            .map(|_| ())
    };
    let tuple_join = |rows: Vec<SelectedSourceTupleRow>| {
        identities_without(&fixture, 6)
            .with_source_tuple_rows_bounded(&fixture.package, rows, &bounds, &storage())
            .map(|_| ())
    };
    let union_join = |rows: Vec<SelectedSourceUnionRow>| {
        identities_without(&fixture, 4)
            .with_source_union_rows_bounded(&fixture.package, rows, &bounds, &storage())
            .map(|_| ())
    };
    let clock_member = |name: &str, rendering: &str| SelectedSourceRecordMemberRow {
        original_member_identity: name.into(),
        admitted_name: name.into(),
        presence: Presence::Required,
        type_node: None,
        value_type: None,
        member_type: Some(rendering.into()),
        collections: vec![],
    };
    let refused_as = |case: &str, result: Result<(), ExactTypeProjectionBoundedError>| {
        let error = result.expect_err(case);
        let ExactTypeProjectionBoundedError::Refused(error) = error else {
            panic!("{case}: bounded operation stopped unexpectedly: {error:?}");
        };
        assert_eq!(
            error.code,
            Witness::MismatchedIdentityWitness,
            "{case}: {error:?}"
        );
    };
    // The record: a Clock entry beside the data entry, wrapped or not.
    for rendering in [
        CLOCK.to_owned(),
        format!("Option<{CLOCK}>"),
        format!("Sequence<{CLOCK}>"),
    ] {
        let mut rows = records.clone();
        rows[0].members.push(clock_member("k", &rendering));
        record_join(rows).unwrap_or_else(|error| panic!("{rendering}: {error:?}"));
    }
    let mut rows = records.clone();
    rows[0].members.push(clock_member("k", INTEGER));
    refused_as("a record clock entry that is no Clock", record_join(rows));
    let mut rows = records.clone();
    rows[0]
        .members
        .push(clock_member("k", "ix://filament/native/Clocks"));
    refused_as("a rendering that only resembles Clock", record_join(rows));
    let mut rows = records.clone();
    rows[0].members.push(clock_member("n", CLOCK));
    refused_as("a record clock entry named as a binding", record_join(rows));
    // The tuple: a Clock position after the data position.
    let mut rows = tuples.clone();
    rows[0].positions.push(clock_position(1, CLOCK));
    tuple_join(rows).expect("a Clock position");
    let mut rows = tuples.clone();
    rows[0].positions.push(clock_position(1, INTEGER));
    refused_as("a tuple clock position that is no Clock", tuple_join(rows));
    // The union: a Clock payload entry after the data position.
    let entry = |ordinal: u64, rendering: &str| SelectedUnionClockPayloadRow {
        ordinal,
        presence: Presence::Required,
        member_type: rendering.into(),
        collections: vec![],
    };
    let mut rows = unions.clone();
    rows[0].members[0].clock_payload = vec![entry(1, CLOCK)];
    union_join(rows).expect("a Clock payload entry");
    let mut rows = unions.clone();
    rows[0].members[0].clock_payload = vec![entry(0, CLOCK)];
    union_join(rows).expect("a clock position before the data position");
    let mut rows = unions.clone();
    rows[0].members[0].clock_payload = vec![entry(1, INTEGER)];
    refused_as("a union clock payload that is no Clock", union_join(rows));
    let mut rows = unions.clone();
    rows[0].members[0].clock_payload = vec![entry(2, CLOCK)];
    refused_as("a union clock ordinal past the payload", union_join(rows));
    let mut rows = unions.clone();
    rows[0].members[0].clock_payload = vec![entry(1, CLOCK), entry(1, CLOCK)];
    refused_as("a repeated union clock ordinal", union_join(rows));
}

/// A record clock entry is compared with every binding, not only the first
/// or the last: `W` is given a second binding `m`.
#[trace("TC-481", "FR-367-AC-7")]
#[test]
fn a_record_clock_entry_shares_no_name_with_any_of_several_bindings() {
    use filament_contract_model::{
        ExactTypeProjectionBoundedError, ExactTypeProjectionErrorCode as Witness,
        SelectedExactIdentities,
    };
    let mut package = tuple_union();
    let w = nodes(&package)
        .iter()
        .position(|node| node["declaration"]["qualified_name"][0] == "W")
        .expect("W");
    let integer = nodes(&package)
        [position_where(&package, |node| node["semantic_form"] == "integer")]["node_id"]
        .clone();
    let node = &mut package["semantic_graph"]["nodes"][w];
    node["body"]["members"]
        .as_array_mut()
        .expect("members")
        .push(binding(
            "m",
            json!({"term": "reference", "target": integer}),
        ));
    node["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .insert(0, integer.clone());
    let admitted_package = admitted(&package);
    let row = |clock_name: &str| {
        let data = |name: &str, node: &Value| SelectedSourceRecordMemberRow {
            original_member_identity: name.into(),
            admitted_name: name.into(),
            presence: Presence::Required,
            type_node: Some(serde_json::from_value(node.clone()).expect("id")),
            value_type: Some(ValueType::Integer.into()),
            member_type: None,
            collections: vec![],
        };
        let range = nodes(&package)
            [position_where(&package, |node| node["semantic_form"] == "integer_range")]["node_id"]
            .clone();
        let mut row = record_row(&package);
        row.members = vec![
            SelectedSourceRecordMemberRow {
                original_member_identity: clock_name.into(),
                admitted_name: clock_name.into(),
                presence: Presence::Required,
                type_node: None,
                value_type: None,
                member_type: Some(CLOCK.into()),
                collections: vec![],
            },
            data("n", &range),
            data("m", &integer),
        ];
        row
    };
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage =
        || filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
    let join = |row: SelectedSourceRecordRow| {
        SelectedExactIdentities::from_stage_rows_bounded(
            &admitted_package,
            [],
            [],
            &bounds,
            &storage(),
        )
        .expect("identities")
        .with_source_record_rows_bounded(&admitted_package, [row], &bounds, &storage())
        .map(|_| ())
    };
    join(row("c")).expect("a clock entry named for neither binding");
    for taken in ["n", "m"] {
        let error = join(row(taken)).expect_err(taken);
        let ExactTypeProjectionBoundedError::Refused(error) = error else {
            panic!("{taken}: bounded operation stopped unexpectedly: {error:?}");
        };
        assert_eq!(
            error.code,
            Witness::MismatchedIdentityWitness,
            "{taken}: {error:?}"
        );
    }
}

/// A slot straight after a union row whose payload is a product has no
/// collection layer to check against: a product is not a collection. The
/// strict read passes it only while a part of the product has no rendering,
/// whose text is then not compared; the join refuses it.
#[trace("TC-481", "FR-789-AC-4")]
#[test]
fn a_slot_straight_after_a_payload_product_is_refused() {
    let package = tuple_union();
    let (u, q) = (place_of(&package, "u"), place_of(&package, "q"));
    let mut forged = package.clone();
    let (slot_step, mut slot_row) = (
        step_mut(&mut forged, q, 1).clone(),
        row_mut(&mut forged, q, 1).clone(),
    );
    let integer = forged["semantic_graph"]["nodes"][q]["dependencies"][1].clone();
    *binding_mut(&mut slot_row, "path_step") = json!(2);
    set_row(
        &mut forged,
        u,
        1,
        "member_type",
        &format!("Sequence<{CLOCK}>"),
    );
    set_row(&mut forged, u, 1, "collection_kind", "sequence");
    set_row(&mut forged, u, 1, "minimum", "0");
    set_row(&mut forged, u, 1, "maximum", "3");
    forged["semantic_graph"]["nodes"][u]["body"]["members"][1]["value"]["members"]
        .as_array_mut()
        .expect("steps")
        .push(slot_step);
    rows_mut(&mut forged, u).push(slot_row);
    forged["semantic_graph"]["nodes"][u]["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .push(integer);
    // `armed(Clock, <range>)`: the second part has no rendering yet.
    let mut rows = tuple_union_rows(&package);
    let armed = &mut rows.unions[0].members[0];
    armed.payload_nodes = vec![node_id_of(&package, "integer_range")];
    armed.payload = vec![ValueType::Integer].into();
    refuses_at_row("a slot after a product", &forged, &rows, u, 1);
    // One position is a collection: the same place joins.
    let mut single = tuple_union_rows(&package);
    single.unions[0].members[0].clock_payload[0].member_type = format!("Sequence<{CLOCK}>").into();
    single.unions[0].members[0].clock_payload[0].collections = vec![layer("sequence", "0", "3")];
    join_rows(&forged, &single).expect("a single collection position");
}

/// A single union position with no rendering yet cannot be a Clock.
#[trace("TC-481", "FR-789-AC-4")]
#[test]
fn a_single_union_position_that_cannot_hold_a_clock_is_refused() {
    let package = tuple_union();
    let u = place_of(&package, "u");
    let mut rows = tuple_union_rows(&package);
    let armed = &mut rows.unions[0].members[0];
    armed.clock_payload.clear();
    armed.payload_nodes = vec![node_id_of(&package, "integer_range")];
    armed.payload = vec![ValueType::Integer].into();
    refuses_at_row("a range as the only position", &package, &rows, u, 1);
}
