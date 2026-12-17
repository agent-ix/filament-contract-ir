// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The `expression`/`clock_predicate` node over FSpec's published timed model:
//! its closed shape, its reference targets, its canonical order and the claim
//! slots that admit it. Expected values are derived by hand from FSpec FR-475,
//! FR-322 "Clock-reading predicate expression" and the TC-1767 CP vectors.

use super::timed_model::encode_package;
use super::*;
use filament_contract_model::CheckedPackageRefusal;

/// Positions of the published nodes these cases name.
const FLAG: usize = 0;
const TRUE_LITERAL: usize = 3;
const TRUE_READ: usize = 4;
const TEXT: usize = 23;
const RATIONAL: usize = 35;
const UNIT: usize = 43;
/// The published `clock_reset`, `clock_guard`, `time_invariant` and `when`
/// `urgency` nodes; each reads the Boolean expression at `TRUE_READ`.
const RESET: usize = 46;
const GUARD: usize = 47;
const INVARIANT: usize = 48;
const URGENCY: usize = 49;
/// The published place constraint `<= 3/1`.
const AT_MOST: usize = 51;
const ROOT: usize = 52;
const ORDER: usize = 53;
const SUBJECT: usize = 59;

fn id_at(wire: &Value, position: usize) -> Value {
    wire["semantic_graph"]["nodes"][position]["node_id"].clone()
}
fn local_id(wire: &Value, path: &[&str]) -> Value {
    json!({"package": id_at(wire, FLAG)["package"], "path": path, "ordinal": 0})
}
fn reference(target: &Value) -> Value {
    json!({"term": "reference", "target": target})
}
fn binding(name: &str, value: Value) -> Value {
    json!({"term": "binding", "name": name, "value": value})
}
fn aggregate(members: Vec<Value>) -> Value {
    json!({"term": "aggregate", "members": members})
}
fn part(predicate: &Value, constraints: &[&Value]) -> Value {
    let mut members = vec![binding("predicate", reference(predicate))];
    members.extend(constraints.iter().map(|target| reference(target)));
    aggregate(members)
}
fn predicate_body(parts: Vec<Value>) -> Value {
    aggregate(vec![binding("parts", aggregate(parts))])
}
fn targets_of(term: &Value, found: &mut Vec<Value>) {
    match term {
        Value::Object(map) if map.get("term") == Some(&json!("reference")) => {
            found.push(map["target"].clone());
        }
        Value::Object(map) => map.values().for_each(|inner| targets_of(inner, found)),
        Value::Array(items) => items.iter().for_each(|inner| targets_of(inner, found)),
        _ => {}
    }
}

/// The published timed model plus a second constraint, `>= 3/1` on the same
/// place, listed after the published one in the root's `constraints`. Its
/// node id sorts before the published constraint's, so node-id order and the
/// within-part constraint order disagree.
struct Base {
    wire: Value,
    flag: Value,
    read: Value,
    literal: Value,
    at_most: Value,
    at_least: Value,
}

fn base() -> Base {
    let mut wire = read_json(&fixtures_dir().join("positive-timed-model-nodes.json"))
        .expect("published timed model");
    let at_least = local_id(&wire, &["timed_model", "clock_constraint", "aa-at-least"]);
    let mut node = wire["semantic_graph"]["nodes"][AT_MOST].clone();
    node["node_id"] = at_least.clone();
    node["semantic_type"] = at_least.clone();
    assert_eq!(node["body"]["members"][4]["value"]["value"], "le");
    node["body"]["members"][4]["value"]["value"] = json!("ge");
    wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(node);
    let wire_constraint = id_at(&wire, AT_MOST);
    let root = &mut wire["semantic_graph"]["nodes"][ROOT];
    assert_eq!(root["body"]["members"][8]["name"], "constraints");
    root["body"]["members"][8]["value"]["members"]
        .as_array_mut()
        .expect("constraints")
        .push(reference(&at_least));
    // Node-id order: this constraint precedes the published one.
    let published = wire_constraint.clone();
    let dependencies = root["dependencies"]
        .as_array_mut()
        .expect("root dependencies");
    let before = dependencies
        .iter()
        .position(|id| *id == published)
        .expect("published constraint dependency");
    dependencies.insert(before, at_least.clone());
    Base {
        flag: id_at(&wire, FLAG),
        read: id_at(&wire, TRUE_READ),
        literal: id_at(&wire, TRUE_LITERAL),
        at_most: id_at(&wire, AT_MOST),
        at_least,
        wire,
    }
}

