// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! External construction and reader admission of closed V2 nominal bodies.

use crate::support::checked_package::{
    canonical, evidence_for, index_fixture_node_ids, nominal_fixture_members, nominal_package,
    v2_nominal,
};
use filament_contract_model::{
    CheckedDeclaredNodeId, CheckedDimensionOperand, CheckedNodeId, CheckedNodePathSegment,
    CheckedPackageNodeRef, CheckedPackageReadLimits, CheckedPackageRefusalCode,
    CheckedPackageV2ReadResult, CheckedRational, CheckedTerm, DimensionTerm, NominalBody,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};

fn node_id(value: &Value) -> CheckedNodeId {
    serde_json::from_value(value.clone()).expect("fixture structural node id")
}

fn rational(value: &Value) -> CheckedRational {
    serde_json::from_value(value.clone()).expect("fixture rational")
}

/// The public writer preserves the explicit flag, including a derived
/// dimension with no terms, and refuses terms on a base declaration.
#[trace("FR-038-AC-478", "FR-038-AC-480", "FR-038-AC-481")]
#[test]
fn public_dimension_writer_preserves_base_and_dimensionless_derived() {
    for base in [true, false] {
        let body = NominalBody::try_dimension(base, Vec::new()).expect("empty dimension");
        assert_eq!(body.dimension_base(), Some(base));
        assert_eq!(
            serde_json::to_value(&body).expect("dimension body"),
            json!({"term":"dimension","base":base,"terms":[]})
        );
    }
    let id = node_id(&json!({"package":"units","path":["Time"],"ordinal":0}));
    assert_malformed(
        NominalBody::try_dimension(
            true,
            vec![DimensionTerm {
                dimension_node_id: id,
                exponent: "1".into(),
            }],
        ),
        "/terms",
    );
}

/// The public constructor keeps local and selected-package operand shapes distinct.
#[trace("TC-058", "FR-019-AC-17")]
#[test]
fn public_dimension_operands_keep_distinct_wire_forms() {
    let local = node_id(&json!({"package":"test/families","path":["Time"],"ordinal":0}));
    let foreign = node_id(&json!({"package":"acme/clock","path":["Time"],"ordinal":0}));
    let package = CheckedPackageNodeRef {
        package: "acme/clock".into(),
        node: CheckedDeclaredNodeId::try_new(foreign.clone()).expect("declared id"),
    };
    let body = NominalBody::try_dimension_equivalence(
        [
            CheckedDimensionOperand::Local(local.clone()),
            CheckedDimensionOperand::Package(package),
        ],
        rational(&json!({"numerator":"1","denominator":"1"})),
    )
    .expect("closed operands");
    assert_eq!(
        serde_json::to_value(body).expect("serialize body")["dimension_node_ids"],
        json!([local, {"package":"acme/clock","node":foreign}]),
    );
}

fn constructor(body: &Value) -> NominalBody {
    match body["term"].as_str().expect("fixture nominal term") {
        "enum" => NominalBody::try_enum(
            body["ordered"].as_bool().expect("ordered flag"),
            body["members"]
                .as_array()
                .expect("enum members")
                .iter()
                .map(|member| member.as_str().expect("case name").into())
                .collect(),
        ),
        "dimension" => NominalBody::try_dimension(
            body["base"].as_bool().expect("dimension base flag"),
            body["terms"]
                .as_array()
                .expect("dimension terms")
                .iter()
                .map(|term| {
                    serde_json::from_value::<DimensionTerm>(term.clone()).expect("dimension term")
                })
                .collect(),
        ),
        "unit" => NominalBody::try_unit(
            node_id(&body["dimension_node_id"]),
            body["target_unit_node_id"]
                .as_object()
                .map(|_| node_id(&body["target_unit_node_id"])),
            rational(&body["scale"]),
            rational(&body["offset"]),
        ),
        "dimension_equivalence" => NominalBody::try_dimension_equivalence(
            [
                CheckedDimensionOperand::Local(node_id(&body["dimension_node_ids"][0])),
                CheckedDimensionOperand::Local(node_id(&body["dimension_node_ids"][1])),
            ],
            rational(&body["root_scale"]),
        ),
        other => panic!("unexpected nominal body {other}"),
    }
    .expect("fixture body shape")
}

