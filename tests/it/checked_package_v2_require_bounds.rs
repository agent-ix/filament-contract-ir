// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! IR-296: `require_bounds` tests the types a value or expression is typed
//! at, never a type that is only a `literal.type` annotation (FR-322 requires
//! one on every literal, including the name literal of every parameter).

use crate::support::checked_package::{
    BOOLEAN_KEY, INTEGER_KEY, bounds_body, canonical, evidence_for, node_id,
    nominal_fixture_members, nominal_package, over_body, settle,
};
use filament_contract_model::{
    CheckedNodeId, CheckedNodeTag, CheckedPackageReadLimits, CheckedPackageRefusalCode,
    CheckedPackageV2, CheckedPackageV2ReadResult, CheckedTerm, CompleteLoweringProfileV2,
    CompleteLoweringRecordV2, LiteralKind,
};
use ix_trace_rs::trace;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::LazyLock;

struct Fixture {
    value: Value,
    ids: BTreeMap<String, CheckedNodeId>,
}

impl Deref for Fixture {
    type Target = Value;

    fn deref(&self) -> &Self::Target {
        &self.value
    }
}

/// The key of the nominal unit `Example::Metre` the quantity tests name as
/// `metre`; its node comes from [`quantity_package`], not from [`node`].
static METRE: LazyLock<String> = LazyLock::new(|| nominal_fixture_members()[2].1.clone());

/// Stable structural fixture path for a named node, with the nominal unit's
/// declaration path retained from the shared fixture.
fn key(name: &str) -> String {
    match name {
        "metre" => METRE.clone(),
        "integer" => INTEGER_KEY.to_owned(),
        "boolean" => BOOLEAN_KEY.to_owned(),
        "int09" => "bounded/integer/0-9".to_owned(),
        "bools" => collection_key("sequence", "boolean"),
        "ints" => collection_key("sequence", "int09"),
        "plain_ints" => collection_key("sequence", "integer"),
        "seq" => collection_key("sequence", "metre"),
        "opt" => collection_key("option", "metre"),
        "bools03" => bounded_key("bools"),
        "ints03" => bounded_key("ints"),
        "plain_ints03" => bounded_key("plain_ints"),
        "seq03" => bounded_key("seq"),
        _ => format!("fixture/{name}"),
    }
}

/// Structural path of a self-typed composite fixture node.
fn collection_key(form: &str, element: &str) -> String {
    format!("composite/{form}/{element}")
}

/// Structural path of a `collection_bounds` fixture node.
fn bounded_key(over: &str) -> String {
    format!("bounded/collection/{over}/0-3")
}

fn node(
    name: &str,
    tag: &str,
    form: &str,
    semantic_type: &str,
    dependencies: &[&str],
    role: &str,
    body: Value,
) -> (String, Value) {
    let id = key(name);
    let mut dependencies = dependencies
        .iter()
        .map(|name| {
            serde_json::from_value::<CheckedNodeId>(node_id(&key(name)))
                .expect("dependency identity")
        })
        .collect::<Vec<_>>();
    dependencies.sort_unstable();
    let node = {
        let mut node = json!({
            "node_id": node_id(&id),
            "schema_version": "filament.checked-semantic-graph/v2",
            "node_tag": tag,
            "semantic_form": form,
            "semantic_type": node_id(&key(semantic_type)),
            "dependencies": dependencies,
            "occurrences": [{"role": role, "ordinal": 0}],
            "body": body,
        });
        crate::support::checked_package::carry_check_mode(&mut node);
        node
    };
    (id, node)
}

fn literal(ty: &str, value_kind: &str, value: &str) -> Value {
    json!({"term": "literal", "type": node_id(&key(ty)), "value_kind": value_kind, "value": value})
}

fn binding(name: &str, value: Value) -> Value {
    json!({"term": "binding", "name": name, "value": value})
}

fn empty() -> Value {
    json!({"term": "aggregate", "members": []})
}

