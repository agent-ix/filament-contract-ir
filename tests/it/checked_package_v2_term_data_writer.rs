// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! External writer checks for the optional producer-captured V2 sidecar.

use crate::support::checked_package::{canonical, v2_all_families};
use filament_canonical::{Error, Limits};
use filament_contract_model::{
    encode_checked_package_v2, CheckedCapability, CheckedDiagnosticsV2, CheckedPackageLockV2,
    CheckedPackageSourceCorrespondenceRef, CheckedProbabilisticClaim, CheckedSemanticGraphV2,
    CheckedSourceMapEntry, CheckedTermDataV2,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};

fn encode(
    package: &Value,
    term_data: Option<&CheckedTermDataV2>,
    limits: Limits,
) -> Result<Vec<u8>, Error> {
    let package = &crate::support::checked_package::wire_form(package);
    let lock: CheckedPackageLockV2 =
        serde_json::from_value(package["lock"].clone()).expect("typed lock");
    let graph: CheckedSemanticGraphV2<Value> =
        serde_json::from_value(package["semantic_graph"].clone()).expect("typed graph");
    let source_map: Vec<CheckedSourceMapEntry> =
        serde_json::from_value(package["source_map"].clone()).expect("typed source map");
    let capabilities: Vec<CheckedCapability> =
        serde_json::from_value(package["capability_report"].clone()).expect("typed capabilities");
    let diagnostics: CheckedDiagnosticsV2 =
        serde_json::from_value(package["diagnostics"].clone()).expect("typed diagnostics");
    let temporal_bindings: Option<Vec<filament_contract_model::TemporalBinding>> = package
        .get("temporal_bindings")
        .map(|value| serde_json::from_value(value.clone()).expect("typed temporal bindings"));
    let temporal_clause_names: Option<Vec<filament_contract_model::TemporalClauseName>> = package
        .get("temporal_clause_names")
        .map(|value| serde_json::from_value(value.clone()).expect("typed temporal names"));
    let claim_names: Option<Vec<filament_contract_model::ClaimNameRow>> = package
        .get("claim_names")
        .map(|value| serde_json::from_value(value.clone()).expect("claim names"));

    encode_checked_package_v2(
        package["name"].as_str().expect("package name"),
        &lock,
        &graph,
        CheckedPackageSourceCorrespondenceRef {
            source_map: &source_map,
            refinement_step_rows: None,
        },
        filament_contract_model::CheckedPackageSidecarsRef {
            temporal_clause_names: temporal_clause_names.as_deref(),
            claim_names: claim_names.as_deref(),
            operation_effects: None,
            operation_bodies: None,
            checked_term_data: term_data,
            temporal_bindings: temporal_bindings.as_deref(),
            schedulability_claims: None,
        },
        &capabilities,
        &diagnostics,
        limits,
    )
}

fn empty_term_data() -> CheckedTermDataV2 {
    serde_json::from_value(json!({
        "equality_decisions": [],
        "protocol_locations": [],
        "dispatch_tables": [],
        "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims": []
    }))
    .expect("closed empty sidecar")
}

/// Trace: FR-051-AC-1, FR-051-AC-4, TC-451.
#[trace("FR-051-AC-1", "FR-051-AC-4", "TC-451")]
#[test]
fn absent_and_present_empty_term_data_have_distinct_canonical_bytes() {
    let mut package = v2_all_families();
    package.as_object_mut().unwrap().remove("checked_term_data");
    let absent = encode(&package, None, Limits::new(u64::MAX)).expect("absent sidecar encodes");
    assert_eq!(absent, canonical(&package));

    let empty = empty_term_data();
    let present = encode(&package, Some(&empty), Limits::new(u64::MAX))
        .expect("present empty sidecar encodes");
    let mut expected = package;
    expected["checked_term_data"] = json!({
        "equality_decisions": [],
        "protocol_locations": [],
        "dispatch_tables": [],
        "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims": []
    });
    assert_eq!(present, canonical(&expected));
    assert_ne!(present, absent);
}