#[trace("TC-048", "TC-058", "FR-038-AC-374")]
#[test]
fn public_constructors_round_trip_all_four_nominal_forms_through_reader() {
    let mut seen = std::collections::BTreeSet::new();
    for wire in [
        v2_nominal(),
        super::checked_package_v2_dimension_equivalence::package(),
    ] {
        let nodes = wire["semantic_graph"]["nodes"].as_array().expect("nodes");
        let constructed = nodes
            .iter()
            .enumerate()
            .filter_map(|(position, node)| {
                let body = &node["body"];
                let term = body["term"].as_str()?;
                if !["enum", "dimension", "unit", "dimension_equivalence"].contains(&term) {
                    return None;
                }
                seen.insert(term.to_owned());
                let typed = CheckedTerm::NominalBody(Box::new(constructor(body)));
                assert_eq!(serde_json::to_value(&typed).expect("closed body"), *body);
                Some((position, typed))
            })
            .collect::<Vec<_>>();
        let admitted = match crate::read_and_account(
            &canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &evidence_for(&wire),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("nominal fixture must admit: {other:?}"),
        };
        for (position, expected) in constructed {
            assert_eq!(
                &admitted
                    .graph()
                    .node(position)
                    .expect("graph position exists")
                    .to_owned_wire()
                    .body,
                &expected
            );
        }
    }
    assert_eq!(
        seen,
        ["dimension", "dimension_equivalence", "enum", "unit"]
            .into_iter()
            .map(str::to_owned)
            .collect()
    );
}

/// Trace: FR-038-AC-343, FR-038-AC-365, TC-048.
#[trace("FR-038-AC-343", "FR-038-AC-365", "TC-048")]
#[test]
fn nominal_semantic_refusals_visit_structural_ids_before_graph_positions() {
    let mut members = nominal_fixture_members();
    let unit = members
        .iter()
        .find(|(preimage, _)| preimage["version"] == "filament.unit-node/v1")
        .expect("root unit")
        .clone();
    let mut earlier = unit.0;
    earlier["qualified_declaration"] = json!(["Example", "Acre"]);
    earlier["scale"]["numerator"] = json!("3");
    members.push((earlier, "qualified:Example/Acre".to_owned()));
    let original = members
        .iter_mut()
        .find(|(_, key)| key == "qualified:Example/Metre")
        .expect("original root unit");
    original.0["scale"]["numerator"] = json!("2");

    let package = nominal_package(&members);
    let earlier_position = members.len() - 1;
    let later_position = members
        .iter()
        .position(|(_, key)| key == "qualified:Example/Metre")
        .expect("original root unit");
    assert!(earlier_position > later_position, "graph order is reversed");
    assert!(
        node_id(&package["semantic_graph"]["nodes"][earlier_position]["node_id"])
            < node_id(&package["semantic_graph"]["nodes"][later_position]["node_id"]),
        "structural order is the opposite of graph order"
    );
    let result = crate::read_and_account(
        &canonical(&package),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(&package),
    );
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("two invalid root units must refuse: {result:?}");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!(
            "/semantic_graph/nodes/{earlier_position}/body/scale"
        )),
    );
}

/// Trace: FR-038-AC-365, TC-048.
#[trace("FR-038-AC-365", "TC-048")]
#[test]
fn nominal_record_decoding_refuses_in_structural_order() {
    let mut members = nominal_fixture_members();
    let mut earlier = members
        .iter()
        .find(|(_, key)| key == "value/enum_value/ACTIVE")
        .expect("enum member")
        .0
        .clone();
    earlier["case"] = json!("AAA");
    members.push((earlier, "value/enum_value/AAA".to_owned()));
    let mut package = nominal_package(&members);
    let later_position = members
        .iter()
        .position(|(_, key)| key == "value/enum_value/ACTIVE")
        .expect("original enum member");
    let earlier_position = members.len() - 1;
    for position in [later_position, earlier_position] {
        package["semantic_graph"]["nodes"][position]["body"]["value"] = json!(1);
    }
    assert!(later_position < earlier_position);
    assert!(
        node_id(&package["semantic_graph"]["nodes"][earlier_position]["node_id"])
            < node_id(&package["semantic_graph"]["nodes"][later_position]["node_id"])
    );
    let result = crate::read_and_account(
        &canonical(&package),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(&package),
    );
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("two non-string enum cases must refuse: {result:?}");
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(ToString::to_string),
        Some(format!(
            "/semantic_graph/nodes/{earlier_position}/body/value"
        ))
    );
}