/// Appends an `expression` node and returns its position. `dependencies` are
/// the body's unique targets, in node-id order.
fn push_expression(wire: &mut Value, id: &Value, form: &str, ty: &Value, body: Value) -> usize {
    let mut dependencies = Vec::new();
    targets_of(&body, &mut dependencies);
    dependencies.sort_by_key(|id| id["path"].to_string());
    dependencies.dedup();
    let nodes = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    nodes.push(json!({
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_id": id, "semantic_type": ty,
        "node_tag": "expression", "semantic_form": form,
        "dependencies": dependencies,
        "occurrences": [{"role": "expression", "ordinal": 0}],
        "body": body,
    }));
    nodes.len() - 1
}

fn seal(wire: &mut Value) {
    fixture_support::rebuild_source_map(wire);
    fixture_support::refresh_identity(wire);
}

/// `base()` plus one clock predicate of `parts`; its position.
fn with_parts(parts: impl Fn(&Base) -> Vec<Value>) -> (Value, usize) {
    let base = base();
    let body = predicate_body(parts(&base));
    let mut wire = base.wire;
    let id = local_id(&wire, &["expression", "clock_predicate", "parts"]);
    let at = push_expression(&mut wire, &id, "clock_predicate", &base.flag, body);
    seal(&mut wire);
    (wire, at)
}

fn one_part(base: &Base) -> Vec<Value> {
    vec![part(&base.read, &[&base.at_most, &base.at_least])]
}

fn admitted(wire: &Value) -> Box<CheckedPackageV2> {
    match read_package(wire).expect("published selection evidence") {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("expected admission: {other:?}"),
    }
}

#[track_caller]
fn refuses(wire: &Value, code: Code, cause: Option<Cause>, path: &str) {
    let refusal: CheckedPackageRefusal = match read_package(wire).expect("selection evidence") {
        CheckedPackageV2ReadResult::Refused(refusal) => refusal,
        other => panic!("expected {code:?} at {path}: {other:?}"),
    };
    assert_eq!(
        (
            refusal.code,
            refusal.cause,
            refusal.loci[0].path.as_ref().map(|path| path.to_string())
        ),
        (code, cause, Some(path.to_owned()))
    );
}

fn node_path(at: usize, tail: &str) -> String {
    format!("/semantic_graph/nodes/{at}{tail}")
}
fn part_path(at: usize, tail: &str) -> String {
    node_path(at, &format!("/body/members/0/value/members{tail}"))
}

#[trace("TC-048", "FR-038-AC-648", "FR-038-AC-651")]
#[test]
fn clock_predicate_of_one_and_two_parts_is_admitted_and_read_back() {
    let (one, at) = with_parts(one_part);
    // By node id: the literal (`Example`) before the read (`expression`), and
    // between two parts of one predicate the `aa-at-least` constraint first.
    let (two, _) = with_parts(|base| {
        vec![
            part(&base.literal, &[&base.at_most]),
            part(&base.read, &[&base.at_least]),
            part(&base.read, &[&base.at_most]),
        ]
    });
    for wire in [one, two] {
        let package = admitted(&wire);
        let node = &package.resolved_graph().nodes[at];
        assert_eq!(&*node.semantic_form, "clock_predicate");
        let written: Value =
            serde_json::from_slice(&encode_package(&package)).expect("written package");
        let reread = admitted(&written);
        assert_eq!(reread.resolved_graph().nodes[at].body, node.body);
    }
}