/// The scalar `name`, self-typed.
fn scalar(name: &str, form: &str) -> (String, Value) {
    node(name, "scalar_type", form, name, &[], "type", empty())
}

/// A parameter named `name` typed at the node called `ty`. Its body's two
/// literals are annotated with `text` and `integer` (FR-322).
fn parameter(name: &str, ty: &str) -> (String, Value) {
    let body = json!({"term": "aggregate", "members": [
        binding("name", literal("text", "text", name)),
        binding("level", literal("integer", "integer", "0")),
    ]});
    node(name, "value", "parameter", ty, &[], "expression", body)
}

/// An integer `add` application named `name` over `arguments`, whose
/// `reference` targets (named here) are its dependencies.
fn add(name: &str, targets: &[&str], arguments: Vec<Value>) -> (String, Value) {
    application(name, "integer", targets, arguments)
}

/// An `add` application named `name` whose `result_type` and `semantic_type`
/// are the node called `result`.
fn application(
    name: &str,
    result: &str,
    targets: &[&str],
    arguments: Vec<Value>,
) -> (String, Value) {
    let body = json!({
        "term": "application",
        "operator": "binary",
        "operation": {"identity": "filament.op.integer.add", "laws": [], "mode": null,
            "member": null, "leaves": []},
        "result_type": node_id(&key(result)),
        "arguments": arguments,
    });
    let id = key(name);
    let (_, expression) = node(
        name,
        "expression",
        "binary",
        result,
        targets,
        "expression",
        body,
    );
    (id, expression)
}

fn reference(name: &str) -> Value {
    json!({"term": "reference", "target": node_id(&key(name))})
}

/// `x + 1`: an integer `add` over the reference to `x` and the literal 1.
fn add_one(name: &str, x: &str) -> (String, Value) {
    add(
        name,
        &[x],
        vec![reference(x), literal("integer", "integer", "1")],
    )
}

/// Assemble nodes and retain each builder name's structural identity. The map
/// is test-local metadata, never an extra member of the package wire.
fn finish(mut package: Value, mut nodes: Vec<(String, Value)>) -> Fixture {
    nodes.sort_by(|left, right| left.0.cmp(&right.0));
    let keys = nodes.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>();
    package["semantic_graph"]["nodes"] =
        Value::Array(nodes.into_iter().map(|(_, node)| node).collect());
    settle(&mut package);
    let ids = keys
        .into_iter()
        .zip(
            package["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes"),
        )
        .map(|(old, node)| {
            (
                old,
                serde_json::from_value(node["node_id"].clone()).expect("structural node id"),
            )
        })
        .collect();
    Fixture {
        value: package,
        ids,
    }
}

fn package(nodes: Vec<(String, Value)>) -> Fixture {
    finish(nominal_package(&[]), nodes)
}

fn admit(value: &Value) -> CheckedPackageV2 {
    match crate::read_and_account(
        &canonical(value),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(value),
    ) {
        CheckedPackageV2ReadResult::Admitted(package) => *package,
        other => panic!("expected V2 admission, got {other:?}"),
    }
}