/// Trace: FR-051-AC-5, TC-451.
#[trace("FR-051-AC-5", "TC-451")]
#[test]
fn typed_sidecar_preserves_all_arrays_candidate_order_and_byte_ceiling() {
    let package = v2_all_families();
    let node = package["semantic_graph"]["nodes"][0]["node_id"].clone();
    let occurrence = json!({"role": "expression", "ordinal": 0});
    let mut raw = json!({
        "equality_decisions": [{
            "application": node,
            "occurrence": occurrence,
            "term_path": [],
            "operator": "equal",
            "left": {"operand": 0, "source_type": node, "conversion_target": null},
            "right": {"operand": 1, "source_type": node, "conversion_target": null},
            "schedule": "text",
            "units": [],
            "enum_members": []
        }],
        "protocol_locations": [{
            "application": node,
            "occurrence": occurrence,
            "term_ordinal": 0,
            "location": {
                "origin": {"kind": "type_declaration", "name": "Record"},
                "path": [1, 0]
            }
        }],
        "dispatch_tables": [{
            "application": node,
            "occurrence": occurrence,
            "operation": {"declaring": node, "operation": "run"},
            "context": node,
            "candidates": [
                {
                    "selected_operation": {"declaring": node, "operation": "run"},
                    "selection_key": {
                        "owner_effective_type": null,
                        "original": {"package": "example", "node": "Zeta"}
                    },
                    "operation_body": node,
                    "effective_precondition": null
                },
                {
                    "selected_operation": {"declaring": node, "operation": "run"},
                    "selection_key": {
                        "owner_effective_type": null,
                        "original": {"package": "example", "node": "Alpha"}
                    },
                    "operation_body": node,
                    "effective_precondition": node
                }
            ]
        }],
        "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims": []
    });
    let mut second_equality = raw["equality_decisions"][0].clone();
    second_equality["occurrence"]["ordinal"] = json!(1);
    raw["equality_decisions"]
        .as_array_mut()
        .expect("equality array")
        .insert(0, second_equality);
    let mut second_protocol = raw["protocol_locations"][0].clone();
    second_protocol["term_ordinal"] = json!(1);
    raw["protocol_locations"]
        .as_array_mut()
        .expect("protocol array")
        .insert(0, second_protocol);
    let term_data: CheckedTermDataV2 =
        serde_json::from_value(raw.clone()).expect("closed typed sidecar");
    let bytes =
        encode(&package, Some(&term_data), Limits::new(u64::MAX)).expect("typed sidecar encodes");
    let mut expected = package;
    expected["checked_term_data"] = raw;
    assert_eq!(bytes, canonical(&expected));
    let written: Value = serde_json::from_slice(&bytes).expect("canonical JSON");
    assert_eq!(
        written["checked_term_data"]["equality_decisions"][0]["occurrence"]["ordinal"],
        1
    );
    assert_eq!(
        written["checked_term_data"]["protocol_locations"][0]["term_ordinal"],
        1
    );
    assert_eq!(
        written["checked_term_data"]["dispatch_tables"][0]["candidates"][0]["selection_key"]
            ["original"]["node"],
        "Zeta"
    );
    assert_eq!(
        written["checked_term_data"]["dispatch_tables"][0]["candidates"][1]["selection_key"]
            ["original"]["node"],
        "Alpha"
    );
    assert_eq!(
        written["checked_term_data"]["dispatch_tables"][0]["candidates"][0]["selected_operation"],
        json!({"declaring": node, "operation": "run"})
    );

    let exact = u64::try_from(bytes.len()).expect("byte length fits u64");
    assert_eq!(
        encode(&expected, Some(&term_data), Limits::new(exact)).expect("exact byte ceiling"),
        bytes
    );
    assert!(matches!(
        encode(&expected, Some(&term_data), Limits::new(exact - 1)),
        Err(Error::Limit(_))
    ));
}

