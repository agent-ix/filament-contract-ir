// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Public V2 reader and accessor controls for the FR-828 step identity read
//! carrier (FR-322 "Protocol step identity reads"), over hand-built packages.

// The library refusals these helpers return carry the kernel `Stop` inline.
#![allow(clippy::result_large_err)]

use super::*;
use crate::support::checked_package::rebuild_complete_source_map;
use filament_contract_model::{CheckedNodeKind, ProtocolForm, StepIdentityField};
use std::collections::BTreeSet;

const PACKAGE: &str = "test/families";

/// Where the clause reaches the presence expression that holds a carrier.
#[derive(Clone, Copy)]
enum Root {
    /// The `holds` formula references it.
    Formula,
    /// A capture value references it.
    Capture,
    /// The activation guard references it.
    Guard,
    /// A capture value and the guard both reference it.
    CaptureAndGuard,
    /// The formula references an obligation whose constraint reads it.
    ControlNode,
}

/// Positions of the nodes one added read creates.
struct Added {
    identity: usize,
    option: usize,
    carrier: usize,
    expression: usize,
}

fn nodes(package: &Value) -> &Vec<Value> {
    package["semantic_graph"]["nodes"]
        .as_array()
        .expect("nodes")
}

fn control_position(package: &Value, operator: &str) -> usize {
    nodes(package)
        .iter()
        .position(|node| {
            node["node_tag"] == "protocol"
                && node["semantic_form"] == "control"
                && node["body"]["operation"]["member"]["operator"] == operator
        })
        .unwrap_or_else(|| panic!("a {operator} control"))
}

fn kind_of(field: &str) -> &'static str {
    match field {
        "message" => "message",
        "delivery" => "delivery",
        "effect" => "effect-occurrence",
        other => panic!("unknown field {other}"),
    }
}

/// Adds the identity type node, the option over it, one carrier targeting
/// `target`, and a `present` application over the carrier that the clause's
/// `holds` formula reads. The carrier carries two `expression` occurrences.
fn add_read(package: &mut Value, field: &str, kind: &str, target: usize) -> Added {
    add_read_at(package, field, kind, target, Root::Formula)
}

fn add_read_at(package: &mut Value, field: &str, kind: &str, target: usize, root: Root) -> Added {
    let target_id = nodes(package)[target]["node_id"].clone();
    let boolean = node_id(&family_key("aaaa"));
    let identity = nodes(package).len();
    let option = identity + 1;
    let carrier = identity + 2;
    let expression = identity + 3;
    let identity_id = structural_id(
        PACKAGE,
        vec![json!("protocol"), json!("step_identity_type"), json!(kind)],
        0,
    );
    let option_id = structural_id(
        PACKAGE,
        vec![
            json!("composite_type"),
            json!("option"),
            json!({"node": identity}),
        ],
        0,
    );
    let carrier_id = structural_id(
        PACKAGE,
        vec![
            json!("protocol"),
            json!("step_read"),
            json!(field),
            json!({"node": target}),
        ],
        0,
    );
    let expression_id = node_id("step-read-presence");
    let schema = "filament.checked-semantic-graph/v2";
    let added = [
        json!({
            "schema_version": schema, "node_id": identity_id,
            "node_tag": "protocol", "semantic_form": "step_identity_type",
            "semantic_type": identity_id, "dependencies": [],
            "occurrences": [{"role": "generated", "ordinal": 0}],
            "body": {"term": "step-identity-type", "kind": kind},
        }),
        json!({
            "schema_version": schema, "node_id": option_id,
            "node_tag": "composite_type", "semantic_form": "option",
            "semantic_type": option_id, "dependencies": [identity_id],
            "occurrences": [{"role": "generated", "ordinal": 0}],
            "body": {"term": "aggregate", "members": [
                {"term": "reference", "target": identity_id}]},
        }),
        json!({
            "schema_version": schema, "node_id": carrier_id,
            "node_tag": "protocol", "semantic_form": "step_read",
            "semantic_type": option_id, "dependencies": [target_id],
            "occurrences": [
                {"role": "expression", "ordinal": 0},
                {"role": "expression", "ordinal": 1}],
            "body": {"term": "step-read", "field": field, "target": target_id},
        }),
        json!({
            "schema_version": schema, "node_id": expression_id,
            "node_tag": "expression", "semantic_form": "presence_read",
            "semantic_type": boolean, "dependencies": [carrier_id],
            "occurrences": [{"role": "expression", "ordinal": 0}],
            "body": {
                "term": "application", "operator": "present",
                "operation": {"identity": "filament.op.option.present", "laws": [],
                    "mode": null, "member": null, "leaves": []},
                "result_type": boolean,
                "arguments": [{"term": "reference", "target": carrier_id}],
            },
        }),
    ];
    let graph = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    graph.extend(added);
    let reach = json!({"term": "reference", "target": expression_id});
    let position_of = |graph: &[Value], form: &str, tag: &str| {
        graph
            .iter()
            .position(|node| node["node_tag"] == tag && node["semantic_form"] == form)
            .unwrap_or_else(|| panic!("a {tag}/{form} node"))
    };
    let holds = graph
        .iter()
        .position(|node| {
            node["node_tag"] == "temporal"
                && node["semantic_form"] == "formula"
                && node["body"]["operation"]["identity"] == "filament.op.temporal.holds"
        })
        .expect("holds formula");
    let clause = position_of(graph, "temporal_clause", "temporal");
    let capture = json!({"term": "binding", "name": "seen", "value": reach});
    let guard = json!({"term": "binding", "name": "guard", "value": reach});
    match root {
        Root::Formula => graph[holds]["body"]["arguments"] = json!([reach]),
        Root::Capture => {
            graph[clause]["body"]["arguments"][3]["members"] = json!([capture]);
        }
        Root::Guard => {
            let members = graph[clause]["body"]["arguments"][2]["members"]
                .as_array_mut()
                .expect("activation members");
            members.push(guard);
        }
        Root::CaptureAndGuard => {
            graph[clause]["body"]["arguments"][3]["members"] = json!([capture]);
            let members = graph[clause]["body"]["arguments"][2]["members"]
                .as_array_mut()
                .expect("activation members");
            members.push(guard);
        }
        Root::ControlNode => {
            // The formula reaches an obligation whose constraint reads the
            // presence expression; no formula or expression node lies between
            // the formula and the obligation.
            let holder = graph
                .iter()
                .position(|node| {
                    node["node_tag"] == "protocol" && node["semantic_form"] == "obligation"
                })
                .expect("an obligation");
            let control = graph[holder]["node_id"].clone();
            let constraint = graph[holder]["body"]["arguments"]
                .as_array_mut()
                .expect("control arguments")
                .iter_mut()
                .find(|argument| argument["name"] == "constraint")
                .expect("constraint binding");
            constraint["value"] = reach.clone();
            graph[holder]["dependencies"]
                .as_array_mut()
                .expect("dependencies")
                .push(expression_id.clone());
            graph[holds]["body"]["arguments"] = json!([{"term": "reference", "target": control}]);
        }
    }
    settle(package);
    rebuild_complete_source_map(package);
    Added {
        identity,
        option,
        carrier,
        expression,
    }
}

