// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Default-feature external consumer of the structural V2 envelope writer.

use crate::checked_package_v2_protocol_body::admitted_object_owned_protocol_families;
use crate::support::checked_package::{
    canonical, evidence_for, settle, v2_all_families, v2_nominal,
};
use filament_canonical::{Error, Limits};
use filament_contract_model::{
    encode_checked_package, AdmissionBinding, CheckedCapability, CheckedDiagnosticsV2, CheckedJson,
    CheckedJsonError, CheckedNodeProjectionV2, CheckedPackageLock, CheckedPackageReadLimits,
    CheckedPackageRefusalCode, CheckedPackageSourceCorrespondenceRef, CheckedPackageV2ReadResult,
    CheckedRefinementStepRowRegion, CheckedSemanticGraphV2, CheckedSourceMapEntry,
    CheckedTermDataV2, CHECKED_PACKAGE,
};
use ix_trace_rs::trace;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

fn typed<T: DeserializeOwned>(value: &Value) -> T {
    serde_json::from_value(value.clone()).expect("typed fixture member")
}

fn encode(value: &Value, limits: Limits) -> Result<Vec<u8>, Error> {
    let value = &crate::support::checked_package::wire_form(value);
    let name = value["name"].as_str().expect("package name");
    let lock: CheckedPackageLock = typed(&value["lock"]);
    let graph: CheckedSemanticGraphV2<Value> = typed(&value["semantic_graph"]);
    let source_map: Vec<CheckedSourceMapEntry> = typed(&value["source_map"]);
    let refinement_step_rows: Option<Vec<CheckedRefinementStepRowRegion>> =
        value.get("refinement_step_rows").map(typed);
    let capabilities: Vec<CheckedCapability> = typed(&value["capability_report"]);
    let diagnostics: CheckedDiagnosticsV2 = typed(&value["diagnostics"]);
    let temporal_bindings: Option<Vec<filament_contract_model::TemporalBinding>> =
        value.get("temporal_bindings").map(typed);
    let temporal_clause_names: Option<Vec<filament_contract_model::TemporalClauseName>> =
        value.get("temporal_clause_names").map(typed);
    let claim_names: Option<Vec<filament_contract_model::ClaimNameRow>> =
        value.get("claim_names").map(typed);
    let checked_term_data: Option<CheckedTermDataV2> = value.get("checked_term_data").map(typed);
    encode_checked_package(
        name,
        &lock,
        &graph,
        CheckedPackageSourceCorrespondenceRef {
            source_map: &source_map,
            refinement_step_rows: refinement_step_rows.as_deref(),
        },
        filament_contract_model::CheckedPackageSidecarsRef {
            temporal_clause_names: temporal_clause_names.as_deref(),
            claim_names: claim_names.as_deref(),
            operation_effects: None,
            operation_bodies: None,
            checked_term_data: checked_term_data.as_ref(),
            temporal_bindings: temporal_bindings.as_deref(),
            schedulability_claims: None,
        },
        &capabilities,
        &diagnostics,
        limits,
    )
}

fn refused(value: &Value) -> CheckedPackageRefusalCode {
    let evidence = evidence_for(value);
    match crate::read_and_account(
        &canonical(value),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    ) {
        CheckedPackageV2ReadResult::Refused(refusal) => refusal.code,
        other => panic!("expected refusal, got {other:?}"),
    }
}

/// Trace: FR-038-AC-492, TC-048.
#[trace("FR-038-AC-492", "TC-048")]
#[test]
fn admission_binding_identifies_clones_but_not_equal_independent_reads() {
    let value = v2_nominal();
    let bytes = canonical(&value);
    let evidence = evidence_for(&value);
    let read =
        || match crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("nominal package must admit: {other:?}"),
        };

    let first = read();
    let first_clone = first.clone();
    let binding: AdmissionBinding = first.admission_binding();
    let binding_clone = binding.clone();
    assert!(first.retains(&binding));
    assert!(first_clone.retains(&binding));
    assert!(first.retains(&binding_clone));
    assert!(first_clone.retains(&first_clone.admission_binding()));

    let second = read();
    let second_binding = second.admission_binding();
    assert_eq!(first.graph(), second.graph());
    assert!(!first.retains(&second_binding));
    assert!(!second.retains(&binding));
    assert!(second.retains(&second_binding));
}