fn assert_literal_dependency_refusal(value: &Fixture, name: &str) {
    let position = value["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .position(|node| node["node_id"] == node_id(&key(name)))
        .expect("literal node");
    match crate::read_and_account(
        &canonical(value),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(value),
    ) {
        CheckedPackageV2ReadResult::Refused(refusal) => {
            assert_eq!(
                refusal.code,
                CheckedPackageRefusalCode::InvalidSemanticGraph
            );
            assert_eq!(
                refusal.loci[0].path.as_ref().expect("pointer").as_str(),
                format!("/semantic_graph/nodes/{position}/dependencies")
            );
        }
        other => panic!("literal dependencies must refuse before lowering: {other:?}"),
    }
}

fn bounded_profile() -> CompleteLoweringProfileV2 {
    CompleteLoweringProfileV2 {
        reference: filament_contract_model::LoweringProfileRef {
            authority: "filament".into(),
            identity: "complete-v1".into(),
        },
        required_source_selections: Vec::new(),
        supported_tags: CheckedNodeTag::ALL.iter().copied().collect(),
        require_bounds: true,
    }
}

fn id_of(value: &Fixture, name: &str) -> CheckedNodeId {
    value.ids[&key(name)].clone()
}

/// `Int[0,9]`: an `integer_range` domain over `integer`.
fn int_0_9() -> (String, Value) {
    node(
        "int09",
        "bounded_domain",
        "integer_range",
        "integer",
        &["integer"],
        "type",
        bounds_body("0", "9"),
    )
}

fn bounded_x_plus_one() -> Fixture {
    let (x, x_node) = parameter("x", "int09");
    let (expression_key, expression) = add_one("x_plus_1", "x");
    package(vec![
        scalar("integer", "integer"),
        scalar("text", "text"),
        int_0_9(),
        (x, x_node),
        (expression_key, expression),
    ])
}

fn only_record(value: &Value, request: &CheckedNodeId) -> CompleteLoweringRecordV2 {
    let result = admit(value)
        .lower(
            std::slice::from_ref(request),
            &bounded_profile(),
            &filament_contract_model::exact_fixture::bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    result.records.into_iter().next().expect("one record")
}

#[trace("TC-050", "FR-038-AC-39")]
#[test]
fn tc_050_x_plus_one_over_a_bounded_parameter_lowers_under_require_bounds() {
    let value = bounded_x_plus_one();
    let expression = value["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["semantic_form"] == "binary")
        .expect("expression")["node_id"]
        .clone();
    let request: CheckedNodeId = serde_json::from_value(expression).expect("id");
    match only_record(&value, &request) {
        CompleteLoweringRecordV2::Lowered { node } => {
            assert_eq!(node.bounds, vec![id_of(&value, "int09")]);
        }
        other => panic!("expected lowered, got {other:?}"),
    }
}

#[trace("TC-050", "FR-038-AC-39")]
#[test]
fn tc_050_a_value_typed_at_an_unbounded_type_still_requires_a_bound() {
    let (y, y_node) = parameter("y", "integer");
    let value = package(vec![
        scalar("integer", "integer"),
        scalar("text", "text"),
        (y, y_node),
    ]);
    assert_eq!(
        only_record(&value, &id_of(&value, "y")),
        CompleteLoweringRecordV2::RequiresBound {
            node_id: id_of(&value, "y"),
            unbounded_type: id_of(&value, "integer"),
        }
    );
}

#[trace("TC-050", "FR-038-AC-39")]
#[test]
fn tc_050_a_literal_type_annotation_is_in_the_closure_but_never_refuses() {
    // `x` is typed at `Int[0,9]`; `text` and (through the domain) `integer`
    // are reached as annotations. `text` is unbounded and only an annotation.
    let value = bounded_x_plus_one();
    match only_record(&value, &id_of(&value, "x")) {
        CompleteLoweringRecordV2::Lowered { node } => {
            assert!(node.dependencies.contains(&id_of(&value, "text")));
        }
        other => panic!("expected lowered, got {other:?}"),
    }
    // The same annotation alone, with no bounding domain anywhere.
    let (z, z_node) = parameter("z", "rational");
    let bare = package(vec![
        scalar("integer", "integer"),
        scalar("text", "text"),
        scalar("rational", "rational"),
        (z, z_node),
    ]);
    // `z` is typed at unbounded `rational`: refused for that. The `text` and
    // `integer` annotations are also reachable but must never decide the
    // bound result; this catches an always-true `typed` check.
    assert_eq!(
        only_record(&bare, &id_of(&bare, "z")),
        CompleteLoweringRecordV2::RequiresBound {
            node_id: id_of(&bare, "z"),
            unbounded_type: id_of(&bare, "rational"),
        }
    );
}

#[trace("TC-050", "FR-038-AC-472")]
#[test]
fn tc_050_literal_dependency_only_bound_control_is_refused_before_lowering() {
    // A literal cannot carry a dependency-only Rational position under FR-322.
    // Exercise strict admission explicitly rather than claim unreachable lowering coverage.
    let (v, v_node) = node(
        "v",
        "value",
        "literal",
        "int09",
        &["rational"],
        "anchor",
        literal("integer", "integer", "1"),
    );
    let value = package(vec![
        scalar("integer", "integer"),
        scalar("text", "text"),
        scalar("rational", "rational"),
        int_0_9(),
        (v, v_node),
    ]);
    assert_literal_dependency_refusal(&value, "v");
}

/// A composite type node named `name`, self-typed, naming each of `over` as
/// an element or field type. Record fields are distinct closed body bindings
/// so different records do not collapse onto one structural key.
fn composite(name: &str, form: &str, over: &[&str]) -> (String, Value) {
    // A node of a derived shape holds the closed body of its form: one
    // `reference` to its element (FR-038-AC-134).
    let body = if matches!(
        form,
        "option" | "reference" | "set" | "bag" | "sequence" | "ordered_set"
    ) {
        over_body(&key(over[0]))
    } else if form == "record" {
        json!({"term": "aggregate", "members": over.iter().enumerate().map(|(index, name)| {
            binding(&format!("field{index}"), reference(name))
        }).collect::<Vec<_>>()})
    } else if form == "alias" {
        over_body(&key(over[0]))
    } else {
        empty()
    };
    node(name, "composite_type", form, name, over, "type", body)
}

/// `K<E>[0, 3]` over the composite `seq`: a `collection_bounds` domain whose
/// min and max literals are annotated with the unbounded `integer` type.
fn bounded_collection(name: &str, seq: &str) -> (String, Value) {
    let body = bounds_body("0", "3");
    node(
        name,
        "bounded_domain",
        "collection_bounds",
        seq,
        &[seq],
        "type",
        body,
    )
}

fn in_recursion_group((id, mut node): (String, Value)) -> (String, Value) {
    node["recursion_group"] = json!("g");
    (id, node)
}

#[trace("TC-050", "FR-038-AC-40")]
#[test]
fn tc_050_a_bound_over_the_shared_integer_does_not_cover_an_unbounded_field() {
    // `{n: Integer, k: Int[0,9]}`: `int09` is a domain over the same `integer`
    // node the field `n` names, and must not bound it.
    let value = package(vec![
        scalar("integer", "integer"),
        scalar("text", "text"),
        int_0_9(),
        composite("mixed", "record", &["integer", "int09"]),
    ]);
    assert_eq!(
        only_record(&value, &id_of(&value, "mixed")),
        CompleteLoweringRecordV2::RequiresBound {
            node_id: id_of(&value, "mixed"),
            unbounded_type: id_of(&value, "integer"),
        }
    );
}

#[trace("TC-050", "FR-038-AC-40")]
#[test]
fn tc_050_bounded_collections_and_ranged_fields_lower() {
    // `{xs: Sequence<Boolean>[0,3], ys: Sequence<Int[0,9]>[0,3], k: Int[0,9]}`:
    // every position is bounded, and the domains' own `integer` literals are
    // annotations, not positions.
    let value = package(vec![
        scalar("integer", "integer"),
        scalar("text", "text"),
        scalar("boolean", "boolean"),
        int_0_9(),
        composite("bools", "sequence", &["boolean"]),
        bounded_collection("bools03", "bools"),
        composite("ints", "sequence", &["int09"]),
        bounded_collection("ints03", "ints"),
        composite("box", "record", &["bools03", "ints03", "int09"]),
    ]);
    match only_record(&value, &id_of(&value, "box")) {
        CompleteLoweringRecordV2::Lowered { node } => {
            assert_eq!(
                node.bounds,
                vec![
                    id_of(&value, "int09"),
                    id_of(&value, "bools03"),
                    id_of(&value, "ints03")
                ]
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
            );
        }
        other => panic!("expected lowered, got {other:?}"),
    }
}

#[trace("TC-050", "FR-038-AC-40")]
#[test]
fn tc_050_a_collection_of_unranged_integers_requires_a_bound() {
    // `Sequence<Integer>[0,3]` beside `Int[0,9]`: the count is bounded, the
    // element is not.
    let value = package(vec![
        scalar("integer", "integer"),
        scalar("text", "text"),
        int_0_9(),
        composite("plain_ints", "sequence", &["integer"]),
        bounded_collection("plain_ints03", "plain_ints"),
        composite("holder", "record", &["plain_ints03", "int09"]),
    ]);
    assert_eq!(
        only_record(&value, &id_of(&value, "holder")),
        CompleteLoweringRecordV2::RequiresBound {
            node_id: id_of(&value, "holder"),
            unbounded_type: id_of(&value, "integer"),
        }
    );
}

#[trace("TC-050", "FR-038-AC-41")]
#[test]
fn tc_050_a_recursive_record_requires_a_bound() {
    // `{kids: Sequence<Tree>[0,3], k: Int[0,9]}` where `Tree` is the record:
    // the cycle shares one `recursion_group`, and depth has no domain. The
    // sequence and its bounds sit in the same recursion group.
    let value = package(vec![
        scalar("integer", "integer"),
        scalar("text", "text"),
        int_0_9(),
        // The record names its fields in its body, so the cycle is one of FSL
        // FR-092's names graph and not only of `dependencies`.
        in_recursion_group(node(
            "tree",
            "composite_type",
            "record",
            "tree",
            &["kids03", "int09"],
            "type",
            json!({"term": "aggregate", "members": [
                binding("kids", reference("kids03")),
                binding("k", reference("int09")),
            ]}),
        )),
        in_recursion_group(composite("kids", "sequence", &["tree"])),
        in_recursion_group(bounded_collection("kids03", "kids")),
    ]);
    let least = std::cmp::min(id_of(&value, "tree"), id_of(&value, "kids"));
    assert_eq!(
        only_record(&value, &id_of(&value, "tree")),
        CompleteLoweringRecordV2::RequiresBound {
            node_id: id_of(&value, "tree"),
            unbounded_type: least,
        }
    );
}

#[trace("TC-050", "FR-038-AC-40")]
#[test]
fn tc_050_a_bound_over_one_parameter_does_not_cover_another_of_the_same_type() {
    // `(x + 1) + n` over `x: Int[0,9]` and `n: Integer`: the range over
    // `integer` bounds `x`, not `n`.
    let (x, x_node) = parameter("x", "int09");
    let (n, n_node) = parameter("n", "integer");
    let (inner, inner_node) = add_one("x_plus_1", "x");
    let (outer, outer_node) = add(
        "outer",
        &[],
        vec![
            json!({"term": "reference", "target": node_id(&inner)}),
            reference("n"),
        ],
    );
    // The outer application depends on the inner one's structural identity.
    let mut outer_node = outer_node;
    let mut targets = [inner.clone(), key("n")];
    targets.sort_unstable();
    outer_node["dependencies"] = json!(targets.map(|key| node_id(&key)));
    let value = package(vec![
        scalar("integer", "integer"),
        scalar("text", "text"),
        int_0_9(),
        (x, x_node),
        (n, n_node),
        (inner, inner_node),
        (outer.clone(), outer_node),
    ]);
    let request = value.ids[&outer].clone();
    assert_eq!(
        only_record(&value, &request),
        CompleteLoweringRecordV2::RequiresBound {
            node_id: request,
            unbounded_type: id_of(&value, "integer"),
        }
    );
}

/// A package, built from this crate's own vocabulary in FSL's shapes, holding
/// the nominal dimension and unit `metre`, the compound unit `cu` over it, the
/// scalars the bodies annotate, `int09`, and every node of the quantity
/// cases below. Each request's closure is its own, so one package serves all.
fn quantity_package() -> Fixture {
    let members = nominal_fixture_members();
    let package = nominal_package(&[members[3].clone(), members[2].clone()]);
    let compound = json!({"term": "aggregate", "members": [
        {"term": "aggregate", "members": [
            binding("unit", reference("metre")),
            binding("exponent", literal("integer", "integer", "2")),
        ]},
    ]});
    let (x, x_node) = parameter("x", "int09");
    let mut nodes = vec![
        scalar("integer", "integer"),
        scalar("text", "text"),
        scalar("boolean", "boolean"),
        int_0_9(),
        node(
            "cu",
            "scalar_type",
            "compound_unit",
            "cu",
            &["metre"],
            "type",
            compound,
        ),
        // A position typed directly at a unit and at a compound unit.
        composite("unit_field", "record", &["metre"]),
        composite("cu_field", "record", &["cu"]),
        // A collection, an option and an alias of a quantity.
        composite("seq", "sequence", &["metre"]),
        bounded_collection("seq03", "seq"),
        composite("opt", "option", &["metre"]),
        composite("alias", "alias", &["metre"]),
        parameter("p_unit", "metre"),
        parameter("p_cu", "cu"),
        // Domains over a unit, a domain, and a compound unit.
        quantity_domain("dom", "metre"),
        quantity_domain("dom2", "dom"),
        quantity_domain("cdom", "cu"),
        composite("dom_field", "record", &["dom"]),
        composite("dom2_field", "record", &["dom2"]),
        composite("cdom_field", "record", &["cdom"]),
        // Two quantity positions in one closure.
        composite("both", "record", &["metre", "cu"]),
        // A valid Boolean literal, without wire dependencies.
        node(
            "lit",
            "value",
            "literal",
            "boolean",
            &[],
            "anchor",
            literal("boolean", "boolean", "true"),
        ),
        composite("annotated", "record", &["boolean", "lit"]),
        // A domain chain that loops, and a field typed at it.
        in_recursion_group(quantity_domain("loop_a", "loop_b")),
        in_recursion_group(quantity_domain("loop_b", "loop_a")),
        composite("loop_field", "record", &["loop_a"]),
        (x, x_node),
    ];
    // An application whose `result_type` is a quantity, over a parameter
    // typed at a bounded type.
    nodes.push(application(
        "q_app",
        "metre",
        &["x"],
        vec![reference("x"), literal("integer", "integer", "1")],
    ));
    nodes.extend(
        package["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .map(|node| {
                let id = &node["node_id"];
                let label = if id["path"] == json!(["Example", "Metre"]) {
                    METRE.clone()
                } else {
                    format!(
                        "nominal/{}",
                        id["path"]
                            .as_array()
                            .expect("nominal path")
                            .iter()
                            .map(|part| part.as_str().expect("path segment"))
                            .collect::<Vec<_>>()
                            .join("/")
                    )
                };
                (label, node.clone())
            }),
    );
    finish(package, nodes)
}

fn quantity_power_package(parameter_exponent: bool) -> Fixture {
    let mut fixture = quantity_package();
    let exponent = if parameter_exponent {
        "power_parameter"
    } else {
        "power_literal"
    };
    let nodes = fixture.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    for (_, node) in [
        node(
            "power_base",
            "value",
            "literal",
            "metre",
            &[],
            "expression",
            literal("metre", "quantity", "2"),
        ),
        node(
            "power_literal",
            "value",
            "literal",
            "integer",
            &[],
            "expression",
            literal("integer", "integer", "2"),
        ),
        parameter("power_parameter", "integer"),
        composite("integer_field", "record", &["integer"]),
    ] {
        nodes.push(node);
    }
    let body = json!({
        "term": "application",
        "operator": "binary",
        "operation": {"identity": "filament.op.quantity.pow", "laws": [], "mode": null,
            "member": null, "leaves": []},
        "result_type": node_id(&key("cu")),
        "arguments": [reference("power_base"), reference(exponent)],
    });
    let (_, power) = node(
        "square",
        "expression",
        "binary",
        "cu",
        &["power_base", exponent],
        "expression",
        body,
    );
    nodes.push(power);
    settle(&mut fixture.value);
    let power = fixture.value["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.quantity.pow")
        .expect("quantity power");
    fixture.ids.insert(
        key("square"),
        serde_json::from_value(power["node_id"].clone()).expect("power key"),
    );
    fixture.ids.insert(
        key("integer_field"),
        serde_json::from_value(node_id(&key("integer_field"))).expect("integer field key"),
    );
    fixture
}

#[trace("TC-048", "FR-038-AC-471")]
#[test]
fn canonical_referenced_integer_exponent_lowers_and_parameters_still_require_bounds() {
    let literal = quantity_power_package(false);
    let admitted = admit(&literal);
    let square = id_of(&literal, "square");
    let exponent = serde_json::from_value::<CheckedNodeId>(node_id(&key("power_literal")))
        .expect("literal key");
    let integer = id_of(&literal, "integer");
    let compound = id_of(&literal, "cu");
    let Some(CheckedTerm::Literal {
        type_id,
        value_kind: LiteralKind::Integer,
        value,
    }) = admitted.term(&exponent)
    else {
        panic!("checked exponent is the original Integer literal");
    };
    assert_eq!(type_id, &integer);
    assert_eq!(value.as_str(), Some("2"));
    let Some(CheckedTerm::Application { result_type, .. }) = admitted.term(&square) else {
        panic!("checked square application");
    };
    assert_eq!(result_type, &compound);
    match admitted
        .lower(
            std::slice::from_ref(&square),
            &bounded_profile(),
            &filament_contract_model::exact_fixture::bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering")
        .records
        .remove(0)
    {
        CompleteLoweringRecordV2::Lowered { node } => {
            assert_eq!(node.node.node_id, square);
            assert_eq!(node.semantic_type, compound);
            assert!(node.dependencies.contains(&exponent));
            assert!(node.dependencies.contains(&integer));
        }
        other => panic!("canonical literal exponent should lower: {other:?}"),
    }

    let parameter = quantity_power_package(true);
    assert_eq!(
        record_with(&parameter, "square", true),
        requires_bound_at(&parameter, "square", "integer"),
    );
    assert_eq!(
        record_with(&literal, "integer_field", true),
        requires_bound_at(&literal, "integer_field", "integer"),
    );
    for (request, unit) in [("unit_field", "metre"), ("cu_field", "cu")] {
        assert_eq!(
            record_with(&literal, request, true),
            requires_bound_at(&literal, request, unit),
        );
    }
}

/// A `rational_range` domain named `name` over the type called `base`.
fn quantity_domain(name: &str, base: &str) -> (String, Value) {
    node(
        name,
        "bounded_domain",
        "rational_range",
        base,
        &[base],
        "type",
        empty(),
    )
}

fn record_with(value: &Fixture, name: &str, require_bounds: bool) -> CompleteLoweringRecordV2 {
    let profile = CompleteLoweringProfileV2 {
        reference: filament_contract_model::LoweringProfileRef {
            authority: "filament".into(),
            identity: "complete-v1".into(),
        },
        require_bounds,
        ..bounded_profile()
    };
    let result = admit(value)
        .lower(
            &[id_of(value, name)],
            &profile,
            &filament_contract_model::exact_fixture::bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    result.records.into_iter().next().expect("one record")
}

fn requires_bound_at(value: &Fixture, request: &str, unbounded: &str) -> CompleteLoweringRecordV2 {
    CompleteLoweringRecordV2::RequiresBound {
        node_id: id_of(value, request),
        unbounded_type: id_of(value, unbounded),
    }
}

#[trace("TC-050", "FR-038-AC-73")]
#[test]
fn tc_050_a_position_typed_at_a_quantity_requires_a_bound_naming_the_unit() {
    let value = quantity_package();
    // Each request is raised at the `unit` or `compound_unit` node, never at
    // the composite, the parameter or a `bounded_domain` between them.
    let cases = [
        ("unit_field", "metre"),
        ("cu_field", "cu"),
        ("seq03", "metre"),
        ("opt", "metre"),
        ("alias", "metre"),
        ("p_unit", "metre"),
        ("p_cu", "cu"),
        ("dom_field", "metre"),
        ("dom2_field", "metre"),
        ("cdom_field", "cu"),
    ];
    for (request, unit) in cases {
        assert_eq!(
            record_with(&value, request, true),
            requires_bound_at(&value, request, unit),
            "{request}"
        );
    }
}

#[trace("TC-050", "FR-038-AC-73")]
#[test]
fn tc_050_the_least_quantity_among_positions_is_named() {
    let value = quantity_package();
    let least = std::cmp::min(id_of(&value, "metre"), id_of(&value, "cu"));
    assert_eq!(
        record_with(&value, "both", true),
        CompleteLoweringRecordV2::RequiresBound {
            node_id: id_of(&value, "both"),
            unbounded_type: least,
        }
    );
}

#[trace("TC-050", "FR-038-AC-73", "FR-038-AC-472")]
#[test]
fn tc_050_a_unit_is_not_a_quantity_position_merely_by_being_reached() {
    let value = quantity_package();
    // A requested unit and compound unit lower, the compound unit with its
    // unit in `dependencies`.
    for request in ["metre", "cu"] {
        assert!(
            matches!(
                record_with(&value, request, true),
                CompleteLoweringRecordV2::Lowered { .. }
            ),
            "{request}"
        );
    }
    match record_with(&value, "cu", true) {
        CompleteLoweringRecordV2::Lowered { node } => {
            assert!(node.dependencies.contains(&id_of(&value, "metre")));
        }
        other => panic!("expected lowered, got {other:?}"),
    }
    // A Boolean literal cannot reach a unit through wire dependencies. The
    // compound-unit control above covers a reachable non-position dependency;
    // the former literal-only shape belongs to strict admission instead.
    let mut invalid = quantity_package();
    let literal = invalid.value["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .iter_mut()
        .find(|node| node["node_id"] == node_id(&key("lit")))
        .expect("literal");
    literal["dependencies"] = json!([node_id(&key("metre"))]);
    assert_literal_dependency_refusal(&invalid, "lit");
    // An application's `result_type` is not a position.
    let application: CheckedNodeId = serde_json::from_value(
        value["semantic_graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["semantic_form"] == "binary")
            .expect("application")["node_id"]
            .clone(),
    )
    .expect("application id");
    let result = admit(&value)
        .lower(
            &[application],
            &bounded_profile(),
            &filament_contract_model::exact_fixture::bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
        .expect("unbounded test lowering");
    match &result.records[0] {
        CompleteLoweringRecordV2::Lowered { node } => {
            assert!(node.dependencies.contains(&id_of(&value, "metre")));
        }
        other => panic!("expected lowered, got {other:?}"),
    }
}

#[trace("TC-050", "FR-038-AC-73")]
#[test]
fn tc_050_a_cyclic_domain_chain_ends_without_a_quantity() {
    let value = quantity_package();
    assert!(matches!(
        record_with(&value, "loop_field", true),
        CompleteLoweringRecordV2::Lowered { .. }
    ));
}

#[trace("TC-050", "FR-038-AC-73")]
#[test]
fn tc_050_without_require_bounds_every_quantity_position_lowers() {
    let value = quantity_package();
    for request in [
        "unit_field",
        "cu_field",
        "seq03",
        "opt",
        "alias",
        "p_unit",
        "p_cu",
        "dom_field",
        "dom2_field",
        "cdom_field",
        "both",
    ] {
        assert!(
            matches!(
                record_with(&value, request, false),
                CompleteLoweringRecordV2::Lowered { .. }
            ),
            "{request}"
        );
    }
}