fn admit(package: &Value) -> Box<CheckedPackageV2> {
    match read(package) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("package did not admit: {other:?}"),
    }
}

fn refusal_of(package: &Value) -> CheckedPackageRefusal {
    match read(package) {
        CheckedPackageV2ReadResult::Refused(refusal) => refusal,
        other => panic!("package did not refuse: {other:?}"),
    }
}

fn assert_refused_at(
    package: &Value,
    code: CheckedPackageRefusalCode,
    cause: Option<CheckedPackageRefusalCause>,
    path: &str,
) {
    let refusal = refusal_of(package);
    assert_eq!(refusal.code, code, "{refusal:?}");
    assert_eq!(refusal.cause, cause, "{refusal:?}");
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(path.to_owned()),
        "{refusal:?}"
    );
}

fn receive_package() -> (Value, usize) {
    let (package, ..) = receive_fact_fixture();
    let receive = control_position(&package, "receive");
    (package, receive)
}

fn clause_key(package: &CheckedPackageV2) -> CheckedNodeId {
    let position = package
        .node_kinds()
        .iter()
        .position(|kind| {
            *kind
                == CheckedNodeKind::Temporal(filament_contract_model::TemporalForm::TemporalClause)
        })
        .expect("temporal clause");
    package.structural_key_at(position).expect("key").clone()
}

fn protocol_clause_key(package: &CheckedPackageV2) -> CheckedNodeId {
    let position = package
        .node_kinds()
        .iter()
        .position(|kind| *kind == CheckedNodeKind::Protocol(ProtocolForm::ProtocolClause))
        .expect("protocol clause");
    package.structural_key_at(position).expect("key").clone()
}

fn carrier_key(package: &CheckedPackageV2) -> CheckedNodeId {
    let position = package
        .node_kinds()
        .iter()
        .position(|kind| *kind == CheckedNodeKind::Protocol(ProtocolForm::StepRead))
        .expect("step read carrier");
    package.structural_key_at(position).expect("key").clone()
}

#[trace("FR-322-AC-480", "FR-828-AC-7", "TC-2068")]
#[test]
fn a_delivery_read_is_one_carrier_with_the_derived_shape() {
    let (mut package, receive) = receive_package();
    let added = add_read(&mut package, "delivery", "delivery", receive);
    let admitted = admit(&package);
    let node = admitted.graph().node(added.carrier).expect("carrier");
    assert_eq!(node.node_tag().as_ref(), "protocol");
    assert_eq!(node.semantic_form().as_ref(), "step_read");
    assert_eq!(node.occurrences().len(), 2);
    assert!(node
        .occurrences()
        .iter()
        .all(|occurrence| occurrence.role
            == filament_contract_model::CheckedOccurrenceRole::Expression));
    let CheckedTerm::StepRead { field, target } = node.resolved_body() else {
        panic!("a step-read body");
    };
    assert_eq!(*field, StepIdentityField::Delivery);
    let receive_key = admitted.structural_key_at(receive).expect("receive key");
    assert_eq!(
        admitted.structural_key(target).expect("target key"),
        receive_key
    );
    assert_eq!(node.dependencies().count(), 1);
    let key = admitted.structural_key_at(added.carrier).expect("key");
    assert_eq!(key.ordinal, 0);
    assert!(matches!(key.path.as_slice(),
        [CheckedNodePathSegment::Name(a), CheckedNodePathSegment::Name(b),
         CheckedNodePathSegment::Name(c), CheckedNodePathSegment::Node(operand)]
        if a.as_ref() == "protocol" && b.as_ref() == "step_read"
            && c.as_ref() == "delivery" && operand.as_ref() == receive_key));
    assert_eq!(
        admitted.node_kinds()[added.carrier],
        CheckedNodeKind::Protocol(ProtocolForm::StepRead)
    );
    assert_eq!(
        admitted.node_kinds()[added.identity],
        CheckedNodeKind::Protocol(ProtocolForm::StepIdentityType)
    );
    assert_eq!(
        admitted.node_kinds()[added.option],
        CheckedNodeKind::CompositeType(filament_contract_model::CompositeTypeForm::Option)
    );
    assert_eq!(
        admitted.node_kinds()[added.expression],
        CheckedNodeKind::Expression(filament_contract_model::ExpressionForm::PresenceRead)
    );
}