/// Trace: FR-064-AC-1, FR-064-AC-6, TC-946.
#[trace("FR-064-AC-1", "FR-064-AC-6")]
#[test]
fn typed_writer_round_trips_protocol_clause_owner_model() {
    let mut value = admitted_object_owned_protocol_families();
    settle(&mut value);
    let evidence = evidence_for(&value);
    let first = match crate::read_and_account(
        &canonical(&value),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    ) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("owner-bearing fixture must admit: {other:?}"),
    };
    let clause = first
        .graph()
        .nodes()
        .find(|node| {
            node.node_tag().as_ref() == "protocol"
                && node.semantic_form().as_ref() == "protocol_clause"
        })
        .map(|node| node.to_owned_wire())
        .expect("protocol clause");
    let owner = clause.owner_model.as_ref().expect("exact owner edge");
    assert!(clause.dependencies.contains(owner));
    assert_eq!(
        CheckedNodeProjectionV2::from(&clause).owner_model.as_ref(),
        Some(owner)
    );

    let bytes = encode(&value, Limits::new(u64::MAX)).expect("typed writer");
    let written: Value = serde_json::from_slice(&bytes).expect("encoded JSON");
    let written_clause = written["semantic_graph"]["nodes"]
        .as_array()
        .expect("graph nodes")
        .iter()
        .find(|node| node["node_id"] == serde_json::to_value(&clause.node_id).expect("id"))
        .expect("written clause");
    assert_eq!(
        written_clause["owner_model"],
        serde_json::to_value(owner).expect("owner")
    );
    let second =
        match crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence) {
            CheckedPackageV2ReadResult::Admitted(package) => package,
            other => panic!("encoded owner-bearing fixture must admit: {other:?}"),
        };
    assert_eq!(second.name(), first.name());
    assert_eq!(second.graph(), first.graph());
    assert_eq!(
        second
            .graph()
            .nodes()
            .find(|node| *node.node_id == clause.node_id)
            .map(|node| node.to_owned_wire())
            .expect("clause")
            .node_id,
        clause.node_id
    );
}

/// Trace: FR-051-AC-1, FR-051-AC-2, TC-451.
#[trace("TC-451", "FR-051-AC-1")]
#[test]
fn typed_envelope_has_exact_members_and_canonical_boundaries() {
    let value = v2_all_families();
    let bytes = encode(&value, Limits::new(u64::MAX)).expect("valid typed members encode");
    assert_eq!(bytes, canonical(&value));
    let encoded: Value = serde_json::from_slice(&bytes).expect("JSON object");
    let members = encoded.as_object().expect("envelope object");
    assert_eq!(members.len(), 11);
    assert_eq!(
        members["accounting_identity"],
        filament_contract_model::ACCOUNTING_IDENTITY
    );
    assert_eq!(members["contract_version"], CHECKED_PACKAGE);
    assert_eq!(members["name"], value["name"]);
    assert_eq!(
        members.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "accounting_identity",
            "capability_report",
            "checked_term_data",
            "contract_version",
            "diagnostics",
            "lock",
            "name",
            "semantic_graph",
            "source_map",
            "temporal_bindings",
            "temporal_clause_names"
        ]
    );
    let length = u64::try_from(bytes.len()).expect("byte length fits u64");
    assert_eq!(
        encode(&value, Limits::new(length)).expect("exact ceiling"),
        bytes
    );
    assert!(matches!(
        encode(&value, Limits::new(length - 1)),
        Err(Error::Limit(_))
    ));

    let mut invalid = value.clone();
    invalid["diagnostics"]["entries"] = json!([{
        "stage": "package_read", "code": "invalid_package", "cause_tag": "invalid-value",
        "details": [9_007_199_254_740_993_u64], "loci": []
    }]);
    // A detail is held as a handle into a canonical document, so the encoder's
    // refusal of an integer past 2^53 is the refusal to hold it, at
    // construction rather than at encode (FR-038 "The `CheckedJson` payload
    // type"); the wire never carries such an integer (it reads as
    // `noncanonical_wire`).
    assert!(matches!(
        CheckedJson::from_serializable(&json!(9_007_199_254_740_993_u64)),
        Err(CheckedJsonError::Encode(
            Error::IntegerMagnitudeAboveMaximum(9_007_199_254_740_993)
        ))
    ));
    assert!(
        serde_json::from_value::<CheckedDiagnosticsV2>(invalid["diagnostics"].clone()).is_err()
    );

    let mut empty_name = value;
    empty_name["name"] = json!("");
    assert_eq!(
        refused(&empty_name),
        CheckedPackageRefusalCode::MalformedWire
    );
}

