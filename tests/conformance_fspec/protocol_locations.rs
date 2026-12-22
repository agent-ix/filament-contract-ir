// SPDX-License-Identifier: AGPL-3.0-or-later
//! Instantiate FSpec's symbolic protocol-location vectors in an admitted graph.
//! Vector origin/path/term facts remain authoritative owner data, read in place.

use crate::fixture_support::{canonical, evidence_for, refresh_identity};
use filament_contract_model::{
    CheckedNodeId, CheckedOccurrence, CheckedPackageReadLimits, CheckedPackageRefusalCause,
    CheckedPackageRefusalCode, CheckedPackageV2, CheckedPackageV2ReadResult,
};
use filament_contract_model::{
    CheckedProtocolLocationBoundedError, CheckedProtocolLocationReadError,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

fn vectors() -> Value {
    let root = PathBuf::from(
        std::env::var_os("FILAMENT_SPECIFICATION_DIR")
            .expect("FILAMENT_SPECIFICATION_DIR must select the owning FSpec vector checkout"),
    );
    let path = root.join("proposals/checked-package-v2/checked-term-data-vectors.json");
    serde_json::from_slice(&fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
        .unwrap()
}
fn positive(id: &str) -> Value {
    let mut row = vectors()["positive"]["protocol_locations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .expect("published FSpec vector")
        .clone();
    row.as_object_mut().unwrap().remove("id");
    row
}
#[path = "../it/support/fspec_protocol_location_inputs.rs"]
mod inputs;
use inputs::{fixture, published_leaf_fixture};

fn read(wire: &Value) -> CheckedPackageV2ReadResult {
    crate::read_and_account(
        &canonical(wire),
        CheckedPackageReadLimits::bounded(),
        &evidence_for(wire),
    )
}
fn admitted(wire: &Value) -> Box<CheckedPackageV2> {
    match read(wire) {
        CheckedPackageV2ReadResult::Admitted(p) => p,
        other => panic!("protocol fixture must admit: {other:?}"),
    }
}

fn bounded_location<'a>(
    package: &'a CheckedPackageV2,
    application: &CheckedNodeId,
    occurrence: &CheckedOccurrence,
    term_ordinal: u64,
) -> Result<
    &'a filament_contract_model::CheckedProtocolSemanticLocation,
    CheckedProtocolLocationBoundedError,
> {
    let bounds = filament_exact::Bounds::new(
        filament_exact::Limits::default(),
        filament_exact::Cancel::new(),
    );
    let storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
    package.protocol_location_bounded(application, occurrence, term_ordinal, &bounds, &storage)
}

#[test]
#[trace("TC-058", "TC-048", "FR-354-AC-9", "FR-038-AC-448")]
fn every_published_protocol_location_vector_runs_through_the_strict_reader() {
    let all = vectors();
    let positives = all["positive"]["protocol_locations"].as_array().unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for selected in positives {
        let id = selected["id"].as_str().unwrap();
        assert!(id.starts_with("PL-"));
        assert!(seen.insert(id));
        // A child is a positive within its published captured group, including predecessors.
        let rows = positives
            .iter()
            .filter(|row| {
                row["application"] == selected["application"]
                    && row["occurrence"] == selected["occurrence"]
                    && row["term_ordinal"].as_u64() <= selected["term_ordinal"].as_u64()
            })
            .map(|row| {
                let mut value = row.clone();
                value.as_object_mut().unwrap().remove("id");
                value
            })
            .collect();
        let (wire, position) = fixture(rows);
        let package = admitted(&wire);
        let node = &package
            .graph()
            .node(position)
            .expect("graph position exists");
        let row = bounded_location(
            &package,
            &node.node_id,
            &node.occurrences()[0],
            selected["term_ordinal"].as_u64().unwrap(),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&row.location).unwrap(),
            selected["location"],
            "{id}"
        );
        println!("{id}: admitted; exact captured location retained");
    }
    for category in ["schema_invalid", "reader_refusals"] {
        for vector in all[category]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["id"].as_str().is_some_and(|id| id.starts_with("PL-")))
        {
            let id = vector["id"].as_str().unwrap();
            assert!(seen.insert(id));
            let rows = vector["value"]
                .as_array()
                .cloned()
                .unwrap_or_else(|| vec![vector["value"].clone()]);
            let wire = if id.starts_with("PL-R3-") {
                published_leaf_fixture(vector)
            } else {
                fixture(rows).0
            };
            let result = read(&wire);
            let CheckedPackageV2ReadResult::Refused(refusal) = result else {
                panic!("{id} must refuse: {result:?}");
            };
            assert_eq!(
                serde_json::to_value(refusal.code).unwrap(),
                vector["expected_code"],
                "{id}"
            );
            if let Some(cause) = vector.get("expected_cause") {
                assert_eq!(serde_json::to_value(refusal.cause).unwrap(), *cause, "{id}");
            }
            assert_eq!(
                refusal.loci[0].path.as_ref().unwrap().as_str(),
                vector["locus"].as_str().unwrap(),
                "{id}"
            );
            println!(
                "{id}: refused {:?} {:?} at {}",
                refusal.code,
                refusal.cause,
                refusal.loci[0].path.as_ref().unwrap()
            );
        }
    }
    assert_eq!(
        seen,
        std::collections::BTreeSet::from([
            "PL-01-root",
            "PL-02-child",
            "PL-03-declaration",
            "PL-04-case-guard",
            "PL-04b-case-guard-shared",
            "PL-05-related-end",
            "PL-05b-related-end-shared",
            "PL-S1-unknown-origin",
            "PL-R1-duplicate-term",
            "PL-R2-missing-term-mapping",
            "PL-R3-leaf-literal",
            "PL-R3-leaf-local",
            "PL-R3-leaf-reference",
            "PL-R3-leaf-copies-enclosing-location",
        ])
    );
}