#[trace("FR-322-AC-480", "FR-828-AC-7", "TC-2068")]
#[test]
fn field_and_target_change_the_carrier_id_but_not_the_clause_or_protocol() {
    let (base, receive) = receive_package();
    let send = control_position(&base, "send");
    let build = |field: &str, target: usize| {
        let mut package = base.clone();
        add_read(&mut package, field, kind_of(field), target);
        admit(&package)
    };
    let delivery = build("delivery", receive);
    let message = build("message", receive);
    let message_of_send = build("message", send);
    assert_ne!(carrier_key(&delivery), carrier_key(&message));
    assert_ne!(carrier_key(&message), carrier_key(&message_of_send));
    for other in [&message, &message_of_send] {
        assert_eq!(clause_key(&delivery), clause_key(other));
        assert_eq!(protocol_clause_key(&delivery), protocol_clause_key(other));
    }
}

#[trace("FR-322-AC-481", "TC-2068")]
#[test]
fn a_carrier_target_of_the_wrong_kind_refuses_at_the_target() {
    let (base, receive) = receive_package();
    let send = control_position(&base, "send");
    // A delivery of a send node, an effect of a receive node.
    for (field, target) in [("delivery", send), ("effect", receive)] {
        let mut package = base.clone();
        let added = add_read(&mut package, field, kind_of(field), target);
        assert_refused_at(
            &package,
            CheckedPackageRefusalCode::IllTyped,
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            &format!("/semantic_graph/nodes/{}/body/target", added.carrier),
        );
    }
}

#[trace("FR-322-AC-481", "TC-2068")]
#[test]
fn a_carrier_with_an_absent_target_or_wrong_option_refuses() {
    let (base, receive) = receive_package();
    let mut package = base.clone();
    let added = add_read(&mut package, "delivery", "delivery", receive);
    let absent = node_id("step-read-absent");
    package["semantic_graph"]["nodes"][added.carrier]["body"]["target"] = absent.clone();
    package["semantic_graph"]["nodes"][added.carrier]["dependencies"] = json!([absent]);
    assert_refused_at(
        &package,
        CheckedPackageRefusalCode::MissingDeclaration,
        Some(CheckedPackageRefusalCause::MissingName),
        &format!("/semantic_graph/nodes/{}/body/target", added.carrier),
    );

    // A delivery carrier typed by the option over the message identity type.
    let mut package = base;
    let added = add_read(&mut package, "delivery", "message", receive);
    assert_refused_at(
        &package,
        CheckedPackageRefusalCode::IllTyped,
        Some(CheckedPackageRefusalCause::OperatorIneligible),
        &format!("/semantic_graph/nodes/{}/semantic_type", added.carrier),
    );
}

#[trace("FR-322-AC-481", "TC-2068")]
#[test]
fn a_carrier_whose_dependencies_are_not_its_target_refuses() {
    let (mut package, receive) = receive_package();
    let added = add_read(&mut package, "delivery", "delivery", receive);
    package["semantic_graph"]["nodes"][added.carrier]["dependencies"] = json!([]);
    assert_refused_at(
        &package,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        None,
        &format!("/semantic_graph/nodes/{}/dependencies", added.carrier),
    );
}

#[trace("TC-2068")]
#[test]
fn an_effect_read_yields_the_effect_node_as_the_clause_effect_target() {
    let (mut package, effect, _) = package_with_admitted_effect();
    add_read(&mut package, "effect", "effect-occurrence", effect);
    let admitted = admit(&package);
    let reads = admitted.step_reads_of_clause(&clause_key(&admitted));
    let paid = admitted
        .structural_key_at(effect)
        .expect("effect key")
        .clone();
    assert!(reads.is_exact());
    assert_eq!(
        reads.effect_targets().iter().collect::<Vec<_>>(),
        vec![&paid]
    );
    assert!(reads.message_targets().is_empty());
    assert!(reads.delivery_targets().is_empty());
}

#[trace("TC-2068")]
#[test]
fn message_and_delivery_reads_are_separate_target_sets() {
    let (mut package, receive) = receive_package();
    add_read(&mut package, "delivery", "delivery", receive);
    let admitted = admit(&package);
    let reads = admitted.step_reads_of_clause(&clause_key(&admitted));
    let key = admitted.structural_key_at(receive).expect("key").clone();
    assert_eq!(
        reads.delivery_targets().iter().collect::<Vec<_>>(),
        vec![&key]
    );
    assert!(reads.message_targets().is_empty());
    assert!(reads.effect_targets().is_empty());
}

#[trace("TC-2068")]
#[test]
fn a_clause_with_no_read_has_empty_exact_sets() {
    let (package, ..) = package_with_admitted_effect();
    let admitted = admit(&package);
    let reads = admitted.step_reads_of_clause(&clause_key(&admitted));
    assert!(reads.is_exact());
    assert!(reads.effect_targets().is_empty());
    assert!(reads.message_targets().is_empty());
    assert!(reads.delivery_targets().is_empty());
}

