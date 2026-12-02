// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Exact original FSL witness bytes, supplied by the owning producer lane.
//! FSL_CONSUMING_USE_FIXTURE_DIR names its unmodified package, domain and source
//! exports. This target is explicit because ordinary tests have no producer input.

use filament_contract_model::{
    read_checked_package, CheckedPackageDispatchResult, CheckedPackageEvidence,
    CheckedPackageReadLimits,
};
use ix_trace_rs::trace;
use serde_json::Value;
use std::path::PathBuf;

#[test]
#[trace("TC-495", "FR-038-AC-657", "FR-038-AC-659", "FR-038-AC-663")]
fn original_complete_witness_admits_under_original_fsl_read_limits() {
    let directory = PathBuf::from(
        std::env::var_os("FSL_CONSUMING_USE_FIXTURE_DIR")
            .expect("the original FSL witness export directory is required"),
    );
    let bytes = std::fs::read(directory.join("proving-package.original.json"))
        .expect("read the unchanged original emitted package");
    let domain = std::fs::read(directory.join("domain.original.json"))
        .expect("read the original selected domain document");
    let source = std::fs::read(directory.join("source.original.native"))
        .expect("read the original authored source");
    let wire: Value = serde_json::from_slice(&bytes).expect("producer package JSON");
    let model: Value = serde_json::from_slice(&domain).expect("producer domain JSON");
    assert_eq!(
        wire["semantic_graph"]["nodes"].as_array().unwrap().len(),
        154
    );
    assert_eq!(wire["source_map"].as_array().unwrap().len(), 488);
    assert_eq!(wire["claim_names"].as_array().unwrap().len(), 19);
    assert_eq!(
        wire["checked_term_data"]["use_locations"]
            .as_array()
            .unwrap()
            .len(),
        205,
    );
    assert!(wire["lock"]["dependency_selections"]
        .as_array()
        .unwrap()
        .is_empty());
    let selected = model["package"]["identity"].as_str().unwrap();
    let mut evidence = CheckedPackageEvidence::new();
    evidence
        .insert_domain_package_document(selected, domain)
        .unwrap();
    evidence.support_feature("filament.value.complete/v1");

    // SpineLimits::default().imports.for_ir(): the original caller supplies
    // all six bounds. Its unbudgeted dispatch does not pass its separate
    // native-join or read-storage ceilings to this reader entry.
    let limits = CheckedPackageReadLimits {
        bytes: 16_777_216,
        nodes: 10_000,
        edges: 100_000,
        occurrences: 100_000,
        diagnostics: 10_000,
        work: 1_000_000,
    };
    let admitted = match read_checked_package(&bytes, limits, &evidence) {
        CheckedPackageDispatchResult::AdmittedV2(package) => package,
        other => {
            panic!("the complete original witness must admit at its original bounds: {other:?}")
        }
    };
    assert_eq!(admitted.graph().nodes().len(), 154);
    assert_eq!(
        serde_json::to_value(admitted.source_map()).unwrap(),
        wire["source_map"]
    );
    assert_eq!(
        serde_json::to_value(admitted.claim_names().unwrap()).unwrap(),
        wire["claim_names"]
    );
    let rows = admitted
        .checked_term_data()
        .unwrap()
        .use_locations
        .as_ref()
        .unwrap();
    assert_eq!(
        serde_json::to_value(rows).unwrap(),
        wire["checked_term_data"]["use_locations"]
    );
    for entry in admitted.source_map() {
        for region in &entry.regions {
            assert!(region.start < region.end);
            assert!(region.end <= u64::try_from(source.len()).unwrap());
            assert_eq!(region.source.authority.as_ref(), "agent-ix");
            assert_eq!(region.source.identity.as_ref(), "clause-run-fixture");
        }
    }
}