#[trace("TC-048", "FR-038-AC-648")]
#[test]
fn clock_predicate_closed_shape_refuses_at_the_body() {
    let (published, at) = with_parts(one_part);
    let part_of = published["semantic_graph"]["nodes"][at]["body"]["members"][0]["value"]
        ["members"][0]
        .clone();
    let predicate = part_of["members"][0].clone();
    let constraint = part_of["members"][1].clone();
    let parts = |parts: Vec<Value>| predicate_body(parts);
    let cases = [
        ("empty parts", parts(vec![])),
        ("empty part", parts(vec![aggregate(vec![])])),
        (
            "missing predicate binding",
            parts(vec![aggregate(vec![
                constraint.clone(),
                constraint.clone(),
            ])]),
        ),
        (
            "duplicate predicate binding",
            parts(vec![aggregate(vec![
                predicate.clone(),
                predicate.clone(),
                constraint.clone(),
            ])]),
        ),
        (
            "bare predicate term",
            parts(vec![aggregate(vec![
                predicate["value"].clone(),
                constraint.clone(),
            ])]),
        ),
        (
            "nested predicate term",
            parts(vec![aggregate(vec![
                binding("predicate", aggregate(vec![predicate["value"].clone()])),
                constraint.clone(),
            ])]),
        ),
        (
            "no constraint",
            parts(vec![aggregate(vec![predicate.clone()])]),
        ),
        (
            "nested constraints",
            parts(vec![aggregate(vec![
                predicate.clone(),
                aggregate(vec![constraint.clone()]),
            ])]),
        ),
        (
            "extra field",
            aggregate(vec![
                binding("parts", aggregate(vec![part_of.clone()])),
                binding("extra", aggregate(vec![])),
            ]),
        ),
    ];
    for (name, body) in cases {
        let mut wire = published.clone();
        wire["semantic_graph"]["nodes"][at]["body"] = body;
        fixture_support::refresh_identity(&mut wire);
        println!("{name}");
        refuses(&wire, Code::MalformedWire, None, &node_path(at, "/body"));
    }

    let mut declared = published.clone();
    declared["semantic_graph"]["nodes"][at]["declaration"] =
        json!({"qualified_name": ["Example", "Due"]});
    // A declaration without an owner is refused by the owner rule first.
    declared["semantic_graph"]["nodes"][at]["owner"] =
        json!({"authority": "agent-ix", "identity": "example", "kind": "source"});
    fixture_support::refresh_identity(&mut declared);
    refuses(
        &declared,
        Code::MalformedWire,
        None,
        &node_path(at, "/declaration"),
    );
}

#[trace("TC-048", "FR-038-AC-651")]
#[test]
fn a_constraint_no_clock_predicate_part_names_still_refuses_as_unnamed() {
    let (wire, _) = with_parts(|base| vec![part(&base.read, &[&base.at_most])]);
    refuses(
        &wire,
        Code::InvalidPackage,
        Some(Cause::TimedNodeReference),
        &node_path(ROOT, "/body/members/8/value/members/1/target"),
    );
}