#[trace("TC-2068")]
#[test]
fn an_unreadable_clause_yields_every_step_node_in_each_field_set() {
    // The protocol clause is no temporal clause: its reads cannot be resolved.
    let (package, ..) = receive_package();
    let admitted = admit(&package);
    let keys = |operators: &[&str]| -> BTreeSet<CheckedNodeId> {
        (0..nodes(&package).len())
            .filter(|position| {
                nodes(&package)[*position]["body"]["operation"]["member"]["operator"]
                    .as_str()
                    .is_some_and(|operator| operators.contains(&operator))
                    && nodes(&package)[*position]["semantic_form"] == "control"
            })
            .map(|position| admitted.structural_key_at(position).expect("key").clone())
            .collect()
    };
    let reads = admitted.step_reads_of_clause(&protocol_clause_key(&admitted));
    assert!(!reads.is_exact());
    assert_eq!(reads.message_targets(), &keys(&["send", "receive"]));
    assert_eq!(reads.delivery_targets(), &keys(&["receive"]));
    assert_eq!(reads.effect_targets(), &keys(&["effect"]));
    assert_eq!(reads.message_targets().len(), 2);
    assert_eq!(reads.delivery_targets().len(), 1);
    assert!(reads.effect_targets().is_empty());

    let (package, effect, _) = package_with_admitted_effect();
    let admitted = admit(&package);
    let reads = admitted.step_reads_of_clause(&protocol_clause_key(&admitted));
    let paid = admitted.structural_key_at(effect).expect("key").clone();
    assert!(!reads.is_exact());
    assert_eq!(reads.effect_targets(), &BTreeSet::from([paid]));
}

/// One effect read, reached from `root`, must give exactly the effect node.
fn assert_effect_read_reached_from(root: Root) {
    let (mut package, effect, _) = package_with_admitted_effect();
    add_read_at(&mut package, "effect", "effect-occurrence", effect, root);
    let admitted = admit(&package);
    let reads = admitted.step_reads_of_clause(&clause_key(&admitted));
    let paid = admitted.structural_key_at(effect).expect("key").clone();
    assert!(reads.is_exact());
    assert_eq!(reads.effect_targets(), &BTreeSet::from([paid]));
    assert!(reads.message_targets().is_empty());
    assert!(reads.delivery_targets().is_empty());
}

#[trace("TC-2068")]
#[test]
fn a_read_reached_only_through_a_capture_value_is_in_the_set() {
    assert_effect_read_reached_from(Root::Capture);
}

#[trace("TC-2068")]
#[test]
fn a_read_reached_only_through_the_activation_guard_is_in_the_set() {
    assert_effect_read_reached_from(Root::Guard);
}

#[trace("TC-2068")]
#[test]
fn a_read_shared_by_a_capture_and_the_guard_is_in_the_set_once() {
    assert_effect_read_reached_from(Root::CaptureAndGuard);
}

#[trace("TC-2068")]
#[test]
fn a_read_behind_a_protocol_node_the_formula_references_is_in_the_set() {
    // formula -> obligation -> constraint expression -> carrier of the receive.
    let (mut package, receive) = receive_package();
    add_read_at(
        &mut package,
        "delivery",
        "delivery",
        receive,
        Root::ControlNode,
    );
    let admitted = admit(&package);
    let reads = admitted.step_reads_of_clause(&clause_key(&admitted));
    let key = admitted.structural_key_at(receive).expect("key").clone();
    assert!(reads.is_exact());
    assert_eq!(reads.delivery_targets(), &BTreeSet::from([key]));
    assert!(reads.message_targets().is_empty());
    assert!(reads.effect_targets().is_empty());
}

#[trace("FR-322-AC-480")]
#[test]
fn a_carrier_id_that_is_not_the_derived_one_refuses_at_the_node_id() {
    let (mut package, receive) = receive_package();
    let added = add_read(&mut package, "delivery", "delivery", receive);
    let derived = package["semantic_graph"]["nodes"][added.carrier]["node_id"].clone();
    let other = node_id("step-read-not-derived");
    let text = package
        .to_string()
        .replace(&derived.to_string(), &other.to_string());
    let package: Value = serde_json::from_str(&text).expect("package text");
    let refusal = refusal_of(&package);
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidPackage,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!("/semantic_graph/nodes/{}/node_id", added.carrier)),
        "{refusal:?}"
    );
}

