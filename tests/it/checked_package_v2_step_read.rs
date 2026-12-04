// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Public V2 reader and accessor controls for the FR-828 step identity read
//! carrier (FR-322 "Protocol step identity reads"), over hand-built packages.

use super::*;
use crate::support::checked_package::rebuild_complete_source_map;
use filament_contract_model::{CheckedNodeKind, ProtocolForm, StepIdentityField};

const PACKAGE: &str = "test/families";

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
    // The clause's `holds` formula reads the presence.
    let holds = graph
        .iter()
        .position(|node| {
            node["node_tag"] == "temporal"
                && node["semantic_form"] == "formula"
                && node["body"]["operation"]["identity"] == "filament.op.temporal.holds"
        })
        .expect("holds formula");
    graph[holds]["body"]["arguments"] = json!([{"term": "reference", "target": expression_id}]);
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

/// Trace: FR-322-AC-480, FR-828-AC-7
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
    assert!(
        node.occurrences().iter().all(|occurrence| occurrence.role
            == filament_contract_model::CheckedOccurrenceRole::Expression)
    );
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

/// Trace: FR-322-AC-480, FR-828-AC-7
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

/// Trace: FR-322-AC-481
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

/// Trace: FR-322-AC-481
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

/// Trace: FR-322-AC-481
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

/// Trace: FR-828-AC-5
#[trace("FR-828-AC-5", "TC-2068")]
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

/// Trace: FR-828-AC-7
#[trace("FR-828-AC-7", "TC-2068")]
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

/// Trace: FR-828-AC-5
#[trace("FR-828-AC-5", "TC-2068")]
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

/// Trace: FR-828-AC-5
#[trace("FR-828-AC-5", "TC-2068")]
#[test]
fn an_unreadable_clause_yields_every_effect_node() {
    let (package, effect, _) = package_with_admitted_effect();
    let admitted = admit(&package);
    let key = admitted.structural_key_at(effect).expect("key").clone();
    // The protocol clause is no temporal clause: its reads cannot be resolved.
    let reads = admitted.step_reads_of_clause(&protocol_clause_key(&admitted));
    assert!(!reads.is_exact());
    assert!(reads.effect_targets().contains(&key));
}