#[trace("TC-048", "FR-038-AC-649")]
#[test]
fn clock_predicate_targets_refuse_at_the_reference() {
    let cause = Some(Cause::TimedNodeReference);
    let target_of = |at: usize, member: usize| {
        let tail = if member == 0 {
            "/value/target"
        } else {
            "/target"
        };
        part_path(at, &format!("/0/members/{member}{tail}"))
    };

    // The predicate names the clock predicate itself, then another one.
    let own = |base: &Base| local_id(&base.wire, &["expression", "clock_predicate", "parts"]);
    let (wire, at) = with_parts(|base| vec![part(&own(base), &[&base.at_most])]);
    refuses(&wire, Code::InvalidPackage, cause, &target_of(at, 0));
    let (mut wire, first) = with_parts(one_part);
    let base_nodes = base();
    let second_id = local_id(&wire, &["expression", "clock_predicate", "second"]);
    let first_id = id_at(&wire, first);
    let second = push_expression(
        &mut wire,
        &second_id,
        "clock_predicate",
        &base_nodes.flag,
        predicate_body(vec![part(&first_id, &[&base_nodes.at_most])]),
    );
    seal(&mut wire);
    refuses(&wire, Code::InvalidPackage, cause, &target_of(second, 0));

    // A predicate that is not a Boolean expression or literal.
    let (wire, at) = with_parts(|base| vec![part(&base.flag, &[&base.at_most])]);
    refuses(&wire, Code::InvalidPackage, cause, &target_of(at, 0));

    // A bare reference to a Boolean expression instead of a constraint.
    let (wire, at) = with_parts(|base| vec![part(&base.read, &[&base.at_most, &base.read])]);
    refuses(&wire, Code::InvalidPackage, cause, &target_of(at, 2));

    // A semantic type that is not Boolean.
    let (mut wire, at) = with_parts(one_part);
    wire["semantic_graph"]["nodes"][at]["semantic_type"] = id_at(&wire, TEXT);
    fixture_support::refresh_identity(&mut wire);
    refuses(
        &wire,
        Code::InvalidPackage,
        cause,
        &node_path(at, "/semantic_type"),
    );

    // Dependencies that omit a target.
    let (mut wire, at) = with_parts(one_part);
    wire["semantic_graph"]["nodes"][at]["dependencies"]
        .as_array_mut()
        .expect("dependencies")
        .remove(0);
    fixture_support::refresh_identity(&mut wire);
    refuses(
        &wire,
        Code::InvalidSemanticGraph,
        None,
        &node_path(at, "/dependencies"),
    );
}

#[trace("TC-048", "FR-038-AC-650")]
#[test]
fn clock_predicate_order_is_structural() {
    // `le` ranks before `ge`.
    let (wire, at) = with_parts(|base| vec![part(&base.read, &[&base.at_least, &base.at_most])]);
    refuses(
        &wire,
        Code::InvalidSemanticGraph,
        None,
        &part_path(at, "/0/members/2"),
    );
    let (wire, at) = with_parts(|base| vec![part(&base.read, &[&base.at_most, &base.at_most])]);
    refuses(
        &wire,
        Code::InvalidSemanticGraph,
        None,
        &part_path(at, "/0/members/2"),
    );
    let reversed: [fn(&Base) -> Vec<Value>; 3] = [
        |base| {
            vec![
                part(&base.read, &[&base.at_most]),
                part(&base.literal, &[&base.at_most]),
            ]
        },
        |base| {
            vec![
                part(&base.read, &[&base.at_most]),
                part(&base.read, &[&base.at_least]),
            ]
        },
        |base| {
            vec![
                part(&base.read, &[&base.at_most]),
                part(&base.read, &[&base.at_most]),
            ]
        },
    ];
    for parts in reversed {
        let (wire, at) = with_parts(parts);
        refuses(
            &wire,
            Code::InvalidSemanticGraph,
            None,
            &part_path(at, "/1"),
        );
    }
}

/// `base()` plus `x and x` under the node id `b-and` and `x or x` under
/// `a-or`, and a clock predicate whose two parts name them in the given order
/// under the same two constraints.
fn application_parts(or_first: bool) -> (Value, usize) {
    let base = base();
    let mut wire = base.wire.clone();
    let mut applications = Vec::new();
    for (word, name) in [("or", "a-or"), ("and", "b-and")] {
        let id = local_id(&wire, &["expression", "binary", name]);
        let body = json!({"term": "application", "operator": "binary",
            "operation": {"identity": format!("filament.op.boolean.{word}"), "laws": [],
                "mode": null, "member": null, "leaves": []},
            "result_type": base.flag,
            "arguments": [reference(&base.literal), reference(&base.literal)]});
        push_expression(&mut wire, &id, "binary", &base.flag, body);
        applications.push(id);
    }
    if !or_first {
        applications.reverse();
    }
    let parts = applications
        .iter()
        .map(|predicate| part(predicate, &[&base.at_most, &base.at_least]))
        .collect();
    let id = local_id(&wire, &["expression", "clock_predicate", "parts"]);
    let at = push_expression(
        &mut wire,
        &id,
        "clock_predicate",
        &base.flag,
        predicate_body(parts),
    );
    seal(&mut wire);
    (wire, at)
}