/// Adds `option.value` over the delivery carrier typed by `result` and a
/// `step_identity` application of `identity` over `arguments`, which the
/// clause's `holds` formula reaches in place of the presence expression.
/// Returns the position of the equality application.
fn add_identity_application(
    package: &mut Value,
    carrier: usize,
    identity: &str,
    results: [&Value; 2],
    operand_nodes: Option<[usize; 2]>,
) -> usize {
    let carrier_id = nodes(package)[carrier]["node_id"].clone();
    let boolean = node_id(&family_key("aaaa"));
    let schema = "filament.checked-semantic-graph/v2";
    let value = |name: &str, result: &Value| {
        json!({
            "schema_version": schema, "node_id": node_id(name),
            "node_tag": "expression", "semantic_form": "call",
            "semantic_type": result, "dependencies": [carrier_id],
            "occurrences": [{"role": "expression", "ordinal": 0}],
            "body": {
                "term": "application", "operator": "value",
                "operation": {"identity": "filament.op.option.value", "laws": [],
                    "mode": null, "member": null, "leaves": []},
                "result_type": result,
                "arguments": [{"term": "reference", "target": carrier_id}],
            },
        })
    };
    let first = nodes(package).len();
    let added = [
        value("identity-value-0", results[0]),
        value("identity-value-1", results[1]),
    ];
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend(added);
    let arguments = operand_nodes.unwrap_or([first, first + 1]);
    let argument_ids: Vec<Value> = arguments
        .iter()
        .map(|position| nodes(package)[*position]["node_id"].clone())
        .collect();
    let equality_id = node_id("identity-equality");
    let equality = json!({
        "schema_version": schema, "node_id": equality_id,
        "node_tag": "expression", "semantic_form": "binary",
        "semantic_type": boolean,
        "dependencies": argument_ids,
        "occurrences": [{"role": "expression", "ordinal": 0}],
        "body": {
            "term": "application", "operator": "binary",
            "operation": {"identity": identity, "laws": [],
                "mode": null, "member": null, "leaves": []},
            "result_type": boolean,
            "arguments": [
                {"term": "reference", "target": argument_ids[0]},
                {"term": "reference", "target": argument_ids[1]}],
        },
    });
    let graph = package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes");
    graph.push(equality);
    let position = graph.len() - 1;
    let holds = graph
        .iter()
        .position(|node| {
            node["node_tag"] == "temporal"
                && node["semantic_form"] == "formula"
                && node["body"]["operation"]["identity"] == "filament.op.temporal.holds"
        })
        .expect("holds formula");
    graph[holds]["body"]["arguments"] = json!([{"term": "reference", "target": equality_id}]);
    settle(package);
    rebuild_complete_source_map(package);
    position
}

fn identity_type_id(package: &Value, added: &Added) -> Value {
    nodes(package)[added.identity]["node_id"].clone()
}

#[trace("FR-322-AC-481", "TC-2068")]
#[test]
fn a_same_type_step_identity_equality_is_admitted_for_both_identities() {
    for identity in [
        "filament.op.step_identity.eq",
        "filament.op.step_identity.ne",
    ] {
        let (mut package, receive) = receive_package();
        let added = add_read(&mut package, "delivery", "delivery", receive);
        let kind = identity_type_id(&package, &added);
        add_identity_application(&mut package, added.carrier, identity, [&kind, &kind], None);
        admit(&package);
    }
}

#[trace("FR-322-AC-481", "TC-2068")]
#[test]
fn a_step_identity_equality_over_two_identity_types_refuses() {
    let (mut package, receive) = receive_package();
    let added = add_read(&mut package, "delivery", "delivery", receive);
    let delivery = identity_type_id(&package, &added);
    // A second identity type node, of the message kind, typing the right operand.
    let message = structural_id(
        PACKAGE,
        vec![
            json!("protocol"),
            json!("step_identity_type"),
            json!("message"),
        ],
        0,
    );
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .push(json!({
            "schema_version": "filament.checked-semantic-graph/v2", "node_id": message,
            "node_tag": "protocol", "semantic_form": "step_identity_type",
            "semantic_type": message, "dependencies": [],
            "occurrences": [{"role": "generated", "ordinal": 0}],
            "body": {"term": "step-identity-type", "kind": "message"},
        }));
    add_identity_application(
        &mut package,
        added.carrier,
        "filament.op.step_identity.eq",
        [&delivery, &message],
        None,
    );
    let refusal = refusal_of(&package);
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::IllTyped,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible),
        "{refusal:?}"
    );
}

#[trace("FR-322-AC-481", "TC-2068")]
#[test]
fn a_step_identity_equality_over_an_option_operand_refuses() {
    let (mut package, receive) = receive_package();
    let added = add_read(&mut package, "delivery", "delivery", receive);
    let kind = identity_type_id(&package, &added);
    // The carrier itself is `Option<Delivery>`: structural.eq, not step_identity.eq.
    add_identity_application(
        &mut package,
        added.carrier,
        "filament.op.step_identity.eq",
        [&kind, &kind],
        Some([added.carrier, added.carrier]),
    );
    let refusal = refusal_of(&package);
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::IllTyped,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible),
        "{refusal:?}"
    );
}

#[trace("FR-322-AC-481", "TC-2068")]
#[test]
fn structural_equality_over_an_option_of_identity_is_still_admitted() {
    let (mut package, receive) = receive_package();
    let added = add_read(&mut package, "delivery", "delivery", receive);
    let kind = identity_type_id(&package, &added);
    add_identity_application(
        &mut package,
        added.carrier,
        "filament.op.structural.eq",
        [&kind, &kind],
        Some([added.carrier, added.carrier]),
    );
    admit(&package);
}

#[trace("FR-322-AC-481", "TC-2068")]
#[test]
fn an_equality_of_another_family_over_identity_operands_refuses() {
    for identity in [
        "filament.op.boolean.eq",
        "filament.op.integer.ne",
        "filament.op.bytes.eq",
    ] {
        let (mut package, receive) = receive_package();
        let added = add_read(&mut package, "delivery", "delivery", receive);
        let kind = identity_type_id(&package, &added);
        add_identity_application(&mut package, added.carrier, identity, [&kind, &kind], None);
        let refusal = refusal_of(&package);
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::IllTyped,
            "{identity}: {refusal:?}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            "{identity}: {refusal:?}"
        );
    }
}

