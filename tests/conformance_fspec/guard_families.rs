// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Strict admission reads the authored provider package without repairing it.
use super::*;

fn read(wire: &Value, document: &Value) -> CheckedPackageV2ReadResult {
    let proposal = proposal_dir_of(&fixtures_dir());
    let bytes = serde_json::to_vec(document).expect("selected document bytes");
    read_package_with_document_override(
        wire,
        "scoped guard family",
        &proposal.join("domain-package-acme-guard-families.json"),
        true,
        CheckedPackageReadLimits::bounded(),
        Some(&bytes),
    )
    .expect("guard reader outcome")
}

#[trace("FSpec-FR-322-AC-568", "FSpec-FR-772-AC-3")]
#[test]
fn authored_scoped_guard_family_admits_without_fixture_repair() {
    let proposal = proposal_dir_of(&fixtures_dir());
    let wire = read_json(&fixtures_dir().join("positive-guard-families.json"))
        .expect("authored guard package");
    let document = read_json(&proposal.join("domain-package-acme-guard-families.json"))
        .expect("authored selected document");
    let bytes = serde_json::to_vec(&document).expect("selected document bytes");
    let result = read_package_with_document_override(
        &wire,
        "scoped guard family",
        &proposal.join("domain-package-acme-guard-families.json"),
        true,
        CheckedPackageReadLimits::bounded(),
        Some(&bytes),
    )
    .expect("guard reader outcome");
    assert!(
        matches!(&result, CheckedPackageV2ReadResult::Admitted(_)),
        "authored guard package must admit without repair: {result:#?}"
    );
}

#[trace(
    "FSpec-FR-322-AC-568",
    "FSpec-FR-322-AC-569",
    "FSpec-FR-322-AC-570",
    "FSpec-FR-772-AC-3"
)]
#[test]
fn authored_scoped_guard_family_reader_vectors() {
    let proposal = proposal_dir_of(&fixtures_dir());
    let vectors =
        read_json(&proposal.join("guard-family-vectors.json")).expect("authored guard vectors");
    let base = read_json(&proposal.join(vectors["fixture"].as_str().expect("fixture path")))
        .expect("guard fixture");
    let document = read_json(&proposal.join(vectors["document"].as_str().expect("document path")))
        .expect("selected guard document");
    let mut defects = Vec::new();
    for case in vectors["reader_cases"].as_array().expect("reader cases") {
        let mut wire = base.clone();
        for patch in case["patch"].as_array().expect("authored patch") {
            super::timed_model::apply_published_timed_patch(&mut wire, patch);
        }
        let result = read(&wire, &document);
        if case["expected"] == "admitted" {
            if !matches!(&result, CheckedPackageV2ReadResult::Admitted(_)) {
                defects.push(format!("{}: {result:#?}", case["subject"]));
            }
        } else {
            match result {
                CheckedPackageV2ReadResult::Refused(refusal) => {
                    let got = json!({"code":refusal.code,"cause":refusal.cause,"locus":refusal.loci[0].path.as_ref().map(ToString::to_string)});
                    let expected =
                        json!({"code":case["code"],"cause":case["cause"],"locus":case["locus"]});
                    if got != expected {
                        defects.push(format!("{}: {got} != {expected}", case["subject"]));
                    }
                }
                other => defects.push(format!("{}: {other:#?}", case["subject"])),
            }
        }
    }
    assert!(
        defects.is_empty(),
        "authored scoped reader defects: {defects:#?}"
    );
}