/// FR-322: a producer-selected IEEE equality schedule survives typed sidecar
/// decoding and canonical V2 emission without being rewritten as a plan.
#[test]
fn float_equality_schedule_roundtrips_in_checked_sidecar() {
    let package = v2_all_families();
    let node = package["semantic_graph"]["nodes"][0]["node_id"].clone();
    let term_data: CheckedTermDataV2 = serde_json::from_value(json!({
        "equality_decisions": [{
            "application": node,
            "occurrence": {"role": "expression", "ordinal": 0},
            "term_path": [],
            "operator": "equal",
            "left": {"operand": 0, "source_type": node, "conversion_target": null},
            "right": {"operand": 1, "source_type": node, "conversion_target": null},
            "schedule": "float",
            "units": [],
            "enum_members": []
        }],
        "protocol_locations": [],
        "dispatch_tables": [],
        "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims": []
    }))
    .expect("float is a checked equality schedule");

    let bytes = encode(&package, Some(&term_data), Limits::new(u64::MAX))
        .expect("float equality sidecar encodes");
    let written: Value = serde_json::from_slice(&bytes).expect("canonical package JSON");
    assert_eq!(
        written["checked_term_data"]["equality_decisions"][0]["schedule"],
        "float"
    );
}

/// Trace: FR-051-AC-4, FR-051-AC-5, TC-451.
#[trace("FR-051-AC-4", "FR-051-AC-5", "TC-451")]
#[test]
fn present_dispatch_table_with_empty_candidates_is_preserved() {
    let package = v2_all_families();
    let node = package["semantic_graph"]["nodes"][0]["node_id"].clone();
    let raw = json!({
        "equality_decisions": [],
        "protocol_locations": [],
        "dispatch_tables": [{
            "application": node,
            "occurrence": {"role": "expression", "ordinal": 0},
            "operation": {"declaring": node, "operation": "run"},
            "context": node,
            "candidates": []
        }],
        "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims": []
    });
    let term_data: CheckedTermDataV2 =
        serde_json::from_value(raw.clone()).expect("closed empty candidate table");
    let bytes = encode(&package, Some(&term_data), Limits::new(u64::MAX))
        .expect("empty candidate table encodes");
    let mut expected = package;
    expected["checked_term_data"] = raw;
    assert_eq!(bytes, canonical(&expected));
    let written: Value = serde_json::from_slice(&bytes).expect("JSON");
    assert_eq!(
        written["checked_term_data"]["dispatch_tables"][0]["candidates"],
        json!([])
    );
}

/// Trace: FR-019-AC-18, FR-051-AC-5, TC-451.
#[trace("FR-019-AC-18", "FR-051-AC-5", "TC-451")]
#[test]
fn public_probabilistic_claim_row_has_exact_typed_canonical_bytes() {
    let package = v2_all_families();
    let declaration =
        serde_json::from_value(package["semantic_graph"]["nodes"][0]["node_id"].clone())
            .expect("typed node id");
    let occurrence =
        serde_json::from_value(json!({"role":"claim", "ordinal":0})).expect("typed occurrence");
    let claim = CheckedProbabilisticClaim {
        declaration,
        occurrence,
    };
    let sidecar = CheckedTermDataV2 {
        probabilistic_claims: vec![claim.clone()],
        ..Default::default()
    };
    let bytes =
        encode(&package, Some(&sidecar), Limits::new(u64::MAX)).expect("typed claim row encodes");
    let mut expected = package;
    expected["checked_term_data"] = json!({
        "equality_decisions": [], "protocol_locations": [], "dispatch_tables": [],
        "clause_population_bounds": [], "clause_population_domains": [], "body_locations": [], "probabilistic_claims": [claim]
    });
    assert_eq!(bytes, canonical(&expected));
}

