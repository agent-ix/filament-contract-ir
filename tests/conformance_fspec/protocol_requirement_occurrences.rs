// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

use super::{fixtures_dir, read_json_wire};
use filament_contract_model::{
    CheckedPackageEvidence, CheckedPackageReadLimits, CheckedPackageV2, CheckedPackageV2ReadResult,
};
use ix_trace_rs::trace;
use serde_json::{Value, json};

const MEMBER: &str = "protocol_requirement_occurrences";

fn fixture(name: &str) -> Value {
    read_json_wire(&fixtures_dir().join("protocol-requirement-occurrences").join(name))
        .unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn evidence(package: &Value) -> CheckedPackageEvidence {
    let mut evidence = CheckedPackageEvidence::new();
    for feature in package["lock"]["required_features"].as_array().unwrap() {
        evidence.support_feature(feature.as_str().unwrap());
    }
    let domain_path = std::path::PathBuf::from(
        std::env::var_os("FILAMENT_PROTOCOL_OCCURRENCE_DOMAIN")
            .expect("path to the source capture's selected model document"),
    );
    let domain = std::fs::read(&domain_path).unwrap_or_else(|error| {
        panic!("{}: {error}", domain_path.display());
    });
    evidence
        .insert_domain_package_document("test/fill", domain)
        .expect("selected model document");
    evidence
}

fn legacy_package() -> Value {
    let mut package = fixture("same-package.json");
    // These source captures predate the population carrier. Supply the
    // unbounded population of their Cell context at each captured claim.
    let claims = package["temporal_clause_names"].as_array().unwrap();
    let census: Vec<_> = claims
        .iter()
        .map(|claim| {
            json!({
                "clause": claim["declaration"],
                "occurrence": {"role": "claim", "ordinal": claim["occurrence"]},
                "domains": [{"model": "test/fill", "population": "ix://test/fill/cells", "maximum": null}],
            })
        })
        .collect();
    let bounds: Vec<_> = census
        .iter()
        .map(|row| json!({"clause": row["clause"], "occurrence": row["occurrence"], "bounds": []}))
        .collect();
    let checked_terms = package["checked_term_data"].as_object_mut().unwrap();
    checked_terms.insert("clause_population_bounds".into(), json!(bounds));
    checked_terms.insert("clause_population_domains".into(), json!(census));
    package
}

fn admit(package: &Value, evidence: &CheckedPackageEvidence) -> Box<CheckedPackageV2> {
    match CheckedPackageV2::read(
        &super::fixture_support::canonical(package),
        CheckedPackageReadLimits::bounded(),
        evidence,
    ) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("expected strict package admission: {other:?}"),
    }
}

#[test]
#[trace("FSpec-FR-464-AC-29", "FSpec-FR-464-AC-31")]
fn protocol_requirement_occurrences_preserve_authored_temporal_targets() {
    let mut package = legacy_package();
    let evidence = evidence(&package);
    let legacy = admit(&package, &evidence);
    package[MEMBER] = fixture("vectors.json")["valid"]["rows"].clone();
    let current = admit(&package, &evidence);
    assert_eq!(
        current.protocol_activation_relation(),
        legacy.protocol_activation_relation(),
    );
}
