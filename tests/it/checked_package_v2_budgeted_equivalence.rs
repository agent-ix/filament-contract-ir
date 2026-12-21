// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Bounded execution preserves strict read outcomes and public view equality.

use crate::fspec_read_proof::assert_admitted_views_equal;
use crate::support::checked_package::{
    canonical, evidence_for, index_fixture_node_ids, v2_all_families, v2_nominal,
};
use filament_contract_model::{
    CheckedPackageDispatchResult, CheckedPackageEvidence, CheckedPackageReadLimits,
    CheckedPackageRefusalCode, CheckedPackageV2, CheckedPackageV2ReadResult,
    initialize_operation_catalog, read_checked_package_bounded,
};
use ix_trace_rs::trace;
use serde_json::Value;

struct Input {
    bytes: Vec<u8>,
    evidence: CheckedPackageEvidence,
    limits: CheckedPackageReadLimits,
}

fn input(value: &Value) -> Input {
    let mut wire = value.clone();
    index_fixture_node_ids(&mut wire);
    Input {
        bytes: canonical(&wire),
        evidence: evidence_for(&wire),
        limits: CheckedPackageReadLimits::bounded(),
    }
}

fn plain(input: &Input) -> CheckedPackageV2ReadResult {
    CheckedPackageV2::read(&input.bytes, input.limits, &input.evidence)
}

/// An earlier header fault wins over a second malformed member under every
/// sufficient resource combination; the complete typed refusal is preserved.
#[trace("TC-472", "FR-038-AC-512")]
#[test]
fn bounded_reader_preserves_the_first_refusal_with_two_header_faults() {
    let mut wire = v2_all_families();
    // Prepare genuine node identities and evidence before introducing faults:
    // fixture indexing requires the package name that this input removes.
    index_fixture_node_ids(&mut wire);
    let evidence = evidence_for(&wire);
    wire["contract_version"] = Value::String("unknown-version".into());
    wire.as_object_mut().expect("package").remove("name");
    let input = Input {
        bytes: canonical(&wire),
        evidence,
        limits: CheckedPackageReadLimits::bounded(),
    };
    let CheckedPackageV2ReadResult::Refused(expected) = plain(&input) else {
        panic!("two header faults must refuse");
    };
    assert_eq!(
        expected.code,
        CheckedPackageRefusalCode::UnknownContractVersion
    );
    let bounds = filament_contract_model::exact_fixture::bounds();
    let storage =
        filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX);
    let CheckedPackageDispatchResult::Refused(actual) = read_checked_package_bounded(
        &input.bytes,
        input.limits,
        &input.evidence,
        &bounds,
        &storage,
    ) else {
        panic!("the bounded reader must preserve the semantic refusal");
    };
    assert_eq!(actual, expected);
}

/// Core accounting performs no derived lowering; explicit AC512 comparisons
/// keep every public-consumer check even without a full-proof environment.
#[trace("TC-472", "FR-038-AC-512")]
#[test]
fn core_outcome_comparison_does_not_lower_but_explicit_view_proof_visits_every_node() {
    use crate::fspec_read_proof::equivalence::{OracleVisits, ReadViewScope, take_oracle_visits};
    let input = input(&v2_nominal());
    let left = plain(&input);
    initialize_operation_catalog().expect("catalogue reads");
    let right = read_checked_package_bounded(
        &input.bytes,
        input.limits,
        &input.evidence,
        &filament_contract_model::exact_fixture::bounds(),
        &filament_exact::StorageBudget::new(filament_exact::StorageClass::Workspace, u64::MAX),
    );
    let (
        CheckedPackageV2ReadResult::Admitted(left),
        CheckedPackageDispatchResult::AdmittedV2(right_package),
    ) = (&left, &right)
    else {
        panic!("the genuine nominal control must admit");
    };
    let nodes = left.resolved_graph().nodes.len();
    assert!(nodes > 0);
    assert_eq!(
        left.graph(),
        right_package.graph(),
        "same genuine retained graph"
    );
    take_oracle_visits();
    ReadViewScope::Core.admitted(left, right_package, "core original nominal result");
    assert_eq!(take_oracle_visits(), OracleVisits::default());
    assert_admitted_views_equal(left, right_package, "explicit original nominal views");
    let full = take_oracle_visits();
    assert_eq!(full.comparisons, 1);
    assert_eq!(full.nodes, nodes);
    assert_eq!(full.lower_calls, 2 * nodes);
}
