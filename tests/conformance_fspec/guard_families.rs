// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Strict admission reads the authored provider package without repairing it.
use super::*;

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