#[trace("TC-048", "FR-038-AC-650")]
#[test]
fn clock_predicate_parts_order_by_predicate_node_id_not_by_term() {
    let (wire, _) = application_parts(true);
    admitted(&wire);
    let (wire, at) = application_parts(false);
    refuses(
        &wire,
        Code::InvalidSemanticGraph,
        None,
        &part_path(at, "/1"),
    );
}

#[trace("TC-048", "FR-038-AC-652")]
#[test]
fn a_clock_predicate_is_not_a_clock_clause_predicate() {
    // As published, each of the four slots holds a discrete Boolean expression.
    let (published, at) = with_parts(one_part);
    admitted(&published);
    let predicate = id_at(&published, at);
    let read = id_at(&published, TRUE_READ);
    for (node, slot, locus) in [
        (
            RESET,
            "/body/members/6/value",
            "/body/members/6/value/target",
        ),
        (
            GUARD,
            "/body/members/1/value/members/0/members/0/value",
            "/body/members/1/value/members/0/members/0/value/target",
        ),
        (
            INVARIANT,
            "/body/members/0/value",
            "/body/members/0/value/target",
        ),
        (URGENCY, "/body/members/1/value", "/body/members/1/value"),
    ] {
        let mut wire = published.clone();
        let clause = &mut wire["semantic_graph"]["nodes"][node];
        let term = clause.pointer_mut(slot).expect("predicate slot");
        assert_eq!(term["target"], read, "node {node}");
        term["target"] = predicate.clone();
        // The new target takes the read's place among the expression ids.
        for dependency in clause["dependencies"].as_array_mut().expect("dependencies") {
            if *dependency == read {
                *dependency = predicate.clone();
            }
        }
        fixture_support::refresh_identity(&mut wire);
        println!("node {node}");
        refuses(
            &wire,
            Code::InvalidPackage,
            Some(Cause::TimedNodeReference),
            &node_path(node, locus),
        );
    }
}

#[trace("TC-048", "FR-038-AC-651")]
#[test]
fn claim_slots_admit_a_clock_predicate() {
    for slots in [
        Slots::FromUntil,
        Slots::Predicate,
        Slots::LeftRight,
        Slots::Guard,
    ] {
        claim_over(slots);
    }
}

/// Which claim slots read the clock predicate.
#[derive(Clone, Copy)]
enum Slots {
    /// `measure` `elapsed` `from` and `until`.
    FromUntil,
    /// `long_run_fraction` `predicate`.
    Predicate,
    /// `reach` `until` `left` and `right`.
    LeftRight,
    /// `activation` `each` `guard`.
    Guard,
}