#[test]
#[trace("TC-048", "FR-038-AC-449")]
fn published_leaf_graphs_keep_their_application_location_admissible() {
    let all = vectors();
    for vector in all["reader_refusals"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| {
            row["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("PL-R3-"))
        })
    {
        let id = vector["id"].as_str().unwrap();
        let graph_application = vector["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["node_tag"] == "expression" && node["body"]["term"] == "application")
            .expect("published graph contains an application");
        let row = vector["value"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["application"] == graph_application["node_id"])
            .unwrap_or_else(|| &vector["value"][0]);
        let mut application_row = row.clone();
        application_row["application"] = graph_application["node_id"].clone();
        application_row["occurrence"] = graph_application["occurrences"][0].clone();
        let mut application_vector = vector.clone();
        application_vector["value"] = json!([application_row]);
        let wire = published_leaf_fixture(&application_vector);
        let position = wire["semantic_graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .position(|node| {
                node["node_id"] == wire["checked_term_data"]["protocol_locations"][0]["application"]
            })
            .unwrap();
        let package = admitted(&wire);
        let application = &package
            .graph()
            .node(position)
            .expect("graph position exists");
        assert!(
            bounded_location(
                &package,
                &application.node_id,
                &application.occurrences()[0],
                0
            )
            .is_ok(),
            "{id}: published application row must remain admissible"
        );
    }
}

#[test]
#[trace("TC-058", "FR-354-AC-9")]
fn witnessed_interior_gap_refuses_and_new_occurrence_restarts_at_zero() {
    let mut child = positive("PL-02-child");
    child["term_ordinal"] = json!(2);
    let (gap, _) = fixture(vec![positive("PL-01-root"), child]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&gap) else {
        panic!("ordinal two witnesses missing ordinal one");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        "/checked_term_data/protocol_locations"
    );

    let (mut wire, position) = fixture(vec![positive("PL-01-root"), positive("PL-03-declaration")]);
    let node = &mut wire["semantic_graph"]["nodes"][position];
    let application = node["node_id"].clone();
    let mut occurrence = node["occurrences"][0].clone();
    occurrence["ordinal"] = json!(1);
    node["occurrences"]
        .as_array_mut()
        .unwrap()
        .push(occurrence.clone());
    let mut source = wire["source_map"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["node_id"] == application && entry["ordinal"] == 0)
        .unwrap()
        .clone();
    source["ordinal"] = json!(1);
    wire["source_map"].as_array_mut().unwrap().push(source);
    wire["checked_term_data"]["protocol_locations"][1]["occurrence"] = occurrence;
    refresh_identity(&mut wire);
    let package = admitted(&wire);
    let node = &package
        .graph()
        .node(position)
        .expect("graph position exists");
    for occurrence in node.occurrences() {
        let row = bounded_location(&package, &node.node_id, occurrence, 0).unwrap();
        assert_eq!(&row.occurrence, occurrence);
        assert_eq!(row.term_ordinal, 0);
    }
}

#[test]
#[trace("TC-058", "FR-354-AC-9")]
fn published_locations_preserve_distinct_semantic_terms_on_one_application() {
    let originals = [positive("PL-01-root"), positive("PL-02-child")];
    let (wire, position) = fixture(originals.to_vec());
    let package = admitted(&wire);
    let node = &package
        .graph()
        .node(position)
        .expect("graph position exists");
    let occurrence = &node.occurrences()[0];
    let first = bounded_location(&package, &node.node_id, occurrence, 0).unwrap();
    let second = bounded_location(&package, &node.node_id, occurrence, 1).unwrap();
    assert_eq!(
        serde_json::to_value(&first.location).unwrap(),
        originals[0]["location"]
    );
    assert_eq!(
        serde_json::to_value(&second.location).unwrap(),
        originals[1]["location"]
    );
    assert_ne!(first.location, second.location);
    assert_eq!(first.application, second.application);
    assert_eq!(first.occurrence, second.occurrence);
    assert_eq!(second.term_ordinal, 1);
    assert!(std::ptr::eq(
        first,
        bounded_location(&package, &node.node_id, occurrence, 0).unwrap()
    ));
    assert_eq!(
        bounded_location(&package, &node.node_id, occurrence, 2),
        Err(CheckedProtocolLocationBoundedError::Refused(
            CheckedProtocolLocationReadError::Missing
        ))
    );
}

#[test]
#[trace("TC-058", "FR-354-AC-9")]
fn published_named_type_origin_is_returned_without_source_region_inference() {
    let original = positive("PL-03-declaration");
    let (wire, position) = fixture(vec![original.clone()]);
    let package = admitted(&wire);
    let node = &package
        .graph()
        .node(position)
        .expect("graph position exists");
    let row = bounded_location(&package, &node.node_id, &node.occurrences()[0], 0).unwrap();
    assert_eq!(
        serde_json::to_value(&row.location).unwrap(),
        original["location"]
    );
}

#[test]
#[trace("TC-058", "FR-354-AC-9")]
fn published_duplicate_term_key_refuses_at_the_second_captured_row() {
    let all = vectors();
    let vector = all["reader_refusals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "PL-R1-duplicate-term")
        .unwrap();
    let (wire, _) = fixture(vector["value"].as_array().unwrap().clone());
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wire) else {
        panic!("duplicate term must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::ConflictingDefinition)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().to_string(),
        vector["locus"].as_str().unwrap()
    );
}

#[test]
#[trace("TC-058", "FR-354-AC-9")]
fn missing_selected_mapping_is_not_substituted_by_a_sibling_term() {
    let all = vectors();
    let vector = all["reader_refusals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "PL-R2-missing-term-mapping")
        .unwrap();
    let (wire, _) = fixture(vector["value"].as_array().unwrap().clone());
    let result = read(&wire);
    let CheckedPackageV2ReadResult::Refused(refusal) = result else {
        panic!("FSpec missing-term vector requires its recorded refusal, got {result:?}");
    };
    assert_eq!(
        serde_json::to_value(refusal.code).unwrap(),
        vector["expected_code"]
    );
    assert_eq!(
        serde_json::to_value(refusal.cause).unwrap(),
        vector["expected_cause"]
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        vector["locus"].as_str().unwrap()
    );
}

#[test]
#[trace("TC-058", "FR-354-AC-9")]
fn foreign_application_missing_occurrence_and_non_application_each_refuse() {
    let (wire, position) = fixture(vec![positive("PL-01-root")]);
    let mut foreign = wire.clone();
    foreign["checked_term_data"]["protocol_locations"][0]["application"]["package"] =
        json!("foreign");
    assert!(matches!(
        read(&foreign),
        CheckedPackageV2ReadResult::Refused(_)
    ));
    let mut wrong_occurrence = wire.clone();
    wrong_occurrence["checked_term_data"]["protocol_locations"][0]["occurrence"]["ordinal"] =
        json!(999);
    assert!(matches!(
        read(&wrong_occurrence),
        CheckedPackageV2ReadResult::Refused(_)
    ));
    let mut non_application = wire.clone();
    let other = wire["semantic_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .find(|(i, n)| *i != position && n["body"]["term"] != "application")
        .unwrap()
        .1;
    non_application["checked_term_data"]["protocol_locations"][0]["application"] =
        other["node_id"].clone();
    assert!(matches!(
        read(&non_application),
        CheckedPackageV2ReadResult::Refused(_)
    ));
}

#[test]
#[trace("TC-058", "FR-354-AC-9")]
fn unknown_origin_and_noncanonical_child_ordinals_never_admit() {
    let all = vectors();
    let vector = all["schema_invalid"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "PL-S1-unknown-origin")
        .unwrap();
    let (wire, _) = fixture(vec![vector["value"].clone()]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wire) else {
        panic!("unknown origin must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
    for ordinal in [
        json!(9007199254740992_u64),
        json!("01"),
        json!("9007199254740991"),
        json!("-1"),
    ] {
        let (mut wire, _) = fixture(vec![positive("PL-01-root"), positive("PL-02-child")]);
        let _ = admitted(&wire);
        wire["checked_term_data"]["protocol_locations"][1]["location"]["path"][0] = ordinal;
        let CheckedPackageV2ReadResult::Refused(refusal) = read(&wire) else {
            panic!("noncanonical child ordinal must refuse");
        };
        assert_eq!(refusal.code, CheckedPackageRefusalCode::MalformedWire);
    }
}

#[test]
#[trace("TC-058", "FR-354-AC-9")]
fn bounded_read_returns_complete_path_and_preserves_kernel_stop() {
    let (wire, position) = fixture(vec![positive("PL-01-root"), positive("PL-02-child")]);
    let package = admitted(&wire);
    let node = &package
        .graph()
        .node(position)
        .expect("graph position exists");
    assert!(bounded_location(&package, &node.node_id, &node.occurrences()[0], 1).is_ok());
    let cancelled = filament_exact::Bounds::new(
        filament_exact::Limits::default(),
        filament_exact::Cancel::new(),
    );
    cancelled
        .cancel()
        .cancel(filament_exact::CancelCause::Requested);
    let storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
    assert!(matches!(
        package.protocol_location_bounded(
            &node.node_id,
            &node.occurrences()[0],
            1,
            &cancelled,
            &storage,
        ),
        Err(CheckedProtocolLocationBoundedError::Stopped(
            filament_exact::Stop::Cancelled {
                cause: filament_exact::CancelCause::Requested
            }
        ))
    ));
    let absent = CheckedOccurrence {
        ordinal: 999,
        ..node.occurrences()[0].clone()
    };
    assert_eq!(
        bounded_location(&package, &node.node_id, &absent, 0),
        Err(CheckedProtocolLocationBoundedError::Refused(
            CheckedProtocolLocationReadError::Missing
        ))
    );
}

#[test]
#[trace("TC-058", "FR-354-AC-9")]
fn absent_capture_and_present_empty_capture_have_distinct_typed_reads() {
    let (mut wire, position) = fixture(Vec::new());
    let empty = admitted(&wire);
    let node = &empty.graph().node(position).expect("graph position exists");
    assert_eq!(
        bounded_location(&empty, &node.node_id, &node.occurrences()[0], 0),
        Err(CheckedProtocolLocationBoundedError::Refused(
            CheckedProtocolLocationReadError::Missing
        ))
    );
    wire.as_object_mut().unwrap().remove("checked_term_data");
    let absent = admitted(&wire);
    let node = &absent
        .graph()
        .node(position)
        .expect("graph position exists");
    assert_eq!(
        bounded_location(&absent, &node.node_id, &node.occurrences()[0], 0),
        Err(CheckedProtocolLocationBoundedError::Refused(
            CheckedProtocolLocationReadError::Unavailable
        ))
    );
}

#[test]
#[trace("TC-058", "FR-354-AC-9")]
fn valid_large_child_indices_remain_exact_canonical_owner_values() {
    let (mut wire, position) = fixture(vec![positive("PL-01-root"), positive("PL-02-child")]);
    wire["checked_term_data"]["protocol_locations"][1]["location"]["path"] = json!([
        9007199254740991_u64,
        "9007199254740992",
        "18446744073709551616"
    ]);
    let package = admitted(&wire);
    let node = &package
        .graph()
        .node(position)
        .expect("graph position exists");
    let row = bounded_location(&package, &node.node_id, &node.occurrences()[0], 1).unwrap();
    assert_eq!(
        serde_json::to_value(&row.location).unwrap()["path"],
        json!([
            9007199254740991_u64,
            "9007199254740992",
            "18446744073709551616"
        ])
    );
}

#[test]
#[trace("TC-058", "FR-354-AC-9")]
fn reversed_distinct_term_keys_refuse_at_the_first_out_of_order_row() {
    let (wire, _) = fixture(vec![positive("PL-02-child"), positive("PL-01-root")]);
    let CheckedPackageV2ReadResult::Refused(refusal) = read(&wire) else {
        panic!("reversed distinct keys must refuse");
    };
    assert_eq!(refusal.code, CheckedPackageRefusalCode::InvalidPackage);
    assert_eq!(
        refusal.cause,
        Some(CheckedPackageRefusalCause::InvalidValue)
    );
    assert_eq!(
        refusal.loci[0].path.as_ref().unwrap().as_str(),
        "/checked_term_data/protocol_locations/1"
    );
}