#[trace("TC-048", "TC-058", "FR-038-AC-375")]
#[test]
fn admitted_nominal_enum_details_borrow_authored_order_and_members() {
    for ordered in [false, true] {
        let mut members = nominal_fixture_members();
        members[1].0["ordered"] = json!(ordered);
        let expected_members = if ordered {
            members[0].0["case"] = json!("DONE");
            members[0].1 = "value/enum_value/DONE".to_owned();
            members[1].0["members"] = json!(["DONE", "ACTIVE"]);
            ["DONE", "ACTIVE"]
        } else {
            ["ACTIVE", "DONE"]
        };
        let wire = nominal_package(&members);
        let admitted = match crate::read_and_account(
            &canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &evidence_for(&wire),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("nominal fixture must admit: {other:?}"),
        };
        let CheckedTerm::NominalBody(body) = &admitted
            .graph()
            .node(1)
            .expect("graph position exists")
            .to_owned_wire()
            .body
        else {
            panic!("admitted enum must retain a typed nominal body");
        };
        let (actual_ordered, names) = body.enum_details().expect("admitted enum details");
        assert_eq!(actual_ordered, ordered);
        assert_eq!(
            names.iter().map(Box::as_ref).collect::<Vec<_>>(),
            expected_members
        );
    }

    let mut seen_other_forms = std::collections::BTreeSet::new();
    for wire in [
        v2_nominal(),
        super::checked_package_v2_dimension_equivalence::package(),
    ] {
        let admitted = match crate::read_and_account(
            &canonical(&wire),
            CheckedPackageReadLimits::bounded(),
            &evidence_for(&wire),
        ) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("nominal fixture must admit: {other:?}"),
        };
        for (authored, node) in wire["semantic_graph"]["nodes"]
            .as_array()
            .expect("authored nodes")
            .iter()
            .zip(admitted.graph().nodes())
        {
            let CheckedTerm::NominalBody(body) = &node.wire_body() else {
                continue;
            };
            let term = authored["body"]["term"]
                .as_str()
                .expect("nominal body term");
            if ["dimension", "unit", "dimension_equivalence"].contains(&term) {
                assert!(body.enum_details().is_none());
                seen_other_forms.insert(term.to_owned());
            }
        }
    }
    assert_eq!(
        seen_other_forms,
        ["dimension", "dimension_equivalence", "unit"]
            .into_iter()
            .map(str::to_owned)
            .collect()
    );

    let mut model_wire = super::checked_package_v2_reader::model_owned_package(
        json!({
            "kind": "model",
            "identity": "test/orders",
            "node": "ix://test/orders/Length",
        }),
        &["test/orders"],
    );
    index_fixture_node_ids(&mut model_wire);
    let model = match crate::read_and_account(
        &canonical(&model_wire),
        CheckedPackageReadLimits::bounded(),
        &super::checked_package_v2_reader::model_evidence(&model_wire),
    ) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("model-owned dimension must admit: {other:?}"),
    };
    assert!(matches!(
        &model.graph().node(0).expect("graph position exists").to_owned_wire().body,
        CheckedTerm::Aggregate { members, .. } if members.is_empty()
    ));
}

fn assert_malformed(
    result: Result<NominalBody, Box<filament_contract_model::CheckedPackageRefusal>>,
    at: &str,
) {
    let refusal = result.expect_err("malformed nominal body must refuse");
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some(at)
    );
}