/// FR-322-AC-481: `step_identity.eq` over two `message` identity operands is
/// admitted, an integer ordering over them refuses, and so does a `field`
/// application (`record.project`).
#[trace("FR-322-AC-481", "TC-2068")]
#[test]
fn a_message_identity_equality_is_admitted_and_ordering_and_field_applications_refuse() {
    let message_package = |identity: &str| {
        let (mut package, receive) = receive_package();
        let added = add_read(&mut package, "message", "message", receive);
        let kind = identity_type_id(&package, &added);
        let position =
            add_identity_application(&mut package, added.carrier, identity, [&kind, &kind], None);
        (package, position)
    };
    for identity in [
        "filament.op.step_identity.eq",
        "filament.op.step_identity.ne",
    ] {
        admit(&message_package(identity).0);
    }
    for identity in ["filament.op.integer.lt", "filament.op.integer.ge"] {
        let refusal = refusal_of(&message_package(identity).0);
        assert_eq!(
            refusal.code,
            CheckedPackageRefusalCode::IllTyped,
            "{identity}: {refusal:?}"
        );
        assert_eq!(
            refusal.cause,
            Some(CheckedPackageRefusalCause::OperatorIneligible),
            "{identity}: {refusal:?}"
        );
    }
    // The fixture's own `record.project` (operator `query`, a `field` member),
    // re-aimed at the message identity operand.
    let (mut package, position) = message_package("filament.op.step_identity.eq");
    let projection = nodes(&package)
        .iter()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.record.project")
        .expect("a record projection in the fixture")
        .clone();
    let node = &mut package["semantic_graph"]["nodes"][position];
    let operand = node["body"]["arguments"][0].clone();
    node["semantic_form"] = projection["semantic_form"].clone();
    node["body"]["operator"] = projection["body"]["operator"].clone();
    node["body"]["operation"] = projection["body"]["operation"].clone();
    node["body"]["arguments"] = json!([operand]);
    node["dependencies"] = json!([
        operand["target"].clone(),
        projection["body"]["operation"]["member"]["declaration"].clone()
    ]);
    settle(&mut package);
    rebuild_complete_source_map(&mut package);
    let refusal = refusal_of(&package);
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::IllTyped,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible),
        "{refusal:?}"
    );
}

/// The decision row of a bare identity equality under the Plan schedule: the
/// operand witness names the identity type node, which the reader admits; a
/// witness naming any other node refuses `MismatchedEqualityWitness`.
#[trace("FR-322-AC-481", "TC-2068")]
#[test]
fn a_bare_identity_equality_decision_reads_at_its_identity_type_node() {
    use filament_contract_model::{
        AdmittedEqualityReadErrorCode, CheckedOccurrence, CheckedOccurrenceRole,
        EqualityFactWitness, EqualityOperandTypeRole, SelectedEqualityApplicationRow,
        SelectedEqualityFactRow,
    };
    use filament_exact::{PathSegment, ValueType};

    let mut package = step_identity_equality_control("filament.op.step_identity.eq");
    let kind = {
        let position = nodes(&package)
            .iter()
            .position(|node| node["semantic_form"] == "step_identity_type")
            .expect("identity type node");
        nodes(&package)[position]["node_id"].clone()
    };
    let equality = nodes(&package)
        .iter()
        .find(|node| node["body"]["operation"]["identity"] == "filament.op.step_identity.eq")
        .expect("equality")["node_id"]
        .clone();
    let decision = json!({
        "application": equality,
        "occurrence": {"role": "expression", "ordinal": 0},
        "term_path": [], "operator": "equal", "schedule": "plan",
        "left": {"operand": 0, "source_type": kind, "conversion_target": null},
        "right": {"operand": 1, "source_type": kind, "conversion_target": null},
        "units": [], "enum_members": [],
    });
    package["checked_term_data"]["equality_decisions"] = json!([decision]);
    settle(&mut package);
    rebuild_complete_source_map(&mut package);
    let admitted = *admit(&package);
    let application: filament_contract_model::CheckedNodeId =
        serde_json::from_value(equality.clone()).expect("application id");
    let occurrence = CheckedOccurrence {
        role: CheckedOccurrenceRole::Expression,
        ordinal: 0,
    };
    let source_map_entry: filament_contract_model::CheckedSourceMapEntry = package["source_map"]
        .as_array()
        .expect("source map")
        .iter()
        .find(|entry| entry["node_id"] == equality)
        .cloned()
        .map(serde_json::from_value)
        .expect("equality source row")
        .expect("source row decodes");
    let original = filament_contract_model::exact_fixture::node_key(
        "identity-equality-reader",
        vec![PathSegment::Text("identity-equality".into())],
        0,
    )
    .expect("original key");
    let row = SelectedEqualityApplicationRow::new(
        application.clone(),
        occurrence.clone(),
        source_map_entry,
        original.clone(),
        filament_contract_model::exact_fixture::location(
            original.clone(),
            filament_contract_model::exact_fixture::origin(
                filament_contract_model::exact_fixture::role("expression"),
                0,
            ),
        ),
    );
    let facts = |node: &Value| {
        let node: filament_contract_model::CheckedNodeId =
            serde_json::from_value(node.clone()).expect("node id");
        let operand = |position| SelectedEqualityFactRow {
            application: original.clone(),
            checked_application: application.clone(),
            occurrence: occurrence.clone(),
            source_map_entry: row.source_map_entry.clone(),
            structural_key: original.clone(),
            structural_node: node.clone(),
            owner: None,
            value_type: Some(ValueType::Composite(original.clone()).into()),
            fact: EqualityFactWitness::OperandType {
                position,
                role: EqualityOperandTypeRole::Source,
            },
        };
        let plan = |position| SelectedEqualityFactRow {
            fact: EqualityFactWitness::TextPlanType {
                position,
                role: EqualityOperandTypeRole::Source,
            },
            ..operand(position)
        };
        [operand(0), operand(1), plan(0), plan(1)]
    };
    let read = |facts: &[SelectedEqualityFactRow]| {
        admitted.admitted_equality_bounded(
            &application,
            &occurrence,
            std::slice::from_ref(&row),
            facts,
            &[],
            &filament_contract_model::exact_fixture::bounds(),
            &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
        )
    };
    let admitted_decision = read(&facts(&kind)).expect("a bare identity witness is admitted");
    assert_eq!(
        admitted_decision.left().source(),
        &ValueType::Composite(original.clone())
    );
    // A witness whose value type is another composite than the identity
    // type node's own key is a mismatch.
    let other = filament_contract_model::exact_fixture::node_key(
        "identity-equality-reader",
        vec![PathSegment::Text("another-type".into())],
        0,
    )
    .expect("other key");
    let mut wrong = facts(&kind);
    for row in &mut wrong {
        row.value_type = Some(ValueType::Composite(other.clone()).into());
    }
    let refusal = match read(&wrong).expect_err("a mismatched witness refuses") {
        filament_contract_model::AdmittedEqualityBoundedReadError::Refused(error) => error,
        filament_contract_model::AdmittedEqualityBoundedReadError::Stopped(stop) => {
            panic!("ample bounds stopped unexpectedly: {stop:?}")
        }
    };
    assert_eq!(
        refusal.code,
        AdmittedEqualityReadErrorCode::MismatchedEqualityWitness,
        "{refusal:?}"
    );
    // No witness rows at all: unavailable, not admitted.
    let refusal = match read(&[]).expect_err("an absent witness refuses") {
        filament_contract_model::AdmittedEqualityBoundedReadError::Refused(error) => error,
        filament_contract_model::AdmittedEqualityBoundedReadError::Stopped(stop) => {
            panic!("ample bounds stopped unexpectedly: {stop:?}")
        }
    };
    assert_eq!(
        refusal.code,
        AdmittedEqualityReadErrorCode::UnavailableEqualityWitness,
        "{refusal:?}"
    );
}