/// The published dense timed model with one claim whose `slots` read a clock
/// predicate, read through the public reader.
fn claim_over(slots: Slots) {
    let (mut wire, predicate_at) = with_parts(one_part);
    let predicate = id_at(&wire, predicate_at);
    let literal = |wire: &Value, ty: usize, kind: &str, value: &str| json!({"term": "literal", "type": id_at(wire, ty), "value_kind": kind, "value": value});
    let text = |wire: &Value, value: &str| literal(wire, TEXT, "text", value);
    let order = id_at(&wire, ORDER);
    let subject = id_at(&wire, SUBJECT);
    let steady = local_id(&wire, &["probabilistic", "workload", "Steady"]);
    let rows = ["reset", "scaled", "size"].map(|name| {
        aggregate(vec![
            binding("declaring", reference(&order)),
            binding("operation", text(&wire, name)),
            binding("weight", literal(&wire, RATIONAL, "rational", "1")),
        ])
    });
    let workload = aggregate(vec![
        binding("model", reference(&order)),
        binding("name", text(&wire, "Steady")),
        binding("weights", aggregate(rows.into())),
    ]);
    let kinded = |wire: &Value, kind: &str, rest: Vec<Value>| {
        let mut members = vec![binding("kind", text(wire, kind))];
        members.extend(rest);
        aggregate(members)
    };
    let bound = |direction: &str, value: Value| {
        aggregate(vec![
            binding("direction", text(&wire, direction)),
            binding("value", value),
        ])
    };
    let long_run = |read: Value| {
        kinded(
            &wire,
            "long_run_fraction",
            vec![
                binding("predicate", read),
                binding("weighting", kinded(&wire, "delay", vec![])),
                binding(
                    "bound",
                    bound("at_least", literal(&wire, RATIONAL, "rational", "1/2")),
                ),
            ],
        )
    };
    let form = match slots {
        Slots::FromUntil => {
            let measure = kinded(
                &wire,
                "elapsed",
                vec![
                    binding("from", reference(&predicate)),
                    binding("until", reference(&predicate)),
                    binding("within", literal(&wire, UNIT, "quantity", "5")),
                ],
            );
            kinded(
                &wire,
                "quantile",
                vec![
                    binding("level", literal(&wire, RATIONAL, "rational", "1/2")),
                    binding("measure", measure),
                    binding(
                        "bound",
                        bound("at_most", literal(&wire, UNIT, "quantity", "3")),
                    ),
                ],
            )
        }
        Slots::Predicate => long_run(reference(&predicate)),
        // The guard is the only slot reading the clock predicate.
        Slots::Guard => long_run(reference(&id_at(&wire, TRUE_LITERAL))),
        Slots::LeftRight => {
            let target = kinded(
                &wire,
                "until",
                vec![
                    binding("left", reference(&predicate)),
                    binding("right", reference(&predicate)),
                ],
            );
            kinded(
                &wire,
                "reach",
                vec![
                    binding("target", target),
                    binding(
                        "bound",
                        bound("at_least", literal(&wire, RATIONAL, "rational", "1/2")),
                    ),
                ],
            )
        }
    };
    let activation = match slots {
        Slots::Guard => {
            let trigger = wire["semantic_graph"]["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .find(|node| node["node_tag"] == "value" && node["semantic_form"] == "parameter")
                .expect("published parameter")["node_id"]
                .clone();
            kinded(
                &wire,
                "each",
                vec![
                    binding("trigger", reference(&trigger)),
                    binding("guard", reference(&predicate)),
                ],
            )
        }
        _ => kinded(&wire, "origin", vec![]),
    };
    let mut claim = aggregate(vec![
        binding("subject", reference(&subject)),
        binding("scheduler", reference(&steady)),
        binding("reward", aggregate(vec![])),
        binding("distributions", aggregate(vec![])),
        binding("delays", aggregate(vec![])),
        binding("form", form),
        binding("over", aggregate(vec![])),
        binding("activation", activation),
        binding("confidence", aggregate(vec![])),
    ]);
    super::probabilistic_claim_timed::retain_longrun_profile(&mut wire, &mut claim);
    let claim_id = local_id(&wire, &["claim", "probabilistic_claim", "Probe"]);
    let mut targets = Vec::new();
    targets_of(&claim, &mut targets);
    targets.sort_by_key(Value::to_string);
    targets.dedup();
    let nodes = wire["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    nodes.push(json!({
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_id": steady, "semantic_type": steady,
        "node_tag": "probabilistic", "semantic_form": "workload",
        "dependencies": [order],
        "occurrences": [{"role": "declaration", "ordinal": 0}],
        "body": workload,
    }));
    nodes.push(json!({
        "schema_version": "filament.checked-semantic-graph/v2",
        "node_id": claim_id, "semantic_type": claim_id,
        "node_tag": "claim", "semantic_form": "probabilistic_claim",
        "dependencies": targets,
        "occurrences": [{"role": "claim", "ordinal": 0}],
        "body": claim,
    }));
    wire["checked_term_data"] = json!({
        "equality_decisions": [], "protocol_locations": [], "dispatch_tables": [],
        "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims": [{"declaration": claim_id,
            "occurrence": {"role": "claim", "ordinal": 0}}],
    });
    seal(&mut wire);
    let package = admitted(&wire);
    assert_eq!(package.probabilistic_claims().len(), 1);
}
