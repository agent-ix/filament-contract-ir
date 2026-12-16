// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

use super::{fixtures_dir, read_json_wire};
use filament_contract_model::{
    with_native_budget_observer, CheckedPackageEvidence, CheckedPackageReadLimits,
    CheckedPackageRefusal, CheckedPackageV2, CheckedPackageV2BudgetedReadResult,
    CheckedPackageV2ReadResult, CheckedProtocolRefusalDetail, NativeBudgetEvent,
    NativeBudgetResource, NativeJoinBudget, NativeJoinLocusSource, PackageReadStage,
};
use ix_trace_rs::trace;
use serde_json::{json, Value};

const MEMBER: &str = "protocol_requirement_occurrences";

fn fixture(name: &str) -> Value {
    read_json_wire(
        &fixtures_dir()
            .join("protocol-requirement-occurrences")
            .join(name),
    )
    .unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn evidence(package: &Value) -> CheckedPackageEvidence {
    let mut evidence = CheckedPackageEvidence::new();
    for feature in package["lock"]["required_features"].as_array().unwrap() {
        evidence.support_feature(feature.as_str().unwrap());
    }
    let domain_path = super::proposal_dir_of(&fixtures_dir())
        .join("../conformance-corpus-v1/fixtures/inputs/V1-PROT-019-positive/source/model.json");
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
    match read(package, evidence) {
        CheckedPackageV2ReadResult::Admitted(package) => package,
        other => panic!("expected strict package admission: {other:?}"),
    }
}

fn read(package: &Value, evidence: &CheckedPackageEvidence) -> CheckedPackageV2ReadResult {
    CheckedPackageV2::read(
        &super::fixture_support::canonical(package),
        CheckedPackageReadLimits::bounded(),
        evidence,
    )
}

fn refuse(
    package: &Value,
    evidence: &CheckedPackageEvidence,
    label: &str,
) -> CheckedPackageRefusal {
    match read(package, evidence) {
        CheckedPackageV2ReadResult::Refused(refusal) => refusal,
        other => panic!("{label}: expected strict package refusal, got {other:?}"),
    }
}

#[test]
#[trace("FSpec-FR-464-AC-29", "FSpec-FR-464-AC-31")]
fn protocol_requirement_occurrences_preserve_authored_temporal_targets() {
    let mut package = legacy_package();
    let evidence = evidence(&package);
    let legacy = admit(&package, &evidence);
    assert!(legacy.protocol_requirement_occurrences().is_err());
    package[MEMBER] = fixture("vectors.json")["valid"]["rows"].clone();
    let current = admit(&package, &evidence);
    assert_eq!(
        current.protocol_activation_relation(),
        legacy.protocol_activation_relation(),
    );
    let rows: Vec<_> = current
        .protocol_requirement_occurrences()
        .unwrap()
        .collect();
    assert_eq!(current.protocol_activation_relation().len(), 3);
    assert_eq!(
        rows.iter()
            .map(|view| (
                view.temporal_name.name.as_ref(),
                view.row.requirement_position,
                view.row.temporal_declaration_position,
                view.row.temporal_occurrence.ordinal,
            ))
            .collect::<Vec<_>>(),
        [
            ("Due", 0, 1, 0),
            ("Twin", 2, 2, 1),
            ("Earlier", 0, 0, 0),
            ("Due", 1, 1, 0)
        ],
    );
    assert_eq!(rows[0].row.required_temporal, rows[1].row.required_temporal);
    assert_ne!(rows[0].temporal_source, rows[1].temporal_source);
    assert_eq!(rows[0].temporal_source, rows[3].temporal_source);
    for row in rows {
        assert_eq!(row.row.protocol, row.protocol_source.node_id);
        assert_eq!(row.row.protocol_occurrence.role, row.protocol_source.role);
        assert_eq!(
            row.row.protocol_occurrence.ordinal,
            row.protocol_source.ordinal
        );
        assert_eq!(row.row.required_temporal, row.temporal_source.node_id);
        assert_eq!(row.row.temporal_occurrence.role, row.temporal_source.role);
        assert_eq!(
            row.row.temporal_occurrence.ordinal,
            row.temporal_source.ordinal
        );
        for region in &row.temporal_source.regions {
            let declaration = &row.temporal_name.declaration_region;
            assert_eq!(region.source, declaration.source);
            assert!(declaration.start <= region.start && region.end <= declaration.end);
        }
    }
}

#[test]
#[trace("FSpec-FR-464-AC-30", "FSpec-FR-464-AC-31")]
fn protocol_requirement_occurrences_refuse_the_published_mutations() {
    let mut package = legacy_package();
    let evidence = evidence(&package);
    let vectors = fixture("vectors.json");
    let cases = vectors["refusals"]
        .as_array()
        .expect("published reader vectors");
    assert_eq!(cases.len(), 11);
    for case in cases {
        let label = case["name"].as_str().unwrap();
        package[MEMBER] = case["rows"].clone();
        let refusal = refuse(&package, &evidence, label);
        assert_eq!(
            super::code_word(refusal.code),
            case["expect"]["code"],
            "{label}"
        );
        assert_eq!(
            super::cause_word(refusal.cause.unwrap()),
            case["expect"]["cause"],
            "{label}"
        );
        assert_eq!(
            refusal.loci[0].path.as_ref().unwrap().as_str(),
            case["expect"]["pointer"],
            "{label}"
        );
        if label == "missing-structural-target" {
            let Some(CheckedProtocolRefusalDetail::RequirementCoverage {
                protocol,
                occurrence,
                required_temporal,
            }) = refusal.protocol_detail.as_deref()
            else {
                panic!("{label}: missing exact coverage detail");
            };
            let positive = &vectors["valid"]["rows"][2]; // Other → Earlier
            assert_eq!(
                serde_json::to_value(protocol).unwrap(),
                positive["protocol"]
            );
            assert_eq!(
                serde_json::to_value(occurrence).unwrap(),
                positive["protocol_occurrence"]
            );
            assert_eq!(
                serde_json::to_value(required_temporal).unwrap(),
                positive["required_temporal"]
            );
        }
    }
}

#[test]
#[trace("FSpec-FR-464-AC-28", "FSpec-FR-464-AC-30")]
fn protocol_requirement_occurrences_distinguish_shape_conflicts_and_order() {
    let mut package = legacy_package();
    let evidence = evidence(&package);
    let valid = fixture("vectors.json")["valid"]["rows"].clone();
    let invalid_shape = |package: &Value| {
        let refusal = refuse(package, &evidence, "carrier shape");
        assert_eq!(super::code_word(refusal.code), "malformed_wire");
        assert!(refusal.loci[0]
            .path
            .as_ref()
            .unwrap()
            .as_str()
            .starts_with("/protocol_requirement_occurrences"));
    };
    for value in [Value::Null, json!({}), json!([{}])] {
        package[MEMBER] = value;
        invalid_shape(&package);
    }
    for value in [json!(-1), json!(0.5), json!("1")] {
        package[MEMBER] = valid.clone();
        package[MEMBER][0]["requirement_position"] = value;
        invalid_shape(&package);
    }
    package[MEMBER] = valid.clone();
    package[MEMBER][0]["extra"] = json!(false);
    invalid_shape(&package);

    let assert_refusal = |package: &Value, cause: &str, pointer: &str| {
        let refusal = refuse(package, &evidence, cause);
        assert_eq!(super::code_word(refusal.code), "invalid_package");
        assert_eq!(super::cause_word(refusal.cause.unwrap()), cause);
        assert_eq!(refusal.loci[0].path.as_ref().unwrap().as_str(), pointer);
    };
    package[MEMBER] = json!([]);
    assert_refusal(
        &package,
        "invalid-value",
        "/protocol_requirement_occurrences",
    );
    package[MEMBER] = valid.clone();
    package[MEMBER][1]["temporal_declaration_position"] = json!(1);
    assert_refusal(
        &package,
        "conflicting-definition",
        "/protocol_requirement_occurrences/1/temporal_declaration_position",
    );
    package[MEMBER] = valid;
    package[MEMBER].as_array_mut().unwrap().swap(0, 1);
    assert_refusal(
        &package,
        "invalid-value",
        "/protocol_requirement_occurrences/1",
    );

    let mut no_requirements = super::fixture_support::admitted_protocol_families();
    let evidence = super::fixture_support::evidence_for(&no_requirements);
    let legacy = admit(&no_requirements, &evidence);
    assert!(legacy.protocol_activation_relation().is_empty());
    assert!(legacy.protocol_requirement_occurrences().is_err());
    no_requirements[MEMBER] = json!([]);
    let current = admit(&no_requirements, &evidence);
    assert_eq!(current.protocol_requirement_occurrences().unwrap().len(), 0);
}

#[test]
#[trace("FSpec-FR-464-AC-28", "FR-038-AC-79")]
fn protocol_requirement_occurrences_retain_the_package_canonical_number_limit() {
    let mut package = legacy_package();
    let evidence = evidence(&package);
    package[MEMBER] = fixture("vectors.json")["valid"]["rows"].clone();
    let canonical = String::from_utf8(super::fixture_support::canonical(&package)).unwrap();
    let bytes = canonical.replacen(
        "\"requirement_position\":0",
        "\"requirement_position\":18446744073709551615",
        1,
    );
    assert_ne!(bytes, canonical);
    let CheckedPackageV2ReadResult::Refused(refusal) = CheckedPackageV2::read(
        bytes.as_bytes(),
        CheckedPackageReadLimits::bounded(),
        &evidence,
    ) else {
        panic!("the package's canonical wire rejects the out-of-range exact integer");
    };
    assert_eq!(super::code_word(refusal.code), "noncanonical_wire");
}

#[test]
#[trace("FSpec-FR-464-AC-30")]
fn protocol_requirement_occurrences_keep_the_first_unpaid_carrier_visit() {
    use std::cell::Cell;
    thread_local! {
        static FIRST_WORK: Cell<Option<NativeBudgetEvent>> = const { Cell::new(None) };
    }
    fn observe(event: NativeBudgetEvent) {
        if event.resource == NativeBudgetResource::Work
            && event.locus.is_some_and(|locus| {
                locus.form == MEMBER
                    && locus.source
                        == NativeJoinLocusSource::PackageRead(PackageReadStage::Retained, 0)
            })
            && FIRST_WORK.get().is_none()
        {
            FIRST_WORK.set(Some(event));
        }
    }
    let mut package = legacy_package();
    let evidence = evidence(&package);
    package[MEMBER] = fixture("vectors.json")["valid"]["rows"].clone();
    let bytes = super::fixture_support::canonical(&package);
    let read = |budget: &mut NativeJoinBudget| {
        CheckedPackageV2::read_with_budget(
            &bytes,
            CheckedPackageReadLimits::bounded(),
            &evidence,
            budget,
        )
    };
    FIRST_WORK.set(None);
    let admitted =
        with_native_budget_observer(observe, || read(&mut NativeJoinBudget::unlimited()));
    assert!(matches!(
        admitted,
        CheckedPackageV2BudgetedReadResult::Admitted(_)
    ));
    let event = FIRST_WORK.take().expect("work spent on the first row");
    let mut short =
        NativeJoinBudget::new(event.consumed_before, u64::MAX).with_read_storage_limit(u64::MAX);
    let CheckedPackageV2BudgetedReadResult::BudgetIncomplete(stop) = read(&mut short) else {
        panic!("reader must stop at the unaffordable row");
    };
    assert_eq!(short.first_unpaid_locus(), event.locus);
    assert_eq!(stop.denied.amount, event.amount);
    assert_eq!(
        stop.path.as_ref().unwrap().as_str(),
        "/protocol_requirement_occurrences/0"
    );
}