/// A package holding a `identity` application over two same-type delivery
/// identity operands (`step_identity.eq` and `.ne`), for the catalogue
/// differential's constructible-admission control.
pub(crate) fn step_identity_equality_control(identity: &str) -> Value {
    let (mut package, receive) = receive_package();
    let added = add_read(&mut package, "delivery", "delivery", receive);
    let kind = identity_type_id(&package, &added);
    add_identity_application(&mut package, added.carrier, identity, [&kind, &kind], None);
    package
}

/// Where a projection's result type points.
#[derive(Clone, Copy)]
enum ProjectResult {
    /// The `message` identity type node.
    Message,
    /// The `scalar_type`/`integer` node.
    Integer,
    /// The `delivery` identity type node.
    Delivery,
}

/// A package holding one `step_identity.project` application over a read of
/// `operand` (`delivery` or `message`), naming `member` with the result type
/// `result`, with `extra` operands appended when set. The position of the
/// application is returned.
fn project_package(
    operand: &str,
    member: Value,
    result: ProjectResult,
    extra: bool,
) -> (Value, usize) {
    let (mut package, receive) = receive_package();
    let read = add_read(&mut package, operand, operand, receive);
    let kind = identity_type_id(&package, &read);
    // The result's `message` identity type node: the operand's own when it is
    // a message read, else a bare identity type node the application names.
    let message_id = if operand == "message" || !matches!(result, ProjectResult::Message) {
        kind.clone()
    } else {
        let id = structural_id(
            PACKAGE,
            vec![
                json!("protocol"),
                json!("step_identity_type"),
                json!("message"),
            ],
            0,
        );
        package["semantic_graph"]["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(json!({
                "schema_version": "filament.checked-semantic-graph/v2", "node_id": id,
                "node_tag": "protocol", "semantic_form": "step_identity_type",
                "semantic_type": id, "dependencies": [],
                "occurrences": [{"role": "generated", "ordinal": 0}],
                "body": {"term": "step-identity-type", "kind": "message"},
            }));
        id
    };
    let scalar = |package: &Value, form: &str| {
        nodes(package)
            .iter()
            .find(|node| node["node_tag"] == "scalar_type" && node["semantic_form"] == form)
            .unwrap_or_else(|| panic!("a {form} scalar type"))["node_id"]
            .clone()
    };
    let result_id = match result {
        ProjectResult::Message => message_id,
        ProjectResult::Integer => scalar(&package, "integer"),
        ProjectResult::Delivery => kind.clone(),
    };
    let equality = add_identity_application(
        &mut package,
        read.carrier,
        "filament.op.step_identity.eq",
        [&kind, &kind],
        None,
    );
    // The projections are compared so the formula still holds a boolean:
    // `step_identity.eq` over identity results, `integer.eq` over integers.
    let outer = match result {
        ProjectResult::Integer => "filament.op.integer.eq",
        ProjectResult::Message | ProjectResult::Delivery => "filament.op.step_identity.eq",
    };
    let values: Vec<Value> = {
        let eq = &package["semantic_graph"]["nodes"][equality];
        eq["body"]["arguments"]
            .as_array()
            .expect("arguments")
            .iter()
            .map(|argument| argument["target"].clone())
            .collect()
    };
    let mut projections = Vec::new();
    for (ordinal, value) in values.iter().enumerate() {
        let mut node = package["semantic_graph"]["nodes"][equality].clone();
        let id = node_id(&format!("identity-project-{ordinal}"));
        node["node_id"] = id.clone();
        node["semantic_type"] = result_id.clone();
        node["body"]["operator"] = json!("query");
        node["body"]["result_type"] = result_id.clone();
        node["body"]["operation"]["identity"] = json!("filament.op.step_identity.project");
        node["body"]["operation"]["member"] = member.clone();
        let mut arguments = vec![json!({"term": "reference", "target": value})];
        let mut dependencies = vec![value.clone()];
        if extra {
            let other = &values[1 - ordinal];
            arguments.push(json!({"term": "reference", "target": other}));
            dependencies.push(other.clone());
        }
        node["body"]["arguments"] = json!(arguments);
        node["dependencies"] = json!(dependencies);
        projections.push((id, node));
    }
    let position = nodes(&package).len();
    let ids: Vec<Value> = projections.iter().map(|(id, _)| id.clone()).collect();
    package["semantic_graph"]["nodes"]
        .as_array_mut()
        .expect("nodes")
        .extend(projections.into_iter().map(|(_, node)| node));
    let eq = &mut package["semantic_graph"]["nodes"][equality];
    eq["body"]["operation"]["identity"] = json!(outer);
    eq["body"]["arguments"] = json!([
        {"term": "reference", "target": ids[0]},
        {"term": "reference", "target": ids[1]}]);
    eq["dependencies"] = json!(ids);
    settle(&mut package);
    rebuild_complete_source_map(&mut package);
    (package, position)
}