#[trace("TC-048", "TC-058", "FR-038-AC-374")]
#[test]
fn public_constructors_refuse_malformed_members_at_body_relative_pointers() {
    assert_malformed(NominalBody::try_enum(false, vec![]), "/members");
    assert_malformed(
        NominalBody::try_enum(false, vec!["Case".into(), "Case".into()]),
        "/members/1",
    );
    assert_malformed(
        NominalBody::try_enum(false, vec!["bad-case".into()]),
        "/members/0",
    );

    let id = node_id(&json!({"package":"units","path":["Time"],"ordinal":0}));
    assert_malformed(
        NominalBody::try_dimension(
            false,
            vec![DimensionTerm {
                dimension_node_id: id.clone(),
                exponent: "01".into(),
            }],
        ),
        "/terms/0/exponent",
    );
    let invalid_id = CheckedNodeId {
        package: "units".into(),
        path: vec![CheckedNodePathSegment::Node(std::sync::Arc::new(
            CheckedNodeId {
                package: "".into(),
                path: id.path.clone(),
                ordinal: 0,
            },
        ))],
        ordinal: 0,
    };
    assert_malformed(
        NominalBody::try_dimension(
            false,
            vec![DimensionTerm {
                dimension_node_id: invalid_id,
                exponent: "1".into(),
            }],
        ),
        "/terms/0/dimension_node_id",
    );
    let one = CheckedRational {
        numerator: "1".into(),
        denominator: "1".into(),
    };
    let zero = CheckedRational {
        numerator: "0".into(),
        denominator: "1".into(),
    };
    assert_malformed(
        NominalBody::try_unit(
            id.clone(),
            None,
            CheckedRational {
                numerator: "1.5".into(),
                denominator: "1".into(),
            },
            zero.clone(),
        ),
        "/scale/numerator",
    );
    assert_malformed(
        NominalBody::try_unit(
            id.clone(),
            None,
            CheckedRational {
                numerator: "1".into(),
                denominator: "0".into(),
            },
            zero,
        ),
        "/scale/denominator",
    );
    for numerator in ["0", "-1"] {
        assert_malformed(
            NominalBody::try_dimension_equivalence(
                [
                    CheckedDimensionOperand::Local(id.clone()),
                    CheckedDimensionOperand::Local(id.clone()),
                ],
                CheckedRational {
                    numerator: numerator.into(),
                    denominator: "1".into(),
                },
            ),
            "/root_scale/numerator",
        );
    }
    for denominator in ["0", "-1"] {
        assert_malformed(
            NominalBody::try_dimension_equivalence(
                [
                    CheckedDimensionOperand::Local(id.clone()),
                    CheckedDimensionOperand::Local(id.clone()),
                ],
                CheckedRational {
                    numerator: "1".into(),
                    denominator: denominator.into(),
                },
            ),
            "/root_scale/denominator",
        );
    }
    assert!(NominalBody::try_dimension_equivalence(
        [
            CheckedDimensionOperand::Local(id.clone()),
            CheckedDimensionOperand::Local(id)
        ],
        one
    )
    .is_ok());
}

#[trace("TC-048", "FR-038-AC-374")]
#[test]
fn constructed_body_does_not_bypass_package_semantic_admission() {
    let body = NominalBody::try_dimension(true, Vec::new()).expect("closed base dimension body");
    let mut wire = v2_nominal();
    wire["semantic_graph"]["nodes"][3]["body"] =
        serde_json::to_value(CheckedTerm::NominalBody(Box::new(body))).expect("body serializes");
    wire["semantic_graph"]["nodes"][3]["semantic_type"] =
        wire["semantic_graph"]["nodes"][1]["node_id"].clone();
    let refusal = match crate::read_and_account(
        &canonical(&wire),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(&wire),
    ) {
        CheckedPackageV2ReadResult::Refused(refusal) => refusal,
        other => panic!("wrong semantic type must refuse: {other:?}"),
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some("/semantic_graph/nodes/3/semantic_type"),
    );

    let absent = node_id(&json!({"package":"test/families","path":["Absent"],"ordinal":0}));
    let body = NominalBody::try_dimension(
        false,
        vec![DimensionTerm {
            dimension_node_id: absent.clone(),
            exponent: "1".into(),
        }],
    )
    .expect("unresolved reference has a valid body shape");
    let mut wire = v2_nominal();
    wire["semantic_graph"]["nodes"][3]["body"] =
        serde_json::to_value(CheckedTerm::NominalBody(Box::new(body))).expect("body serializes");
    wire["semantic_graph"]["nodes"][3]["dependencies"] = json!([absent]);
    let refusal = match crate::read_and_account(
        &canonical(&wire),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(&wire),
    ) {
        CheckedPackageV2ReadResult::Refused(refusal) => refusal,
        other => panic!("unresolved nominal reference must refuse: {other:?}"),
    };
    assert_eq!(
        refusal.code,
        CheckedPackageRefusalCode::InvalidSemanticGraph,
        "{refusal:?}"
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some("/semantic_graph/nodes/3/body/terms/0/dimension_node_id"),
        "{refusal:?}"
    );
}
