// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Read provider-authored package bytes without changing fields or identities.
use super::*;

fn read_authored(path: &Path, document: &Path) -> CheckedPackageV2ReadResult {
    let bytes = std::fs::read(path).expect("published package bytes");
    let wire: Value = serde_json::from_slice(&bytes).expect("published package JSON");
    let evidence = fspec_inputs::evidence_for_published(
        &wire,
        "governing control profile",
        document,
        true,
        None,
        &fixtures_dir(),
    )
    .expect("authored selected document evidence");
    crate::read_and_account(&bytes, CheckedPackageReadLimits::bounded(), &evidence)
}

#[test]
#[trace("FSpec-FR-322-AC-668", "FSpec-FR-322-AC-669", "FSpec-FR-322-AC-305")]
fn governing_control_provider_protocol_base_reads_without_carrier_repair() {
    let fixtures = fixtures_dir();
    let manifest = read_json(&fixtures.join("protocol-node-mutation-manifest.json")).unwrap();
    let document = fixtures.join(manifest["base"]["domain_document"].as_str().unwrap());
    let result = read_authored(&fixtures.join("protocol-node-base.json"), &document);
    assert!(
        matches!(&result, CheckedPackageV2ReadResult::Admitted(_)),
        "{result:#?}"
    );
}