/// Trace: FR-019-AC-29, FR-051-AC-5, TC-451.
#[trace("FR-019-AC-29", "FR-051-AC-5", "TC-451")]
#[test]
fn non_empty_typed_body_locations_round_trip_through_the_writer() {
    let package = v2_all_families();
    let node = package["semantic_graph"]["nodes"][0]["node_id"].clone();
    let row = |ordinal: u64, up: u64, down: Value| {
        json!({
            "application": node,
            "occurrence": {"role": "expression", "ordinal": 0},
            "term_ordinal": ordinal,
            "location": {
                "origin": {"kind": "function_body", "function": node, "name": "f", "index": 0},
                "up": up,
                "down": down
            }
        })
    };
    let rows = json!([row(0, 0, json!([])), row(1, 0, json!([0, 1]))]);
    let sidecar: CheckedTermDataV2 = serde_json::from_value(json!({
        "equality_decisions": [], "protocol_locations": [], "dispatch_tables": [],
        "clause_population_bounds": [], "clause_population_domains": [], "body_locations": rows, "probabilistic_claims": []
    }))
    .expect("closed typed sidecar");
    assert_eq!(sidecar.body_locations.len(), 2);
    let bytes = encode(&package, Some(&sidecar), Limits::new(u64::MAX)).expect("typed rows encode");
    let written: Value = serde_json::from_slice(&bytes).expect("canonical JSON");
    assert_eq!(written["checked_term_data"]["body_locations"], rows);
    let read_back: CheckedTermDataV2 = serde_json::from_value(written["checked_term_data"].clone())
        .expect("the written sidecar decodes");
    assert_eq!(read_back, sidecar);
}

/// The shared typed sidecar writes the exact occurrence/region associations,
/// and the public strict reader admits the written package without re-selection.
#[trace("TC-495", "FR-038-AC-656", "FR-038-AC-657")]
#[test]
fn tc495_typed_use_location_rows_round_trip_through_the_package_writer() {
    let package = crate::checked_package_v2_use_locations::repeated_formula();
    let sidecar: CheckedTermDataV2 =
        serde_json::from_value(package["checked_term_data"].clone()).unwrap();
    let bytes = encode(&package, Some(&sidecar), Limits::new(u64::MAX)).unwrap();
    let written: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        written["checked_term_data"]["use_locations"],
        package["checked_term_data"]["use_locations"]
    );
    let result = filament_contract_model::CheckedPackageV2::read(
        &bytes,
        filament_contract_model::CheckedPackageReadLimits::bounded(),
        &crate::support::checked_package::evidence_for(&package),
    );
    let filament_contract_model::CheckedPackageV2ReadResult::Admitted(admitted) = result else {
        panic!("typed package must read back: {result:?}")
    };
    assert_eq!(
        admitted.checked_term_data().unwrap().use_locations,
        sidecar.use_locations
    );
}

#[test]
#[trace(
    "TC-495",
    "FR-038-AC-677",
    "FSpec-FR-322-AC-662",
    "FSpec-FR-322-AC-665"
)]
fn tc495_authored_interval_pairs_round_trip_the_shared_writer_and_strict_reader() {
    use filament_contract_model::{CheckedPackageReadLimits, CheckedPackageV2ReadResult};
    let package = v2_all_families();
    let data: CheckedTermDataV2 =
        serde_json::from_value(package["checked_term_data"].clone()).unwrap();
    let bytes = encode(&package, Some(&data), Limits::new(u64::MAX)).unwrap();
    assert_eq!(bytes, canonical(&package));
    let CheckedPackageV2ReadResult::Admitted(admitted) = crate::read_and_account(
        &bytes,
        CheckedPackageReadLimits::bounded(),
        &crate::support::checked_package::evidence_for(&package),
    ) else {
        panic!("typed producer facts admit unchanged")
    };
    let captured: Vec<_> = admitted
        .source_map()
        .iter()
        .flat_map(|entry| entry.temporal_intervals.iter().flatten())
        .collect();
    assert!(!captured.is_empty());
    assert!(captured
        .iter()
        .all(|pair| pair.region != pair.operator_region));
    let declared: Vec<CheckedSourceMapEntry> =
        serde_json::from_value(package["source_map"].clone()).unwrap();
    assert_eq!(admitted.source_map(), declared);
}