/// Trace: FR-051-AC-4, TC-451.
#[trace("TC-451")]
#[test]
fn borrowed_writer_preserves_body_values_order_and_optional_rows() {
    for mut value in [v2_all_families(), v2_nominal()] {
        let nodes = value["semantic_graph"]["nodes"].as_array().expect("nodes");
        assert!(!nodes.is_empty());
        assert!(nodes.iter().any(|node| !node["occurrences"]
            .as_array()
            .expect("occurrences")
            .is_empty()));
        let bytes = encode(&value, Limits::new(u64::MAX)).expect("typed encode");
        assert_eq!(bytes, canonical(&value));
        let written: Value = serde_json::from_slice(&bytes).expect("JSON");
        assert_eq!(
            written["semantic_graph"]["nodes"],
            value["semantic_graph"]["nodes"]
        );

        value["semantic_graph"]["nodes"][0]["body"] = json!({});
        assert_eq!(
            encode(&value, Limits::new(u64::MAX)).expect("empty body"),
            canonical(&value)
        );
        let mut nested = json!([null, true, -9_007_199_254_740_992_i64]);
        for _ in 0..48 {
            nested = json!({"child": nested});
        }
        value["semantic_graph"]["nodes"][0]["body"] = nested;
        let changed = encode(&value, Limits::new(u64::MAX)).expect("nested body");
        assert_eq!(changed, canonical(&value));
        let exact = u64::try_from(changed.len()).expect("length");
        assert_eq!(encode(&value, Limits::new(exact)).expect("exact"), changed);
        assert!(matches!(
            encode(&value, Limits::new(exact - 1)),
            Err(Error::Limit(_))
        ));
    }

    let mut optional = v2_all_families();
    let first = optional["source_map"][0].clone();
    optional["refinement_step_rows"] = json!([{
        "node_id": first["node_id"], "ordinal": 0,
        "region": first["regions"][0],
    }]);
    let bytes = encode(&optional, Limits::new(u64::MAX)).expect("optional rows");
    assert_eq!(bytes, canonical(&optional));
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).expect("JSON")["refinement_step_rows"],
        optional["refinement_step_rows"]
    );
}

/// Trace: FR-051-AC-3, TC-451.
#[trace("TC-451")]
#[test]
fn structural_package_round_trips_and_closed_envelope_refuses_mutations() {
    let value = v2_all_families();
    let evidence = evidence_for(&value);
    let bytes = encode(&value, Limits::new(u64::MAX)).expect("typed encode");
    assert!(matches!(
        crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence),
        CheckedPackageV2ReadResult::Admitted(_)
    ));
    let mut missing = value.clone();
    missing
        .as_object_mut()
        .expect("object")
        .remove("diagnostics");
    assert_eq!(refused(&missing), CheckedPackageRefusalCode::MalformedWire);
    let mut unknown = value.clone();
    unknown["future"] = json!(true);
    assert_eq!(refused(&unknown), CheckedPackageRefusalCode::UnknownMember);
    let text = std::str::from_utf8(&bytes).expect("UTF-8");
    let duplicate = format!(
        "{{\"name\":\"{}\",{}",
        value["name"].as_str().expect("name"),
        &text[1..]
    );
    assert!(matches!(
        crate::read_and_account(duplicate.as_bytes(), CheckedPackageReadLimits::bounded(), &evidence),
        CheckedPackageV2ReadResult::Refused(refusal) if refusal.code == CheckedPackageRefusalCode::DuplicateMember
    ));
}

/// Trace: FR-038-AC-688, TC-048.
#[trace("FR-038-AC-688", "TC-048")]
#[test]
fn retired_accounting_policy_is_unknown_member_at_its_root_pointer() {
    let mut retired_accounting_member = v2_all_families();
    retired_accounting_member["accounting_policy"] = json!("filament.value.accounting/v2");
    let retired_evidence = evidence_for(&retired_accounting_member);
    let retired_result = crate::read_and_account(
        &canonical(&retired_accounting_member),
        CheckedPackageReadLimits::bounded(),
        &retired_evidence,
    );
    let CheckedPackageV2ReadResult::Refused(retired_refusal) = retired_result else {
        panic!("retired accounting_policy member must be refused");
    };
    assert_eq!(
        retired_refusal.code,
        CheckedPackageRefusalCode::UnknownMember
    );
    assert_eq!(
        retired_refusal.loci[0].path.as_ref().map(|path| path.as_str()),
        Some("/accounting_policy")
    );

    let mut missing_identity = v2_all_families();
    missing_identity
        .as_object_mut()
        .expect("package object")
        .remove("accounting_identity");
    assert_eq!(
        refused(&missing_identity),
        CheckedPackageRefusalCode::MalformedWire
    );

    let mut foreign_identity = v2_all_families();
    foreign_identity["accounting_identity"] = json!("filament.value.accounting/v1");
    assert_eq!(
        refused(&foreign_identity),
        CheckedPackageRefusalCode::MalformedWire
    );
}