/// A package holding a `step_identity.project` application of the `index`
/// component of a delivery, for the catalogue differential's
/// constructible-admission control.
pub(crate) fn step_identity_project_control() -> Value {
    project_package(
        "delivery",
        json!({"kind": "step_identity_component", "name": "index"}),
        ProjectResult::Integer,
        false,
    )
    .0
}

fn component(name: &str) -> Value {
    json!({"kind": "step_identity_component", "name": name})
}

#[trace("FR-322-AC-482", "TC-2068")]
#[test]
fn a_delivery_projection_of_message_and_index_is_admitted() {
    for (name, result) in [
        ("message", ProjectResult::Message),
        ("index", ProjectResult::Integer),
    ] {
        let (package, _) = project_package("delivery", component(name), result, false);
        admit(&package);
    }
}

#[trace("FR-322-AC-482", "TC-2068")]
#[test]
fn an_admitted_delivery_projection_round_trips_through_the_reader() {
    for (name, result) in [
        ("message", ProjectResult::Message),
        ("index", ProjectResult::Integer),
    ] {
        let (package, position) = project_package("delivery", component(name), result, false);
        let admitted = admit(&package);
        let wire = serde_json::to_value(admitted.graph().to_owned_wire()).expect("graph wire");
        let node = &wire["nodes"][position];
        assert_eq!(node["body"]["operation"]["member"], component(name));
        assert_eq!(
            node["body"]["operation"]["identity"],
            "filament.op.step_identity.project"
        );
        assert_eq!(node["body"]["operator"], "query");
        // The reader admits what it wrote.
        let mut again = package.clone();
        again["semantic_graph"]["nodes"][position] = node.clone();
        admit(&again);
    }
}

fn assert_ineligible(package: &Value, position: usize) {
    assert_refused_at(
        package,
        CheckedPackageRefusalCode::IllTyped,
        Some(CheckedPackageRefusalCause::OperatorIneligible),
        &format!("/semantic_graph/nodes/{position}"),
    );
}

#[trace("FR-322-AC-482", "TC-2068")]
#[test]
fn a_projection_over_a_non_delivery_operand_refuses() {
    for (name, result) in [
        ("message", ProjectResult::Message),
        ("index", ProjectResult::Integer),
    ] {
        let (package, position) = project_package("message", component(name), result, false);
        assert_ineligible(&package, position);
    }
}

#[trace("FR-322-AC-482", "TC-2068")]
#[test]
fn a_projection_of_an_unknown_member_name_refuses() {
    for name in ["ordinal", "Index", ""] {
        let (package, position) =
            project_package("delivery", component(name), ProjectResult::Integer, false);
        assert_ineligible(&package, position);
    }
}

#[trace("FR-322-AC-482", "TC-2068")]
#[test]
fn a_projection_with_the_wrong_result_type_refuses() {
    for (name, result) in [
        ("message", ProjectResult::Integer),
        ("message", ProjectResult::Delivery),
        ("index", ProjectResult::Message),
        ("index", ProjectResult::Delivery),
    ] {
        let (package, position) = project_package("delivery", component(name), result, false);
        assert_ineligible(&package, position);
    }
}

#[trace("FR-322-AC-482", "TC-2068")]
#[test]
fn a_projection_with_an_extra_operand_refuses() {
    let (package, _) =
        project_package("delivery", component("index"), ProjectResult::Integer, true);
    let refusal = refusal_of(&package);
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::IllTyped,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::OperatorIneligible),
        "{refusal:?}"
    );
}

#[trace("FR-322-AC-482", "TC-2068")]
#[test]
fn a_projection_member_of_another_shape_refuses_at_the_member() {
    for member in [
        json!({"kind": "step_identity_component"}),
        json!({"kind": "step_identity_component", "name": 1}),
        json!({"kind": "step_identity_component", "name": "index", "extra": true}),
    ] {
        let (package, position) =
            project_package("delivery", member, ProjectResult::Integer, false);
        assert_refused_at(
            &package,
            CheckedPackageRefusalCode::InvalidPackage,
            Some(CheckedPackageRefusalCause::OperationMemberMismatch),
            &format!("/semantic_graph/nodes/{position}/body/operation/member"),
        );
    }
}
