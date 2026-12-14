// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Strict state-clause admission against the landed FR-341 clock vectors.
use super::*;

fn read(wire: &Value, document: &Value) -> CheckedPackageV2ReadResult {
    let bytes = serde_json::to_vec(document).expect("selected document JSON");
    read_package_with_document_override(
        wire,
        "clock clause signature",
        &proposal_dir_of(&fixtures_dir()).join("domain-package-clock-clause-only.json"),
        true,
        CheckedPackageReadLimits::bounded(),
        Some(&bytes),
    )
    .expect("clock signature evidence")
}

fn positive(mixed: bool) -> (Value, Value) {
    let proposal = proposal_dir_of(&fixtures_dir());
    let fixture = if mixed {
        "clock-clause-mixed.json"
    } else {
        "clock-clause-clock-only.json"
    };
    let document = if mixed {
        "domain-package-clock-clause-mixed.json"
    } else {
        "domain-package-clock-clause-only.json"
    };
    (
        read_json(&fixtures_dir().join(fixture)).expect("published clock package"),
        read_json(&proposal.join(document)).expect("published clock document"),
    )
}

fn admits(wire: &Value, document: &Value) {
    let result = read(wire, document);
    assert!(
        matches!(result, CheckedPackageV2ReadResult::Admitted(_)),
        "clock signature must admit: {result:#?}"
    );
}

#[trace("FR-040-AC-40", "FSpec-FR-341-AC-27")]
#[test]
fn published_clock_clause_signatures_have_exact_strict_reader_outcomes() {
    let proposal = proposal_dir_of(&fixtures_dir());
    let vectors = read_json(&proposal.join("clock-clause-signature-vectors.json"))
        .expect("published signature catalog");
    let cases = vectors["cases"].as_array().expect("clock signature cases");
    assert_eq!(cases.len(), 4);
    for case in cases {
        let wire = read_json(&proposal.join(case["fixture"].as_str().unwrap()))
            .expect("published package");
        let document = read_json(&proposal.join(case["document"].as_str().unwrap()))
            .expect("selected document");
        let result = read(&wire, &document);
        if case["expected"] == "admitted" {
            let CheckedPackageV2ReadResult::Admitted(package) = result else {
                panic!("{}: expected admission, got {result:#?}", case["id"])
            };
            let clauses: Vec<_> = package
                .graph()
                .nodes()
                .filter(|node| node.semantic_form().as_ref() == "state_clause")
                .collect();
            assert_eq!(
                clauses.len(),
                2,
                "each positive retains real precondition and postcondition nodes"
            );
        } else {
            let CheckedPackageV2ReadResult::Refused(refusal) = result else {
                panic!("{}: expected refusal, got {result:#?}", case["id"])
            };
            assert_eq!(refusal.code, Code::IllTyped, "{}: {refusal:#?}", case["id"]);
            assert_eq!(refusal.cause, Some(Cause::OperatorIneligible));
            assert_eq!(
                refusal.loci[0].path.as_ref().map(|path| path.as_str()),
                Some(format!("{}/body/arguments/0", case["locus"].as_str().unwrap()).as_str())
            );
            assert_eq!(
                serde_json::to_value(refusal.locus.as_ref().unwrap()).unwrap(),
                wire["semantic_graph"]["nodes"][10]["node_id"]
            );
        }
    }
}
